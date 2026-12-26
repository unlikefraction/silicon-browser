-- The whole database, as the SQLite releases left it (crates/move-data/sqlite-migrations, 1 to 19).
--
-- crates/move-data copies every table row by row and compares both sides, so tables and columns keep their
-- names, and values keep their form: times stay RFC 3339 text or whole numbers, flags stay 0 and 1.
-- COLLATE "C" compares text byte by byte, as SQLite does. Times and ids are ordered by it.
-- New tables belong in a new file. This one must not change after its first release.

CREATE TABLE profiles (
    id TEXT COLLATE "C" PRIMARY KEY,
    org_id TEXT COLLATE "C" NOT NULL,
    name TEXT COLLATE "C" NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    provider_profile_id TEXT COLLATE "C" NOT NULL UNIQUE,
    fingerprint TEXT COLLATE "C" NOT NULL UNIQUE,
    location TEXT COLLATE "C" NOT NULL CHECK (length(location) = 2),
    access_json TEXT COLLATE "C" NOT NULL,
    owner_id TEXT COLLATE "C" NOT NULL,
    status TEXT COLLATE "C" NOT NULL DEFAULT 'active' CHECK (status IN ('provisioning', 'active', 'ended', 'failed')),
    created_at TEXT COLLATE "C" NOT NULL,
    ended_at TEXT COLLATE "C",
    end_note TEXT COLLATE "C"
);

CREATE TABLE identity_projection (
    org_id TEXT COLLATE "C" NOT NULL,
    principal_id TEXT COLLATE "C" NOT NULL,
    public_id TEXT COLLATE "C" NOT NULL,
    kind TEXT COLLATE "C" NOT NULL CHECK (kind IN ('carbon', 'silicon')),
    updated_at TEXT COLLATE "C" NOT NULL,
    PRIMARY KEY (org_id, principal_id),
    UNIQUE (org_id, public_id)
);

CREATE TABLE sessions (
    id TEXT COLLATE "C" PRIMARY KEY,
    org_id TEXT COLLATE "C" NOT NULL,
    profile_id TEXT COLLATE "C" REFERENCES profiles(id),
    provider_session_id TEXT COLLATE "C" UNIQUE,
    started_by TEXT COLLATE "C" NOT NULL,
    started_by_kind TEXT COLLATE "C" NOT NULL CHECK (started_by_kind IN ('carbon', 'silicon')),
    name TEXT COLLATE "C" NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    description TEXT COLLATE "C" NOT NULL CHECK (length(description) BETWEEN 1 AND 2000),
    status TEXT COLLATE "C" NOT NULL DEFAULT 'starting' CHECK (status IN ('starting', 'active', 'ending', 'ended', 'expired', 'failed')),
    started_at TEXT COLLATE "C" NOT NULL,
    expires_at TEXT COLLATE "C" NOT NULL,
    ended_at TEXT COLLATE "C",
    end_note TEXT COLLATE "C",
    provider_cdp_url_enc TEXT COLLATE "C",
    provider_live_url_enc TEXT COLLATE "C",
    provider_recording_url_enc TEXT COLLATE "C",
    stop_lease_id TEXT COLLATE "C",
    stop_lease_until TEXT COLLATE "C",
    delivery_principal_id TEXT COLLATE "C",
    delivery_membership_id TEXT COLLATE "C",
    delivery_destination_org TEXT COLLATE "C",
    delivery_destination_actor TEXT COLLATE "C",
    language TEXT COLLATE "C"
);

CREATE TABLE session_participants (
    session_id TEXT COLLATE "C" NOT NULL REFERENCES sessions(id),
    actor_id TEXT COLLATE "C" NOT NULL,
    role TEXT COLLATE "C" NOT NULL CHECK (role IN ('initiator', 'runner', 'viewer')),
    first_seen_at TEXT COLLATE "C" NOT NULL,
    PRIMARY KEY (session_id, actor_id, role)
);

CREATE TABLE commands (
    session_id TEXT COLLATE "C" NOT NULL REFERENCES sessions(id),
    sequence BIGINT NOT NULL,
    actor_id TEXT COLLATE "C" NOT NULL,
    command_enc TEXT COLLATE "C" NOT NULL,
    started_at TEXT COLLATE "C" NOT NULL,
    ended_at TEXT COLLATE "C",
    exit_code BIGINT,
    delivery_actor_id TEXT COLLATE "C",
    PRIMARY KEY (session_id, sequence)
);

