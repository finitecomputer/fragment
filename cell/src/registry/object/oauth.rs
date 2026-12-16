//! The Registry's MCP clients (calls.rs, "MCP clients"; their rules are
//! `fragment_core::oauth`'s): registrations, the codes a person's yes
//! makes, and each connection's key and tokens. A connection is a key on
//! its person's identity like any of theirs (`keys`, labelled with its
//! client's name and the host it sends them back to), whose secret is
//! sealed here for that key alone (`client_keys`), and whose tokens, kept
//! hashed (`client_tokens`), reach the platform's `/mcp` and nothing else.
//! Revoking the key (Settings, `fragment keys revoke`) ends them, and a
//! wipe deletes them with the person's keys (wipe.rs `end_access`).

use fragment_core::oauth::{self, TokenAsk};
use super::calls::{CliBegin, Connected, Connection, ConnectionAdded, OAuthClient, OAuthClientAnswer, OAuthCode, OAuthGrant, OAuthIssued, OAuthRegister, OAuthRegistered, OAuthTokens};
use super::signin::{fresh_token, sha};
use super::*;

/// A person's codes waiting at once, at most (the oldest go first): one
/// for each connect under way.
const CODES_PER_IDENTITY_MAX: i64 = 8;

/// A connection's live access tokens, at most: the newest, and the one
/// before it, which a request under way as its client refreshed may
/// still carry.
const ACCESS_PER_KEY_MAX: i64 = 2;

#[derive(Deserialize)]
struct ClientRow {
    name: String,
    /// A JSON array of strings.
    redirect_uris: String,
}

#[derive(Deserialize)]
struct CodeRow {
    client: String,
    identity: String,
    redirect_uri: String,
    challenge: String,
    write: i64,
    created_at: i64,
}

#[derive(Deserialize)]
struct SpentRow {
    key: String,
    expires_at: i64,
}

#[derive(Deserialize)]
struct ConnectionRow {
    client: String,
    revoked_at: Option<i64>,
}

/// An access token's connection, its key live.
#[derive(Deserialize)]
struct TokenRow {
    key: String,
    identity: String,
    write: i64,
    sealed: String,
}

#[derive(Deserialize)]
struct MadeRow {
    n: i64,
}

/// What a connection's key is called: its client's name, which the client
/// chose, and the host it sends its person back to, which it cannot.
fn label(name: &str, redirect_uri: &str) -> String {
    let host = Url::parse(redirect_uri).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    format!("{name} ({host})")
}

fn registration_ok(b: &OAuthRegister) -> bool {
    let named = !b.name.is_empty() && b.name.chars().count() <= oauth::CLIENT_NAME_MAX_CHARS && !b.name.chars().any(char::is_control);
    named && (1..=oauth::REDIRECT_URIS_MAX).contains(&b.redirect_uris.len()) && b.redirect_uris.iter().all(|u| oauth::redirect_ok(u))
}

fn invalid_grant(why: &str) -> CellResult<OAuthIssued> {
    Ok(OAuthIssued::InvalidGrant { why: why.to_string() })
}

impl RegistryCell {
    pub(super) async fn oauth_route(&self, path: &str, bytes: &[u8]) -> Option<CellResult<Response>> {
        Some(match path {
            OAuthRegister::PATH => reply::<OAuthRegister>(async { self.oauth_register(body(bytes)?).await }.await),
            OAuthClient::PATH => reply::<OAuthClient>(body(bytes).and_then(|b| self.oauth_client(b))),
            OAuthGrant::PATH => reply::<OAuthGrant>(async { self.oauth_grant(body(bytes)?).await }.await),
            OAuthTokens::PATH => reply::<OAuthTokens>(async { self.oauth_tokens(body(bytes)?).await }.await),
            Connected::PATH => reply::<Connected>(async { self.connected(body(bytes)?).await }.await),
            _ => return None,
        })
    }

