//! `GET /api/notices` (FIN-458), `POST /api/notices/read`, and
//! `POST /api/notices/dismiss`: what a person is told now. The router
//! asks each owner for its own notices, in its own words, at once, and
//! puts them together, the most pressing first: their ledger's (their
//! agents stopped for want of credit, or running low), their Vault's (an
//! agent waiting on them for a secret: `vault::notices`), their computers'
//! (their own, then each agent's own),
//! then the registry's (invites waiting on their emails, access requests,
//! and operator-published broadcasts), then the move's (an offer to bring
//! an old agent over: `migrations::notices`), plus their own read/dismiss
//! acks from `PrincipalCell`. Each owner tells the person's pages when its
//! own change (`principal::calls::Changed`). An owner that does not answer
//! fails the read: a page says it couldn't refresh, never that nothing is told.

use futures_util::future::join;
use futures_util::future::join5;
use worker::*;

use crate::error::{CellError, CellResult};
use crate::ledger::{LedgerNotices, Route};
use crate::principal::calls::{DismissNoticeCall, ForgetNoticeAcksCall, MarkNoticesReadCall, NoticeAcks};
use crate::registry::calls::Call;
use crate::registry::invites::{NoticesOf, RegistryNotices};
use fragment_proto::notice::{DismissNotice, MarkNoticesRead};
use fragment_proto::{ErrorCode, IdentityKind};

const ACK_BODY_MAX_BYTES: usize = 32 * 1024;

pub(crate) async fn route(req: &Request, env: &Env, cfg: &crate::config::Config, url: &Url) -> CellResult<Response> {
    let who = crate::signer(env, req, url, &[]).await?;
    if who.identity.kind != IdentityKind::Person {
        return Err(CellError::new(ErrorCode::Forbidden, "notices are a person's: an agent's owner is told of it"));
    }
    let person = who.identity.id;
    let changelog = cfg.changelog_url(url);
    // a client that draws a notice's field, and every word of a card before
    // its actions (the shell's band), says so; any other is sent a Vault
    // ask's link in place of its field and its grant (`vault::notices`).
    // Every client is sent `quiet: true` notices, its own to keep out of a
    // banner (an inbox's alone: cell/shell/notifications.js, iOS's none).
    let fields = url.query_pairs().any(|(k, v)| k == "field" && v == "1");
    let asked = serde_json::to_string(&NoticesOf { person: person.clone(), changelog: changelog.clone() })
        .map_err(|e| CellError::host(format!("a registry call: {e}")))?;
    let ((ledger, vault, computer, registry, moves), acks) = join(
        join5(
            // its body is `{}` (`NoticesOf {}`): the ledger reads none of it
            crate::ledger::asked(env, &person, crate::ledger::NoticesOf::PATH, "{}".into()),
            crate::vault::notices(env, &person, fields),
            crate::computer::notices_for(env, &person),
            crate::registry_round_trip(env, NoticesOf::PATH, asked),
            crate::migrations::notices(env, cfg, &person),
        ),
        crate::principal::ask(env, &person, &NoticeAcks {}),
    )
    .await;
    // each of their computers' (their own, and each agent's own), or a
    // refusal (a deploy under way), forwarded as it answered
    let computers = match computer? {
        Ok(lists) => lists,
        Err(refused) => return Ok(refused),
    };
    let ledger_raw = ledger.map_err(CellError::from)?;
    let ledger: LedgerNotices = serde_json::from_slice(&ledger_raw)
        .map_err(|e| CellError::host(format!("ledger notices did not decode: {e}")))?;
    let mut registry: RegistryNotices = serde_json::from_slice(&registry?)
        .map_err(|e| CellError::host(format!("registry notices did not decode: {e}")))?;
    let platform = cfg.platform();
    if !registry.unseated_announcements.is_empty() {
        let recipient = fragment_core::notice::AnnouncementRecipient::classify(None, ledger.guest);
        for a in registry.unseated_announcements {
            if recipient.matches(a.audience) {
                registry.notices.notices.push(fragment_core::notice::announcement_to_notice(&a, &platform, changelog.as_deref()));
            }
        }
    }
    let fresh = fragment_core::notice::FreshSince { credit_at: ledger.credit_at, spending_at: ledger.spending_at };
    let ledger_bytes = serde_json::to_vec(&ledger.notices).map_err(|e| CellError::host(format!("ledger notices encode: {e}")))?;
    let registry_bytes = serde_json::to_vec(&registry.notices).map_err(|e| CellError::host(format!("registry notices encode: {e}")))?;
    let (vault, moves) = (vault?, moves?);
    // bounded: their computers are (computer.rs `theirs`)
    let owners: Vec<&[u8]> = [ledger_bytes.as_slice(), vault.as_slice()].into_iter().chain(computers.iter().map(Vec::as_slice)).chain([registry_bytes.as_slice(), moves.as_slice()]).collect();
    let finalized = fragment_core::notice::finalize(&owners, &acks?, &platform, changelog, fresh)
        .ok_or_else(|| CellError::host("an owner's notices did not decode as a notice list"))?;
    // stale read-only acks, guarded by `dismissed_at IS NULL AND read_at = ?`
    if !finalized.stale_acks.is_empty() {
        let _ = crate::principal::ask(env, &person, &ForgetNoticeAcksCall { stale: finalized.stale_acks }).await;
    }
    crate::json_answer(&finalized.list)
}

pub(crate) async fn mark_read(mut req: Request, env: &Env, url: &Url) -> CellResult<Response> {
    let body = crate::read_body(&mut req, ACK_BODY_MAX_BYTES).await?;
    let who = crate::signer(env, &req, url, &body).await?;
    if who.identity.kind != IdentityKind::Person {
        return Err(CellError::new(ErrorCode::Forbidden, "notices are a person's"));
    }
    let mark: MarkNoticesRead = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
    crate::principal::ask(env, &who.identity.id, &MarkNoticesReadCall { ids: mark.ids }).await?;
    crate::json_answer(&serde_json::json!({ "ok": true }))
}

pub(crate) async fn dismiss(mut req: Request, env: &Env, url: &Url) -> CellResult<Response> {
    let body = crate::read_body(&mut req, ACK_BODY_MAX_BYTES).await?;
    let who = crate::signer(env, &req, url, &body).await?;
    if who.identity.kind != IdentityKind::Person {
        return Err(CellError::new(ErrorCode::Forbidden, "notices are a person's"));
    }
    let d: DismissNotice = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
    crate::principal::ask(env, &who.identity.id, &DismissNoticeCall { id: d.id }).await?;
    crate::json_answer(&serde_json::json!({ "ok": true }))
}
