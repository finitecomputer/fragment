//! Delivery from a mail provider to a fragment. Only the entrypoint speaks
//! Cloudflare. Both it and the test lever route by SMTP envelope, never by
//! message headers. The destination supplies its own policy and storage.

use base64::Engine as _;
use fragment_core::inbound_email::{self, parse_recipient, Address, Delivery};
use fragment_proto::{limits, ErrorCode, FragmentKind};
use worker::wasm_bindgen::{self, prelude::*};
use worker::*;

use crate::config::Config;
use crate::error::{CellError, CellResult};
use crate::fragment::calls::{InboundEmailCall, InboundEmailReply};
use crate::fragment::FragmentCell;
use crate::js;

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
                if matches!(e.code, ErrorCode::HostFailed | ErrorCode::UpstreamFailed | ErrorCode::RegistryUnavailable | ErrorCode::Deploying | ErrorCode::NodeFull) {
                    return Err(Error::RustError(e.message));
                }
                InboundEmailReply::rejected(e.message)
            }
        };
        Ok(js::to_js(&reply))
    }
}

/// The preview lever checks the very same name that delivery will route to.
pub(crate) fn recipient(cfg: &Config, to: &str) -> Option<inbound_email::Recipient> {
    let domain = cfg.inbound_email_domain.as_deref()?;
    let suffix = cfg.host_label_suffix();
    parse_recipient(to, domain, cfg.inbound_email_prefix.as_deref(), (!suffix.is_empty()).then_some(suffix))
}

/// Routes a raw inbound email from either Cloudflare Email Routing or the
/// `/api/test/inbound-email` lever to its destination fragment DO.
pub(crate) async fn deliver(env: &Env, cfg: &Config, envelope_from: &str, envelope_to: &str, raw: &[u8]) -> CellResult<InboundEmailReply> {
    if raw.is_empty() {
        return Ok(InboundEmailReply::rejected("empty email message"));
    }
    if raw.len() > limits::INBOUND_EMAIL_MAX_BYTES {
        return Ok(InboundEmailReply::rejected(format!("email exceeds {} byte limit", limits::INBOUND_EMAIL_MAX_BYTES)));
    }
    if cfg.inbound_email_domain.is_none() {
        return Ok(InboundEmailReply::rejected("inbound email is not configured on this deployment"));
    }
    let Some(recipient) = recipient(cfg, envelope_to) else {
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
        Err(e) if e.code == ErrorCode::NotFound => Ok(InboundEmailReply::rejected("unknown recipient address")),
        Err(e) => Err(e),
    }
}

impl FragmentCell {
    /// Only an explicitly supported kind may receive mail. Do not relay
    /// email as an owner's instruction through an agent's linked door.
    pub(crate) async fn receive_inbound_email(&self, req: InboundEmailCall) -> CellResult<InboundEmailReply> {
        match self.kind()? {
            FragmentKind::Brain => self.receive_brain_email(req).await,
            FragmentKind::Agent => self.receive_agent_mail(req).await,
            _ => Ok(InboundEmailReply::rejected("recipient does not accept email")),
        }
    }

    /// The recipient supplies a sealed credential only when forwarding is
    /// enabled. Never fall back to a direct delivery on a bad or revoked token.
    pub(crate) async fn open_inbound_email(&self, req: &InboundEmailCall, sealed: Option<&str>, now: i64) -> CellResult<Delivery> {
        let opened;
        let address = match req.token.as_deref() {
            None => Address::Direct,
            Some(token) => {
                let sealed = sealed.ok_or_else(|| CellError::invalid("invalid or revoked forwarding address"))?;
                opened = crate::keys::open(&self.env, &self.scope(), sealed).await?;
                Address::Forwarding { token, expected: &opened.plaintext }
            }
        };
        let raw = base64::engine::general_purpose::STANDARD
            .decode(req.raw_base64.as_bytes())
            .map_err(|_| CellError::invalid("invalid base64 email payload"))?;
        inbound_email::prepare(&raw, &req.envelope_from, &req.envelope_to, address, now).map_err(CellError::invalid)
    }
}
