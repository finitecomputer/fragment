//! Scripted curator fixtures: exercise the guide using real viewer reads and
//! editor writes. This is test code, not a curator runtime or model test.
use anyhow::{ensure, Result};
use fragment_core::npub;
use fragment_nip98::Keys;
use serde_json::{json, Value};

use crate::api::{Api, Call, Reply};
use crate::Suite;

const SOURCES: &str = "executive/datasets/sources.json";
const INCORPORATED: &str = "executive/datasets/incorporated.json";
const OUTPUT: &str = "executive/wiki/launch.md";
const PAGE: &str = "team/wiki/launch.md";

fn read(api: &Api, keys: &Keys, name: &str, path: &str) -> Result<Reply> {
    api.signed(keys, "GET", &format!("/api/f/{name}/file?path={}", crate::api::url_enc(path)), None)
}

fn write(api: &Api, keys: &Keys, name: &str, files: Value) -> Result<Value> {
    let r = api.signed(keys, "POST", &format!("/api/f/{name}/files"), Some(&json!({"files": files})))?;
    ensure!(r.status == 200, "writing fixture: {r}");
    Ok(r.body["commit"].clone())
}

// No in-memory watermarks: recover inputs and publication from parent files.
fn refresh(api: &Api, curator: &Keys, parent: &str) -> Result<Value> {
    let sources: Vec<Value> = serde_json::from_str(&read(api, curator, parent, SOURCES)?.text)?;
    let mut incorporated = json!({});
    let mut output = "---\nstatus: current\n---\n# Launch\n".to_string();
    for source in sources {
        let child = source["fragment"].as_str().unwrap();
        let path = source["paths"][0].as_str().unwrap();
        let mut verified = None;
        for _ in 0..3 {
            let before = api.status(curator, child)?;
            let page = read(api, curator, child, path)?;
            let after = api.status(curator, child)?;
            if before.status != 200 || page.status != 200 || after.status != 200 {
                // Withdraw claims, not just their label. Never use a cached page.
                return write(api, curator, parent, json!([
                    {"path": OUTPUT, "text": "---\nstatus: withdrawn\n---\n# Launch\nSource unavailable; refresh incomplete.\n"}
                ]));
            }
            let pin = &before.body["pins"]["main"];
            if pin.as_str().is_some_and(|p| !p.is_empty()) && *pin == after.body["pins"]["main"] {
                verified = Some((pin.clone(), page.text));
                break;
            }
        }
        let Some((revision, text)) = verified else {
            return write(api, curator, parent, json!([
                {"path": OUTPUT, "text": "---\nstatus: stale\n---\n# Launch\nSource moved repeatedly; refresh incomplete.\n"}
            ]));
        };
        // Synthetic sources are single facts; interpretation is deliberately fixed.
        output.push_str(&format!("\n{} Source: [{}]({}/#/{path}), main {}.\n", text.trim(), child, api.site_url(child, "").trim_end_matches('/'), revision.as_str().unwrap()));
        incorporated[child] = json!({"revision": revision, "pages": [path], "outputs": [OUTPUT]});
    }
    write(api, curator, parent, json!([
        {"path": OUTPUT, "text": output},
        {"path": INCORPORATED, "text": serde_json::to_string_pretty(&incorporated)?}
    ]))
}

