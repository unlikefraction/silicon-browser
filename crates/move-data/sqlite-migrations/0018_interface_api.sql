-- A create request remembered by its Idempotency-Key, so that repeating it returns the
-- first result. Keys and requests are stored as digests and forgotten after a day.
CREATE TABLE create_keys (
    actor_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('profile', 'session')),
    key_digest TEXT NOT NULL,
    request_digest TEXT NOT NULL,
    resource_id TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (actor_id, kind, key_digest)
) WITHOUT ROWID;
CREATE INDEX create_keys_created ON create_keys (created_at);
CREATE INDEX create_keys_resource ON create_keys (resource_id);

-- Lists start from what the viewer may see.
CREATE INDEX session_participants_actor ON session_participants (actor_id, session_id);
CREATE INDEX sessions_profile ON sessions (profile_id);
