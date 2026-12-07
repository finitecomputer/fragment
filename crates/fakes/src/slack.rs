//! Slack's Web API, for the Slack connector's lane (templates/slack):
//! `auth.test`, `users.info`, `conversations.info`, `conversations.history`,
//! `conversations.replies`, `chat.postMessage`, `reactions.add` and
//! `reactions.remove` at `/api/<method>`, each refused (`invalid_auth`) for
//! any bearer token but its bot's. It knows its people and a channel's
//! history as the lane sets them, and records each message the bot sent and
//! each reaction, in order. A lane delivers events to the connector's inbox
//! as Slack would (`event`, `dm`, `mention`), signed by its own hand.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::http::{Handler, Request, Response, Server};

/// Guide-capture stand-in (interim, dev only, FRAGMENT_DEV_GUIDE_PROVIDERS): fictional data for tutorial captures; replace with FIN-1137 scenario deploys.
/// The person of a guide's workspace whose Slack is paired.
pub const GUIDE_USER: &str = "U05ROBIN01";

/// Its workspace, and its bot user, as `auth.test` answers them.
pub const TEAM: &str = "T0E2ETEAM";
pub const TEAM_NAME: &str = "E2E Team";
pub const BOT_USER: &str = "U0E2EBOT";
pub const BOT_NAME: &str = "juniper";

#[derive(Default)]
struct World {
    /// Each person's id and display name.
    people: BTreeMap<String, String>,
    /// Each channel's name, and its messages, newest first, as Slack
    /// answers `conversations.history`.
    channels: BTreeMap<String, (String, Vec<Value>)>,
    /// What the bot sent: `{channel, markdown_text, thread_ts}`.
    sent: Vec<Value>,
    /// Its reactions: `{method, channel, timestamp, name}`.
    reactions: Vec<Value>,
}

/// Guide-capture stand-in (interim, dev only, FRAGMENT_DEV_GUIDE_PROVIDERS): fictional data for tutorial captures; replace with FIN-1137 scenario deploys.
/// A guide capture's workspace and bot (`Slack::start_guide`), and how the
/// fake takes a token.
struct Workspace {
    /// The one bot token it takes; none: any `xoxb-…`.
    token: Option<String>,
    team: String,
    team_name: String,
    bot_user: String,
    bot_name: String,
}

pub struct Slack {
    pub url: String,
    world: Arc<Mutex<World>>,
    _server: Server,
}

fn ok(mut answer: Value) -> Response {
    answer["ok"] = json!(true);
    Response::json(200, &answer)
}

fn refused(error: &str) -> Response {
    Response::json(200, &json!({ "ok": false, "error": error }))
}

/// Guide-capture stand-in (interim, dev only, FRAGMENT_DEV_GUIDE_PROVIDERS): fictional data for tutorial captures; replace with FIN-1137 scenario deploys.
/// A signed delivery of a guide's lever to the chat's inbox (`start_guide`).
fn deliver(workspace: &Workspace, req: &Request) -> Response {
    use hmac::{Hmac, Mac};
    let (Some(url), Some(secret)) = (req.query.get("url"), req.query.get("secret")) else {
        return Response::json(400, &json!({ "ok": false, "error": "url and secret: the chat's inbox and the signing secret pasted" }));
    };
    let payload = match req.path.as_str() {
        "/__guide/verify" => Slack::url_check("guide-challenge"),
        "/__guide/dm" => {
            let Some(code) = req.query.get("code") else { return Response::json(400, &json!({ "ok": false, "error": "code: the pairing code" })) };
            let mut dm = Slack::dm(GUIDE_USER, &format!("pair {code}"), "1790009001.000100");
            dm["team_id"] = json!(workspace.team);
            dm
        }
        _ => return Response::json(404, &json!({ "ok": false, "error": "unknown_lever" })),
    };
    let body = payload.to_string();
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs().to_string();
    let mut mac = <Hmac<sha2::Sha256> as Mac>::new_from_slice(secret.as_bytes()).expect("an HMAC key");
    mac.update(format!("v0:{at}:{body}").as_bytes());
    let signature = format!("v0={}", hex::encode(mac.finalize().into_bytes()));
    match crate::http::post(url, &[("content-type", "application/json"), ("x-slack-request-timestamp", &at), ("x-slack-signature", &signature)], body.as_bytes()) {
        Ok(status) => Response::json(200, &json!({ "ok": true, "delivered_to": url, "status": status })),
        Err(why) => Response::json(502, &json!({ "ok": false, "error": why })),
    }
}

