//! A connection becomes usable at Pipes only after the initiating browser,
//! live platform session, provider and one-use pending state are verified.
use fragment_core::{catalog::{ConnectionOAuth, Kind}, connection_accounts::{self as accounts, Import, Imported, Intent, Lasting}, connection_signin::{self, Account}, own_signin, roundtrip};
use fragment_proto::{ErrorCode, IdentityKind};
use serde::Deserialize;
use worker::SqlStorageValue;

use super::{RegistryCell, calls::{BeginConnection, ConnectionAuth, ConnectionAuthAnswer, ConnectionBegun, ConnectionFences, ConnectionFinished, Disconnected, FenceConnection, FencedAccount, FencedProviders, FinishConnectionIn, SubjectAnswer, SubjectOf, WasDisconnected}, signin::{fresh_token, sha}};
use crate::{error::{CellError, CellResult}, js, keys};

/// How often a callback waiting for another's decision at the same
/// account asks again (`RegistryCell::turn`).
const TURN_POLL_MS: u64 = 250;

/// A callback's turn deciding at an account of several (`connection_accounts::
/// Deciding`), given back however its finish ends, an error or a dropped
/// call included: with its import's outcome unknown (`uncertain`, set
/// before the import and cleared at a known answer), held a while longer.
struct Turn<'a> {
    deciding: &'a std::cell::RefCell<accounts::Deciding>,
    id: u64,
    uncertain: std::cell::Cell<Option<i64>>,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.deciding.borrow_mut().release(self.id, self.uncertain.get());
    }
}

#[derive(Deserialize)]
struct Pending {
    issuer: String,
    subject: String,
    config: String,
    sealed: String,
    expires_at: i64,
    intent: String,
    account: Option<String>,
    access: String,
}

impl RegistryCell {
    fn connection_oauth(&self, provider: &str) -> CellResult<&ConnectionOAuth> {
        self.cfg.providers.get(provider).filter(|p| p.kind == Kind::Connection).and_then(|p| p.connection_oauth.as_ref())
            .ok_or_else(|| CellError::new(ErrorCode::NotConnected, "browser-bound authorization is not configured for this connection"))
    }

