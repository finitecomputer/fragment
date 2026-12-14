//! A private home shares nothing beyond its members (FIN-1254, gap 6;
//! Paul, 2026-12-11: "Public apps shouldn't be on the home they should be
//! on finite.place"), the `members-only` section: `FRAGMENT_SHARING=members`,
//! which a home's release sets (`fragment_core::permit::Shareable`).
//!
//! Goal: on the plain node, an app shared by link opens for an outsider by
//! its link, and a public one for anyone, at its own address, its public
//! address and the platform's. Started again sharing nothing beyond its
//! members (`Shape::MembersOnly`), each says `members` and
//! `membersOnlyHere`, and opens for no one outside, by its link or as
//! anyone, at any of those addresses, while its owner and its members still
//! reach it. A new app is members only. Link and public are refused (403
//! `members_only_here`): by the API's visibility, by a create that asks for
//! one (which makes nothing), by the share sheet's form (which offers
//! neither, and says why) and by the CLI (whose `open` says why), while
//! members only is still set; a deploy whose fragment.json names `public`
//! shares nothing. The owner's list says members of each, a row sent on
//! the home too. Started plain again (the way back), each is served as its
//! owner set it, since nothing was rewritten, its row in the owner's list
//! says so (the row sent on the home kept what was set), and the app made
//! on the home stays members only.

use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use anyhow::{Context, Result};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::share::{armed, post};
use super::signin::with_session;
use super::templates::{email_of, person};
use crate::api::{Api, Call};
use crate::{Need, Suite};

/// What the cell says of a link or public refused here (reach.rs).
const REFUSED: &str = "nothing here is shared beyond its members";
/// The refusal's reason (`Reason::MembersOnlyHere`).
const REASON: &str = "members_only_here";
/// The share sheet's line where nothing is shared beyond its members.
const SHEET_LINE: &str = "Nothing here is shared by link or made public.";

/// A query's id, new each call.
static CALLS: AtomicU32 = AtomicU32::new(0);

/// The todo template's query, at the platform's address, by `keys` (or
/// anyone): its status.
fn listed(api: &Api, name: &str, keys: Option<&Keys>) -> u16 {
    let body = json!({ "id": format!("members-only-{}", CALLS.fetch_add(1, Ordering::Relaxed)), "input": {} });
    let path = format!("/api/f/{name}/ops/list");
    let r = match keys {
        Some(k) => api.signed(k, "POST", &path, Some(&body)),
        None => api.unsigned("POST", &path, Some(&body)),
    };
    r.map(|r| r.status).unwrap_or(0)
}

/// Whether `url`'s page is the app itself, served (its client script):
/// its status, and that.
fn served(api: &Api, url: &str) -> (u16, bool) {
    match api.call(Call { method: "GET", url: url.to_string(), ..Call::default() }) {
        Ok(r) => (r.status, r.status == 200 && r.text.contains("__fragment.js")),
        Err(_) => (0, false),
    }
}

/// What someone outside `name` reaches of it: its own address as anyone
/// and by its share link (`token`), its public address (if any) as
/// anyone, and the platform's as anyone and signed in (`stranger`).
fn outside(api: &Api, name: &str, token: &str, address: Option<&str>, stranger: &Keys) -> Value {
    let (page, page_app) = served(api, &api.site_url(name, ""));
    let (link, link_app) = served(api, &api.site_url(name, &format!("?view={token}")));
    let (addr, addr_app) = address.map(|a| served(api, a)).unwrap_or((0, false));
    json!({
        "page": [page, page_app],
        "byLink": [link, link_app],
        "address": [addr, addr_app],
        "platform": listed(api, name, None),
        "signed": listed(api, name, Some(stranger)),
    })
}

/// Whether `outside`'s answer lets no one in anywhere.
fn shut(o: &Value) -> bool {
    ["page", "byLink", "address"].iter().all(|k| o[k][1] == false) && o["platform"] != 200 && o["signed"] != 200
}

/// A status's visibility, and what it says of the deployment.
fn said(api: &Api, owner: &Keys, name: &str) -> Value {
    match api.status(owner, name) {
        Ok(r) => json!({ "status": r.status, "visibility": r.body["visibility"], "membersOnlyHere": r.body["membersOnlyHere"], "linkShut": r.body["linkShut"] }),
        Err(e) => json!({ "error": format!("{e:#}") }),
    }
}

