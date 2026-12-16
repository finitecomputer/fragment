//! Serving a fragment: its site from the `live` pin, the machine-read
//! plane (`__files`, `__file`), a blob by its hash (`__blob`, and an
//! editor's page uploading one there), browser calls (`__op`), who is in
//! it (`__people`, `__members`), and the change feed (`__watch`). Who may
//! see what follows the fragment's visibility:
//! members always; on a `link` or `public` fragment, whoever holds the
//! share link counts as a viewer (a `?view=` token sets a cookie on the
//! fragment's origin, and a page's navigation goes on without it); on a
//! `public` fragment, everyone else holds the
//! `public` floor. An unsigned browser calling an operation gets an
//! anonymous principal: a random cookie whose hash names it. A browser
//! signed in on this origin (`__signin`, the router's) is its person.
//! Sharing is the platform's (`/share/<name>`, share.rs), never here: a
//! page here is the fragment's author's.
//!
//! The router hands a site request's signer or session on unresolved: a
//! page or a file answers alike for everyone who may see the fragment, so
//! the registry is asked who is asking only when the anonymous standing may
//! not read (`reader`), or when the answer is someone's (`answers_someone`,
//! and the app's own routes).

use fragment_core::permit::Action;
use fragment_core::site::{ANON_COOKIE, VIEW_COOKIE};
use fragment_core::{npub, site};
use fragment_proto::{valid_repo_path, ErrorCode, OpCall, Role, Visibility};
use fragment_templates::{blessed, File, ADD_CSS, ADD_JS, CLIENT_CSS, CLIENT_JS, COMMENTS_JS, FILES_CSS, FILES_JS, MARKDOWN_JS, SW_JS};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use worker::*;

use crate::assets;
use crate::error::{CellError, CellResult};
use crate::fragment::{as_themselves, decide, decode_segment, json_response, Caller, Facts, FragmentCell, MetaKey};
use crate::js;
use crate::routed::Credential;
use fragment_core::gather::Gathered;

/// Marks a site request's refusal (401, 403) as the platform's, never an
/// app's answer: the router answers a browser's navigation to one as a
/// page (`auth::refused`), and drops the mark from any other answer. An
/// app that sent it would only get its own fragment's refusal page, which
/// a redirect of its own gets it anyway.
pub(crate) const REFUSAL: &str = "x-fragment-refusal";
/// Marks the app's own answer (`app_owned`): its code's, and its site's
/// pages and files, its own or its blessed template's. The router's
/// `framing_floor` leaves who may frame one to the app
/// (`answer_headers::Answered::FragmentApp`), and takes the mark off every
/// answer. Every other answer here (the files view, `__file`, the preview
/// image, the browser's scripts, an error) is the platform's, and gets the
/// platform's floor. A header, since the answer passes `updating::answer`
/// before the floor; an app that sends it gains nothing: its answers are
/// marked anyway.
pub(crate) const APP_ANSWER: &str = "x-fragment-app-answer";
const VIEW_COOKIE_AGE_S: i64 = 7 * 24 * 3600;
const ANON_COOKIE_AGE_S: i64 = 365 * 24 * 3600;
/// Pages up to this size get Open Graph tags from `meta`.
const OG_MAX_BYTES: u64 = 1024 * 1024;

