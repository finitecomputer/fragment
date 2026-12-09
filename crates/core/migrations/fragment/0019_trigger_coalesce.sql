-- Fragment, step 19: a channel trigger may coalesce bursts (`coalesce = 1`)
-- when its job drains records through a durable cursor instead of needing
-- one run per record (FIN-1116). Existing rows default to 0 (per-record).
ALTER TABLE code_triggers ADD COLUMN coalesce INTEGER NOT NULL DEFAULT 0;