pub(super) fn run(s: &mut Suite, api: &Api, owner: &Keys) -> Result<()> {
    let (curator, curator_session) = super::person(api)?;
    let mut children = Vec::new();
    for (label, fact) in [("research", "November research approved. Deepwater turbine prototype passed."), ("delivery", "November delivery planned.")] {
        let made = api.create_with(owner, json!({"label": s.name(label), "template": "brain", "visibility": "members"}))?;
        ensure!(made.status == 200, "child: {made}");
        let name = made.body["name"].as_str().unwrap().to_string();
        write(api, owner, &name, json!([{"path": PAGE, "text": fact}]))?;
        ensure!(api.share(&name, &npub::encode(curator.pubkey_hex()), "viewer")?.status == 200, "share child");
        children.push(name);
    }
    let made = api.create_with(&curator, json!({"label": s.name("executive"), "template": "brain", "visibility": "members"}))?;
    ensure!(made.status == 200, "parent: {made}");
    let parent = made.body["name"].as_str().unwrap();
    let sources: Vec<Value> = children.iter().map(|name| json!({"fragment": name, "paths": [PAGE]})).collect();
    write(api, &curator, parent, json!([{"path": SOURCES, "text": serde_json::to_string(&sources)?}]))?;
    let commit = refresh(api, &curator, parent)?;
    let output = read(api, &curator, parent, OUTPUT)?;
    let record: Value = serde_json::from_str(&read(api, &curator, parent, INCORPORATED)?.text)?;
    let mut cited = true;
    for child in &children {
        let pin = api.status(&curator, child)?.body["pins"]["main"].clone();
        cited &= record[child]["revision"] == pin && output.text.contains(pin.as_str().unwrap()) && output.text.contains(child);
        let search = super::search(api, &curator, child, json!({"q": "November"}))?;
        cited &= search.status == 200 && !super::results(&search).is_empty();
    }
    let stranger = api.person()?;
    s.ok("restricted_parent_cites_children", cited && api.status(&curator, parent)?.body["visibility"] == "members" && read(api, &stranger, parent, OUTPUT)?.status == 403, &output);
    s.ok("refresh_does_not_duplicate", refresh(api, &curator, parent)? == commit, "same parent commit on repeat refresh");

    // FIN-1049: parent index_status exposes search_with & incorporated_pins via
    // its file trigger alone; same-origin __search with `also` fans out to
    // children (returning hits for terms only in child pages, plus child URLs),
    // and __pins checks live child drift without a refresh run.
    let mut expected_children = children.clone();
    expected_children.sort();
    let parent_settled = s.eventually(super::WAIT, || {
        let st = super::index(api, &curator, parent);
        let sw: Vec<String> = st["search_with"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
        sw == expected_children && children.iter().all(|c| st["incorporated_pins"][c] == record[c]["revision"])
    });
    let st = super::index(api, &curator, parent);
    let search_with: Vec<String> = st["search_with"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
    s.ok("parent_index_status_exposes_children_and_pins", parent_settled, &st);

    // Write a child-only detail that is NOT in the parent's synthesis yet,
    // wait for the child's file trigger to index it, then verify federated
    // __search finds it AND __pins reports drift immediately without refreshing.
    write(api, owner, &children[0], json!([{"path": "team/wiki/details.md", "text": "# Details\n\nKestrel telemetry calibration passed."}]))?;
    ensure!(s.eventually(super::WAIT, || super::settled(api, owner, &children[0], 2)), "child detail page never indexed");
    let curator_site = format!("fragment_site={}", super::site_cookie(api, &curator_session, parent)?);
    let fed = api.call(Call {
        method: "POST",
        url: api.site_url(parent, "__search"),
        cookie: Some(curator_site.clone()),
        body: Some(json!({ "q": "Kestrel telemetry", "also": search_with }).to_string().into_bytes()),
        content_type: Some("application/json"),
        ..Call::default()
    })?;
    let fed_hit = fed.body["results"].as_array().and_then(|a| a.first());
    let has_child_hit = fed.status == 200
        && fed_hit.is_some_and(|h| h["fragment"] == children[0] && h["source"] == "team/wiki/details.md")
        && fed.body["urls"][&children[0]].as_str().is_some_and(|u| u.contains(&children[0]));
    s.ok("parent_page_search_federates_into_children", has_child_hit, &fed.body);

    let pins_resp = api.call(Call {
        method: "POST",
        url: api.site_url(parent, "__pins"),
        cookie: Some(curator_site.clone()),
        body: Some(json!({ "fragments": children }).to_string().into_bytes()),
        content_type: Some("application/json"),
        ..Call::default()
    })?;
    let live_pin_0 = api.status(&curator, &children[0])?.body["pins"]["main"].clone();
    let live_pin_1 = api.status(&curator, &children[1])?.body["pins"]["main"].clone();
    let drift_seen = pins_resp.status == 200
        && pins_resp.body["pins"][&children[0]]["state"] == "ok"
        && pins_resp.body["pins"][&children[0]]["main"] == live_pin_0
        && pins_resp.body["pins"][&children[0]]["main"] != record[&children[0]]["revision"]
        && pins_resp.body["pins"][&children[1]]["state"] == "ok"
        && pins_resp.body["pins"][&children[1]]["main"] == live_pin_1
        && pins_resp.body["pins"][&children[1]]["main"] == record[&children[1]]["revision"];
    s.ok("parent_page_pins_detect_live_child_drift", drift_seen, &pins_resp.body);

    // Real Chrome check: parent Brain's files viewer surfaces live child drift
    // on #status-line and fans out browser search into child Brains with badges
    // and direct links to each child origin.
    if let Some(mut chrome) = s.browser()? {
        let wait = std::time::Duration::from_secs(20);
        chrome.set_cookie(&format!("{}/", api.base), "fragment_session", &curator_session)?;
        let tab = chrome.open(&api.site_url(parent, "__signin?return=/"))?;
        chrome.viewport(&tab, 1280, 800, false)?;
        let _ = chrome.eval(&tab, "location.hash = '#/executive/wiki/launch.md'; true");
        let drift_ui = chrome.until(
            &tab,
            "document.getElementById('status')?.classList.contains('stale') && document.getElementById('status-line')?.textContent.includes('1 source updated')",
            wait,
        );
        s.ok(
            "parent_browser_status_shows_live_drift",
            drift_ui,
            chrome.eval(&tab, "document.getElementById('status-line')?.textContent ?? ''")?,
        );
        chrome.eval(&tab, "(() => { const q = document.getElementById('q'); q.value = 'November'; q.dispatchEvent(new Event('input', { bubbles: true })); return true; })()")?;
        let fed_ui = chrome.until(
            &tab,
            &format!(
                "document.querySelector('.hits .said')?.textContent.includes('across 3 sources') && [...document.querySelectorAll('.hit-from')].some((e) => e.textContent === {})",
                serde_json::to_string(&children[0])?
            ),
            wait,
        );
        chrome.eval(&tab, "(() => { const q = document.getElementById('q'); q.value = 'Kestrel telemetry'; q.dispatchEvent(new Event('input', { bubbles: true })); return true; })()")?;
        let child_only_ui = chrome.until(
            &tab,
            &format!(
                "document.querySelector('.hit .hit-from')?.textContent === {} && (document.querySelector('a.hit')?.getAttribute('href') || '').includes({})",
                serde_json::to_string(&children[0])?,
                serde_json::to_string(&children[0])?
            ),
            wait,
        );
        s.ok(
            "parent_browser_search_shows_federated_hits_and_child_badges",
            fed_ui && child_only_ui,
            chrome.eval(&tab, "document.querySelector('.hits')?.innerText ?? ''")?,
        );
    }

    // A committed publication with a lost acknowledgement, then a missed update
    // and deletion while the curator is down. Recover solely from fragment files.
    write(api, owner, &children[0], json!([{"path": PAGE, "text": "December research approved."}]))?;
    write(api, owner, &children[1], json!([{"path": PAGE, "delete": true}]))?;
    s.stop()?;
    let api = &s.start(false)?;
    refresh(api, &curator, parent)?;
    let withdrawn = read(api, &curator, parent, OUTPUT)?;
    write(api, owner, &children[1], json!([{"path": PAGE, "text": "December delivery planned."}]))?;
    let commit = refresh(api, &curator, parent)?;
    let output = read(api, &curator, parent, OUTPUT)?;
    s.ok("refresh_after_restart_reconciles", withdrawn.text.contains("status: withdrawn") && !withdrawn.text.contains("November") && output.text.contains("December") && !output.text.contains("November") && refresh(api, &curator, parent)? == commit, &output);

    let revoked = api.signed(owner, "DELETE", &format!("/api/f/{}/members/{}", children[1], npub::encode(curator.pubkey_hex())), None)?;
    ensure!(revoked.status == 200, "revoke: {revoked}");
    // A newer private fact must never appear in the parent, even with an old
    // incorporated revision and a formerly readable synthesis still present.
    write(api, owner, &children[1], json!([{"path": PAGE, "text": "Classified merger."}]))?;
    refresh(api, &curator, parent)?;
    let output = read(api, &curator, parent, OUTPUT)?;
    let denied = super::search(api, &curator, &children[1], json!({"q": "merger"}))?;
    s.ok("denied_child_not_disclosed", denied.status == 403 && output.text.contains("status: withdrawn") && !output.text.contains("Classified") && !output.text.contains("December"), &output);

    // Federated __search and __pins also refuse the revoked child with zero leak.
    let curator_site_after = format!("fragment_site={}", super::site_cookie(api, &curator_session, parent)?);
    let fed_revoked = api.call(Call {
        method: "POST",
        url: api.site_url(parent, "__search"),
        cookie: Some(curator_site_after.clone()),
        body: Some(json!({ "q": "Classified merger", "also": children }).to_string().into_bytes()),
        content_type: Some("application/json"),
        ..Call::default()
    })?;
    let revoked_marked_denied = fed_revoked.body["fragments"]
        .as_array()
        .is_some_and(|a| a.iter().any(|f| f["name"] == children[1] && f["state"] == "denied"));
    let pins_revoked = api.call(Call {
        method: "POST",
        url: api.site_url(parent, "__pins"),
        cookie: Some(curator_site_after),
        body: Some(json!({ "fragments": children }).to_string().into_bytes()),
        content_type: Some("application/json"),
        ..Call::default()
    })?;
    s.ok(
        "federated_page_routes_deny_revoked_child",
        fed_revoked.status == 200
            && revoked_marked_denied
            && !fed_revoked.text.contains("Classified")
            && pins_revoked.status == 200
            && pins_revoked.body["pins"][&children[1]]["state"] == "denied",
        json!({ "search": fed_revoked.body, "pins": pins_revoked.body }),
    );

    let (parent_only, parent_only_session) = super::person(api)?;
    let parent_only_site = format!("fragment_site={}", super::site_cookie(api, &parent_only_session, parent)?);
    // Share-link visitors (anonymous 401, signed-in non-member 403) are refused
    // at the door; a viewer of the parent alone (not of any child) gets 200 for
    // the parent with every child marked `denied` and zero child content/pins.
    let link_vis = api.signed(&curator, "PUT", &format!("/api/f/{parent}/visibility"), Some(&json!({ "visibility": "link" })))?;
    ensure!(link_vis.status == 200, "set link visibility: {link_vis}");
    let view_token = api.status(&curator, parent)?.body["view_token"].as_str().unwrap_or_default().to_string();
    let anon_search = api.call(Call {
        method: "POST",
        url: api.site_url(parent, &format!("__search?view={view_token}")),
        body: Some(json!({ "q": "Kestrel telemetry", "also": children }).to_string().into_bytes()),
        content_type: Some("application/json"),
        ..Call::default()
    })?;
    let anon_pins = api.call(Call {
        method: "POST",
        url: api.site_url(parent, &format!("__pins?view={view_token}")),
        body: Some(json!({ "fragments": children }).to_string().into_bytes()),
        content_type: Some("application/json"),
        ..Call::default()
    })?;
    let link_search = api.call(Call {
        method: "POST",
        url: api.site_url(parent, &format!("__search?view={view_token}")),
        cookie: Some(parent_only_site.clone()),
        body: Some(json!({ "q": "Kestrel telemetry", "also": children }).to_string().into_bytes()),
        content_type: Some("application/json"),
        ..Call::default()
    })?;
    let link_pins = api.call(Call {
        method: "POST",
        url: api.site_url(parent, &format!("__pins?view={view_token}")),
        cookie: Some(parent_only_site.clone()),
        body: Some(json!({ "fragments": children }).to_string().into_bytes()),
        content_type: Some("application/json"),
        ..Call::default()
    })?;
    ensure!(api.share(parent, &npub::encode(parent_only.pubkey_hex()), "viewer")?.status == 200, "add parent-only viewer");
    let viewer_search = api.call(Call {
        method: "POST",
        url: api.site_url(parent, "__search"),
        cookie: Some(parent_only_site.clone()),
        body: Some(json!({ "q": "Kestrel telemetry", "also": children }).to_string().into_bytes()),
        content_type: Some("application/json"),
        ..Call::default()
    })?;
    let viewer_pins = api.call(Call {
        method: "POST",
        url: api.site_url(parent, "__pins"),
        cookie: Some(parent_only_site),
        body: Some(json!({ "fragments": children }).to_string().into_bytes()),
        content_type: Some("application/json"),
        ..Call::default()
    })?;
    let viewer_children_denied = children.iter().all(|c| {
        viewer_search.body["fragments"].as_array().is_some_and(|a| a.iter().any(|f| f["name"] == *c && f["state"] == "denied"))
            && viewer_pins.body["pins"][c]["state"] == "denied"
    });
    s.ok(
        "share_link_and_parent_only_viewer_never_leak_children",
        anon_search.status == 401
            && anon_pins.status == 401
            && link_search.status == 403
            && link_pins.status == 403
            && viewer_search.status == 200
            && viewer_pins.status == 200
            && viewer_children_denied
            && !viewer_search.text.contains("Kestrel"),
        json!({ "anon_search": anon_search.status, "anon_pins": anon_pins.status, "link_search": link_search.status, "link_pins": link_pins.status, "viewer_search": viewer_search.body, "viewer_pins": viewer_pins.body }),
    );
    Ok(())
}