impl Slack {
    /// Its bot's token is `token`.
    pub fn start(token: &str) -> std::io::Result<Slack> {
        let workspace = Workspace { token: Some(token.into()), team: TEAM.into(), team_name: TEAM_NAME.into(), bot_user: BOT_USER.into(), bot_name: BOT_NAME.into() };
        Slack::serve(workspace, BTreeMap::new())
    }

    /// Guide-capture stand-in (interim, dev only, FRAGMENT_DEV_GUIDE_PROVIDERS): fictional data for tutorial captures; replace with FIN-1137 scenario deploys.
    /// A guide capture's: a fictional workspace (`team_name`, "Garden
    /// Club") and bot (`bot_name`) taking any `xoxb-…` token a person
    /// pastes, with one person in it, `GUIDE_USER` (Robin Hale). Its levers
    /// (Slack is not a person), each `POST`ed with `url` (the chat's inbox)
    /// and `secret` (the signing secret pasted), deliver as Slack would,
    /// signed (`v0=` of `v0:<time>:<body>`):
    /// `/__guide/verify`: the Request URL check, which `Retry` makes;
    /// `/__guide/dm?code=<pairing code>`: the person's DM `pair <code>`.
    pub fn start_guide(team_name: &str, bot_name: &str) -> std::io::Result<Slack> {
        let workspace = Workspace { token: None, team: "T05GARDEN1".into(), team_name: team_name.into(), bot_user: "U05CLOVER1".into(), bot_name: bot_name.into() };
        Slack::serve(workspace, BTreeMap::from([(GUIDE_USER.to_string(), "Robin Hale".to_string())]))
    }

    fn serve(workspace: Workspace, people: BTreeMap<String, String>) -> std::io::Result<Slack> {
        let world: Arc<Mutex<World>> = Arc::default();
        world.lock().expect("slack").people = people;
        let w = Arc::clone(&world);
        let handler: Handler = Arc::new(move |req: &Request| {
            if req.method == "POST" && req.path.starts_with("/__guide/") && workspace.token.is_none() {
                return deliver(&workspace, req);
            }
            let Some(method) = req.path.strip_prefix("/api/") else {
                return Response::json(404, &json!({ "ok": false, "error": "unknown_method" }));
            };
            let bearer = req.header("authorization").and_then(|a| a.strip_prefix("Bearer "));
            let taken = match &workspace.token {
                Some(only) => bearer == Some(only.as_str()),
                None => bearer.is_some_and(|t| t.starts_with("xoxb-") && t.len() > 12),
            };
            if !taken {
                return refused("invalid_auth");
            }
            let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
            let param = |k: &str| req.query.get(k).cloned().or_else(|| body[k].as_str().map(str::to_string)).unwrap_or_default();
            let mut world = w.lock().expect("slack");
            match method {
                "auth.test" => ok(json!({ "team_id": workspace.team, "team": workspace.team_name, "user_id": workspace.bot_user, "user": workspace.bot_name, "bot_id": "B0E2EBOT" })),
                "users.info" => match world.people.get(&param("user")) {
                    Some(name) => ok(json!({ "user": { "id": param("user"), "name": name.to_lowercase(), "profile": { "display_name": name } } })),
                    None => refused("user_not_found"),
                },
                "conversations.info" => match world.channels.get(&param("channel")) {
                    Some((name, _)) => ok(json!({ "channel": { "id": param("channel"), "name": name } })),
                    None => refused("channel_not_found"),
                },
                "conversations.history" => match world.channels.get(&param("channel")) {
                    Some((_, messages)) => ok(json!({ "messages": messages, "has_more": false })),
                    None => refused("channel_not_found"),
                },
                "conversations.replies" => {
                    let ts = param("ts");
                    let Some((_, messages)) = world.channels.get(&param("channel")) else { return refused("channel_not_found") };
                    let mut thread: Vec<Value> = messages.iter().filter(|m| m["ts"] == ts.as_str() || m["thread_ts"] == ts.as_str()).cloned().collect();
                    thread.reverse();
                    ok(json!({ "messages": thread, "has_more": false }))
                }
                "chat.postMessage" => {
                    world.sent.push(json!({ "channel": body["channel"], "markdown_text": body["markdown_text"], "thread_ts": body["thread_ts"] }));
                    ok(json!({ "channel": body["channel"], "ts": format!("1790009{:03}.000100", world.sent.len()) }))
                }
                "reactions.add" | "reactions.remove" => {
                    world.reactions.push(json!({ "method": method, "channel": body["channel"], "timestamp": body["timestamp"], "name": body["name"] }));
                    ok(json!({}))
                }
                _ => Response::json(404, &json!({ "ok": false, "error": "unknown_method" })),
            }
        });
        let server = Server::start(0, handler)?;
        Ok(Slack { url: server.url.clone(), world, _server: server })
    }