    async fn oauth_register(&self, b: OAuthRegister) -> CellResult<OAuthRegistered> {
        if b.from.is_empty() || b.from.len() > CliBegin::FROM_MAX_BYTES {
            return Err(CellError::invalid("a registration names the address it came from"));
        }
        if !registration_ok(&b) {
            return Err(CellError::invalid("a registration as fragment_core::oauth reads one"));
        }
        let now = js::now_ms();
        if !self.cli_begins.borrow_mut().allow(&b.from, now) {
            return Err(CellError::new(ErrorCode::RateLimited, "too many registrations from here this minute: wait a minute, then connect again"));
        }
        self.sweep_by(now + oauth::UNUSED_CLIENT_MS).await?;
        let id = fresh_token();
        let uris = serde_json::to_string(&b.redirect_uris).map_err(|e| CellError::host(e.to_string()))?;
        let made = self
            .row::<MadeRow>(
                "INSERT INTO oauth_clients (id, name, redirect_uris, created_at) VALUES (?, ?, ?, ?) RETURNING rowid AS n",
                vec![id.as_str().into(), b.name.as_str().into(), uris.into(), SqlStorageValue::Integer(now)],
            )?
            .ok_or_else(|| CellError::host("a registration's insert answered no row"))?;
        // bounded: the newest `CLIENTS_MAX` no one said yes to (claude.ai
        // registers at each connect), and every one someone did. Each insert
        // looks at the one row it pushes past the cap, by its rowid: a rowid
        // is one more than the newest's, so every row is looked at once it
        // is `CLIENTS_MAX` behind, and a registration costs one lookup
        // however many connections were ever made.
        let cap = i64::try_from(oauth::CLIENTS_MAX).expect("the cap fits a rowid");
        self.exec("DELETE FROM oauth_clients WHERE rowid = ? AND used_at IS NULL", vec![SqlStorageValue::Integer(made.n - cap)])?;
        Ok(OAuthRegistered { client_id: id, created_at: now })
    }

    fn client(&self, client_id: &str) -> CellResult<Option<OAuthClientAnswer>> {
        if !oauth::token_ok(client_id) {
            return Ok(None);
        }
        let Some(row) = self.row::<ClientRow>("SELECT name, redirect_uris FROM oauth_clients WHERE id = ?", vec![client_id.into()])? else { return Ok(None) };
        let redirect_uris = serde_json::from_slice(row.redirect_uris.as_bytes()).map_err(|e| CellError::host(format!("oauth_clients.redirect_uris: {e}")))?;
        Ok(Some(OAuthClientAnswer { name: row.name, redirect_uris }))
    }

    fn oauth_client(&self, b: OAuthClient) -> CellResult<OAuthClientAnswer> {
        self.client(&b.client_id)?.ok_or_else(|| CellError::new(ErrorCode::NotFound, "no such client: connect again from the app that sent you"))
    }

    async fn oauth_grant(&self, b: OAuthGrant) -> CellResult<OAuthCode> {
        let now = js::now_ms();
        self.sweep_by(now + oauth::CODE_TTL_MS).await?;
        let who = self.live_session(&b.token, None, false)?.session.identity;
        if who.kind != IdentityKind::Person {
            return Err(CellError::new(ErrorCode::Forbidden, "only a person connects an MCP client"));
        }
        self.not_wiping(&who)?;
        if !oauth::challenge_ok(&b.challenge) {
            return Err(CellError::invalid("a code_challenge, S256"));
        }
        let client = self.oauth_client(OAuthClient { client_id: b.client_id.clone() })?;
        if !oauth::redirect_matches(&client.redirect_uris, &b.redirect_uri) {
            return Err(CellError::invalid("redirect_uri is not one its client registered"));
        }
        // the key its token makes will fit them (`insert_key`): said here,
        // where they see it, and not only to the client
        if self.count("SELECT COUNT(*) AS n FROM keys WHERE identity = ?", vec![who.id.as_str().into()])? >= limits::KEYS_PER_IDENTITY_MAX {
            return Err(CellError::invalid(format!(
                "Your account holds the most keys it may ({}, revoked ones included), so nothing more can connect to it.",
                limits::KEYS_PER_IDENTITY_MAX
            )));
        }
        let code = fresh_token();
        self.exec(
            "INSERT INTO oauth_codes (hash, client, identity, redirect_uri, challenge, write, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
            vec![
                sha(&code).into(),
                b.client_id.as_str().into(),
                who.id.as_str().into(),
                b.redirect_uri.as_str().into(),
                b.challenge.as_str().into(),
                SqlStorageValue::Integer(i64::from(b.write)),
                SqlStorageValue::Integer(now),
            ],
        )?;
        self.exec(
            "DELETE FROM oauth_codes WHERE rowid IN (SELECT rowid FROM oauth_codes WHERE identity = ? ORDER BY rowid DESC LIMIT -1 OFFSET ?)",
            vec![who.id.as_str().into(), SqlStorageValue::Integer(CODES_PER_IDENTITY_MAX)],
        )?;
        Ok(OAuthCode { code })
    }

