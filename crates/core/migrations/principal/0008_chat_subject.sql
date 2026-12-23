-- A delivered message can retain its explicit subject across a rename.
ALTER TABLE search_entries ADD COLUMN subject TEXT;
CREATE INDEX IF NOT EXISTS search_entries_subject ON search_entries (subject, at, id) WHERE subject IS NOT NULL;
