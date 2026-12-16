//! Sharing, on the platform's origin (docs/api.md, Sharing): the share
//! sheet, and the access view's answer. The sheet is the platform's page,
//! signed in by its session cookie, and acts through the fragment's own
//! handlers (members.rs) as the signed-in person: the fragment decides who
//! may do what (only its owner changes anything; a member may see who is
//! in, and leave; anyone else gets a 403 page).
//!
//!   GET  /share/<name>         the sheet: who is in (emails and pictures) and their roles;
//!                              for the owner, adding people by email, the invites waiting,
//!                              roles, removing, who may open it, and its share link (copy, a new one);
//!                              who owns it, and to its owner (its org's admins, for an
//!                              org's app) moving it to their org or to a person (moves.rs);
//!                              for a member, leaving
//!   POST /share/<name>         one change (`action`), then back to the sheet
//!   GET  /api/access           the fragments a person owns, and who may open each (`access`)
//!
//! Every choice is a button (no `<select>`: a closed one changes as an
//! arrow key passes over it, on Linux and Windows, and the sheet sent each
//! change at once), and what takes access away (removing someone, a new
//! share link, leaving) asks a second click.
//!
//! An email is mailed a link to the platform's page, where whoever signs
//! in as it accepts the invite, or declines it (decision 63: the shell's
//! sidebar, through `/api/invites`, below): nobody is made a member by an
//! invite without their yes. On a deployment that sends no mail (a
//! self-hosted box) the invite waits unmailed, and the sheet says so.
//!
//!   GET  /api/invites                    the invites waiting on a person's emails
//!   POST /api/invites/<name>/accept      their yes: a member now
//!   POST /api/invites/<name>/decline     their no: it waits no more
//!   POST /api/access-requests/<name>/dismiss   an owner's no to a request for access (FIN-502)
//!
//! A fragment's page (its author's code, or an agent's) is cross-site from
//! the platform on fragment.club, but one site
//! with it on a fleet whose platform shares the fragments' domain, where
//! the platform's session rides along on its fetches, forms, and frames.
//! Either way the sheet cannot be driven by one:
//!
//! - it cannot read it: it sends no CORS headers, and it refuses every
//!   frame (`auth::unframed`) but the platform's own page's
//!   (`frame-ancestors 'self'`: no fragment is on its origin);
//! - it cannot post to it: every POST's Origin must be the platform's
//!   (`auth::same_origin`) and carry a form token bound to the session
//!   (`fragment_core::form`), which only the page itself holds;
//! - it cannot script a window it opened on it: it answers
//!   `Cross-Origin-Opener-Policy: same-origin` (`auth::unopened`), so the
//!   window is severed from its opener;
//! - it cannot hand it a grant: the sheet reads nothing from its URL, so
//!   no link prefills what a click would approve;
//! - the click that opened it cannot confirm it: its buttons arm
//!   `form::DELAY_MS` after the page shows, and a form sent sooner is
//!   refused.

use std::collections::BTreeMap;

use fragment_core::{form, npub};
use fragment_proto::{
    limits, Access, AccessMember, AccessRow, CreateInvite, ErrorCode, FragmentKind, IdentityKind, Invite, InviteAccepted, InviteList, Lend, LinkShut, ListedFragment, Member, MemberList, Role, SetRole,
    SetVisibility, Shared, Visibility,
};
use futures_util::future::{join, join_all};
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::Deserialize;
use serde_json::{json, Value};
use worker::*;

use crate::ask_registry;
use crate::auth::{self, enc, esc};
use crate::config::Config;
use crate::error::{CellError, CellResult};
use crate::fragment::calls::{FaceOf, Named};
use crate::js;
use crate::registry::calls::{self, Profile};
use crate::registry::invites::{AnswerInvite, InvitesFor};
use crate::routed::{Routed, Signed};
use fragment_core::gather::Gathered;
use fragment_proto::owner::{AppOwner, MoveTo, OwnerRef};

/// A form of a few short fields (the longest: an email).
const FORM_MAX_BYTES: usize = 4 * 1024;
const DAY_MS: i64 = 24 * 3600 * 1000;

/// Agent fragments one naming asks for their faces, at most (`name_agents`:
/// a page's `__people` names at most 64 identities; a chat's agents are
/// fewer): past it, an agent shows by its label.
pub(crate) const FACES_MAX: usize = 64;

/// Arms the page's buttons `DELAY_MS` after it shows (again each time it
/// is shown), copies a link, asks a second click of a button that takes
/// access away (`data-confirm`; an icon's asks in its card's note), keeps
/// one role menu open at a time (a click elsewhere or Escape closes it;
/// one with no room below opens upward), shows the change it sent as
/// sending (its button `aria-busy`, a switch's form) and sends no other
/// button's until the sheet comes back (or ten seconds pass: a send the
/// browser stopped), and closes the sheet (its X; framed,
/// Escape too). Framed, it tells the page around it, the platform's own,
/// its height as it changes and when it is done, and takes its light or
/// dark (the shell's theme messages; `FRAMED` took it as it loaded).
const SCRIPT: &str = r#"<script>(() => {
  const acting = () => document.querySelectorAll("[data-arm]");
  let timer = 0;
  const arm = () => {
    clearTimeout(timer);
    for (const b of acting()) b.disabled = true;
    timer = setTimeout(() => { for (const b of acting()) b.disabled = false; }, DELAY_MS);
  };
  arm();
  // the sheet's changes as they are sent: a button's shows it is on its
  // way, and another button's waits for the sheet it comes back to; a
  // switch's card sends all its switches, so the last one sent wins. A
  // send the browser stopped leaves this page as it was: after a while
  // the next one goes (and at once on the page kept in the browser's
  // history, shown again)
  const busy = new Set();
  let sent = null, lapse = 0;
  const free = () => { for (const b of busy) b.removeAttribute("aria-busy"); busy.clear(); sent = null; };
  document.addEventListener("submit", (e) => {
    if (e.defaultPrevented || !document.documentElement.classList.contains("share")) return;
    if (e.submitter && sent) return e.preventDefault();
    const by = e.submitter ?? e.target;
    if (e.submitter) sent = by;
    by.setAttribute("aria-busy", "true");
    busy.add(by);
    clearTimeout(lapse);
    lapse = setTimeout(free, 10000);
  });
  addEventListener("pageshow", (e) => {
    if (e.persisted) free();
    arm();
  });
  document.addEventListener("visibilitychange", () => { if (document.visibilityState === "visible") arm(); });
  // a button's words are its [data-label], so its icon stays
  const label = (b) => b.querySelector("[data-label]") ?? b;
  for (const b of document.querySelectorAll("button[data-copy]")) b.onclick = () => {
    const link = b.dataset.copy, words = label(b), was = words.textContent;
    (navigator.clipboard ? navigator.clipboard.writeText(link) : Promise.reject()).then(() => {
      words.textContent = "Copied";
      setTimeout(() => { words.textContent = was; }, 1500);
    }, () => prompt("Copy this link:", link));
  };
  // what takes access away asks once more: the first click says so, the
  // second sends it (within a few seconds)
  for (const b of document.querySelectorAll("button[data-confirm]")) {
    // an icon has no words to swap: its [data-note] says so in the card's note
    const icon = b.classList.contains("icon-button");
    const note = icon ? b.closest(".link-card")?.querySelector("[data-link-note]") : null;
    const noted = note?.textContent;
    const was = b.textContent;
    let undo = 0;
    b.addEventListener("click", (e) => {
      if (b.dataset.sure) return;
      e.preventDefault();
      b.dataset.sure = "1";
      if (note) note.textContent = b.dataset.note;
      else b.textContent = b.dataset.confirm;
      clearTimeout(undo);
      undo = setTimeout(() => {
        delete b.dataset.sure;
        if (note) note.textContent = noted;
        else b.textContent = was;
      }, 4000);
    });
  }
  // one menu open at a time, and a click elsewhere closes it
  const menus = [...document.querySelectorAll("details.menu")];
  const shut = (except) => { for (const m of menus) if (m !== except) m.open = false; };
  for (const m of menus) {
    m.addEventListener("toggle", () => { if (m.open) shut(m); });
    // the frame is only as tall as the sheet: a menu with no room below
    // opens upward, its side chosen as it opens, before it is drawn (so
    // it never shows below first)
    m.querySelector("summary").addEventListener("click", (e) => {
      if (m.open) return;
      e.preventDefault();
      m.classList.remove("up");
      m.open = true;
      const box = m.getBoundingClientRect(), tall = m.querySelector(".menu-panel").getBoundingClientRect().height + 4;
      const below = innerHeight - box.bottom;
      m.classList.toggle("up", tall > below && box.top > below);
    });
  }
  document.addEventListener("click", (e) => { if (!e.target.closest("details.menu")) shut(); });
  // a switch sends its card at once
  for (const s of document.querySelectorAll("input[data-send]")) s.addEventListener("change", () => s.form.requestSubmit());
  // the invite's role menu says what is chosen, and closes on a choice
  for (const m of document.querySelectorAll("[data-invite-role]")) m.addEventListener("change", (e) => {
    m.querySelector("[data-label]").textContent = e.target.closest("label").textContent;
    m.open = false;
  });
  // in the platform's dialog (only its pages may frame this one), the X or
  // Escape closes the dialog; in a window of its own, the X closes the
  // window, or it goes to the shell's Apps page, where sharing is
  const framed = parent !== window;
  const tell = (share) => parent.postMessage({ share, height: document.body.offsetHeight }, location.origin);
  if (framed) {
    tell("shown");
    // the shell's light or dark, as it changes (shell.js `theme`)
    addEventListener("message", (e) => {
      if (e.source !== parent || e.origin !== location.origin || e.data?.fragment !== "theme") return;
      if (e.data.mode === "light" || e.data.mode === "dark") document.documentElement.dataset.theme = e.data.mode;
    });
    new ResizeObserver(() => tell("resized")).observe(document.body);
    addEventListener("keydown", (e) => {
      if (e.key !== "Escape") return;
      // Escape closes an open menu first
      if (menus.some((m) => m.open)) return shut();
      tell("done");
    });
  }
  for (const b of document.querySelectorAll("button[data-done]")) b.onclick = () => {
    if (framed) return tell("done");
    close();
    if (!window.closed) location.href = "/apps";
  };
})();</script>"#;