    pub(super) async fn begin_connection(&self, b: BeginConnection) -> CellResult<ConnectionBegun> {
        let o = self.connection_oauth(&b.provider)?;
        if b.intent != Intent::Connect && !self.cfg.providers.get(&b.provider).is_some_and(|p| p.several()) {
            return Err(CellError::invalid(format!("{} connects one account here", b.provider)));
        }
        if !keys::bound(&self.env, &fragment_core::secrets_store::connection_secret(&b.provider)) {
            return Err(CellError::host("the connection's OAuth client secret is not bound"));
        }
        let issuer = keys::workos(&self.env, self.cfg).await?.issuer();
        let state = fresh_token();
        let verifier = own_signin::b64url(&js::random_bytes::<32>());
        let scope = format!("{}:connection:{}", keys::scope("Registry", &self.state), sha(&state));
        let sealed = keys::seal(&self.env, &scope, verifier.as_bytes()).await?;
        self.sweep_by(js::now_ms() + roundtrip::TTL_S * 1000).await?;
        // All checks and the insert are synchronous after the last await:
        // concurrent starts cannot exceed the bound or resurrect a session.
        let live = self.live_session(&b.session, None, false)?;
        if live.session.identity.kind != IdentityKind::Person {
            return Err(CellError::new(ErrorCode::Forbidden, "only a person's platform session begins a connection"));
        }
        let subject = self.subject_of(SubjectOf { identity: live.session.identity.id, issuer: issuer.clone() })?.subject
            .ok_or_else(|| CellError::new(ErrorCode::NotConnected, "sign in through the platform before connecting"))?;
        let now = js::now_ms();
        self.exec("DELETE FROM connection_signins WHERE expires_at <= ?", vec![now.into()])?;
        if self.count("SELECT COUNT(*) AS n FROM connection_signins WHERE session = ?", vec![live.hash.as_str().into()])? >= connection_signin::PENDING_PER_SESSION_MAX
            || self.count("SELECT COUNT(*) AS n FROM connection_signins", vec![])? >= self.cfg.signins_pending_max {
            return Err(CellError::new(ErrorCode::RateLimited, "too many connection authorizations under way; finish one or wait ten minutes"));
        }
        let (intent, account) = b.intent.columns();
        self.exec("INSERT INTO connection_signins (state, session, provider, issuer, subject, config, sealed, expires_at, intent, account, access) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            vec![sha(&state).into(), live.hash.into(), b.provider.as_str().into(), issuer.into(), subject.into(), sha(&self.cfg.connection_callback(&b.provider).fingerprint(o)).into(), sealed.into(), (now + roundtrip::TTL_S * 1000).into(), intent.into(), account.map_or(SqlStorageValue::Null, |a| a.into()), b.access.word().into()])?;
        Ok(ConnectionBegun { state, challenge: own_signin::challenge(&verifier) })
    }

    pub(super) async fn finish_connection(&self, b: FinishConnectionIn) -> CellResult<ConnectionFinished> {
        use ConnectionFinished::*;
        let o = self.connection_oauth(&b.provider)?;
        let live = self.live_session(&b.session, None, false)?;
        // A different session/provider cannot consume the original browser's
        // pending attempt. A valid attempt is spent before any network await,
        // including a decline. Replay and concurrent callbacks exchange once.
        let pending = self.row::<Pending>(
            connection_signin::TAKE_PENDING,
            vec![sha(&b.state).into(), live.hash.into(), b.provider.as_str().into(), SqlStorageValue::Integer(js::now_ms())])?;
        let Some(pending) = pending else { return Ok(NotUnderWay) };
        // under way from the take, in its turn: a disconnect from here on
        // fences it (`fence_connection`), whatever it answers
        let account = Account { issuer: pending.issuer.clone(), subject: pending.subject.clone(), provider: b.provider.clone() };
        let id = self.finishing.borrow_mut().begin(account);
        let finished = self.finish_taken(b, o, pending, id).await;
        self.finishing.borrow_mut().end(id);
        finished
    }

    /// A callback's attempt, its pending row spent (`finish_connection`):
    /// its code exchanged and its grant imported, unless a disconnect of
    /// its account fenced it meanwhile.
    async fn finish_taken(&self, b: FinishConnectionIn, o: &ConnectionOAuth, pending: Pending, id: u64) -> CellResult<ConnectionFinished> {
        use ConnectionFinished::*;
        let issuer = keys::workos(&self.env, self.cfg).await?.issuer();
        let callback = self.cfg.connection_callback(&b.provider);
        if pending.config != sha(&callback.fingerprint(o)) || pending.issuer != issuer { return Ok(NotUnderWay); }
        let Some(code) = b.code.filter(|c| own_signin::valid_code(c)) else { return Ok(Declined) };
        let scope = format!("{}:connection:{}", keys::scope("Registry", &self.state), sha(&b.state));
        let verifier = keys::open(&self.env, &scope, &pending.sealed).await?;
        let verifier = std::str::from_utf8(&verifier.plaintext).map_err(|_| CellError::host("invalid connection verifier"))?;
        if !own_signin::valid_token(verifier) { return Err(CellError::host("invalid connection verifier")); }
        let (status, answer) = keys::connection_exchange(&self.env, self.cfg, &b.provider, o, &callback.uri, &code, verifier).await?;
        if (400..500).contains(&status) { return Ok(CodeRefused); }
        if status != 200 { return Ok(Failed); }
        // asked for what the person picked; a partial grant is imported as
        // granted, and one of signing in alone gives their agents nothing,
        // and is said so
        let Some(access) = fragment_proto::computer::ConnectionAccess::of_word(&pending.access) else { return Ok(NotUnderWay) };
        // an access its row no longer offers (read only, gone since) finishes nothing
        let Some(grant) = o.access.of(access) else { return Ok(NotUnderWay) };
        // the person's grant where its row says the provider answers it (Slack's `authed_user`)
        let Some(granted) = connection_signin::answered(o, &answer) else { return Ok(Failed) };
        let tokens = match connection_signin::tokens_of(&granted, &grant.scopes, &connection_signin::scopes_named(o)) {
            Ok(tokens) => tokens,
            Err(connection_signin::Refused::NoScopes) => return Ok(NoScopes),
            Err(connection_signin::Refused::Invalid) => return Ok(Failed),
        };
        // Logout/wipe or subject/config change while the vendor answered is a
        // refusal too. The consumed attempt is never restored on any failure.
        let live = self.live_session(&b.session, None, false)?;
        // the person whose Vault keeps the grant, where the deployment keeps
        // tokens there (`custody`): the one this session signs in, as the
        // WorkOS user its row names is theirs
        let person = live.session.identity.id.clone();
        let subject = self.subject_of(SubjectOf { identity: live.session.identity.id, issuer })?.subject;
        if subject.as_deref() != Some(&pending.subject) || pending.expires_at <= js::now_ms() { return Ok(NotUnderWay); }
        let api = &self.cfg.workos()?.api;
        let whose = crate::custody::Whose { person: &person, user: &pending.subject };
        let label = connection_signin::account_label(&answer, &o.client_id);
        // of several accounts, which import: another, one connected before
        // (the same identifier is never a second), or the first
        let Some(intent) = Intent::of_columns(&pending.intent, pending.account.as_deref()) else { return Ok(NotUnderWay) };
        let several = self.cfg.providers.get(&b.provider).filter(|p| p.several()).map(|p| p.accounts_max());
        let identifier = several.and_then(|_| connection_signin::account_identifier(&answer, &o.client_id));
        // one callback at a time reads the person's list there and imports,
        // so two finishing together neither add one account twice nor both
        // pass `accounts_max`; the second reads the list the first left
        let account = Account { issuer: pending.issuer.clone(), subject: pending.subject.clone(), provider: b.provider.clone() };
        let turn = match several {
            Some(_) => match self.turn(&account, id).await {
                Some(turn) => Some(turn),
                None => return Ok(Finishing),
            },
            None => None,
        };
        let mut previous_identifier: Option<String> = None;
        let import = match several {
            Some(max) => {
                let listed = accounts::listed(&crate::custody::accounts(&self.env, self.cfg, api, whose).await?, &b.provider).map_err(|e| CellError::new(ErrorCode::UpstreamFailed, e))?;
                // the turn and the list may have outlasted the session or
                // the attempt (a wait of up to `DECIDE_WAIT_MS`): checked
                // again, as above, before anything is decided, a refusal
                // giving the turn back
                let live = self.live_session(&b.session, None, false)?;
                let subject = self.subject_of(SubjectOf { identity: live.session.identity.id, issuer: pending.issuer.clone() })?.subject;
                if subject.as_deref() != Some(&pending.subject) || pending.expires_at <= js::now_ms() { return Ok(NotUnderWay); }
                match accounts::import_of(&intent, &listed, identifier.as_deref(), max) {
                    Ok(import) => {
                        if let Import::Reauthorize(ref id) = import {
                            previous_identifier = listed.iter().find(|a| a.id.as_deref() == Some(id.as_str())).and_then(|a| a.identifier.clone());
                        }
                        Some(import)
                    }
                    Err(accounts::Full) => return Ok(AccountLimit),
                }
            }
            // begun as another account, and the row takes one now
            None if intent != Intent::Connect => return Ok(NotUnderWay),
            None => None,
        };
        // the last check before the import, in its turn: a disconnect that
        // fenced the account while the code was exchanged cancels it (its
        // tokens are dropped, never revoked: `Finishing`), and one from
        // here on is refused until this answers
        // an account host's grant names its account's host, or is no use:
        // its calls there would all be refused (of one account a person:
        // no turn to give back)
        let account_host = self.cfg.providers.get(&b.provider).and_then(|p| p.account_host.as_ref());
        let metadata = account_host.and_then(|a| connection_signin::import_metadata(&answer, a));
        if account_host.is_some() && metadata.is_none() { return Ok(Failed); }
        if !self.finishing.borrow_mut().may_import(id) { return Ok(NotUnderWay); }
        // An import that fails, or whose outcome is unknown (a timeout, a
        // 5xx), leaves a disconnect's lasting fence standing: it may yet
        // land at Pipes, and is never taken for a connection. A wipe waits
        // it out by its row, written in this turn before it is sent (the
        // output gate holds the request until the row is stored) and
        // deleted only at a known answer, so a restart of this Registry
        // meanwhile keeps it (`connection_signin::IMPORT_SENT`; FIN-588).
        // Of several,
        // one whose outcome is unknown keeps its turn a while (no answer, or
        // an error, keeps it too), so no other decides on a list that lacks it.
        let now = js::now_ms();
        self.exec(connection_signin::IMPORTS_PAST, vec![now.into()])?;
        #[derive(Deserialize)]
        struct Sent {
            id: i64,
        }
        let sent = self.row::<Sent>(connection_signin::IMPORT_SENT, vec![pending.issuer.as_str().into(), pending.subject.as_str().into(), (now + connection_signin::IMPORT_HELD_MS).into()])?
            .ok_or_else(|| CellError::host("an import's row went unwritten"))?.id;
        // Persist a monotonic replacement watermark BEFORE sending any import
        // that could replace an account without proving identity continuity
        // (single-account providers, or unverified/changed-sub multi-account
        // reauthorization). Even if custody commits and the reply is lost or
        // Registry restarts before `IMPORT_HELD_MS` expires, prior app grants
        // stay invalidated until explicitly re-approved.
        let invalidation_target = connection_signin::pre_import_invalidation(
            import.as_ref(),
            previous_identifier.as_deref(),
            identifier.as_deref(),
        );
        if let Some(target_account) = invalidation_target {
            self.record_invalidation(&pending.issuer, &pending.subject, &b.provider, target_account)?;
            if !target_account.is_empty() {
                self.exec(
                    connection_signin::TRIM_DISCONNECTS,
                    vec![pending.issuer.as_str().into(), pending.subject.as_str().into(), b.provider.as_str().into()],
                )?;
            }
        }
        if let Some(t) = &turn {
            t.uncertain.set(Some(now + accounts::UNCERTAIN_HOLD_MS));
        }
        let imported = match crate::custody::in_vaults(self.cfg)? {
            // kept in the person's Vault: the import as Pipes would land it
            // (`held_connections::land`), the first account its
            // compatibility connection
            true => {
                let held = tokens.keeping(metadata).held(import.as_ref().unwrap_or(&Import::Compatibility), label.as_deref(), identifier.as_deref());
                crate::vault::held::import(&self.env, whose.person, &b.provider, &held).await
            }
            false => keys::pipes_import(&self.env, api, &b.provider, &pending.subject, tokens.keeping(metadata), label.as_deref(), import.as_ref().map(|i: &Import| (i, identifier.as_deref()))).await,
        };
        match &imported {
            Ok(i) if *i != Imported::Failed => self.exec(connection_signin::IMPORT_KNOWN, vec![sent.into()])?,
            _ => self.exec(connection_signin::IMPORT_UNKNOWN, vec![(js::now_ms() + accounts::UNCERTAIN_HOLD_MS).into(), sent.into()])?,
        }
        let imported = imported?;
        if imported != Imported::Failed {
            if let Some(t) = &turn {
                t.uncertain.set(None);
            }
        }
        match imported {
            Imported::Done => {}
            Imported::Full => return Ok(AccountLimit),
            Imported::Unavailable => return Ok(OneAccount),
            Imported::Conflict | Imported::Refused | Imported::Failed => return Ok(Failed),
        }
        // known to have imported, in the turn it answered and before it is
        // no longer under way, so no disconnect comes between: the fence of
        // the provider goes, and of several, that account's. When a reconnect
        // cannot prove the same external account stayed connected (single-account
        // providers, or a multi-account reauth with missing or changed sub),
        // record a replacement timestamp so prior app lends ask for fresh review
        // while ordinary token refresh leaves this table untouched.
        let row = || -> Vec<SqlStorageValue> { vec![pending.issuer.as_str().into(), pending.subject.as_str().into(), b.provider.as_str().into()] };
        self.exec(connection_signin::UNFENCE, row())?;
        if let (Some(_), Some(identifier)) = (&import, &identifier) {
            self.exec(connection_signin::UNFENCE_ACCOUNT, [row(), vec![identifier.as_str().into()]].concat())?;
        }
        if let Some(target_account) = invalidation_target {
            self.record_invalidation(&pending.issuer, &pending.subject, &b.provider, target_account)?;
            if !target_account.is_empty() {
                self.exec(connection_signin::TRIM_DISCONNECTS, row())?;
            }
        }
        Ok(Connected)
    }

    /// Callback `id`'s turn deciding at `account`: at once when no other
    /// callback decides there, else once it answers (asked again each
    /// `TURN_POLL_MS`, up to `connection_accounts::DECIDE_WAIT_MS`), since
    /// its person's code is spent already. None: refused, while an import
    /// there has no known outcome, or past the wait.
    async fn turn(&self, account: &Account, id: u64) -> Option<Turn<'_>> {
        let until = js::now_ms() + accounts::DECIDE_WAIT_MS;
        loop {
            match self.deciding.borrow_mut().take(account, id, js::now_ms()) {
                accounts::Turn::Taken => return Some(Turn { deciding: &self.deciding, id, uncertain: std::cell::Cell::new(None) }),
                accounts::Turn::Uncertain => return None,
                accounts::Turn::Busy => {}
            }
            if js::now_ms() >= until {
                return None;
            }
            worker::Delay::from(std::time::Duration::from_millis(TURN_POLL_MS)).await;
        }
    }

