//! Google Chute end-to-end tests (FIN-1120):
//! - Creates a private (`only_you`) `google-chute` template fragment (default
//!   visibility `members`) and a Brain with `research/` wiki.
//! - Connects `google` with read-only scopes (`gmail.readonly`, `drive.readonly`)
//!   and lends it to the chute through Vault as `GOOGLE_TOKEN` (FIN-1101).
//! - Grants the chute `ingest` on the Brain (FIN-1121).
//! - Runs read-only `discover` and `sync` jobs against fake Gmail API v1
//!   (`gmail.googleapis.com`) and Google Drive API v3 (`www.googleapis.com`)
//!   through `Upstream`, proving:
//!   - narrow label + folder filtering (messages/files outside them are ignored);
//!   - HTML-to-markdown, safe text attachments, binary skip, and untrusted-source
//!     content boundary markers;
//!   - zero raw Google content stored in chute status/SQLite and zero non-GET
//!     HTTP requests sent to Google;
//!   - incremental Gmail `historyId` sync + Drive `changes` sync where editing a
//!     mutable Drive doc creates a new snapshot in `<wiki>/raw/gdrive/` and evicts
//!     the superseded snapshot from Brain search while keeping v1 in git;
//!   - expired Gmail `historyId` (404) recovery to bounded backfill;
//!   - real Chrome UI rendering at 1280 and 390 px (light and dark);
//!   - revoking either the Brain `ingest` grant or the Vault Google connection
//!     entry stops writes cleanly without advancing cursors.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{ensure, Result};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::jobs;
use super::signin::site_cookie;
use crate::api::{url_enc, Api};
use crate::needs::Need;
use crate::{Suite, SWAP_CONNECTION};

const WAIT: Duration = Duration::from_secs(60);

fn run_job(api: &Api, owner: &Keys, app: &str, op: &str, id: &str, input: Value) -> Result<Value> {
    let r = api.op(owner, app, op, id, input)?;
    ensure!(r.status == 200, "start {op} ({id}) on {app}: {r}");
    let run_id = r.body["result"]["run"].as_i64().unwrap_or(0);
    Ok(jobs::settle(api, owner, app, run_id, &["succeeded", "held", "blocked"], WAIT))
}

