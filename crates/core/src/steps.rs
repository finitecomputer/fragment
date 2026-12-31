//! A job's steps (docs/api.md, Jobs): what a job's body asks the platform
//! to do next, as platform.mjs names it (`{kind, args}`), the Workflow
//! carries it (cell/entry.mjs), and the supervisor performs it
//! (cell/src/jobs.rs, ai.rs). `Step` is the one list of step kinds. The
//! args come from the app's realm, so a step that does not decode is the
//! job's failure (it may catch it), never a default.

use std::collections::BTreeMap;

use serde::de::value::SeqDeserializer;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::effects::FileContent;

/// One step, decoded from its kind and args (`Step::from_parts`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "args")]
pub enum Step {
    /// `job.call(op, input)`: an operation of this fragment, as the run's principal.
    #[serde(rename = "call")]
    Call { op: String, input: Value },
    /// `job.fetch(url, init)`: the fragment's one way out.
    #[serde(rename = "fetch")]
    Fetch(Fetch),
    /// `job.publish(channel, body, kind)`.
    #[serde(rename = "publish")]
    Publish { channel: String, kind: String, body: Value },
    /// `job.push(who, payload)`.
    #[serde(rename = "push")]
    Push { who: String, payload: Value },
    /// `job.sleep(…)`: the Workflow sleeps itself (entry.mjs); the
    /// supervisor never performs one.
    #[serde(rename = "sleep")]
    Sleep { ms: u64 },
    #[serde(rename = "files.read")]
    FilesRead { path: String },
    #[serde(rename = "files.list")]
    FilesList { prefix: String },
    #[serde(rename = "files.stat")]
    FilesStat { path: String },
    #[serde(rename = "files.write")]
    FilesWrite(FileWrite),
    #[serde(rename = "files.write_blob")]
    FilesWriteBlob(BlobWrite),
    /// `job.files.writeBatch(writes)`: up to `FILE_WRITES_MAX` files in one commit to `main`,
    /// with per-file optional `expect` compare-and-swap checks.
    #[serde(rename = "files.write_batch")]
    FilesWriteBatch { writes: Vec<FileWrite> },
    #[serde(rename = "files.remove")]
    FilesRemove {
        path: String,
        /// As `FileWrite::expect`.
        #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
        expect: Option<Option<String>>,
    },
    #[serde(rename = "ai.text")]
    AiText(AiText),
    #[serde(rename = "ai.decide")]
    /// `job.ai.decide`: its request as the job gave it, read (and refused,
    /// typed) by `crate::decide::bound`.
    AiDecide(Value),
    #[serde(rename = "ai.image")]
    AiImage(AiImage),
    #[serde(rename = "ai.video")]
    AiVideo(AiVideo),
    /// `job.members()`: the fragment's members, as its page's `__members`
    /// lists them (the first added first).
    #[serde(rename = "members")]
    Members {},
    /// `job.people(ids)`: names for identities, as its page's `__people`
    /// answers (at most `PEOPLE_MAX`).
    #[serde(rename = "people")]
    People { ids: Vec<String> },
    /// `job.presence()`: who is here now, as its pages' presence lists
    /// hold them (`{id, principal, data}`, one a socket that shares any).
    #[serde(rename = "presence")]
    Presence {},
    /// `job.read(fragment, op, input)` (FIN-615, PR 16b): another
    /// fragment's query, asked as this app's viewer, its owner, while the
    /// app is theirs alone: its answer's `result`.
    #[serde(rename = "read")]
    Read { fragment: String, op: String, input: Value },
    /// `job.invoke(fragment, op, input, { wait? })` (FIN-1121): another
    /// fragment's operation, asked as this fragment's owner under an explicit
    /// per-target grant (`call_grants`) while this fragment is theirs alone.
    /// Works from background cron/trigger runs as well as direct calls.
    #[serde(rename = "invoke")]
    Invoke {
        fragment: String,
        op: String,
        input: Value,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        wait: bool,
    },
}

/// The identities one `job.people` step names: a page's `__people` limit.
pub const PEOPLE_MAX: usize = 64;

