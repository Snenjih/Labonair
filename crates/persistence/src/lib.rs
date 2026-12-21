// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Shared local database infrastructure.
//!
//! This crate owns the SQLite connection and schema lifecycle only. Feature
//! modules own their queries and domain models; the schema remains here while
//! the existing database is shared by hosts, credentials, and snippets.

use std::path::PathBuf;

/// The process-local SQLite connection shared by capability stores.
#[derive(Clone)]
pub struct Database(pub std::sync::Arc<std::sync::Mutex<rusqlite::Connection>>);

/// Open the application database, create its shared schema, and apply
/// idempotent schema upgrades.
pub fn initialize_database(app_local_data_dir: PathBuf) -> Result<rusqlite::Connection, String> {
    std::fs::create_dir_all(&app_local_data_dir).map_err(|e| e.to_string())?;
    let labonair_path = app_local_data_dir.join("labonair.db");

    let conn = rusqlite::Connection::open(&labonair_path).map_err(|e| e.to_string())?;
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys = ON;")
        .map_err(|e| e.to_string())?;
    apply_schema(&conn)?;
    Ok(conn)
}

/// Open a private, never-persisted database with the shared schema. The
/// detached session host keeps the host rows of its SSH sessions here (they
/// arrive with each connect request) instead of reading the app's database.
/// Foreign keys stay off so rows can be upserted in any order.
pub fn initialize_in_memory_database() -> Result<rusqlite::Connection, String> {
    let conn = rusqlite::Connection::open_in_memory().map_err(|e| e.to_string())?;
    apply_schema(&conn)?;
    Ok(conn)
}

const SCHEMA_VERSION: i64 = 1;

