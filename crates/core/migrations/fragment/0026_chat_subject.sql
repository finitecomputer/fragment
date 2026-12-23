-- Only checked links are indexed. Older message bodies confer no identity.
ALTER TABLE search_log ADD COLUMN subject TEXT;
CREATE INDEX IF NOT EXISTS search_log_subject ON search_log (channel, seq) WHERE subject IS NOT NULL;
