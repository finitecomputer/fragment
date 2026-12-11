//! Brain Email Chute (FIN-1123): Cloudflare Email Routing entrypoint,
//! per-brain email chute configuration routes (`/api/f/<name>/email*`),
//! sender authorization, private Gmail forwarding confirmation capture,
//! safe binary asset storage into `<wiki>/raw/assets/`, and delivery via the
//! FIN-1121 brain `ingest` operation.

use std::collections::BTreeMap;

use base64::Engine as _;
use fragment_core::blob;
use fragment_core::email_chute::{
    self, authenticated_sender, clean_address_fits, derive_external_id, detect_gmail_confirmation, encode_forwarding_token, format_addresses, forwarding_address_fits, normalize_allowed_senders,
    parse_recipient, render_email_markdown, sender_matches_allowlist, valid_wiki, DeliveryMeta, SavedAsset, FORWARDING_ALIAS_MAX_BYTES, SMTP_LOCAL_PART_MAX_BYTES,
};
use fragment_core::mime;
use fragment_core::npub;
use fragment_proto::{
    limits, EmailChuteStats, EmailChuteView, ErrorCode, FragmentKind, GmailConfirmation, IdentityKind, RepoPath, Role, RotateEmailForwarding, UpdateEmailChute, Via,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use worker::wasm_bindgen::{self, prelude::*};
use worker::*;

use crate::config::Config;
use crate::error::{CellError, CellResult};
use crate::files::{FileWrite, Wrote};
use crate::fragment::calls::{InboundEmailCall, InboundEmailReply};
use crate::fragment::{json_response, Caller, FragmentCell, MetaKey};
use crate::js;
use crate::ops::Invocation;

/// Maximum recent delivery entries kept in `MetaKey::EmailChute` for fast
/// duplicate checks backed by live `runs` table status (SQLite `captures` in
/// the brain app provides permanent deduplication).
const RECENT_DELIVERIES_MAX: usize = 256;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RecentDelivery {
    key: String,
    run_id: i64,
    #[serde(default)]
    attempt: u32,
}

/// Stored per-brain email chute configuration in `MetaKey::EmailChute`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StoredEmailChute {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    wiki: Option<String>,
    #[serde(default)]
    allowed_senders: Vec<String>,
    #[serde(default)]
    forwarding_enabled: bool,
    /// Sealed forwarding token (opened only inside this fragment DO via `keys::open`).
    #[serde(default)]
    forwarding_token_sealed: Option<String>,
    #[serde(default)]
    forwarding_alias: Option<String>,
    #[serde(default)]
    forwarding_rotated_at: Option<i64>,
    #[serde(default)]
    gmail_confirmation: Option<GmailConfirmation>,
    #[serde(default)]
    stats: EmailChuteStats,
    /// Bounded ring of recent `{wiki}:{dedup_hash}` deliveries mapped to their
    /// `runs.id` so active/succeeded deliveries deduplicate while failed runs
    /// (`held`/`blocked`) remain recoverable on retry.
    #[serde(default)]
    recent_deliveries: Vec<RecentDelivery>,
}

/// Entrypoint called by `cell/entry.mjs`'s Cloudflare Email Routing `email()` handler.
#[cfg(feature = "cell")]
#[wasm_bindgen(wasm_bindgen = worker::wasm_bindgen)]
pub struct InboundEmail;

#[cfg(feature = "cell")]
#[wasm_bindgen]
impl InboundEmail {
    /// Maximum raw inbound email bytes `entry.mjs` will buffer before rejecting.
    pub fn max_bytes() -> usize {
        limits::INBOUND_EMAIL_MAX_BYTES
    }

    /// Processes an incoming Cloudflare Email Routing message. Returns a JS
    /// object `{ status, reject?, fragment?, wiki?, run? }`; when `reject` is
    /// set, `entry.mjs` calls `message.setReject(res.reject)`.
    pub async fn receive(env: Env, from: String, to: String, raw: Vec<u8>) -> Result<JsValue> {
        let cfg = Config::from_env(&env);
        let reply = match deliver(&env, cfg, &from, &to, &raw).await {
            Ok(r) => r,
            Err(e) => {
                // Transient host/upstream failures should propagate as errors so
                // SMTP retries rather than bouncing permanently.
                if matches!(e.code, ErrorCode::HostFailed | ErrorCode::UpstreamFailed | ErrorCode::RegistryUnavailable | ErrorCode::Deploying) {
                    return Err(Error::RustError(e.message));
                }
                InboundEmailReply::rejected(e.message)
            }
        };
        Ok(js::to_js(&reply))
    }
}

