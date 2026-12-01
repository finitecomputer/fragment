-- Migrations, step 8: an opened import that goes quiet is asked again
-- (FIN-868): its deadline is an hour after its agent last read its stage
-- (`progress_ms`, or its routine's `routine_ms`), within its day
-- (`fragment_core::migrations::Move::deadline`, `QUIET_MS`), where the
-- release before kept its day's end alone. Each such row that release
-- stored is given it here, so an import already quiet as this deploys is
-- asked again at once, not held at its day's end. That release ignores
-- `progress_ms` while importing, so it never wrote one there.
--
-- And it must not run on these rows (Codex on this step's PR): its
-- supervisor finds one due, computes its day's end, changes nothing, and
-- arms its alarm at once again, over and over. So this release is forward
-- only (docs/MODEL.md, Schemas): the object that took this step refuses
-- the older code, and a failed deploy is never rolled back across it.
UPDATE moves
SET deadline_ms = MIN(COALESCE(MAX(progress_ms, routine_ms), routine_ms, since_ms) + 3600000, since_ms + 86400000)
WHERE state = 'importing' AND opened = 1;
