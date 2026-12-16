-- A fragment's sign-in rows name the life they are its (crates/core/src/
-- site_signin.rs): its npub, as a Vault grant and a request for access
-- name theirs. A row acts only for its own life. Rows from before name
-- none; the registry binds each to the life holding its name once
-- (registry/signin.rs `bind_lives`), found by these indexes, which hold
-- only rows not yet bound and empty as it goes.
ALTER TABLE sessions ADD COLUMN life TEXT;
ALTER TABLE redemptions ADD COLUMN life TEXT;
ALTER TABLE consents ADD COLUMN life TEXT;
CREATE INDEX sessions_unbound ON sessions (fragment) WHERE fragment IS NOT NULL AND life IS NULL;
CREATE INDEX redemptions_unbound ON redemptions (fragment) WHERE life IS NULL;
CREATE INDEX consents_unbound ON consents (fragment) WHERE life IS NULL;
