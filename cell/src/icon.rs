//! A fragment's icon (fragment_core::icon, its pure part; docs/api.md,
//! Icons): made from drawings its editors pick among, or uploaded, kept
//! as one of the fragment's blobs (named in its meta, which the blob
//! collection keeps), served to its viewers, and shown in its members'
//! lists as its picture. One with none of its own shows the icon of the
//! blessed template it runs, when that carries one (a brain's), read from
//! the release. An agent fragment's picture is its avatar (crate::plane),
//! never an icon.
//!
//! A making runs in the request that asks for it: a subject, then
//! `icon::CANDIDATES` drawings at once, each cut out, examined, fitted and
//! checked (a minute at most, the drawings' wait). Each vendor call that
//! answers is charged to the fragment's owner as it answers, one meter
//! row each, named by its making (`icon::meter_ref`, `icon::operation`):
//! a making that fails halfway has paid for what it bought. Nothing of a
//! making is kept but what it answers: the asker keeps one by sending its
//! bytes back (`PUT`). Keeping and removing one are writes, refused while
//! the owner's fragments are read-only (`writable`).

use base64::Engine;
use fragment_core::icon::{self, Flaw, Refusal};
use fragment_core::ledger::Spend;
use fragment_core::price::Usage;
use fragment_core::{blob, decide, face, permit, phone};
use fragment_proto::{ErrorCode, FragmentKind, IdentityKind, Role};
use fragment_templates::File;
use serde_json::{json, Value};
use worker::*;

use crate::error::{CellError, CellResult};
use crate::fragment::{Caller, FragmentCell, MetaKey};
use crate::js;
use crate::ledger::MaySpend;

/// An icon is fetched again at most this often: its address names its
/// bytes (`icon::icon_path`), so a new one is a new address.
const ICON_CACHE: &str = "private, max-age=86400";

fn refused(r: Refusal) -> CellError {
    let code = match r {
        Refusal::Busy => ErrorCode::RateLimited,
        Refusal::Hint | Refusal::NotAnImage | Refusal::Agent => ErrorCode::InvalidRequest,
    };
    CellError::new(code, r.message())
}

/// Whether the caller spends here as the fragment's owner: they, or an
/// agent of theirs asked by no one else (FIN-720). Anyone else's making is
/// held to the fragment's cap, as a job's AI step is (ai.rs `paying`;
/// docs/ledger.md, Caps).
fn spends_as_owner(caller: &Caller, owner: &str) -> bool {
    let theirs = caller.signed.as_ref().is_none_or(|s| s.other_asker().is_none());
    let is_owner = |who: Option<&str>| who.is_some_and(|w| permit::owner_is(w, owner));
    theirs && (is_owner(caller.principal()) || (caller.kind() == Some(IdentityKind::Agent) && is_owner(caller.owner())))
}

/// A making's or an upload's own name in its meter rows: when it started
/// and four random bytes, so two in one millisecond are two.
fn operation(started_ms: i64) -> String {
    icon::operation(started_ms, js::random_bytes::<4>())
}

/// The icon a fragment shows: its own, one of its blobs, or its blessed
/// template's (blessed.rs `icon`), a file of the release.
enum Shown {
    Own(String),
    Release(&'static File),
}

impl Shown {
    fn sha(&self) -> &str {
        match self {
            Shown::Own(sha) => sha,
            Shown::Release(f) => f.sha256,
        }
    }
}

impl FragmentCell {
    /// The icon's SHA-256, when it has one.
    fn icon_sha(&self) -> CellResult<Option<String>> {
        self.meta(MetaKey::Icon)
    }

    /// The icon it shows: its own, else its template's.
    fn icon_now(&self) -> CellResult<Option<Shown>> {
        match self.icon_sha()? {
            Some(sha) => Ok(Some(Shown::Own(sha))),
            None => Ok(self.release_icon()?.map(Shown::Release)),
        }
    }

    /// The bytes of the icon it shows, streamed (never held whole), tagged
    /// by its SHA-256 as a blob's are.
    async fn icon_body(&self, shown: &Shown) -> CellResult<Response> {
        match shown {
            Shown::Own(sha) => self.stream_blob(sha, icon::MEDIA_TYPE, None).await,
            Shown::Release(f) => {
                let headers = Headers::new();
                headers.set("content-type", icon::MEDIA_TYPE)?;
                headers.set("etag", &format!("\"{}\"", f.sha256))?;
                crate::assets::body(&self.env, f, headers).await
            }
        }
    }