/// Routes a raw inbound email from either Cloudflare Email Routing or the
/// `/api/test/inbound-email` lever to its destination brain fragment DO.
pub(crate) async fn deliver(env: &Env, cfg: &Config, envelope_from: &str, envelope_to: &str, raw: &[u8]) -> CellResult<InboundEmailReply> {
    if raw.is_empty() {
        return Ok(InboundEmailReply::rejected("empty email message"));
    }
    if raw.len() > limits::INBOUND_EMAIL_MAX_BYTES {
        return Ok(InboundEmailReply::rejected(format!("email exceeds {} byte limit", limits::INBOUND_EMAIL_MAX_BYTES)));
    }
    let Some(domain) = cfg.inbound_email_domain.as_deref() else {
        return Ok(InboundEmailReply::rejected("inbound email is not configured on this deployment"));
    };
    let branch_suffix = (!cfg.host_label_suffix().is_empty()).then(|| cfg.host_label_suffix());
    let Some(recipient) = parse_recipient(envelope_to, domain, cfg.inbound_email_prefix.as_deref(), branch_suffix) else {
        return Ok(InboundEmailReply::rejected("unknown recipient address"));
    };
    let raw_base64 = base64::engine::general_purpose::STANDARD.encode(raw);
    let call = InboundEmailCall {
        envelope_from: envelope_from.to_string(),
        envelope_to: envelope_to.to_string(),
        token: recipient.token,
        raw_base64,
    };
    match crate::fragment::call(env, &recipient.fragment, &call).await {
        Ok(reply) => Ok(reply),
        Err(e) if e.code == ErrorCode::NotFound => Ok(InboundEmailReply::rejected("unknown brain address")),
        Err(e) => Err(e),
    }
}

fn utc_date_from_ms(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}

fn is_owner_in_person(caller: &Caller, owner: Option<&str>) -> bool {
    let Some(owner) = owner else { return false };
    caller
        .signed
        .as_ref()
        .is_some_and(|s| s.kind == IdentityKind::Person && s.acting_for.is_none() && npub::display(&s.id) == npub::display(owner))
}

impl FragmentCell {
    fn load_email_chute(&self) -> CellResult<StoredEmailChute> {
        let mut stored = match self.meta(MetaKey::EmailChute)? {
            Some(raw) => crate::json_text::<StoredEmailChute>(&raw).map_err(|e| CellError::host(format!("stored email_chute: {e}")))?,
            None => StoredEmailChute::default(),
        };
        let now = js::now_ms();
        if stored.gmail_confirmation.as_ref().is_some_and(|c| c.expires_at <= now) {
            stored.gmail_confirmation = None;
        }
        Ok(stored)
    }

    fn save_email_chute(&self, stored: &StoredEmailChute) -> CellResult<()> {
        let text = serde_json::to_string(stored).map_err(|e| CellError::host(format!("serialize email_chute: {e}")))?;
        self.set_meta(MetaKey::EmailChute, &text)
    }

    /// Synchronous read-modify-write of `MetaKey::EmailChute` with no `.await`
    /// points in between, so concurrent deliveries and owner settings edits
    /// cannot clobber each other with stale snapshots.
    fn mutate_email_chute<F>(&self, f: F) -> CellResult<StoredEmailChute>
    where
        F: FnOnce(&mut StoredEmailChute),
    {
        let mut fresh = self.load_email_chute()?;
        f(&mut fresh);
        self.save_email_chute(&fresh)?;
        Ok(fresh)
    }

    fn run_status(&self, run_id: i64) -> CellResult<Option<String>> {
        let rows = self.rows("SELECT status FROM runs WHERE id = ?", vec![SqlStorageValue::Integer(run_id)])?;
        Ok(rows.first().and_then(|r| r["status"].as_str().map(str::to_string)))
    }

    /// Verifies that an existing file at `path` on `main` holds the exact
    /// intended bytes (or matching LFS pointer for `>= BLOB_MIN_BYTES`).
    async fn existing_asset_matches(&self, path: &str, expected_sha: &str, expected_size: u64) -> CellResult<bool> {
        if expected_size as usize >= blob::BLOB_MIN_BYTES {
            let rows = self.rows("SELECT sha, size FROM pointers WHERE ref = 'main' AND path = ?", vec![path.into()])?;
            return Ok(rows
                .first()
                .is_some_and(|r| r["sha"].as_str() == Some(expected_sha) && r["size"].as_u64() == Some(expected_size)));
        }
        let facts = self.facts()?;
        let mut resp = self.stream_git(&facts, "main", path).await?;
        let bytes = resp.bytes().await.map_err(|e| CellError::host(format!("read existing asset {path}: {e}")))?;
        Ok(bytes.len() as u64 == expected_size && blob::sha256_hex(&bytes) == expected_sha)
    }

