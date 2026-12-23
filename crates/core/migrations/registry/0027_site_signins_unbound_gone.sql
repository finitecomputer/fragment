-- Registry, step 27: every sign-in row names its life (step 20), and the
-- binding of the rows from before lives were kept is done (production's
-- log stopped saying it had any left). A row still naming none acts for
-- no life (`fragment_core::site_signin::its_life`), so it goes, and with
-- it the indexes that found such rows and the lives count no code reads
-- (step 17).
DELETE FROM sessions WHERE fragment IS NOT NULL AND life IS NULL;
DELETE FROM redemptions WHERE life IS NULL;
DELETE FROM consents WHERE life IS NULL;
DROP INDEX IF EXISTS sessions_unbound;
DROP INDEX IF EXISTS redemptions_unbound;
DROP INDEX IF EXISTS consents_unbound;
DROP TABLE IF EXISTS site_lives;
