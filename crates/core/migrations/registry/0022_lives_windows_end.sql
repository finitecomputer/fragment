-- Registry, step 22: the windows that bound what was kept before lives
-- end (steps 20 and 21). Every deployment ran the release with both, and
-- its log said both were done, before this one: a sign-in row that still
-- names no life acts for none now, so it goes, as do the indexes that
-- found such rows, the count of a name's lives no release has read since
-- step 20 (`site_lives`, step 17), and the Vault binding's place
-- (`vault_binds`).
--
-- Forward only: an object that took it refuses the older code
-- (docs/MODEL.md, Schemas), and a failed deploy is never rolled back
-- across it (xtask/src/rollout.rs `eligible`).
DELETE FROM sessions WHERE fragment IS NOT NULL AND life IS NULL;
DELETE FROM redemptions WHERE life IS NULL;
DELETE FROM consents WHERE life IS NULL;
DROP INDEX sessions_unbound;
DROP INDEX redemptions_unbound;
DROP INDEX consents_unbound;
DROP TABLE site_lives;
DROP TABLE vault_binds;