pub(crate) fn eq_ct(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

struct Origin {
    secure: bool,
}

impl Origin {
    /// One of the origin's own cookies, `__Host-` over https as its
    /// sessions are (`auth::set_cookie`), so no other fragment's page or
    /// answer can set one in its place.
    fn cookie(&self, base: &str, value: &str, max_age_s: i64) -> String {
        crate::auth::set_cookie(base, value, "/", max_age_s, self.secure)
    }
}

/// The anonymous principal a cookie names.
fn anon_principal(cookie_value: &str) -> String {
    format!("{}{}", npub::ANON_PREFIX, &hex::encode(Sha256::digest(cookie_value.as_bytes()))[..32])
}

/// 304 for a request whose `If-None-Match` names `etag`, with the headers
/// the full answer would carry; `None` otherwise.
pub(crate) fn not_modified(req: &Request, etag: &str, cache: &str) -> CellResult<Option<Response>> {
    match req.headers().get("if-none-match")? {
        Some(tags) if site::not_modified(&tags, etag) => {
            let h = Headers::new();
            h.set("etag", etag)?;
            h.set("cache-control", cache)?;
            Ok(Some(Response::empty()?.with_status(304).with_headers(h)))
        }
        _ => Ok(None),
    }
}

/// A browser file from the release's Static Assets, revalidated by its indexed SHA.
async fn browser_asset(req: &Request, env: &Env, file: &File, content_type: &str) -> CellResult<Response> {
    let etag = format!("\"{}\"", &file.sha256[..16]);
    if let Some(resp) = not_modified(req, &etag, "no-cache")? {
        return Ok(resp);
    }
    let h = Headers::new();
    h.set("content-type", content_type)?;
    h.set("cache-control", "no-cache")?;
    h.set("etag", &etag)?;
    if req.method() == Method::Head {
        h.set("content-length", &file.size.to_string())?;
        return Ok(Response::empty()?.with_headers(h));
    }
    assets::body(env, file, h).await
}

/// Whether a site path's answer is someone's, beyond whether they may see
/// the fragment: an operation's call, a socket (`__live`'s presence; a
/// member's `__watch` closes when they leave), or a push subscription. Its
/// caller is resolved first.
fn answers_someone(path: &str) -> bool {
    path.starts_with("__op/") || path.starts_with("__secrets/") || matches!(path, "__push-key" | "__push-sub" | "__push-unsub" | "__watch" | "__live" | "__door" | "__search")
}

/// A browser's navigation to a page: a GET or HEAD that its Fetch
/// Metadata names one (`Sec-Fetch-Mode: navigate`, which no page's script
/// sets) and whose `Accept` names HTML. A link unfurler sends no Fetch
/// Metadata, so it reads the page, and its Open Graph tags, where it asked.
fn page_navigation(req: &Request) -> CellResult<bool> {
    let get = matches!(req.method(), Method::Get | Method::Head);
    let navigate = req.headers().get("sec-fetch-mode")?.as_deref() == Some("navigate");
    Ok(get && navigate && req.headers().get("accept")?.is_some_and(|a| a.contains("text/html")))
}

/// The answer to a navigation that brought the share link: its cookie, and
/// on to the same path and query without `view` (`302`, never cached),
/// on this origin (`site::way_on`).
fn without_view(url: &url::Url, cookies: &[String]) -> CellResult<Response> {
    let location = site::way_on(url.path(), url.query());
    let mut resp = Response::empty()?.with_status(302);
    let h = resp.headers_mut();
    h.set("location", &location)?;
    h.set("cache-control", "no-store")?;
    with_cookies(resp, cookies)
}

/// `__file`, the content plane: a content file is data, never a page of
/// the fragment's, so HTML there is sandboxed (no script, an opaque origin)
/// and renders inert. Scriptable media is the router's to sandbox, on every
/// answer of the origin (`fragment_origin`, lib.rs); other types need
/// nothing (nosniff keeps them the type they name), and a PDF must not be
/// sandboxed: Chrome's viewer does not render under a CSP sandbox.
fn content_file(resp: Response) -> CellResult<Response> {
    let h = resp.headers().clone();
    let content_type = h.get("content-type")?.unwrap_or_default();
    if site::opened_as(&content_type) == site::Opened::Page {
        h.append("content-security-policy", "sandbox")?;
    }
    Ok(resp.with_headers(h))
}

/// The app's own answer, marked (`APP_ANSWER`). Cloned: a facet's answer
/// has immutable headers.
fn app_owned(resp: Response) -> CellResult<Response> {
    let h = resp.headers().clone();
    h.set(APP_ANSWER, "1")?;
    Ok(resp.with_headers(h))
}

fn with_cookies(mut resp: Response, cookies: &[String]) -> CellResult<Response> {
    for c in cookies {
        resp.headers_mut().append("set-cookie", c)?;
    }
    Ok(resp)
}

impl FragmentCell {
    /// A site request's answer, its refusal marked as the platform's (`REFUSAL`).
    pub(crate) async fn serve(&self, req: Request, caller: &Caller, name: &str, rest: &str) -> CellResult<Response> {
        match self.answer(req, caller, name, rest).await {
            Err(e) if crate::auth::is_refusal(e.code) => {
                let mut resp = e.response()?;
                resp.headers_mut().set(REFUSAL, "1")?;
                Ok(resp)
            }
            answered => answered,
        }
    }

    async fn answer(&self, mut req: Request, caller: &Caller, name: &str, rest: &str) -> CellResult<Response> {
        // A fragment's one service worker is the platform's: an app's
        // would see every navigation on its scope before this origin does,
        // a share link's `?view=` among them. A worker's script is asked
        // for with `Service-Worker: script` (no page's code sets it).
        if req.headers().get("service-worker")?.is_some() && rest != "__sw.js" {
            return Err(CellError::new(ErrorCode::NotFound, "no service worker but the platform's (__sw.js) is served on a fragment's origin"));
        }
        // the fragment's facts, read once for the whole request
        let mut facts = self.facts()?;
        // the query string, as the request arrived (the router's URL)
        let url = caller.url.clone();
        let origin = Origin { secure: caller.url.scheme() == "https" };
        let cookies = req.headers().get("cookie")?.unwrap_or_default();
        let via_query = url.query_pairs().any(|(k, v)| k == "view" && eq_ct(&v, &facts.view_token));
        let via_cookie = site::origin_cookie(&cookies, VIEW_COOKIE, origin.secure).is_some_and(|v| eq_ct(v, &facts.view_token));
        let link = via_query || via_cookie;
        let mut set = vec![];
        if via_query {
            set.push(origin.cookie(VIEW_COOKIE, &facts.view_token, VIEW_COOKIE_AGE_S));
            // A page's navigation keeps the token in the cookie alone: it
            // goes on to its URL without `view`, so the page's code never
            // reads the token from its address, nor reports it (a card's
            // errors; the audit's M2). A frame's goes on too, and opens
            // nothing: no cookie of this origin counts in a frame (lib.rs
            // `fetched`), so a share link is never framed.
            if page_navigation(&req)? {
                return without_view(&url, &set);
            }
        }
        let path: String = rest.split('/').map(decode_segment).collect::<Vec<_>>().join("/");
        let anon = site::origin_cookie(&cookies, ANON_COOKIE, origin.secure).filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit())).map(anon_principal);
        // who a socket connected as is asked again later (live.rs)
        let credential = if path == "__live" { caller.unresolved.clone() } else { None };
        // what a socket's accept waited on, for its client (`Server-Timing`)
        let mut laps = js::Laps::start();
        let resolved;
        let caller = if answers_someone(&path) {
            resolved = self.identified(caller, name).await?;
            &*resolved
        } else {
            caller
        };
        laps.lap("identity");
        if path == "__live" && self.cfg.test_hooks {
            self.held_live().await?;
        }
        let resp = if let Some(op) = path.strip_prefix("__op/") {
            if req.method() != Method::Post {
                return Err(CellError::invalid("call an operation with POST"));
            }
            let is_json = req.headers().get("content-type")?.is_some_and(|c| c.starts_with("application/json"));
            if !is_json {
                // A cross-site form cannot send JSON without a preflight.
                return Err(CellError::invalid("send the call as application/json"));
            }
            let body: OpCall = serde_json::from_slice(&req.bytes().await?).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            let principal = match (caller.principal(), anon) {
                (Some(p), _) => p.to_string(),
                (None, Some(a)) => a,
                (None, None) => {
                    let fresh = js::random_hex::<32>();
                    set.push(origin.cookie(ANON_COOKIE, &fresh, ANON_COOKIE_AGE_S));
                    anon_principal(&fresh)
                }
            };
            let result = self.call_op(caller, &facts, &principal, link, op, body, false).await?;
            json_response(&result)?
        } else if path == "__search" {
            // its own index, asked from its page as the asker, who pays for
            // the question's embedding (searchable.rs): viewers and up
            if req.method() != Method::Post || !req.headers().get("content-type")?.is_some_and(|c| c.starts_with("application/json")) {
                return Err(CellError::invalid("ask with POST, the question as application/json"));
            }
            let body = crate::read_body(&mut req, SEARCH_BODY_MAX_BYTES).await?;
            let q = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            self.search_page(caller, link, q).await?
        } else if let Some(op) = path.strip_prefix("__push-").filter(|op| matches!(*op, "key" | "sub" | "unsub")) {
            // web push: anyone who can see the fragment (push.rs)
            self.admit(&facts, caller, link, Role::Public)?;
            let answer = if op == "key" {
                self.push_key().await?
            } else {
                if req.method() != Method::Post || !req.headers().get("content-type")?.is_some_and(|c| c.starts_with("application/json")) {
                    return Err(CellError::invalid("POST the subscription as application/json"));
                }
                let body: Value = serde_json::from_slice(&req.bytes().await?).map_err(|e| CellError::invalid(format!("body: {e}")))?;
                let principal = caller.principal().map(str::to_string).or(anon).unwrap_or_else(|| "anonymous".into());
                if op == "sub" {
                    self.push_subscribe(&body, &principal)?
                } else {
                    self.push_unsubscribe(&body)?
                }
            };
            json_response(&answer)?
        } else if let Some(key) = path.strip_prefix("__secrets/") {
            // one of its secrets set from its own page, by an editor there,
            // as `PUT /api/f/{name}/secrets/{KEY}` sets it: written, never
            // read back (a connector's bot token, pasted where only the
            // platform keeps it)
            if req.method() != Method::Put || !req.headers().get("content-type")?.is_some_and(|c| c.starts_with("application/json")) {
                return Err(CellError::invalid("PUT the secret as application/json: {value, hosts}"));
            }
            let key = key.to_string();
            let body = req.bytes().await?;
            self.put_secret(caller, &key, body).await?
        } else if path == "__door" {
            // its owner binding this connector as their agent's door, from its page (doors.rs)
            if req.method() == Method::Get {
                json_response(&self.door_binding(caller)?)?
            } else {
                if req.method() != Method::Post || !req.headers().get("content-type")?.is_some_and(|c| c.starts_with("application/json")) {
                    return Err(CellError::invalid("POST the door's binding as application/json"));
                }
                let body: Value = serde_json::from_slice(&req.bytes().await?).map_err(|e| CellError::invalid(format!("body: {e}")))?;
                json_response(&self.bind_door(caller, &body).await?)?
            }
        } else if path == "__people" {
            // names for a page: a person's picture, and their email to a
            // member asking of a member (decision 48), or that it is an agent
            self.reader(&mut facts, caller, link, Role::Public).await?;
            let ids: Vec<String> = url.query_pairs().filter(|(k, _)| k == "id").map(|(_, v)| v.into_owned()).collect();
            // who asks decides the emails: resolved, though the page is anyone's
            let asker = self.identified(caller, &facts.name).await?;
            // a membership, not a role (decision 48: a member asking of a member)
            let emails_of = match asker.principal() {
                Some(p) if self.member_role(p)?.is_some() => self.members_among(&ids)?,
                _ => vec![],
            };
            json_response(&self.people(ids, emails_of).await?)?
        } else if let Some(channel) = path.strip_prefix("__channel/") {
            if req.method() != Method::Get {
                return Err(CellError::invalid("read a channel with GET"));
            }
            // `__channel/<c>`: a page; `__channel/<c>/newest`: its posters' newest
            let (channel, newest) = match channel.strip_suffix("/newest") {
                Some(c) => (c, true),
                None => (channel, false),
            };
            if !fragment_proto::valid_channel_name(channel) {
                return Err(CellError::invalid("invalid channel name"));
            }
            let read = self.channel_read_role(channel)?;
            self.reader(&mut facts, caller, link, read).await?;
            if newest {
                json_response(&self.channel_newest(channel)?)?
            } else {
                let (after, before, limit) = crate::channels::page_query(&url)?;
                json_response(&self.channel_page(channel, after, before, limit)?)?
            }
        } else if path == "__members" {
            // who is in it, for a page (a chat's agents, its lead the first
            // added): viewers and up, as the API's list
            self.reader(&mut facts, caller, link, Role::Viewer).await?;
            json_response(&self.member_list()?)?
        } else if path == "__schedules" {
            // its scheduled records, for a page (schedules.rs): viewers and
            // up, as the API's list
            let caller = self.reader(&mut facts, caller, link, Role::Viewer).await?;
            json_response(&self.schedule_list(&caller)?)?
        } else if let Some(sha) = path.strip_prefix("__blob/") {
            match req.method() {
                // one of this fragment's blobs by its hash (blobs.rs): viewers and up
                Method::Get | Method::Head => {
                    self.reader(&mut facts, caller, link, Role::Viewer).await?;
                    self.serve_blob(&req, sha).await?
                }
                // a page's upload (a chat's attachment), its bytes streamed
                // through the router: editors, as the API's (`put_blob`)
                Method::Put => match self.identified(caller, name).await {
                    Ok(caller) => self.put_blob(&caller, sha, &req).await?,
                    Err(e) => {
                        // its bytes are read all the same (js::drain)
                        js::drain(&req).await?;
                        return Err(e);
                    }
                },
                _ => return Err(CellError::invalid("read a blob with GET or HEAD, or upload one with PUT")),
            }
        } else if path == "__sw.js" {
            browser_asset(&req, &self.env, &SW_JS, "text/javascript; charset=utf-8").await?
        } else if path == "__watch" {
            self.watch(&req, caller, &facts, link)?
        } else if path == "__live" {
            // an unsigned visitor without a cookie yet gets one, as a call
            // does: its sockets share one principal, and one query budget
            let principal = match (caller.principal(), anon) {
                (Some(p), _) => p.to_string(),
                (None, Some(a)) => a,
                (None, None) => {
                    let fresh = js::random_hex::<32>();
                    set.push(origin.cookie(ANON_COOKIE, &fresh, ANON_COOKIE_AGE_S));
                    anon_principal(&fresh)
                }
            };
            // a browser's page names itself on its upgrade (`Origin`: the
            // router took only this fragment's own, lib.rs `own_page_socket`);
            // the CLI's and a computer's sign, and read a refusal's status
            let page = req.headers().get("origin")?.is_some() && !matches!(credential, Some(Credential::Key(_)));
            // the share link it came by as it holds now, in the step that
            // accepts the socket: one rotated while who it is was asked
            // (the await above) opens nothing by it
            let link = link && self.facts()?.view_token == facts.view_token;
            match self.live(&req, caller, credential, &principal, link) {
                Ok(resp) => {
                    laps.lap("accept");
                    laps.stamp(resp)?
                }
                Err(e) if page && crate::auth::is_refusal(e.code) => crate::live::refused_page(&e.message)?,
                Err(e) => return Err(e),
            }
        } else {
            match req.method() {
                Method::Get | Method::Head => self.site(&mut req, caller, &mut facts, &path, &url, link, anon).await?,
                // Only the app's own routes take other methods.
                _ => self.app_fetch(&mut req, caller, &facts, &path, &url, link, anon).await?,
            }
        };
        // whichever of its branches answered (live, main, the release's data, a HEAD)
        let resp = if path == "__file" { content_file(resp)? } else { resp };
        with_cookies(resp, &set)
    }

    /// `__file?path=<p>&v=<commit>` (FIN-340): the file at `main` or `live`
    /// whose last change is that commit, kept for good (`pinned_cache`, its
    /// `ETag` the commit, 304 to a browser that has it); a file whose
    /// version is another, a 302 to that one's URL (`no-store`): a URL
    /// answers its bytes or sends the browser on, never other bytes. None
    /// when neither pin has the file (its blessed template's data, or
    /// nothing, as without a version).
    async fn versioned_file(&self, req: &Request, facts: &Facts, p: &str, v: &str, public: bool, head: bool) -> CellResult<Option<Response>> {
        // the pins an unversioned `__file` reads, in its order
        let mut current = None;
        for &which in self.content_pins()? {
            match self.tree_row(which, p)? {
                Some(row) if row.last_commit == v => {
                    // a blob's bytes come by the pointer table, not by the
                    // commit `v` names: revalidated, never kept (`kept_bytes`)
                    let cache = if kept_bytes(row.size) { site::pinned_cache(public) } else { "no-cache" };
                    let etag = site::file_etag(v);
                    if let Some(resp) = not_modified(req, &etag, cache)? {
                        return Ok(Some(resp));
                    }
                    let mut resp = if head {
                        let size = match crate::blobs::maybe_pointer(row.size) {
                            true => self.pointer(which, p)?.map_or(row.size, |(_, size)| size),
                            false => row.size,
                        };
                        let h = Headers::new();
                        h.set("content-type", site::mime_for_path(p))?;
                        h.set("content-length", &size.to_string())?;
                        Response::empty()?.with_headers(h)
                    } else {
                        self.stream_file(facts, which, &row, req.headers().get("range")?.as_deref()).await?
                    };
                    resp.headers_mut().set("cache-control", cache)?;
                    resp.headers_mut().set("etag", &etag)?;
                    return Ok(Some(resp));
                }
                Some(row) => current = current.or(Some(row.last_commit)),
                None => {}
            }
        }
        let Some(now) = current else { return Ok(None) };
        let mut to = url::form_urlencoded::Serializer::new(String::new());
        to.append_pair("path", p).append_pair("v", &now);
        let h = Headers::new();
        h.set("location", &format!("__file?{}", to.finish()))?;
        h.set("cache-control", "no-store")?;
        Ok(Some(Response::empty()?.with_status(302).with_headers(h)))
    }

    /// The author's `fetch` for a path that is not a site file: it sees the
    /// fragment's public URL and who is asking (`x-fragment-principal`,
    /// `x-fragment-role`), so they are resolved first.
    #[allow(clippy::too_many_arguments)]
    async fn app_fetch(&self, req: &mut Request, caller: &Caller, facts: &Facts, path: &str, url: &url::Url, link: bool, anon: Option<String>) -> CellResult<Response> {
        let caller = self.identified(caller, &facts.name).await?;
        let role = self.admit(facts, &caller, link, Role::Public)?;
        let who = caller.principal().map(npub::display).or(anon).unwrap_or_else(|| "anonymous".into());
        let facet = match self.facet() {
            Ok(f) => f,
            Err(e) if e.code == ErrorCode::NoCode => {
                return Err(CellError::new(ErrorCode::NotFound, format!("no page or app route for {} /{path}", req.method().as_ref())))
            }
            Err(e) => return Err(e),
        };
        let headers = Headers::new();
        for k in ["content-type", "accept", "if-none-match", "range"] {
            if let Some(v) = req.headers().get(k)? {
                headers.set(k, &v)?;
            }
        }
        headers.set("x-fragment-principal", &who)?;
        headers.set("x-fragment-role", role.as_str())?;
        let mut init = RequestInit::new();
        // the app's redirect is the browser's to follow: followed here, it
        // came back into the app at its Location (an app sending a blob's
        // bytes to `__file`) and the app answered that path instead
        init.with_method(req.method()).with_headers(headers).with_redirect(RequestRedirect::Manual);
        if !matches!(req.method(), Method::Get | Method::Head) {
            let body = req.bytes().await?;
            if !body.is_empty() {
                init.with_body(Some(worker::js_sys::Uint8Array::from(body.as_slice()).into()));
            }
        }
        // the share link's token is the platform's, never the app's to read
        let query = url.query().and_then(site::query_without_view).map(|q| format!("?{q}")).unwrap_or_default();
        let target = format!("{}{path}{query}", self.cfg.canonical(&caller.url, &facts.name));
        facet.fetch(Request::new_with_init(&target, &init)?).await.and_then(app_owned)
    }

    /// The change feed for `fragment sync --watch`: a frame per external
    /// move of main. Viewers and up; a revoked member's feed closes.
    fn watch(&self, req: &Request, caller: &Caller, facts: &Facts, link: bool) -> CellResult<Response> {
        if !req.headers().get("upgrade")?.is_some_and(|u| u.eq_ignore_ascii_case("websocket")) {
            return Err(CellError::invalid("__watch is a WebSocket; send Upgrade: websocket"));
        }
        let standing = self.standing(caller, link)?;
        decide(facts.visibility, standing, Action::Read(Role::Viewer))?;
        let pair = WebSocketPair::new()?;
        let who = match caller.principal() {
            Some(p) if as_themselves(standing) => format!("p:{p}"),
            _ => "view".to_string(),
        };
        self.state.accept_websocket_with_tags(&pair.server, &["watch", &who]);
        pair.server.send_with_str(json!({ "type": "hello", "ref": "main", "sha": facts.pin_main }).to_string())?;
        Ok(Response::from_websocket(pair.client)?)
    }

    #[allow(clippy::too_many_arguments)]
    async fn site(&self, req: &mut Request, caller: &Caller, facts: &mut Facts, path: &str, url: &url::Url, link: bool, anon: Option<String>) -> CellResult<Response> {
        // a page or a file reads alike for everyone who may see the fragment
        let reader = self.reader(facts, caller, link, Role::Public).await?;
        let caller: &Caller = &reader;
        let head = req.method() == Method::Head;
        if path == "__fragment.js" {
            return browser_asset(req, &self.env, &CLIENT_JS, "text/javascript; charset=utf-8").await;
        }
        if path == "__comments.js" {
            return browser_asset(req, &self.env, &COMMENTS_JS, "text/javascript; charset=utf-8").await;
        }
        if path == "__fragment.css" {
            return browser_asset(req, &self.env, &CLIENT_CSS, "text/css; charset=utf-8").await;
        }
        if path == "__files.js" {
            return browser_asset(req, &self.env, &FILES_JS, "text/javascript; charset=utf-8").await;
        }
        if path == "__files.css" {
            return browser_asset(req, &self.env, &FILES_CSS, "text/css; charset=utf-8").await;
        }
        if path == "__markdown.js" {
            return browser_asset(req, &self.env, &MARKDOWN_JS, "text/javascript; charset=utf-8").await;
        }
        if path == "__add.js" {
            return browser_asset(req, &self.env, &ADD_JS, "text/javascript; charset=utf-8").await;
        }
        if path == "__add.css" {
            return browser_asset(req, &self.env, &ADD_CSS, "text/css; charset=utf-8").await;
        }
        if let Some(resp) = self.phone(req, &facts.name, path, facts.visibility == Visibility::Public).await? {
            return Ok(resp);
        }
        self.ensure_pins(facts).await?;
        let facts = &*facts;
        let name = facts.name.as_str();
        // before its first deploy, a template that seeds after its create's
        // answer runs from the release (plane.rs `install_pending`): its
        // site is the release's, no commit of its own (`""`), whether or
        // not its repo is made yet
        let live = match facts.pin_live.as_deref() {
            Some(live) => live,
            None if self.stage()?.runs_release() => "",
            None => return Err(CellError::new(ErrorCode::NotFound, format!("{name} has no live commit yet: deploy first"))),
        };
        let public = facts.visibility == Visibility::Public;
        let headers = |ct: &str, cache: &str| -> CellResult<Headers> {
            let h = Headers::new();
            h.set("content-type", ct)?;
            h.set("cache-control", cache)?;
            h.set("x-fragment-ref", live)?;
            Ok(h)
        };
        match path {
            "__preview.svg" => {
                let svg = site::preview_svg(name);
                return Ok(Response::ok(svg)?.with_headers(headers("image/svg+xml", if public { "public, max-age=3600" } else { "private, max-age=3600" })?));
            }
            "__files" => {
                if !req.headers().get("accept")?.is_some_and(|a| a.contains("application/json")) {
                    return Ok(Response::ok(files_page(name, &self.title()?.unwrap_or_else(|| name.to_string())))?.with_headers(headers("text/html; charset=utf-8", "no-store")?));
                }
                // a path on both is the one `__file` reads (`content_pins`),
                // with its version (`commit`: `__file?path=&v=`, FIN-340)
                let mut sizes = std::collections::BTreeMap::new();
                for &which in self.content_pins()?.iter().rev() {
                    let blobs = self.pointer_sizes(which)?;
                    for r in self.tree_rows(which)?.into_iter().filter(|r| !site::is_machinery(&r.path)) {
                        let size = blobs.get(&r.path).copied().unwrap_or(r.size);
                        sizes.insert(r.path, (size, Some(r.last_commit)));
                    }
                }
                // beneath them, its blessed template's data (decision 40), no version of its own
                let release: Vec<(String, (u64, Option<String>))> = {
                    let own: std::collections::BTreeSet<&str> = sizes.keys().map(String::as_str).gathered();
                    self.release_data(&own)?.into_iter().map(|d| (d.path.to_string(), (d.size, None))).collect()
                };
                sizes.extend(release);
                let files: Vec<Value> = sizes
                    .into_iter()
                    .map(|(path, (size, commit))| match commit {
                        Some(commit) => json!({ "path": path, "size": size, "commit": commit }),
                        None => json!({ "path": path, "size": size }),
                    })
                    .collect();
                let mut answer = json!({ "type": "files", "count": files.len(), "files": files, "title": self.title()?.unwrap_or_else(|| name.to_string()) });
                // the files view's layer (FIN-372): its search, and what its manifest says
                if self.search_indexed()? {
                    answer["searchable"] = json!(true);
                }
                if let Some(f) = self.files_live()? {
                    if let Some(home) = f.home {
                        answer["home"] = json!(home);
                    }
                    if let Some(status) = f.status {
                        answer["status"] = json!(status);
                    }
                    if f.graph {
                        answer["graph"] = json!(true);
                    }
                }
                return json_response(&answer);
            }
            "__file" => {
                let p = url.query_pairs().find(|(k, _)| k == "path").map(|(_, v)| v.into_owned()).unwrap_or_default();
                if !valid_repo_path(&p) || site::is_machinery(&p) {
                    return Err(CellError::invalid("path must be a content path (not the fragment's own machinery)"));
                }
                // a version (FIN-340): the commit that last changed the file
                // names its bytes, so its URL is kept for good; an older one
                // goes on to the current (never other bytes at one URL)
                let v = url.query_pairs().find(|(k, _)| k == "v").map(|(_, v)| v.into_owned());
                if let Some(v) = &v {
                    if !site::valid_version(v) {
                        return Err(CellError::invalid("v is a file's version: the commit that last changed it (files.stat's `commit`), 40 or 64 lowercase hex characters"));
                    }
                    if let Some(resp) = self.versioned_file(req, facts, &p, v, public, head).await? {
                        return Ok(resp);
                    }
                }
                // the first of its content pins that has it (`content_pins`)
                let mut found = None;
                for &which in self.content_pins()? {
                    if let Some(row) = self.tree_row(which, &p)? {
                        found = Some((which, row));
                        break;
                    }
                }
                let (which, row) = match found {
                    Some(f) => f,
                    // beneath both, its blessed template's data (decision 40)
                    None => match self.release_file(&p)? {
                        Some(d) => return self.release_response(d, head).await,
                        None => return Err(CellError::new(ErrorCode::NotFound, format!("no file {p}"))),
                    },
                };
                if head {
                    return Ok(Response::empty()?.with_headers(headers(site::mime_for_path(&p), "no-store")?));
                }
                let range = req.headers().get("range")?;
                let mut resp = self.stream_file(facts, which, &row, range.as_deref()).await?;
                resp.headers_mut().set("cache-control", "no-store")?;
                return Ok(resp);
            }
            _ => {}
        }
        if !path.is_empty() && !valid_repo_path(path.trim_end_matches('/')) {
            return Err(CellError::new(ErrorCode::NotFound, "no such page"));
        }
        // a fragment whose page is the files view (its manifest's
        // `files.page`, FIN-372), with its Open Graph tags as a page's
        if path.is_empty() && self.files_live()?.is_some_and(|f| f.page) {
            let mut page = files_page(name, &self.title()?.unwrap_or_else(|| name.to_string()));
            if let Some(meta) = self.og()? {
                page = site::inject_og(&page, name, &meta, &format!("{}__preview.svg", self.cfg.canonical(&caller.url, name)));
            }
            let h = headers("text/html; charset=utf-8", "no-store")?;
            return Ok(if head { Response::empty()?.with_headers(h) } else { Response::from_html(page)?.with_headers(h) });
        }
        // a blessed template's fragment: its site is the platform release's (decision 40)
        let blessed_site = self.meta(MetaKey::Blessed)?;
        if let Some(installed) = &blessed_site {
            let (t, release) = installed.split_once('@').unwrap_or((installed.as_str(), ""));
            for candidate in site::site_candidates(path) {
                if let Some(file) = blessed::site_file(t, &candidate) {
                    return self.blessed_page(req, caller, facts, file, t, release).await.and_then(app_owned);
                }
            }
        }
        // and only the release's: none of its own files is a page of its
        // site (a path the release does not ship goes on as none was found,
        // to its code's routes, else a 404). Its code's name says its pages
        // are the platform's (shell.js, alerts-sw.js), and its repo holds
        // only its face and data, read at `__file` (inert): a page of its
        // own here would run as whoever opened it, written by any of its
        // editors or anyone with a write token. None, not inert, so a path
        // of the origin answers no bytes that the release did not ship.
        let mut found = None;
        if blessed_site.is_none() {
            for candidate in site::site_candidates(path) {
                if let Some(row) = self.tree_row("live", &candidate)? {
                    found = Some(row);
                    break;
                }
            }
        }
        let Some(row) = found else {
            if !path.starts_with("__") {
                let answered = self.app_fetch(req, caller, facts, path, url, link, anon).await;
                // what a browser asks of a page that names no icon of its
                // own: the fragment's icon (icon.rs), when it has one and
                // neither its live nor its app's own route answers there
                let unanswered = match &answered {
                    Ok(r) => r.status_code() == 404,
                    Err(e) => e.code == ErrorCode::NotFound,
                };
                if path == "favicon.ico" && unanswered && matches!(req.method(), Method::Get | Method::Head) {
                    if let Some(resp) = self.favicon(req, public, head).await? {
                        return Ok(resp);
                    }
                }
                return answered;
            }
            return Err(CellError::new(ErrorCode::NotFound, format!("no page {path:?}")));
        };
        let mime = site::mime_for_path(&row.path);
        // no await between the row's read and this: the same tree's paths.
        // Never a file that may be a blob's pointer: its bytes are read by
        // the pointer table, not by this tree (`kept_bytes`)
        let cache = site::cache_control(kept_bytes(row.size) && self.declared_immutable(&row.path)?, public);
        // a file of a pointer's size may be one: its bytes are a blob's
        let pointer = if crate::blobs::maybe_pointer(row.size) { self.pointer("live", &row.path)? } else { None };
        // Only a page gets Open Graph tags, so only a page reads `meta`.
        let page = pointer.is_none() && mime.starts_with("text/html") && row.size <= OG_MAX_BYTES;
        let og = if page { self.og()? } else { None };
        // an app's page carries the comment picker (docs/api.md, Comments)
        let picker = page && fragment_core::comment::takes_comments(self.kind()?);
        // Revalidation is answered here, before code.storage is asked for
        // anything: the tree row already names the bytes.
        let joined = if picker { site::COMMENTS_TAG } else { "" };
        let etag = match &og {
            Some(meta) => site::page_etag(&row.last_commit, live, &format!("{}{joined}", site::og_tag(meta.title.as_deref()))),
            None if picker => site::page_etag(&row.last_commit, live, joined),
            None => site::file_etag(&row.last_commit),
        };
        // the fragment's own file, its 304 too: a 304's headers join the
        // cached answer's, so it names the framing the answer did
        if let Some(resp) = not_modified(req, &etag, cache)? {
            return app_owned(resp);
        }
        let with_etag = |mut resp: Response| -> CellResult<Response> {
            resp.headers_mut().set("content-type", mime)?;
            resp.headers_mut().set("cache-control", cache)?;
            resp.headers_mut().set("etag", &etag)?;
            app_owned(resp)
        };
        if head {
            let size = pointer.map_or(row.size, |(_, size)| size);
            let h = headers(mime, cache)?;
            h.set("content-length", &size.to_string())?;
            return with_etag(Response::empty()?.with_headers(h));
        }
        let range = req.headers().get("range")?;
        if let Some((sha, _)) = pointer {
            return with_etag(self.stream_blob(&sha, mime, range.as_deref()).await?);
        }
        if og.is_some() || picker {
            let repo = facts.repo.as_deref().expect("a live row is a commit of a repo made");
            if let Some(bytes) = self.cs()?.read(repo, live, &row.path, OG_MAX_BYTES as usize).await? {
                let html = String::from_utf8_lossy(&bytes);
                let canonical = self.cfg.canonical(&caller.url, name);
                let mut page = match &og {
                    Some(meta) => site::inject_og(&html, name, meta, &format!("{canonical}__preview.svg")),
                    None => html.into_owned(),
                };
                if picker {
                    page = site::inject_comments(&page, &format!("{canonical}__comments.js"), &self.cfg.platform());
                }
                return with_etag(Response::from_html(page)?.with_headers(headers(mime, cache)?));
            }
        }
        with_etag(self.stream_git(facts, "live", &row.path).await?)
    }
}