    fn require_brain(&self) -> CellResult<()> {
        if self.kind()? != FragmentKind::Brain {
            return Err(CellError::invalid("email chute settings are only available on brain fragments"));
        }
        Ok(())
    }

    fn require_brain_owner_in_person(&self, caller: &Caller) -> CellResult<String> {
        self.require(caller, false, Role::Owner)?;
        self.require_brain()?;
        let Some(me) = caller.signed.as_ref().filter(|s| s.kind == IdentityKind::Person && s.acting_for.is_none()) else {
            return Err(CellError::new(ErrorCode::Forbidden, "brain email chute settings are its owner's to change, in person"));
        };
        Ok(me.id.clone())
    }

    /// Lists existing top-level wiki folders in this brain's `main` git tree.
    fn brain_wikis(&self) -> CellResult<Vec<String>> {
        let mut wikis = Vec::new();
        for row in self.tree_rows("main")? {
            if let Some((first, _)) = row.path.split_once('/') {
                if valid_wiki(first) && !wikis.iter().any(|w| w == first) {
                    wikis.push(first.to_string());
                }
            }
        }
        wikis.sort();
        Ok(wikis)
    }

    async fn email_chute_view(&self, caller: &Caller, stored: &StoredEmailChute) -> CellResult<EmailChuteView> {
        let name = self.name()?;
        let owner = self.meta(MetaKey::Owner)?;
        let owner_in_person = is_owner_in_person(caller, owner.as_deref());
        let wikis = self.brain_wikis()?;
        let effective_wiki = stored.wiki.clone().or_else(|| wikis.first().cloned()).or_else(|| Some("brain".into()));

        let domain = self.cfg.inbound_email_domain.clone();
        let configured = domain.is_some();
        let forwarding_token = if owner_in_person && stored.forwarding_enabled {
            match stored.forwarding_token_sealed.as_deref() {
                Some(sealed) => {
                    let opened = crate::keys::open(&self.env, &self.scope(), sealed).await?;
                    String::from_utf8(opened.plaintext).ok()
                }
                None => None,
            }
        } else {
            None
        };

        let (address, forwarding_address) = match domain.as_deref() {
            Some(d) => {
                let (clean, fwd) = format_addresses(&name, d, self.cfg.inbound_email_prefix.as_deref(), forwarding_token.as_deref());
                (Some(clean), fwd)
            }
            None => (None, None),
        };

        Ok(EmailChuteView {
            configured,
            enabled: stored.enabled,
            domain,
            address,
            wiki: stored.wiki.clone(),
            effective_wiki,
            wikis,
            allowed_senders: if owner_in_person { stored.allowed_senders.clone() } else { Vec::new() },
            forwarding_enabled: stored.forwarding_enabled,
            forwarding_address,
            forwarding_alias: stored.forwarding_alias.clone(),
            forwarding_rotated_at: stored.forwarding_rotated_at,
            gmail_confirmation: if owner_in_person { stored.gmail_confirmation.clone() } else { None },
            stats: stored.stats.clone(),
        })
    }

    /// `GET /api/f/<name>/email` (viewer; owner in person sees forwarding token,
    /// allowlist, and private Gmail forwarding confirmation).
    pub(crate) async fn email_chute_get(&self, caller: &Caller) -> CellResult<Response> {
        self.require(caller, false, Role::Viewer)?;
        self.require_brain()?;
        let stored = self.load_email_chute()?;
        let view = self.email_chute_view(caller, &stored).await?;
        json_response(&view)
    }

