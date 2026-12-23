-- Answers name one offer. A waiting offer from before this step gets
-- its own id too, distinct from every future offer for the same app.
ALTER TABLE moves_waiting ADD COLUMN id TEXT;
UPDATE moves_waiting SET id = 'prior-' || fragment;
CREATE UNIQUE INDEX IF NOT EXISTS moves_waiting_id ON moves_waiting (id);

-- A member's offer to their org ends with their membership, however
-- they leave. A stale notice can no longer accept it.
CREATE TRIGGER IF NOT EXISTS end_member_moves AFTER DELETE ON org_members WHEN old.person IS NOT NULL BEGIN
    DELETE FROM moves_waiting WHERE offered_by = old.person AND to_owner = 'org:' || old.org;
END;