/// The owner's list's row of `name`: its sharing (`Sharing`), as the list
/// shows it.
fn row(api: &Api, owner: &Keys, name: &str) -> Value {
    match api.signed(owner, "GET", "/api/fragments", None) {
        Ok(r) => r.body["fragments"].as_array().and_then(|rows| rows.iter().find(|f| f["name"] == name)).map_or(Value::Null, |f| f["sharing"].clone()),
        Err(e) => json!({ "error": format!("{e:#}") }),
    }
}

/// Whether a CLI run with `--json` was refused with the home's words.
fn cli_refused(out: &std::process::Output) -> bool {
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    !out.status.success() && v["ok"] == false && v["error"]["message"].as_str().is_some_and(|m| m.contains(REFUSED))
}

pub fn members_only(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("members-only", &[Need::Fakes, Need::Node, Need::Levers]) {
        return Ok(());
    }
    let (owner, _) = person(api)?;
    let member = api.person()?;
    let stranger = api.person()?;
    let member_id = api.identity(&member)?;
    let make = |api: &Api, label: &str, visibility: Option<&str>| -> Result<(String, u16)> {
        let name = api.qualified(&owner, label)?;
        let mut body = json!({ "name": name, "template": "todo" });
        if let Some(v) = visibility {
            body["visibility"] = json!(v);
        }
        let r = api.create_with(&owner, body)?;
        Ok((name, r.status))
    };
    let (linked, made_linked) = make(api, &s.name("home-linked"), Some("link"))?;
    let (public, made_public) = make(api, &s.name("home-public"), Some("public"))?;
    anyhow::ensure!(made_linked == 200 && made_public == 200, "making the plain node's apps: {made_linked} {made_public}");
    for name in [&linked, &public] {
        let r = api.share(name, &member_id, "viewer")?;
        anyhow::ensure!(r.status == 200, "{member_id} a viewer of {name}: {r}");
    }
    let claimed = api.signed(&owner, "PUT", &format!("/api/f/{public}/address"), Some(&json!({ "label": s.name("homepub") })))?;
    anyhow::ensure!(claimed.status == 200, "a public address for {public}: {claimed}");
    let address = claimed.body["address"]["url"].as_str().context("a claimed address answers its URL")?.to_string();
    let token = |api: &Api, name: &str| api.status(&owner, name).ok().and_then(|r| r.body["viewToken"].as_str().map(str::to_string)).unwrap_or_default();
    let (linked_token, public_token) = (token(api, &linked), token(api, &public));

    // valid, as each owner sets it: what an outsider reaches
    let linked_plain = outside(api, &linked, &linked_token, None, &stranger);
    let public_plain = outside(api, &public, &public_token, Some(&address), &stranger);
    s.ok(
        "plain (FRAGMENT_SHARING unset): an app shared by link opens by its link, and a public one for anyone at its own address, its public address and the platform's",
        linked_plain["byLink"][1] == true && linked_plain["page"][1] == false && public_plain["page"][1] == true && public_plain["address"][1] == true && public_plain["platform"] == 200 && public_plain["signed"] == 200,
        json!({ "linked": linked_plain, "public": public_plain }),
    );

    s.stop()?;
    // a start that failed leaves no node to stop, and says why itself
    let made_on_home = match s.start_members_only() {
        Ok(home) => {
            let checked = on_the_home(s, &home, &owner, &member, &stranger, [&linked, &public], [&linked_token, &public_token], &address);
            s.stop()?;
            checked
        }
        Err(e) => Err(e.context("starting the node sharing nothing beyond its members")),
    };

    // the way back: plain again, each is served as its owner set it
    let api = s.start(false)?;
    let linked_back = outside(&api, &linked, &linked_token, None, &stranger);
    let public_back = outside(&api, &public, &public_token, Some(&address), &stranger);
    let fresh = made_on_home.as_ref().ok().cloned();
    let fresh_said = fresh.as_deref().map(|f| said(&api, &owner, f)).unwrap_or(json!("not made"));
    // the public app's row was last sent on the home (its invite)
    let rows = [row(&api, &owner, &linked), row(&api, &owner, &public)];
    s.ok(
        "started plain again, each is served as its owner set it (nothing was rewritten): the linked app opens by its link, the public one for anyone at every address; the app made on the home stays members only",
        said(&api, &owner, &linked)["visibility"] == "link"
            && said(&api, &owner, &public)["visibility"] == "public"
            && linked_back["byLink"][1] == true
            && public_back["page"][1] == true
            && public_back["address"][1] == true
            && public_back["platform"] == 200
            && fresh_said["visibility"] == "members",
        json!({ "linked": linked_back, "public": public_back, "madeOnHome": fresh_said }),
    );
    s.ok(
        "the owner's list says so too: link and public, the row sent on the home as well (it kept what its owner set)",
        rows[0]["visibility"] == "link" && rows[1]["visibility"] == "public" && rows[1]["invites"] == 1,
        json!(rows),
    );
    made_on_home.map(|_| ())
}