    /// A person of its workspace, `id` named `name`.
    pub fn person(&self, id: &str, name: &str) {
        self.world.lock().expect("slack").people.insert(id.into(), name.into());
    }

    /// A channel, `id` named `name`, its messages as `conversations.history`
    /// answers them (newest first).
    pub fn channel(&self, id: &str, name: &str, messages: Vec<Value>) {
        self.world.lock().expect("slack").channels.insert(id.into(), (name.into(), messages));
    }

    /// What the bot sent, in order.
    pub fn sent(&self) -> Vec<Value> {
        self.world.lock().expect("slack").sent.clone()
    }

    /// Its reactions, added and removed, in order.
    pub fn reactions(&self) -> Vec<Value> {
        self.world.lock().expect("slack").reactions.clone()
    }

    /// An Events API delivery of `event`, from its workspace.
    pub fn event(event: Value) -> Value {
        let id = event["ts"].as_str().unwrap_or("0").replace('.', "");
        json!({ "token": "deprecated", "team_id": TEAM, "api_app_id": "A0E2E", "type": "event_callback", "event_id": format!("Ev{id}"), "event_time": 1_790_000_000, "event": event })
    }

    /// A DM to the bot: `text` from `user`, in their DM with it, `D<user>`.
    pub fn dm(user: &str, text: &str, ts: &str) -> Value {
        Slack::event(json!({ "type": "message", "channel_type": "im", "channel": format!("D{user}"), "user": user, "text": text, "ts": ts }))
    }

    /// A message in `channel` that mentions the bot, as `app_mention`.
    pub fn mention(channel: &str, user: &str, text: &str, ts: &str) -> Value {
        Slack::event(json!({ "type": "app_mention", "channel": channel, "user": user, "text": format!("<@{BOT_USER}> {text}"), "ts": ts }))
    }