fn script() -> String {
    SCRIPT.replace("DELAY_MS", &form::DELAY_MS.to_string())
}

/// A sharing page's CSP: its stylesheets, fonts, images and script file
/// from the platform, its own small scripts inline, and who may frame it
/// (`ancestors`).
fn policy(forms_here: bool, ancestors: &str) -> String {
    let forms = if forms_here { " form-action 'self';" } else { "" };
    format!("default-src 'none'; img-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; script-src 'self' 'unsafe-inline';{forms} base-uri 'none'; frame-ancestors {ancestors}")
}

/// One of sharing's pages: the platform's look, its protections, and
/// armed buttons. `forms_here`: its forms post only to this origin (the
/// join page's redirects on to the fragment's, which `form-action` would
/// refuse).
pub(crate) fn sheet_page(status: u16, title: &str, body: &str, forms_here: bool) -> CellResult<Response> {
    page(status, platform_html(title, body), forms_here)
}

/// A sharing page's answer: `html`, armed, with sharing's protections.
fn page(status: u16, html: String, forms_here: bool) -> CellResult<Response> {
    let html = html + &script();
    let h = Headers::new();
    h.set("content-type", "text/html; charset=utf-8")?;
    h.set("cache-control", "no-store")?;
    auth::unframed(&h)?;
    auth::unopened(&h)?;
    h.set("content-security-policy", &policy(forms_here, "'none'"))?;
    // the join page's URL holds its token: no other origin hears it
    h.set("referrer-policy", "same-origin")?;
    Ok(Response::ok(html)?.with_status(status).with_headers(h))
}

/// A page's skeleton: its `<html>`'s attributes, its title, what goes
/// before its card (`head`: its stylesheets, and on the platform's pages
/// the logo), and its card's body under its heading. The pages' look is in
/// files (cell/shell/sheet.css, platform-pages.css); this frame is filled
/// per request, escaped as it goes, so it stays a string here rather than
/// a file read from the assets on every page.
fn skeleton(attrs: &str, title: &str, head: &str, body: &str) -> String {
    format!(
        r#"<!doctype html><html lang="en"{attrs}><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>{t}</title>
{head}<main><h1>{t}</h1>{body}</main>"#,
        t = esc(title),
    )
}

/// A plain notice in the base look, its stylesheet `sheet` from the
/// page's own origin: `shell::versioned("sheet.css")` on the platform's,
/// `shell::fragment_sheet()` on a fragment's, which so loads nothing from
/// the platform's (auth.rs `html`). Callers keep their own framing,
/// navigation and script policies (a CSP of theirs allows `style-src
/// 'self'`).
pub(crate) fn sheet_html(sheet: &str, title: &str, body: &str) -> String {
    skeleton("", title, &format!("<link rel=\"stylesheet\" href=\"{sheet}\">"), body)
}

/// Framed (the shell's dialog), a page is drawn as the dialog's from its
/// first frame (platform-pages.css `.framed`: no landscape, logo or glass),
/// before its stylesheet is read: the landscape is never fetched. The
/// sheet (`.share`) takes the shell's light or dark from the shell's root
/// (theme.js: its `data-theme`, the platform's own page, so this
/// origin's), as the shell's frames do from its messages; the other
/// pages keep the system's (platform-pages.css).
const FRAMED: &str = "<script>if(parent!==window){const r=document.documentElement;r.classList.add(\"framed\");if(r.classList.contains(\"share\"))try{const t=parent.document.documentElement.dataset.theme;if(t===\"light\"||t===\"dark\")r.dataset.theme=t}catch{}}</script>";

/// A page on the platform's origin, in the onboarding's look: the base
/// sheet and platform-pages.css over it, in the platform's type
/// (fonts.css), and the pointer-following rim's
/// script (platform-pages.js, a module: it waits for the page, and nothing
/// waits for it), each linked by its version and kept by the browser
/// (shell.rs `versioned`); the logo only where it shows (lazy: a framed
/// page hides it).
pub(crate) fn platform_html(title: &str, body: &str) -> String {
    use crate::shell::versioned;
    let head = format!(
        "{FRAMED}<link rel=\"stylesheet\" href=\"{}\"><link rel=\"stylesheet\" href=\"{}\"><link rel=\"stylesheet\" href=\"{}\"><script type=\"module\" src=\"{}\"></script>\
         <div class=\"platform-brand\"><img src=\"/__shell/finite-logo.svg\" alt=\"Finite\" width=\"44\" height=\"46\" loading=\"lazy\"></div>",
        versioned("sheet.css"),
        versioned("fonts.css"),
        versioned("platform-pages.css"),
        versioned("platform-pages.js"),
    );
    skeleton(" class=\"platform-page\"", title, &head, body)
}

/// The share sheet itself: a sharing page only the platform's own pages
/// may frame (the shell shows it in a dialog: cell/shell/shell.js
/// `share`). `'self'` is the platform's origin alone; every fragment is on
/// another (docs/api.md, Sign-in).
fn sheet_framable(status: u16, title: &str, body: &str) -> CellResult<Response> {
    // `share`: the sheet's own compact look, in the shell's palette
    // (platform-pages.css `:root.share`, `main.share`)
    let html = platform_html(title, body).replacen(" class=\"platform-page\"", " class=\"platform-page share\"", 1).replacen("<main>", "<main class=\"share\">", 1);
    let mut resp = page(status, html, true)?;
    let h = resp.headers_mut();
    // and its owner's suggestions read the shell's API (share-people.js)
    h.set("content-security-policy", &format!("{}; connect-src 'self'", policy(true, "'self'")))?;
    h.set("x-frame-options", "SAMEORIGIN")?;
    Ok(resp)
}

/// A page that only says something (a refusal, a stale link): `html`,
/// escaped by the caller.
fn notice(status: u16, title: &str, html: &str) -> CellResult<Response> {
    sheet_page(status, title, &format!("<p>{html}</p>"), true)
}

fn purpose(what: &str, name: &str) -> String {
    format!("{what}:{name}")
}

pub(crate) fn label(name: &str) -> &str {
    fragment_proto::split_fragment_name(name).map_or(name, |(label, _)| label)
}

/// A role as a sentence says it: "a viewer", "an editor".
fn role_phrase(role: Role) -> &'static str {
    match role {
        Role::Editor => "an editor",
        Role::Owner => "its owner",
        _ => "a viewer",
    }
}

/// The route's fragment, or a 404 page.
fn fragment_named(name: &str) -> Option<String> {
    fragment_proto::valid_fragment_name(name).then(|| name.to_string())
}

