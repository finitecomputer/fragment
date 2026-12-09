-- Fragment, step 21: an agent's wake subscription names its agent's
-- fragment (`agent:<name>`, cell/src/runs_on.rs), where one named the
-- computer it woke (`computer:<id>`). The release before reads such a URL
-- as a receiver's, and queues each record to it, which no one takes. This
-- step makes the release that writes them forward only (docs/MODEL.md,
-- Schemas): an object that took it refuses the older code, and a failed
-- deploy is never rolled back across it (xtask/src/rollout.rs
-- `eligible`). It changes no table: the statement touches no row.
UPDATE subs SET url = url WHERE 0;
