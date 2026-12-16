-- Agent mail belongs to this life of its fragment. One delivery, one
-- routine, one reply. The page cursor is local, the public id is random.
CREATE TABLE agent_mail (
    seq INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    delivery TEXT NOT NULL UNIQUE,
    message TEXT NOT NULL,
    queued INTEGER NOT NULL DEFAULT 0,
    state TEXT NOT NULL DEFAULT 'received',
    draft TEXT,
    sent_at INTEGER
);
