//! Pure-Rust CDP browser driver over Cloudflare Browser Rendering (`env.BROWSER`)
//! for `FiniteAgent`'s `browser.*` codemode SDK (`read`, `open`, `snapshot`,
//! `click`, `type`, `close`).
//!
//! Mirrors `cell/src/card.rs` (`POST/GET/DELETE /v1/devtools/browser`), using
//! `Accessibility.getFullAXTree`, `DOM.getBoxModel`, `DOM.focus`,
//! `Input.dispatchMouseEvent`, and `Input.insertText` — zero `Runtime.evaluate`
//! and zero third-party browser dependencies.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

use fragment_core::egress;
use futures_util::future::{select, Either};
use futures_util::StreamExt;
use serde_json::{json, Value};
use worker::*;

use crate::error::{CellError, CellResult};
use crate::js;

const BROWSER_HOST: &str = "https://browser.binding";
const KEEP_ALIVE_MS: u64 = 60_000;
const DEFAULT_TIMEOUT_MS: u64 = 20_000;
const SETTLE_MS: u64 = 350;
const CDP_MESSAGES_MAX: usize = 8_000;
const MAX_SESSIONS: usize = 4;
const MAX_TEXT_CHARS: usize = 16_000;
const MAX_ELEMENTS: usize = 120;

#[derive(Default)]
pub(crate) struct BrowserSessions {
    sessions: RefCell<HashMap<String, SessionState>>,
}

struct SessionState {
    target_id: String,
    refs: HashMap<String, i64>,
}

