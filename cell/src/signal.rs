//! The platform owns the linked device. Only the shell can start it or
//! choose a conversation. Its container sees neither a session nor an
//! archive credential. Its archive is an ordinary private fragment.
use fragment_core::permit;
use fragment_proto::signal::{SignalAction, SignalChatChange, SignalState};
use fragment_proto::{CallGrantList, CreateFragment, ErrorCode, Identity, IdentityKind, Visibility};
use serde::Deserialize;
use serde_json::{json, Value};
use worker::wasm_bindgen::{self, prelude::*};
use worker::*;

use crate::config::Config;
use crate::error::{CellError, CellResult};
use crate::fragment::{FragmentCell, MetaKey};
use crate::registry::calls::By;
use crate::routed::{self, Routed, Signed};
use crate::{js, json_body, json_response::json_response};

const BINDING: &str = "SIGNAL_READER";
pub(crate) const PRIVATE_CODE: &str = "x-fragment-private-code";

pub(crate) fn enabled(env: &Env) -> bool {
    env.var("FRAGMENT_SIGNAL_READER").is_ok_and(|v| v.to_string() == "on")
}

fn object(person: &str) -> String {
    format!("signal:{person}")
}

pub(crate) async fn route(env: &Env, who: &Signed, method: Method, rest: &[&str], body: &[u8]) -> CellResult<Response> {
    let absent = || CellError::new(ErrorCode::NotFound, "Signal reader unavailable");
    if !enabled(env) {
        return Err(absent());
    }
    // signer refused mandates and delegation. Only caller's shell_session
    // produces a Signed without a key on this route.
    let (_, guest) = crate::orgs::seat_and_guest(env, By::Identity(who.id.clone())).await?;
    if !permit::manage_linked_device(who.kind, who.key.is_none(), guest) {
        return Err(CellError::new(ErrorCode::Forbidden, "Manage Signal from your account in Settings"));
    }
    let (action, input) = match (method, rest) {
        (Method::Get, ["state"]) => ("state", json!({})),
        (Method::Post, ["chat"]) => ("chat", json!(json_body::<SignalChatChange>(body)?)),
        (Method::Post, [action @ ("warm" | "start" | "refresh" | "reconnect" | "unlink")]) => {
            if !body.is_empty() {
                json_body::<SignalAction>(body)?;
            }
            (*action, json!({}))
        }
        _ => return Err(absent()),
    };
    let state: SignalState = routed::ask_object(env, BINDING, &object(&who.id), &format!("signal/{action}"), &json!({"person": who.id, "input": input})).await?;
    json_response(&state)
}

#[derive(Deserialize)]
pub(crate) struct Wipe {
    pub held: bool,
    pub deleted: u64,
}

/// Erasure must also work after a deployment has stopped running readers.
pub(crate) async fn wipe(env: &Env, person: &str, action: &str) -> CellResult<Wipe> {
    routed::ask_object(env, BINDING, &object(person), &format!("wipe/{action}"), &json!({"person": person})).await
}

/// Only SignalReader calls these methods, with the authenticated person
/// from its own row. Neither the guest nor the browser names the target.
#[cfg_attr(feature = "cell", wasm_bindgen(wasm_bindgen = worker::wasm_bindgen))]
pub struct SignalArchive;

#[cfg_attr(feature = "cell", wasm_bindgen)]
impl SignalArchive {
    pub async fn call(env: Env, person: String, action: String, data: String) -> JsValue {
        match archive(&env, person, &action, data).await {
            Ok(value) => js::to_js(&json!({"result": value})),
            Err(e) => js::to_js(&json!({"status": e.code.status(), "error": e.code, "message": e.public_message()})),
        }
    }

    // The interception's props, never guest headers, name the generation.
    pub async fn egress(env: Env, person: String, generation: String, request: worker_sys::web_sys::Request) -> worker_sys::web_sys::Response {
        let req = Request::from(request);
        let result = async {
            let path = format!("signal/egress{}", req.path());
            let body = req.inner().body().map(JsValue::from);
            let fresh = routed::internal_stream(&path, req.method(), &[("x-signal-generation", &generation)], body)?;
            routed::send(&env, BINDING, &object(&person), fresh).await
        }.await;
        result.or_else(|e: CellError| e.unmarked_response()).unwrap_or_else(|_| Response::error("reader unavailable", 500).expect("plain response")).into()
    }
}

async fn answer_as<T: serde::de::DeserializeOwned>(mut response: Response) -> CellResult<T> {
    let bytes = response.bytes().await?;
    if response.status_code() != 200 {
        return Err(routed::refusal(&bytes, || "private archive refused the call".into()));
    }
    serde_json::from_slice(&bytes).map_err(|_| CellError::host("invalid private archive response"))
}

