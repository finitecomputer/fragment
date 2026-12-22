-- A person's grant and the app channels' last sequences in the same
-- statement as the join. A role update is not a join. The sequence
-- survives deleting even the last grant. One indexed seek per declared
-- channel, bounded by CHANNELS_MAX, independent of the size of the log.
CREATE TABLE IF NOT EXISTS channel_joins (
  version INTEGER PRIMARY KEY AUTOINCREMENT, principal TEXT NOT NULL UNIQUE, heads TEXT NOT NULL);
CREATE TRIGGER IF NOT EXISTS channel_join AFTER INSERT ON members WHEN new.kind = 'person' OR new.kind IS NULL BEGIN
  INSERT INTO channel_joins (principal, heads)
    SELECT new.principal, json_group_object(c.channel, COALESCE((SELECT MAX(seq) FROM records WHERE channel = c.channel), 0))
    FROM code_channels c WHERE c.read IN ('public', 'viewer');
END;
CREATE TRIGGER IF NOT EXISTS channel_leave AFTER DELETE ON members BEGIN
  DELETE FROM channel_joins WHERE principal = old.principal;
END;
-- For existing members the earliest provable boundary is the upgrade.
-- Older rows can lack a kind. The registry confirms the caller is a
-- person at lookup, even before their membership row has been repaired.
INSERT INTO channel_joins (principal, heads) SELECT principal, snapshot.heads FROM members CROSS JOIN (SELECT json_group_object(c.channel, COALESCE((SELECT MAX(seq) FROM records WHERE channel = c.channel), 0)) AS heads FROM code_channels c WHERE c.read IN ('public', 'viewer')) snapshot WHERE kind = 'person' OR kind IS NULL;