/// The checks on the node sharing nothing beyond its members; the app it
/// made there, for the way back.
#[allow(clippy::too_many_arguments)]
fn on_the_home(s: &mut Suite, api: &Api, owner: &Keys, member: &Keys, stranger: &Keys, apps: [&String; 2], tokens: [&String; 2], address: &str) -> Result<String> {
    let [linked, public] = apps;
    let [linked_token, public_token] = tokens;
    // an app set to link or public before: served as members only
    let before = [said(api, owner, linked), said(api, owner, public)];
    s.ok(
        "each app set to link or public before says members, and that nothing here is shared beyond its members (`membersOnlyHere`)",
        before.iter().all(|b| b["visibility"] == "members" && b["membersOnlyHere"] == true && b["linkShut"].is_null()),
        json!(before),
    );
    let linked_now = outside(api, linked, linked_token, None, stranger);
    let public_now = outside(api, public, public_token, Some(address), stranger);
    s.ok(
        "no one outside reaches either, by its link or as anyone, at its own address, its public address or the platform's",
        shut(&linked_now) && shut(&public_now),
        json!({ "linked": linked_now, "public": public_now }),
    );
    let inside = [listed(api, linked, Some(owner)), listed(api, public, Some(member))];
    s.ok("its owner and its members still reach it", inside == [200, 200], json!(inside));

    // the owner's list: members, a row sent before and one sent here (an
    // invite, which the row counts, sends it again)
    let invited = api.signed(owner, "POST", &format!("/api/f/{public}/invites"), Some(&json!({ "email": format!("{}@home.test", s.name("invitee")), "role": "viewer" })))?;
    let sent = s.eventually(Duration::from_secs(20), || row(api, owner, public)["invites"] == 1);
    let rows = [row(api, owner, linked), row(api, owner, public)];
    s.ok(
        "the owner's list says members of each, the row it took before and the row sent here",
        invited.status == 200 && sent && rows.iter().all(|r| r["visibility"] == "members"),
        json!({ "invited": invited.status, "rows": rows }),
    );

    // a new app: members only
    let fresh = api.qualified(owner, &s.name("home-new"))?;
    let refused_make = api.create_with(owner, json!({ "name": fresh, "template": "todo", "visibility": "public" }))?;
    let nothing = api.status(owner, &fresh)?.status;
    let made = api.create_with(owner, json!({ "name": fresh, "template": "todo" }))?;
    let fresh_said = said(api, owner, &fresh);
    s.ok(
        "a create that asks for public is refused (403 members_only_here) and makes nothing; made with no visibility asked, a new app is members only",
        refused_make.status == 403 && refused_make.body["reason"] == REASON && refused_make.message().contains(REFUSED) && nothing == 404 && made.status == 200 && fresh_said["visibility"] == "members",
        json!({ "refused": refused_make.body, "status": nothing, "made": made.status, "said": fresh_said }),
    );

    // the API's visibility: link and public refused, members still set
    let set = |v: &str| api.signed(owner, "PUT", &format!("/api/f/{fresh}/visibility"), Some(&json!({ "visibility": v })));
    let (link, public_set, members) = (set("link")?, set("public")?, set("members")?);
    s.ok(
        "its visibility refuses link and public (403 members_only_here, in plain words) and still takes members only",
        [&link, &public_set].iter().all(|r| r.status == 403 && r.body["reason"] == REASON && r.message().contains(REFUSED)) && members.status == 200 && said(api, owner, &fresh)["visibility"] == "members",
        json!({ "link": link.body, "public": public_set.body, "members": members.status }),
    );
    let already = set("link")?;
    s.ok("asked again, it is refused the same (nothing remembered)", already.status == 403 && already.body["reason"] == REASON, &already);

    // the share sheet: no switch, its line, and its form refused
    let session = api.sign_in(&email_of(owner))?;
    let sheet = format!("/share/{fresh}");
    let page = with_session(api, "GET", &sheet, &session)?;
    s.ok(
        "the owner's share sheet offers no link and no public (no switch), and says nothing here is shared by link or made public",
        page.status == 200 && !page.text.contains("aria-label=\"Who can open it\"") && !page.text.contains("name=\"visibility\"") && page.text.contains(SHEET_LINE) && page.text.contains("name=\"email\""),
        json!({ "status": page.status, "line": page.text.contains(SHEET_LINE) }),
    );
    let form = armed(api, &sheet, &session)?;
    let posted = post(api, &sheet, &session, &api.base, &[("form", form.as_str()), ("action", "visibility"), ("visibility", "public")])?;
    s.ok(
        "its form, asked for public all the same, is refused (403) in the sheet's words, and nothing changes",
        posted.status == 403 && posted.text.contains("flash error") && posted.text.contains(SHEET_LINE) && said(api, owner, &fresh)["visibility"] == "members",
        json!({ "status": posted.status }),
    );

    // the CLI
    cli(s, api)?;
    Ok(fresh)
}

