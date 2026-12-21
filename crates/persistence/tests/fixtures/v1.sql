CREATE TABLE groups (id TEXT PRIMARY KEY, name TEXT NOT NULL, icon TEXT, color TEXT, created_at INTEGER NOT NULL);
CREATE TABLE hosts (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, host_address TEXT NOT NULL,
    port INTEGER NOT NULL DEFAULT 22, username TEXT NOT NULL,
    auth_method TEXT NOT NULL DEFAULT 'password', private_key_path TEXT,
    group_id TEXT REFERENCES groups(id) ON DELETE SET NULL, tags TEXT,
    created_at INTEGER NOT NULL, last_connected_at INTEGER
);
INSERT INTO hosts (id, name, host_address, username, created_at) VALUES ('h1', 'prod', 'example.org', 'root', 1);