    /// A disconnect's fence (`calls::FenceConnection`), in one turn, before
    /// it revokes or deletes anything: each attempt at the person's account
    /// still pending ended (in every session of theirs), and each callback
    /// still exchanging its code cancelled, so no attempt begun before the
    /// disconnect connects the account after it. A callback importing now
    /// refuses it (429) and nothing is ended: what it sent Pipes cannot be
    /// called back, and the disconnect, asked again once it answered, then
    /// deletes it. And the account stays fenced (`connection_signin::FENCE`)
    /// until a connect is known to import again, so an import whose outcome
    /// was unknown, landing at Pipes after this disconnect deleted the
    /// account, is never read or swapped as a connection, even across a
    /// restart. Of several accounts, only the one disconnected stays fenced
    /// so (`connection_signin::FENCE_ACCOUNT`), by its identifier, and the
    /// person's others there stay connected (one that names none, nothing,
    /// while others are there: `connection_accounts::lasting`); what is
    /// pending or exchanging is ended at the whole provider, as with one. Answers the person's
    /// WorkOS user (none: no account, and nothing under way, since a
    /// connect begins only with one).
    pub(super) fn fence_connection(&self, b: FenceConnection) -> CellResult<SubjectAnswer> {
        let answer = self.subject_of(SubjectOf { identity: b.identity, issuer: b.issuer.clone() })?;
        let Some(subject) = answer.subject.clone() else { return Ok(answer) };
        let account = Account { issuer: b.issuer, subject, provider: b.provider };
        self.finishing.borrow_mut().fence(&account).map_err(|connection_signin::Importing| {
            CellError::new(ErrorCode::RateLimited, format!("a connect of your {} account is finishing now: disconnect again in a moment", account.provider))
        })?;
        let row = || -> Vec<SqlStorageValue> { vec![account.issuer.as_str().into(), account.subject.as_str().into(), account.provider.as_str().into()] };
        self.exec(connection_signin::FENCE_PENDING, row())?;
        let now = SqlStorageValue::Integer(js::now_ms());
        match &b.lasting {
            Lasting::Account(identifier) => {
                self.exec(connection_signin::FENCE_ACCOUNT, [row(), vec![identifier.as_str().into(), now]].concat())?;
                self.exec(connection_signin::TRIM_ACCOUNT_FENCES, row())?;
            }
            Lasting::Provider => self.exec(connection_signin::FENCE, [row(), vec![now]].concat())?,
            Lasting::Nothing => {}
        }
        // of several, the account it takes, whatever stays fenced: asked
        // again once Pipes deleted it, it is the person's own; clear its
        // nickname and default preference too
        if let Some(id) = &b.account {
            self.record_invalidation(&account.issuer, &account.subject, &account.provider, id)?;
            self.exec(connection_signin::TRIM_DISCONNECTS, row())?;
            self.exec(connection_signin::DELETE_ACCOUNT_NICKNAME, [row(), vec![id.as_str().into()]].concat())?;
            self.exec(connection_signin::DELETE_ACCOUNT_DEFAULT, [row(), vec![id.as_str().into()]].concat())?;
        } else if matches!(b.lasting, Lasting::Provider) {
            self.record_invalidation(&account.issuer, &account.subject, &account.provider, "")?;
            self.exec(connection_signin::DELETE_PROVIDER_NICKNAMES, row())?;
            self.exec(connection_signin::DELETE_PROVIDER_DEFAULT, row())?;
        }
        Ok(answer)
    }

