-- Pending webhook turns belong to the agent fragment, never a browser.
-- The cause is unique for the lifetime of the connection. A callback
-- may supply text once and never chooses a destination.
CREATE TABLE cloud_turns (
  seq INTEGER PRIMARY KEY,
  due INTEGER NOT NULL,
  proof TEXT UNIQUE,
  reply TEXT
);
CREATE INDEX cloud_turns_due ON cloud_turns(due);
