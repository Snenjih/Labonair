//! Source walking shared by the repository guards.

use std::fs;
use std::path::{Path, PathBuf};

/// Every non-test Rust source under `crates/*/src`, except the named crates.
pub(crate) fn sources(exempt_crates: &[&str]) -> Vec<PathBuf> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut out = Vec::new();
    for entry in fs::read_dir(&crates).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !exempt_crates.contains(&name.as_str()) && path.join("src").is_dir() {
            visit(&path.join("src"), &mut out);
        }
    }
    out
}

fn visit(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            visit(&path, out);
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy();
        if name.ends_with(".rs") && name != "tests.rs" && !name.ends_with("_tests.rs") {
            out.push(path);
        }
    }
}

/// Numbered lines outside comments and `#[cfg(test)]` items. The end of an item
/// is found by indentation, which `cargo fmt --check` guarantees.
pub(crate) fn production_lines(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut lines = text.lines().enumerate();
    while let Some((n, line)) = lines.next() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("#[cfg(test)]") {
            let indent = &line[..line.len() - trimmed.len()];
            let closers = [format!("{indent}}}"), format!("{indent}}};")];
            let head = lines
                .by_ref()
                .map(|(_, l)| l.trim_end())
                .find(|l| !l.trim_start().starts_with("#["));
            if head.is_some_and(|l| !l.ends_with([';', ',', '}'])) {
                lines.by_ref().find(|(_, l)| closers.iter().any(|c| c == l));
            }
        } else if !trimmed.starts_with("//") {
            out.push((n + 1, line));
        }
    }
    out
}

#[test]
fn scanning_resumes_after_test_items() {
    let text = "#[cfg(test)]\nuse a;\nb\n#[cfg(test)]\nmod t {\n    c\n}\nd\n";
    let lines: Vec<&str> = production_lines(text).into_iter().map(|(_, l)| l).collect();
    assert_eq!(lines, ["b", "d"]);
}
