//! Telegram's Bot API, for the Telegram connector's lane (templates/telegram):
//! `getMe`, `setWebhook`, `getWebhookInfo`, `sendMessage` (its inline keyboard kept),
//! `sendRichMessage`, `sendChatAction`, `setMyCommands`,
//! `answerCallbackQuery`, `editMessageReplyMarkup`, `getFile`, and
//! `sendDocument`, `sendPhoto`, `sendVoice` and `sendAudio` (an upload: a
//! `multipart/form-data` body, its file one part, as Telegram takes one)
//! at `/bot<token>/<method>`, and a file's bytes at
//! `/file/bot<token>/<path>`, each refused (401) for any token but its bot's. It keeps the webhook its
//! bot was given (its URL and `secret_token`: a lane delivers updates there
//! as Telegram would, the secret in its header; and the updates it asked
//! for, `allowed_updates`), and records each message the bot sent, with
//! the id Telegram gave it (from `SENT_IDS`, apart from the ids of the
//! messages a lane delivers, as one chat's ids are), and each chat action,
//! with how many messages it had sent before it. A lane gives it files (`file`), which `getFile` names by
//! their path and the file route serves as Telegram does, every one
//! `application/octet-stream`; one too big for a bot (`too_big`) `getFile`
//! refuses as Telegram does past its 20 MB. It counts what was asked of
//! each, and keeps each file the bot sent (`uploads`), the bot's `/` menu
//! (`commands`), each tap answered (`answers`) and each keyboard taken off
//! a message (`unbuttoned`). A lane taps a button as Telegram delivers a
//! tap (`tap`).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::http::{Handler, Request, Response, Server};

/// The bot's id and username, as `getMe` answers them.
pub const BOT_ID: i64 = 7_001_000;
pub const BOT_USERNAME: &str = "e2e_fragment_bot";

/// The first id of a message the bot sends: a chat's messages share one
/// count in Telegram, so the bot's never take an id a lane's update does.
pub const SENT_IDS: i64 = 20_000;

#[derive(Default)]
struct World {
    /// The webhook's URL and `secret_token`, as `setWebhook` set them last.
    webhook: Option<(String, String)>,
    /// The update types its webhook takes, as `setWebhook` set them last.
    allowed: Option<Value>,
    /// How many times `setWebhook` was called.
    hooks: usize,
    /// The bot's `/` menu, as `setMyCommands` set it last.
    commands: Option<Value>,
    /// Taps answered (`answerCallbackQuery`): `{callback_query_id, text}`.
    answers: Vec<Value>,
    /// Keyboards taken off (`editMessageReplyMarkup`): `{chat_id,
    /// message_id, reply_markup}`.
    unbuttoned: Vec<Value>,
    /// What the bot sent: `{chat_id, text, message_id}`, with `reply_to`,
    /// the message it answers (`reply_parameters`), and its `reply_markup`
    /// (an inline keyboard), each when it has one.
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
    /// The files the bot sent, in order.
    uploads: Vec<Upload>,
}

/// A file the bot sent (`sendDocument`, `sendPhoto`, `sendVoice`,
/// `sendAudio`), as its form carried it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upload {
    pub method: String,
    /// Its form's `chat_id`.
    pub chat_id: String,
    /// Its file's part: its field, its file name and type, its bytes.
    pub field: String,
    pub name: Option<String>,
    pub content_type: Option<String>,
    pub bytes: Vec<u8>,
    /// The request said its whole length (`content-length`), and it was so:
    /// a body sent with its length, not in chunks.
    pub with_length: bool,
}