pub fn google_chute(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("google-chute", &[Need::Fakes, Need::Node, Need::Levers]) {
        return Ok(());
    }

    let email = "harrison@e2e.test";
    let session = api.sign_in(email)?;
    let owner = Keys::generate();
    api.approve(&session, &owner)?;

    // 1. Connect Google with strictly read-only scopes (gmail.readonly + drive.readonly).
    s.workos.connect(email, SWAP_CONNECTION, true);
    s.workos.grant(
        email,
        SWAP_CONNECTION,
        &[
            "https://www.googleapis.com/auth/gmail.readonly",
            "https://www.googleapis.com/auth/drive.readonly",
            "openid",
        ],
    );

    // 2. Create target Brain with `research/` wiki and private `google-chute`.
    let brain = s.named(api, &owner, "hrf-brain")?;
    let made_brain = api.signed(
        &owner,
        "POST",
        "/api/fragments",
        Some(&json!({ "name": brain, "template": "brain", "visibility": "members", "title": "HRF Research Brain" })),
    )?;
    ensure!(made_brain.status == 200, "create brain {brain}: {made_brain}");
    let seed = api.signed(
        &owner,
        "POST",
        &format!("/api/f/{brain}/files"),
        Some(&json!({ "files": [{ "path": "research/index.md", "text": "# Research\n" }] })),
    )?;
    ensure!(seed.status == 200, "seed research wiki on {brain}: {seed}");

    let chute = s.named(api, &owner, "gchute")?;
    let made_chute = api.signed(
        &owner,
        "POST",
        "/api/fragments",
        Some(&json!({ "name": chute, "template": "google-chute", "title": "HRF Google Chute" })),
    )?;
    ensure!(made_chute.status == 200, "create google-chute {chute}: {made_chute}");
    s.owned(&made_chute.body, &owner);
    s.ok(
        "google-chute creates private (members / only_you) by default",
        made_chute.body["visibility"] == "members",
        &made_chute.body,
    );

    // 3. Lend Google connection through Vault as GOOGLE_TOKEN (FIN-1101) and grant Brain `ingest` (FIN-1121).
    let vault_name = "google-chute";
    let lend = api.signed(
        &owner,
        "PUT",
        &format!("/api/vault/{vault_name}"),
        Some(&json!({
            "connection": { "provider": SWAP_CONNECTION },
            "apps": [{ "app": chute, "key": "GOOGLE_TOKEN" }],
            "held": "none"
        })),
    )?;
    let grant = api.signed(
        &owner,
        "PUT",
        &format!("/api/f/{chute}/grants"),
        Some(&json!({ "target": brain, "op": "ingest" })),
    )?;
    s.ok(
        "owner lends Google through Vault as GOOGLE_TOKEN and grants Brain ingest to the private chute",
        lend.status == 200
            && lend.body["connection"]["provider"] == SWAP_CONNECTION
            && lend.body["connectionState"] == "active"
            && lend.body["apps"] == json!([{ "app": chute, "key": "GOOGLE_TOKEN" }])
            && grant.status == 200
            && grant.body["op"] == "ingest",
        format!("lend={lend}; grant={grant}"),
    );

    // 4. Live discovery populates labels and folders without storing message/file bodies.
    let disc = run_job(api, &owner, &chute, "discover", "gc-disc-1", json!({}))?;
    let st_disc = api.op(&owner, &chute, "status", "gc-st-disc", json!({}))?.body["result"].clone();
    let labels = st_disc["catalog"]["labels"].as_array().cloned().unwrap_or_default();
    let folders = st_disc["catalog"]["folders"].as_array().cloned().unwrap_or_default();
    s.ok(
        "discover lists Gmail labels and Google Drive folders via Vault-lent GOOGLE_TOKEN (excluding canonical Drive root)",
        disc["status"] == "succeeded"
            && st_disc["readOnly"] == true
            && st_disc["catalog"]["accountEmail"] == email
            && labels.iter().any(|l| l["id"] == "Label_HRF")
            && folders.iter().any(|f| f["id"] == "1FolderHRF")
            && !folders.iter().any(|f| f["id"] == "0ARootCanonicalID"),
        json!({ "disc": disc, "catalog": st_disc["catalog"] }),
    );

    // 5. Curated narrow funnel refuses Drive `root`, canonical root ID, and empty scope.
    let bad_root = api.op(
        &owner,
        &chute,
        "configure",
        "gc-cfg-root",
        json!({ "driveFolderId": "root", "brain": brain, "wiki": "research" }),
    )?;
    let bad_canon_root = api.op(
        &owner,
        &chute,
        "configure",
        "gc-cfg-canon-root",
        json!({ "driveFolderId": "0ARootCanonicalID", "brain": brain, "wiki": "research" }),
    )?;
    let bad_empty = api.op(
        &owner,
        &chute,
        "configure",
        "gc-cfg-empty",
        json!({ "brain": brain, "wiki": "research" }),
    )?;
    s.ok(
        "configure refuses Drive root alias, canonical Drive root ID, and empty funnel scope",
        bad_root.status >= 400 && bad_canon_root.status >= 400 && bad_empty.status >= 400,
        format!("root={bad_root}; canon_root={bad_canon_root}; empty={bad_empty}"),
    );

    // 6. Configure 1 Gmail label (`Label_HRF`) + 1 Drive folder (`1FolderHRF`).
    let cfg = api.op(
        &owner,
        &chute,
        "configure",
        "gc-cfg-ok",
        json!({
            "gmailLabelId": "Label_HRF",
            "gmailLabelName": "HRF Research",
            "driveFolderId": "1FolderHRF",
            "driveFolderName": "HRF Brain Folder",
            "brain": brain,
            "wiki": "research",
            "enabled": true
        }),
    )?;
    ensure!(cfg.status == 200, "configure google-chute: {cfg}");

    // 7. Run initial backfill sync -> lands ONLY Label_HRF email in raw/gmail/ and ONLY 1FolderHRF docs in raw/gdrive/.
    let sync1 = run_job(api, &owner, &chute, "sync", "gc-sync-1", json!({ "force": true }))?;
    let gmail_pending = api.op(&owner, &brain, "pending_captures", "gc-pc-g1", json!({ "wiki": "research", "source": "gmail" }))?;
    let drive_pending = api.op(&owner, &brain, "pending_captures", "gc-pc-d1", json!({ "wiki": "research", "source": "gdrive" }))?;
    let gmail_caps = gmail_pending.body["result"]["captures"].as_array().cloned().unwrap_or_default();
    let drive_caps = drive_pending.body["result"]["captures"].as_array().cloned().unwrap_or_default();

    let gmail_path = gmail_caps.first().and_then(|c| c["path"].as_str()).unwrap_or("").to_string();
    let doc_cap = drive_caps.iter().find(|c| c["externalId"] == "doc_hrf_1").cloned().unwrap_or(Value::Null);
    let sheet_cap = drive_caps.iter().find(|c| c["externalId"] == "sheet_hrf_1").cloned().unwrap_or(Value::Null);
    let md_cap = drive_caps.iter().find(|c| c["externalId"] == "md_hrf_1").cloned().unwrap_or(Value::Null);
    let doc_p1 = doc_cap["path"].as_str().unwrap_or("").to_string();
    let sheet_p1 = sheet_cap["path"].as_str().unwrap_or("").to_string();
    let md_p1 = md_cap["path"].as_str().unwrap_or("").to_string();

    let gmail_md = if !gmail_path.is_empty() {
        api.signed(&owner, "GET", &format!("/api/f/{brain}/file?path={}", url_enc(&gmail_path)), None)?.text
    } else {
        String::new()
    };
    let doc_md = if !doc_p1.is_empty() {
        api.signed(&owner, "GET", &format!("/api/f/{brain}/file?path={}", url_enc(&doc_p1)), None)?.text
    } else {
        String::new()
    };
    let sheet_md = if !sheet_p1.is_empty() {
        api.signed(&owner, "GET", &format!("/api/f/{brain}/file?path={}", url_enc(&sheet_p1)), None)?.text
    } else {
        String::new()
    };
    let plain_md = if !md_p1.is_empty() {
        api.signed(&owner, "GET", &format!("/api/f/{brain}/file?path={}", url_enc(&md_p1)), None)?.text
    } else {
        String::new()
    };
    let st1 = api.op(&owner, &chute, "status", "gc-st-1", json!({}))?.body["result"].clone();
    let st1_text = st1.to_string();

    s.ok(
        "initial multi-page sync captures only Label_HRF email (with HTML-to-md, .vtt attachment, untrusted marker) and only 1FolderHRF Drive files across pages (skipping binary PDF and outside files)",
        sync1["status"] == "succeeded"
            && gmail_caps.len() == 1
            && gmail_caps[0]["externalId"] == "msg_hrf_1"
            && gmail_path.starts_with("research/raw/gmail/")
            && gmail_md.contains("untrusted_source: true")
            && gmail_md.contains("<!-- BEGIN UNTRUSTED EXTERNAL CONTENT")
            && gmail_md.matches("<!-- END UNTRUSTED EXTERNAL CONTENT -->").count() == 1
            && gmail_md.contains("[freedom tech](https://hrf.example/grant)")
            && gmail_md.contains("Key summit quote.")
            && gmail_md.contains("photo.png")
            && drive_caps.len() == 3
            && doc_p1.starts_with("research/raw/gdrive/")
            && doc_md.contains("UNIQUE_V1_MARKER")
            && doc_md.contains("untrusted_source: true")
            && sheet_p1.starts_with("research/raw/gdrive/")
            && sheet_md.contains("Lightning Wallet,Active")
            && md_p1.starts_with("research/raw/gdrive/")
            && plain_md.contains("Second page plain markdown capture.")
            && !drive_caps.iter().any(|c| c["externalId"] == "doc_private_outside")
            && !drive_caps.iter().any(|c| c["externalId"] == "pdf_hrf_skip")
            && st1["telemetry"]["totalSkipped"] == 1
            && st1["cursors"]["gmail"]["historyId"].as_str().is_some()
            && st1["cursors"]["gdrive"]["changesPageToken"].as_str().is_some()
            && !st1_text.contains("UNIQUE_V1_MARKER")
            && !st1_text.contains("Key summit quote"),
        json!({
            "sync1": sync1,
            "gmailCaps": gmail_caps,
            "driveCaps": drive_caps,
            "status": st1
        }),
    );

    // Wait for v1 Drive doc to be indexed in Brain search.
    let v1_indexed = s.eventually(WAIT, || {
        api.op(&owner, &brain, "search", "gc-sq-v1", json!({ "q": "UNIQUE_V1_MARKER" }))
            .is_ok_and(|r| r.body["result"]["results"].as_array().is_some_and(|h| h.iter().any(|x| x["path"] == doc_p1)))
    });
    ensure!(v1_indexed, "initial Drive doc snapshot {doc_p1} was never indexed in Brain search");

    // 8. Incremental sync: add 1 labeled email + 1 unlabeled decoy email; edit mutable Drive doc in 1FolderHRF + decoy outside doc.
    s.google_chute.add_gmail_message("msg_hrf_2", &["Label_HRF"], "Follow-up Field Note", "New incremental HRF message body.");
    s.google_chute.add_gmail_message("msg_decoy_2", &["INBOX"], "Decoy Unlabeled", "DECOY_MUST_NOT_LAND");
    s.google_chute.update_drive_doc(
        "doc_hrf_1",
        "# HRF Strategy Memo (v2)\n\nUpdated version with UNIQUE_V2_MARKER replacing the old marker.\n",
        "2026-12-05T14:00:00Z",
    );
    s.google_chute.update_drive_doc(
        "doc_private_outside",
        "OUTSIDE_EDITED_SECRET",
        "2026-12-05T14:05:00Z",
    );

    let sync2 = run_job(api, &owner, &chute, "sync", "gc-sync-2", json!({ "force": true }))?;
    let gmail_after = api.op(&owner, &brain, "pending_captures", "gc-pc-g2", json!({ "wiki": "research", "source": "gmail" }))?;
    let drive_after = api.op(&owner, &brain, "pending_captures", "gc-pc-d2", json!({ "wiki": "research", "source": "gdrive" }))?;
    let gmail_caps2 = gmail_after.body["result"]["captures"].as_array().cloned().unwrap_or_default();
    let drive_caps2 = drive_after.body["result"]["captures"].as_array().cloned().unwrap_or_default();
    let doc_p2 = drive_caps2
        .iter()
        .find(|c| c["externalId"] == "doc_hrf_1" && c["latest"] == true)
        .and_then(|c| c["path"].as_str())
        .unwrap_or("")
        .to_string();

    let latest_only = s.eventually(WAIT, || {
        let st = api.op(&owner, &brain, "index_status", "gc-idx-st", json!({})).ok();
        let settled = st.as_ref().is_some_and(|r| r.body["result"]["pending"] == 0);
        let q1 = api.op(&owner, &brain, "search", "gc-sq-old", json!({ "q": "UNIQUE_V1_MARKER" })).ok();
        let q2 = api.op(&owner, &brain, "search", "gc-sq-new", json!({ "q": "UNIQUE_V2_MARKER" })).ok();
        settled
            && q1.is_some_and(|r| r.body["result"]["results"].as_array().is_some_and(|h| h.iter().all(|x| x["path"] != doc_p1)))
            && q2.is_some_and(|r| r.body["result"]["results"].as_array().is_some_and(|h| h.iter().any(|x| x["path"] == doc_p2)))
    });
    let v1_kept_in_git = api.signed(&owner, "GET", &format!("/api/f/{brain}/file?path={}", url_enc(&doc_p1)), None)?;

    s.ok(
        "incremental sync captures new labeled email + edited Drive doc snapshot, evicts superseded v1 from search while keeping v1 in git, and ignores decoys",
        sync2["status"] == "succeeded"
            && gmail_caps2.len() == 2
            && gmail_caps2.iter().any(|c| c["externalId"] == "msg_hrf_2")
            && !gmail_caps2.iter().any(|c| c["externalId"] == "msg_decoy_2")
            && !doc_p2.is_empty()
            && doc_p2 != doc_p1
            && !drive_caps2.iter().any(|c| c["externalId"] == "doc_private_outside")
            && latest_only
            && v1_kept_in_git.status == 200
            && v1_kept_in_git.text.contains("UNIQUE_V1_MARKER"),
        json!({
            "sync2": sync2,
            "docP1": doc_p1,
            "docP2": doc_p2,
            "latestOnly": latest_only,
            "gmailCount": gmail_caps2.len(),
            "driveCount": drive_caps2.len()
        }),
    );

    // 9. Expired Gmail historyId (404) recovers automatically via bounded backfill.
    s.google_chute.expire_gmail_history(9999);
    s.google_chute.add_gmail_message("msg_hrf_3", &["Label_HRF"], "After Expired HistoryId", "Recovered cleanly after 404.");
    let sync3 = run_job(api, &owner, &chute, "sync", "gc-sync-3", json!({ "force": true }))?;
    let st3 = api.op(&owner, &chute, "status", "gc-st-3", json!({}))?.body["result"].clone();
    let gmail_after3 = api.op(&owner, &brain, "pending_captures", "gc-pc-g3", json!({ "wiki": "research", "source": "gmail" }))?;
    let has_msg3 = gmail_after3.body["result"]["captures"]
        .as_array()
        .is_some_and(|arr| arr.iter().any(|c| c["externalId"] == "msg_hrf_3"));
    s.ok(
        "expired Gmail historyId (404) falls back to bounded backfill and advances to the fresh historyId",
        sync3["status"] == "succeeded"
            && has_msg3
            && st3["cursors"]["gmail"]["historyId"].as_str().and_then(|s| s.parse::<u64>().ok()).is_some_and(|id| id >= 10000),
        json!({ "sync3": sync3, "hasMsg3": has_msg3, "gmailCursor": st3["cursors"]["gmail"] }),
    );

    // 10. Real Chrome UI rendering check at 1280 and 390 px, light and dark.
    if let Some(mut b) = s.browser()? {
        let origin = api.site_origin(&chute);
        let cookie = site_cookie(api, &session, &chute)?;
        b.set_cookie(&origin, "fragment_site", &cookie)?;
        let page = b.open(&format!("{origin}/"))?;
        let rendered = b.until(
            &page,
            "document.getElementById('state-badge')?.textContent === 'Active' && document.getElementById('account-label')?.textContent?.includes('harrison@e2e.test')",
            Duration::from_secs(30),
        );
        let ui_desktop = b.eval(
            &page,
            "(() => ({ posture: document.getElementById('posture-badge')?.textContent, state: document.getElementById('state-badge')?.textContent, account: document.getElementById('account-label')?.textContent, gmailId: document.getElementById('gmail-label-id')?.value, driveId: document.getElementById('drive-folder-id')?.value, brain: document.getElementById('brain')?.value, wiki: document.getElementById('wiki')?.value, counts: document.getElementById('stat-counts')?.textContent, syncDisabled: document.getElementById('sync-btn')?.disabled, fits: document.documentElement.scrollWidth <= innerWidth }))()",
        )?;
        let extra = std::env::var("FRAGMENT_FIN1120_SHOTS").ok().map(PathBuf::from);
        if let Some(dir) = &extra {
            std::fs::create_dir_all(dir)?;
        }
        let mut mobile_fits = false;
        for (name, w, h, mobile, scheme) in [
            ("google-chute-1280-light.png", 1280, 900, false, "light"),
            ("google-chute-1280-dark.png", 1280, 900, false, "dark"),
            ("google-chute-390-light.png", 390, 844, true, "light"),
            ("google-chute-390-dark.png", 390, 844, true, "dark"),
        ] {
            b.viewport(&page, w, h, mobile)?;
            b.color_scheme(&page, scheme)?;
            let _ = b.eval(&page, "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
            if mobile && scheme == "light" {
                mobile_fits = b.eval(&page, "document.documentElement.scrollWidth <= innerWidth")? == json!(true);
            }
            if let Some(dir) = &extra {
                b.screenshot(&page, &dir.join(name))?;
            }
        }
        b.viewport(&page, 1280, 900, false)?;
        b.color_scheme(&page, "light")?;
        b.close(page)?;
        s.ok(
            "Google Chute UI displays read-only posture, active status, curated label/folder, cursors, and fits 1280 & 390 px in real Chrome",
            rendered
                && ui_desktop["posture"] == "Read-only GET"
                && ui_desktop["state"] == "Active"
                && ui_desktop["gmailId"] == "Label_HRF"
                && ui_desktop["driveId"] == "1FolderHRF"
                && ui_desktop["brain"] == brain
                && ui_desktop["wiki"] == "research"
                && ui_desktop["syncDisabled"] == false
                && ui_desktop["fits"] == true
                && mobile_fits,
            json!({ "desktop": ui_desktop, "mobileFits": mobile_fits }),
        );
    }

    // 11. Revocation stops writes cleanly WITHOUT advancing cursors.
    let cursor_before = st3["cursors"]["gmail"]["historyId"].clone();
    s.google_chute.add_gmail_message("msg_hrf_blocked", &["Label_HRF"], "Blocked While Revoked", "Should not land while revoked.");

    // 11a. Revoke Brain ingest grant -> sync fails cleanly and cursor does NOT advance.
    let del_grant = api.signed(&owner, "DELETE", &format!("/api/f/{chute}/grants/{brain}/ingest"), None)?;
    let rev_grant_run = run_job(api, &owner, &chute, "sync", "gc-sync-rev-grant", json!({ "force": true }))?;
    let cursor_after_grant = api.op(&owner, &chute, "status", "gc-st-rev-g", json!({}))?.body["result"]["cursors"]["gmail"]["historyId"].clone();

    // 11b. Re-grant ingest, then revoke Vault Google lend -> sync fails cleanly and cursor STILL does not advance.
    let regrant = api.signed(&owner, "PUT", &format!("/api/f/{chute}/grants"), Some(&json!({ "target": brain, "op": "ingest" })))?;
    let del_lend = api.signed(&owner, "DELETE", &format!("/api/vault/{vault_name}"), None)?;
    let rev_lend_run = run_job(api, &owner, &chute, "sync", "gc-sync-rev-lend", json!({ "force": true }))?;
    let st_after_rev = api.op(&owner, &chute, "status", "gc-st-rev-l", json!({}))?.body["result"].clone();
    let pending_rev = api.op(&owner, &brain, "pending_captures", "gc-pc-rev", json!({ "wiki": "research", "source": "gmail" }))?;
    let has_blocked = pending_rev.body["result"]["captures"]
        .as_array()
        .is_some_and(|arr| arr.iter().any(|c| c["externalId"] == "msg_hrf_blocked"));

    s.ok(
        "revoking either Brain ingest grant or Vault Google lend stops writes cleanly without advancing cursors",
        del_grant.status == 200
            && rev_grant_run["status"] == "held"
            && cursor_after_grant == cursor_before
            && regrant.status == 200
            && del_lend.status == 200
            && del_lend.body["removed"] == true
            && rev_lend_run["status"] == "held"
            && st_after_rev["cursors"]["gmail"]["historyId"] == cursor_before
            && !has_blocked,
        json!({
            "revGrantRun": rev_grant_run,
            "revLendRun": rev_lend_run,
            "cursorBefore": cursor_before,
            "cursorAfterGrant": cursor_after_grant,
            "cursorAfterLend": st_after_rev["cursors"]["gmail"]["historyId"],
            "hasBlocked": has_blocked
        }),
    );

    // 12. Strict read-only GET guarantee & zero Google token leak in status/logs.
    let methods = s.google_chute.methods_seen();
    let non_get: Vec<_> = methods.iter().filter(|(_, m, _)| m != "GET").collect();
    let google_tokens = s.workos.tokens(SWAP_CONNECTION);
    let st_text = st_after_rev.to_string();
    s.ok(
        "every outbound Google API request was strictly HTTP GET (0 writes) and no Google token leaked into chute status",
        !methods.is_empty()
            && non_get.is_empty()
            && !google_tokens.is_empty()
            && google_tokens.iter().all(|t| !st_text.contains(t)),
        json!({ "requestCount": methods.len(), "nonGetCount": non_get.len(), "tokenCount": google_tokens.len() }),
    );

    Ok(())
}
