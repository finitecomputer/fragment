//! Brain Email Chute end-to-end tests (FIN-1123):
//! - Clean team address (`<brain>@<domain>`) with live member verification & extra allowed senders/domains
//! - Spoofed `From:` rejection without DKIM/DMARC pass
//! - Rotatable forwarding address (`<brain>+<token>@<domain>`) with immediate old-token revocation
//! - Private Gmail forwarding confirmation capture (never in `raw/` or `events`, owner in person only)
//! - HTML-only fallback, inline `.vtt` transcript attachment, magic-byte-verified binary attachments
//!   (inline in git < 1 MiB, R2 blob + LFS pointer >= 1 MiB), blocked executable/disguised attachments
//! - Duplicate `Message-ID` idempotency and untouched `log.md`
//! - Reverse states (dismiss confirmation, disable forwarding, disable email chute)

use std::time::Duration;

use anyhow::{ensure, Context as _, Result};
use base64::Engine as _;
use fragment_core::blob;
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::jobs;
use crate::api::{url_enc, Api};
use crate::Suite;

const WAIT: Duration = Duration::from_secs(60);

fn make_brain(s: &mut Suite, api: &Api, owner: &Keys, label_prefix: &str, wiki: &str) -> Result<String> {
    let name = s.named(api, owner, label_prefix)?;
    let r = api.signed(owner, "POST", "/api/fragments", Some(&json!({ "name": name, "template": "brain", "title": "Email Brain" })))?;
    ensure!(r.status == 200, "create brain {name}: {r}");
    let vis = api.signed(owner, "PUT", &format!("/api/f/{name}/visibility"), Some(&json!({ "visibility": "members" })))?;
    ensure!(vis.status == 200, "brain {name} members only: {vis}");
    let seed = api.signed(
        owner,
        "POST",
        &format!("/api/f/{name}/files"),
        Some(&json!({
            "files": [
                { "path": format!("{wiki}/index.md"), "text": format!("# {wiki}\n") },
                { "path": format!("{wiki}/log.md"), "text": "# Log\n\ninitial\n" }
            ]
        })),
    )?;
    ensure!(seed.status == 200, "seed wiki {wiki} on {name}: {seed}");
    Ok(name)
}

fn deliver_email(api: &Api, from: &str, to: &str, raw: &str) -> Result<crate::api::Reply> {
    api.unsigned(
        "POST",
        "/api/test/inbound-email",
        Some(&json!({ "from": from, "to": to, "raw": raw })),
    )
}

fn deliver_email_bytes(api: &Api, from: &str, to: &str, raw: &[u8]) -> Result<crate::api::Reply> {
    let b64 = base64::engine::general_purpose::STANDARD.encode(raw);
    api.unsigned(
        "POST",
        "/api/test/inbound-email",
        Some(&json!({ "from": from, "to": to, "rawBase64": b64 })),
    )
}

fn pending_captures(api: &Api, keys: &Keys, brain: &str) -> Result<Vec<Value>> {
    let r = api.op(keys, brain, "pending_captures", "pc-email", json!({ "limit": 100 }))?;
    ensure!(r.status == 200, "pending_captures on {brain}: {r}");
    Ok(r.body["result"]["captures"].as_array().cloned().unwrap_or_default())
}

fn settle_email_run(api: &Api, owner: &Keys, brain: &str, delivery: &crate::api::Reply) -> Result<Value> {
    let run_id = delivery.body["run"].as_i64().unwrap_or(0);
    ensure!(run_id > 0, "expected positive run id from delivery: {delivery}");
    Ok(jobs::settle(api, owner, brain, run_id, &["succeeded", "held", "blocked"], WAIT))
}

fn read_text(api: &Api, keys: &Keys, brain: &str, path: &str) -> Result<String> {
    let r = api.signed(keys, "GET", &format!("/api/f/{brain}/file?path={}", url_enc(path)), None)?;
    ensure!(r.status == 200, "GET file {path} on {brain}: {r}");
    Ok(r.text)
}

fn read_bytes(api: &Api, keys: &Keys, brain: &str, path: &str) -> Result<Vec<u8>> {
    let r = api.signed(keys, "GET", &format!("/api/f/{brain}/file?path={}", url_enc(path)), None)?;
    ensure!(r.status == 200, "GET bytes {path} on {brain}: {r}");
    Ok(r.bytes)
}