/// `job.fetch`'s request. Header values may name secrets as `{{NAME}}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fetch {
    pub url: String,
    /// As the job gave it (the supervisor accepts the usual methods in any case).
    pub method: String,
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// One of its fragment's blobs sent (`{blob: <sha256>}`), as the body
    /// or as `form`'s file. Who may move a file out or in is one rule
    /// (cell/src/jobs.rs `step_fetch`): a connector to or from its own
    /// door, or an open hosted door with its vendor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob: Option<String>,
    /// `blob` sent as the one file of a multipart form, after its text
    /// fields (`Form::around`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<Form>,
    /// The answer's body kept as one of its fragment's blobs (`{keep:
    /// true}`): a connector's own door's answer, or an open hosted door's
    /// GET of a file its owner sent through it (cell/src/jobs.rs).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep: bool,
    /// The type a kept file is served as (`{keep: true, type}`), when it
    /// is passive media (`blob::served_type`): what its owner's message
    /// said it is, where the answer's own type says nothing (Telegram
    /// serves every file as `application/octet-stream`).
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub kept_type: Option<String>,
}

/// A multipart form a fetch sends (`job.fetch(url, {form: {<field>: <text>,
/// <field>: {blob, name, type}}})`, platform.mjs): its text fields, then
/// one of its fragment's blobs (`Fetch::blob`) as its one file, which the
/// cell streams between the halves `around` writes, with the whole's
/// length (a Bot API upload: Telegram's `sendDocument`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Form {
    pub fields: BTreeMap<String, String>,
    pub file: FormFile,
}

/// The file's part: its field, the name it goes by and its type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FormFile {
    pub field: String,
    pub name: String,
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// A form's text, its fields' names and values, at most: a fetch's text
/// body's bound.
pub const FORM_TEXT_MAX_BYTES: usize = fragment_proto::limits::FETCH_BODY_MAX_BYTES;

impl Form {
    /// What goes before its file's bytes and after them, with `boundary`
    /// (its caller's, random), or why it is no form a fetch sends: a
    /// field's name or the file's type no header carries as it is
    /// (`multipart::header_safe`), the file's name none its quotes carry
    /// (`multipart::file_name`), a field named twice, more fields than a
    /// form has parts, or more text than a fetch's body.
    pub fn around(&self, boundary: &str) -> Result<(Vec<u8>, Vec<u8>), String> {
        use crate::multipart::{self, Field};
        if self.fields.len() >= multipart::PARTS_MAX {
            return Err(format!("a form has at most {} fields beside its file", multipart::PARTS_MAX - 1));
        }
        let text: usize = self.fields.iter().map(|(k, v)| k.len() + v.len()).sum();
        if text > FORM_TEXT_MAX_BYTES {
            return Err(format!("a form's fields are at most {FORM_TEXT_MAX_BYTES} bytes"));
        }
        if let Some(bad) = self.fields.keys().chain([&self.file.field]).find(|k| !multipart::header_safe(k)) {
            return Err(format!("a form's field name {:?} is 1 to {} printable ASCII characters, with no quote, backslash or `;`", bad.chars().take(64).collect::<String>(), multipart::HEADER_VALUE_MAX_BYTES));
        }
        if self.fields.contains_key(&self.file.field) {
            return Err(format!("a form's field {:?} is its file's, named once", self.file.field));
        }
        let kind = self.file.kind.as_deref().unwrap_or("application/octet-stream");
        if !multipart::header_safe(kind) {
            return Err("a form's file's type is a media type (`type/subtype`), as a header carries it".into());
        }
        let name = multipart::file_name(&self.file.name).ok_or_else(|| format!("a form's file's name is 1 to {} bytes with no control character", multipart::FILE_NAME_MAX_BYTES))?;
        let fields: Vec<Field<'_>> = self.fields.iter().map(|(k, v)| Field { name: k, filename: None, content_type: None, data: v.as_bytes() }).collect();
        let file = Field { name: &self.file.field, filename: Some(&name), content_type: Some(kind), data: b"" };
        multipart::around(boundary, &fields, file).ok_or_else(|| "a form's boundary was in its fields: send it again".into())
    }
}