    /// Where its lists show its icon, when it has one and is no agent.
    pub(crate) fn icon_shown(&self, kind: FragmentKind) -> CellResult<Option<String>> {
        if kind == FragmentKind::Agent {
            return Ok(None);
        }
        let Some(shown) = self.icon_now()? else { return Ok(None) };
        Ok(Some(icon::icon_path(&self.name()?, shown.sha())))
    }

    /// Its kind and title as its lists show them now (`MetaKey::Face`):
    /// an app's, untitled, before its first install.
    fn shown_as(&self) -> CellResult<(FragmentKind, Option<String>)> {
        let face: Value = self.meta(MetaKey::Face)?.and_then(|f| crate::json_text(&f).ok()).unwrap_or(Value::Null);
        let kind = face["kind"].as_str().and_then(FragmentKind::parse).unwrap_or_default();
        Ok((kind, face["title"].as_str().map(str::to_string)))
    }

    /// Its lists show its icon as it is now, sent in this request (a
    /// row that fails waits for the alarm, as any index change's).
    async fn show_icon(&self) -> CellResult<()> {
        let (kind, title) = self.shown_as()?;
        // an icon is never an agent's (`icon_taker`), and a role is an agent's alone
        self.face_is(kind, title.as_deref(), None, self.icon_shown(kind)?.as_deref())?;
        self.flush_index().await;
        Ok(())
    }

    /// Refuses an agent fragment: its picture is its avatar.
    fn icon_taker(&self) -> CellResult<()> {
        match self.shown_as()?.0 {
            FragmentKind::Agent => Err(refused(Refusal::Agent)),
            _ => Ok(()),
        }
    }

    /// One meter row of a making (`op`, `operation`), on the owner's
    /// ledger; a row not kept is said and the making goes on (it was
    /// bought either way).
    fn icon_charge(&self, owner: &str, key: &str, op: &str, call: &str, usage: Usage) {
        let reference = icon::meter_ref(key, op, call);
        if let Err(e) = self.outbox_for(owner, &reference, usage, js::now_ms()) {
            console_error!("{}", json!({ "event": "ledger.unknown-usage", "ref": reference, "error": e.code }));
        }
    }

    /// `POST /api/f/{name}/icon/make` (editors and up), `{hint?}`: a
    /// subject and up to `icon::CANDIDATES` icons of it, best first, each
    /// a `SIZE` PNG as base64, and how many drawings each flaw cost.
    pub(crate) async fn icon_make(&self, caller: &Caller, body: Value) -> CellResult<Response> {
        self.require(caller, false, Role::Editor)?;
        let hint = icon::hint(&body).map_err(refused)?;
        self.icon_taker()?;
        let owner = self.must(MetaKey::Owner)?;
        // asked as a job's AI step is: a guest's fragment makes none, nor
        // one at its cap for anyone but its owner and their agents
        let by_owner = spends_as_owner(caller, &owner);
        let fragment = if by_owner { None } else { Some(self.name()?) };
        crate::ledger::may(&self.env, &owner, &MaySpend { spend: Spend::AiStep, fragment, by_owner }).await?;
        // admitted against the hour's starts as they are once the ledger
        // has answered: read, counted and kept with no wait between, so
        // makings asked at once each count the others'
        let now = js::now_ms();
        let started: Vec<i64> = self.meta(MetaKey::IconMakings)?.and_then(|s| crate::json_text(&s).ok()).unwrap_or_default();
        let within = icon::admit(&started, now).map_err(refused)?;
        self.set_meta(MetaKey::IconMakings, &serde_json::to_string(&within).expect("starts serialize"))?;
        let (key, op) = (self.meter_key()?, operation(now));
        let subject = self.icon_subject(&owner, &key, &op, hint.as_deref()).await?;
        let seeds: Vec<u32> = (0..icon::CANDIDATES).map(|_| u32::from_le_bytes(js::random_bytes::<4>())).collect();
        let drawn = futures_util::future::join_all(seeds.iter().enumerate().map(|(n, seed)| self.icon_candidate(&owner, &key, &op, n, &subject, *seed))).await;
        let (mut candidates, mut flaws) = (Vec::new(), serde_json::Map::new());
        for d in drawn {
            match d {
                Ok(c) => candidates.push(c),
                Err(flaw) => {
                    let n = flaws.get(flaw.name()).and_then(Value::as_u64).unwrap_or(0);
                    flaws.insert(flaw.name().to_string(), json!(n + 1));
                }
            }
        }
        candidates.sort_by(|a, b| b.1.total_cmp(&a.1));
        self.event("icon.made", &format!("{} icon(s) of {subject:?}", candidates.len()), json!({ "subject": subject, "offered": candidates.len(), "flaws": flaws }));
        let b64 = base64::engine::general_purpose::STANDARD;
        let candidates: Vec<Value> = candidates.into_iter().map(|(png, score)| json!({ "png": b64.encode(png), "score": score })).collect();
        Ok(Response::from_json(&json!({ "subject": subject, "candidates": candidates, "flaws": flaws }))?)
    }