    /// `PUT /api/f/<name>/email` (owner in person): updates email chute settings.
    pub(crate) async fn email_chute_put(&self, caller: &Caller, body: UpdateEmailChute) -> CellResult<Response> {
        let by = self.require_brain_owner_in_person(caller)?;
        let name = self.name()?;
        let prefix = self.cfg.inbound_email_prefix.as_deref();

        // Validate all inputs before any async work or mutation.
        let parsed_wiki = match body.wiki {
            Some(wiki) => {
                let trimmed = wiki.trim().to_string();
                if trimmed.is_empty() {
                    Some(None)
                } else {
                    if !valid_wiki(&trimmed) {
                        return Err(CellError::invalid(format!("wiki {trimmed:?} must be a lowercase segment (^[a-z0-9][a-z0-9_-]{{0,63}}$, not site or applib)")));
                    }
                    Some(Some(trimmed))
                }
            }
            None => None,
        };
        let parsed_allowed = match body.allowed_senders {
            Some(allowed) => Some(normalize_allowed_senders(&allowed).map_err(CellError::invalid)?),
            None => None,
        };
        let parsed_alias = match body.forwarding_alias {
            Some(alias) => {
                let trimmed = alias.trim().to_ascii_lowercase();
                if trimmed.is_empty() {
                    Some(None)
                } else {
                    if trimmed.len() > FORWARDING_ALIAS_MAX_BYTES || !fragment_core::mail::valid_address(&trimmed) {
                        return Err(CellError::invalid(format!("forwardingAlias {alias:?} must be a valid email address")));
                    }
                    Some(Some(trimmed))
                }
            }
            None => None,
        };

        if body.enabled == Some(true) && !clean_address_fits(&name, prefix) {
            return Err(CellError::invalid(format!(
                "brain name is too long for an SMTP email address (max {SMTP_LOCAL_PART_MAX_BYTES} chars before @)"
            )));
        }
        if body.forwarding_enabled == Some(true) && !forwarding_address_fits(&name, prefix) {
            return Err(CellError::invalid(format!(
                "brain name is too long for a rotatable forwarding address (max {SMTP_LOCAL_PART_MAX_BYTES} chars before @)"
            )));
        }

        // Perform all async work BEFORE the synchronous read-modify-write.
        if body.enabled == Some(true) || body.forwarding_enabled == Some(true) {
            self.writable().await?;
        }
        let candidate_sealed = if body.forwarding_enabled == Some(true) {
            let token = encode_forwarding_token(&js::random_bytes::<13>());
            Some(crate::keys::seal(&self.env, &self.scope(), token.as_bytes()).await?)
        } else {
            None
        };

        let mut rotated = false;
        let stored = self.mutate_email_chute(|fresh| {
            if let Some(enabled) = body.enabled {
                fresh.enabled = enabled;
            }
            if let Some(wiki) = parsed_wiki {
                fresh.wiki = wiki;
            }
            if let Some(allowed) = parsed_allowed {
                fresh.allowed_senders = allowed;
            }
            if let Some(alias) = parsed_alias {
                fresh.forwarding_alias = alias;
            }
            if let Some(fwd) = body.forwarding_enabled {
                if fwd {
                    if fresh.forwarding_token_sealed.is_none() {
                        fresh.forwarding_token_sealed = candidate_sealed;
                        fresh.forwarding_rotated_at = Some(js::now_ms());
                        fresh.gmail_confirmation = None;
                        rotated = true;
                    }
                    fresh.forwarding_enabled = true;
                } else {
                    fresh.forwarding_enabled = false;
                    fresh.forwarding_token_sealed = None;
                    fresh.gmail_confirmation = None;
                }
            }
        })?;
        self.event(
            "email.updated",
            &format!("email chute updated by {} (enabled: {}, forwarding: {})", npub::display(&by), stored.enabled, stored.forwarding_enabled),
            json!({ "enabled": stored.enabled, "wiki": stored.wiki, "forwardingEnabled": stored.forwarding_enabled, "rotated": rotated, "by": npub::display(&by) }),
        );
        let view = self.email_chute_view(caller, &stored).await?;
        json_response(&view)
    }

    /// `POST /api/f/<name>/email/rotate` (owner in person): generates or rotates
    /// the forwarding token, immediately revoking any previous token and clearing
    /// any pending Gmail confirmation.
    pub(crate) async fn email_chute_rotate(&self, caller: &Caller, body: RotateEmailForwarding) -> CellResult<Response> {
        let by = self.require_brain_owner_in_person(caller)?;
        let name = self.name()?;
        if !forwarding_address_fits(&name, self.cfg.inbound_email_prefix.as_deref()) {
            return Err(CellError::invalid(format!(
                "brain name is too long for a rotatable forwarding address (max {SMTP_LOCAL_PART_MAX_BYTES} chars before @)"
            )));
        }
        let parsed_alias = match body.forwarding_alias {
            Some(alias) => {
                let trimmed = alias.trim().to_ascii_lowercase();
                if trimmed.is_empty() {
                    Some(None)
                } else {
                    if trimmed.len() > FORWARDING_ALIAS_MAX_BYTES || !fragment_core::mail::valid_address(&trimmed) {
                        return Err(CellError::invalid(format!("forwardingAlias {alias:?} must be a valid email address")));
                    }
                    Some(Some(trimmed))
                }
            }
            None => None,
        };
        self.writable().await?;
        let token = encode_forwarding_token(&js::random_bytes::<13>());
        let sealed = crate::keys::seal(&self.env, &self.scope(), token.as_bytes()).await?;
        let stored = self.mutate_email_chute(|fresh| {
            if let Some(alias) = parsed_alias {
                fresh.forwarding_alias = alias;
            }
            fresh.forwarding_enabled = true;
            fresh.forwarding_token_sealed = Some(sealed);
            fresh.forwarding_rotated_at = Some(js::now_ms());
            fresh.gmail_confirmation = None;
        })?;
        self.event(
            "email.forwarding_rotated",
            &format!("forwarding address rotated by {}", npub::display(&by)),
            json!({ "by": npub::display(&by) }),
        );
        let view = self.email_chute_view(caller, &stored).await?;
        json_response(&view)
    }