/// `job.files.write(path, {sha256}, {expect})`: one of the fragment's own
/// blobs (a file its page uploaded) written to `main` at `path`, as one
/// commit, of any size: in git, or as its pointer from
/// `blob::BLOB_MIN_BYTES`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlobWrite {
    pub path: String,
    pub sha256: String,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub expect: Option<Option<String>>,
}

/// `job.files.write(path, content, {expect})`: one commit to `main`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "FileWriteFields", into = "FileWriteFields")]
pub struct FileWrite {
    pub path: String,
    pub content: FileContent,
    /// `None`: no check. `Some(None)`: the file must not exist. `Some(Some(sha))`:
    /// it must be that blob (`stat`'s `sha`) at the head the commit lands on.
    pub expect: Option<Option<String>>,
}

/// A write as it travels: the content is one of two keys beside the path.
#[derive(Serialize, Deserialize)]
struct FileWriteFields {
    path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base64: Option<String>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    expect: Option<Option<String>>,
}

impl TryFrom<FileWriteFields> for FileWrite {
    type Error = String;

    fn try_from(f: FileWriteFields) -> Result<FileWrite, String> {
        let content = match (f.text, f.base64) {
            (Some(text), None) => FileContent::Text(text),
            (None, Some(b64)) => FileContent::Base64(b64),
            _ => return Err("a file's content is text or base64".into()),
        };
        Ok(FileWrite { path: f.path, content, expect: f.expect })
    }
}

impl From<FileWrite> for FileWriteFields {
    fn from(w: FileWrite) -> FileWriteFields {
        let (text, base64) = match w.content {
            FileContent::Text(t) => (Some(t), None),
            FileContent::Base64(b) => (None, Some(b)),
        };
        FileWriteFields { path: w.path, text, base64, expect: w.expect }
    }
}

/// A key that is present, even as `null`, is `Some`: `expect: null` says
/// the file must not exist, while no `expect` checks nothing.
fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}

/// `job.ai.text`: chat completions through the platform's model route
/// (cell/src/models.rs; crate::models bounds them, `text_body`). Keys the
/// platform does not read are ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiText {
    /// A route of the deployment's by its name (`fragment_core::models::
    /// Models::step_route`: its default unless named), never a model id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The conversation, OpenAI's messages as given (an assistant's
    /// `tool_calls` and `role: "tool"` results among them); without it,
    /// `prompt` is one user message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub messages: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// GLM's reasoning control (`low` or `high`; anything else is `low`:
    /// crate::models).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    /// Functions the model may call, OpenAI's shape: checked, and refused
    /// saying why, by crate::models (`text_body`), not by their decoding
    /// here (the cell's Wasm stays within its budget).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<Value>>,
    /// OpenAI's: a mode, or one of the tools by name (crate::models checks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<Value>,
    /// Where its text so far is shown as it streams: `{channel, turn}`, one
    /// of the app's channels' drafts under a turn, as `PUT
    /// …/channels/<channel>/draft` puts one (crate::models `draft_of`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<Value>,
}

/// `job.ai.image`: a JPEG written to `main` at `path`, drawn from words
/// alone (crate::media), or, when it names pictures or a shape, by the
/// model that takes them (crate::picture). A key it does not take (a
/// model) is refused, not ignored: which model draws is the platform's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiImage {
    pub prompt: String,
    pub path: String,
    /// Diffusion steps, of words alone (crate::media: 4 unless named, at
    /// most 8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    /// The pictures it is drawn from, each a file's path at `main` or one
    /// of the fragment's blobs (`{sha256}`): checked, and refused saying
    /// why, by crate::picture, not by their decoding here (the cell's Wasm
    /// stays within its budget).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<Value>>,
    /// Its shape (crate::media's list): the first picture's unless named,
    /// and a square of words alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect_ratio: Option<String>,
}

