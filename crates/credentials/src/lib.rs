// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Credential management for SSH and SFTP capabilities.
//!
//! This crate owns credential metadata, secret references, and generated key
//! material. It has no application or UI dependency; composition-specific
//! adapters belong in named integration siblings composed by the application
//! root.

use labonair_persistence::Database;
use labonair_secrets::CREDENTIAL_SERVICE;
use labonair_secrets::{delete_password, store_password, SecretsState};
use labonair_util::time::now_millis;
use rusqlite::OptionalExtension;
use std::path::Path;

const SELECT_CREDS: &str =
    "SELECT id, name, cred_type, key_path, key_type, public_key, has_secret, created_at FROM credentials";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Credential {
    pub id: String,
    pub name: String,
    pub cred_type: String,
    pub key_path: Option<String>,
    pub key_type: Option<String>,
    pub public_key: Option<String>,
    pub has_secret: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GenerateKeypairResult {
    pub key_path: String,
    pub public_key: String,
}

fn row_to_credential(row: &rusqlite::Row<'_>) -> rusqlite::Result<Credential> {
    Ok(Credential {
        id: row.get(0)?,
        name: row.get(1)?,
        cred_type: row.get(2)?,
        key_path: row.get(3)?,
        key_type: row.get(4)?,
        public_key: row.get(5)?,
        has_secret: row
            .get::<_, i64>(6)
            .map(|value| value != 0)
            .unwrap_or(false),
        created_at: row.get(7)?,
    })
}

/// Fields of a credential to create. `secret` is stored in the secrets
/// store, never in SQLite.
#[derive(Debug, Clone, Default)]
pub struct NewCredential {
    pub name: String,
    pub cred_type: String,
    pub key_path: Option<String>,
    pub key_type: Option<String>,
    pub public_key: Option<String>,
    pub secret: Option<String>,
}

/// Fields of a credential to change; `None` leaves a field untouched, an
/// empty `secret` deletes the stored secret.
#[derive(Debug, Clone, Default)]
pub struct CredentialPatch {
    pub name: Option<String>,
    pub cred_type: Option<String>,
    pub key_path: Option<String>,
    pub key_type: Option<String>,
    pub public_key: Option<String>,
    pub secret: Option<String>,
}

/// Return all credential metadata. Secret values never enter this model.
pub async fn credentials_get_all(database: &Database) -> Result<Vec<Credential>, String> {
    let connection = database.0.lock().map_err(|error| error.to_string())?;
    let mut statement = connection
        .prepare(&format!("{SELECT_CREDS} ORDER BY name ASC"))
        .map_err(|error| error.to_string())?;
    let credentials = statement
        .query_map([], row_to_credential)
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    Ok(credentials)
}

pub async fn credentials_create(
    database: &Database,
    secrets: &SecretsState,
    new: NewCredential,
) -> Result<Credential, String> {
    let NewCredential {
        name,
        cred_type,
        key_path,
        key_type,
        public_key,
        secret,
    } = new;
    let id = uuid::Uuid::new_v4().to_string();
    let created_at = now_millis();
    let has_secret = secret
        .as_deref()
        .map(|value| !value.is_empty())
        .unwrap_or(false);
    {
        let connection = database.0.lock().map_err(|error| error.to_string())?;
        connection
            .execute(
                "INSERT INTO credentials (id, name, cred_type, key_path, key_type, public_key, has_secret, created_at) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                rusqlite::params![
                    id,
                    name,
                    cred_type,
                    key_path,
                    key_type,
                    public_key,
                    has_secret as i64,
                    created_at
                ],
            )
            .map_err(|error| error.to_string())?;
    }
    if let Some(secret) = secret {
        if !secret.is_empty() {
            store_password(secrets, CREDENTIAL_SERVICE, &id, &secret)?;
        }
    }
    let connection = database.0.lock().map_err(|error| error.to_string())?;
    connection
        .query_row(
            &format!("{SELECT_CREDS} WHERE id=?1"),
            rusqlite::params![id],
            row_to_credential,
        )
        .map_err(|error| error.to_string())
}

