-- The compressed video in our own storage: when it was stored, and who asked for it back
-- from the archive. `restored_until` is set once the archive has handed out a copy.
ALTER TABLE recordings ADD COLUMN stored_at TEXT;
ALTER TABLE recordings ADD COLUMN requested_at TEXT;
ALTER TABLE recordings ADD COLUMN requested_by TEXT;
ALTER TABLE recordings ADD COLUMN restored_until TEXT;
CREATE INDEX recordings_requested ON recordings (requested_at) WHERE requested_at IS NOT NULL AND restored_until IS NULL;
CREATE INDEX recordings_stored ON recordings (stored_at) WHERE stored_at IS NOT NULL AND status <> 'trashed';