    async fn oauth_tokens(&self, OAuthTokens(ask): OAuthTokens) -> CellResult<OAuthIssued> {
        match ask {
            TokenAsk::Code { code, verifier, client_id, redirect_uri } => self.spend_code(&code, &verifier, &client_id, &redirect_uri).await,
            TokenAsk::Refresh { refresh, client_id } => self.refresh(&refresh, &client_id).await,
        }
    }

    /// A code spent: its connection's key made and added to its person,
    /// and the key's first tokens. A code is tried once (RFC 6749, 4.1.2):
    /// it is gone whatever the answer.
    async fn spend_code(&self, code: &str, verifier: &str, client_id: &str, redirect_uri: &str) -> CellResult<OAuthIssued> {
        if !oauth::token_ok(code) {
            return invalid_grant("no such code: connect again");
        }
        // made before the code is read: sealing awaits, and the code's
        // check and its spending are one turn
        let (key, sealed) = crate::keys::connection_keypair(&self.env).await?;
        let now = js::now_ms();
        self.sweep_by(now + oauth::ACCESS_TTL_MS).await?;
        let spent = self.row::<CodeRow>(
            "DELETE FROM oauth_codes WHERE hash = ? RETURNING client, identity, redirect_uri, challenge, write, created_at",
            vec![sha(code).into()],
        )?;
        let Some(row) = spent else { return invalid_grant("this code is unknown or spent: connect again") };
        if row.created_at + oauth::CODE_TTL_MS <= now {
            return invalid_grant("this code expired: connect again");
        }
        if row.client != client_id || row.redirect_uri != redirect_uri {
            return invalid_grant("this code was sent to another client, or another redirect_uri");
        }
        if !oauth::verifier_matches(verifier, &row.challenge) {
            return invalid_grant("code_verifier is not the one its challenge was made from");
        }
        let Some(client) = self.client(client_id)? else { return Ok(OAuthIssued::InvalidClient { why: "no such client: connect again".into() }) };
        if self.wiping(&row.identity)? {
            return invalid_grant("this account is being wiped");
        }
        match self.insert_key(&row.identity, &key, &row.identity) {
            Ok(true) => {}
            Ok(false) => return Err(CellError::host("a connection's new key was its person's already")),
            // the most keys they may hold, since the code was granted
            Err(e) if e.code == ErrorCode::InvalidRequest => return Ok(OAuthIssued::InvalidGrant { why: e.message }),
            Err(e) => return Err(e),
        }
        let label = label(&client.name, &row.redirect_uri);
        let write = row.write != 0;
        self.exec("UPDATE keys SET label = ? WHERE key = ?", vec![label.as_str().into(), key.as_str().into()])?;
        self.exec(
            "INSERT INTO client_keys (key, client, write, sealed) VALUES (?, ?, ?, ?)",
            vec![key.as_str().into(), client_id.into(), SqlStorageValue::Integer(row.write), sealed.into()],
        )?;
        self.exec("UPDATE oauth_clients SET used_at = ? WHERE id = ?", vec![SqlStorageValue::Integer(now), client_id.into()])?;
        let (access, refresh) = self.issue(&key, now)?;
        let email = self.email_of(&row.identity)?;
        Ok(OAuthIssued::Tokens { access, refresh, added: Some(ConnectionAdded { key, label, write, email }) })
    }

    /// A refresh token spent, and replaced (RFC 9700, 2.2.2): one sent
    /// again is no good, and its connection stays as it was.
    async fn refresh(&self, refresh: &str, client_id: &str) -> CellResult<OAuthIssued> {
        if !oauth::token_ok(refresh) {
            return invalid_grant("no such refresh token: connect again");
        }
        let now = js::now_ms();
        self.sweep_by(now + oauth::ACCESS_TTL_MS).await?;
        let Some(spent) = self.row::<SpentRow>("DELETE FROM client_tokens WHERE hash = ? AND refresh = 1 RETURNING key, expires_at", vec![sha(refresh).into()])? else {
            return invalid_grant("this refresh token is unknown, or was replaced: connect again");
        };
        if spent.expires_at <= now {
            // its last way in, spent: the connection ends now, as the sweep would end it
            self.retire_key(&spent.key, now)?;
            return invalid_grant("this connection went unused too long: connect again");
        }
        let live = self.row::<ConnectionRow>("SELECT c.client, k.revoked_at FROM client_keys c JOIN keys k ON k.key = c.key WHERE c.key = ?", vec![spent.key.as_str().into()])?;
        match live {
            Some(c) if c.client == client_id && c.revoked_at.is_none() => {}
            Some(c) if c.client != client_id => return invalid_grant("this refresh token is another client's"),
            _ => return invalid_grant("this connection was revoked: connect again"),
        }
        let (access, refresh) = self.issue(&spent.key, now)?;
        Ok(OAuthIssued::Tokens { access, refresh, added: None })
    }