/// `job.ai.video`: an MP4 made by the one video model (crate::media),
/// written to `main` at `path`, in the shape meatproxy's took (`prompt`,
/// `path`, `duration`, `resolution`, `aspect_ratio`). A key it does not take
/// (a model) is refused, not ignored: there is no other model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiVideo {
    pub prompt: String,
    pub path: String,
    /// Seconds (crate::media: 5 unless named, 3 to 15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<u32>,
    /// `720p` or `1080p` (720p unless named).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
    /// `16:9` unless named (crate::media's list).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect_ratio: Option<String>,
}

impl Step {
    /// A step from the kind and args the Workflow carries, decoded without
    /// rebuilding their JSON; the error says what does not fit. Handed in
    /// as the sequence `[kind, args]`, which an adjacently tagged enum
    /// reads in that order, not as the map `{kind, args}`, whose decoder
    /// also carries a buffered (`Content`) copy of every variant's for
    /// args that come before their kind: about 46 KB of the cell's Wasm
    /// for a path these parts never take.
    pub fn from_parts(kind: &str, args: Value) -> Result<Step, String> {
        let parts = [Value::String(kind.to_string()), args];
        let step = Step::deserialize(SeqDeserializer::<_, serde_json::Error>::new(parts.into_iter())).map_err(|e| e.to_string())?;
        assert_eq!(step.kind(), kind, "a step decodes as the kind it names");
        Ok(step)
    }

    /// Its kind, as platform.mjs names it and its result carries it back.
    pub fn kind(&self) -> &'static str {
        match self {
            Step::Call { .. } => "call",
            Step::Fetch(_) => "fetch",
            Step::Publish { .. } => "publish",
            Step::Push { .. } => "push",
            Step::Sleep { .. } => "sleep",
            Step::FilesRead { .. } => "files.read",
            Step::FilesList { .. } => "files.list",
            Step::FilesStat { .. } => "files.stat",
            Step::FilesWrite(_) => "files.write",
            Step::FilesWriteBlob(_) => "files.write_blob",
            Step::FilesWriteBatch { .. } => "files.write_batch",
            Step::FilesRemove { .. } => "files.remove",
            Step::AiText(_) => "ai.text",
            Step::AiDecide(_) => "ai.decide",
            Step::AiImage(_) => "ai.image",
            Step::AiVideo(_) => "ai.video",
            Step::Members {} => "members",
            Step::People { .. } => "people",
            Step::Presence {} => "presence",
            Step::Read { .. } => "read",
            Step::Invoke { .. } => "invoke",
        }
    }
}

/// A step as the Workflow takes it from the supervisor (entry.mjs):
/// `{index, kind, args}`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NextStep {
    pub index: u32,
    #[serde(flatten)]
    pub step: Step,
}

/// A step's result as the Workflow records it and the job's body reads it
/// back (platform.mjs, `Job`): `{kind, value}`, or `{kind, error}` for a
/// failure the job may catch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepResult {
    pub kind: String,
    #[serde(flatten)]
    pub outcome: StepOutcome,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepOutcome {
    Value(Value),
    Error(String),
}