    /// Slack's check of an app's Request URL.
    pub fn url_check(challenge: &str) -> Value {
        json!({ "token": "deprecated", "challenge": challenge, "type": "url_verification" })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What an inbox saw: signature, time, body.
    type Delivery = (Option<String>, Option<String>, Vec<u8>);

    /// A guide's workspace takes any `xoxb-` token, names itself Garden
    /// Club, knows its one person, and delivers its levers signed as the
    /// chat's `HmacDecl` reads them.
    #[test]
    fn a_guide_workspace_takes_any_bot_token_and_delivers_signed() {
        let seen: Arc<Mutex<Vec<Delivery>>> = Arc::default();
        let log = Arc::clone(&seen);
        let inbox = Server::start(0, Arc::new(move |req: &Request| {
            log.lock().unwrap().push((req.header("x-slack-signature").map(String::from), req.header("x-slack-request-timestamp").map(String::from), req.body.clone()));
            Response::json(200, &json!({}))
        }))
        .expect("inbox");
        let slack = Slack::start_guide("Garden Club", "clover").expect("fake");
        let call = |path: &str, token: &str| -> Value {
            let r = reqwest::blocking::Client::new().post(format!("{}{path}", slack.url)).header("authorization", format!("Bearer {token}")).body("{}").send().expect("answer");
            serde_json::from_slice(&r.bytes().expect("body")).expect("json")
        };
        let me = call("/api/auth.test", "xoxb-1111111111-2222222222-guidetoken");
        assert_eq!((me["ok"].clone(), me["team"].clone(), me["user"].clone()), (json!(true), json!("Garden Club"), json!("clover")), "{me}");
        assert_eq!(call("/api/auth.test", "nope")["error"], "invalid_auth");
        assert_eq!(call(&format!("/api/users.info?user={GUIDE_USER}"), "xoxb-1111111111-2222222222-guidetoken")["user"]["profile"]["display_name"], "Robin Hale");
        let lever = |path: &str| -> Value {
            let target = url::Url::parse_with_params(&format!("{}{path}", slack.url), [("url", format!("{}/api/f/x/inbox", inbox.url)), ("secret", "0123456789abcdef0123456789abcdef".to_string()), ("code", "a1b2c3d4e5f60708".to_string())]).expect("url");
            serde_json::from_slice(&reqwest::blocking::Client::new().post(target).send().expect("answer").bytes().expect("body")).expect("json")
        };
        assert_eq!(lever("/__guide/verify")["status"], 200);
        assert_eq!(lever("/__guide/dm")["status"], 200);
        let seen = seen.lock().unwrap();
        let hmac = json!({ "secret": "SLACK_SIGNING_SECRET", "header": "x-slack-signature", "prefix": "v0=", "signed": "v0:{x-slack-request-timestamp}:{body}", "fresh": "x-slack-request-timestamp", "within_s": 300 });
        let decl = fragment_core::inbox::HmacDecl::read(&hmac).expect("decl");
        for (sig, at, body) in seen.iter() {
            let want = decl.sign(b"0123456789abcdef0123456789abcdef", &|h: &str| (h == "x-slack-request-timestamp").then(|| at.clone().unwrap_or_default()), body);
            assert_eq!(sig.clone(), want, "signed as the inbox checks it");
        }
        let url_check: Value = serde_json::from_slice(&seen[0].2).unwrap();
        let dm: Value = serde_json::from_slice(&seen[1].2).unwrap();
        assert_eq!((url_check["type"].clone(), dm["event"]["text"].clone(), dm["team_id"].clone()), (json!("url_verification"), json!("pair a1b2c3d4e5f60708"), json!("T05GARDEN1")));
    }

    /// Not a guide's: the e2e's workspace answers no lever, and a guide's
    /// refuses a lever without the inbox it delivers to (and a DM without
    /// its code), as typed errors.
    #[test]
    fn the_levers_exist_only_on_a_guide_workspace_and_ask_what_they_need() {
        let post = |url: String| reqwest::blocking::Client::new().post(url).send().expect("answer").status().as_u16();
        let plain = Slack::start("xoxb-real-token-0000").expect("fake");
        assert_eq!(post(format!("{}/__guide/verify?url=http://127.0.0.1:1/x&secret=s", plain.url)), 404);
        let guide = Slack::start_guide("Garden Club", "clover").expect("fake");
        assert_eq!(post(format!("{}/__guide/verify", guide.url)), 400);
        assert_eq!(post(format!("{}/__guide/dm?url=http://127.0.0.1:1/x&secret=s", guide.url)), 400);
        assert_eq!(post(format!("{}/__guide/other?url=http://127.0.0.1:1/x&secret=s", guide.url)), 404);
    }
}
