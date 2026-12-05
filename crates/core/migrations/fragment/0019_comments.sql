-- Fragment, step 19: comments on its pages (FIN-205; docs/api.md,
-- Comments). A first comment points at an element (`target`, the picker's
-- JSON) on the live deploy its page showed (`live`); a reply hangs on its
-- thread's first comment (`reply_to`). A thread is resolved on its first
-- comment (`resolved_at`, `resolved_by`); a delete is real, a first
-- comment's taking its replies.
CREATE TABLE IF NOT EXISTS comments (
  id INTEGER PRIMARY KEY AUTOINCREMENT, reply_to INTEGER, author TEXT NOT NULL, body TEXT NOT NULL, target TEXT, live TEXT, created_at INTEGER NOT NULL, resolved_at INTEGER, resolved_by TEXT);
CREATE INDEX IF NOT EXISTS comments_thread ON comments (reply_to);
