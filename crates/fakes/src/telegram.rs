//! Telegram's Bot API, for the Telegram connector's lane (templates/telegram):
//! `getMe`, `setWebhook`, `sendMessage` and `sendChatAction` at
//! `/bot<token>/<method>`, each refused (401) for any token but its bot's.
//! It keeps the webhook its bot was given (its URL and `secret_token`: a
//! lane delivers updates there as Telegram would, the secret in its
//! header), and records each message the bot sent and each chat action,
//! with how many messages it had sent before it.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::http::{Handler, Request, Response, Server};

/// The bot's id and username, as `getMe` answers them.
pub const BOT_ID: i64 = 7_001_000;
pub const BOT_USERNAME: &str = "e2e_fragment_bot";
/// Guide-capture stand-in (interim, dev only, FRAGMENT_DEV_GUIDE_PROVIDERS): fictional data for tutorial captures; replace with FIN-1137 scenario deploys.
/// The Telegram user a guide's pairing comes from unless the lever names one.
pub const GUIDE_USER: i64 = 6_100_200;

#[derive(Default)]
struct World {
    /// The webhook's URL and `secret_token`, as `setWebhook` set them last.
    webhook: Option<(String, String)>,
    /// What the bot sent: `{chat_id, text}`.
    sent: Vec<Value>,
    /// Its chat actions: `{chat_id, action, after}`, `after` how many
    /// messages it had sent before it.
    actions: Vec<Value>,
}

/// Guide-capture stand-in (interim, dev only, FRAGMENT_DEV_GUIDE_PROVIDERS): fictional data for tutorial captures; replace with FIN-1137 scenario deploys.
/// The bot a guide capture's fake answers for, and how it takes a token.
struct Bot {
    /// The one token it takes; none: any `<id>:<secret>` (a guide's pasted one).
    token: Option<String>,
    first_name: String,
    username: String,
}

pub struct Telegram {
    pub url: String,
    world: Arc<Mutex<World>>,
    _server: Server,
}

fn answer(result: Value) -> Response {
    Response::json(200, &json!({ "ok": true, "result": result }))
}

/// Guide-capture stand-in (interim, dev only, FRAGMENT_DEV_GUIDE_PROVIDERS): fictional data for tutorial captures; replace with FIN-1137 scenario deploys.
/// The pairing link's Start, as Telegram delivers it (`start_guide`).
fn start_pairing(world: &Mutex<World>, req: &Request) -> Response {
    let nonce = req.query.get("nonce").cloned().unwrap_or_default();
    let user = req.query.get("user").and_then(|u| u.parse::<i64>().ok()).unwrap_or(GUIDE_USER);
    let name = req.query.get("name").cloned().unwrap_or_else(|| "Robin".into());
    let Some((url, secret)) = world.lock().expect("telegram").webhook.clone() else {
        return Response::json(409, &json!({ "ok": false, "description": "no webhook: connect the bot first" }));
    };
    let update = Telegram::message(1, user, &name, &format!("/start {nonce}"));
    match crate::http::post(&url, &[("content-type", "application/json"), ("x-telegram-bot-api-secret-token", &secret)], update.to_string().as_bytes()) {
        Ok(status) => Response::json(200, &json!({ "ok": true, "delivered_to": url, "status": status })),
        Err(why) => Response::json(502, &json!({ "ok": false, "description": why })),
    }
}

impl Telegram {
    /// Its bot's token is `token`.
    pub fn start(token: &str) -> std::io::Result<Telegram> {
        Telegram::serve(Bot { token: Some(token.into()), first_name: "Fragment".into(), username: BOT_USERNAME.into() })
    }

    /// Guide-capture stand-in (interim, dev only, FRAGMENT_DEV_GUIDE_PROVIDERS): fictional data for tutorial captures; replace with FIN-1137 scenario deploys.
    /// A guide capture's: a fictional bot (`first_name`, `@username`) that
    /// takes any token shaped as BotFather's (`<digits>:<secret>`), whichever
    /// a person pastes, and `POST /__guide/start?nonce=<hex>&user=<id>
    /// &name=<first name>` (its levers: Telegram is not a person) delivers
    /// that person's `/start <nonce>` to the webhook the platform set, as
    /// Telegram does when the pairing link is opened and Start tapped.
    pub fn start_guide(first_name: &str, username: &str) -> std::io::Result<Telegram> {
        Telegram::serve(Bot { token: None, first_name: first_name.into(), username: username.into() })
    }