/// Sharing's routes on the platform origin (the router sends only these).
pub async fn route(req: Request, env: &Env, cfg: &Config, url: &Url, segments: &[&str]) -> CellResult<Response> {
    let method = req.method();
    let (what, name) = match segments {
        [what @ "share", name] => (*what, *name),
        _ => return Err(CellError::new(ErrorCode::NotFound, format!("no route {}", url.path()))),
    };
    let Some(name) = fragment_named(name) else { return notice(404, "No such fragment", "This link names no fragment.") };
    match (method, what) {
        (Method::Get, "share") => sheet(&req, env, cfg, url, &name).await,
        (Method::Post, "share") => share_post(req, env, cfg, url, &name).await,
        (m, _) => Err(CellError::new(ErrorCode::NotFound, format!("no route {} {}", m.as_ref(), url.path()))),
    }
}

/// A fragment's handler at `inner`, asked as the signed-in person: its
/// answer, read from its bytes once as `T` (`IgnoredAny`: only whether it
/// answered), or its refusal as it made it.
pub(crate) async fn ask<T: DeserializeOwned>(env: &Env, url: &Url, name: &str, who: &Signed, method: Method, inner: &str, body: Option<String>) -> CellResult<T> {
    let bytes = answered(env, url, name, who, method, inner, body).await?;
    serde_json::from_slice(&bytes).map_err(|e| CellError::host(format!("{inner}'s answer: {e}")))
}

/// A request's body, as JSON.
fn body(value: &impl serde::Serialize) -> Option<String> {
    Some(serde_json::to_string(value).expect("a request's body serializes"))
}

/// `ask`'s round trip, one copy for every answer's type: its 200's bytes,
/// or its refusal.
async fn answered(env: &Env, url: &Url, name: &str, who: &Signed, method: Method, inner: &str, body: Option<String>) -> CellResult<Vec<u8>> {
    // the page's own query string is nothing the fragment reads
    let mut at = url.clone();
    at.set_query(None);
    let routed = Routed { name: name.to_string(), url: at, signed: Some(who.clone()), credential: None };
    let mut resp = routed.ask(env, method, inner, body.as_deref(), None).await?;
    let status = resp.status_code();
    let bytes = resp.bytes().await?;
    if status == 200 {
        return Ok(bytes);
    }
    Err(crate::routed::refusal(&bytes, || format!("{inner} answered {status}")))
}

/// What the sheet reads of a fragment's `GET /api/status`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SheetStatus {
    visibility: Visibility,
    kind: FragmentKind,
    title: Option<String>,
    view_token: Option<String>,
    reach: Option<bool>,
    link_shut: Option<LinkShut>,
    #[serde(default)]
    members_only_here: bool,
    /// The role its status decided: an org's admin owns its apps without
    /// a member's row (FIN-222).
    #[serde(default)]
    role: Option<Role>,
}

/// Emails and pictures for identities, asked of the registry
/// `PROFILES_MAX` at a time. One it cannot answer shows as its id. Their
/// emails are shown: the sheet and the access view are of a fragment's
/// people, shown to its members (docs/cloudflare-v1.md, decision 48), and
/// an agent member's owner, who reads what it reads. A person's own agents
/// are not named (decision 63: "I invite Skyler and his agents, not Skyler
/// and his agent Agent123"): they reach what the person does, unnamed.
pub(crate) async fn profiles(env: &Env, mut ids: Vec<String>) -> BTreeMap<String, Profile> {
    ids.sort_unstable();
    ids.dedup();
    let asked = ids.chunks(crate::registry::PROFILES_MAX).map(|chunk| {
        let call = calls::Profiles { ids: chunk.to_vec(), emails_of: chunk.to_vec() };
        async move { ask_registry(env, &call).await }
    });
    let mut all = BTreeMap::new();
    for answer in join_all(asked).await {
        match answer {
            Ok(a) => all.extend(a.profiles),
            Err(e) => console_error!("sharing's profiles: {:?}", e.code),
        }
    }
    name_agents(env, &mut all).await;
    all
}

/// Names each agent among `profiles` by its agent fragment's face (its
/// title, and its picture's address on the platform), the one source every
/// page and the platform show an agent by (docs/api.md, "An agent's name
/// and picture"): at most `FACES_MAX` fragments asked at once. One not
/// asked, or whose fragment does not answer, keeps its label.
pub(crate) async fn name_agents(env: &Env, profiles: &mut BTreeMap<String, Profile>) {
    let mut asked: Vec<String> = vec![];
    for f in profiles.values().filter_map(|p| p.fragment.clone()) {
        if asked.len() < FACES_MAX && !asked.contains(&f) {
            asked.push(f);
        }
    }
    let faces = join_all(asked.iter().map(|f| crate::fragment::call(env, f, &FaceOf {}))).await;
    let faces: BTreeMap<&String, Named> = asked.iter().zip(faces).filter_map(|(f, face)| Some((f, face.ok()?))).gathered();
    for p in profiles.values_mut() {
        if p.kind == IdentityKind::Agent && p.fragment.is_some() {
            let face = p.fragment.as_ref().and_then(|f| faces.get(f));
            p.title = face.and_then(|n| n.title.clone());
            p.picture = face.and_then(|n| n.picture.clone());
        }
    }
}

/// Whether `m` is an agent in with its person, a member who is not the
/// owner (decision 64; members.rs `entity_of`): never an entry of its own,
/// nor named; its person is the one entry. The owner's agents are each in
/// as the owner chose them, and shown as theirs.
pub(crate) fn with_their_person(m: &Member, members: &[Member]) -> bool {
    m.kind == Some(IdentityKind::Agent) && m.owner.as_deref().is_some_and(|o| members.iter().any(|p| p.principal == o && p.role != Role::Owner))
}

/// The ids a member list needs named: its members, and its agent
/// members' owners.
fn named_ids(members: &[Member]) -> Vec<String> {
    members.iter().flat_map(|m| std::iter::once(m.principal.clone()).chain(m.owner.clone())).collect()
}

/// Someone as a sheet names them in a sentence: their email, an agent's
/// title or label, or their npub.
fn name_of(id: &str, p: Option<&Profile>) -> String {
    match p {
        Some(Profile { kind: IdentityKind::Agent, title: Some(t), .. }) => t.clone(),
        Some(Profile { kind: IdentityKind::Agent, name: Some(n), .. }) => n.clone(),
        Some(Profile { email: Some(e), .. }) => e.clone(),
        _ => npub::display(id),
    }
}

/// Someone as a page shows them: a picture (or an initial), their email
/// or an agent's name, and under it what they are to the fragment: an
/// agent's owner, or a person's own agents, who reach what they do.
fn person(m: &Member, sheet: &Sheet) -> String {
    let p = sheet.profiles.get(&m.principal);
    let (name, initial) = match p {
        Some(Profile { kind: IdentityKind::Agent, .. }) => (esc(&name_of(&m.principal, p)), "✦".to_string()),
        Some(Profile { email: Some(e), .. }) => (esc(e), e.chars().next().unwrap_or('?').to_uppercase().to_string()),
        _ => (format!("<code>{}</code>", esc(&npub::display(&m.principal))), "?".to_string()),
    };
    let picture = match p.and_then(|p| p.picture.as_deref()) {
        Some(src) => format!("<img class=\"av\" src=\"{}\" alt=\"\">", esc(src)),
        None => format!("<span class=\"av\" aria-hidden=\"true\">{}</span>", esc(&initial)),
    };
    let you = if m.principal == sheet.me { " <span class=\"role\">(you)</span>" } else { "" };
    let agent = matches!(p, Some(Profile { kind: IdentityKind::Agent, .. })) || m.kind == Some(IdentityKind::Agent);
    let mut under = vec![];
    if sheet.chat_agent.as_deref() == Some(m.principal.as_str()) {
        under.push("This chat's own agent".to_string());
    }
    if agent {
        under.push(match m.owner.as_deref() {
            Some(o) if fragment_core::permit::owner_is(&sheet.me, o) => "Your agent".to_string(),
            Some(o) => format!("{}'s agent: they read what it reads", esc(&name_of(o, sheet.profiles.get(o)))),
            None => "An agent".to_string(),
        });
    }
    if sheet.with_agents.contains(&m.principal) {
        under.push("With their agents".to_string());
    }
    let under = if under.is_empty() { String::new() } else { format!("<small>{}</small>", under.join(" · ")) };
    format!("{picture}<span class=\"who\">{name}{you}{under}</span>")
}