    /// The making's subject: its model's (the object a hint names, when one
    /// does: `icon::HINTED_SYSTEM`), or, when it named none, the hint or
    /// the title (the checks then judge what was drawn of it).
    async fn icon_subject(&self, owner: &str, key: &str, op: &str, hint: Option<&str>) -> CellResult<String> {
        let meta: Value = self.meta(MetaKey::MetaLive)?.and_then(|m| crate::json_text(&m).ok()).unwrap_or(Value::Null);
        let name = self.name()?;
        let label = fragment_proto::split_fragment_name(&name).map_or(name.as_str(), |(label, _)| label).to_string();
        let title = self.shown_as()?.1.or(meta["title"].as_str().map(str::to_string)).unwrap_or(label);
        let input = icon::subject_input(&title, meta["description"].as_str(), hint);
        let named = match crate::models::run(&self.env, icon::SUBJECT_MODEL, &input, owner, None).await {
            Ok((200, bytes, _)) => {
                let answer: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                if let Some(usage) = fragment_core::models::usage_of(icon::SUBJECT_MODEL, &answer["usage"]) {
                    self.icon_charge(owner, key, op, "subject", usage);
                }
                icon::subject_of(&answer)
            }
            // its status, never the model's words, which may echo the title
            Ok((status, _, _)) => {
                console_error!("{}", json!({ "event": "icon.subject-failed", "status": status }));
                None
            }
            Err(e) => {
                console_error!("{}", json!({ "event": "icon.subject-failed", "error": e.code }));
                None
            }
        };
        Ok(named.or(hint.map(str::to_string)).unwrap_or(title))
    }

