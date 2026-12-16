-- Registry, step 25: MCP clients' OAuth (fragment_core::oauth; docs/api.md,
-- "Connecting an MCP client"). A key's label (a connection's: its client's
-- name); the clients that registered, one no one said yes to swept after a
-- day; the codes waiting for their token; each connection's key, its
-- client, whether it may change things and its secret, sealed; and the
-- connection's tokens, each kept as its SHA-256 alone.
ALTER TABLE keys ADD COLUMN label TEXT;
CREATE TABLE IF NOT EXISTS oauth_clients (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, redirect_uris TEXT NOT NULL, created_at INTEGER NOT NULL, used_at INTEGER);
CREATE INDEX IF NOT EXISTS oauth_clients_unused ON oauth_clients (created_at) WHERE used_at IS NULL;
CREATE TABLE IF NOT EXISTS oauth_codes (
  hash TEXT PRIMARY KEY, client TEXT NOT NULL, identity TEXT NOT NULL, redirect_uri TEXT NOT NULL,
  challenge TEXT NOT NULL, write INTEGER NOT NULL, created_at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS oauth_codes_created ON oauth_codes (created_at);
CREATE TABLE IF NOT EXISTS client_keys (
  key TEXT PRIMARY KEY, client TEXT NOT NULL, write INTEGER NOT NULL, sealed TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS client_tokens (
  hash TEXT PRIMARY KEY, key TEXT NOT NULL, refresh INTEGER NOT NULL, expires_at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS client_tokens_key ON client_tokens (key);
CREATE INDEX IF NOT EXISTS client_tokens_expires ON client_tokens (expires_at);
