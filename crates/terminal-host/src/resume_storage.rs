//! Private durable storage for authenticated OSC 7577 reports.

use labonair_terminal_core::resume_protocol::ResumeReport;
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct StoredResumeReport {
    pub pane_key: String,
    pub report: ResumeReport,
}

fn directory(data_dir: &Path) -> io::Result<PathBuf> {
    let path = data_dir.join("program-resume");
    match fs::create_dir(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let metadata = fs::symlink_metadata(&path)?;
    if !metadata.file_type().is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "resume storage path is not a real directory",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(path)
}

fn file_name(pane_key: &str, pid: u32) -> String {
    let digest = Sha256::digest(pane_key.as_bytes());
    let key = digest
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    format!("{key}-{pid}.json")
}

pub(crate) fn save(data_dir: &Path, pane_key: &str, report: &ResumeReport) -> io::Result<()> {
    let dir = directory(data_dir)?;
    let destination = dir.join(file_name(pane_key, report.pid));
    let temporary = dir.join(format!(".{}.{}.tmp", report.pid, uuid::Uuid::new_v4()));
    let stored = StoredResumeReport {
        pane_key: pane_key.to_owned(),
        report: report.clone(),
    };
    let bytes = serde_json::to_vec(&stored).map_err(io::Error::other)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let write_result = (|| {
        let mut file = options.open(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, &destination)?;
        File::open(&dir)?.sync_all()
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    write_result
}

pub(crate) fn remove_owner(data_dir: &Path, pane_key: &str, pid: u32) -> io::Result<()> {
    let path = directory(data_dir)?.join(file_name(pane_key, pid));
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

pub(crate) fn remove_pane(data_dir: &Path, pane_key: &str) -> io::Result<()> {
    let dir = directory(data_dir)?;
    for record in load_pane(data_dir, pane_key)? {
        let path = dir.join(file_name(pane_key, record.report.pid));
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

pub(crate) fn load_pane(data_dir: &Path, pane_key: &str) -> io::Result<Vec<StoredResumeReport>> {
    let dir = directory(data_dir)?;
    let mut records = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() || !entry.file_name().to_string_lossy().ends_with(".json")
        {
            continue;
        }
        let bytes = fs::read(entry.path())?;
        let record: StoredResumeReport = match serde_json::from_slice(&bytes) {
            Ok(record) => record,
            Err(_) => {
                // A corrupt record is not safe to inspect or execute.
                let _ = fs::remove_file(entry.path());
                continue;
            }
        };
        if record.pane_key == pane_key {
            records.push(record);
        }
    }
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_owner_only_record_and_removes_only_that_owner() {
        let temp = std::env::temp_dir().join(format!("labonair-resume-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&temp).expect("temporary directory");
        let report = ResumeReport {
            pid: 123,
            time: 1_800_000_000,
            argv: Some(vec!["nvim".into(), "-S".into()]),
            cwd: None,
            clear: false,
        };
        save(&temp, "pane-secret-key", &report).expect("save report");
        let records = load_pane(&temp, "pane-secret-key").expect("load reports");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].report, report);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let metadata = fs::metadata(
                directory(&temp)
                    .expect("resume dir")
                    .join(file_name("pane-secret-key", 123)),
            )
            .expect("record metadata");
            assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
        }
        remove_owner(&temp, "pane-secret-key", 123).expect("remove record");
        assert!(load_pane(&temp, "pane-secret-key")
            .expect("load after removal")
            .is_empty());
        fs::remove_dir_all(temp).expect("cleanup");
    }
}
