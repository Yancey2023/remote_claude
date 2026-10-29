CREATE TABLE IF NOT EXISTS users (
  id TEXT PRIMARY KEY NOT NULL, username TEXT NOT NULL UNIQUE,
  password_hash TEXT NOT NULL, role TEXT NOT NULL DEFAULT 'User',
  enabled INTEGER NOT NULL DEFAULT 1, created_at INTEGER NOT NULL,
  token_version INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS devices (
  id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL,
  version TEXT NOT NULL DEFAULT '0.1.0', online INTEGER NOT NULL DEFAULT 0,
  busy INTEGER NOT NULL DEFAULT 0, last_seen INTEGER NOT NULL DEFAULT 0,
  registered_at INTEGER NOT NULL DEFAULT 0, user_id TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS sessions (
  id TEXT PRIMARY KEY NOT NULL, device_id TEXT NOT NULL, user_id TEXT NOT NULL,
  created_at INTEGER NOT NULL, closed INTEGER NOT NULL DEFAULT 0, cwd TEXT
);
CREATE TABLE IF NOT EXISTS client_tokens (
  token TEXT PRIMARY KEY NOT NULL, created_at INTEGER NOT NULL,
  user_id TEXT NOT NULL, device_id TEXT
);
CREATE INDEX IF NOT EXISTS devices_owner ON devices(user_id);
CREATE INDEX IF NOT EXISTS sessions_owner_open ON sessions(user_id, closed);
CREATE INDEX IF NOT EXISTS sessions_device ON sessions(device_id, closed);
CREATE INDEX IF NOT EXISTS client_tokens_owner ON client_tokens(user_id);
