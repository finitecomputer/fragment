-- Vault, step 5: a secret's value may hold a space inside where its place
-- carries one (FIN-1144: a header, or a half of basic auth). The release
-- before places only a value with none: its swap's release assertion ends
-- a request that fills such a value. This step makes the release that
-- keeps them forward only (docs/MODEL.md, Schemas): an object that took it
-- refuses the older code, and a failed deploy is never rolled back across
-- it (xtask/src/rollout.rs `eligible`). It changes no table: the statement
-- touches no row.
UPDATE secrets SET secret = secret WHERE 0;