    /// Records a strictly monotonic disconnect/replacement timestamp for
    /// `(issuer, subject, provider, slot)` so same-millisecond connect→grant
    /// stays active while a disconnect racing a grant always wins.
    fn record_invalidation(&self, issuer: &str, subject: &str, provider: &str, slot: &str) -> CellResult<()> {
        #[derive(Deserialize)]
        struct AtRow {
            at: Option<i64>,
        }
        let prev = self
            .row::<AtRow>(connection_signin::DISCONNECTED_AT, vec![issuer.into(), subject.into(), provider.into(), slot.into()])?
            .and_then(|r| r.at)
            .unwrap_or(0);
        let at = js::now_ms().max(prev.saturating_add(1));
        self.exec(
            connection_signin::DISCONNECTING,
            vec![issuer.into(), subject.into(), provider.into(), slot.into(), SqlStorageValue::Integer(at)],
        )
    }

    /// Whether a person disconnected that account of theirs (`calls::Disconnected`).
    pub(super) fn disconnected(&self, b: Disconnected) -> CellResult<WasDisconnected> {
        let Some(subject) = self.subject_of(SubjectOf { identity: b.identity, issuer: b.issuer.clone() })?.subject else { return Ok(WasDisconnected { disconnected: false }) };
        let n = self.count(connection_signin::DISCONNECTED, vec![b.issuer.into(), subject.into(), b.provider.into(), b.account.into()])?;
        Ok(WasDisconnected { disconnected: n > 0 })
    }