    /// One candidate (`n` of the making): drawn, cut out, examined, fitted,
    /// flattened and checked; its PNG and score, or its flaw.
    async fn icon_candidate(&self, owner: &str, key: &str, op: &str, n: usize, subject: &str, seed: u32) -> Result<(Vec<u8>, f64), Flaw> {
        // a reason chosen here, never a model's or an error's words (FIN-1108)
        let failed = |step: &str, why: &str| {
            console_error!("{}", json!({ "event": "icon.step-failed", "step": step, "n": n, "why": why }));
            Flaw::Failed
        };
        let (status, bytes, neurons) = crate::models::run_form(&self.env, icon::IMAGE_MODEL, &icon::image_input(subject, seed), owner).await.map_err(|e| failed("draw", &format!("{:?}", e.code)))?;
        if status != 200 {
            return Err(failed("draw", &format!("status {status}")));
        }
        self.icon_charge(owner, key, op, &format!("draw-{n}"), icon::neurons(neurons.as_deref()));
        let answer: Value = serde_json::from_slice(&bytes).map_err(|_| failed("draw", "not JSON"))?;
        drop(bytes);
        let drawing = answer["image"].as_str().and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok()).ok_or_else(|| failed("draw", "no image in its answer"))?;
        let images = |steps: Vec<Value>, format: &'static str, call: String, from: Vec<u8>| async move {
            let out = js::images(self.env.as_ref(), &from, &steps, format).await.map_err(|e| failed(&call, &format!("{:?}", e.code)))?;
            self.icon_charge(owner, key, op, &call, Usage::Images { count: 1 });
            Ok::<Vec<u8>, Flaw>(out)
        };
        let cut = images(vec![json!({ "segment": "foreground" })], "image/png", format!("cut-{n}"), drawing).await?;
        let (width, height, alpha) = icon::alpha_of(&cut)?;
        let shape = icon::examine(width, height, &alpha)?;
        drop(alpha);
        let png = images(icon::fit(Some(icon::crop(&shape))), "image/png", format!("fit-{n}"), cut).await?;
        if png.len() > icon::ICON_MAX_BYTES {
            return Err(failed("fit", &format!("{} bytes", png.len())));
        }
        let flat = images(vec![json!({ "background": icon::BACKDROP })], "image/jpeg", format!("flat-{n}"), png.clone()).await?;
        let url = format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(&flat));
        let call = decide::bound(&icon::check(subject, &url), decide::Asker::Agent).expect("an icon's check is a decision (icon's tests)");
        let input = call.input(vec![]);
        drop((flat, url));
        let (status, bytes, _) = crate::models::run(&self.env, call.model.id(), &input, owner, None).await.map_err(|e| failed("check", &format!("{:?}", e.code)))?;
        if status != 200 {
            return Err(failed("check", &format!("status {status}")));
        }
        let response: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if let Some(usage) = call.usage(&response) {
            self.icon_charge(owner, key, op, &format!("check-{n}"), usage);
        }
        let answer = call.answer(&response).map_err(|_| failed("check", "its answer unread"))?;
        Ok((png, icon::judged(&answer)?))
    }

    /// `PUT /api/f/{name}/icon` (editors and up): the image its body is
    /// becomes the icon. A `SIZE` PNG within `ICON_MAX_BYTES` (a making's
    /// candidate) is kept as it is; any other image is fitted inside
    /// `SIZE` by Images, its padding transparent. A write: refused while
    /// the owner's fragments are read-only, before anything is fitted.
    pub(crate) async fn icon_put(&self, caller: &Caller, req: &mut Request) -> CellResult<Response> {
        self.require(caller, false, Role::Editor)?;
        self.icon_taker()?;
        let owner = self.must(MetaKey::Owner)?;
        self.writable().await?;
        let bytes = crate::read_body(req, icon::UPLOAD_MAX_BYTES).await?;
        face::picture_type(&bytes).ok_or_else(|| refused(Refusal::NotAnImage))?;
        let whole = bytes.len() <= icon::ICON_MAX_BYTES && matches!(icon::alpha_of(&bytes), Ok((w, h, _)) if w == icon::SIZE && h == icon::SIZE);
        let png = if whole {
            bytes
        } else {
            let fitted = js::images(self.env.as_ref(), &bytes, &icon::fit(None), icon::MEDIA_TYPE).await.map_err(|e| CellError::invalid(format!("the image could not be read: {}", e.message)))?;
            self.icon_charge(&owner, &self.meter_key()?, &operation(js::now_ms()), "upload", Usage::Images { count: 1 });
            fitted
        };
        if png.len() > icon::ICON_MAX_BYTES {
            return Err(CellError::too_large("an icon, fitted,", png.len(), icon::ICON_MAX_BYTES));
        }
        let (sha, size) = (blob::sha256_hex(&png), png.len());
        self.put_blob_typed(&sha, png, Some(icon::MEDIA_TYPE)).await?;
        self.set_meta(MetaKey::Icon, &sha)?;
        self.show_icon().await?;
        self.event("icon.set", &format!("a new icon ({size} bytes)"), json!({ "sha256": sha, "fitted": !whole }));
        let path = icon::icon_path(&self.name()?, &sha);
        Ok(Response::from_json(&json!({ "icon": path, "sha256": sha, "size": size }))?)
    }

    /// `DELETE /api/f/{name}/icon` (editors and up): no icon of its own;
    /// its lists show its template's again, or the shell's own. Its blob
    /// goes with the collection. A write: refused while the owner's
    /// fragments are read-only. Answers the icon it shows now.
    pub(crate) async fn icon_delete(&self, caller: &Caller) -> CellResult<Response> {
        self.require(caller, false, Role::Editor)?;
        self.writable().await?;
        if self.icon_sha()?.is_some() {
            self.del_meta(MetaKey::Icon)?;
            self.show_icon().await?;
            self.event("icon.removed", "the icon was removed", json!({}));
        }
        Ok(Response::from_json(&json!({ "icon": self.icon_shown(self.shown_as()?.0)? }))?)
    }

    /// `favicon.ico` on the fragment's own origin, which a browser asks of
    /// a page that names no icon (serve.rs, once neither its live has such
    /// a file nor its app's own route answers there), to whoever may open
    /// its pages: the icon's PNG (browsers read one there), revalidated
    /// each time so a new icon shows, its headers alone for `head`; `None`
    /// when it has none.
    pub(crate) async fn favicon(&self, req: &Request, public: bool, head: bool) -> CellResult<Option<Response>> {
        let Some(shown) = self.icon_now()? else { return Ok(None) };
        let cache = if public { "public, no-cache" } else { "private, no-cache" };
        let etag = format!("\"{}\"", shown.sha());
        if let Some(resp) = crate::serve::not_modified(req, &etag, cache)? {
            return Ok(Some(resp));
        }
        let mut resp = if head { Response::empty()? } else { self.icon_body(&shown).await? };
        let h = resp.headers_mut();
        h.set("content-type", icon::MEDIA_TYPE)?;
        h.set("etag", &etag)?;
        h.set("cache-control", cache)?;
        h.set("x-content-type-options", "nosniff")?;
        Ok(Some(resp))
    }

    /// What a phone adds the fragment to its home screen by (phone.rs, a
    /// prototype): the page it is added from, its manifest, and its icon,
    /// to whoever may open its pages. `None` for any other path.
    pub(crate) async fn phone(&self, req: &Request, name: &str, path: &str, public: bool) -> CellResult<Option<Response>> {
        let px = phone::icon_px(path);
        if !matches!(path, "__add" | "__app.webmanifest") && px.is_none() {
            return Ok(None);
        }
        let shown = self.icon_now()?;
        let title = self.title()?;
        let title = face::agent_name(title.as_deref(), name);
        let label = fragment_proto::split_fragment_name(name).map_or(name, |(label, _)| label);
        let version = shown.as_ref().map_or("0", |s| &s.sha()[..12]);
        let cache = match (path, public) {
            ("__add", _) => "no-store",
            (_, true) if px.is_some() => "public, no-cache",
            _ => "private, no-cache",
        };
        // an icon's tag names all it is drawn from: the icon, its size, and
        // the release that draws it (the glyph's colour is its label's, which
        // never changes). Asked again each time, so who may see it is too
        let etag = px.map(|px| format!("\"{version}-{px}-{}\"", self.cfg.deploy_id));
        if let Some(etag) = &etag {
            if let Some(resp) = crate::serve::not_modified(req, etag, cache)? {
                return Ok(Some(resp));
            }
        }
        let head = req.method() == Method::Head;
        // an icon is made each time its bytes are asked for
        let made = async |px: u32| -> CellResult<Vec<u8>> {
            let own = match &shown {
                Some(s) => Some(self.icon_body(s).await?.bytes().await?),
                None => None,
            };
            Ok(phone::icon_png(own.as_deref(), label, px))
        };
        let (mime, body) = match (path, px) {
            (_, Some(px)) => (icon::MEDIA_TYPE, if head { vec![] } else { made(px).await? }),
            ("__add", _) => {
                let icon = if head { vec![] } else { made(phone::APPLE_PX).await? };
                let icon = base64::engine::general_purpose::STANDARD.encode(icon);
                ("text/html; charset=utf-8", phone::page(name, title, &icon).into_bytes())
            }
            _ => ("application/manifest+json", phone::manifest(title, version).to_string().into_bytes()),
        };
        let mut resp = if head { Response::empty()? } else { Response::from_bytes(body)? };
        let h = resp.headers_mut();
        if let Some(etag) = &etag {
            h.set("etag", etag)?;
        }
        h.set("content-type", mime)?;
        h.set("cache-control", cache)?;
        h.set("x-content-type-options", "nosniff")?;
        Ok(Some(resp))
    }

    /// `GET /api/f/{name}/icon` (viewers and up): the icon's PNG, tagged by
    /// its SHA-256, or 404 when it has none. A versioned read whose version
    /// is no longer current is 404 too, never the current icon's bytes.
    pub(crate) async fn icon_get(&self, caller: &Caller, req: &Request) -> CellResult<Response> {
        self.require(caller, false, Role::Viewer)?;
        let Some(shown) = self.icon_now()? else {
            return Err(CellError::new(ErrorCode::NotFound, "no icon: make or upload one"));
        };
        let sha = shown.sha();
        if !caller.url.query_pairs().filter(|(k, _)| k == "v").all(|(_, v)| v.as_ref() == &sha[..12]) {
            let mut resp = CellError::new(ErrorCode::NotFound, "no icon at that version").response()?;
            resp.headers_mut().set("cache-control", "no-store")?;
            return Ok(resp);
        }
        let etag = format!("\"{sha}\"");
        if let Some(resp) = crate::serve::not_modified(req, &etag, ICON_CACHE)? {
            return Ok(resp);
        }
        let mut resp = self.icon_body(&shown).await?;
        let h = resp.headers_mut();
        h.set("cache-control", ICON_CACHE)?;
        h.set("x-content-type-options", "nosniff")?;
        Ok(resp)
    }
}