    /// `DELETE /api/f/<name>/email/forwarding` (owner in person): disables and
    /// revokes the rotatable forwarding token and clears pending Gmail confirmation.
    pub(crate) async fn email_chute_disable_forwarding(&self, caller: &Caller) -> CellResult<Response> {
        let by = self.require_brain_owner_in_person(caller)?;
        let stored = self.mutate_email_chute(|fresh| {
            fresh.forwarding_enabled = false;
            fresh.forwarding_token_sealed = None;
            fresh.gmail_confirmation = None;
        })?;
        self.event(
            "email.forwarding_disabled",
            &format!("forwarding address disabled by {}", npub::display(&by)),
            json!({ "by": npub::display(&by) }),
        );
        let view = self.email_chute_view(caller, &stored).await?;
        json_response(&view)
    }

    /// `DELETE /api/f/<name>/email/confirmation` (owner in person): clears the
    /// private pending Gmail forwarding confirmation.
    pub(crate) async fn email_chute_clear_confirmation(&self, caller: &Caller) -> CellResult<Response> {
        let by = self.require_brain_owner_in_person(caller)?;
        let stored = self.mutate_email_chute(|fresh| {
            fresh.gmail_confirmation = None;
        })?;
        self.event(
            "email.confirmation_cleared",
            &format!("pending Gmail confirmation cleared by {}", npub::display(&by)),
            json!({ "by": npub::display(&by) }),
        );
        let view = self.email_chute_view(caller, &stored).await?;
        json_response(&view)
    }