/// What the sheet shows, read as the signed-in person.
struct Sheet {
    me: String,
    /// The person's own role (`None`: they read through an agent of theirs).
    role: Option<Role>,
    /// Its members, less the agents in with their person.
    members: Vec<Member>,
    /// The people whose agents are in with them.
    with_agents: Vec<String>,
    /// The invites waiting: the owner's only.
    invites: Vec<Invite>,
    visibility: Visibility,
    /// The person's own agents in it, each with what they lend it here
    /// for someone else's ask (the lend card; members.rs `set_lend`).
    lends: Vec<(String, Lend)>,
    /// Its title, else its label.
    title: String,
    /// A chat's own agent, its lead (the first agent in it): it stays an
    /// editor and is not removed (members.rs `chat_agent`).
    chat_agent: Option<String>,
    /// The share link: the owner's only.
    link: Option<String>,
    /// Its address, which opens it for the people in it.
    canonical: String,
    /// It holds a key or a door (reach.rs): the sheet says once that the
    /// people added can use its keys.
    reach: bool,
    /// Why its link and public stay shut, as the fragment says (its status's
    /// `linkShut`, reach.rs `link_shut`): the sheet shows them unavailable,
    /// saying why, and its Copy link is its address, never the share link.
    /// An agent's own (`Alone`) also adds no one.
    shut: Option<LinkShut>,
    /// Nothing here is shared beyond its members (a private home's: its
    /// status's `membersOnlyHere`): the sheet offers no link and no public,
    /// and says so.
    members_only_here: bool,
    profiles: BTreeMap<String, Profile>,
    /// Who owns it, and, to its owner, the move waiting and the org it
    /// could move into (moves.rs): its members'.
    owned: Option<AppOwner>,
    /// The page's form token.
    form: String,
}

impl Sheet {
    fn owner(&self) -> bool {
        self.role == Some(Role::Owner)
    }

    /// The member who signs in as `email`, if one is in.
    fn member_by_email(&self, email: &str) -> Option<&Member> {
        self.members.iter().find(|m| self.profiles.get(&m.principal).and_then(|p| p.email.as_deref()) == Some(email))
    }
}

/// What happened, shown above the sheet.
enum Flash {
    /// An invite waits on the email for its person's yes, and they were
    /// mailed unless the deployment sends no mail (`again`: it waited
    /// already, and was renewed).
    Invited { who: String, role: Role, again: bool, mailed: bool },
    /// They are in already, at `role`: the list changes roles.
    Already { who: String, role: Role },
    /// A change the sheet shows no other way.
    Done(&'static str),
    /// One whose words name someone (a move's).
    Said(String),
    Refused(String),
}

async fn load(env: &Env, cfg: &Config, url: &Url, name: &str, who: &Signed, session: &str) -> CellResult<Sheet> {
    let (members, status) =
        join(ask::<MemberList>(env, url, name, who, Method::Get, "/api/members", None), ask::<SheetStatus>(env, url, name, who, Method::Get, "/api/status", None)).await;
    let (members, status) = (members?, status?);
    // an org's admin owns its apps, with no member's row or with one
    // that says less (an editor's, the person who moved it in): their
    // standing says owner first (FIN-222)
    let role = status.role.filter(|r| *r == Role::Owner).or_else(|| members.members.iter().find(|m| m.principal == who.id).map(|m| m.role));
    let (visibility, kind) = (status.visibility, status.kind);
    let title = status.title.filter(|t| !t.is_empty()).unwrap_or_else(|| label(name).to_string());
    let chat_agent = match kind {
        FragmentKind::Chat => members.members.iter().find(|m| m.kind == Some(IdentityKind::Agent)).map(|m| m.principal.clone()),
        _ => None,
    };
    let canonical = cfg.canonical(url, name);
    let link = match (role, status.view_token.as_deref()) {
        (Some(Role::Owner), Some(token)) => Some(format!("{canonical}?view={token}")),
        _ => None,
    };
    // an agent in with its person is no entry of its own (decision 64):
    // its person is the one, "with their agents", never named
    let all = members.members;
    let with_agents: Vec<String> = all.iter().filter(|m| with_their_person(m, &all)).filter_map(|m| m.owner.clone()).collect();
    let members: Vec<Member> = all.iter().filter(|m| !with_their_person(m, &all)).cloned().collect();
    // the list says a lend to its owner alone, of their own agents; one
    // matters in a chat, the one place an agent hears (no agent hears an
    // app's records)
    let lends: Vec<(String, Lend)> = all.iter().filter(|_| kind == FragmentKind::Chat).filter(|m| m.owner.as_deref().is_some_and(|o| fragment_core::permit::owner_is(&who.id, o))).filter_map(|m| Some((m.principal.clone(), m.lend?))).collect();
    let named = named_ids(&members).into_iter().chain(lends.iter().map(|(a, _)| a.clone())).collect();
    // an agent by its title and picture, as the shell shows it, read
    // beside the owner's invites (the sheet waits on both, not one by one)
    let invites = async {
        match role {
            Some(Role::Owner) => ask::<InviteList>(env, url, name, who, Method::Get, "/api/invites", None).await.map(|l| l.invites),
            _ => Ok(vec![]),
        }
    };
    // who owns it (an org's app's members see its name), read beside them
    let owned = async {
        match role {
            Some(_) => ask::<AppOwner>(env, url, name, who, Method::Get, "/api/owner", None).await.map(Some),
            None => Ok(None),
        }
    };
    let ((invites, profiles), owned) = join(join(invites, profiles(env, named)), owned).await;
    let (invites, owned) = (invites?, owned?);
    Ok(Sheet {
        me: who.id.clone(),
        role,
        members,
        with_agents,
        invites,
        visibility,
        lends,
        title,
        chat_agent,
        link,
        canonical,
        reach: status.reach == Some(true),
        shut: status.link_shut,
        members_only_here: status.members_only_here,
        profiles,
        owned,
        form: form::issue(session, &purpose("share", name), js::now_ms()),
    })
}

fn hidden(name: &str, value: &str) -> String {
    format!("<input type=\"hidden\" name=\"{}\" value=\"{}\">", esc(name), esc(value))
}

/// A form of one action, with the page's token: sent by a button of its
/// own (each armed after a moment).
fn action_form(sheet: &Sheet, action: &str, inner: &str, class: &str) -> String {
    format!("<form method=\"post\" class=\"{class}\">{}{}{inner}</form>", hidden("form", &sheet.form), hidden("action", action))
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::Owner => "Owner",
        Role::Editor => "Editor",
        Role::Viewer => "Viewer",
        Role::Public => "Anyone",
    }
}

/// One of the sheet's icons: a 24-unit stroked path (platform-pages.css
/// `main.share .i`, `.tick`).
fn svg(class: &str, d: &str) -> String {
    format!("<svg class=\"{class}\" viewBox=\"0 0 24 24\" aria-hidden=\"true\"><path d=\"{d}\"/></svg>")
}

const CLOSE: &str = "M6 6l12 12 M18 6L6 18";
const COPY: &str = "M11 9h9a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-9a2 2 0 0 1-2-2v-9a2 2 0 0 1 2-2z M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1";
const CHEVRON: &str = "M6 9l6 6 6-6";
const TICK: &str = "M5 12.5l4.5 4.5L19 7.5";
const MAIL: &str = "M4 6h16v12H4z M4 7l8 6 8-6";
const RENEW: &str = "M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8 M21 3v5h-5";

/// Who can open it, as the access switch says it: its icon, its name, and
/// what that means.
fn general(v: Visibility) -> (&'static str, &'static str, &'static str) {
    match v {
        Visibility::Members => (
            "M7 11h10a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2v-6a2 2 0 0 1 2-2z M8 11V7a4 4 0 0 1 8 0v4",
            "Restricted",
            "Only the people here can open this link.",
        ),
        Visibility::Link => (
            "M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1 M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1",
            "With link",
            "Anyone with this unique link can view it.",
        ),
        Visibility::Public => ("M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18z M3 12h18 M12 3a14 14 0 0 1 0 18 M12 3a14 14 0 0 0 0 18", "Public", "Anyone can view it."),
    }
}

