-- Fragment, step 19: per-run ephemeral output expiry (`runs.output_expires_at`).
-- When a job declared `ephemeral: true` starts, `output_expires_at` is set to 0
-- (marking the run ephemeral regardless of later manifest edits); when it
-- succeeds, `output_expires_at` is set to `finished_at + EPHEMERAL_JOB_OUTPUT_TTL_MS`
-- so the alarm scrubs `output` to NULL on time and `run_api` enforces initiator-only
-- access even if the operation is later changed or removed.
-- The partial index keeps alarm scheduling and scrubbing O(1) on fragments
-- without pending ephemeral outputs.
ALTER TABLE runs ADD COLUMN output_expires_at INTEGER;
CREATE INDEX runs_output_due ON runs (output_expires_at) WHERE output IS NOT NULL AND output_expires_at > 0;
