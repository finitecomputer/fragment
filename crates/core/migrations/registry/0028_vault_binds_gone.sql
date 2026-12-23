-- Registry, step 28: the sweep that asked every person's Vault to bind its
-- grants from before lives were kept is done (production's log stopped
-- saying it ran), so its place goes (step 21). A grant naming no life is
-- used by none (`fragment_core::vault::life_use`).
DROP TABLE IF EXISTS vault_binds;