CREATE TABLE recordings (
    session_id TEXT COLLATE "C" PRIMARY KEY REFERENCES sessions(id),
    owner_id TEXT COLLATE "C" NOT NULL,
    status TEXT COLLATE "C" NOT NULL DEFAULT 'recording' CHECK (status IN ('recording', 'pending', 'available', 'trashed', 'failed')),
    artifact_path TEXT COLLATE "C" NOT NULL,
    briefcase_url_enc TEXT COLLATE "C",
    duration_ms BIGINT,
    size_bytes BIGINT,
    trashed_at TEXT COLLATE "C",
    purge_after TEXT COLLATE "C",
    stored_at TEXT COLLATE "C",
    requested_at TEXT COLLATE "C",
    requested_by TEXT COLLATE "C",
    restored_until TEXT COLLATE "C"
);

CREATE TABLE usage (
    session_id TEXT COLLATE "C" PRIMARY KEY REFERENCES sessions(id),
    browser_millis BIGINT NOT NULL DEFAULT 0 CHECK (browser_millis >= 0),
    proxy_bytes_in BIGINT CHECK (proxy_bytes_in IS NULL OR proxy_bytes_in >= 0),
    proxy_bytes_out BIGINT CHECK (proxy_bytes_out IS NULL OR proxy_bytes_out >= 0),
    proxy_bytes_unclassified BIGINT CHECK (proxy_bytes_unclassified IS NULL OR proxy_bytes_unclassified >= 0),
    proxy_megabytes TEXT COLLATE "C",
    browser_cost TEXT COLLATE "C" NOT NULL DEFAULT '0',
    proxy_cost TEXT COLLATE "C" NOT NULL DEFAULT '0',
    currency TEXT COLLATE "C" NOT NULL DEFAULT 'USD',
    sampled_at TEXT COLLATE "C" NOT NULL
);

CREATE TABLE outbox (
    id TEXT COLLATE "C" PRIMARY KEY,
    event_type TEXT COLLATE "C" NOT NULL,
    payload_json TEXT COLLATE "C" NOT NULL,
    attempts BIGINT NOT NULL DEFAULT 0,
    next_attempt_at TEXT COLLATE "C" NOT NULL,
    created_at TEXT COLLATE "C" NOT NULL,
    done_at TEXT COLLATE "C"
);

CREATE TABLE discovery_log (
    id TEXT COLLATE "C" PRIMARY KEY,
    org_id TEXT COLLATE "C" NOT NULL,
    actor_id TEXT COLLATE "C" NOT NULL,
    kind TEXT COLLATE "C" NOT NULL CHECK (kind IN ('search', 'fetch')),
    purpose TEXT COLLATE "C" NOT NULL,
    item_count BIGINT NOT NULL,
    created_at TEXT COLLATE "C" NOT NULL
);

CREATE TABLE delivery_credentials (
    id TEXT COLLATE "C" PRIMARY KEY,
    org_id TEXT COLLATE "C" NOT NULL,
    actor_id TEXT COLLATE "C" NOT NULL,
    principal_id TEXT COLLATE "C" NOT NULL,
    membership_id TEXT COLLATE "C" NOT NULL,
    actor_kind TEXT COLLATE "C" NOT NULL,
    enabled BIGINT NOT NULL CHECK(enabled IN (0,1)),
    state TEXT COLLATE "C" NOT NULL,
    operation TEXT COLLATE "C",
    mutation_key TEXT COLLATE "C",
    enrollment_digest TEXT COLLATE "C" NOT NULL,
    encrypted_payload TEXT COLLATE "C" NOT NULL,
    access_expires_at BIGINT NOT NULL DEFAULT 0,
    lease_owner TEXT COLLATE "C",
    lease_until BIGINT NOT NULL DEFAULT 0,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL
);

