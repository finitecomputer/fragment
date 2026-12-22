-- Closing a grant freezes its unsent chat interval before channel_leave
-- removes the join. No copies of message text, and no row for a member
-- already caught up. The index outbox retries the pending intervals.
CREATE TABLE IF NOT EXISTS chat_departures (
  grant_id INTEGER PRIMARY KEY, principal TEXT NOT NULL, first_n INTEGER NOT NULL, last_n INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS chat_departures_person ON chat_departures (principal, grant_id);
CREATE TRIGGER IF NOT EXISTS close_chat_grant BEFORE DELETE ON members
WHEN json_extract((SELECT value FROM meta WHERE key = 'face'), '$.chatRelease') = 1 BEGIN
  INSERT INTO chat_departures (grant_id, principal, first_n, last_n)
    SELECT j.version, old.principal, MIN(l.n), MAX(l.n)
    FROM channel_joins j JOIN search_outbox o USING (principal)
    JOIN search_log l ON l.n > o.sent AND l.channel = 'chat' AND l.seq > json_extract(j.heads, '$.chat')
    WHERE j.principal = old.principal GROUP BY j.version;
END;
