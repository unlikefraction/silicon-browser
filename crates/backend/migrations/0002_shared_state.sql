-- What the running copies of the server share with each other. Every row here is short-lived: losing one
-- costs a few seconds, never a record. Times are the database's own, so the clocks of the copies do not matter.

-- The one copy which keeps the control connection to a session's browser, and whether its pages have
-- their language. A copy which stops renewing loses the session to another one.
CREATE TABLE language_keepers (
    session_id TEXT COLLATE "C" PRIMARY KEY,
    holder TEXT COLLATE "C" NOT NULL,
    lease_until TIMESTAMPTZ NOT NULL,
    ready_at TIMESTAMPTZ
);

-- Timed work which one copy does for all.
CREATE TABLE work_leases (
    name TEXT COLLATE "C" PRIMARY KEY,
    holder TEXT COLLATE "C" NOT NULL,
    lease_until TIMESTAMPTZ NOT NULL
);

-- Requests to the search provider in the last minute, because its limits count for all copies together.
-- key_digest is a SHA-256 of the provider key, never the key.
CREATE TABLE provider_quota_charges (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    key_digest TEXT COLLATE "C" NOT NULL,
    kind TEXT COLLATE "C" NOT NULL CHECK (kind IN ('search', 'fetch')),
    units BIGINT NOT NULL CHECK (units > 0),
    charged_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX provider_quota_charges_recent ON provider_quota_charges (kind, key_digest, charged_at);

-- A key which the provider told us to leave alone for a while.
CREATE TABLE provider_quota_blocks (
    key_digest TEXT COLLATE "C" NOT NULL,
    kind TEXT COLLATE "C" NOT NULL CHECK (kind IN ('search', 'fetch')),
    blocked_until TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (key_digest, kind)
);
