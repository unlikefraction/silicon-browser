-- Current public handles are display labels only, never authorization aliases.
CREATE TABLE accounts_handle_labels (
 org_id TEXT NOT NULL,
 account_uuid TEXT NOT NULL,
 public_id TEXT,
 kind TEXT NOT NULL CHECK (kind IN ('carbon', 'silicon')),
 updated_at TEXT NOT NULL,
 PRIMARY KEY (org_id, account_uuid)
);
CREATE UNIQUE INDEX accounts_handle_labels_public_id
 ON accounts_handle_labels(org_id, public_id) WHERE public_id IS NOT NULL;