    /// Resolves subject, active fences, disconnect/replacement timestamp, and
    /// held-import status for one `(person, provider, account)` in a single
    /// Registry round trip (`calls::ConnectionAuth`).
    pub(super) fn connection_auth(&self, b: ConnectionAuth) -> CellResult<ConnectionAuthAnswer> {
        let Some(subject) = self.subject_of(SubjectOf { identity: b.identity, issuer: b.issuer.clone() })?.subject else {
            return Ok(ConnectionAuthAnswer { subject: None, fenced: false, disconnected_at: None, importing: false });
        };
        #[derive(Deserialize)]
        struct ProviderRow {
            provider: String,
        }
        #[derive(Deserialize)]
        struct AtRow {
            at: Option<i64>,
        }
        let pair = || -> Vec<SqlStorageValue> { vec![b.issuer.as_str().into(), subject.as_str().into()] };
        let provider_fenced = self.rows::<ProviderRow>(connection_signin::FENCED, pair())?.iter().any(|r| r.provider == b.provider);
        let account_fenced = match b.identifier.as_deref() {
            Some(ident) => self
                .rows::<FencedAccount>(connection_signin::FENCED_ACCOUNTS, pair())?
                .iter()
                .any(|f| f.provider == b.provider && f.identifier == ident),
            None => false,
        };
        let slot = b.account.as_deref().unwrap_or("");
        let disconnected_at = self
            .row::<AtRow>(connection_signin::DISCONNECTED_AT, vec![b.issuer.as_str().into(), subject.as_str().into(), b.provider.as_str().into(), slot.into()])?
            .and_then(|r| r.at);
        let importing = self.count(connection_signin::IMPORTS_HELD, vec![b.issuer.as_str().into(), subject.as_str().into(), SqlStorageValue::Integer(js::now_ms())])? > 0;
        Ok(ConnectionAuthAnswer {
            subject: Some(subject),
            fenced: provider_fenced || account_fenced,
            disconnected_at,
            importing,
        })
    }

