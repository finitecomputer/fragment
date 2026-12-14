-- Every person's Vault is asked, once, to bind its grants from before
-- lives were kept to the life holding each name (registry/vaults.rs,
-- vault.rs `bind_all`): where that sweep has got to, the npub of the last
-- person asked, from none. Its row goes once every person was asked.
-- Transitional: a later step drops it, once production's sweep is done
-- (docs/technical-debt-ledger.md, "Vault grants from before lives were
-- kept").
CREATE TABLE vault_binds (
  one INTEGER PRIMARY KEY CHECK (one = 1), after TEXT NOT NULL);
INSERT INTO vault_binds (one, after) VALUES (1, '');
