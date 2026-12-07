-- Optional owner-chosen nicknames and default account per multi-account
-- connection (FIN-184): kept by Pipes account id (`data_installation_…`),
-- cleared on disconnect and account wipe.
CREATE TABLE connection_account_nicknames (
  issuer TEXT NOT NULL, subject TEXT NOT NULL, provider TEXT NOT NULL,
  account TEXT NOT NULL, nickname TEXT NOT NULL, updated_at INTEGER NOT NULL,
  PRIMARY KEY (issuer, subject, provider, account));
CREATE TABLE connection_account_defaults (
  issuer TEXT NOT NULL, subject TEXT NOT NULL, provider TEXT NOT NULL,
  account TEXT NOT NULL, updated_at INTEGER NOT NULL,
  PRIMARY KEY (issuer, subject, provider));