impl BrowserSessions {
    pub(crate) async fn handle(&self, env: &Env, method: &str, args: &[Value]) -> CellResult<Value> {
        match method {
            "read" => {
                let url = args.first().and_then(Value::as_str).ok_or_else(|| CellError::invalid("browser.read(url) requires a url"))?;
                check_browser_url(env, url)?;
                let timeout_ms = args.get(1).and_then(|o| o["timeoutMs"].as_u64()).unwrap_or(DEFAULT_TIMEOUT_MS).min(45_000);
                let deadline = js::now_ms() + timeout_ms as i64;
                let session_id = acquire(env).await?;
                let res = async {
                    let ws = connect_socket(env, &session_id).await?;
                    let events = ws.events()?;
                    let mut cdp = Cdp::new(&ws, events);
                    let _target_id = open_url(&mut cdp, url, deadline).await?;
                    let (snap, _) = capture_snapshot(&mut cdp, &session_id, deadline).await?;
                    drop(cdp);
                    let _ = ws.close(Some(1000), Some("done"));
                    let links: Vec<Value> = snap["elements"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|el| el["role"].as_str() == Some("link"))
                        .take(40)
                        .map(|el| json!({ "text": el["name"], "href": el["href"] }))
                        .collect();
                    Ok::<Value, CellError>(json!({
                        "url": snap["url"],
                        "title": snap["title"],
                        "text": snap["text"],
                        "links": links,
                    }))
                }
                .await;
                let _ = release(env, &session_id).await;
                res
            }
            "open" => {
                let url = args.first().and_then(Value::as_str).ok_or_else(|| CellError::invalid("browser.open(url) requires a url"))?;
                check_browser_url(env, url)?;
                if self.sessions.borrow().len() >= MAX_SESSIONS {
                    return Err(CellError::invalid(format!("at most {MAX_SESSIONS} concurrent browser sessions may be open; call page.close() first")));
                }
                let timeout_ms = args.get(1).and_then(|o| o["timeoutMs"].as_u64()).unwrap_or(DEFAULT_TIMEOUT_MS).min(45_000);
                let deadline = js::now_ms() + timeout_ms as i64;
                let session_id = acquire(env).await?;
                let res = async {
                    let ws = connect_socket(env, &session_id).await?;
                    let events = ws.events()?;
                    let mut cdp = Cdp::new(&ws, events);
                    let target_id = open_url(&mut cdp, url, deadline).await?;
                    let (snap, refs) = capture_snapshot(&mut cdp, &session_id, deadline).await?;
                    drop(cdp);
                    let _ = ws.close(Some(1000), Some("done"));
                    Ok::<(String, Value, HashMap<String, i64>), CellError>((target_id, snap, refs))
                }
                .await;
                match res {
                    Ok((target_id, snap, refs)) => {
                        self.sessions.borrow_mut().insert(session_id, SessionState { target_id, refs });
                        Ok(snap)
                    }
                    Err(e) => {
                        let _ = release(env, &session_id).await;
                        Err(e)
                    }
                }
            }
            "snapshot" => {
                let sid = args.first().and_then(Value::as_str).ok_or_else(|| CellError::invalid("browser.snapshot(sessionId) requires sessionId"))?;
                let target_id = self.target_of(sid)?;
                let deadline = js::now_ms() + DEFAULT_TIMEOUT_MS as i64;
                let ws = connect_socket(env, sid).await?;
                let events = ws.events()?;
                let mut cdp = Cdp::new(&ws, events);
                attach_target(&mut cdp, &target_id, deadline).await?;
                let (snap, refs) = capture_snapshot(&mut cdp, sid, deadline).await?;
                drop(cdp);
                let _ = ws.close(Some(1000), Some("done"));
                if let Some(st) = self.sessions.borrow_mut().get_mut(sid) {
                    st.refs = refs;
                }
                Ok(snap)
            }
            "click" => {
                let sid = args.first().and_then(Value::as_str).ok_or_else(|| CellError::invalid("browser.click(sessionId, refOrSelector) requires sessionId"))?;
                let target_ref = args.get(1).and_then(Value::as_str).ok_or_else(|| CellError::invalid("browser.click requires refOrSelector"))?;
                let (target_id, backend_id) = self.lookup_ref(sid, target_ref)?;
                let deadline = js::now_ms() + DEFAULT_TIMEOUT_MS as i64;
                let ws = connect_socket(env, sid).await?;
                let events = ws.events()?;
                let mut cdp = Cdp::new(&ws, events);
                attach_target(&mut cdp, &target_id, deadline).await?;
                let (x, y) = resolve_center(&mut cdp, backend_id, target_ref, deadline).await?;
                click_at(&mut cdp, x, y, deadline).await?;
                Delay::from(Duration::from_millis(SETTLE_MS)).await;
                let (snap, refs) = capture_snapshot(&mut cdp, sid, deadline).await?;
                drop(cdp);
                let _ = ws.close(Some(1000), Some("done"));
                if let Some(st) = self.sessions.borrow_mut().get_mut(sid) {
                    st.refs = refs;
                }
                Ok(json!({ "clicked": { "target": target_ref, "x": x, "y": y }, "snapshot": snap }))
            }
            "type" => {
                let sid = args.first().and_then(Value::as_str).ok_or_else(|| CellError::invalid("browser.type(sessionId, refOrSelector, text) requires sessionId"))?;
                let target_ref = args.get(1).and_then(Value::as_str).ok_or_else(|| CellError::invalid("browser.type requires refOrSelector"))?;
                let text = args.get(2).and_then(Value::as_str).ok_or_else(|| CellError::invalid("browser.type requires text"))?;
                let submit = args.get(3).and_then(|o| o["submit"].as_bool()).unwrap_or(false);
                let (target_id, backend_id) = self.lookup_ref(sid, target_ref)?;
                let deadline = js::now_ms() + DEFAULT_TIMEOUT_MS as i64;
                let ws = connect_socket(env, sid).await?;
                let events = ws.events()?;
                let mut cdp = Cdp::new(&ws, events);
                attach_target(&mut cdp, &target_id, deadline).await?;
                let (x, y) = resolve_center(&mut cdp, backend_id, target_ref, deadline).await?;
                click_at(&mut cdp, x, y, deadline).await?;
                if let Some(bid) = backend_id {
                    let _ = cdp.call("DOM.focus", json!({ "backendNodeId": bid }), deadline).await;
                }
                cdp.call("Input.insertText", json!({ "text": text }), deadline).await?;
                if submit {
                    let _ = cdp.call("Input.dispatchKeyEvent", json!({ "type": "keyDown", "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13 }), deadline).await;
                    let _ = cdp.call("Input.dispatchKeyEvent", json!({ "type": "keyUp", "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13 }), deadline).await;
                }
                Delay::from(Duration::from_millis(SETTLE_MS)).await;
                let (snap, refs) = capture_snapshot(&mut cdp, sid, deadline).await?;
                drop(cdp);
                let _ = ws.close(Some(1000), Some("done"));
                if let Some(st) = self.sessions.borrow_mut().get_mut(sid) {
                    st.refs = refs;
                }
                Ok(json!({ "typed": { "target": target_ref, "chars": text.len(), "submit": submit }, "snapshot": snap }))
            }
            "close" => {
                let sid = args.first().and_then(Value::as_str).ok_or_else(|| CellError::invalid("browser.close(sessionId) requires sessionId"))?;
                self.sessions.borrow_mut().remove(sid);
                let closed = release(env, sid).await;
                Ok(json!({ "closed": closed }))
            }
            other => Err(CellError::invalid(format!("unknown browser.{other}"))),
        }
    }

    fn target_of(&self, sid: &str) -> CellResult<String> {
        self.sessions
            .borrow()
            .get(sid)
            .map(|s| s.target_id.clone())
            .ok_or_else(|| CellError::invalid(format!("unknown or closed browser session {sid}")))
    }

    fn lookup_ref(&self, sid: &str, ref_or_sel: &str) -> CellResult<(String, Option<i64>)> {
        let map = self.sessions.borrow();
        let st = map.get(sid).ok_or_else(|| CellError::invalid(format!("unknown or closed browser session {sid}")))?;
        Ok((st.target_id.clone(), st.refs.get(ref_or_sel).copied()))
    }
}

fn check_browser_url(env: &Env, url: &str) -> CellResult<()> {
    let local = env.var("FRAGMENT_EGRESS_LOCAL").ok().is_some_and(|v| v.to_string() == "allow");
    let platform = env.var("FRAGMENT_PLATFORM_URL").ok().map(|v| v.to_string()).unwrap_or_default();
    let platform_host = url::Url::parse(&platform).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    let suffix = env.var("FRAGMENT_HOST_SUFFIX").ok().map(|v| v.to_string()).unwrap_or_default();
    let allow_raw = env.var("FRAGMENT_EGRESS_ALLOW").ok().map(|v| v.to_string());
    let allow = match allow_raw.as_deref() {
        Some(s) if !s.trim().is_empty() => {
            let list: Vec<&str> = s.split(',').map(str::trim).filter(|p| !p.is_empty()).collect();
            egress::Allow::parse(&list, &platform_host, &suffix).unwrap_or_default()
        }
        _ => egress::Allow::default(),
    };
    egress::check(url, local, &allow)
        .map(|_| ())
        .map_err(|e| CellError::invalid(format!("browser url refused: {e}")))
}

async fn acquire(env: &Env) -> CellResult<String> {
    let mut init = RequestInit::new();
    init.with_method(Method::Post);
    let url = format!("{BROWSER_HOST}/v1/devtools/browser?keep_alive={KEEP_ALIVE_MS}");
    let req = Request::new_with_init(&url, &init)?;
    let mut resp = js::browser_fetch(env.as_ref(), req).await?;
    let status = resp.status_code();
    let text = resp.text().await.unwrap_or_default();
    if status != 200 {
        return Err(CellError::host(format!("Browser Rendering answered {status} acquiring session")));
    }
    let id = crate::json_text::<Value>(&text)
        .ok()
        .and_then(|v| v["sessionId"].as_str().map(str::to_string))
        .unwrap_or_default();
    if id.is_empty() {
        return Err(CellError::host("Browser Rendering returned no sessionId"));
    }
    Ok(id)
}

async fn release(env: &Env, session: &str) -> bool {
    let mut init = RequestInit::new();
    init.with_method(Method::Delete);
    let Ok(req) = Request::new_with_init(&format!("{BROWSER_HOST}/v1/devtools/browser/{session}"), &init) else {
        return false;
    };
    match js::browser_fetch(env.as_ref(), req).await {
        Ok(resp) => (200..300).contains(&resp.status_code()),
        Err(_) => false,
    }
}

async fn connect_socket(env: &Env, session: &str) -> CellResult<WebSocket> {
    let headers = Headers::new();
    headers.set("upgrade", "websocket")?;
    let mut init = RequestInit::new();
    init.with_headers(headers);
    let req = Request::new_with_init(&format!("{BROWSER_HOST}/v1/devtools/browser/{session}"), &init)?;
    let resp = js::browser_fetch(env.as_ref(), req).await?;
    let status = resp.status_code();
    let ws = resp
        .websocket()
        .ok_or_else(|| CellError::host(format!("Browser Rendering answered {status}, not a CDP WebSocket")))?;
    ws.accept()?;
    Ok(ws)
}

struct Cdp<'ws> {
    ws: &'ws WebSocket,
    events: EventStream<'ws>,
    next_id: u64,
    target_session: Option<String>,
    loaded: bool,
}

impl<'ws> Cdp<'ws> {
    fn new(ws: &'ws WebSocket, events: EventStream<'ws>) -> Self {
        Self {
            ws,
            events,
            next_id: 0,
            target_session: None,
            loaded: false,
        }
    }

    async fn recv(&mut self, until: i64) -> CellResult<Option<Value>> {
        let left = until - js::now_ms();
        if left <= 0 {
            return Ok(None);
        }
        let timer = Delay::from(Duration::from_millis(left as u64));
        let next = self.events.next();
        futures_util::pin_mut!(timer);
        match select(next, timer).await {
            Either::Left((Some(Ok(WebsocketEvent::Message(m))), _)) => {
                let text = m.text().or_else(|| m.bytes().map(|b| String::from_utf8_lossy(&b).into_owned())).unwrap_or_default();
                let v: Value = crate::json_text(&text).map_err(|_| CellError::host("CDP returned non-JSON message"))?;
                if self.target_session.is_some() && v["sessionId"].as_str() == self.target_session.as_deref() && v["method"] == "Page.loadEventFired" {
                    self.loaded = true;
                }
                Ok(Some(v))
            }
            Either::Left((Some(Ok(WebsocketEvent::Close(c))), _)) => Err(CellError::host(format!("CDP socket closed ({})", c.code()))),
            Either::Left((Some(Err(e)), _)) => Err(CellError::host(format!("CDP socket error: {e}"))),
            Either::Left((None, _)) => Err(CellError::host("CDP socket ended")),
            Either::Right(_) => Ok(None),
        }
    }

    async fn call(&mut self, method: &str, params: Value, until: i64) -> CellResult<Value> {
        self.next_id += 1;
        let id = self.next_id;
        let mut msg = json!({ "id": id, "method": method, "params": params });
        if let Some(s) = &self.target_session {
            msg["sessionId"] = json!(s);
        }
        self.ws.send_with_str(msg.to_string()).map_err(|e| CellError::host(format!("{method}: {e}")))?;
        for _ in 0..CDP_MESSAGES_MAX {
            let Some(v) = self.recv(until).await? else {
                return Err(CellError::host(format!("{method} timed out")));
            };
            if v["id"].as_u64() == Some(id) {
                if let Some(e) = v.get("error") {
                    return Err(CellError::host(format!("{method}: {}", e["message"].as_str().unwrap_or("refused"))));
                }
                return Ok(v["result"].clone());
            }
        }
        Err(CellError::host(format!("{method}: exceeded {CDP_MESSAGES_MAX} messages")))
    }

    async fn wait_load(&mut self, until: i64) -> CellResult<()> {
        for _ in 0..CDP_MESSAGES_MAX {
            if self.loaded || self.recv(until).await?.is_none() {
                return Ok(());
            }
        }
        Ok(())
    }
}

async fn open_url(cdp: &mut Cdp<'_>, url: &str, deadline: i64) -> CellResult<String> {
    let target = cdp.call("Target.createTarget", json!({ "url": "about:blank" }), deadline).await?;
    let target_id = target["targetId"]
        .as_str()
        .ok_or_else(|| CellError::host("CDP Target.createTarget returned no targetId"))?
        .to_string();
    attach_target(cdp, &target_id, deadline).await?;
    cdp.call("Emulation.setDeviceMetricsOverride", json!({ "width": 1280, "height": 800, "deviceScaleFactor": 1, "mobile": false }), deadline).await?;
    let nav = cdp.call("Page.navigate", json!({ "url": url }), deadline).await?;
    if let Some(err) = nav["errorText"].as_str() {
        return Err(CellError::host(format!("Page.navigate failed: {err}")));
    }
    let load_by = deadline.min(js::now_ms() + 10_000);
    cdp.wait_load(load_by).await?;
    Delay::from(Duration::from_millis(SETTLE_MS)).await;
    Ok(target_id)
}

async fn attach_target(cdp: &mut Cdp<'_>, target_id: &str, deadline: i64) -> CellResult<()> {
    let attached = cdp.call("Target.attachToTarget", json!({ "targetId": target_id, "flatten": true }), deadline).await?;
    cdp.target_session = Some(
        attached["sessionId"]
            .as_str()
            .ok_or_else(|| CellError::host("CDP Target.attachToTarget returned no sessionId"))?
            .to_string(),
    );
    for domain in ["Page", "DOM", "Accessibility"] {
        let _ = cdp.call(&format!("{domain}.enable"), json!({}), deadline).await;
    }
    Ok(())
}

async fn capture_snapshot(cdp: &mut Cdp<'_>, session_id: &str, deadline: i64) -> CellResult<(Value, HashMap<String, i64>)> {
    let tree = cdp.call("Page.getFrameTree", json!({}), deadline).await?;
    let url = tree["frameTree"]["frame"]["url"].as_str().unwrap_or("").to_string();
    let ax = cdp.call("Accessibility.getFullAXTree", json!({}), deadline).await?;
    let nodes = ax["nodes"].as_array().cloned().unwrap_or_default();

    let mut title = String::new();
    let mut text_parts: Vec<String> = Vec::new();
    let mut text_chars = 0usize;
    let mut elements: Vec<Value> = Vec::new();
    let mut refs: HashMap<String, i64> = HashMap::new();

    for node in &nodes {
        if node["ignored"].as_bool() == Some(true) {
            continue;
        }
        let role = node["role"]["value"].as_str().unwrap_or("");
        let name = node["name"]["value"].as_str().unwrap_or("").trim();
        let value = node["value"]["value"].as_str().unwrap_or("").trim();

        if role == "RootWebArea" && title.is_empty() && !name.is_empty() {
            title = name.to_string();
        }
        if matches!(role, "StaticText" | "heading" | "paragraph" | "cell" | "listitem") && !name.is_empty() && text_chars < MAX_TEXT_CHARS {
            let take = name.chars().take(MAX_TEXT_CHARS - text_chars).collect::<String>();
            text_chars += take.len();
            text_parts.push(take);
        }
        let interactive = matches!(
            role,
            "link" | "button" | "textbox" | "searchbox" | "combobox" | "checkbox" | "radio" | "tab" | "menuitem" | "option" | "switch"
        );
        if interactive && elements.len() < MAX_ELEMENTS {
            if let Some(backend_id) = node["backendDOMNodeId"].as_i64() {
                let ref_id = format!("e{}", elements.len() + 1);
                refs.insert(ref_id.clone(), backend_id);
                let href = node["properties"]
                    .as_array()
                    .and_then(|props| props.iter().find(|p| p["name"].as_str() == Some("url")))
                    .and_then(|p| p["value"]["value"].as_str())
                    .unwrap_or("");
                elements.push(json!({
                    "ref": ref_id,
                    "tag": role,
                    "role": role,
                    "name": name,
                    "value": value,
                    "href": href,
                }));
            }
        }
    }

    let snap = json!({
        "session_id": session_id,
        "url": url,
        "title": title,
        "text": text_parts.join("\n"),
        "elements": elements,
    });
    Ok((snap, refs))
}

async fn resolve_center(cdp: &mut Cdp<'_>, backend_id: Option<i64>, selector: &str, deadline: i64) -> CellResult<(f64, f64)> {
    let params = match backend_id {
        Some(bid) => {
            let _ = cdp.call("DOM.scrollIntoViewIfNeeded", json!({ "backendNodeId": bid }), deadline).await;
            json!({ "backendNodeId": bid })
        }
        None => {
            let doc = cdp.call("DOM.getDocument", json!({ "depth": 1 }), deadline).await?;
            let root = doc["root"]["nodeId"].as_i64().ok_or_else(|| CellError::host("DOM.getDocument returned no root"))?;
            let found = cdp.call("DOM.querySelector", json!({ "nodeId": root, "selector": selector }), deadline).await?;
            let node_id = found["nodeId"].as_i64().filter(|&id| id > 0).ok_or_else(|| CellError::invalid(format!("selector not found: {selector}")))?;
            let _ = cdp.call("DOM.scrollIntoViewIfNeeded", json!({ "nodeId": node_id }), deadline).await;
            json!({ "nodeId": node_id })
        }
    };
    let box_model = cdp.call("DOM.getBoxModel", params, deadline).await?;
    let quad = box_model["model"]["content"]
        .as_array()
        .filter(|q| q.len() >= 8)
        .ok_or_else(|| CellError::host("element has no visible box model"))?;
    let xs = [quad[0].as_f64().unwrap_or(0.0), quad[2].as_f64().unwrap_or(0.0), quad[4].as_f64().unwrap_or(0.0), quad[6].as_f64().unwrap_or(0.0)];
    let ys = [quad[1].as_f64().unwrap_or(0.0), quad[3].as_f64().unwrap_or(0.0), quad[5].as_f64().unwrap_or(0.0), quad[7].as_f64().unwrap_or(0.0)];
    let cx = xs.iter().sum::<f64>() / 4.0;
    let cy = ys.iter().sum::<f64>() / 4.0;
    Ok((cx, cy))
}

async fn click_at(cdp: &mut Cdp<'_>, x: f64, y: f64, deadline: i64) -> CellResult<()> {
    cdp.call("Input.dispatchMouseEvent", json!({ "type": "mouseMoved", "x": x, "y": y }), deadline).await?;
    cdp.call("Input.dispatchMouseEvent", json!({ "type": "mousePressed", "x": x, "y": y, "button": "left", "clickCount": 1 }), deadline).await?;
    cdp.call("Input.dispatchMouseEvent", json!({ "type": "mouseReleased", "x": x, "y": y, "button": "left", "clickCount": 1 }), deadline).await?;
    Ok(())
}