/// Someone on the owner's list as their menu names them: a member, by
/// their id (`member`), or an invite waiting, by its email (`email`).
enum Listed<'a> {
    Member(&'a Member),
    Invite(&'a Invite),
}

/// The owner's menu for someone on the list: their role (the one they
/// hold ticked, the other a change) and what takes them off it, which asks
/// a second click. A member's role changes in place (`role`); an invite's
/// is the invite sent again at the other role (`invite`: inviting an email
/// again renews it, mailed anew, so the mail they hold says what they
/// would get), and Revoke takes it back (`uninvite`). Its summary's name
/// says the role held, as its items do (`menuitemradio`), for a screen
/// reader. A `<details>`, never a `<select>`: an arrow key over a closed
/// one sends nothing.
fn role_menu(sheet: &Sheet, listed: Listed, who: &str) -> String {
    let (held, key, change, off) = match listed {
        Listed::Member(m) => (m.role, hidden("member", &m.principal), "role", ("remove", "Remove", "Remove?", format!("Remove {}", esc(who)))),
        Listed::Invite(i) => (i.role, hidden("email", &i.email), "invite", ("uninvite", "Revoke", "Revoke?", format!("Revoke the invite to {}", esc(who)))),
    };
    let item = |r: Role| match held == r {
        true => format!("<button type=\"button\" role=\"menuitemradio\" aria-checked=\"true\">{}{}</button>", role_name(r), svg("tick on", TICK)),
        false => format!("<button role=\"menuitemradio\" aria-checked=\"false\" name=\"role\" value=\"{}\" data-arm disabled>{}{}</button>", r.as_str(), role_name(r), svg("tick", TICK)),
    };
    let role = action_form(sheet, change, &format!("{key}{}{}", item(Role::Viewer), item(Role::Editor)), "");
    let (action, words, sure, label) = off;
    let off = action_form(sheet, action, &format!("{key}<button role=\"menuitem\" class=\"danger\" data-confirm=\"{sure}\" aria-label=\"{label}\" data-arm disabled>{words}</button>"), "");
    format!(
        "<details class=\"menu\"><summary aria-label=\"{w}'s role: {r}\">{r}{}</summary><div class=\"menu-panel\" role=\"menu\">{role}<hr>{off}</div></details>",
        svg("i", CHEVRON),
        w = esc(who),
        r = role_name(held),
    )
}

/// Why a fragment with reach has no share link and is not public
/// (reach.rs): the access switch's note, and a refused change's flash.
const REACH_LINE: &str = "Apps that can reach your accounts can't be shared by link or made public for now.";

/// Why the sheet offers no link and no public where nothing is shared
/// beyond its members (a private home's): the access line's note, and a
/// refused change's flash.
const HOME_LINE: &str = "Only the people here can open it. Nothing here is shared by link or made public.";

/// What its owner is told once, under the invite form, of a fragment with
/// reach (Paul, 2026-11-11: "allow it and say so once").
const KEYS_LINE: &str = "People you add can use this app's keys.";

/// An address as the link's field shows it: no scheme, and no lone `/`.
fn shown_url(url: &str) -> &str {
    let bare = url.split_once("://").map_or(url, |(_, rest)| rest);
    bare.strip_suffix('/').unwrap_or(bare)
}

/// Who owns it (FIN-222; moves.rs): an org's app names its org, to its
/// members; and to its owner, a move: a person's app into their org, an
/// org's to a person by email, or the move waiting, taken back. Each asks
/// a second click; a person's own app in no org says nothing here.
fn owner_section(sheet: &Sheet) -> String {
    let Some(owned) = &sheet.owned else { return String::new() };
    let org_name = |o: &OwnerRef| esc(o.shown());
    let mut body = match &owned.owner {
        OwnerRef::Org { .. } => format!(
            "<p class=\"owner-line\"><b>{o}</b> owns it. Its admins manage it, and {o} pays for it.</p>",
            o = org_name(&owned.owner)
        ),
        OwnerRef::Person { .. } if sheet.owner() && owned.your_org.is_some() => "<p class=\"owner-line\">You own it, and you pay for it.</p>".to_string(),
        OwnerRef::Person { .. } => return String::new(),
    };
    match (&owned.moving, &owned.owner, &owned.your_org) {
        _ if !sheet.owner() => {}
        (Some(moving), _, _) => {
            body += &format!("<p class=\"hint\">Waiting for <b>{}</b> to accept it.</p>", esc(moving.to.shown()));
            body += &action_form(sheet, "move-withdraw", "<button class=\"quiet\" data-confirm=\"Take it back?\" data-arm disabled>Take back</button>", "move");
        }
        (None, OwnerRef::Person { .. }, Some(org)) => {
            body += &format!(
                "<p class=\"hint\">Move it to {n}, and {n} owns it and pays for it, its admins manage it, and you stay in as an editor.</p>",
                n = esc(&org.name)
            );
            body += &action_form(
                sheet,
                "move-org",
                &format!("{}<button data-confirm=\"Move it to {n}?\" data-arm disabled>Move to {n}</button>", hidden("org", &org.id), n = esc(&org.name)),
                "move",
            );
        }
        (None, OwnerRef::Org { .. }, _) => {
            body += "<p class=\"hint\">Give it to a person, and once they accept, they own it and pay for it, and you stay in as an editor.</p>";
            body += &action_form(
                sheet,
                "move-person",
                "<div class=\"field\"><input name=\"email\" type=\"email\" required maxlength=\"320\" placeholder=\"Their email\" autocomplete=\"off\" aria-label=\"their email\"></div>\
                 <button data-confirm=\"Give it to them?\" data-arm disabled>Give</button>",
                "add move",
            );
        }
        _ => {}
    }
    format!("<section><h2>Owner</h2>{body}</section>")
}

fn render(sheet: &Sheet, flash: Option<Flash>) -> String {
    let mut out = format!("<button type=\"button\" class=\"close\" aria-label=\"Close\" data-done>{}</button>", svg("i", CLOSE));
    match flash {
        Some(Flash::Invited { who, role, again: false, mailed: true }) => out += &format!(
            "<div class=\"flash\"><p>Invited <b>{w}</b> as {r}: we mailed them a link.</p></div>",
            w = esc(&who),
            r = role_phrase(role),
        ),
        Some(Flash::Invited { who, role, again: true, mailed: true }) => out += &format!(
            "<div class=\"flash\"><p>Invited <b>{w}</b> again, as {r}: we mailed them a new link.</p></div>",
            w = esc(&who),
            r = role_phrase(role),
        ),
        Some(Flash::Invited { who, role, again, mailed: false }) => out += &format!(
            "<div class=\"flash\"><p>Invited <b>{w}</b>{a} as {r}. This site sends no email, so tell them: they'll see the invite when they sign in.</p></div>",
            w = esc(&who),
            a = if again { " again," } else { "" },
            r = role_phrase(role),
        ),
        Some(Flash::Already { who, role: Role::Owner }) => out += &format!("<div class=\"flash\"><p><b>{}</b> is you: you own it.</p></div>", esc(&who)),
        Some(Flash::Already { who, role }) => out += &format!(
            "<div class=\"flash\"><p><b>{}</b> is in already, as {}.</p></div>",
            esc(&who),
            role_phrase(role)
        ),
        Some(Flash::Done(what)) => out += &format!("<div class=\"flash\"><p>{what}</p></div>"),
        Some(Flash::Said(what)) => out += &format!("<div class=\"flash\"><p>{}</p></div>", esc(&what)),
        Some(Flash::Refused(why)) => out += &format!("<div class=\"flash error\"><p>{}</p></div>", esc(&why)),
        None => {}
    }

    out += &owner_section(sheet);

    // the link: who can open it (its owner's switch, else what it is), what
    // that means, then its address and Copy
    out += "<section><h2>Link</h2><div class=\"link-card\">";
    let (path, named, means) = general(sheet.visibility);
    // its link and public, shut for the fragment's own reason (reach.rs
    // `link_shut`), show unavailable, saying why; an agent's own is its
    // owner's alone: no switch, but one to close a link from before the rule
    let alone = sheet.shut == Some(LinkShut::Alone);
    let alone_now = alone && sheet.visibility == Visibility::Members;
    let locked = |v: Visibility| sheet.shut.is_some() && v != Visibility::Members;
    let why = if alone { crate::alone::AGENT } else { REACH_LINE };
    // where nothing is shared beyond its members, there is no switch: no
    // link and no public to offer (reach.rs `beyond_members`)
    if sheet.owner() && !alone_now && !sheet.members_only_here {
        let option = |v: Visibility| {
            let (path, named, _) = general(v);
            let face = format!("{}{named}", svg("i", path));
            match (sheet.visibility == v, locked(v)) {
                (true, _) => format!("<button type=\"button\" value=\"{}\" aria-pressed=\"true\">{face}</button>", v.as_str()),
                (false, true) => format!("<button type=\"button\" value=\"{}\" aria-pressed=\"false\" aria-disabled=\"true\" title=\"{why}\" disabled>{face}</button>", v.as_str()),
                (false, false) => format!("<button name=\"visibility\" value=\"{}\" aria-pressed=\"false\" data-arm disabled>{face}</button>", v.as_str()),
            }
        };
        let options = [Visibility::Members, Visibility::Link, Visibility::Public].into_iter().map(option).collect::<String>();
        out += &action_form(sheet, "visibility", &format!("<div class=\"access\" role=\"group\" aria-label=\"Who can open it\">{options}</div>"), "");
    } else {
        out += &format!("<div class=\"access-now\">{}<span>{named}</span></div>", svg("i", path));
    }
    let note = if sheet.members_only_here {
        HOME_LINE
    } else if alone_now || (sheet.owner() && sheet.shut == Some(LinkShut::Reach)) {
        why
    } else {
        means
    };
    out += &format!("<p class=\"hint\" data-link-note>{note}</p>");
    // the share link: its owner's, while it is what opens it. With reach,
    // Copy link never gives it, though one from before the rule still
    // opens it: the sheet gives it to no one more (reach.rs); New link, in
    // its field, still ends it
    let shared = sheet.link.as_deref().filter(|_| sheet.visibility == Visibility::Link);
    let copied = shared.filter(|_| sheet.shut.is_none()).unwrap_or(&sheet.canonical);
    let rotate = match sheet.owner() && shared.is_some() && !alone {
        true => action_form(
            sheet,
            "rotate",
            &format!(
                "<button class=\"icon-button\" aria-label=\"New link\" title=\"New link\" data-confirm=\"Make a new one?\" data-note=\"A new link turns off this one. Click again to confirm.\" data-arm disabled>{}</button>",
                svg("i", RENEW)
            ),
            "",
        ),
        false => String::new(),
    };
    out += &format!(
        "<div class=\"link-row\"><div class=\"field\"><span class=\"url\">{}</span>{rotate}</div><button type=\"button\" class=\"copy\" data-copy=\"{}\">{}<span data-label>Copy link</span></button></div></div></section>",
        esc(shown_url(copied)),
        esc(copied),
        svg("i", COPY),
    );

    // the people: the owner's invite form, then everyone in and invited
    out += "<section><h2>People with access</h2>";
    if sheet.owner() && !alone {
        // who is on it already, by email, whom share-people.js never offers
        let here: Vec<&str> = sheet.members.iter().filter_map(|m| sheet.profiles.get(&m.principal)?.email.as_deref()).chain(sheet.invites.iter().map(|i| i.email.as_str())).collect();
        let radio = |value: &str, name: &str, checked: bool| {
            format!(
                "<label class=\"menu-radio\"><input type=\"radio\" name=\"role\" value=\"{value}\"{}><span>{name}</span>{}</label>",
                if checked { " checked" } else { "" },
                svg("tick", TICK)
            )
        };
        out += &action_form(
            sheet,
            "invite",
            &format!(
                "<div class=\"field\"><input name=\"email\" type=\"email\" required maxlength=\"320\" placeholder=\"Add people by email\" autocomplete=\"off\" aria-label=\"email\" data-me=\"{}\" data-here=\"{}\">\
                 <details class=\"menu\" data-invite-role><summary><span data-label>Viewer</span>{}</summary><div class=\"menu-panel\" role=\"group\" aria-label=\"their role\">{}{}</div></details></div>\
                 <button data-arm disabled>Invite</button>",
                esc(&sheet.me),
                esc(&here.join(" ")),
                svg("i", CHEVRON),
                radio("viewer", "Viewer", true),
                radio("editor", "Editor", false)
            ),
            "add",
        );
        // the people they share with, offered as they type (share-people.js)
        out += &format!("<script type=\"module\" src=\"{}\"></script>", crate::shell::versioned("share-people.js"));
        if sheet.reach {
            out += &format!("<p class=\"hint keys\">{KEYS_LINE}</p>");
        }
    }
    out += "<ul class=\"people\">";
    for m in &sheet.members {
        out += "<li>";
        out += &person(m, sheet);
        if sheet.owner() && m.role != Role::Owner && sheet.chat_agent.as_deref() != Some(m.principal.as_str()) {
            out += &role_menu(sheet, Listed::Member(m), &name_of(&m.principal, sheet.profiles.get(&m.principal)));
        } else {
            out += &format!("<span class=\"role\">{}</span>", role_name(m.role));
        }
        out += "</li>";
    }
    let now = js::now_ms();
    for i in &sheet.invites {
        let days_left = (i.expires_at - now) / DAY_MS;
        let until = match days_left {
            d if d >= 2 => format!("{d} days left"),
            1 => "a day left".to_string(),
            _ => "less than a day left".to_string(),
        };
        // its role is a menu, as a member's (FIN-1269: no Revoke and
        // invite again to change it)
        out += &format!(
            "<li><span class=\"av\" aria-hidden=\"true\">{mail}</span><span class=\"who\">{e}<small>Invited · {until}</small></span>{menu}</li>",
            mail = svg("i", MAIL),
            e = esc(&i.email),
            menu = role_menu(sheet, Listed::Invite(i), &i.email),
        );
    }
    out += "</ul></section>";
    // anyone else's: who changes it, and a member's own leaving (its
    // owner cannot)
    if !sheet.owner() {
        out += "<p class=\"hint\">Only its owner changes who has access.</p>";
    }
    // the person's own agents here: what of theirs each uses when someone
    // else asks it (Paul, 2026-11-24: spend "on"; accounts off)
    for (agent, lend) in &sheet.lends {
        let named = name_of(agent, sheet.profiles.get(agent));
        let switch = |field: &str, on: bool, words: &str, like: &str| {
            format!(
                "<label class=\"switch\"><span>{words}<small>{like}</small></span><input type=\"checkbox\" name=\"{field}\" value=\"on\"{} data-send data-arm disabled></label>",
                if on { " checked" } else { "" }
            )
        };
        let inner = format!(
            "{}<p class=\"hint\">{}</p>{}{}",
            hidden("agent", agent),
            esc(&fragment_core::permit::asked_here(&named)),
            switch("spend", lend.spend, "Spend my credit on paid tools", "Images, video, search"),
            switch("accounts", lend.accounts, "Use my accounts and keys", "Gmail, Calendar, Drive, my Vault"),
        );
        out += &format!("<section><h2>{} for others</h2>{}</section>", esc(&named), action_form(sheet, "lend", &inner, "lend"));
    }
    if sheet.role.is_some_and(|r| r != Role::Owner) {
        out += &format!("<footer>{}</footer>", action_form(sheet, "leave", "<button class=\"quiet\" data-confirm=\"Leave it?\" data-arm disabled>Leave</button>", "leave"));
    }
    out
}

/// The platform session a request to one of sharing's pages carries, as
/// the registry is asked for it.
fn carried(req: &Request, url: &Url) -> CellResult<Option<calls::Session>> {
    Ok(auth::cookie_of(req, auth::SESSION_COOKIE, auth::secure(url), "/")?.map(|token| calls::Session { token, fragment: None, frame: false }))
}

async fn sheet(req: &Request, env: &Env, cfg: &Config, url: &Url, name: &str) -> CellResult<Response> {
    let platform = cfg.platform();
    let signed_out = || auth::to_login(&platform, &format!("/share/{name}"));
    let Some(session) = carried(req, url)? else { return signed_out() };
    let token = session.token.clone();
    let live = match ask_registry(env, &session).await {
        Err(e) if e.code == ErrorCode::Unauthenticated => return signed_out(),
        live => live?,
    };
    let who = Signed::new(live.identity, None);
    shown(env, cfg, url, name, &who, &token, None, 200).await
}

/// The sheet as it is now, with `flash` above it; a person it is not
/// shown to gets a refusal page.
#[allow(clippy::too_many_arguments)]
async fn shown(env: &Env, cfg: &Config, url: &Url, name: &str, who: &Signed, session: &str, flash: Option<Flash>, status: u16) -> CellResult<Response> {
    match load(env, cfg, url, name, who, session).await {
        Ok(sheet) => drawn(&sheet, flash, status),
        Err(e) => refused(e, name),
    }
}

/// The sheet `sheet` holds, titled for what its reader may do there.
fn drawn(sheet: &Sheet, flash: Option<Flash>, status: u16) -> CellResult<Response> {
    let title = match sheet.owner() {
        true => format!("Share “{}”", sheet.title),
        false => format!("Who has access to “{}”", sheet.title),
    };
    sheet_framable(status, &title, &render(sheet, flash))
}

/// A sheet that did not load: a refusal page for someone it is not shown
/// to, or a fragment gone.
fn refused(e: CellError, name: &str) -> CellResult<Response> {
    match e.code {
        ErrorCode::Forbidden | ErrorCode::Unauthenticated => {
            notice(403, "Not yours to share", &format!("You are not in {}, so it is not yours to share.", esc(label(name))))
        }
        ErrorCode::NotFound => notice(404, "No such fragment", &format!("There is no {}.", esc(name))),
        _ => Err(e),
    }
}

fn form_fields(bytes: &[u8]) -> BTreeMap<String, String> {
    url::form_urlencoded::parse(bytes).map(|(k, v)| (k.into_owned(), v.into_owned())).gathered()
}

/// A POST's person, once its Origin and form token hold: the token is
/// checked against the session cookie before the registry is asked who it
/// names.
pub(crate) async fn poster(req: &mut Request, env: &Env, url: &Url, platform: &str, purpose: &str) -> CellResult<Result<(String, calls::LiveSession, BTreeMap<String, String>), Response>> {
    auth::same_origin(req, platform)?;
    let bytes = crate::read_body(req, FORM_MAX_BYTES).await?;
    let fields = form_fields(&bytes);
    let Some(session) = carried(req, url)? else {
        return Ok(Err(notice(401, "Sign in first", "This page's session ended. Sign in, then open it again.")?));
    };
    if let Err(refused) = form::check(&session.token, purpose, fields.get("form").map_or("", String::as_str), js::now_ms()) {
        return Ok(Err(notice(403, "Not sent", refused.message())?));
    }
    match ask_registry(env, &session).await {
        Ok(live) => Ok(Ok((session.token, live, fields))),
        Err(e) if e.code == ErrorCode::Unauthenticated => Ok(Err(notice(401, "Sign in first", "This page's session ended. Sign in, then open it again.")?)),
        Err(e) => Err(e),
    }
}

async fn share_post(mut req: Request, env: &Env, cfg: &Config, url: &Url, name: &str) -> CellResult<Response> {
    let platform = cfg.platform();
    let (session, live, fields) = match poster(&mut req, env, url, &platform, &purpose("share", name)).await? {
        Ok(posted) => posted,
        Err(page) => return Ok(page),
    };
    let who = Signed::new(live.identity, None);
    let field = |k: &str| fields.get(k).map_or("", |v| v.trim());
    let member = || match field("member") {
        m if npub::is_identity(m) => Ok(m.to_string()),
        m => Err(CellError::invalid(format!("{m:?} is not a member"))),
    };
    let role = || match Role::parse(field("role")) {
        Some(r @ (Role::Viewer | Role::Editor)) => Ok(r),
        _ => Err(CellError::invalid("a role is viewer or editor")),
    };
    let done: CellResult<IgnoredAny> = match field("action") {
        "invite" => match invite(env, cfg, url, name, &who, &session, field("email"), role()).await {
            Ok(page) => return Ok(page),
            Err(e) => Err(e),
        },
        "role" => match (member(), role()) {
            (Ok(m), Ok(r)) => ask(env, url, name, &who, Method::Put, &format!("/api/members/{m}"), body(&SetRole { role: r })).await,
            (Err(e), _) | (_, Err(e)) => Err(e),
        },
        "remove" => match member() {
            Ok(m) => ask(env, url, name, &who, Method::Delete, &format!("/api/members/{m}"), None).await,
            Err(e) => Err(e),
        },
        "lend" => match field("agent") {
            a if npub::is_identity(a) => ask(env, url, name, &who, Method::Put, &format!("/api/members/{a}/lend"), body(&Lend { spend: field("spend") == "on", accounts: field("accounts") == "on" })).await,
            a => Err(CellError::invalid(format!("{a:?} is no agent of yours here"))),
        },
        "uninvite" => match field("email") {
            email if fragment_core::mail::valid_address(email) => ask(env, url, name, &who, Method::Delete, &format!("/api/invites/{}", enc(email)), None).await,
            _ => Err(CellError::invalid("name an invite by its email")),
        },
        "visibility" => match Visibility::parse(field("visibility")) {
            Some(v) => ask(env, url, name, &who, Method::Put, "/api/visibility", body(&SetVisibility { visibility: v })).await,
            None => Err(CellError::invalid("choose who can open it")),
        },
        // its owner: a move, offered or taken back (moves.rs)
        "move-org" | "move-person" | "move-withdraw" => {
            let moved = match field("action") {
                "move-org" => ask::<AppOwner>(env, url, name, &who, Method::Post, "/api/owner", body(&MoveTo::Org { id: field("org").to_string() })).await,
                "move-person" => ask::<AppOwner>(env, url, name, &who, Method::Post, "/api/owner", body(&MoveTo::Person { email: field("email").to_string() })).await,
                _ => ask::<AppOwner>(env, url, name, &who, Method::Delete, "/api/owner/move", None).await,
            };
            match moved {
                Ok(owned) => {
                    let said = match (&owned.moving, &owned.owner) {
                        (Some(m), _) => format!("Offered to {}: it moves once they accept.", m.to.shown()),
                        (None, OwnerRef::Org { .. }) => format!("{} owns it now.", owned.owner.shown()),
                        (None, OwnerRef::Person { .. }) if field("action") == "move-withdraw" => "Taken back: it stays where it is.".to_string(),
                        (None, OwnerRef::Person { .. }) => format!("{} owns it now.", owned.owner.shown()),
                    };
                    return shown(env, cfg, url, name, &who, &session, Some(Flash::Said(said)), 200).await;
                }
                Err(e) => Err(e),
            }
        }
        // the share link only: the inbox's token is an integration's,
        // rotated with the CLI
        "rotate" => match ask::<IgnoredAny>(env, url, name, &who, Method::Post, "/api/rotate", Some(r#"{"scopes":["view"]}"#.to_string())).await {
            Ok(_) => return shown(env, cfg, url, name, &who, &session, Some(Flash::Done("A new share link: the old one no longer opens it.")), 200).await,
            Err(e) => Err(e),
        },
        // a member's own, as `fragment members leave`: then the sheet is
        // not theirs to see
        "leave" => {
            /// What leaving reads of `GET /api/status`.
            #[derive(Deserialize)]
            struct Titled {
                title: Option<String>,
            }
            let title = ask::<Titled>(env, url, name, &who, Method::Get, "/api/status", None).await.ok().and_then(|s| s.title);
            match ask::<IgnoredAny>(env, url, name, &who, Method::Delete, "/api/members/me", None).await {
                Ok(_) => return left(title.as_deref().unwrap_or(label(name))),
                Err(e) => Err(e),
            }
        }
        _ => Err(CellError::invalid("no such change")),
    };
    match done {
        Ok(_) => Ok(auth::redirect(&format!("/share/{name}"), &[])?.with_status(303)),
        Err(e) if matches!(e.code, ErrorCode::InvalidRequest | ErrorCode::NotFound | ErrorCode::AlreadyExists | ErrorCode::Forbidden | ErrorCode::RateLimited | ErrorCode::Conflict | ErrorCode::BudgetUsedUp) => {
            let status = e.code.status();
            // sharing refused while it has reach says so in the sheet's words
            let why = match e.reason {
                Some(fragment_proto::Reason::PrivateWhileReaching) => REACH_LINE.to_string(),
                Some(fragment_proto::Reason::MembersOnlyHere) => HOME_LINE.to_string(),
                _ => e.message,
            };
            shown(env, cfg, url, name, &who, &session, Some(Flash::Refused(why)), status).await
        }
        Err(e) => Err(e),
    }
}

/// What a member who left sees: it is not theirs to see any more.
fn left(title: &str) -> CellResult<Response> {
    sheet_framable(
        200,
        &format!("You left “{title}”"),
        "<p>It is no longer shared with you. Its owner can share it with you again.</p><footer><button type=\"button\" data-done>Done</button></footer>",
    )
}

/// Shares it with whoever signs in as `email` (decisions 48 and 63): the
/// invite waiting on it, mailed to them, theirs once they accept it.
/// Someone in already is not added again: a role changes in the list, so
/// an Add at the default role never lowers one.
#[allow(clippy::too_many_arguments)]
async fn invite(env: &Env, cfg: &Config, url: &Url, name: &str, who: &Signed, session: &str, email: &str, role: CellResult<Role>) -> CellResult<Response> {
    let role = role?;
    let email = email.trim().to_ascii_lowercase();
    if !fragment_core::mail::valid_address(&email) {
        return Err(CellError::invalid(format!("{email:?} is not an email")));
    }
    let before = match load(env, cfg, url, name, who, session).await {
        Ok(sheet) => sheet,
        Err(e) => return refused(e, name),
    };
    // (anyone but its owner is refused by the fragment, below)
    if let Some(m) = before.member_by_email(&email).filter(|_| before.owner()) {
        return drawn(&before, Some(Flash::Already { who: email, role: m.role }), 200);
    }
    let again = before.invites.iter().any(|i| i.email == email);
    let flash = match ask::<Shared>(env, url, name, who, Method::Post, "/api/invites", body(&CreateInvite { email: email.to_string(), role })).await? {
        Shared::Invited(i) => Flash::Invited { who: email, role: i.role, again, mailed: cfg.mail_from.is_some() },
        Shared::Member(_) => return Err(CellError::host("an invite made a member at once: invites wait for a yes (decision 63)")),
    };
    shown(env, cfg, url, name, who, session, Some(flash), 200).await
}

/// `/api/invites…`: a person's own answers to the invites waiting on the
/// emails they sign in with (decision 63; registry/invites.rs). `GET`
/// them; `POST <fragment>/accept`, their yes, which makes them a member
/// there; `POST <fragment>/decline`, their no. Each takes no body (or
/// `{}`). Their agent answers them for them, acting `for` them (the
/// registry decides: invites.rs `invitee_by`).
pub(crate) async fn invites(mut req: Request, env: &Env, url: &Url, rest: &[&str]) -> CellResult<Response> {
    let bytes = crate::read_body(&mut req, limits::BODY_MAX_BYTES).await?;
    // the registry takes `for` here (its owner's agent answers for them),
    // and no mandate yet: one is refused, never dropped
    if req.headers().get(fragment_core::mandate::HEADER)?.is_some() {
        return Err(CellError::invalid("invites take `for=<the agent's owner>`, not a mandate"));
    }
    let (by, acting_for) = (crate::orgs::signed_by(env, &req, url, &bytes)?, crate::acting_for(url)?);
    let empty = bytes.is_empty() || serde_json::from_slice::<serde_json::Map<String, Value>>(&bytes).is_ok_and(|m| m.is_empty());
    match (req.method(), rest) {
        (Method::Get, []) => crate::json_answer(&ask_registry(env, &InvitesFor { by, acting_for }).await?),
        (Method::Post, [_, "accept" | "decline"]) if !empty => Err(CellError::invalid("this takes no body (or {})")),
        (Method::Post, [fragment, verb @ ("accept" | "decline")]) => {
            let (fragment, yes) = (crate::named_fragment(fragment)?, *verb == "accept");
            match (ask_registry(env, &AnswerInvite { by, acting_for, fragment: fragment.clone(), yes }).await?.role, yes) {
                // its page, which the person's client opens (FIN-458)
                (Some(role), true) => crate::json_answer(&InviteAccepted { open: Some(crate::config::Config::from_env(env).canonical(url, &fragment)), fragment, role }),
                (None, false) => crate::json_answer(&json!({ "ok": true, "declined": fragment })),
                _ => Err(CellError::host("the registry's answer to an invite's yes or no named no role, or one after a no")),
            }
        }
        (m, _) => Err(CellError::new(ErrorCode::NotFound, format!("no route {} {}", m.as_ref(), url.path()))),
    }
}

/// `POST /api/access-requests/<fragment>/dismiss` (`{requester}`, their
/// identity): a fragment's owner dismisses a request for access to it (its
/// notice's Dismiss: registry/asks.rs, FIN-502). Their agent dismisses for
/// them, acting `for` them, as it answers their invites. None waiting from
/// them: 404 (`reason: gone`).
pub(crate) async fn dismiss_request(mut req: Request, env: &Env, url: &Url, rest: &[&str]) -> CellResult<Response> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Dismissed {
        requester: String,
    }
    let bytes = crate::read_body(&mut req, limits::BODY_MAX_BYTES).await?;
    let (by, acting_for) = (crate::orgs::signed_by(env, &req, url, &bytes)?, crate::acting_for(url)?);
    match (req.method(), rest) {
        (Method::Post, [fragment, "dismiss"]) => {
            let asked: Dismissed = serde_json::from_slice(&bytes).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            if !npub::is_identity(&asked.requester) {
                return Err(CellError::invalid("requester is the identity (npub) that asked"));
            }
            let fragment = crate::named_fragment(fragment)?;
            ask_registry(env, &crate::registry::asks::DismissAsk { by, acting_for, fragment, requester: asked.requester.clone() }).await?;
            crate::json_answer(&json!({ "ok": true, "dismissed": asked.requester }))
        }
        (m, _) => Err(CellError::new(ErrorCode::NotFound, format!("no route {} {}", m.as_ref(), url.path()))),
    }
}

/// `GET /api/access`: the fragments `who` owns, in their list's order,
/// each with who may open it (docs/api.md, Sharing). A fragment someone
/// else may be in or invited to (`Sharing::with_others`) is asked for its
/// members and invites as `who`, its first `ACCESS_ASKED_MAX` at most,
/// `ACCESS_ASKED_AT_ONCE` at a time; the rest have their list's counts
/// alone, which no fragment is woken for. Members are named by email (an
/// agent by its label, its title and its owner's email), at most
/// `ACCESS_PROFILES_MAX` identities.
pub(crate) async fn access(env: &Env, url: &Url, who: &Signed) -> CellResult<Access> {
    if who.kind != IdentityKind::Person {
        return Err(CellError::new(ErrorCode::Forbidden, "the access view is a person's: an agent reads each fragment's members"));
    }
    let owned: Vec<ListedFragment> = crate::principal::ask(env, &who.id, &crate::principal::calls::List::default()).await?.fragments.into_iter().filter(|f| f.role == Role::Owner).collect();
    let asked: Vec<String> = owned.iter().filter(|f| f.sharing.is_none_or(|s| s.with_others())).take(limits::ACCESS_ASKED_MAX).map(|f| f.name.clone()).collect();
    assert!(asked.len() <= limits::ACCESS_ASKED_MAX, "the access view asks a bounded number of fragments");
    let mut found: BTreeMap<String, (Vec<Member>, Vec<Invite>)> = BTreeMap::new();
    let mut unnamed: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for round in asked.chunks(limits::ACCESS_ASKED_AT_ONCE) {
        let answers = join_all(round.iter().map(|name| async move {
            let (members, invites) = join(ask::<MemberList>(env, url, name, who, Method::Get, "/api/members", None), ask::<InviteList>(env, url, name, who, Method::Get, "/api/invites", None)).await;
            let read = match (members, invites) {
                (Ok(m), Ok(i)) => Ok((m.members, i.invites)),
                (Err(e), _) | (_, Err(e)) => Err(e),
            };
            (name.clone(), read)
        }))
        .await;
        for (name, read) in answers {
            match read {
                // an agent in with its person is no entry of its own, nor
                // named among its agents (decision 64)
                Ok((all, invites)) => {
                    let (entity, members): (Vec<Member>, Vec<Member>) = all.iter().cloned().partition(|m| with_their_person(m, &all));
                    unnamed.insert(name.clone(), entity.into_iter().map(|m| m.principal).collect());
                    found.insert(name, (members, invites));
                }
                // deleted since its row was read, or not answering now:
                // its row keeps its counts
                Err(e) => console_error!("the access view did not read {name} ({:?})", e.code),
            }
        }
    }
    // the people named, the first fragments' first, at most ACCESS_PROFILES_MAX
    let mut ids: Vec<String> = vec![];
    for name in &asked {
        for id in found.get(name).map(|(m, _)| named_ids(&m.iter().take(limits::ACCESS_MEMBERS_MAX + 1).cloned().collect::<Vec<_>>())).unwrap_or_default() {
            if !ids.contains(&id) && ids.len() < limits::ACCESS_PROFILES_MAX {
                ids.push(id);
            }
        }
    }
    let named = profiles(env, ids).await;
    let email = |id: &str| named.get(id).and_then(|p| p.email.clone());
    let fragments = owned
        .into_iter()
        .map(|f| {
            let (members, more, invites) = match found.remove(f.name.as_str()) {
                Some((members, invites)) => {
                    let others: Vec<&Member> = members.iter().filter(|m| m.principal != who.id).collect();
                    let more = others.len().saturating_sub(limits::ACCESS_MEMBERS_MAX) as u64;
                    let listed = others
                        .into_iter()
                        .take(limits::ACCESS_MEMBERS_MAX)
                        .map(|m| AccessMember {
                            principal: m.principal.clone(),
                            role: m.role,
                            kind: m.kind,
                            email: email(&m.principal),
                            name: named.get(&m.principal).and_then(|p| p.name.clone()),
                            title: named.get(&m.principal).and_then(|p| p.title.clone()),
                            owner: m.owner.clone(),
                            owner_email: m.owner.as_deref().and_then(email),
                            // a person's own agents are never named (decision 63)
                            agents: vec![],
                        })
                        .collect();
                    (Some(listed), more, invites)
                }
                None => (None, 0, vec![]),
            };
            // a guest's agent named nowhere, its members read or not (decision 64)
            let others = f.sharing.as_ref().is_none_or(|s| s.with_others());
            let agents = fragment_core::permit::access_agents(f.agents, unnamed.get(&f.name).map(Vec::as_slice), others);
            AccessRow { name: f.name, kind: f.kind, title: f.title, sharing: f.sharing, agents, members, more, invites }
        })
        .collect();
    Ok(Access { fragments })
}