/// Whether the Workflows binding's `get(id)` refused for an instance it
/// has no record of (the cell's reconcile holds that run), by its Error's
/// message: Cloudflare's `(instance.not_found) Instance not found`, local
/// workerd's `WORKFLOW_ERROR: instance does not exist`. Any other refusal
/// is the binding not answering, asked again later.
pub fn no_such_instance(message: &str) -> bool {
    message.contains("(instance.not_found)") || message.ends_with("instance does not exist")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_missing_workflow_instance_is_known_by_either_runtimes_words() {
        // Cloudflare's, as its binding said it on preview's account
        // (2026-11-22), and local workerd's
        assert!(no_such_instance("(instance.not_found) Instance not found"));
        assert!(no_such_instance("WORKFLOW_ERROR: instance does not exist"));
        // the binding not answering, or another refusal: never a gone run
        for other in [
            "(instance.cannot_terminate) Cannot terminate instance since its on a finite state",
            "Subrequest depth limit exceeded. This request looped back into the Workers runtime too many times. This can happen e.g. if you have a Worker or Durable Object that calls other Workers or objects recursively.",
            "Network connection lost.",
            "internal error",
            "",
        ] {
            assert!(!no_such_instance(other), "{other}");
        }
    }

    fn step(kind: &str, args: Value) -> Result<Step, String> {
        Step::from_parts(kind, args)
    }

    /// One of each kind, with the args platform.mjs builds for it.
    fn every_kind() -> Vec<(&'static str, Value)> {
        vec![
            ("call", json!({ "op": "save", "input": { "texts": [] } })),
            ("fetch", json!({ "url": "https://example.com/", "method": "GET", "headers": { "authorization": "Bearer {{KEY}}" } })),
            ("publish", json!({ "channel": "feed", "kind": "digest", "body": { "n": 1 } })),
            ("push", json!({ "who": "*", "payload": { "title": "hi" } })),
            ("sleep", json!({ "ms": 20000 })),
            ("files.read", json!({ "path": "log.txt" })),
            ("files.list", json!({ "prefix": "" })),
            ("files.stat", json!({ "path": "log.txt" })),
            ("files.write", json!({ "path": "log.txt", "text": "a\n", "expect": null })),
            ("files.write_blob", json!({ "path": "in.jpg", "sha256": "4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393", "expect": null })),
            ("files.write_batch", json!({ "writes": [{ "path": "a.md", "text": "a\n", "expect": null }, { "path": "b.md", "text": "b\n", "expect": null }] })),
            ("files.remove", json!({ "path": "log.txt" })),
            ("ai.text", json!({ "model": "medium", "prompt": "hi", "reasoning_effort": "low", "max_tokens": 100 })),
            (
                "ai.text",
                json!({
                    "messages": [{ "role": "user", "content": "hi" }, { "role": "assistant", "content": "", "tool_calls": [{ "id": "c1", "type": "function", "function": { "name": "zoom", "arguments": "{}" } }] }, { "role": "tool", "tool_call_id": "c1", "content": "x" }],
                    "tools": [{ "type": "function", "function": { "name": "zoom", "description": "d", "parameters": { "type": "object" } } }],
                    "tool_choice": { "type": "function", "function": { "name": "zoom" } },
                    "draft": { "channel": "log", "turn": "turn:t_1" },
                }),
            ),
            ("ai.decide", json!({ "input": "chips", "questions": { "snack": { "type": "predicate", "instructions": "Is this a snack?" } } })),
            ("ai.image", json!({ "prompt": "a cat", "path": "cat.jpg", "steps": 6 })),
            ("ai.image", json!({ "prompt": "a hat on it", "path": "hat.jpg", "images": ["cat.jpg", { "sha256": "4d7a" }], "aspect_ratio": "4:3" })),
            ("ai.video", json!({ "prompt": "waves", "path": "v.mp4", "duration": 6, "resolution": "1080p", "aspect_ratio": "9:16" })),
            ("members", json!({})),
            ("people", json!({ "ids": ["id:00112233445566778899aabbccddeeff"] })),
            ("presence", json!({})),
            ("read", json!({ "fragment": "notes--a1b2", "op": "items", "input": {} })),
            ("invoke", json!({ "fragment": "brain--c3d4", "op": "ingest", "input": { "items": [] }, "wait": true })),
        ]
    }

    #[test]
    fn every_kind_platform_mjs_sends_decodes_as_itself() {
        let kinds = every_kind();
        assert_eq!(kinds.len(), 23, "a new kind of step is added here too");
        for (kind, args) in kinds {
            let s = step(kind, args.clone()).unwrap_or_else(|e| panic!("{kind}: {e}"));
            assert_eq!(s.kind(), kind);
            // what the supervisor would hand on (the advance's call step) reads back the same
            let wire = serde_json::to_value(&s).unwrap();
            assert_eq!(wire["kind"], kind);
            assert_eq!(step(kind, wire["args"].clone()), Ok(s), "{kind} round trips");
        }
    }

    /// Valid: a form's step (as platform.mjs builds it) decodes, and is
    /// written as its text fields, then its blob's part, named and typed.
    /// Invalid: each shape no form a fetch sends is refused, saying why.
    #[test]
    fn a_form_is_written_around_its_file_or_refused() {
        let Ok(Step::Fetch(f)) = step("fetch", json!({ "url": "https://x/", "method": "POST", "headers": {}, "blob": "ab", "form": { "fields": { "chat_id": "42" }, "file": { "field": "document", "name": "report.pdf", "type": "application/pdf" } } })) else { panic!() };
        let form = f.form.unwrap();
        let (before, after) = form.around("fragment-7").unwrap();
        let sent = [before, b"%PDF".to_vec(), after].concat();
        let p = crate::multipart::parts(&sent, "fragment-7").unwrap();
        assert_eq!(p.iter().map(|p| (p.name.as_str(), p.filename.as_deref(), p.content_type.as_deref(), p.data)).collect::<Vec<_>>(), [("chat_id", None, None, &b"42"[..]), ("document", Some("report.pdf"), Some("application/pdf"), &b"%PDF"[..])]);
        let untyped = Form { file: FormFile { kind: None, ..form.file.clone() }, ..form.clone() };
        assert!(String::from_utf8_lossy(&untyped.around("b").unwrap().0).ends_with("Content-Type: application/octet-stream\r\n\r\n"), "a file of no type said is bytes");
        let with = |edit: &dyn Fn(&mut Form)| {
            let mut f = form.clone();
            edit(&mut f);
            f.around("fragment-7").unwrap_err()
        };
        assert!(with(&|f| f.file.name = "a\r\nb.pdf".into()).contains("control character"));
        assert!(with(&|f| f.file.kind = Some("text/plain\r\nX-Evil: 1".into())).contains("media type"));
        assert!(with(&|f| f.file.kind = Some("text/plain; charset=utf-8".into())).contains("media type"));
        assert!(with(&|f| f.file.field = "doc\"ument".into()).contains("field name"));
        assert!(with(&|f| _ = f.fields.insert("a;b".into(), "1".into())).contains("field name"));
        assert!(with(&|f| _ = f.fields.insert("document".into(), "1".into())).contains("named once"));
        assert!(with(&|f| f.fields = (0..crate::multipart::PARTS_MAX).map(|i| (format!("f{i}"), String::new())).collect()).contains("at most 15 fields"));
        assert!(with(&|f| _ = f.fields.insert("caption".into(), "x".repeat(FORM_TEXT_MAX_BYTES))).contains("at most"));
        assert!(with(&|f| _ = f.fields.insert("caption".into(), "--fragment-7".into())).contains("send it again"));
    }

    #[test]
    fn the_args_are_typed() {
        assert_eq!(
            step("call", json!({ "op": "save", "input": 7 })),
            Ok(Step::Call { op: "save".into(), input: json!(7) })
        );
        let Ok(Step::Fetch(f)) = step("fetch", json!({ "url": "https://x/", "method": "post", "headers": {}, "body": "{}" })) else { panic!() };
        assert_eq!((f.method.as_str(), f.body.as_deref(), f.blob, f.keep), ("post", Some("{}"), None, false), "a fetch carries no blob, and keeps nothing, unless it says so");
        let Ok(Step::Fetch(f)) = step("fetch", json!({ "url": "https://x/", "method": "PUT", "headers": {}, "blob": "ab", "keep": true })) else { panic!() };
        assert_eq!((f.blob.as_deref(), f.keep, f.kept_type), (Some("ab"), true, None));
        let Ok(Step::Fetch(f)) = step("fetch", json!({ "url": "https://x/", "method": "GET", "headers": {}, "keep": true, "type": "image/jpeg" })) else { panic!() };
        assert_eq!((f.keep, f.kept_type.as_deref()), (true, Some("image/jpeg")), "a kept file's type, as its job names it");
        let Ok(Step::AiImage(i)) = step("ai.image", json!({ "prompt": "p", "path": "a.jpg" })) else { panic!() };
        assert_eq!((i.steps, i.images, i.aspect_ratio), (None, None, None), "words alone, at the model's own default, unless named");
        // meatproxy's shape: a prompt, a path and a duration, the rest the model's defaults
        let Ok(Step::AiVideo(v)) = step("ai.video", json!({ "prompt": "waves", "path": "v.mp4", "duration": 6 })) else { panic!() };
        assert_eq!((v.duration, v.resolution, v.aspect_ratio), (Some(6), None, None));
        let Ok(Step::AiText(t)) = step("ai.text", json!({ "model": "cheap", "messages": [{ "role": "user", "content": "hi" }], "extra": true })) else { panic!() };
        assert_eq!((t.prompt, t.messages.map(|m| m.len())), (None, Some(1)), "a key the platform does not read is ignored");
        let Ok(Step::AiText(t)) = step("ai.text", json!({ "prompt": "hi" })) else { panic!() };
        assert_eq!(t.model, None, "the tier is the default unless named");
    }

    #[test]
    fn a_step_that_does_not_fit_says_why() {
        let refused = |kind: &str, args: Value, says: &str| {
            let e = step(kind, args.clone()).expect_err(&format!("{kind} {args}"));
            assert!(e.contains(says), "{kind} {args}: {e}");
        };
        refused("ai.foo", json!({}), "unknown variant `ai.foo`");
        refused("call", json!({ "input": {} }), "missing field `op`");
        refused("call", json!({ "op": "save" }), "missing field `input`");
        refused("ai.text", json!({ "model": "cheap", "max_tokens": "100" }), "invalid type");
        refused("ai.text", json!({ "model": 7 }), "invalid type");
        refused("ai.text", json!({ "model": "cheap", "reasoning_effort": true }), "invalid type");
        // a tool's and a draft's shapes are crate::models' to refuse (`text_body`); a list is a list
        refused("ai.text", json!({ "prompt": "p", "tools": { "type": "function" } }), "invalid type");
        refused("ai.image", json!({ "prompt": "p" }), "missing field `path`");
        refused("ai.image", json!({ "prompt": "p", "path": "a.jpg", "model": "google/gemini-3.1-flash-lite-image" }), "unknown field `model`");
        refused("ai.image", json!({ "prompt": "p", "path": "a.jpg", "steps": -1 }), "invalid value");
        // a picture's shape and a ratio's are crate::picture's to refuse; a list is a list
        refused("ai.image", json!({ "prompt": "p", "path": "a.jpg", "images": "b.jpg" }), "invalid type");
        refused("files.write_blob", json!({ "path": "a.jpg" }), "missing field `sha256`");
        refused("files.write_blob", json!({ "path": "a.jpg", "sha256": "ab", "text": "hi" }), "unknown field `text`");
        refused("ai.video.start", json!({ "prompt": "p" }), "unknown variant `ai.video.start`");
        refused("ai.video", json!({ "path": "v.mp4" }), "missing field `prompt`");
        refused("ai.video", json!({ "prompt": "p", "path": "v.mp4", "model": "minimax/hailuo-3-max" }), "unknown field `model`");
        refused("ai.video", json!({ "prompt": "p", "path": "v.mp4", "duration": "6" }), "invalid type");
        refused("fetch", json!({ "url": "https://x/", "method": "GET", "headers": { "n": 1 } }), "invalid type");
        refused("publish", json!({ "channel": "feed", "body": {} }), "missing field `kind`");
        refused("push", json!({ "payload": {} }), "missing field `who`");
        refused("files.read", json!("log.txt"), "invalid type");
        refused("people", json!({}), "missing field `ids`");
        refused("people", json!({ "ids": "id:x" }), "invalid type");
        refused("people", json!({ "ids": [7] }), "invalid type");
    }

    /// Every step's decode, ok or refused, as the map `{kind, args}` read it
    /// before `from_parts` handed in the sequence `[kind, args]`.
    #[test]
    fn the_sequence_decodes_as_the_map_did() {
        let map = |kind: &str, args: Value| {
            let parts = [("kind", Value::String(kind.to_string())), ("args", args)];
            Step::deserialize(serde::de::value::MapDeserializer::<_, serde_json::Error>::new(parts.into_iter())).map_err(|e| e.to_string())
        };
        let mut cases = every_kind();
        cases.extend([
            ("ai.foo", json!({})),
            ("call", json!({ "input": {} })),
            ("call", json!({ "op": "save" })),
            ("call", json!(null)),
            ("ai.text", json!({ "model": "cheap", "max_tokens": "100" })),
            ("ai.image", json!({ "prompt": "p", "path": "a.jpg", "model": "x" })),
            ("ai.image", json!({ "prompt": "p", "path": "a.jpg", "steps": -1 })),
            ("files.read", json!("log.txt")),
            ("files.write", json!({ "path": "a" })),
            ("files.remove", json!({ "path": "a", "expect": 5 })),
            ("members", json!(null)),
            ("members", json!({ "extra": 1 })),
            ("presence", json!([])),
            ("people", json!({ "ids": [7] })),
            ("sleep", json!({ "ms": -1 })),
            ("", json!({})),
        ]);
        for (kind, args) in cases {
            assert_eq!(step(kind, args.clone()), map(kind, args.clone()), "{kind} {args}");
        }
    }

    #[test]
    fn a_writes_content_is_text_or_base64() {
        let write = |args: Value| match step("files.write", args) {
            Ok(Step::FilesWrite(w)) => Ok(w),
            Ok(other) => panic!("{other:?}"),
            Err(e) => Err(e),
        };
        let w = write(json!({ "path": "a", "text": "hi" })).unwrap();
        assert_eq!((w.content.clone(), w.expect.clone()), (FileContent::Text("hi".into()), None));
        assert_eq!(w.content.into_bytes(), Ok(b"hi".to_vec()));
        let w = write(json!({ "path": "a", "base64": "AAE=" })).unwrap();
        assert_eq!(w.content.into_bytes(), Ok(vec![0, 1]));
        assert!(write(json!({ "path": "a", "text": "hi", "base64": "AAE=" })).unwrap_err().contains("text or base64"));
        assert!(write(json!({ "path": "a" })).unwrap_err().contains("text or base64"));
    }

    #[test]
    fn expect_null_is_not_the_same_as_no_expect() {
        let expect = |args: Value| match step("files.remove", args) {
            Ok(Step::FilesRemove { expect, .. }) => expect,
            other => panic!("{other:?}"),
        };
        assert_eq!(expect(json!({ "path": "a" })), None, "no check");
        assert_eq!(expect(json!({ "path": "a", "expect": null })), Some(None), "must not exist");
        assert_eq!(expect(json!({ "path": "a", "expect": "abc" })), Some(Some("abc".into())), "must be that blob");
        let Ok(Step::FilesWrite(w)) = step("files.write", json!({ "path": "a", "text": "", "expect": null })) else { panic!() };
        assert_eq!(w.expect, Some(None));
        assert!(step("files.remove", json!({ "path": "a", "expect": 5 })).is_err(), "an expect that is no sha is refused, not read as absent");
    }

    #[test]
    fn the_workflow_takes_a_step_with_its_index() {
        let next = NextStep { index: 0, step: Step::Call { op: "save".into(), input: json!({ "n": 1 }) } };
        assert_eq!(serde_json::to_value(&next).unwrap(), json!({ "index": 0, "kind": "call", "args": { "op": "save", "input": { "n": 1 } } }));
    }

    #[test]
    fn a_result_is_a_value_or_an_error() {
        let value = StepResult { kind: "call".into(), outcome: StepOutcome::Value(json!({ "n": 1 })) };
        assert_eq!(serde_json::to_value(&value).unwrap(), json!({ "kind": "call", "value": { "n": 1 } }));
        let error = StepResult { kind: "fetch".into(), outcome: StepOutcome::Error("no".into()) };
        assert_eq!(serde_json::to_value(&error).unwrap(), json!({ "kind": "fetch", "error": "no" }));
        let slept: StepResult = serde_json::from_value(json!({ "kind": "sleep", "value": null })).unwrap();
        assert_eq!(slept.outcome, StepOutcome::Value(Value::Null));
        assert!(serde_json::from_value::<StepResult>(json!({ "kind": "call" })).is_err(), "a result names its outcome");
    }
}