/// Whether a file whose tree row is `size` bytes may be kept for good: its
/// bytes the tree's own, never a blob's (a file of `BLOB_MIN_BYTES` or
/// more, its git file a pointer). A pointer's bytes are read from the
/// pointer table: any file the size of a pointer is revalidated (FIN-391),
/// a rule made while a refresh rewrote that table path by path before it
/// moved the tree and its pin. It is now published with them, all or none
/// (plane.rs `Moved::publish`, FIN-407); whether such a file may be kept
/// for good again is a change of its own.
fn kept_bytes(size: u64) -> bool {
    !crate::blobs::maybe_pointer(size)
}

impl FragmentCell {
    /// A member's first pages, read with the same permissions as
    /// __members, __channel and __live. No await between admission and the reads.
    fn first_pages(&self, facts: &Facts, caller: &Caller, spec: &blessed::FirstPage) -> CellResult<Option<String>> {
        use fragment_proto::{limits, ChannelPage, Member, UploadLimits};
        let role = self.admit(facts, caller, false, Role::Public)?;
        let Some(principal) = caller.principal() else {
            return Ok(None);
        };
        if role < Role::Viewer {
            return Ok(None);
        }
        #[derive(serde::Serialize)]
        struct BootstrapMe<'a> {
            principal: &'a str,
            role: Role,
            platform: String,
            limits: UploadLimits,
        }
        #[derive(serde::Serialize)]
        struct Pages<'a> {
            me: BootstrapMe<'a>,
            members: Vec<Member>,
            channels: std::collections::BTreeMap<&'static str, ChannelPage>,
        }
        let mut channels = std::collections::BTreeMap::new();
        for &(channel, count) in spec.channels {
            if role < self.channel_read_role(channel)? {
                return Ok(None);
            }
            // A window cut short by bytes can split a turn. Leave it to
            // the live subscription, which pages through to the end.
            let page = self.channel_page_with_budget(channel, 0, Some(i64::MAX), count, limits::CHANNEL_PAGE_MAX_BYTES)?;
            if page.more && page.records.len() < count {
                return Ok(None);
            }
            channels.insert(channel, page);
        }
        let pages = Pages {
            me: BootstrapMe { principal, role, platform: self.cfg.platform(), limits: self.cfg.uploads },
            members: self.member_list()?.members,
            channels,
        };
        let json = serde_json::to_string(&pages).map_err(|e| CellError::host(e.to_string()))?;
        // Script data is raw text, even for JSON. A post must never end the tag.
        let safe = json.replace('<', "\\u003c");
        Ok(Some(format!(r#"<script type="application/json" id="{}">{safe}</script>"#, spec.id)))
    }

    /// A file of a blessed template's site, from the release: a page gets
    /// the fragment's own Open Graph tags, as a site's page does. A 304 and
    /// a HEAD are answered from the release's index, before any read.
    async fn blessed_page(&self, req: &Request, caller: &Caller, facts: &Facts, file: &'static File, template: &str, release: &str) -> CellResult<Response> {
        let path = file.path;
        let mime = site::mime_for_path(path);
        // the release's own files: kept for good by the platform's hash alone
        let cache = site::cache_control(site::hashed(path), facts.visibility == Visibility::Public);
        let spec = blessed::first_page(template, path).filter(|_| facts.visibility == Visibility::Members);
        let page = mime.starts_with("text/html");
        let og = if page { self.og()? } else { None };
        // an app's page carries the comment picker (docs/api.md, Comments)
        let picker = page && fragment_core::comment::takes_comments(self.kind()?);
        let joined = if picker { site::COMMENTS_TAG } else { "" };
        let live = facts.pin_live.as_deref().unwrap_or("");
        let etag = match &og {
            Some(meta) => format!("\"b-{release}-{}-{}{joined}\"", &live[..live.len().min(12)], site::og_tag(meta.title.as_deref())),
            None => format!("\"b-{release}{joined}\""),
        };
        let h = Headers::new();
        h.set("content-type", mime)?;
        h.set("x-fragment-ref", live)?;
        if spec.is_some() {
            h.set("cache-control", "no-store")?;
        } else {
            if let Some(resp) = not_modified(req, &etag, cache)? {
                return Ok(resp);
            }
            h.set("cache-control", cache)?;
            h.set("etag", &etag)?;
            if req.method() == Method::Head {
                h.set("content-length", &file.size.to_string())?;
            }
        }
        if req.method() == Method::Head {
            return Ok(Response::empty()?.with_headers(h));
        }
        let first = if let Some(spec) = spec { self.first_pages(facts, caller, &spec)? } else { None };
        if og.is_some() || first.is_some() || picker {
            let bytes = assets::read(&self.env, file).await?;
            let mut html = String::from_utf8_lossy(&bytes).into_owned();
            let canonical = self.cfg.canonical(&caller.url, &facts.name);
            if let Some(meta) = og {
                html = site::inject_og(&html, &facts.name, &meta, &format!("{canonical}__preview.svg"));
            }
            if let Some(script) = first {
                let at = html.find("</head>").expect("the release page has a head");
                html.insert_str(at, &script);
            }
            if picker {
                html = site::inject_comments(&html, &format!("{canonical}__comments.js"), &self.cfg.platform());
            }
            return Ok(Response::from_html(html)?.with_headers(h));
        }
        assets::body(&self.env, file, h).await
    }
}

/// A question to `__search`, at most: its words and filters.
const SEARCH_BODY_MAX_BYTES: usize = 16 * 1024;

/// `__files`, and the page of a fragment whose page it is: the files
/// view (`files.mjs`), which lists the fragment's content files by asking
/// `__files` for JSON, titled `title`.
fn files_page(name: &str, title: &str) -> String {
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{t}</title>
<link rel="stylesheet" href="./__files.css">
</head>
<body data-fragment="{n}" data-title="{t}">
<script type="module" src="./__files.js"></script>
</body>
</html>"#,
        n = site::html_escape(name),
        t = site::html_escape(title)
    )
}