CREATE TABLE recording_artifacts (
    session_id TEXT COLLATE "C" NOT NULL REFERENCES sessions(id),
    kind TEXT COLLATE "C" NOT NULL CHECK (kind IN ('video', 'commands')),
    state TEXT COLLATE "C" NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'working', 'uploading', 'complete', 'failed')),
    attempts BIGINT NOT NULL DEFAULT 0,
    next_attempt_at TEXT COLLATE "C" NOT NULL,
    lease_id TEXT COLLATE "C",
    lease_until TEXT COLLATE "C",
    body_sha256 TEXT COLLATE "C",
    size_bytes BIGINT CHECK (size_bytes IS NULL OR size_bytes >= 0),
    entry_id TEXT COLLATE "C",
    artifact_path TEXT COLLATE "C",
    receipt_url_enc TEXT COLLATE "C",
    last_error TEXT COLLATE "C",
    completed_at TEXT COLLATE "C",
    storage_org_id TEXT COLLATE "C",
    storage_actor_id TEXT COLLATE "C",
    upload_operation_id TEXT COLLATE "C",
    PRIMARY KEY (session_id, kind)
);

CREATE TABLE command_reports (
    session_id TEXT COLLATE "C" NOT NULL REFERENCES sessions(id),
    command_id TEXT COLLATE "C" NOT NULL,
    actor_id TEXT COLLATE "C" NOT NULL,
    principal_id TEXT COLLATE "C" NOT NULL,
    payload_sha256 TEXT COLLATE "C" NOT NULL,
    sequence BIGINT,
    received_at TEXT COLLATE "C" NOT NULL,
    PRIMARY KEY(session_id, command_id)
);

CREATE TABLE iam_webhook_receipts (
    event_id TEXT COLLATE "C" PRIMARY KEY,
    event_type TEXT COLLATE "C" NOT NULL,
    aggregate_id TEXT COLLATE "C" NOT NULL,
    aggregate_version BIGINT NOT NULL,
    received_at TEXT COLLATE "C" NOT NULL
);

CREATE TABLE testing_environments (
    namespace TEXT COLLATE "C" PRIMARY KEY,
    environment_id TEXT COLLATE "C" NOT NULL,
    credentials TEXT COLLATE "C" NOT NULL
);

CREATE TABLE public_identifier_schema (
    singleton BIGINT PRIMARY KEY CHECK (singleton = 1),
    scope_key TEXT COLLATE "C" NOT NULL,
    mapping_json TEXT COLLATE "C"
);

CREATE TABLE recording_obo_authorizations (
    id TEXT COLLATE "C" PRIMARY KEY,
    org_id TEXT COLLATE "C" NOT NULL,
    principal_id TEXT COLLATE "C" NOT NULL,
    membership_id TEXT COLLATE "C" NOT NULL,
    actor_id TEXT COLLATE "C" NOT NULL,
    retry_key TEXT COLLATE "C" NOT NULL,
    request_cipher TEXT COLLATE "C" NOT NULL,
    state_cipher TEXT COLLATE "C" NOT NULL,
    state_digest TEXT COLLATE "C" NOT NULL,
    iam_id TEXT COLLATE "C",
    consent_url TEXT COLLATE "C",
    status TEXT COLLATE "C" NOT NULL DEFAULT 'pending',
    code_digest TEXT COLLATE "C",
    expires_at BIGINT NOT NULL,
    UNIQUE(org_id,principal_id,membership_id,retry_key)
);

CREATE TABLE recording_obo_grants (
    org_id TEXT COLLATE "C" NOT NULL,
    principal_id TEXT COLLATE "C" NOT NULL,
    membership_id TEXT COLLATE "C" NOT NULL,
    actor_id TEXT COLLATE "C" NOT NULL,
    tokens_cipher TEXT COLLATE "C" NOT NULL,
    credential_version TEXT COLLATE "C" NOT NULL DEFAULT '',
    enabled BIGINT NOT NULL DEFAULT 1,
    needs_auth BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY(org_id,principal_id,membership_id)
);

CREATE TABLE login_attempts (
    id TEXT COLLATE "C" PRIMARY KEY,
    identity_kind TEXT COLLATE "C" NOT NULL CHECK(identity_kind IN ('carbon','silicon')),
    state_digest TEXT COLLATE "C" NOT NULL,
    token_digest TEXT COLLATE "C",
    rejected BIGINT NOT NULL DEFAULT 0,
    expires_at BIGINT NOT NULL
);

CREATE TABLE accounts_login_attempts (
    id TEXT COLLATE "C" PRIMARY KEY,
    state_hash TEXT COLLATE "C" NOT NULL,
    code_verifier_enc TEXT COLLATE "C" NOT NULL,
    redirect_uri TEXT COLLATE "C" NOT NULL,
    expires_at BIGINT NOT NULL,
    claimed_at BIGINT
);