/// An upload's form, read as Telegram reads one: its `chat_id`, and the
/// part named `field` that is a file; else why not, as Telegram says it.
fn upload(req: &Request, method: &str, field: &str) -> Result<Upload, &'static str> {
    use fragment_core::multipart;
    let boundary = multipart::boundary(req.header("content-type").unwrap_or_default()).map_err(|_| "Bad Request: an upload is multipart/form-data")?;
    let parts = multipart::parts(&req.body, &boundary).map_err(|_| "Bad Request: the form is malformed")?;
    let chat_id = parts.iter().find(|p| p.name == "chat_id" && p.filename.is_none()).map(|p| String::from_utf8_lossy(p.data).into_owned()).ok_or("Bad Request: chat_id is empty")?;
    let file = parts.iter().find(|p| p.name == field && p.filename.is_some()).ok_or(match field {
        "photo" => "Bad Request: there is no photo in the request",
        "voice" => "Bad Request: there is no voice in the request",
        "audio" => "Bad Request: there is no audio in the request",
        _ => "Bad Request: there is no document in the request",
    })?;
    let with_length = req.header("content-length").and_then(|l| l.parse::<usize>().ok()) == Some(req.body.len());
    Ok(Upload { method: method.into(), chat_id, field: field.into(), name: file.filename.clone(), content_type: file.content_type.clone(), bytes: file.data.to_vec(), with_length })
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
                    let mut world = w.lock().expect("telegram");
                    world.webhook = Some((url, secret));
                    world.allowed = param("allowed_updates").and_then(|a| serde_json::from_str(&a).ok());
                    world.hooks += 1;
                    answer(json!(true))
                }
                // as Telegram answers it: its URL ("" for none) and the
                // update types it takes, never its secret
                "getWebhookInfo" => {
                    let world = w.lock().expect("telegram");
                    let url = world.webhook.as_ref().map(|(u, _)| u.clone()).unwrap_or_default();
                    let mut info = json!({ "url": url, "has_custom_certificate": false, "pending_update_count": 0 });
                    if let Some(a) = &world.allowed {
                        info["allowed_updates"] = a.clone();
                    }
                    answer(info)
                }
                "sendMessage" => {
                    let mut world = w.lock().expect("telegram");
                    let id = SENT_IDS + world.sent.len() as i64;
                    let mut sent = json!({ "chat_id": body["chat_id"], "text": body["text"], "message_id": id });
                    if !body["reply_parameters"]["message_id"].is_null() {
                        sent["reply_to"] = body["reply_parameters"]["message_id"].clone();
                    }
                    if !body["reply_markup"].is_null() {
                        sent["reply_markup"] = body["reply_markup"].clone();
                    }
                    world.sent.push(sent);
                    answer(json!({ "message_id": id }))
                }
                "sendRichMessage" => {
                    let text = body["rich_message"]["markdown"].clone();
                    let mut world = w.lock().expect("telegram");
                    let id = SENT_IDS + world.sent.len() as i64;
                    let mut sent = json!({ "chat_id": body["chat_id"], "text": text, "rich_message": body["rich_message"], "message_id": id });
                    if !body["reply_parameters"]["message_id"].is_null() {
                        sent["reply_to"] = body["reply_parameters"]["message_id"].clone();
                    }
                    world.sent.push(sent);
                    answer(json!({ "message_id": id }))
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
                "sendDocument" | "sendPhoto" | "sendVoice" | "sendAudio" => {
                    let field = match method {
                        "sendPhoto" => "photo",
                        "sendVoice" => "voice",
                        "sendAudio" => "audio",
                        _ => "document",
                    };
                    match upload(req, method, field) {
                        Ok(up) => {
                            let mut world = w.lock().expect("telegram");
                            world.uploads.push(up);
                            answer(json!({ "message_id": 10_000 + world.uploads.len() }))
                        }
                        Err(why) => Response::json(400, &json!({ "ok": false, "error_code": 400, "description": why })),
                    }
                }
                "setMyCommands" => {
                    w.lock().expect("telegram").commands = Some(body["commands"].clone());
                    answer(json!(true))
                }
                "answerCallbackQuery" => {
                    w.lock().expect("telegram").answers.push(json!({ "callback_query_id": body["callback_query_id"], "text": body["text"] }));
                    answer(json!(true))
                }
                "editMessageReplyMarkup" => {
                    let mut world = w.lock().expect("telegram");
                    if !world.sent.iter().any(|m| m["message_id"] == body["message_id"]) {
                        return Response::json(400, &json!({ "ok": false, "error_code": 400, "description": "Bad Request: message to edit not found" }));
                    }
                    world.unbuttoned.push(json!({ "chat_id": body["chat_id"], "message_id": body["message_id"], "reply_markup": body["reply_markup"] }));
                    answer(json!({ "message_id": body["message_id"] }))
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

    /// The update types its webhook was told to take last.
    pub fn allowed(&self) -> Option<Value> {
        self.world.lock().expect("telegram").allowed.clone()
    }

    /// Its webhook taking `allowed` alone, as a release before set it (a
    /// lane's connection made before, its URL and secret as they are).
    pub fn as_before(&self, allowed: Value) {
        self.world.lock().expect("telegram").allowed = Some(allowed);
    }

    /// How many times its webhook was set (`setWebhook`).
    pub fn hooks(&self) -> usize {
        self.world.lock().expect("telegram").hooks
    }

    /// The bot's `/` menu, as `setMyCommands` set it last.
    pub fn commands(&self) -> Option<Value> {
        self.world.lock().expect("telegram").commands.clone()
    }

    /// The taps answered, in order: `{callback_query_id, text}`.
    pub fn answers(&self) -> Vec<Value> {
        self.world.lock().expect("telegram").answers.clone()
    }

    /// The keyboards taken off its messages, in order.
    pub fn unbuttoned(&self) -> Vec<Value> {
        self.world.lock().expect("telegram").unbuttoned.clone()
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

    /// The files the bot sent, in order.
    pub fn uploads(&self) -> Vec<Upload> {
        self.world.lock().expect("telegram").uploads.clone()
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

    /// Its sender's edit of their direct message `message_id`, as an
    /// update (`edited_message`): its text now `text`.
    pub fn edited(update_id: i64, from: i64, name: &str, message_id: i64, text: &str) -> Value {
        json!({ "update_id": update_id, "edited_message": {
            "message_id": message_id, "date": 1_790_000_000, "edit_date": 1_790_000_060,
            "from": { "id": from, "is_bot": false, "first_name": name },
            "chat": { "id": from, "type": "private", "first_name": name },
            "text": text,
        } })
    }

    /// A tap on a button of the bot's message `message`, as an update:
    /// from user `from`, in its private chat with the bot, its button's
    /// `callback_data` `data`.
    pub fn tap(update_id: i64, from: i64, name: &str, message: i64, data: &str) -> Value {
        json!({ "update_id": update_id, "callback_query": {
            "id": format!("cq-{update_id}"),
            "from": { "id": from, "is_bot": false, "first_name": name },
            "message": { "message_id": message, "date": 1_790_000_000, "chat": { "id": from, "type": "private", "first_name": name } },
            "chat_instance": "e2e",
            "data": data,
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

#[cfg(test)]
mod tests {
    use super::*;
    use fragment_core::multipart::{form, Field};

    /// Valid: an upload is kept as its form carried it, its bytes whole;
    /// invalid: one with no file of its method's field, or no form, is
    /// refused as Telegram refuses it, and keeps nothing.
    #[test]
    fn an_upload_is_kept_as_its_form_carried_it() {
        let tg = Telegram::start("t0k").unwrap();
        let bytes = b"%PDF\r\n--b\r\n\x00".to_vec();
        let body = form("fragment-1", &[Field { name: "chat_id", filename: None, content_type: None, data: b"42" }, Field { name: "document", filename: Some("r\u{e9}sum\u{e9}.pdf"), content_type: Some("application/pdf"), data: &bytes }]).unwrap();
        let send = |method: &str, body: &[u8], kind: &str| crate::http::post(&format!("{}/bott0k/{method}", tg.url), &[("content-type", kind)], body).unwrap();
        assert_eq!(send("sendDocument", &body, "multipart/form-data; boundary=fragment-1"), 200);
        assert_eq!(tg.uploads(), [Upload { method: "sendDocument".into(), chat_id: "42".into(), field: "document".into(), name: Some("r\u{e9}sum\u{e9}.pdf".into()), content_type: Some("application/pdf".into()), bytes, with_length: true }]);
        assert_eq!(send("sendPhoto", &body, "multipart/form-data; boundary=fragment-1"), 400, "a photo's field is `photo`");
        assert_eq!(send("sendVoice", &body, "multipart/form-data; boundary=fragment-1"), 400, "a voice message's field is `voice`");
        assert_eq!(send("sendAudio", &body, "multipart/form-data; boundary=fragment-1"), 400, "an audio file's field is `audio`");
        assert_eq!(send("sendDocument", b"{\"chat_id\":42}", "application/json"), 400, "an upload is a form");
        assert_eq!(tg.uploads().len(), 1);
        let voice = form("fragment-2", &[Field { name: "chat_id", filename: None, content_type: None, data: b"42" }, Field { name: "voice", filename: Some("speech.ogg"), content_type: Some("audio/ogg"), data: b"OggS" }]).unwrap();
        assert_eq!(send("sendVoice", &voice, "multipart/form-data; boundary=fragment-2"), 200);
        assert_eq!(send("sendAudio", &voice, "multipart/form-data; boundary=fragment-2"), 400, "an audio file's field is `audio`, not `voice`");
        let up = tg.uploads().pop().unwrap();
        assert_eq!((up.method.as_str(), up.field.as_str(), up.name.as_deref(), up.content_type.as_deref(), up.bytes.as_slice()), ("sendVoice", "voice", Some("speech.ogg"), Some("audio/ogg"), b"OggS".as_slice()));
        assert_eq!(tg.uploads().len(), 2);
    }

    /// Valid: a message's keyboard, the bot's menu and a tap's answer are
    /// kept as sent, and a keyboard comes off a message the bot sent;
    /// invalid: one off a message it never sent is refused as Telegram
    /// refuses it, and keeps nothing.
    #[test]
    fn keyboards_menus_and_taps_are_kept_as_sent() {
        let tg = Telegram::start("t0k").unwrap();
        let send = |method: &str, body: Value| crate::http::post(&format!("{}/bott0k/{method}", tg.url), &[("content-type", "application/json")], body.to_string().as_bytes()).unwrap();
        let keyboard = json!({ "inline_keyboard": [[{ "text": "Allow once", "callback_data": "q:1:0" }]] });
        assert_eq!(send("sendMessage", json!({ "chat_id": 42, "text": "Run it?", "reply_markup": keyboard })), 200);
        assert_eq!(send("sendMessage", json!({ "chat_id": 42, "text": "plain" })), 200);
        assert_eq!(tg.sent(), [json!({ "chat_id": 42, "text": "Run it?", "message_id": SENT_IDS, "reply_markup": keyboard }), json!({ "chat_id": 42, "text": "plain", "message_id": SENT_IDS + 1 })]);
        assert_eq!(send("setMyCommands", json!({ "commands": [{ "command": "usage", "description": "Usage" }] })), 200);
        assert_eq!(tg.commands(), Some(json!([{ "command": "usage", "description": "Usage" }])));
        assert_eq!(send("answerCallbackQuery", json!({ "callback_query_id": "cq-1", "text": "Sent" })), 200);
        assert_eq!(tg.answers(), [json!({ "callback_query_id": "cq-1", "text": "Sent" })]);
        let off = json!({ "inline_keyboard": [] });
        assert_eq!(send("editMessageReplyMarkup", json!({ "chat_id": 42, "message_id": SENT_IDS, "reply_markup": off })), 200);
        assert_eq!(send("editMessageReplyMarkup", json!({ "chat_id": 42, "message_id": 9, "reply_markup": off })), 400);
        assert_eq!(tg.unbuttoned(), [json!({ "chat_id": 42, "message_id": SENT_IDS, "reply_markup": off })]);
        assert_eq!(Telegram::tap(5, 42, "Paul", 1, "q:1:0")["callback_query"]["data"], "q:1:0");
        // an answer to a message is kept with the message it answers, its
        // keyboard too; a rich message's the same
        let answer = json!({ "message_id": 7, "allow_sending_without_reply": true });
        assert_eq!(send("sendMessage", json!({ "chat_id": 42, "text": "Yes.", "reply_parameters": answer, "reply_markup": keyboard })), 200);
        assert_eq!(send("sendRichMessage", json!({ "chat_id": 42, "rich_message": { "markdown": "**Yes.**" }, "reply_parameters": answer })), 200);
        assert_eq!(tg.sent()[2..], [json!({ "chat_id": 42, "text": "Yes.", "message_id": SENT_IDS + 2, "reply_to": 7, "reply_markup": keyboard }), json!({ "chat_id": 42, "text": "**Yes.**", "rich_message": { "markdown": "**Yes.**" }, "message_id": SENT_IDS + 3, "reply_to": 7 })]);
    }

    /// Valid: `getWebhookInfo` says the webhook's URL and update types as
    /// `setWebhook` set them, never its secret, and counts each set;
    /// invalid: none set is an empty URL, as Telegram says it.
    #[test]
    fn a_webhook_is_said_without_its_secret() {
        let tg = Telegram::start("t0k").unwrap();
        let get = |method: &str, query: &str| {
            let r = reqwest::blocking::get(format!("{}/bott0k/{method}{query}", tg.url)).unwrap();
            (r.status().as_u16(), serde_json::from_str::<Value>(&r.text().unwrap()).unwrap())
        };
        assert_eq!(get("getWebhookInfo", "").1["result"]["url"], "");
        assert_eq!(get("setWebhook", "?url=https%3A%2F%2Fa.example%2Fin&secret_token=s3cret&allowed_updates=%5B%22message%22%5D").0, 200);
        let (status, info) = get("getWebhookInfo", "");
        assert_eq!(status, 200);
        assert_eq!(info["result"]["url"], "https://a.example/in");
        assert_eq!(info["result"]["allowed_updates"], json!(["message"]));
        assert!(!info.to_string().contains("s3cret"), "never its secret");
        assert_eq!(tg.hooks(), 1);
    }
}
