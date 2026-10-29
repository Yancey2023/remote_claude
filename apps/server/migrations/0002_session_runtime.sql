ALTER TABLE sessions ADD COLUMN program TEXT;
ALTER TABLE sessions ADD COLUMN state TEXT NOT NULL DEFAULT 'starting';
ALTER TABLE sessions ADD COLUMN request_id TEXT;
ALTER TABLE sessions ADD COLUMN last_sequence INTEGER NOT NULL DEFAULT 0;
CREATE UNIQUE INDEX sessions_request ON sessions(user_id, request_id) WHERE request_id IS NOT NULL;