    /// A connection's new tokens, kept hashed: its newest access tokens
    /// alone (`ACCESS_PER_KEY_MAX`), and this one refresh token.
    fn issue(&self, key: &str, now: i64) -> CellResult<(String, String)> {
        let (access, refresh) = (fresh_token(), fresh_token());
        self.exec(
            "INSERT INTO client_tokens (hash, key, refresh, expires_at) VALUES (?, ?, 0, ?), (?, ?, 1, ?)",
            vec![
                sha(&access).into(),
                key.into(),
                SqlStorageValue::Integer(now + oauth::ACCESS_TTL_MS),
                sha(&refresh).into(),
                key.into(),
                SqlStorageValue::Integer(now + oauth::REFRESH_TTL_MS),
            ],
        )?;
        self.exec(
            "DELETE FROM client_tokens WHERE rowid IN (SELECT rowid FROM client_tokens WHERE key = ? AND refresh = 0 ORDER BY rowid DESC LIMIT -1 OFFSET ?)",
            vec![key.into(), SqlStorageValue::Integer(ACCESS_PER_KEY_MAX)],
        )?;
        Ok((access, refresh))
    }

    /// The connection a live access token names, its key's secret opened.
    async fn connected(&self, b: Connected) -> CellResult<Connection> {
        let none = || unauthenticated("this token is unknown or expired, or its connection was revoked: connect again");
        if !oauth::token_ok(&b.token) {
            return Err(none());
        }
        let row = self
            .row::<TokenRow>(
                "SELECT t.key, k.identity, c.write, c.sealed FROM client_tokens t JOIN keys k ON k.key = t.key AND k.revoked_at IS NULL \
                 JOIN client_keys c ON c.key = t.key WHERE t.hash = ? AND t.refresh = 0 AND t.expires_at > ?",
                vec![sha(&b.token).into(), SqlStorageValue::Integer(js::now_ms())],
            )?
            .ok_or_else(none)?;
        let opened = crate::keys::open(&self.env, &crate::keys::connection_scope(&row.key), &row.sealed).await?;
        if let Some(resealed) = opened.resealed {
            self.exec("UPDATE client_keys SET sealed = ? WHERE key = ?", vec![resealed.into(), row.key.as_str().into()])?;
        }
        let secret = String::from_utf8(opened.plaintext).map_err(|_| CellError::host("a connection's sealed secret is not text"))?;
        Ok(Connection { identity: row.identity, key: row.key, secret, write: row.write != 0 })
    }

    /// A key revoked, whatever revokes it (its person, in Settings or with
    /// `fragment keys revoke`; or `end_unused`): a connection's tokens and
    /// sealed secret go with it, and Settings shows it revoked.
    pub(super) fn retire_key(&self, key: &str, now: i64) -> CellResult<()> {
        self.exec("UPDATE keys SET revoked_at = ? WHERE key = ? AND revoked_at IS NULL", vec![SqlStorageValue::Integer(now), key.into()])?;
        self.exec("DELETE FROM client_tokens WHERE key = ?", vec![key.into()])?;
        self.exec("DELETE FROM client_keys WHERE key = ?", vec![key.into()])
    }

    /// The sweep's: connections whose refresh token expired, unused all its
    /// life (each use replaces it), retired as a revoke would retire them
    /// (at most `batch`), so Settings never lists one as live that can't
    /// work again. How many.
    pub(super) fn end_unused(&self, now: i64, batch: i64) -> CellResult<usize> {
        let ended = self.rows::<SpentRow>(
            "SELECT key, expires_at FROM client_tokens WHERE refresh = 1 AND expires_at <= ? LIMIT ?",
            vec![SqlStorageValue::Integer(now), SqlStorageValue::Integer(batch)],
        )?;
        for e in &ended {
            self.retire_key(&e.key, now)?;
        }
        Ok(ended.len())
    }

    /// The test hook's: this token (access or refresh) expires now, its
    /// connection's others as they were.
    pub(super) fn expire_token(&self, token: &str) -> CellResult<()> {
        self.exec("UPDATE client_tokens SET expires_at = ? WHERE hash = ?", vec![SqlStorageValue::Integer(js::now_ms()), sha(token).into()])
    }
}
