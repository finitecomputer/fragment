//! An owner connects one agent to one chat. Its fragment holds the sealed
//! destination, receives ordinary agent wakes and spends each reply proof
//! once. Nothing here runs in an open page or accepts a caller-supplied
//! signer, chat or record from the webhook.
use crate::config::Config;
use crate::error::{CellError, CellResult};
use crate::fragment::{self, calls::AgentWake, Caller, FragmentCell, MetaKey};
use crate::routed::Signed;
use crate::{js, keys};
use fragment_core::{heard, mandate};
use fragment_proto::{limits, valid_fragment_name, Author, ErrorCode, FragmentKind, Identity, IdentityKind, Role};
use fragment_templates::cloud_bot as provider;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::Duration;
use worker::*;

// Same response window as the live webhook adapter. A test that has
// succeeded stays available for explicit confirmation for one code lifetime.
const REPLY_MS: i64 = 180_000;

fn forbidden() -> CellError {
    CellError::new(ErrorCode::Forbidden, "only the agent's owner can manage this connection")
}
fn terminal(e: &CellError) -> bool {
    matches!(e.code, ErrorCode::Conflict | ErrorCode::ConflictingBody | ErrorCode::Forbidden | ErrorCode::NotFound | ErrorCode::InvalidRequest)
}
fn stale() -> CellError {
    CellError::new(ErrorCode::Conflict, "This connection has changed or expired. Check it again.")
}
fn rejected() -> CellError {
    CellError::new(ErrorCode::Forbidden, "invalid or already used reply")
}
fn sha(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Credentials {
    webhook: String,
    bearer: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    turn: String,
    text: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Control {
    Owner { owner: String, action: String, input: Value },
    Reply { proof: String, text: String },
}

pub(crate) async fn route(mut req: Request, env: &Env, cfg: &Config, url: &url::Url, agent: &str, action: &str) -> CellResult<Response> {
    let call = match (req.method(), action) {
        (Method::Post, "reply") => {
            let token = req.headers().get("x-fragment-reply")?.ok_or_else(rejected)?;
            if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(rejected());
            }
            let answer: Answer = serde_json::from_slice(&crate::read_body(&mut req, limits::RECORD_BODY_MAX_BYTES).await?).map_err(|_| rejected())?;
            if answer.turn.len() != 32 || answer.text.trim().is_empty() || answer.text.to_ascii_lowercase().contains(&token.to_ascii_lowercase()) {
                return Err(rejected());
            }
            Control::Reply { proof: sha(&format!("{}:{token}", answer.turn)), text: answer.text }
        }
        (Method::Get, "status") | (Method::Post, "prepare" | "test" | "connect" | "disconnect") => {
            let token = crate::shell_session(cfg, &req, url)?.ok_or_else(forbidden)?;
            use crate::registry::calls::{By, View};
            let person = crate::ask_registry(env, &View { identity: None, by: By::Session(token) }).await?;
            if person.kind != IdentityKind::Person {
                return Err(forbidden());
            }
            if action == "prepare" {
                let info = fragment::ask(env, agent, "computer/provision", &json!({"owner":person.id,"host":fragment_core::host::PLATFORM})).await?;
                return fragment::json_response(&json!({"identity":info["identity"],"provider":provider::NAME,
                    "prompt":provider::setup(&format!("{}/api/cloud-bots/{agent}/reply",cfg.platform()))}));
            }
            let input = if action == "status" {
                Value::Null
            } else {
                serde_json::from_slice(&crate::read_body(&mut req, limits::RECORD_BODY_MAX_BYTES).await?).map_err(|_| CellError::invalid("invalid connection details"))?
            };
            Control::Owner { owner: person.id, action: action.to_owned(), input }
        }
        _ => return Err(CellError::new(ErrorCode::NotFound, "no such bot action")),
    };
    let result = fragment::ask(env, agent, "computer/cloud", &json!(call)).await?;
    fragment::json_response(&result)
}

#[derive(Serialize, Deserialize)]
struct Link {
    attempt: String,
    sealed: String,
    state: Stage,
}
#[derive(Serialize, Deserialize)]
enum Stage {
    Testing { proof: String, until: i64 },
    Verified { until: i64 },
    Binding { chat: String, life: String, until: i64 },
    Connected { chat: String, life: String, after: i64 },
    Closing { chat: String, life: String },
}

impl Link {
    fn status(&self) -> Value {
        let state = match &self.state {
            Stage::Connected { chat, .. } => return json!({"state":"connected","chat":chat,"attempt":self.attempt}),
            Stage::Closing { .. } => "disconnected",
            Stage::Binding { .. } => "connecting",
            Stage::Testing { until, .. } if *until > js::now_ms() => "testing",
            Stage::Verified { until } if *until > js::now_ms() => "verified",
            _ => "expired",
        };
        json!({"state":state,"attempt":self.attempt})
    }
}

struct Challenge {
    proof: String,
    payload: Value,
}
impl Challenge {
    fn new(message: &str) -> Self {
        let raw = js::random_hex::<16>();
        let challenge = (0..raw.len()).step_by(4).map(|i| &raw[i..i + 4]).collect::<Vec<_>>().join("-");
        let turn = &sha(&format!("turn:{challenge}"))[..32];
        let key = sha(&format!("reply:{challenge}"));
        Self { proof: sha(&format!("{turn}:{key}")), payload: json!({"kind":"fragment.chat.v2","challenge":challenge,"check":&turn[..8],"message":message}) }
    }
}

impl Credentials {
    fn validate(&self, cfg: &Config) -> CellResult<()> {
        // Only the isolated local test fleet can reach a loopback fixture.
        let fake = cfg.test_hooks
            && cfg.egress_local
            && self.webhook.strip_prefix("http://127.0.0.1:").and_then(|s| s.strip_suffix("/bot-test")).is_some_and(|p| p.parse::<u16>().is_ok());
        if !fake && !provider::accepts(&self.webhook) {
            return Err(CellError::invalid("Use the webhook URL from your bot’s routine."));
        }
        if self.bearer.is_empty() || !self.bearer.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(CellError::invalid("Check the routine’s authorization token."));
        }
        Ok(())
    }

    async fn send(&self, cfg: &Config, challenge: Challenge) -> CellResult<()> {
        self.validate(cfg)?;
        let headers = Headers::new();
        headers.set("content-type", "application/json")?;
        headers.set("authorization", &format!("Bearer {}", self.bearer))?;
        let mut init = RequestInit::new();
        init.with_method(Method::Post).with_redirect(RequestRedirect::Manual).with_headers(headers).with_body(Some(challenge.payload.to_string().into()));
        let failed = || CellError::new(ErrorCode::UpstreamFailed, "The bot didn’t accept this request. Check its routine and connection details.");
        let req = Request::new_with_init(&self.webhook, &init).map_err(|_| failed())?;
        // A lost response can still mean the routine accepted the request.
        // Never resend. Keep the proof alive until its callback deadline.
        let Ok(res) = crate::cs::fetch(req, Duration::from_secs(15)).await else { return Ok(()) };
        if !(200..300).contains(&res.status_code()) {
            return Err(failed());
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct ChatCall {
    agent: String,
    owner: String,
    identity: String,
    action: ChatAction,
}
#[derive(Serialize, Deserialize)]
enum ChatAction {
    Inspect,
    Bind { life: String },
    Unbind { life: String },
    Read { life: String, seq: i64 },
    Post { life: String, channel: String, id: String, body: Value },
}

impl FragmentCell {
    fn cloud_link(&self) -> CellResult<Option<Link>> {
        self.meta(MetaKey::CloudBot)?.map(|s| crate::json_body(s.as_bytes())).transpose()
    }
    fn cloud_store(&self, link: &Link) -> CellResult<()> {
        self.set_meta(MetaKey::CloudBot, &json!(link).to_string())
    }
    fn cloud_current(&self, attempt: &str) -> CellResult<bool> {
        Ok(self.cloud_link()?.is_some_and(|l| l.attempt == attempt && !matches!(l.state, Stage::Closing { .. })) && self.meta(MetaKey::Host)?.is_none())
    }
    fn cloud_scope(&self) -> CellResult<String> {
        Ok(format!("{}:cloud:{}", self.scope(), self.must(MetaKey::AgentIdentity)?))
    }
    async fn chat_call(&self, chat: &str, action: ChatAction) -> CellResult<Value> {
        let call = ChatCall { agent: self.name()?, owner: self.must(MetaKey::Owner)?, identity: self.must(MetaKey::AgentIdentity)?, action };
        fragment::ask(&self.env, chat, "computer/cloud-chat", &json!(call)).await
    }

    pub(crate) async fn cloud_control(&self, call: Control) -> CellResult<Value> {
        if let Control::Owner { owner, action, .. } = &call {
            if self.must(MetaKey::Owner)? != *owner {
                return Err(forbidden());
            }
            if action == "status" {
                let mut status = self.cloud_link()?.map_or_else(|| json!({"state":"disconnected"}), |link| link.status());
                status["identity"] = json!(self.must(MetaKey::Npub)?);
                return Ok(status);
            }
        }
        if self.kind()? != FragmentKind::Agent || self.meta(MetaKey::Host)?.is_some() || self.meta(MetaKey::AgentIdentity)?.is_none() {
            return Err(stale());
        }
        let existing = self.cloud_link()?;
        let (action, input) = match call {
            Control::Owner { action, input, .. } => (action, input),
            Control::Reply { proof, text } => return self.cloud_reply(existing.ok_or_else(rejected)?, &proof, text).await,
        };
        match action.as_str() {
            "test" => {
                if existing.as_ref().is_some_and(|l| matches!(l.state, Stage::Binding { .. } | Stage::Connected { .. } | Stage::Closing { .. })) {
                    return Err(stale());
                }
                let credentials = Credentials { webhook: input["webhook"].as_str().unwrap_or_default().into(), bearer: input["bearer"].as_str().unwrap_or_default().into() };
                credentials.validate(self.cfg)?;
                let scope = self.cloud_scope()?;
                self.writable().await?;
                let sealed = keys::seal(&self.env, &scope, json!(credentials).to_string().as_bytes()).await?;
                if self.cloud_scope()? != scope || self.meta(MetaKey::Host)?.is_some() || self.cloud_link()?.map(|l| l.attempt) != existing.map(|l| l.attempt) {
                    return Err(stale());
                }
                let challenge = Challenge::new("Reply with CONNECTED");
                let link = Link { attempt: js::random_hex::<16>(), sealed, state: Stage::Testing { proof: challenge.proof.clone(), until: js::now_ms() + REPLY_MS } };
                self.cloud_store(&link)?;
                self.schedule().await?;
                if !self.cloud_current(&link.attempt)? {
                    return Err(stale());
                }
                if let Err(e) = credentials.send(self.cfg, challenge).await {
                    if self.cloud_current(&link.attempt)? {
                        self.del_meta(MetaKey::CloudBot)?;
                    }
                    return Err(e);
                }
                Ok(link.status())
            }
            "connect" => {
                let mut link = existing.ok_or_else(stale)?;
                if matches!(&link.state, Stage::Connected { chat, .. } if input["attempt"] == link.attempt && input["chat"] == *chat) {
                    return Ok(link.status());
                }
                if input["attempt"] != link.attempt || !matches!(link.state, Stage::Verified { until } if until > js::now_ms()) {
                    return Err(stale());
                }
                let chat = input["chat"].as_str().filter(|s| valid_fragment_name(s)).ok_or_else(stale)?;
                let inspected = self.chat_call(chat, ChatAction::Inspect).await?;
                let life = inspected["life"].as_str().ok_or_else(stale)?.to_owned();
                let current = self.cloud_link()?.ok_or_else(stale)?;
                let Stage::Verified { until } = current.state else { return Err(stale()) };
                if current.attempt != link.attempt || until <= js::now_ms() {
                    return Err(stale());
                }
                // Persist the pending bind before adding a subscription. Expiry, cancellation
                // and restart all remove it before another test can start.
                link.state = Stage::Binding { chat: chat.into(), life: life.clone(), until };
                self.cloud_store(&link)?;
                let result = self.chat_call(chat, ChatAction::Bind { life: life.clone() }).await;
                if !self.cloud_current(&link.attempt)? {
                    return Err(stale());
                }
                let bound = match result {
                    Ok(bound) if until > js::now_ms() => bound,
                    other => {
                        self.cloud_close(link.attempt, chat.into(), life).await?;
                        return Err(other.err().unwrap_or_else(stale));
                    }
                };
                link.state = Stage::Connected { chat: chat.into(), life, after: bound["after"].as_i64().ok_or_else(stale)? };
                self.cloud_store(&link)?;
                Ok(link.status())
            }
            "disconnect" => {
                if let Some(link) = existing {
                    if input["attempt"] != link.attempt {
                        return Err(stale());
                    }
                    match link.state {
                        Stage::Binding { chat, life, .. } | Stage::Connected { chat, life, .. } => self.cloud_close(link.attempt, chat, life).await?,
                        Stage::Closing { .. } => (),
                        _ => self.del_meta(MetaKey::CloudBot)?,
                    }
                }
                Ok(json!({"state":"disconnected"}))
            }
            _ => Err(stale()),
        }
    }

    async fn cloud_close(&self, attempt: String, chat: String, life: String) -> CellResult<()> {
        // Drop credentials, proofs and pending text before the first await.
        // Keep only the routing information needed to close open work.
        self.cloud_store(&Link { attempt, sealed: String::new(), state: Stage::Closing { chat, life } })?;
        self.exec("UPDATE cloud_turns SET proof=NULL,reply=NULL,due=0", vec![])?;
        self.schedule().await
    }

    async fn cloud_reply(&self, mut link: Link, proof: &str, text: String) -> CellResult<Value> {
        let now = js::now_ms();
        match &link.state {
            Stage::Testing { proof: expected, until } if *until > now && expected == proof && text.trim() == "CONNECTED" => {
                link.state = Stage::Verified { until: now + fragment_core::cli_code::TTL_MS };
                self.cloud_store(&link)?;
            }
            Stage::Connected { .. } => {
                if self.rows("SELECT 1 FROM cloud_turns WHERE proof=? AND due>?", vec![proof.into(), SqlStorageValue::Integer(now)])?.is_empty() {
                    return Err(rejected());
                }
                // A misconfigured routine must not publish its credentials in chat.
                let opened = keys::open(&self.env, &self.cloud_scope()?, &link.sealed).await?;
                let dest: Credentials = crate::json_body(&opened.plaintext)?;
                if text.contains(&dest.bearer) || text.contains(&dest.webhook) || !self.cloud_current(&link.attempt)? {
                    return Err(rejected());
                }
                let now = js::now_ms();
                let result = self.rows(
                    "UPDATE cloud_turns SET proof=NULL,reply=?,due=? WHERE proof=? AND due>? RETURNING seq",
                    vec![text.as_str().into(), SqlStorageValue::Integer(now), proof.into(), SqlStorageValue::Integer(now)],
                )?;
                if result.is_empty() {
                    return Err(rejected());
                }
            }
            _ => return Err(rejected()),
        }
        self.schedule().await?;
        Ok(json!({"accepted":true}))
    }

    // The chat alone checks the owner, the exact chat life, and current
    // membership. Posts take the normal permit, quota and replay path.
    pub(crate) async fn cloud_chat(&self, c: ChatCall) -> CellResult<Value> {
        if self.kind()? != FragmentKind::Chat || self.must(MetaKey::Owner)? != c.owner {
            return Err(forbidden());
        }
        let life = self.life_key()?;
        let wake = crate::runs_on::wake_url(&c.agent);
        if let ChatAction::Unbind { life: expected } = &c.action {
            if expected == &life {
                self.exec("DELETE FROM subs WHERE principal=? AND channel='chat' AND url=?", vec![c.identity.as_str().into(), wake.as_str().into()])?;
            }
            return Ok(Value::Null);
        }
        if self.member_role(&c.identity)? != Some(Role::Editor) {
            return Err(forbidden());
        }
        let who = Identity { id: c.identity.clone(), kind: IdentityKind::Agent, owner: Some(c.owner.clone()), held: None };
        let caller = Caller::of(Signed::new(who, None));
        self.require(&caller, false, self.channel_read_role("chat")?)?;
        match c.action {
            ChatAction::Inspect => Ok(json!({"life":life})),
            ChatAction::Bind { life: expected } if expected == life => {
                self.add_subscription(&c.identity, "chat", &wake)?;
                let after = self.rows("SELECT COALESCE(MAX(seq),0) AS n FROM records WHERE channel='chat'", vec![])?[0]["n"].clone();
                Ok(json!({"after":after}))
            }
            ChatAction::Read { life: expected, seq } if life == expected => {
                let Some(r) = self.read_channel("chat", seq - 1, 1)?.into_iter().next().filter(|r| r.seq == seq) else { return Ok(Value::Null) };
                if r.principal == c.identity || r.kind != "message" {
                    return Ok(Value::Null);
                }
                let body: Value = crate::json_body(r.body.get().as_bytes())?;
                if body["kind"] == "stop" && r.author == Some(Author::Person) && r.principal == c.owner {
                    if let Some(turn) = body["turn"].as_str() {
                        let key = crate::channels::post_key(&c.identity, None, &format!("wk:{turn}:start"));
                        let start = self.rows("SELECT body FROM records WHERE channel='work' AND op=? LIMIT 1", vec![key.into()])?;
                        if let Some(raw) = start.first().and_then(|r| r["body"].as_str()) {
                            let work: Value = crate::json_body(raw.as_bytes())?;
                            if work["asker"] == c.owner {
                                return Ok(json!({"stop":work["cause"]["seq"]}));
                            }
                        }
                    }
                    return Ok(Value::Null);
                }
                let Some(text) = body["text"].as_str().filter(|s| !s.trim().is_empty()) else { return Ok(Value::Null) };
                let label = fragment_proto::split_fragment_name(&c.agent).ok_or_else(stale)?.0;
                let addressed = body["to"] == json!([c.identity]) || (body.get("to").is_none() && heard::mentions(text) == [label]);
                if !addressed || body.get("kind").is_some_and(|k| k != "message") || body.get("heard").is_some() || body["interim"] == true {
                    return Ok(Value::Null);
                }
                let allowed = match r.author {
                    Some(Author::Person) => r.principal == c.owner,
                    Some(Author::Agent) if body["turn"].is_string() => {
                        self.member_list()?.members.iter().any(|m| m.principal == r.principal && m.kind == Some(IdentityKind::Agent) && m.owner.as_ref() == Some(&c.owner))
                    }
                    _ => false,
                };
                Ok(if allowed { json!({"text":text,"asker":r.principal}) } else { Value::Null })
            }
            ChatAction::Post { life: expected, channel, id, body } if life == expected => {
                if body["outcome"] == "stopped" {
                    let start = format!("wk:{}:start", body["turn"].as_str().ok_or_else(stale)?);
                    let key = crate::channels::post_key(&c.identity, None, &start);
                    if self.rows("SELECT 1 FROM records WHERE channel='work' AND op=? LIMIT 1", vec![key.into()])?.is_empty() {
                        return Ok(Value::Null);
                    }
                }
                self.post(&caller, &self.facts()?, &c.identity, false, &channel, &id, &body).await?;
                Ok(Value::Null)
            }
            _ => Err(forbidden()),
        }
    }

    pub(crate) async fn cloud_wake(&self, w: AgentWake) -> CellResult<bool> {
        let Some(Link { state: Stage::Connected { chat, after, .. }, .. }) = self.cloud_link()? else { return Ok(false) };
        if chat != w.fragment || w.channel != "chat" || w.seq <= after {
            return Ok(false);
        }
        // A redelivered wake gets a different claim after the row is gone.
        // The chat then rejects that claim under the existing turn.start ID.
        let claim = format!("claim:{}", js::random_hex::<16>());
        self.exec(
            "INSERT OR IGNORE INTO cloud_turns(seq,due,proof) VALUES (?,?,?)",
            vec![SqlStorageValue::Integer(w.seq), SqlStorageValue::Integer(js::now_ms()), claim.as_str().into()],
        )?;
        self.schedule().await?;
        Ok(true)
    }

    pub(crate) fn cloud_due_at(&self) -> CellResult<Option<i64>> {
        Ok(match self.cloud_link()?.map(|l| l.state) {
            Some(Stage::Testing { until, .. } | Stage::Verified { until } | Stage::Binding { until, .. }) => Some(until),
            Some(Stage::Closing { .. }) => Some(0),
            Some(Stage::Connected { .. }) => self.rows("SELECT min(due) AS next FROM cloud_turns", vec![])?[0]["next"].as_i64(),
            None => None,
        })
    }

    // A single alarm pass does one turn. Only waiting work may dispatch.
    // Once a request might have escaped, a restart waits for its proof or
    // closes it as interrupted. Retrying an accepted reply posts stable IDs.
    pub(crate) async fn flush_cloud(&self) -> CellResult<()> {
        let Some(link) = self.cloud_link()? else { return Ok(()) };
        let now = js::now_ms();
        if let Stage::Binding { chat, life, until } = &link.state {
            if *until <= now {
                self.cloud_close(link.attempt, chat.clone(), life.clone()).await?;
            }
            return Ok(());
        }
        if let Stage::Closing { chat, life } = &link.state {
            let pending = self.rows("SELECT seq FROM cloud_turns ORDER BY seq LIMIT 1", vec![])?;
            let seq = pending.first().and_then(|r| r["seq"].as_i64());
            let action = match seq {
                Some(seq) => {
                    let turn = mandate::turn_id(&self.name()?, chat, "chat", seq);
                    ChatAction::Post { life: life.clone(), channel: "work".into(), id: format!("wk:{turn}:end"), body: json!({"kind":"turn.end","turn":turn,"outcome":"stopped"}) }
                }
                None => ChatAction::Unbind { life: life.clone() },
            };
            if let Err(e) = self.chat_call(chat, action).await {
                if !terminal(&e) {
                    return Err(e);
                }
            }
            if let Some(seq) = seq {
                self.exec("DELETE FROM cloud_turns WHERE seq=?", vec![SqlStorageValue::Integer(seq)])?;
            } else {
                self.del_meta(MetaKey::CloudBot)?;
            }
            return Ok(());
        }
        let Stage::Connected { chat, life, .. } = &link.state else {
            if link.status()["state"] == "expired" {
                self.del_meta(MetaKey::CloudBot)?;
            }
            return Ok(());
        };
        let Some(row) = self.typed::<Turn>("SELECT seq,proof,reply FROM cloud_turns WHERE due<=? ORDER BY due,seq LIMIT 1", vec![SqlStorageValue::Integer(now)])?.pop() else {
            return Ok(());
        };
        let seq = SqlStorageValue::Integer(row.seq);
        let result = self.run_cloud_turn(&link, chat, life, &row).await;
        if !self.cloud_current(&link.attempt)? {
            return Ok(());
        }
        match result {
            Ok(true) => (),
            Err(e) if !terminal(&e) => {
                self.exec("UPDATE cloud_turns SET due=? WHERE seq=?", vec![SqlStorageValue::Integer(js::now_ms() + i64::from(self.cfg.delivery_retry_s) * 1000), seq])?;
            }
            _ => self.exec("DELETE FROM cloud_turns WHERE seq=?", vec![seq])?,
        }
        Ok(())
    }

    async fn run_cloud_turn(&self, link: &Link, chat: &str, life: &str, row: &Turn) -> CellResult<bool> {
        let seq = row.seq;
        let turn = mandate::turn_id(&self.name()?, chat, "chat", seq);
        let post = |channel: &str, id: String, body: Value| self.chat_call(chat, ChatAction::Post { life: life.into(), channel: channel.into(), id, body });
        if let Some(claim) = row.proof.as_deref().and_then(|s| s.strip_prefix("claim:")) {
            let source = self.chat_call(chat, ChatAction::Read { life: life.into(), seq }).await?;
            if !self.cloud_current(&link.attempt)? {
                return Ok(false);
            }
            if let Some(stop) = source["stop"].as_i64() {
                self.exec("UPDATE cloud_turns SET proof=NULL,reply=NULL,due=0 WHERE seq=?", vec![SqlStorageValue::Integer(stop)])?;
                return Ok(false);
            }
            let Some(message) = source["text"].as_str() else { return Ok(false) };
            let credential = keys::open(&self.env, &self.cloud_scope()?, &link.sealed).await?;
            let dest: Credentials = crate::json_body(&credential.plaintext)?;
            if !self.cloud_current(&link.attempt)? {
                return Ok(false);
            }
            let start = json!({"kind":"turn.start","turn":turn,"agent":self.must(MetaKey::AgentIdentity)?,"asker":source["asker"],
                "cause":{"fragment":chat,"channel":"chat","seq":seq},"life":claim});
            post("work", format!("wk:{turn}:start"), start).await?;
            if !self.cloud_current(&link.attempt)? {
                return Ok(false);
            }
            let challenge = Challenge::new(message);
            self.exec(
                "UPDATE cloud_turns SET proof=?,due=? WHERE seq=?",
                vec![challenge.proof.as_str().into(), SqlStorageValue::Integer(js::now_ms() + REPLY_MS), SqlStorageValue::Integer(seq)],
            )?;
            self.schedule().await?;
            if !self.cloud_current(&link.attempt)? {
                return Ok(false);
            }
            if dest.send(self.cfg, challenge).await.is_err() && self.cloud_current(&link.attempt)? {
                self.exec(
                    "UPDATE cloud_turns SET proof=NULL,reply='',due=? WHERE seq=? AND proof IS NOT NULL",
                    vec![SqlStorageValue::Integer(js::now_ms()), SqlStorageValue::Integer(seq)],
                )?;
            }
            return Ok(true);
        }
        // Atomically close an expired proof before the first await.
        let outcome = match row.reply.as_deref().filter(|text| !text.is_empty()) {
            Some(text) => {
                let body = json!({"text":text,"turn":turn});
                if body.to_string().len() > limits::RECORD_BODY_MAX_BYTES {
                    "error"
                } else {
                    post("chat", format!("rp:{turn}:1"), body).await?;
                    "idle"
                }
            }
            None if row.proof.is_none() && row.reply.is_none() => "stopped",
            None => {
                self.exec("UPDATE cloud_turns SET proof=NULL,reply='' WHERE seq=?", vec![SqlStorageValue::Integer(seq)])?;
                "error"
            }
        };
        if self.cloud_current(&link.attempt)? {
            let mut end = json!({"kind":"turn.end","turn":turn,"outcome":outcome});
            if outcome == "error" {
                end["error"] = json!("The bot didn’t return a usable reply. Check the connection in Settings.");
            }
            post("work", format!("wk:{turn}:end"), end).await?;
        }
        Ok(false)
    }
}

#[derive(Deserialize)]
struct Turn {
    seq: i64,
    proof: Option<String>,
    reply: Option<String>,
}