    /// Internal call `/call/email/inbound`: authorizes, parses, stores safe
    /// binary attachments into `<wiki>/raw/assets/`, and queues brain `ingest`.
    pub(crate) async fn receive_inbound_email(&self, req: InboundEmailCall) -> CellResult<InboundEmailReply> {
        let name = self.name()?;
        if self.kind()? != FragmentKind::Brain {
            return Ok(InboundEmailReply::rejected("recipient is not a brain"));
        }
        // Ensure the blessed brain template (`ingest`) is installed and current.
        if let Err(e) = self.blessed_current().await {
            self.event("blessed.install-failed", &e.message, json!({ "code": e.code }));
        }
        let snapshot = self.load_email_chute()?;
        if !snapshot.enabled {
            self.record_rejection(&req.envelope_from, "email ingest is disabled for this brain");
            return Ok(InboundEmailReply::rejected("email ingest is disabled for this brain"));
        }

        let raw = base64::engine::general_purpose::STANDARD
            .decode(req.raw_base64.as_bytes())
            .map_err(|_| CellError::invalid("invalid base64 email payload"))?;
        if raw.len() > limits::INBOUND_EMAIL_MAX_BYTES {
            self.record_rejection(&req.envelope_from, "email exceeds maximum allowed size");
            return Ok(InboundEmailReply::rejected("email exceeds maximum allowed size"));
        }

        let via_forwarding = req.token.is_some();
        let matched_sealed_token: Option<String> = if let Some(given_token) = req.token.as_deref() {
            let valid_sealed = match (snapshot.forwarding_enabled, snapshot.forwarding_token_sealed.as_deref()) {
                (true, Some(sealed)) => {
                    let opened = crate::keys::open(&self.env, &self.scope(), sealed).await?;
                    let matched = String::from_utf8(opened.plaintext).is_ok_and(|expected| crate::serve::eq_ct(given_token, &expected));
                    matched.then(|| sealed.to_string())
                }
                _ => None,
            };
            if valid_sealed.is_none() {
                self.record_rejection(&req.envelope_from, "invalid or revoked forwarding address");
                return Ok(InboundEmailReply::rejected("invalid or revoked forwarding address"));
            }
            valid_sealed
        } else {
            None
        };

        let parsed = match mime::parse_email(&raw) {
            Ok(p) => p,
            Err(why) => {
                self.record_rejection(&req.envelope_from, why);
                return Ok(InboundEmailReply::rejected(why));
            }
        };

        let now = js::now_ms();
        if via_forwarding {
            // Capture authenticated Gmail forwarding confirmation privately for
            // the owner; never write it into `raw/` or leak its URL/code in
            // `events` or in the reply body.
            if let Some(conf) = detect_gmail_confirmation(&req.envelope_from, &parsed, now) {
                let mut still_valid = false;
                self.mutate_email_chute(|fresh| {
                    if fresh.enabled && fresh.forwarding_enabled && fresh.forwarding_token_sealed == matched_sealed_token {
                        still_valid = true;
                        fresh.gmail_confirmation = Some(conf.clone());
                        fresh.stats.last_received_at = Some(now);
                        fresh.stats.last_from = Some(conf.from.clone());
                        fresh.stats.last_error = None;
                    }
                })?;
                if !still_valid {
                    self.record_rejection(&req.envelope_from, "invalid or revoked forwarding address");
                    return Ok(InboundEmailReply::rejected("invalid or revoked forwarding address"));
                }
                self.event(
                    "email.gmail_confirmation",
                    "Gmail forwarding confirmation received; owner can confirm in Brain settings",
                    json!({ "from": conf.from, "receivedAt": conf.received_at }),
                );
                return Ok(InboundEmailReply {
                    status: "gmail_confirmation".into(),
                    reject: None,
                    fragment: Some(name),
                    wiki: None,
                    run: None,
                    external_id: None,
                    attachments: Vec::new(),
                    skipped_attachments: Vec::new(),
                    gmail_confirmation: true,
                });
            }
        } else {
            // Clean team address: verify sender authenticity (fail-closed) and
            // check brain membership OR owner-configured extra allowlist.
            let verified_sender = match authenticated_sender(&req.envelope_from, parsed.from_address.as_deref(), &parsed.authentication_results) {
                Ok(addr) => addr,
                Err(why) => {
                    self.record_rejection(&req.envelope_from, why);
                    return Ok(InboundEmailReply::rejected(why));
                }
            };
            let mut allowed = sender_matches_allowlist(&verified_sender, &snapshot.allowed_senders);
            if !allowed {
                let life = self.life()?;
                match crate::ask_registry(&self.env, &crate::registry::calls::Lookup { who: verified_sender.clone() }).await {
                    Ok(identity) => {
                        self.same_life(life, "checking inbound email sender")?;
                        if self.member_role(&identity.id)?.is_some() {
                            allowed = true;
                        }
                    }
                    Err(e) if e.code == ErrorCode::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
            if !allowed {
                let why = format!("sender {verified_sender} is not a brain member or on the allowlist");
                self.record_rejection(&verified_sender, &why);
                return Ok(InboundEmailReply::rejected("sender is not authorized to email this brain"));
            }
        }

        // Check owner's billing/overdraft standing before writing files or queueing jobs.
        if let Err(e) = self.writable().await {
            self.record_rejection(&req.envelope_from, &e.message);
            return Ok(InboundEmailReply::rejected(e.message));
        }

        // Re-read fresh config synchronously after awaits to respect concurrent
        // disable/rotate/wiki edits by the owner.
        let fresh_cfg = self.load_email_chute()?;
        if !fresh_cfg.enabled {
            self.record_rejection(&req.envelope_from, "email ingest is disabled for this brain");
            return Ok(InboundEmailReply::rejected("email ingest is disabled for this brain"));
        }
        if via_forwarding && (!fresh_cfg.forwarding_enabled || fresh_cfg.forwarding_token_sealed != matched_sealed_token) {
            self.record_rejection(&req.envelope_from, "invalid or revoked forwarding address");
            return Ok(InboundEmailReply::rejected("invalid or revoked forwarding address"));
        }

        let wikis = self.brain_wikis()?;
        let wiki = fresh_cfg.wiki.clone().or_else(|| wikis.first().cloned()).unwrap_or_else(|| "brain".into());
        if !valid_wiki(&wiki) {
            self.record_rejection(&req.envelope_from, "configured target wiki is invalid");
            return Ok(InboundEmailReply::rejected("configured target wiki is invalid"));
        }

        let (external_id, dedup_hash) = derive_external_id(&parsed, &req.envelope_from);
        let seen_key = format!("{wiki}:{dedup_hash}");
        // Check recent deliveries against live `runs` status: active or
        // succeeded runs deduplicate cleanly; failed (`held`/`blocked`) runs
        // are allowed to retry with a new attempt number.
        let mut retry_attempt: u32 = 0;
        if let Some(prev) = fresh_cfg.recent_deliveries.iter().rev().find(|d| d.key == seen_key) {
            match self.run_status(prev.run_id)?.as_deref() {
                Some("queued" | "running" | "succeeded") => {
                    return Ok(InboundEmailReply {
                        status: "duplicate".into(),
                        reject: None,
                        fragment: Some(name),
                        wiki: Some(wiki),
                        run: Some(prev.run_id),
                        external_id: Some(external_id),
                        attachments: Vec::new(),
                        skipped_attachments: Vec::new(),
                        gmail_confirmation: false,
                    });
                }
                _ => {
                    retry_attempt = prev.attempt.saturating_add(1);
                }
            }
        }

        let date_prefix = parsed
            .occurred_at
            .as_deref()
            .and_then(|s| s.get(..10))
            .map(str::to_string)
            .unwrap_or_else(|| utc_date_from_ms(now));

        // Ensure `<wiki>/` exists and store safe binary attachments in `<wiki>/raw/assets/`.
        let own_key = self.own_key()?;
        let mut writes: Vec<FileWrite> = Vec::new();
        let mut expect: BTreeMap<String, Option<String>> = BTreeMap::new();
        let mut saved_assets: Vec<SavedAsset> = Vec::new();
        let mut extra_skipped: Vec<String> = Vec::new();
        // Track written assets' `(path, sha, size)` so any Conflict verifies exact content.
        let mut written_assets: Vec<(String, String, u64)> = Vec::new();

        if !wikis.iter().any(|w| w == &wiki) {
            let idx_path = format!("{wiki}/index.md");
            if self.tree_row("main", &idx_path)?.is_none() {
                let parsed_path = RepoPath::parse(&idx_path).map_err(|e| CellError::invalid(e.to_string()))?;
                writes.push(FileWrite { path: parsed_path, bytes: Some(format!("# {wiki}\n").into_bytes()) });
                expect.insert(idx_path, None);
            }
        }

        for att in &parsed.binary_attachments {
            let sha = blob::sha256_hex(&att.bytes);
            let size = att.bytes.len() as u64;
            let primary = email_chute::asset_path(&wiki, &date_prefix, &att.filename, &sha, att.extension);
            let chosen_path = if expect.contains_key(&primary) {
                // Same exact content already staged in this commit.
                Some((primary, false))
            } else if self.tree_row("main", &primary)?.is_some() {
                if self.existing_asset_matches(&primary, &sha, size).await? {
                    Some((primary, false))
                } else {
                    // Existing path was modified in git; try a 24-hex disambiguated path.
                    let alt = email_chute::asset_path_disambiguated(&wiki, &date_prefix, &att.filename, &sha, att.extension);
                    if expect.contains_key(&alt) {
                        Some((alt, false))
                    } else if self.tree_row("main", &alt)?.is_some() {
                        if self.existing_asset_matches(&alt, &sha, size).await? {
                            Some((alt, false))
                        } else {
                            None
                        }
                    } else {
                        Some((alt, true))
                    }
                }
            } else {
                Some((primary, true))
            };

            let Some((path, needs_write)) = chosen_path else {
                extra_skipped.push(format!("{}: conflicting modified asset already exists in git", att.filename));
                continue;
            };
            let relative_resource = path.strip_prefix(&format!("{wiki}/")).unwrap_or(&path).to_string();
            if needs_write {
                let content = if att.bytes.len() >= blob::BLOB_MIN_BYTES {
                    self.put_blob_typed(&sha, att.bytes.clone(), Some(att.content_type)).await?;
                    blob::pointer(&sha, size).into_bytes()
                } else {
                    att.bytes.clone()
                };
                let parsed_path = RepoPath::parse(&path).map_err(|e| CellError::invalid(e.to_string()))?;
                writes.push(FileWrite { path: parsed_path, bytes: Some(content) });
                expect.insert(path.clone(), None);
                written_assets.push((path.clone(), sha.clone(), size));
            }
            saved_assets.push(SavedAsset {
                filename: att.filename.clone(),
                path,
                relative_resource,
                content_type: att.content_type.to_string(),
                size,
                sha256: sha,
            });
        }

        if !writes.is_empty() {
            // Re-verify config wasn't concurrently disabled/rotated before committing assets.
            let pre_commit = self.load_email_chute()?;
            if !pre_commit.enabled || (via_forwarding && (!pre_commit.forwarding_enabled || pre_commit.forwarding_token_sealed != matched_sealed_token)) {
                self.record_rejection(&req.envelope_from, "email chute was disabled or rotated during delivery");
                return Ok(InboundEmailReply::rejected("email chute was disabled or rotated during delivery"));
            }
            let commit_key = format!("email-assets:{wiki}:{}", &dedup_hash[..24]);
            let commit_msg = format!("email chute: store {} file(s) for {wiki}", writes.len());
            match self.commit(&commit_key, &writes, &expect, &commit_msg, &own_key, None, 0).await? {
                Wrote::Commit(_) => {}
                Wrote::Conflict(_) => {
                    // Concurrent delivery may have created the wiki index or identical
                    // content-addressed asset path; verify every path exists AND every
                    // asset holds the exact expected bytes/pointer.
                    for w in &writes {
                        if self.tree_row("main", w.path.as_str())?.is_none() {
                            return Err(CellError::new(ErrorCode::Conflict, format!("asset {} conflicted during email delivery", w.path.as_str())));
                        }
                    }
                    for (asset_p, sha, size) in &written_assets {
                        if !self.existing_asset_matches(asset_p, sha, *size).await? {
                            return Err(CellError::new(ErrorCode::Conflict, format!("asset {asset_p} content mismatch after concurrent commit")));
                        }
                    }
                }
            }
        }

        let meta = DeliveryMeta {
            envelope_from: &req.envelope_from,
            envelope_to: &req.envelope_to,
            via_forwarding,
            forwarding_alias: fresh_cfg.forwarding_alias.as_deref(),
            redact_token: req.token.as_deref(),
        };
        let markdown = render_email_markdown(&parsed, &meta, &saved_assets);
        let title = if parsed.subject.is_empty() {
            format!("Email from {}", parsed.from_address.as_deref().unwrap_or(&req.envelope_from))
        } else {
            parsed.subject.chars().take(256).collect()
        };
        let origin = match (via_forwarding, fresh_cfg.forwarding_alias.as_deref()) {
            (true, Some(alias)) => format!("email-chute:{alias}").chars().take(128).collect(),
            (true, None) => "email-chute:forwarding".to_string(),
            (false, _) => "email-chute".to_string(),
        };

        let decl = self.declared("ingest")?;
        let input = json!({
            "items": [{
                "source": "email",
                "externalId": external_id,
                "wiki": wiki,
                "title": title,
                "occurredAt": parsed.occurred_at,
                "markdown": markdown,
                "origin": origin,
            }]
        });
        let call_id = if retry_attempt == 0 {
            format!("email:{wiki}:{}", &dedup_hash[..32])
        } else {
            format!("email:{wiki}:{}:r{retry_attempt}", &dedup_hash[..32])
        };
        let inv = Invocation {
            principal: &own_key,
            asker: None,
            other: None,
            role: Role::Editor,
            op: "ingest",
            decl,
            id: call_id,
            input,
            depth: 0,
            via: Via::Call,
            trigger: Some("email".into()),
        };
        let answered = self.invoke(inv).await?;
        self.later();

        let result_val: Value = crate::json_text(answered.result.get()).unwrap_or(Value::Null);
        let run_id = result_val["run"].as_i64();

        let last_from = parsed.from_address.clone().unwrap_or_else(|| req.envelope_from.clone());
        self.mutate_email_chute(|fresh| {
            if let Some(rid) = run_id {
                fresh.recent_deliveries.retain(|d| d.key != seen_key);
                fresh.recent_deliveries.push(RecentDelivery {
                    key: seen_key.clone(),
                    run_id: rid,
                    attempt: retry_attempt,
                });
                if fresh.recent_deliveries.len() > RECENT_DELIVERIES_MAX {
                    let excess = fresh.recent_deliveries.len() - RECENT_DELIVERIES_MAX;
                    fresh.recent_deliveries.drain(..excess);
                }
            }
            if !answered.replayed {
                fresh.stats.received = fresh.stats.received.saturating_add(1);
                fresh.stats.last_received_at = Some(now);
                fresh.stats.last_from = Some(last_from);
                fresh.stats.last_error = None;
            }
        })?;

        let attachment_paths: Vec<String> = saved_assets.iter().map(|a| a.path.clone()).collect();
        let mut skipped_names: Vec<String> = parsed.skipped_attachments.iter().map(|s| format!("{}: {}", s.filename, s.reason)).collect();
        skipped_names.extend(extra_skipped);
        self.event(
            "email.received",
            &format!("captured email into {wiki}/raw/email/ ({} attachment(s))", attachment_paths.len()),
            json!({ "wiki": wiki, "run": run_id, "attachments": attachment_paths.len(), "viaForwarding": via_forwarding }),
        );

        Ok(InboundEmailReply {
            status: if answered.replayed { "duplicate".into() } else { "ingested".into() },
            reject: None,
            fragment: Some(name),
            wiki: Some(wiki),
            run: run_id,
            external_id: Some(external_id),
            attachments: attachment_paths,
            skipped_attachments: skipped_names,
            gmail_confirmation: false,
        })
    }

    fn record_rejection(&self, from: &str, why: &str) {
        let from_clipped: String = from.chars().take(128).collect();
        let why_clipped: String = why.chars().take(256).collect();
        let _ = self.mutate_email_chute(|fresh| {
            fresh.stats.rejected = fresh.stats.rejected.saturating_add(1);
            fresh.stats.last_from = Some(from_clipped);
            fresh.stats.last_error = Some(why_clipped);
        });
        self.event("email.rejected", &format!("rejected inbound email: {why}"), json!({ "why": why }));
    }
}