/// The CLI on the node sharing nothing beyond its members: its create
/// and its visibility refused with the cell's words, `open` saying why it
/// has no share link, and a deploy whose fragment.json names `public`
/// sharing nothing.
fn cli(s: &mut Suite, api: &Api) -> Result<()> {
    let home = s.dir("members-only-cli");
    s.login(api, &home);
    let keys = s.cli_keys(&home).context("the CLI logged in")?;
    let refused = s.cli(api, &home, &["create", &s.name("cli-public"), "--template", "todo", "--visibility", "public", "--json"]);
    s.ok("fragment create --visibility public is refused, in the cell's words", cli_refused(&refused), String::from_utf8_lossy(&refused.stdout));
    let made = s.cli_json(api, &home, &["create", &s.name("cli-app"), "--template", "todo", "--json"])?;
    let name = made["name"].as_str().context("a create answers its name")?.to_string();
    let status = s.cli_json(api, &home, &["status", &name, "--json"])?;
    let link = s.cli(api, &home, &["visibility", &name, "link", "--json"]);
    s.ok(
        "fragment create makes it members only, fragment status says so (`membersOnlyHere`), and fragment visibility link is refused in the cell's words",
        status["visibility"] == "members" && status["membersOnlyHere"] == true && cli_refused(&link),
        json!({ "status": status, "link": String::from_utf8_lossy(&link.stdout) }),
    );
    let opened = s.cli_json(api, &home, &["open", &name, "--json"])?;
    let words = s.cli(api, &home, &["open", &name]);
    let text = String::from_utf8_lossy(&words.stdout).to_string();
    s.ok(
        "fragment open has no share link, and says nothing here is shared beyond its members (never to make one)",
        opened["shareLink"].is_null() && text.contains("none: nothing here is shared beyond its members") && !text.contains("makes one work"),
        json!({ "json": opened, "text": text }),
    );
    // a deploy whose fragment.json names public: fragment.json grants nothing
    let dir = s.dir("members-only-app").join("app");
    let dir_s = dir.to_str().context("a utf-8 path")?.to_string();
    let scaffold = s.cli(api, &home, &["new", &dir_s, "--template", "todo"]);
    anyhow::ensure!(scaffold.status.success(), "fragment new: {}", String::from_utf8_lossy(&scaffold.stderr));
    public_in_manifest(&dir)?;
    let deployed = s.cli(api, &home, &["deploy", &name, "--dir", &dir_s]);
    let after = api.status(&keys, &name)?;
    s.ok(
        "a deploy whose fragment.json names visibility public goes live and shares nothing: it is still members only",
        deployed.status.success() && after.body["visibility"] == "members" && after.body["pins"]["live"].is_string(),
        json!({ "deploy": String::from_utf8_lossy(&deployed.stderr), "visibility": after.body["visibility"] }),
    );
    Ok(())
}

/// Writes `"visibility": "public"` into the folder's fragment.json.
fn public_in_manifest(dir: &Path) -> Result<()> {
    let path = dir.join("fragment.json");
    let mut m: Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
    m["visibility"] = json!("public");
    std::fs::write(&path, serde_json::to_string_pretty(&m)?)?;
    Ok(())
}