pub async fn credentials_update(
    database: &Database,
    secrets: &SecretsState,
    id: String,
    patch: CredentialPatch,
) -> Result<Credential, String> {
    let CredentialPatch {
        name,
        cred_type,
        key_path,
        key_type,
        public_key,
        secret,
    } = patch;
    {
        let connection = database.0.lock().map_err(|error| error.to_string())?;
        if let Some(value) = &name {
            connection
                .execute(
                    "UPDATE credentials SET name=?1 WHERE id=?2",
                    rusqlite::params![value, id],
                )
                .map_err(|error| error.to_string())?;
        }
        if let Some(value) = &cred_type {
            connection
                .execute(
                    "UPDATE credentials SET cred_type=?1 WHERE id=?2",
                    rusqlite::params![value, id],
                )
                .map_err(|error| error.to_string())?;
        }
        if key_path.is_some() {
            connection
                .execute(
                    "UPDATE credentials SET key_path=?1 WHERE id=?2",
                    rusqlite::params![key_path, id],
                )
                .map_err(|error| error.to_string())?;
        }
        if key_type.is_some() {
            connection
                .execute(
                    "UPDATE credentials SET key_type=?1 WHERE id=?2",
                    rusqlite::params![key_type, id],
                )
                .map_err(|error| error.to_string())?;
        }
        if public_key.is_some() {
            connection
                .execute(
                    "UPDATE credentials SET public_key=?1 WHERE id=?2",
                    rusqlite::params![public_key, id],
                )
                .map_err(|error| error.to_string())?;
        }
    }
    if let Some(secret) = secret {
        if secret.is_empty() {
            let _ = delete_password(secrets, CREDENTIAL_SERVICE, &id);
            let connection = database.0.lock().map_err(|error| error.to_string())?;
            let _ = connection.execute(
                "UPDATE credentials SET has_secret=0 WHERE id=?1",
                rusqlite::params![id],
            );
        } else {
            store_password(secrets, CREDENTIAL_SERVICE, &id, &secret)?;
            let connection = database.0.lock().map_err(|error| error.to_string())?;
            let _ = connection.execute(
                "UPDATE credentials SET has_secret=1 WHERE id=?1",
                rusqlite::params![id],
            );
        }
    }
    let connection = database.0.lock().map_err(|error| error.to_string())?;
    connection
        .query_row(
            &format!("{SELECT_CREDS} WHERE id=?1"),
            rusqlite::params![id],
            row_to_credential,
        )
        .map_err(|error| error.to_string())
}