// Every released table layout is reproduced by `CREATE TABLE IF NOT EXISTS`;
// a column added later needs an ordered migration step (ADR 0014).
fn apply_schema(conn: &rusqlite::Connection) -> Result<(), String> {
    let found: i64 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|e| e.to_string())?;
    if found > SCHEMA_VERSION {
        return Err(format!(
            "database schema {found} is newer than this build's schema {SCHEMA_VERSION}"
        ));
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS groups (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            icon TEXT,
            color TEXT,
            created_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS credentials (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            cred_type TEXT NOT NULL DEFAULT 'password',
            key_path TEXT,
            key_type TEXT,
            public_key TEXT,
            has_secret INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS hosts (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            host_address TEXT NOT NULL,
            port INTEGER NOT NULL DEFAULT 22,
            username TEXT NOT NULL,
            auth_method TEXT NOT NULL DEFAULT 'password',
            private_key_path TEXT,
            group_id TEXT REFERENCES groups(id) ON DELETE SET NULL,
            tags TEXT,
            created_at INTEGER NOT NULL,
            last_connected_at INTEGER,
            default_path_ssh TEXT,
            default_path_sftp TEXT,
            pin_to_top INTEGER NOT NULL DEFAULT 0,
            sudo_password_set INTEGER NOT NULL DEFAULT 0,
            keep_alive_interval INTEGER,
            keep_alive_tries INTEGER,
            sort_order INTEGER NOT NULL DEFAULT 0,
            tunnels TEXT,
            startup_snippet_id TEXT,
            startup_snippet_mode TEXT,
            credential_id TEXT REFERENCES credentials(id) ON DELETE SET NULL,
            jump_host_id TEXT REFERENCES hosts(id) ON DELETE SET NULL,
            notes TEXT,
            icon TEXT,
            block_agent_access INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS snippet_groups (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            icon TEXT,
            color TEXT,
            sort_order INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS snippets (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            description TEXT,
            command TEXT NOT NULL,
            target TEXT NOT NULL DEFAULT 'local',
            host_id TEXT REFERENCES hosts(id) ON DELETE SET NULL,
            default_exec_mode TEXT NOT NULL DEFAULT 'terminal',
            working_dir TEXT,
            group_id TEXT REFERENCES snippet_groups(id) ON DELETE SET NULL,
            tags TEXT,
            sort_order INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );",
    )
    .map_err(|e| e.to_string())?;
    conn.pragma_update(None, "user_version", SCHEMA_VERSION)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::{initialize_database, initialize_in_memory_database};
    use rusqlite::types::Value;
    use std::collections::BTreeMap;

    #[test]
    fn released_v1_database_opens_unchanged() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("../tests/fixtures/v1.sql"))
            .unwrap();
        super::apply_schema(&conn).unwrap();
        let name: String = conn
            .query_row("SELECT name FROM hosts WHERE id = 'h1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(name, "prod");
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, super::SCHEMA_VERSION);
    }

    #[test]
    fn newer_database_is_rejected_untouched() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", super::SCHEMA_VERSION + 1)
            .unwrap();
        let error = super::apply_schema(&conn).unwrap_err();
        assert!(error.contains("newer than this build"), "{error}");
        let tables: i64 = conn
            .query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))
            .unwrap();
        assert_eq!(tables, 0);
    }

    /// Reads the single row matched by `sql` into a map from column name to
    /// value, covering every column the query selects.
    fn row_by_column(conn: &rusqlite::Connection, sql: &str) -> BTreeMap<String, Value> {
        let mut stmt = conn.prepare(sql).expect("prepare row query");
        let names: Vec<String> = stmt.column_names().into_iter().map(str::to_owned).collect();
        stmt.query_row([], |row| {
            names
                .iter()
                .enumerate()
                .map(|(index, name)| Ok((name.clone(), row.get::<_, Value>(index)?)))
                .collect::<rusqlite::Result<BTreeMap<_, _>>>()
        })
        .expect("row exists")
    }

    #[test]
    fn fresh_database_stores_every_host_and_credential_column() {
        let conn = initialize_in_memory_database().expect("database initializes");
        conn.execute(
            "INSERT INTO credentials (id, name, cred_type, key_path, key_type, public_key, has_secret, created_at) \
             VALUES ('cred-1', 'Deploy key', 'key', '/keys/deploy', 'ed25519', 'ssh-ed25519 AAAA', 1, 1700000000000)",
            [],
        )
        .expect("insert credential");
        conn.execute(
            "INSERT INTO groups (id, name, created_at) VALUES ('group-1', 'Prod', 1700000000000)",
            [],
        )
        .expect("insert group");
        conn.execute(
            "INSERT INTO hosts (id, name, host_address, username, created_at) \
             VALUES ('host-0', 'Jump', 'jump.example.test', 'ops', 1700000000000)",
            [],
        )
        .expect("insert jump host");
        conn.execute(
            "INSERT INTO hosts (id, name, host_address, port, username, auth_method, private_key_path, group_id, tags, \
             created_at, last_connected_at, default_path_ssh, default_path_sftp, pin_to_top, sudo_password_set, \
             keep_alive_interval, keep_alive_tries, sort_order, tunnels, startup_snippet_id, startup_snippet_mode, \
             credential_id, jump_host_id, notes, icon, block_agent_access) \
             VALUES ('host-1', 'Build box', 'build.example.test', 2222, 'deploy', 'key', '/keys/host', 'group-1', 'prod,eu', \
             1700000000000, 1700000001000, '/home/deploy', '/srv', 1, 1, 30, 5, 7, '[]', 'snippet-1', 'before', \
             'cred-1', 'host-0', 'note', 'server', 1)",
            [],
        )
        .expect("insert host");

        let host = row_by_column(&conn, "SELECT * FROM hosts WHERE id = 'host-1'");
        let expected_host = [
            ("id", Value::Text("host-1".into())),
            ("name", Value::Text("Build box".into())),
            ("host_address", Value::Text("build.example.test".into())),
            ("port", Value::Integer(2222)),
            ("username", Value::Text("deploy".into())),
            ("auth_method", Value::Text("key".into())),
            ("private_key_path", Value::Text("/keys/host".into())),
            ("group_id", Value::Text("group-1".into())),
            ("tags", Value::Text("prod,eu".into())),
            ("created_at", Value::Integer(1700000000000)),
            ("last_connected_at", Value::Integer(1700000001000)),
            ("default_path_ssh", Value::Text("/home/deploy".into())),
            ("default_path_sftp", Value::Text("/srv".into())),
            ("pin_to_top", Value::Integer(1)),
            ("sudo_password_set", Value::Integer(1)),
            ("keep_alive_interval", Value::Integer(30)),
            ("keep_alive_tries", Value::Integer(5)),
            ("sort_order", Value::Integer(7)),
            ("tunnels", Value::Text("[]".into())),
            ("startup_snippet_id", Value::Text("snippet-1".into())),
            ("startup_snippet_mode", Value::Text("before".into())),
            ("credential_id", Value::Text("cred-1".into())),
            ("jump_host_id", Value::Text("host-0".into())),
            ("notes", Value::Text("note".into())),
            ("icon", Value::Text("server".into())),
            ("block_agent_access", Value::Integer(1)),
        ];
        assert_eq!(host.len(), expected_host.len(), "hosts column count");
        for (column, value) in expected_host {
            assert_eq!(host.get(column), Some(&value), "hosts.{column}");
        }

        let credential = row_by_column(&conn, "SELECT * FROM credentials WHERE id = 'cred-1'");
        let expected_credential = [
            ("id", Value::Text("cred-1".into())),
            ("name", Value::Text("Deploy key".into())),
            ("cred_type", Value::Text("key".into())),
            ("key_path", Value::Text("/keys/deploy".into())),
            ("key_type", Value::Text("ed25519".into())),
            ("public_key", Value::Text("ssh-ed25519 AAAA".into())),
            ("has_secret", Value::Integer(1)),
            ("created_at", Value::Integer(1700000000000)),
        ];
        assert_eq!(
            credential.len(),
            expected_credential.len(),
            "credentials column count"
        );
        for (column, value) in expected_credential {
            assert_eq!(credential.get(column), Some(&value), "credentials.{column}");
        }
    }

    #[test]
    fn initializes_all_shared_tables() {
        let unique = uuid::Uuid::new_v4();
        let dir = std::env::temp_dir().join(format!("labonair-persistence-{unique}"));

        let conn = initialize_database(dir.clone()).expect("database initializes");
        let count: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name IN ('groups', 'hosts', 'credentials', 'snippet_groups', 'snippets')",
                [],
                |row| row.get(0),
            )
            .expect("table query");
        assert_eq!(count, 5);

        std::fs::remove_dir_all(dir).expect("cleanup test database");
    }

    #[test]
    fn in_memory_database_has_the_shared_schema() {
        let conn = initialize_in_memory_database().expect("database initializes");
        let count: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name IN ('groups', 'hosts', 'credentials', 'snippet_groups', 'snippets')",
                [],
                |row| row.get(0),
            )
            .expect("table query");
        assert_eq!(count, 5);
    }
}
