//! Telegram's Bot API, for the Telegram connector's lane (templates/telegram):
//! `getMe`, `setWebhook`, `sendMessage`, `sendRichMessage`, `sendChatAction`
//! and `getFile` at `/bot<token>/<method>`, and a file's bytes at
//! `/file/bot<token>/<path>`, each refused (401) for any token but its bot's. It keeps the webhook its
//! bot was given (its URL and `secret_token`: a lane delivers updates there
//! as Telegram would, the secret in its header), and records each message
//! the bot sent and each chat action, with how many messages it had sent
//! before it. A lane gives it files (`file`), which `getFile` names by
//! their path and the file route serves as Telegram does, every one
//! `application/octet-stream`; one too big for a bot (`too_big`) `getFile`
//! refuses as Telegram does past its 20 MB. It counts what was asked of
//! each.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::http::{Handler, Request, Response, Server};

/// The bot's id and username, as `getMe` answers them.
pub const BOT_ID: i64 = 7_001_000;
pub const BOT_USERNAME: &str = "e2e_fragment_bot";

#[derive(Default)]
struct World {
    /// The webhook's URL and `secret_token`, as `setWebhook` set them last.
    webhook: Option<(String, String)>,
    /// What the bot sent: `{chat_id, text}`.
    sent: Vec<Value>,
    /// Its chat actions: `{chat_id, action, after}`, `after` how many
    /// messages it had sent before it.
    actions: Vec<Value>,
    /// Its files by `file_id`: their path and bytes, none for one too big
    /// for a bot.
    files: BTreeMap<String, (String, Option<Vec<u8>>)>,
    /// `getFile` asks, by `file_id`, and downloads, by path.
    file_asks: BTreeMap<String, usize>,
    downloads: BTreeMap<String, usize>,
}

pub struct Telegram {
    pub url: String,
    world: Arc<Mutex<World>>,
    _server: Server,
}

fn answer(result: Value) -> Response {
    Response::json(200, &json!({ "ok": true, "result": result }))
}

impl Telegram {
    /// Its bot's token is `token`.
    pub fn start(token: &str) -> std::io::Result<Telegram> {
        let world: Arc<Mutex<World>> = Arc::default();
        let w = Arc::clone(&world);
        let prefix = format!("/bot{token}/");
        let files = format!("/file/bot{token}/");
        let handler: Handler = Arc::new(move |req: &Request| {
            if let Some(path) = req.path.strip_prefix(&files) {
                let mut world = w.lock().expect("telegram");
                *world.downloads.entry(path.to_string()).or_default() += 1;
                let found = world.files.values().find(|(p, _)| p == path).and_then(|(_, b)| b.clone());
                return match found {
                    Some(bytes) => Response::bytes(200, "application/octet-stream", bytes),
                    None => Response::json(404, &json!({ "ok": false, "error_code": 404, "description": "Not Found" })),
                };
            }
            let Some(method) = req.path.strip_prefix(&prefix) else {
                return Response::json(401, &json!({ "ok": false, "error_code": 401, "description": "Unauthorized" }));
            };
            let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
            let param = |k: &str| req.query.get(k).cloned().or_else(|| body[k].as_str().map(str::to_string));
            match method {
                "getMe" => answer(json!({ "id": BOT_ID, "is_bot": true, "first_name": "Fragment", "username": BOT_USERNAME })),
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
                "sendRichMessage" => {
                    let text = body["rich_message"]["markdown"].clone();
                    let sent = json!({ "chat_id": body["chat_id"], "text": text, "rich_message": body["rich_message"] });
                    let mut world = w.lock().expect("telegram");
                    world.sent.push(sent);
                    answer(json!({ "message_id": world.sent.len() }))
                }
                "getFile" => {
                    let id = param("file_id").unwrap_or_default();
                    let mut world = w.lock().expect("telegram");
                    *world.file_asks.entry(id.clone()).or_default() += 1;
                    match world.files.get(&id) {
                        Some((path, Some(bytes))) => answer(json!({ "file_id": id, "file_unique_id": format!("u-{id}"), "file_size": bytes.len(), "file_path": path })),
                        Some((_, None)) => Response::json(400, &json!({ "ok": false, "error_code": 400, "description": "Bad Request: file is too big" })),
                        None => Response::json(400, &json!({ "ok": false, "error_code": 400, "description": "Bad Request: invalid file_id" })),
                    }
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

    /// A file its bot may fetch: `file_id`, at `path`, these bytes.
    pub fn file(&self, id: &str, path: &str, bytes: &[u8]) {
        self.world.lock().expect("telegram").files.insert(id.into(), (path.into(), Some(bytes.to_vec())));
    }

    /// A file past what Telegram hands a bot: `getFile` refuses it.
    pub fn too_big(&self, id: &str) {
        self.world.lock().expect("telegram").files.insert(id.into(), (format!("documents/{id}"), None));
    }

    /// How many times `getFile` was asked for `file_id`.
    pub fn file_asks(&self, id: &str) -> usize {
        self.world.lock().expect("telegram").file_asks.get(id).copied().unwrap_or(0)
    }

    /// How many times the file at `path` was downloaded.
    pub fn downloads(&self, path: &str) -> usize {
        self.world.lock().expect("telegram").downloads.get(path).copied().unwrap_or(0)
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

    /// A direct message carrying a file, as an update: `media` is the
    /// message's own fields (`photo`, `document`, …), with `caption` if
    /// one is given.
    pub fn media(update_id: i64, from: i64, name: &str, media: Value, caption: Option<&str>) -> Value {
        let mut message = json!({
            "message_id": update_id, "date": 1_790_000_000,
            "from": { "id": from, "is_bot": false, "first_name": name },
            "chat": { "id": from, "type": "private", "first_name": name },
        });
        for (k, v) in media.as_object().into_iter().flatten() {
            message[k] = v.clone();
        }
        if let Some(c) = caption {
            message["caption"] = json!(c);
        }
        json!({ "update_id": update_id, "message": message })
    }
}