pub(super) fn run(s: &mut Suite, api: &Api, _parent_owner: &Keys) -> Result<()> {
    let cli_home = s.dir("brain-email-cli");
    s.login(api, &cli_home);
    let owner = s.cli_keys(&cli_home).context("CLI owner keys")?;
    let member = api.person()?;
    let viewer = api.person()?;
    let outsider = api.person()?;
    let owner_id = api.identity(&owner)?;
    let member_id = api.identity(&member)?;
    let viewer_id = api.identity(&viewer)?;
    let member_email = Api::email_of(&member);
    let viewer_email = Api::email_of(&viewer);
    let outsider_email = Api::email_of(&outsider);

    let brain = make_brain(s, api, &owner, "email-brain", "notes")?;
    ensure!(api.share(&brain, &member_id, "editor")?.status == 200, "add member as editor on {brain}");
    ensure!(api.share(&brain, &viewer_id, "viewer")?.status == 200, "add member as viewer on {brain}");
    let (agent, _) = api.own_agent(&owner)?;

    let team_addr = format!("{brain}@fragment.localhost");

    // 1. Default state is disabled; inbound email rejected cleanly without touching raw/.
    let initial = api.signed(&owner, "GET", &format!("/api/f/{brain}/email"), None)?;
    let disabled_drop = deliver_email(
        api,
        &member_email,
        &team_addr,
        &format!("From: {member_email}\r\nTo: {team_addr}\r\nSubject: Too early\r\nMessage-ID: <early-1@e2e.test>\r\n\r\nShould be rejected."),
    )?;
    let caps_before = pending_captures(api, &owner, &brain)?;
    s.ok(
        "email chute starts disabled and rejects inbound mail without writing raw/",
        initial.status == 200
            && initial.body["configured"] == true
            && initial.body["enabled"] == false
            && initial.body["address"] == team_addr
            && initial.body["effectiveWiki"] == "notes"
            && initial.body["forwardingEnabled"] == false
            && initial.body["forwardingAddress"].is_null()
            && disabled_drop.status == 200
            && disabled_drop.body["status"] == "rejected"
            && caps_before.is_empty(),
        json!({ "initial": initial.body, "drop": disabled_drop.body, "captures": caps_before.len() }),
    );

    // 2. Permissions: member, agent, and outsider cannot mutate; outsider cannot read.
    let member_put = api.signed(&member, "PUT", &format!("/api/f/{brain}/email"), Some(&json!({ "enabled": true })))?;
    let agent_put = api.signed(
        &agent,
        "PUT",
        &format!("/api/f/{brain}/email?for={owner_id}"),
        Some(&json!({ "enabled": true })),
    )?;
    let outsider_get = api.signed(&outsider, "GET", &format!("/api/f/{brain}/email"), None)?;
    let member_get = api.signed(&member, "GET", &format!("/api/f/{brain}/email"), None)?;
    s.ok(
        "email chute mutations are owner-in-person only; strangers cannot read; members see non-secret status",
        member_put.status == 403
            && agent_put.status == 403
            && outsider_get.status == 403
            && member_get.status == 200
            && member_get.body["address"] == team_addr,
        json!({ "memberPut": member_put.status, "agentPut": agent_put.status, "outsiderGet": outsider_get.status, "memberGet": member_get.body }),
    );

    // 3. Owner enables email chute; brain member delivers via clean team address.
    let enabled = api.signed(&owner, "PUT", &format!("/api/f/{brain}/email"), Some(&json!({ "enabled": true })))?;
    ensure!(enabled.status == 200 && enabled.body["enabled"] == true, "enable email chute: {enabled}");

    let member_raw = format!(
        "Authentication-Results: mx.cloudflare.net; spf=pass smtp.mailfrom={member_email}; dkim=pass header.d=e2e.test; dmarc=pass header.from=e2e.test\r\n\
         From: Team Member <{member_email}>\r\n\
         To: {team_addr}\r\n\
         Subject: Weekly field dispatch\r\n\
         Date: Mon, 07 Dec 2026 14:30:00 +0000\r\n\
         Message-ID: <dispatch-1@e2e.test>\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\n\
         Met with the archival team in Prague about cobaltmicrofilm preservation.\r\n"
    );
    // A real agent fragment is addressable by name but has no mail handler.
    // The visible To still points at the enabled brain. Only the envelope routes.
    let agent_name = s.named(api, &owner, "email-agent")?;
    let made = api.create_with(&owner, json!({ "name": agent_name, "template": "agent", "title": "Juniper" }))?;
    ensure!(made.status == 200, "create agent for inbound routing: {made}");
    let agent_addr = format!("{agent_name}@fragment.localhost");
    let unsupported = deliver_email(api, &member_email, &agent_addr, &member_raw)?;
    let settings = api.signed(&owner, "PUT", &format!("/api/f/{agent_name}/email"), Some(&json!({ "enabled": true })))?;
    s.ok(
        "the envelope routes mail, and brain email settings cannot turn on an agent inbox",
        unsupported.status == 200
            && unsupported.body["status"] == "rejected"
            && unsupported.body["reject"] == "recipient does not accept email"
            && settings.status == 400
            && pending_captures(api, &owner, &brain)?.is_empty(),
        json!({ "delivery": unsupported.body, "settings": settings.status }),
    );

    let delivered = deliver_email(api, &member_email, &team_addr, &member_raw)?;
    let run = settle_email_run(api, &owner, &brain, &delivered)?;
    let caps = pending_captures(api, &owner, &brain)?;
    let capture_path = caps.first().and_then(|c| c["path"].as_str()).unwrap_or("").to_string();
    let capture_text = if !capture_path.is_empty() { read_text(api, &owner, &brain, &capture_path)? } else { String::new() };
    let log_text = read_text(api, &owner, &brain, "notes/log.md")?;
    let searchable = s.eventually(WAIT, || {
        api.op(&owner, &brain, "search", "srch-email-1", json!({ "q": "cobaltmicrofilm" }))
            .ok()
            .and_then(|r| r.body["result"]["results"].as_array().cloned())
            .is_some_and(|res| res.iter().any(|h| h["path"].as_str() == Some(capture_path.as_str())))
    });
    s.ok(
        "brain member emails clean team address -> lands in notes/raw/email/, searchable, pending_captures, log.md untouched",
        delivered.status == 200
            && delivered.body["status"] == "ingested"
            && run["status"] == "succeeded"
            && capture_path.starts_with("notes/raw/email/2026-12-07-")
            && capture_path.ends_with(".md")
            && capture_text.contains("source_kind: \"email\"")
            && capture_text.contains("Weekly field dispatch")
            && capture_text.contains("cobaltmicrofilm")
            && log_text == "# Log\n\ninitial\n"
            && searchable,
        json!({ "delivered": delivered.body, "run": run["status"], "path": capture_path, "searchable": searchable }),
    );

    // 4. Duplicate Message-ID is idempotent (no second capture or commit).
    let dup = deliver_email(api, &member_email, &team_addr, &member_raw)?;
    let caps_after_dup = pending_captures(api, &owner, &brain)?;
    s.ok(
        "re-sending the same Message-ID is deduplicated cleanly with no new capture",
        dup.status == 200 && dup.body["status"] == "duplicate" && caps_after_dup.len() == caps.len(),
        json!({ "dup": dup.body, "captures": caps_after_dup.len() }),
    );

    // 5. Read-only viewer, non-member, unauthenticated mail, forged lower auth header, unaligned DKIM, and spoofed From: are rejected cleanly.
    let viewer_drop = deliver_email(
        api,
        &viewer_email,
        &team_addr,
        &format!(
            "Authentication-Results: mx.cloudflare.net; spf=pass; dmarc=pass header.from=e2e.test\r\n\
             From: {viewer_email}\r\nTo: {team_addr}\r\nSubject: Read-only viewer attempt\r\nMessage-ID: <viewer-1@e2e.test>\r\n\r\nViewers cannot write via email"
        ),
    )?;
    let outsider_drop = deliver_email(
        api,
        &outsider_email,
        &team_addr,
        &format!(
            "Authentication-Results: mx.cloudflare.net; spf=pass; dmarc=pass header.from=e2e.test\r\n\
             From: {outsider_email}\r\nTo: {team_addr}\r\nSubject: Uninvited\r\nMessage-ID: <out-1@e2e.test>\r\n\r\nHello"
        ),
    )?;
    let unauth_drop = deliver_email(
        api,
        &member_email,
        &team_addr,
        &format!("From: {member_email}\r\nTo: {team_addr}\r\nSubject: Missing Auth\r\nMessage-ID: <unauth-1@e2e.test>\r\n\r\nNo auth header"),
    )?;
    let forged_lower_drop = deliver_email(
        api,
        &member_email,
        &team_addr,
        &format!(
            "Authentication-Results: mx.cloudflare.net; spf=fail; dkim=none\r\n\
             Authentication-Results: forged.attacker; dmarc=pass; dkim=pass header.d=e2e.test\r\n\
             From: {member_email}\r\nTo: {team_addr}\r\nSubject: Forged Lower Auth\r\nMessage-ID: <forged-1@e2e.test>\r\n\r\nForged"
        ),
    )?;
    let unaligned_dkim_drop = deliver_email(
        api,
        "attacker@evil.example",
        &team_addr,
        &format!(
            "Authentication-Results: mx.cloudflare.net; dkim=pass header.d=evil.example\r\n\
             From: {member_email}\r\nTo: {team_addr}\r\nSubject: Unaligned DKIM\r\nMessage-ID: <spoof-1@e2e.test>\r\n\r\nFake member mail"
        ),
    )?;
    let caps_after_rej = pending_captures(api, &owner, &brain)?;
    s.ok(
        "read-only viewer, non-member, missing auth, forged lower auth header, and unaligned DKIM spoofed From: are rejected cleanly without writing raw/",
        viewer_drop.status == 200
            && viewer_drop.body["status"] == "rejected"
            && outsider_drop.status == 200
            && outsider_drop.body["status"] == "rejected"
            && unauth_drop.status == 200
            && unauth_drop.body["status"] == "rejected"
            && forged_lower_drop.status == 200
            && forged_lower_drop.body["status"] == "rejected"
            && unaligned_dkim_drop.status == 200
            && unaligned_dkim_drop.body["status"] == "rejected"
            && caps_after_rej.len() == caps.len(),
        json!({
            "viewer": viewer_drop.body,
            "outsider": outsider_drop.body,
            "unauth": unauth_drop.body,
            "forged": forged_lower_drop.body,
            "unaligned": unaligned_dkim_drop.body,
        }),
    );

    // 6. Owner configures extra allowed domain; matching external sender succeeds, non-matching rejected.
    let allow = api.signed(
        &owner,
        "PUT",
        &format!("/api/f/{brain}/email"),
        Some(&json!({ "allowedSenders": ["@partner.example"] })),
    )?;
    ensure!(allow.status == 200, "set allowedSenders: {allow}");
    let partner_ok = deliver_email(
        api,
        "donor@partner.example",
        &team_addr,
        &format!(
            "Authentication-Results: mx.cloudflare.net; spf=pass; dkim=pass header.d=partner.example; dmarc=pass header.from=partner.example\r\n\
             From: donor@partner.example\r\nTo: {team_addr}\r\nSubject: Partner grant\r\nMessage-ID: <partner-1@partner.example>\r\n\r\nApproved grant."
        ),
    )?;
    let partner_run = settle_email_run(api, &owner, &brain, &partner_ok)?;
    let other_rej = deliver_email(
        api,
        "donor@other.example",
        &team_addr,
        &format!(
            "Authentication-Results: mx.cloudflare.net; spf=pass; dmarc=pass header.from=other.example\r\n\
             From: donor@other.example\r\nTo: {team_addr}\r\nSubject: Nope\r\nMessage-ID: <other-1@other.example>\r\n\r\nRejected."
        ),
    )?;
    s.ok(
        "extra allowed domain accepts matching external sender on clean team address and rejects others",
        partner_ok.body["status"] == "ingested" && partner_run["status"] == "succeeded" && other_rej.body["status"] == "rejected",
        json!({ "partner": partner_ok.body, "run": partner_run["status"], "other": other_rej.body }),
    );

    // 7. Rotatable forwarding address accepts arbitrary external senders; member/agent never see token; rotation revokes old address immediately.
    let fwd1 = api.signed(
        &owner,
        "POST",
        &format!("/api/f/{brain}/email/rotate"),
        Some(&json!({ "forwardingAlias": "comms@hrf.org" })),
    )?;
    let fwd_addr1 = fwd1.body["forwardingAddress"].as_str().unwrap_or("").to_string();
    let token1 = fwd_addr1.split('+').nth(1).and_then(|s| s.split('@').next()).unwrap_or("").to_string();
    let member_view_fwd = api.signed(&member, "GET", &format!("/api/f/{brain}/email"), None)?;
    let agent_view_fwd = api.signed(&agent, "GET", &format!("/api/f/{brain}/email?for={owner_id}"), None)?;
    let ext_fwd = deliver_email(
        api,
        "journalist@outside.org",
        &fwd_addr1,
        &format!(
            "From: journalist@outside.org\r\nTo: comms@hrf.org, {fwd_addr1}\r\nSubject: {token1} press inquiry\r\nMessage-ID: <press-1@outside.org>\r\n\r\nFollowing up on the summit (sent to {fwd_addr1})."
        ),
    )?;
    let ext_run = settle_email_run(api, &owner, &brain, &ext_fwd)?;
    let caps_after_fwd = pending_captures(api, &owner, &brain)?;
    let fwd_path = caps_after_fwd.last().and_then(|c| c["path"].as_str()).unwrap_or("").to_string();
    let fwd_md = if !fwd_path.is_empty() { read_text(api, &owner, &brain, &fwd_path)? } else { String::new() };

    let fwd2 = api.signed(&owner, "POST", &format!("/api/f/{brain}/email/rotate"), Some(&json!({})))?;
    let fwd_addr2 = fwd2.body["forwardingAddress"].as_str().unwrap_or("").to_string();
    let old_fwd_rej = deliver_email(
        api,
        "journalist@outside.org",
        &fwd_addr1,
        &format!("From: journalist@outside.org\r\nTo: {fwd_addr1}\r\nSubject: Old token\r\nMessage-ID: <press-old@outside.org>\r\n\r\nShould fail."),
    )?;
    let new_fwd_ok = deliver_email(
        api,
        "journalist@outside.org",
        &fwd_addr2,
        &format!("From: journalist@outside.org\r\nTo: {fwd_addr2}\r\nSubject: New token\r\nMessage-ID: <press-new@outside.org>\r\n\r\nWorks."),
    )?;
    let new_fwd_run = settle_email_run(api, &owner, &brain, &new_fwd_ok)?;
    s.ok(
        "rotatable forwarding address works for external senders, redacts token from captured markdown, stays hidden from non-owners/agents, and revokes old token on rotate",
        fwd1.status == 200
            && fwd_addr1.contains('+')
            && fwd_addr2.contains('+')
            && fwd_addr1 != fwd_addr2
            && !token1.is_empty()
            && member_view_fwd.body["forwardingAddress"].is_null()
            && member_view_fwd.body["allowedSenders"].as_array().is_some_and(|a| a.is_empty())
            && agent_view_fwd.body["forwardingAddress"].is_null()
            && ext_fwd.body["status"] == "ingested"
            && ext_run["status"] == "succeeded"
            && fwd_md.contains("forwarding address (alias: comms@hrf.org)")
            && !fwd_md.contains(&token1)
            && !fwd_path.contains(&token1)
            && !caps_after_fwd.iter().any(|capture| capture.to_string().contains(&token1))
            && fwd_md.contains("[redacted]")
            && old_fwd_rej.body["status"] == "rejected"
            && new_fwd_ok.body["status"] == "ingested"
            && new_fwd_run["status"] == "succeeded",
        json!({ "rotated": fwd_addr1 != fwd_addr2, "oldRej": old_fwd_rej.body["status"], "newOk": new_fwd_ok.body["status"] }),
    );

    // 8. Gmail forwarding confirmation: requires Google authentication, captured privately, never in raw/ or events, owner in person only, clearable & auto-cleared on rotate.
    let caps_before_gmail = pending_captures(api, &owner, &brain)?;
    let gmail_raw = format!(
        "Authentication-Results: mx.cloudflare.net; spf=pass; dkim=pass header.d=google.com; dmarc=pass header.from=google.com\r\n\
         From: Gmail Team <forwarding-noreply@google.com>\r\n\
         To: {fwd_addr2}\r\n\
         Subject: Gmail Forwarding Confirmation - Receive Mail from comms@hrf.org\r\n\
         Message-ID: <gmail-confirm-1@google.com>\r\n\r\n\
         comms@hrf.org has requested to automatically forward mail to your email address.\r\n\
         Confirmation code: 98765432\r\n\
         To allow comms@hrf.org to automatically forward mail to your address, please click the link below:\r\n\
         https://mail-settings.google.com/mail/vf-123456-abcdef\r\n"
    );
    let gmail_res = deliver_email(api, "forwarding-noreply@google.com", &fwd_addr2, &gmail_raw)?;
    let caps_after_gmail = pending_captures(api, &owner, &brain)?;
    let owner_gmail = api.signed(&owner, "GET", &format!("/api/f/{brain}/email"), None)?;
    let member_gmail = api.signed(&member, "GET", &format!("/api/f/{brain}/email"), None)?;
    let agent_gmail = api.signed(&agent, "GET", &format!("/api/f/{brain}/email?for={owner_id}"), None)?;
    let events = api.signed(&owner, "GET", &format!("/api/f/{brain}/channels/events?limit=50"), None)?;
    let events_str = events.text.clone();
    let cleared = api.signed(&owner, "DELETE", &format!("/api/f/{brain}/email/confirmation"), None)?;
    // Send again, then rotate to confirm rotation clears pending confirmation automatically.
    let gmail_res2 = deliver_email(api, "forwarding-noreply@google.com", &fwd_addr2, &gmail_raw)?;
    let rotated_clear = api.signed(&owner, "POST", &format!("/api/f/{brain}/email/rotate"), Some(&json!({})))?;
    let fwd_addr3 = rotated_clear.body["forwardingAddress"].as_str().unwrap_or("").to_string();
    let token3 = fwd_addr3.split('+').nth(1).and_then(|s| s.split('@').next()).unwrap_or("");
    s.ok(
        "Gmail forwarding confirmation is captured privately for owner in person only, never written to raw/ or events, dismissible, and cleared on rotate",
        gmail_res.status == 200
            && gmail_res.body["status"] == "gmail_confirmation"
            && gmail_res.body["gmailConfirmation"] == true
            && gmail_res.body["confirmation"].is_null()
            && caps_after_gmail.len() == caps_before_gmail.len()
            && owner_gmail.body["gmailConfirmation"]["confirmationCode"] == "98765432"
            && owner_gmail.body["gmailConfirmation"]["confirmationUrl"] == "https://mail-settings.google.com/mail/vf-123456-abcdef"
            && member_gmail.body["gmailConfirmation"].is_null()
            && agent_gmail.body["gmailConfirmation"].is_null()
            && !events_str.contains("98765432")
            && !events_str.contains("vf-123456-abcdef")
            && (token3.is_empty() || !events_str.contains(token3))
            && cleared.status == 200
            && cleared.body["gmailConfirmation"].is_null()
            && gmail_res2.body["status"] == "gmail_confirmation"
            && rotated_clear.status == 200
            && rotated_clear.body["gmailConfirmation"].is_null(),
        json!({
            "gmail": gmail_res.body,
            "ownerConfirm": owner_gmail.body["gmailConfirmation"],
            "memberConfirm": member_gmail.body["gmailConfirmation"],
            "agentConfirm": agent_gmail.body["gmailConfirmation"],
            "cleared": cleared.body["gmailConfirmation"],
            "rotated": rotated_clear.body["gmailConfirmation"],
        }),
    );

    // 9. Multipart email: HTML-only fallback, inline .vtt transcript, safe PDF + PNG attachments,
    //    large (>= 1 MiB) PDF stored as R2 blob + LFS pointer, blocked .sh and disguised fake.pdf skipped.
    let pdf_small = b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n%%EOF\n";
    let png_small: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
    let mut pdf_big = Vec::with_capacity(blob::BLOB_MIN_BYTES + 2048);
    pdf_big.extend_from_slice(b"%PDF-1.7\n%");
    pdf_big.resize(blob::BLOB_MIN_BYTES + 1024, b'A');
    pdf_big.extend_from_slice(b"\n%%EOF\n");
    let pdf_big_sha = blob::sha256_hex(&pdf_big);

    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let boundary = "====FRAG_BOUNDARY_42====";
    let mut multipart = String::new();
    multipart.push_str(&format!(
        "Authentication-Results: mx.cloudflare.net; spf=pass; dkim=pass header.d=e2e.test; dmarc=pass header.from=e2e.test\r\n\
         From: {member_email}\r\n\
         To: {team_addr}\r\n\
         Subject: Q4 Board Meeting & Transcript\r\n\
         Date: Mon, 07 Dec 2026 16:00:00 +0000\r\n\
         Message-ID: <board-mtg-1@e2e.test>\r\n\
         MIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\r\n"
    ));
    // HTML-only body (no text/plain)
    multipart.push_str(&format!(
        "--{boundary}\r\n\
         Content-Type: text/html; charset=utf-8\r\n\r\n\
         <html><body><h1>Board Recap</h1><p>Quarterly <strong>roadmap</strong> approved with <a href=\"https://example.org/q4\">slides</a>.</p></body></html>\r\n"
    ));
    // Inline .vtt transcript
    multipart.push_str(&format!(
        "--{boundary}\r\n\
         Content-Type: text/vtt; name=\"meeting.vtt\"\r\n\
         Content-Disposition: attachment; filename=\"meeting.vtt\"\r\n\r\n\
         WEBVTT\r\n\r\n\
         00:00:01.000 --> 00:00:04.000\r\n\
         Alice: Prioritize zephyrarchive indexing next sprint.\r\n"
    ));
    // Small safe PDF
    multipart.push_str(&format!(
        "--{boundary}\r\n\
         Content-Type: application/pdf; name=\"brief.pdf\"\r\n\
         Content-Disposition: attachment; filename=\"brief.pdf\"\r\n\
         Content-Transfer-Encoding: base64\r\n\r\n\
         {}\r\n",
        b64(pdf_small)
    ));
    // Small safe PNG
    multipart.push_str(&format!(
        "--{boundary}\r\n\
         Content-Type: image/png; name=\"chart.png\"\r\n\
         Content-Disposition: attachment; filename=\"chart.png\"\r\n\
         Content-Transfer-Encoding: base64\r\n\r\n\
         {}\r\n",
        b64(png_small)
    ));
    // Large (>= 1 MiB) PDF -> R2 blob + LFS pointer
    multipart.push_str(&format!(
        "--{boundary}\r\n\
         Content-Type: application/pdf; name=\"annual-report.pdf\"\r\n\
         Content-Disposition: attachment; filename=\"annual-report.pdf\"\r\n\
         Content-Transfer-Encoding: base64\r\n\r\n\
         {}\r\n",
        b64(&pdf_big)
    ));
    // Blocked executable script
    multipart.push_str(&format!(
        "--{boundary}\r\n\
         Content-Type: application/octet-stream; name=\"evil.sh\"\r\n\
         Content-Disposition: attachment; filename=\"evil.sh\"\r\n\r\n\
         #!/bin/sh\necho nope\r\n"
    ));
    // Disguised PDF (invalid magic bytes)
    multipart.push_str(&format!(
        "--{boundary}\r\n\
         Content-Type: application/pdf; name=\"fake.pdf\"\r\n\
         Content-Disposition: attachment; filename=\"fake.pdf\"\r\n\r\n\
         MZNOTAPDFEXECUTABLE\r\n\
         --{boundary}--\r\n"
    ));

    let att_res = deliver_email_bytes(api, &member_email, &team_addr, multipart.as_bytes())?;
    let att_run = settle_email_run(api, &owner, &brain, &att_res)?;
    let caps_after_att = pending_captures(api, &owner, &brain)?;
    let att_note_path = caps_after_att.last().and_then(|c| c["path"].as_str()).unwrap_or("").to_string();
    let att_note = read_text(api, &owner, &brain, &att_note_path)?;

    // Check tree listing for saved vs blocked assets.
    let tree = api.signed(&owner, "GET", &format!("/api/f/{brain}/files"), None)?;
    let paths: Vec<String> = tree.body["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f["path"].as_str().map(str::to_string))
        .collect();
    let small_pdf_path = paths.iter().find(|p| p.starts_with("notes/raw/assets/") && p.contains("brief") && p.ends_with(".pdf")).cloned();
    let small_png_path = paths.iter().find(|p| p.starts_with("notes/raw/assets/") && p.contains("chart") && p.ends_with(".png")).cloned();
    let big_pdf_path = paths.iter().find(|p| p.starts_with("notes/raw/assets/") && p.contains("annual-report") && p.ends_with(".pdf")).cloned();
    let has_evil = paths.iter().any(|p| p.contains("evil") || p.contains("fake"));

    let small_pdf_bytes = match small_pdf_path.as_deref() {
        Some(p) => read_bytes(api, &owner, &brain, p)?,
        None => vec![],
    };
    let small_png_bytes = match small_png_path.as_deref() {
        Some(p) => read_bytes(api, &owner, &brain, p)?,
        None => vec![],
    };
    let big_pdf_bytes = match big_pdf_path.as_deref() {
        Some(p) => read_bytes(api, &owner, &brain, p)?,
        None => vec![],
    };
    let repo = api.status(&owner, &brain)?.body["repo"].as_str().unwrap_or("").to_string();
    let big_pdf_pointer = big_pdf_path.as_deref().and_then(|p| s.file_at(&repo, "main", p)).unwrap_or_default();

    let vtt_searchable = s.eventually(WAIT, || {
        api.op(&owner, &brain, "search", "srch-email-vtt", json!({ "q": "zephyrarchive" }))
            .ok()
            .and_then(|r| r.body["result"]["results"].as_array().cloned())
            .is_some_and(|res| res.iter().any(|h| h["path"].as_str() == Some(att_note_path.as_str())))
    });

    s.ok(
        "HTML fallback, inline .vtt transcript (searchable), safe PDF/PNG assets (< 1 MiB inline, >= 1 MiB R2 blob pointer), and blocked/disguised attachments skipped",
        att_res.status == 200
            && att_res.body["status"] == "ingested"
            && att_run["status"] == "succeeded"
            && att_note.contains("Quarterly **roadmap** approved")
            && att_note.contains("meeting.vtt")
            && att_note.contains("zephyrarchive")
            && att_note.contains("evil.sh")
            && att_note.contains("fake.pdf")
            && small_pdf_bytes == pdf_small
            && small_png_bytes == png_small
            && big_pdf_bytes == pdf_big
            && blob::parse(&big_pdf_pointer).is_some_and(|p| p.sha256 == pdf_big_sha && p.size == pdf_big.len() as u64)
            && !has_evil
            && vtt_searchable,
        json!({
            "res": att_res.body,
            "run": att_run["status"],
            "smallPdf": small_pdf_path,
            "smallPng": small_png_path,
            "bigPdf": big_pdf_path,
            "bigPdfPointer": String::from_utf8_lossy(&big_pdf_pointer),
            "hasEvil": has_evil,
            "vttSearchable": vtt_searchable,
        }),
    );

    // 9.5. Switching target wiki and re-delivering the same Message-ID succeeds cleanly (wiki-scoped call_id, no ConflictingBody).
    let switch_wiki = api.signed(&owner, "PUT", &format!("/api/f/{brain}/email"), Some(&json!({ "wiki": "press" })))?;
    ensure!(switch_wiki.status == 200 && switch_wiki.body["wiki"] == "press", "switch wiki: {switch_wiki}");
    let redeliver_other_wiki = deliver_email(api, &member_email, &team_addr, &member_raw)?;
    let other_wiki_run = settle_email_run(api, &owner, &brain, &redeliver_other_wiki)?;
    let restore_wiki = api.signed(&owner, "PUT", &format!("/api/f/{brain}/email"), Some(&json!({ "wiki": "" })))?;
    ensure!(restore_wiki.status == 200, "restore auto wiki: {restore_wiki}");
    s.ok(
        "switching target wiki and re-delivering the same Message-ID ingests into the new wiki without ConflictingBody",
        redeliver_other_wiki.status == 200
            && redeliver_other_wiki.body["status"] == "ingested"
            && redeliver_other_wiki.body["wiki"] == "press"
            && other_wiki_run["status"] == "succeeded",
        json!({ "redeliver": redeliver_other_wiki.body, "run": other_wiki_run["status"] }),
    );

    // 10. CLI commands (`fragment email status|enable|disable`) and reverse states.
    let cli_status = s.cli_json(api, &cli_home, &["email", "status", &brain, "--json"])?;
    let cli_disable = s.cli_json(api, &cli_home, &["email", "disable", &brain, "--json"])?;
    let cli_enable = s.cli_json(api, &cli_home, &["email", "enable", &brain, "--json"])?;
    s.ok(
        "CLI `fragment email status|disable|enable --json` works for the brain owner",
        cli_status["enabled"] == true
            && cli_status["address"] == team_addr
            && cli_disable["enabled"] == false
            && cli_enable["enabled"] == true,
        json!({ "status": cli_status, "disable": cli_disable, "enable": cli_enable }),
    );

    // 10.5. Real Brains Settings UI (`/brains` -> Email tab): verify owner sees clean address,
    //       forwarding address, private Gmail confirmation banner, stats, and can dismiss confirmation in-page.
    let ui_gmail = deliver_email(
        api,
        "forwarding-noreply@google.com",
        &fwd_addr3,
        &format!(
            "Authentication-Results: mx.cloudflare.net; spf=pass; dkim=pass header.d=google.com; dmarc=pass header.from=google.com\r\n\
             From: Gmail Team <forwarding-noreply@google.com>\r\n\
             To: {fwd_addr3}\r\n\
             Subject: Gmail Forwarding Confirmation - Receive Mail from comms@hrf.org\r\n\
             Message-ID: <gmail-confirm-ui@google.com>\r\n\r\n\
             comms@hrf.org has requested to automatically forward mail to your email address.\r\n\
             Confirmation code: 55443322\r\n\
             https://mail-settings.google.com/mail/vf-ui-55443322\r\n"
        ),
    )?;
    ensure!(ui_gmail.body["status"] == "gmail_confirmation", "ui gmail confirm: {ui_gmail}");
    if let Some(mut chrome) = s.browser()? {
        let me = api.signed(&owner, "GET", "/api/identities/me", None)?;
        let owner_email = me.body["email"].as_str().context("owner email for UI check")?;
        let owner_session = api.sign_in(owner_email)?;
        let ctx = chrome.another_context()?;
        chrome.set_cookie_in(&ctx, &format!("{}/", api.base), "fragment_session", &owner_session)?;
        let tab = chrome.open_in(&ctx, &format!("{}/brains", api.base))?;
        chrome.viewport(&tab, 1280, 900, false)?;
        let row_sel = format!("#brains-page .app-row[data-fragment=\"{brain}\"]");
        let email_tab_sel = format!("{row_sel} [data-action=email]");
        let ready = chrome.until(&tab, &format!("!!document.querySelector({})", serde_json::to_string(&email_tab_sel)?), WAIT);
        if ready {
            chrome.click(&tab, &email_tab_sel)?;
        }
        let panel_loaded = chrome.until(
            &tab,
            &format!(
                "(() => {{ const p = document.querySelector({}); return !!p && p.textContent.includes({}) && p.textContent.includes('55443322') && /Received:\\s*[1-9]/.test(p.textContent); }})()",
                serde_json::to_string(&format!("{row_sel} .app-email"))?,
                serde_json::to_string(&team_addr)?,
            ),
            WAIT,
        );
        if panel_loaded {
            if let Ok(dir) = std::env::var("BRAIN_EMAIL_SHOTS_DIR") {
                let dir = std::path::PathBuf::from(dir);
                let _ = std::fs::create_dir_all(&dir);
                let _ = chrome.eval(&tab, &format!("document.querySelector({})?.scrollIntoView({{ block: 'start' }})", serde_json::to_string(&row_sel)?));
                let _ = chrome.color_scheme(&tab, "light");
                let _ = chrome.viewport(&tab, 1280, 1000, false);
                let _ = chrome.screenshot(&tab, &dir.join("brain-email-1280-light.png"));
                let _ = chrome.color_scheme(&tab, "dark");
                let _ = chrome.screenshot(&tab, &dir.join("brain-email-1280-dark.png"));
                let _ = chrome.color_scheme(&tab, "light");
                let _ = chrome.viewport(&tab, 390, 900, true);
                let _ = chrome.eval(&tab, &format!("document.querySelector({})?.scrollIntoView({{ block: 'start' }})", serde_json::to_string(&row_sel)?));
                let _ = chrome.screenshot(&tab, &dir.join("brain-email-390-light.png"));
                let _ = chrome.color_scheme(&tab, "dark");
                let _ = chrome.screenshot(&tab, &dir.join("brain-email-390-dark.png"));
                let _ = chrome.color_scheme(&tab, "light");
                let _ = chrome.viewport(&tab, 1280, 900, false);
            }
            // Dismiss Gmail confirmation via UI button and verify it clears.
            chrome.click(&tab, &format!("{row_sel} [data-action=email-clear-confirm]"))?;
        }
        let dismissed = chrome.until(
            &tab,
            &format!("!document.querySelector({})", serde_json::to_string(&format!("{row_sel} .app-email-confirm"))?),
            WAIT,
        );
        let ui_text = chrome.eval(&tab, &format!("document.querySelector({})?.innerText ?? ''", serde_json::to_string(&format!("{row_sel} .app-email"))?))?;
        let _ = chrome.close(tab);
        s.ok(
            "Brains Settings UI (/brains -> Email tab) renders addresses, private Gmail confirmation, stats, and dismisses confirmation",
            ready && panel_loaded && dismissed,
            json!({ "ready": ready, "panelLoaded": panel_loaded, "dismissed": dismissed, "text": ui_text }),
        );
    }

    // 11. Reverse states: disable forwarding -> forwarding address rejected; disable email chute -> team address rejected.
    let dis_fwd = api.signed(&owner, "DELETE", &format!("/api/f/{brain}/email/forwarding"), None)?;
    let fwd_after_dis = deliver_email(
        api,
        "journalist@outside.org",
        &fwd_addr3,
        &format!("From: journalist@outside.org\r\nTo: {fwd_addr3}\r\nSubject: After disable\r\nMessage-ID: <after-dis-fwd@outside.org>\r\n\r\nNo."),
    )?;
    let dis_all = api.signed(&owner, "PUT", &format!("/api/f/{brain}/email"), Some(&json!({ "enabled": false })))?;
    let team_after_dis = deliver_email(
        api,
        &member_email,
        &team_addr,
        &format!("From: {member_email}\r\nTo: {team_addr}\r\nSubject: After disable\r\nMessage-ID: <after-dis-team@e2e.test>\r\n\r\nNo."),
    )?;
    s.ok(
        "disabling forwarding and disabling the email chute immediately reject subsequent mail",
        dis_fwd.status == 200
            && dis_fwd.body["forwardingEnabled"] == false
            && dis_fwd.body["forwardingAddress"].is_null()
            && fwd_after_dis.body["status"] == "rejected"
            && dis_all.status == 200
            && dis_all.body["enabled"] == false
            && team_after_dis.body["status"] == "rejected",
        json!({ "disFwd": dis_fwd.body, "fwdAfter": fwd_after_dis.body, "disAll": dis_all.body, "teamAfter": team_after_dis.body }),
    );

    Ok(())
}
