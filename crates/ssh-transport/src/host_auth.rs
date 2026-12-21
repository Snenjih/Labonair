// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The one rule for how a saved host authenticates: the host row, the
//! credential it references and the stored secret.

use super::client::AuthTarget;
use labonair_errors::LabonairError;
use labonair_secrets::{SecretsState, CREDENTIAL_SERVICE, HOST_SERVICE};
use rusqlite::OptionalExtension;

/// Connection parameters of one saved host with its secrets resolved.
#[derive(Clone, PartialEq, Eq)]
pub struct HostAuth {
    pub name: String,
    pub address: String,
    pub port: i64,
    pub username: String,
    /// The credential's type when the host references one.
    pub auth_method: String,
    pub private_key_path: Option<String>,
    pub keep_alive_interval: Option<i64>,
    pub keep_alive_tries: Option<i64>,
    pub default_path_ssh: Option<String>,
    pub jump_host_id: Option<String>,
    /// Set for password authentication only.
    pub password: Option<String>,
    /// Set for key authentication through a credential only.
    pub passphrase: Option<String>,
}

impl HostAuth {
    /// Applies what the caller was given interactively over the stored secrets.
    pub fn with_overrides(mut self, password: Option<String>, passphrase: Option<String>) -> Self {
        if self.auth_method == "password" {
            self.password = password.or(self.password);
        }
        self.passphrase = passphrase.or(self.passphrase);
        self
    }

    pub fn target(&self) -> AuthTarget<'_> {
        AuthTarget {
            host_address: &self.address,
            port: self.port,
            username: &self.username,
            auth_method: &self.auth_method,
            private_key_path: self.private_key_path.as_deref(),
            keep_alive_interval: self.keep_alive_interval,
            keep_alive_tries: self.keep_alive_tries,
            password: self.password.as_deref(),
            passphrase: self.passphrase.as_deref(),
        }
    }
}

/// Resolves `host_id`; `None` when there is no such host.
pub fn resolve_host_auth(
    hosts_db: &labonair_persistence::Database,
    secrets: &SecretsState,
    host_id: &str,
) -> Result<Option<HostAuth>, LabonairError> {
    let conn = hosts_db
        .0
        .lock()
        .map_err(|e| LabonairError::Internal(e.to_string()))?;
    let row = conn
        .query_row(
            "SELECT name, host_address, port, username, auth_method, private_key_path, \
             keep_alive_interval, keep_alive_tries, default_path_ssh, jump_host_id, \
             credential_id FROM hosts WHERE id = ?1",
            rusqlite::params![host_id],
            |row| {
                Ok((
                    HostAuth {
                        name: row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        address: row.get(1)?,
                        port: row.get(2)?,
                        username: row.get(3)?,
                        auth_method: row.get(4)?,
                        private_key_path: row.get(5)?,
                        keep_alive_interval: row.get(6)?,
                        keep_alive_tries: row.get(7)?,
                        default_path_ssh: row.get(8)?,
                        jump_host_id: row.get(9)?,
                        password: None,
                        passphrase: None,
                    },
                    row.get::<_, Option<String>>(10)?,
                ))
            },
        )
        .optional()?;
    let Some((mut auth, credential_id)) = row else {
        return Ok(None);
    };
    if let Some(id) = &credential_id {
        (auth.auth_method, auth.private_key_path) = conn
            .query_row(
                "SELECT cred_type, key_path FROM credentials WHERE id = ?1",
                rusqlite::params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| {
                LabonairError::Internal(format!(
                    "Credential '{id}' not found — it may have been deleted. \
                     Please update the host's auth settings."
                ))
            })?;
    }
    drop(conn);
    let stored = || {
        let (service, account) = match &credential_id {
            Some(id) => (CREDENTIAL_SERVICE, id.as_str()),
            None => (HOST_SERVICE, host_id),
        };
        labonair_secrets::get_password(secrets, service, account)
            .ok()
            .flatten()
    };
    match auth.auth_method.as_str() {
        "password" => auth.password = stored(),
        // A host has no passphrase field of its own, only a credential does.
        "key" if credential_id.is_some() => auth.passphrase = stored(),
        _ => {}
    }
    Ok(Some(auth))
}

/// The key file of a `key` login, with a leading `~` expanded.
pub(crate) fn private_key_file(path: Option<&str>) -> Result<std::path::PathBuf, String> {
    let path = labonair_filesystem::paths::expand_home(
        path.ok_or("private_key_path not set for key auth")?,
    )?;
    if !path.exists() {
        return Err(format!("Private key file not found: {}", path.display()));
    }
    Ok(path)
}

/// Host certificates are not trusted, so only a plain host key can be checked against known_hosts.
pub(crate) fn plain_host_key(
    key: &russh::keys::PublicKeyOrCertificate,
) -> Result<&russh::keys::PublicKey, String> {
    match key {
        russh::keys::PublicKeyOrCertificate::PublicKey { key, .. } => Ok(key),
        russh::keys::PublicKeyOrCertificate::Certificate(_) => {
            Err("host certificates are not supported".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::resolve_jump_chain;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_tilde_key_path_is_looked_up_in_the_home_directory() {
        let error = super::private_key_file(Some("~/labonair-no-such-key")).unwrap_err();
        let home = dirs::home_dir().unwrap().join("labonair-no-such-key");
        assert!(error.ends_with(&home.display().to_string()), "{error}");
    }

    #[test]
    fn a_credential_host_resolves_identically_as_target_and_as_hop() {
        let db = labonair_persistence::Database(Arc::new(Mutex::new(
            labonair_persistence::initialize_in_memory_database().unwrap(),
        )));
        db.0.lock()
            .unwrap()
            .execute_batch(
                "INSERT INTO credentials (id, name, cred_type, key_path, has_secret, created_at) \
                 VALUES ('c', 'c', 'key', '/k', 1, 0);
                 INSERT INTO hosts (id, name, host_address, port, username, auth_method, \
                 keep_alive_interval, keep_alive_tries, credential_id, created_at) \
                 VALUES ('hop', 'hop', 'h', 22, 'u', 'password', 7, 9, 'c', 0);
                 INSERT INTO hosts (id, name, host_address, port, username, auth_method, \
                 jump_host_id, created_at) VALUES ('t', 't', 't', 22, 'u', 'password', 'hop', 0);",
            )
            .unwrap();
        let secrets = SecretsState::in_memory();
        labonair_secrets::store_password(&secrets, CREDENTIAL_SERVICE, "c", "phrase").unwrap();
        labonair_secrets::store_password(&secrets, HOST_SERVICE, "hop", "stale").unwrap();

        let direct = resolve_host_auth(&db, &secrets, "hop").unwrap().unwrap();
        let hop = resolve_jump_chain(&db, &secrets, "t", None)
            .unwrap()
            .remove(0);
        for (method, key, password, passphrase, interval, tries) in [
            (
                &direct.auth_method,
                &direct.private_key_path,
                &direct.password,
                &direct.passphrase,
                direct.keep_alive_interval,
                direct.keep_alive_tries,
            ),
            (
                &hop.auth_method,
                &hop.private_key_path,
                &hop.password,
                &hop.passphrase,
                hop.keep_alive_interval,
                hop.keep_alive_tries,
            ),
        ] {
            assert_eq!(method, "key");
            assert_eq!(key.as_deref(), Some("/k"));
            assert_eq!(password.as_deref(), None);
            assert_eq!(passphrase.as_deref(), Some("phrase"));
            assert_eq!((interval, tries), (Some(7), Some(9)));
        }
    }
}
