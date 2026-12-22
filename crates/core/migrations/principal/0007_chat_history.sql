-- A release chat's current join, and the join under which each message
-- was delivered. Existing entries have no proof and stay membership-only.
ALTER TABLE memberships ADD COLUMN chat_grant INTEGER;
ALTER TABLE search_entries ADD COLUMN chat_grant INTEGER;