async fn answer(response: Response) -> CellResult<Value> {
    answer_as(response).await
}

#[derive(Deserialize)]
struct Binding {
    fragment: String,
    life: String,
    code: String,
}

#[derive(Deserialize)]
struct ArchiveCall {
    archive: Binding,
    input: Value,
}

async fn archive(env: &Env, person: String, action: &str, data: String) -> CellResult<Value> {
    let cfg = Config::from_env(env);
    let url = Url::parse(&cfg.platform()).map_err(|_| CellError::host("invalid platform URL"))?;
    let owner = Signed::new(Identity { id: person, kind: IdentityKind::Person, owner: None, held: None }, None);
    if action == "create" {
        let create = CreateFragment {
            name: String::new(), label: Some("signal-reader".into()), visibility: Some(Visibility::Members),
            template: Some("signal-chute".into()), title: Some("Signal".into()), agent: None,
        };
        let made = answer(crate::create_fragment(env, cfg, &url, create, owner.clone()).await?).await?;
        let name = made["name"].as_str().ok_or_else(|| CellError::host("archive has no name"))?;
        let route = Routed { name: name.into(), url, signed: Some(owner), credential: None };
        let status = answer(route.ask(env, Method::Get, "/api/status", None, None).await?).await?;
        let code = status["code"]["sha"].as_str().ok_or_else(|| CellError::new(ErrorCode::Conflict, "Signal archive has not finished installing"))?;
        return Ok(json!({"fragment": name, "life": made["npub"], "code": code}));
    }
    let ArchiveCall { archive: target, input } = crate::json_text(&data).map_err(|_| CellError::host("missing Signal archive binding"))?;
    let route = Routed { name: target.fragment, url, signed: (action != "inbox").then_some(owner), credential: None };
    let mut headers = vec![(crate::jobs::EXPECTED_LIFE_HEADER, target.life.as_str()), (PRIVATE_CODE, target.code.as_str())];
    if action == "disconnect_wipe" {
        // Grants live in the supervisor. Revoke them even if the pinned app
        // has changed and its code may no longer run on the reader's behalf.
        let response = route.ask_with(env, Method::Get, "/api/grants", None, None, &headers).await?;
        let list: CallGrantList = answer_as(response).await?;
        for grant in list.grants.into_iter().filter(|g| g.op == "ingest") {
            let path = format!("/api/grants/{}/ingest", grant.target);
            let response = route.ask_with(env, Method::Delete, &path, None, None, &headers).await?;
            if response.status_code() != 404 {
                answer(response).await?;
            }
        }
    }
    let (method, path, body) = match action {
        "secret" => (Method::Put, "/api/secrets/SIGNAL_BRIDGE_SECRET".to_string(), json!({"value": input, "hosts": ["signal.fragment.internal"]}).to_string()),
        "share_chat" | "disconnect_wipe" => (Method::Post, format!("/api/ops/{action}"), json!({"id": hex::encode(js::random_bytes::<16>()), "input": input}).to_string()),
        "inbox" => {
            headers.push(("x-signal-bridge-signature", input["signature"].as_str().ok_or_else(|| CellError::host("missing signature"))?));
            (Method::Post, "/api/inbox".into(), input["body"].as_str().ok_or_else(|| CellError::host("missing delivery"))?.to_string())
        }
        _ => return Err(CellError::invalid("unknown reader action")),
    };
    let result = answer(route.ask_with(env, method, &path, Some(&body), None, &headers).await?).await?;
    Ok(result["result"].clone())
}

impl FragmentCell {
    /// Validate at the receiving supervisor, under its code/life lock.
    /// The first secret must go to the template's actual seed commit.
    /// Thereafter the reader pins that commit even after file_commits ages out.
    pub(crate) fn private_archive(&self, code: &str, seed: bool) -> CellResult<()> {
        let refused = || CellError::new(ErrorCode::Conflict, "The private archive changed. Check its code and sharing.");
        if !self.sharing_counts()?.only_you() || self.meta(MetaKey::OthersWrote)?.is_some()
            || self.meta(MetaKey::PinLive)?.as_deref() != Some(code)
            || self.rows("SELECT 1 FROM code WHERE id = 1 AND sha = ?", vec![code.into()])?.is_empty() {
            return Err(refused());
        }
        if seed {
            let key = format!("template:{}", self.must(MetaKey::CreatedAt)?);
            if self.rows("SELECT 1 FROM file_commits WHERE key = ? AND sha = ?", vec![key.into(), code.into()])?.is_empty() {
                return Err(refused());
            }
        }
        Ok(())
    }
}