    fn serve(bot: Bot) -> std::io::Result<Telegram> {
        let world: Arc<Mutex<World>> = Arc::default();
        let w = Arc::clone(&world);
        let handler: Handler = Arc::new(move |req: &Request| {
            if req.method == "POST" && req.path == "/__guide/start" && bot.token.is_none() {
                return start_pairing(&w, req);
            }
            let method = req.path.strip_prefix("/bot").and_then(|rest| rest.split_once('/')).filter(|(token, _)| match &bot.token {
                Some(only) => token == only,
                None => token.split_once(':').is_some_and(|(id, secret)| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) && !secret.is_empty()),
            });
            let Some((_, method)) = method else {
                return Response::json(401, &json!({ "ok": false, "error_code": 401, "description": "Unauthorized" }));
            };
            let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
            let param = |k: &str| req.query.get(k).cloned().or_else(|| body[k].as_str().map(str::to_string));
            match method {
                "getMe" => answer(json!({ "id": BOT_ID, "is_bot": true, "first_name": bot.first_name, "username": bot.username })),
                "setWebhook" => {
                    let (Some(url), Some(secret)) = (param("url"), param("secret_token")) else {
                        return Response::json(400, &json!({ "ok": false, "description": "Bad Request: url and secret_token" }));
                    };
                    w.lock().expect("telegram").webhook = Some((url, secret));
                    answer(json!(true))
                }
                "sendMessage" => {
                    let sent = json!({ "chat_id": body["chat_id"], "text": body["text"] });
                    let mut world = w.lock().expect("telegram");
                    world.sent.push(sent);
                    answer(json!({ "message_id": world.sent.len() }))
                }
                "sendChatAction" => {
                    let mut world = w.lock().expect("telegram");
                    let after = world.sent.len();
                    world.actions.push(json!({ "chat_id": body["chat_id"], "action": body["action"], "after": after }));
                    answer(json!(true))
                }
                _ => Response::json(404, &json!({ "ok": false, "description": "Not Found" })),
            }
        });
        let server = Server::start(0, handler)?;
        Ok(Telegram { url: server.url.clone(), world, _server: server })
    }

    /// The webhook its bot was given last: its URL and secret.
    pub fn webhook(&self) -> Option<(String, String)> {
        self.world.lock().expect("telegram").webhook.clone()
    }

    /// What the bot sent, in order.
    pub fn sent(&self) -> Vec<Value> {
        self.world.lock().expect("telegram").sent.clone()
    }

    /// Its chat actions, in order: `{chat_id, action, after}`.
    pub fn actions(&self) -> Vec<Value> {
        self.world.lock().expect("telegram").actions.clone()
    }

    /// A direct message, as an update: `text` from user `from`, in its
    /// private chat with the bot (whose id is the user's).
    pub fn message(update_id: i64, from: i64, name: &str, text: &str) -> Value {
        json!({ "update_id": update_id, "message": {
            "message_id": update_id, "date": 1_790_000_000,
            "from": { "id": from, "is_bot": false, "first_name": name },
            "chat": { "id": from, "type": "private", "first_name": name },
            "text": text,
        } })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What an inbox saw: its secret header, and its body.
    type Delivery = (Option<String>, Vec<u8>);

    fn call(h: &Handler, method: &str, target: &str, body: &[u8]) -> Value {
        serde_json::from_slice(&h(&Request::new(method, target, &[], body)).body).unwrap_or(Value::Null)
    }

    /// A guide's bot answers `getMe` for any token of BotFather's shape and
    /// no other; a webhook is kept; its Start lever delivers `/start <nonce>`
    /// to it with the secret in its header (a server of this test's own).
    #[test]
    fn a_guide_bot_takes_any_token_and_delivers_a_start() {
        let seen: Arc<Mutex<Vec<Delivery>>> = Arc::default();
        let log = Arc::clone(&seen);
        let inbox = Server::start(0, Arc::new(move |req: &Request| {
            log.lock().unwrap().push((req.header("x-telegram-bot-api-secret-token").map(String::from), req.body.clone()));
            Response::json(200, &json!({}))
        }))
        .expect("inbox");
        let tg = Telegram::start_guide("Clover Garden", "CloverGardenBot").expect("fake");
        assert!(tg.webhook().is_none());
        // the handler directly (the server is the same one)
        let h: Handler = {
            let world = Arc::clone(&tg.world);
            Arc::new(move |req: &Request| start_pairing(&world, req))
        };
        assert_eq!(call(&h, "POST", "/__guide/start?nonce=ab", b"")["ok"], false);
        let me = |token: &str| {
            let r = crate::http::post(&format!("{}/bot{token}/getMe", tg.url), &[], b"");
            r.expect("answered")
        };
        assert_eq!(me("123456:AA-guide_token"), 200);
        assert_eq!(me("not-a-token"), 401);
        tg.world.lock().unwrap().webhook = Some((format!("{}/api/f/x/inbox", inbox.url), "hook-secret".into()));
        let delivered = call(&h, "POST", "/__guide/start?nonce=0123456789abcdef0123456789abcdef&name=Robin", b"");
        assert_eq!((delivered["ok"].clone(), delivered["status"].clone()), (json!(true), json!(200)), "{delivered}");
        let seen = seen.lock().unwrap();
        let body: Value = serde_json::from_slice(&seen[0].1).unwrap();
        assert_eq!((seen[0].0.as_deref(), body["message"]["text"].as_str()), (Some("hook-secret"), Some("/start 0123456789abcdef0123456789abcdef")));
        assert_eq!(body["message"]["from"]["first_name"], "Robin");
    }

    /// Not a guide's: the e2e's bot answers no lever, and takes its one token
    /// alone (the levers are reachable only through `start_guide`).
    #[test]
    fn the_levers_exist_only_on_a_guide_bot() {
        let tg = Telegram::start("111:real").expect("fake");
        let r = |path: &str| crate::http::post(&format!("{}{path}", tg.url), &[], b"").expect("answered");
        assert_ne!(r("/__guide/start?nonce=ab"), 200);
        assert_ne!(r("/bot222:other/getMe"), 200);
        assert_eq!(r("/bot111:real/getMe"), 200);
    }
}