pub async fn credentials_delete(
    database: &Database,
    secrets: &SecretsState,
    data_dir: &Path,
    id: String,
) -> Result<(), String> {
    let key_path: Option<String> = {
        let connection = database.0.lock().map_err(|error| error.to_string())?;
        let key_path = connection
            .query_row(
                "SELECT key_path FROM credentials WHERE id=?1",
                rusqlite::params![id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        key_path.ok_or_else(|| "Not found: credential does not exist".to_string())?
    };
    {
        let connection = database.0.lock().map_err(|error| error.to_string())?;
        // Hosts that authenticated through this credential would otherwise keep
        // `auth_method = 'credential'` with no credential (the foreign key only
        // nulls `credential_id`); fall back to asking for a password.
        connection
            .execute(
                "UPDATE hosts SET auth_method='password' WHERE credential_id=?1 AND auth_method='credential'",
                rusqlite::params![id],
            )
            .map_err(|error| error.to_string())?;
        if connection
            .execute("DELETE FROM credentials WHERE id=?1", rusqlite::params![id])
            .map_err(|error| error.to_string())?
            == 0
        {
            return Err("Not found: credential does not exist".to_string());
        }
    }
    let _ = delete_password(secrets, CREDENTIAL_SERVICE, &id);

    if let Some(path) = key_path {
        let keys_dir = data_dir.join("keys");
        let key_file = Path::new(&path);
        if key_file.starts_with(&keys_dir) {
            let _ = std::fs::remove_file(key_file);
        }
    }
    Ok(())
}

const KEY_COMMENT: &str = "labonair-generated";

/// Generate an Ed25519 key, optionally encrypted with `passphrase`, and return
/// its OpenSSH-format private key and one-line public key.
fn generate_ed25519(passphrase: Option<&str>) -> Result<(String, String), String> {
    use russh::keys::ssh_key::{rand_core::UnwrapErr, LineEnding};
    use russh::keys::{Algorithm, PrivateKey};

    let mut rng = UnwrapErr(getrandom::SysRng);
    let mut key =
        PrivateKey::random(&mut rng, Algorithm::Ed25519).map_err(|error| error.to_string())?;
    key.set_comment(KEY_COMMENT);
    let public_key = key
        .public_key()
        .to_openssh()
        .map_err(|error| error.to_string())?;
    if let Some(passphrase) = passphrase {
        key = key
            .encrypt(&mut rng, passphrase)
            .map_err(|error| error.to_string())?;
    }
    let private_key = key
        .to_openssh(LineEnding::LF)
        .map_err(|error| error.to_string())?;
    Ok((private_key.to_string(), public_key))
}

/// Generate a private key in the app data directory and persist its public
/// metadata. The caller supplies the directory so this crate remains
/// independent of process-global application state.
pub async fn credential_generate_keypair(
    data_dir: &Path,
    database: &Database,
    secrets: &SecretsState,
    cred_id: String,
    key_type: String,
    passphrase: Option<String>,
) -> Result<GenerateKeypairResult, String> {
    if key_type != "ed25519" {
        return Err(format!("Unknown key_type: {key_type}"));
    }
    let passphrase = passphrase.as_deref().filter(|value| !value.is_empty());
    let (pem, public_key) = generate_ed25519(passphrase)?;
    let keys_dir = data_dir.join("keys");
    labonair_util::fs::create_private_dir_all(&keys_dir).map_err(|error| error.to_string())?;
    let key_path = keys_dir.join(&cred_id);
    labonair_util::fs::atomic_write(&key_path, pem.as_bytes(), Some(0o600))
        .map_err(|error| error.to_string())?;

    let key_path_string = key_path.to_string_lossy().to_string();
    {
        let connection = database.0.lock().map_err(|error| error.to_string())?;
        connection
            .execute(
                "UPDATE credentials SET key_path=?1, key_type=?2, public_key=?3 WHERE id=?4",
                rusqlite::params![key_path_string, key_type, public_key, cred_id],
            )
            .map_err(|error| error.to_string())?;
    }
    if let Some(passphrase) = passphrase {
        store_password(secrets, CREDENTIAL_SERVICE, &cred_id, passphrase)?;
        let connection = database.0.lock().map_err(|error| error.to_string())?;
        let _ = connection.execute(
            "UPDATE credentials SET has_secret=1 WHERE id=?1",
            rusqlite::params![cred_id],
        );
    }
    Ok(GenerateKeypairResult {
        key_path: key_path_string,
        public_key,
    })
}

#[cfg(test)]
mod tests {
    use crate::NewCredential;

    fn pem_for(passphrase: Option<&str>) -> String {
        crate::generate_ed25519(passphrase).unwrap().0
    }

    #[test]
    fn generated_ed25519_key_is_compatible_with_russh() {
        let pem = pem_for(None);
        russh::keys::decode_secret_key(&pem, None).expect("generated key decodes in russh");
    }

    #[test]
    fn generated_encrypted_key_requires_the_right_passphrase() {
        let pem = pem_for(Some("correct horse battery staple"));
        assert!(russh::keys::decode_secret_key(&pem, Some("wrong password")).is_err());
        russh::keys::decode_secret_key(&pem, Some("correct horse battery staple"))
            .expect("correct passphrase decodes key");
    }

    #[test]
    fn deleting_a_credential_resets_dependent_hosts_to_password_auth() {
        use crate::{credentials_create, credentials_delete};
        use std::future::Future;
        use std::sync::{Arc, Mutex};
        use std::task::{Context, Poll, Waker};

        fn block_on<T>(future: impl Future<Output = T>) -> T {
            let mut future = std::pin::pin!(future);
            match future
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
            {
                Poll::Ready(value) => value,
                Poll::Pending => unreachable!("credential store futures never suspend"),
            }
        }

        let dir = std::env::temp_dir().join(format!("labonair-cred-{}", uuid::Uuid::new_v4()));
        let connection = labonair_persistence::initialize_database(dir.clone()).unwrap();
        let database = labonair_persistence::Database(Arc::new(Mutex::new(connection)));
        let secrets = labonair_secrets::SecretsState::new(dir.clone());
        let credential = block_on(credentials_create(
            &database,
            &secrets,
            NewCredential {
                name: "deploy".into(),
                cred_type: "key".into(),
                ..Default::default()
            },
        ))
        .unwrap();
        database
            .0
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO hosts (id, name, host_address, port, username, auth_method, credential_id, created_at) \
                 VALUES ('h1','h','example.com',22,'root','credential',?1,0)",
                rusqlite::params![credential.id],
            )
            .unwrap();

        block_on(credentials_delete(&database, &secrets, &dir, credential.id)).unwrap();

        let auth: String = database
            .0
            .lock()
            .unwrap()
            .query_row("SELECT auth_method FROM hosts WHERE id='h1'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(auth, "password");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn generated_keys_dir_is_private_and_key_is_0600() {
        use crate::{credential_generate_keypair, credentials_create};
        use std::os::unix::fs::PermissionsExt;
        use std::sync::{Arc, Mutex};
        use std::task::{Context, Poll, Waker};

        fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
            let mut future = std::pin::pin!(future);
            match future
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
            {
                Poll::Ready(value) => value,
                Poll::Pending => unreachable!("credential store futures never suspend"),
            }
        }

        let dir = std::env::temp_dir().join(format!("labonair-cred-{}", uuid::Uuid::new_v4()));
        let connection = labonair_persistence::initialize_database(dir.clone()).unwrap();
        let database = labonair_persistence::Database(Arc::new(Mutex::new(connection)));
        let secrets = labonair_secrets::SecretsState::new(dir.clone());
        let credential = block_on(credentials_create(
            &database,
            &secrets,
            NewCredential {
                name: "k".into(),
                cred_type: "key".into(),
                ..Default::default()
            },
        ))
        .unwrap();
        let result = block_on(credential_generate_keypair(
            &dir,
            &database,
            &secrets,
            credential.id,
            "ed25519".into(),
            None,
        ))
        .unwrap();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir.join("keys")), 0o700);
        assert_eq!(mode(std::path::Path::new(&result.key_path)), 0o600);
        let _ = std::fs::remove_dir_all(dir);
    }
}
