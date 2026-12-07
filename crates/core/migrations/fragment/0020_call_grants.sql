-- Fragment, step 19: per-target cross-fragment invoke grants (`job.invoke`,
-- FIN-1121). This fragment's owner explicitly grants this fragment permission
-- to invoke `op` on `target`, bound to `target_life` (the target's npub at
-- grant time, so a recreated fragment under the same name inherits nothing).
CREATE TABLE IF NOT EXISTS call_grants (
  target TEXT NOT NULL,
  op TEXT NOT NULL,
  target_life TEXT NOT NULL,
  granted_by TEXT NOT NULL,
  granted_at INTEGER NOT NULL,
  PRIMARY KEY (target, op)
);