    /// Sets or clears an owner's nickname and/or default account preference.
    pub(super) fn set_connection_account_pref(&self, b: crate::registry::calls::SetConnectionAccountPref) -> CellResult<crate::registry::calls::OkAnswer> {
        let now = SqlStorageValue::Integer(js::now_ms());
        let base = || -> Vec<SqlStorageValue> { vec![b.issuer.as_str().into(), b.subject.as_str().into(), b.provider.as_str().into()] };
        match b.nickname {
            crate::registry::calls::NicknameOp::Set(nick) => {
                self.exec(connection_signin::SET_ACCOUNT_NICKNAME, [base(), vec![b.account.as_str().into(), nick.into(), now.clone()]].concat())?;
                self.exec(connection_signin::TRIM_ACCOUNT_NICKNAMES, base())?;
            }
            crate::registry::calls::NicknameOp::Clear => {
                self.exec(connection_signin::DELETE_ACCOUNT_NICKNAME, [base(), vec![b.account.as_str().into()]].concat())?;
            }
            crate::registry::calls::NicknameOp::Keep => {}
        }
        match b.default {
            Some(true) => {
                self.exec(connection_signin::SET_ACCOUNT_DEFAULT, [base(), vec![b.account.as_str().into(), now]].concat())?;
            }
            Some(false) => {
                self.exec(connection_signin::DELETE_ACCOUNT_DEFAULT, [base(), vec![b.account.as_str().into()]].concat())?;
            }
            None => {}
        }
        Ok(crate::registry::calls::OkAnswer { ok: true })
    }

    /// The providers an account stands fenced at (`calls::ConnectionFences`),
    /// together with the person's account nicknames and defaults.
    pub(super) fn connection_fences(&self, b: ConnectionFences) -> CellResult<FencedProviders> {
        #[derive(Deserialize)]
        struct Row {
            provider: String,
        }
        let pair = || -> Vec<SqlStorageValue> { vec![b.issuer.as_str().into(), b.subject.as_str().into()] };
        let rows = self.rows::<Row>(connection_signin::FENCED, pair())?;
        let accounts = self.rows::<FencedAccount>(connection_signin::FENCED_ACCOUNTS, pair())?;
        let nicknames = self.rows::<crate::registry::calls::AccountNickname>(connection_signin::ACCOUNT_NICKNAMES, pair())?;
        let defaults = self.rows::<crate::registry::calls::ProviderDefault>(connection_signin::ACCOUNT_DEFAULTS, pair())?;
        Ok(FencedProviders { providers: rows.into_iter().map(|r| r.provider).collect(), accounts, nicknames, defaults })
    }
}