CREATE TABLE accounts_token_operations (
    token_digest TEXT COLLATE "C" PRIMARY KEY,
    operation TEXT COLLATE "C" NOT NULL,
    submitted_at BIGINT NOT NULL
);

CREATE TABLE accounts_webhook_receipts (
    event_id TEXT COLLATE "C" PRIMARY KEY,
    event_type TEXT COLLATE "C" NOT NULL,
    received_at TEXT COLLATE "C" NOT NULL
);

CREATE TABLE account_uuid_rekeys (
    old_uuid TEXT COLLATE "C" PRIMARY KEY,
    new_uuid TEXT COLLATE "C" NOT NULL UNIQUE,
    kind TEXT COLLATE "C" NOT NULL CHECK (kind IN ('carbon', 'silicon')),
    map_sha256 TEXT COLLATE "C" NOT NULL,
    migrated_at TEXT COLLATE "C" NOT NULL
);

CREATE TABLE account_uuid_cutover (
    singleton BIGINT PRIMARY KEY CHECK (singleton=1),
    map_sha256 TEXT COLLATE "C" NOT NULL,
    migrated_at TEXT COLLATE "C" NOT NULL
);

CREATE TABLE accounts_handle_labels (
    org_id TEXT COLLATE "C" NOT NULL,
    account_uuid TEXT COLLATE "C" NOT NULL,
    public_id TEXT COLLATE "C",
    kind TEXT COLLATE "C" NOT NULL CHECK (kind IN ('carbon', 'silicon')),
    updated_at TEXT COLLATE "C" NOT NULL,
    PRIMARY KEY (org_id, account_uuid)
);

CREATE TABLE create_keys (
    actor_id TEXT COLLATE "C" NOT NULL,
    kind TEXT COLLATE "C" NOT NULL CHECK (kind IN ('profile', 'session')),
    key_digest TEXT COLLATE "C" NOT NULL,
    request_digest TEXT COLLATE "C" NOT NULL,
    resource_id TEXT COLLATE "C" NOT NULL,
    created_at TEXT COLLATE "C" NOT NULL,
    PRIMARY KEY (actor_id, kind, key_digest)
);

CREATE TABLE accounts_issuer (
    id BIGINT PRIMARY KEY CHECK (id = 1),
    issuer TEXT COLLATE "C" NOT NULL
);

CREATE INDEX profiles_org_created ON profiles (org_id, created_at DESC);
CREATE UNIQUE INDEX one_live_session_per_profile ON sessions(profile_id) WHERE profile_id IS NOT NULL AND status IN ('starting', 'active', 'ending');
CREATE INDEX sessions_org_started ON sessions (org_id, started_at DESC);
CREATE INDEX sessions_expiry ON sessions (status, expires_at);
CREATE INDEX sessions_stop_lease ON sessions (status, expires_at, stop_lease_until);
CREATE INDEX outbox_pending ON outbox (next_attempt_at) WHERE done_at IS NULL;
CREATE UNIQUE INDEX delivery_enrollment_replay ON delivery_credentials(org_id, actor_id, enrollment_digest);
CREATE INDEX delivery_recovery ON delivery_credentials(operation, lease_until);
CREATE INDEX recording_artifacts_pending ON recording_artifacts (next_attempt_at, lease_until) WHERE state IN ('pending', 'working', 'uploading');
CREATE UNIQUE INDEX delivery_one_enabled_principal ON delivery_credentials(org_id, principal_id) WHERE enabled=1;
CREATE INDEX iam_webhook_received_at ON iam_webhook_receipts(received_at);
CREATE INDEX login_attempts_expiry ON login_attempts(expires_at);
CREATE INDEX accounts_login_expiry ON accounts_login_attempts(expires_at);
CREATE UNIQUE INDEX accounts_handle_labels_public_id ON accounts_handle_labels(org_id, public_id) WHERE public_id IS NOT NULL;
CREATE INDEX create_keys_created ON create_keys (created_at);
CREATE INDEX create_keys_resource ON create_keys (resource_id);
CREATE INDEX session_participants_actor ON session_participants (actor_id, session_id);
CREATE INDEX sessions_profile ON sessions (profile_id);
CREATE INDEX recordings_requested ON recordings (requested_at) WHERE requested_at IS NOT NULL AND restored_until IS NULL;
CREATE INDEX recordings_stored ON recordings (stored_at) WHERE stored_at IS NOT NULL AND status <> 'trashed';