impl FragmentCell {
    /// The pins its content files are read from (`__file`, `__files`, a
    /// version's read too), the first that has a path winning. Data an
    /// app writes lands on main, so a path not yet on live reads from
    /// there: live, then main. An agent's files (its job, its settings, its
    /// memories) are main's first: its computer's sync writes them there
    /// and never deploys (images/hermes/boot/src/sync.rs), so live keeps
    /// the job of its last deploy; so are a session archive's, whose
    /// imports write main and never deploy (templates/sessions/README.md).
    /// A fragment whose page is the files view (`files.page`: a brain, a
    /// notes vault) reads main alone, as its search and its sync do: a page
    /// edited or deleted there and not deployed is as main says, never
    /// live's older bytes, and nothing main deleted is listed (FIN-372).
    fn content_pins(&self) -> CellResult<&'static [&'static str]> {
        if self.files_live()?.is_some_and(|f| f.page) {
            return Ok(&["main"]);
        }
        Ok(match self.kind()? {
            fragment_proto::FragmentKind::Agent | fragment_proto::FragmentKind::Sessions => &["main", "live"],
            _ => &["live", "main"],
        })
    }

    /// Whether live's manifest keeps the site file at `path` (`site/…`) for
    /// good (`immutable`, site.rs `declared_immutable`): the paths stored
    /// for the commit live is at now, read with it in one statement, and
    /// asked with no await since the file's tree row was read, so of the
    /// very tree that row is of. Read only for a file that is no page, as a
    /// page never is.
    fn declared_immutable(&self, path: &str) -> CellResult<bool> {
        let Some(rest) = path.strip_prefix("site/") else { return Ok(false) };
        if site::mime_for_path(rest).starts_with("text/html") {
            return Ok(false);
        }
        let [declared, live] = self.metas([MetaKey::ImmutableLive, MetaKey::PinLive])?;
        Ok(site::declared_immutable(declared.as_deref(), live.as_deref().unwrap_or(""), rest))
    }

    /// What live's manifest says of the files view (`files`), if anything.
    fn files_live(&self) -> CellResult<Option<fragment_core::manifest::FilesDecl>> {
        self.meta(MetaKey::FilesLive)?
            .map(|text| crate::json_text(&text).map_err(|e| CellError::host(format!("the stored files do not decode: {e}"))))
            .transpose()
    }

    /// The Open Graph tags its pages carry (`site::inject_og`), when its
    /// live manifest has a `meta` or its face a title: that `meta`, titled
    /// as its face is (a rename moves no commit: `site::og_tag` names it in
    /// a page's tag).
    fn og(&self) -> CellResult<Option<fragment_core::manifest::Meta>> {
        let stored = self.meta(MetaKey::MetaLive)?;
        let mut meta: fragment_core::manifest::Meta = match &stored {
            Some(text) => crate::json_text(text).map_err(|e| CellError::host(format!("the stored meta does not decode: {e}")))?,
            None => Default::default(),
        };
        meta.title = self.title()?;
        Ok((stored.is_some() || meta.title.is_some()).then_some(meta))
    }
}
