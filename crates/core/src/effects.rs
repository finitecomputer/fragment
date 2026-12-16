//! A mutation's effects, decoded and checked before any is applied
//! (docs/api.md, Apps). Platform code in the app facet checks the
//! same rules first, so an author sees a refusal while the mutation can
//! still roll back; but that code shares a realm with the author's, which
//! can patch whatever it relies on, so this is the check that holds. Job
//! steps that publish use the same record check.

use std::collections::BTreeMap;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use fragment_proto::{canonical_json, kept_raw, limits, valid_kind, ChannelDecl, RepoPath, BUILTIN_CHANNELS};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{blob, webpush};

/// A file's content as an effect, a job step, or a read carries it:
/// `{"text": …}` when it is UTF-8, `{"base64": …}` otherwise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileContent {
    Text(String),
    Base64(String),
}

impl FileContent {
    /// Bytes as they travel: text when they are UTF-8.
    pub fn of(bytes: Vec<u8>) -> FileContent {
        match String::from_utf8(bytes) {
            Ok(text) => FileContent::Text(text),
            Err(e) => FileContent::Base64(STANDARD.encode(e.into_bytes())),
        }
    }

    /// The content an object's `text` or `base64` names; `None` when it
    /// names neither (an effect's removal). Both, or either not a string,
    /// is refused.
    pub fn from_fields(obj: &Map<String, Value>) -> Result<Option<FileContent>, String> {
        match (obj.get("text"), obj.get("base64")) {
            (None, None) => Ok(None),
            (Some(Value::String(t)), None) => Ok(Some(FileContent::Text(t.clone()))),
            (None, Some(Value::String(b))) => Ok(Some(FileContent::Base64(b.clone()))),
            _ => Err("a file's content is text or base64".into()),
        }
    }

    pub fn into_bytes(self) -> Result<Vec<u8>, String> {
        match self {
            FileContent::Text(t) => Ok(t.into_bytes()),
            FileContent::Base64(b) => STANDARD.decode(b).map_err(|e| format!("base64: {e}")),
        }
    }
}

/// One thing a committed mutation asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// A record appended to one of the app's declared channels.
    Record { channel: String, kind: String, body: Value },
    /// A file written to `main` (`None` removes it); a mutation's files are one commit.
    File { path: RepoPath, bytes: Option<Vec<u8>> },
    /// A web push to the subscriptions tagged `who` (`*`: all).
    Push { who: String, payload: Value },
}

/// Checks a record an app publishes, from a mutation or a job step: only to
/// a channel its fragment.json declares (never `events`, `ops`, or `inbox`,
/// which are the platform's), never to one that says `from` (its records
/// are its posters' own: a member of that kind, posting as itself; an
/// app's record would be named for whoever called it), with a valid kind
/// and a bounded body. It relays no one (`relayed`), unless the fragment is
/// a hosted door (`hosted`) and it says exactly what that door relays.
pub fn check_record(channel: &str, kind: &str, body: &Value, decl: Option<&ChannelDecl>, hosted: Option<&crate::door::Hosted>) -> Result<(), String> {
    if BUILTIN_CHANNELS.contains(&channel) {
        return Err(format!("channel {channel:?} is the platform's; an app publishes to the channels its fragment.json declares"));
    }
    let Some(decl) = decl else {
        return Err(format!("channel {channel:?} is not declared in fragment.json"));
    };
    if let Some(from) = decl.from {
        return Err(format!("channel {channel:?} takes posts from the fragment's {} members only, each as itself: an app publishes none there", from.as_str()));
    }
    if !valid_kind(kind) {
        return Err("kind must match ^[a-z][a-z0-9._-]{0,63}$".into());
    }
    if crate::door::relays(body) && hosted.is_none_or(|h| body["relayed"] != h.relayed()) {
        return Err("a record that relays its agent's owner (`relayed`) is posted through that agent's door: an app publishes one only as the connector its owner bound as that door, `relayed` exactly {via, for, agent}".into());
    }
    // app code speaks for no one, so it answers no one's question
    // (`permit::may_answer`): refused here, before any effect is applied
    if crate::permit::answers(body).is_some() {
        return Err("app code answers no question: an answer (`answers` naming a record by its seq) is its asked person's own post".into());
    }
    let size = body.to_string().len();
    if size > limits::RECORD_BODY_MAX_BYTES {
        return Err(format!("a record's body is at most {} bytes", limits::RECORD_BODY_MAX_BYTES));
    }
    // one serde_json will not keep as raw JSON (fragment_proto::RESERVED_KEY)
    // would be refused at its append, after the effects before it: refused
    // here, with the rest
    kept_raw(&canonical_json(body)).map_err(|why| format!("a record's body: {why}"))?;
    Ok(())
}

fn string<'a>(obj: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    match obj.get(key) {
        Some(Value::String(s)) => Ok(s),
        Some(_) => Err(format!("{key} must be a string")),
        None => Err(format!("{key} is missing")),
    }
}

fn only(obj: &Map<String, Value>, keys: &[&str]) -> Result<(), String> {
    match obj.keys().find(|k| !keys.contains(&k.as_str())) {
        Some(k) => Err(format!("an unknown key {k:?}")),
        None => Ok(()),
    }
}

fn decode_one(v: &Value, declared: &BTreeMap<String, ChannelDecl>, hosted: Option<&crate::door::Hosted>) -> Result<Effect, String> {
    let obj = v.as_object().ok_or("an effect is an object")?;
    if obj.contains_key("channel") {
        only(obj, &["channel", "kind", "body"])?;
        let (channel, kind) = (string(obj, "channel")?, string(obj, "kind")?);
        let body = obj.get("body").ok_or("body is missing")?;
        check_record(channel, kind, body, declared.get(channel), hosted)?;
        Ok(Effect::Record { channel: channel.to_string(), kind: kind.to_string(), body: body.clone() })
    } else if obj.contains_key("file") {
        only(obj, &["file", "text", "base64"])?;
        let given = string(obj, "file")?;
        let path = RepoPath::parse(given).map_err(|_| format!("{given:?} is not a file path (relative, no . or .. segments, at most {} bytes)", limits::PATH_MAX_BYTES))?;
        let bytes = FileContent::from_fields(obj)?.map(FileContent::into_bytes).transpose()?;
        if bytes.as_deref().is_some_and(|b| blob::parse(b).is_some()) {
            return Err(format!("{path}: an app does not write blob pointers"));
        }
        Ok(Effect::File { path, bytes })
    } else if obj.contains_key("push") {
        only(obj, &["push", "payload"])?;
        let who = string(obj, "push")?;
        if who.chars().count() > limits::PUSH_WHO_MAX_CHARS {
            return Err(format!("a push's who is at most {} characters", limits::PUSH_WHO_MAX_CHARS));
        }
        let payload = obj.get("payload").ok_or("payload is missing")?;
        if payload.to_string().len() > webpush::PAYLOAD_MAX_BYTES {
            return Err(format!("a push payload is at most {} bytes", webpush::PAYLOAD_MAX_BYTES));
        }
        Ok(Effect::Push { who: who.to_string(), payload: payload.clone() })
    } else {
        Err("an effect is a record (channel), a file (file), or a push (push)".into())
    }
}

/// Decodes what a committed mutation asked for, all or nothing: one
/// refusal refuses every effect, before any is applied.
pub fn decode(effects: &Value, declared: &BTreeMap<String, ChannelDecl>, hosted: Option<&crate::door::Hosted>) -> Result<Vec<Effect>, String> {
    let list = effects.as_array().ok_or("a mutation's effects are an array")?;
    if list.len() > limits::EFFECTS_MAX {
        return Err(format!("a mutation has at most {} effects, not {}", limits::EFFECTS_MAX, list.len()));
    }
    let mut out = Vec::with_capacity(list.len());
    let (mut files, mut file_bytes) = (0usize, 0usize);
    for (i, v) in list.iter().enumerate() {
        let effect = decode_one(v, declared, hosted).map_err(|why| format!("effect {i}: {why}"))?;
        if let Effect::File { bytes, .. } = &effect {
            files += 1;
            file_bytes += bytes.as_ref().map_or(0, Vec::len);
            if files > limits::FILE_WRITES_MAX {
                return Err(format!("a mutation writes at most {} files", limits::FILE_WRITES_MAX));
            }
            if file_bytes > limits::FILE_WRITE_MAX_BYTES {
                return Err(format!("a mutation writes at most {} bytes of files", limits::FILE_WRITE_MAX_BYTES));
            }
        }
        out.push(effect);
    }
    assert!(out.len() == list.len(), "every effect decoded or the list was refused");
    assert!(out.len() <= limits::EFFECTS_MAX, "the list is within its limit");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fragment_proto::Role;
    use serde_json::json;

    fn declared() -> BTreeMap<String, ChannelDecl> {
        BTreeMap::from([("room".to_string(), ChannelDecl { read: Role::Viewer, post: None, signed_in: false, from: None, listed: None, newest: vec![] })])
    }

    fn refusal(effects: Value) -> String {
        decode(&effects, &declared(), None).expect_err("refused")
    }

    const SHA: &str = "4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393";

    /// A record serde_json will not keep as raw JSON (an object whose least
    /// key is `fragment_proto::RESERVED_KEY`) refuses the effects whole,
    /// the records before it too: none is applied. With a key before it,
    /// it is kept.
    #[test]
    fn a_record_serde_json_will_not_keep_refuses_the_effects() {
        let named = |before: &str| -> Value { serde_json::from_str(&format!(r#"{{"{before}":1,"{}":2}}"#, fragment_proto::RESERVED_KEY)).unwrap() };
        let why = refusal(json!([{ "channel": "room", "kind": "said", "body": { "text": "fine" } }, { "channel": "room", "kind": "said", "body": { "x": named("b") } }]));
        assert!(why.contains(fragment_proto::RESERVED_KEY), "{why}");
        assert!(decode(&json!([{ "channel": "room", "kind": "said", "body": { "x": named("!") } }]), &declared(), None).is_ok());
    }

    #[test]
    fn decodes_each_kind() {
        let got = decode(
            &json!([
                { "channel": "room", "kind": "said", "body": { "text": "hi" } },
                { "file": "notes/a.md", "text": "# A\n" },
                { "file": "b.bin", "base64": "AJ+Slg==" },
                { "file": "gone.txt" },
                { "push": "*", "payload": { "title": "t" } },
            ]),
            &declared(),
            None,
        )
        .unwrap();
        assert_eq!(got[0], Effect::Record { channel: "room".into(), kind: "said".into(), body: json!({ "text": "hi" }) });
        let at = |p: &str| RepoPath::parse(p).unwrap();
        assert_eq!(got[1], Effect::File { path: at("notes/a.md"), bytes: Some(b"# A\n".to_vec()) });
        assert_eq!(got[2], Effect::File { path: at("b.bin"), bytes: Some(vec![0, 159, 146, 150]) });
        assert_eq!(got[3], Effect::File { path: at("gone.txt"), bytes: None });
        assert_eq!(got[4], Effect::Push { who: "*".into(), payload: json!({ "title": "t" }) });
        assert!(decode(&json!([]), &declared(), None).unwrap().is_empty());
    }

    #[test]
    fn records_go_only_to_declared_app_channels() {
        for builtin in BUILTIN_CHANNELS {
            assert!(refusal(json!([{ "channel": builtin, "kind": "forged", "body": {} }])).contains("the platform's"), "{builtin}");
        }
        assert!(refusal(json!([{ "channel": "nowhere", "kind": "k", "body": null }])).contains("not declared"));
        assert!(refusal(json!([{ "channel": "room", "kind": "Bad", "body": null }])).contains("kind must match"));
        assert!(refusal(json!([{ "channel": "room", "kind": "k".repeat(65), "body": null }])).contains("kind must match"));
        assert!(refusal(json!([{ "channel": "room", "kind": "k" }])).contains("body is missing"));
        let body = json!({ "blob": "x".repeat(limits::RECORD_BODY_MAX_BYTES) });
        assert!(refusal(json!([{ "channel": "room", "kind": "k", "body": body }])).contains(&limits::RECORD_BODY_MAX_BYTES.to_string()));
        // the job step's check is this one
        assert!(check_record("room", "k", &json!("x".repeat(100)), declared().get("room"), None).is_ok());
        assert!(check_record("inbox", "k", &Value::Null, declared().get("inbox"), None).is_err());
    }

    /// Goal: a channel that says `from` holds only its posters' own records
    /// (audit M7: a chat's `work` is its agents'), so neither a mutation's
    /// effect nor a job step may publish there; the same channel without
    /// `from` takes them.
    #[test]
    fn an_app_publishes_nothing_to_a_from_channel() {
        let mut channels = declared();
        channels.insert("work".into(), ChannelDecl { read: Role::Viewer, post: Some(Role::Editor), signed_in: false, from: Some(fragment_proto::IdentityKind::Agent), listed: None, newest: vec![] });
        channels.insert("notes".into(), ChannelDecl { read: Role::Viewer, post: Some(Role::Editor), signed_in: false, from: None, listed: None, newest: vec![] });
        let refused = check_record("work", "turn.step", &json!({ "turn": "t" }), channels.get("work"), None).expect_err("an app's record on an agents' channel");
        assert!(refused.contains("agent members only"), "{refused}");
        assert!(decode(&json!([{ "channel": "work", "kind": "turn.step", "body": {} }]), &channels, None).is_err(), "a mutation's effect is refused there");
        assert!(check_record("notes", "note", &json!({}), channels.get("notes"), None).is_ok(), "a channel without from takes an app's record");
        // nor does an app relay an agent's owner: that is a door's post alone (door.rs)
        let relayed = json!({ "text": "yes", "relayed": { "via": "simplex", "for": "npub1paul" } });
        assert!(check_record("notes", "note", &relayed, channels.get("notes"), None).is_err_and(|e| e.contains("door")), "a job step's record that relays");
        assert!(decode(&json!([{ "channel": "notes", "kind": "message", "body": relayed }]), &channels, None).is_err(), "a mutation's effect that relays");
        // nor answers anyone's question (permit.rs `may_answer`): an
        // `answers` naming a seq is refused whole, valid or not; one that
        // names none is the app's own field
        for answers in [json!({ "channel": "notes", "seq": 3 }), json!({ "channel": "notes", "seq": "3" })] {
            let answer = json!({ "kind": "prompt_response", "option": "yes", "answers": answers });
            assert!(check_record("notes", "note", &answer, channels.get("notes"), None).is_err_and(|e| e.contains("answers no question")), "a job step's answer: {answer}");
            assert!(decode(&json!([{ "channel": "notes", "kind": "message", "body": answer }]), &channels, None).is_err(), "a mutation's effect's answer: {answer}");
        }
        assert!(check_record("notes", "quiz", &json!({ "answers": { "q1": "b" } }), channels.get("notes"), None).is_ok(), "a quiz's own answers");
    }

    /// Goal: a hosted door's fragment publishes a record relaying its owner
    /// to its agent, `relayed` exactly its own, as a job step or a
    /// mutation's effect; any other (another door, agent or person, signed,
    /// a field more) is refused, and unbound, every one.
    #[test]
    fn a_hosted_door_publishes_exactly_what_it_relays() {
        let h = crate::door::Hosted { door: "telegram".into(), agent: "juniper--k3x9".into(), owner: "npub1paul".into() };
        let ok = json!({ "text": "hi from telegram", "to": ["npub1juniper"], "relayed": h.relayed() });
        assert_eq!(ok["relayed"], json!({ "via": "telegram", "for": "npub1paul", "agent": "juniper--k3x9" }));
        assert!(check_record("room", "message", &ok, declared().get("room"), Some(&h)).is_ok());
        assert!(decode(&json!([{ "channel": "room", "kind": "message", "body": ok }]), &declared(), Some(&h)).is_ok());
        assert!(check_record("room", "message", &ok, declared().get("room"), None).is_err(), "unbound: none");
        for (k, v) in [("via", json!("simplex")), ("agent", json!("maple--k3x9")), ("for", json!("npub1skyler")), ("sig", json!("ab".repeat(64))), ("at", json!(1))] {
            let mut bad = ok.clone();
            bad["relayed"][k] = v.clone();
            assert!(check_record("room", "message", &bad, declared().get("room"), Some(&h)).is_err(), "{k}: {v}");
            assert!(decode(&json!([{ "channel": "room", "kind": "message", "body": bad }]), &declared(), Some(&h)).is_err(), "{k}: {v}");
        }
        assert_eq!(crate::door::blessed_template("blessed:telegram@0f1e2d"), Some("telegram"));
        for id in ["app:0f1e2d", "blessed:telegram", "telegram@0f1e2d", ""] {
            assert_eq!(crate::door::blessed_template(id), None, "{id}");
        }
    }

    #[test]
    fn counts_are_bounded_before_any_effect() {
        let one = json!({ "channel": "room", "kind": "k", "body": null });
        let at_limit = Value::Array(vec![one.clone(); limits::EFFECTS_MAX]);
        assert_eq!(decode(&at_limit, &declared(), None).unwrap().len(), limits::EFFECTS_MAX);
        let over = Value::Array(vec![one; limits::EFFECTS_MAX + 1]);
        assert!(decode(&over, &declared(), None).unwrap_err().contains(&limits::EFFECTS_MAX.to_string()));
        let files: Vec<Value> = (0..=limits::FILE_WRITES_MAX).map(|i| json!({ "file": format!("f{i}.txt"), "text": "x" })).collect();
        assert!(refusal(Value::Array(files)).contains(&format!("at most {} files", limits::FILE_WRITES_MAX)));
        let half = "x".repeat(limits::FILE_WRITE_MAX_BYTES / 2 + 1);
        assert!(refusal(json!([{ "file": "a", "text": half }, { "file": "b", "text": half }])).contains("bytes of files"));
    }

    #[test]
    fn files_are_checked_in_bytes_and_never_pointers() {
        assert!(refusal(json!([{ "file": "../escape.txt", "text": "no" }])).contains("not a file path"));
        // 101 characters of three bytes each: within 300 characters, over 300 bytes
        let wide = "\u{6587}".repeat(101);
        assert!(wide.chars().count() <= limits::PATH_MAX_BYTES && wide.len() > limits::PATH_MAX_BYTES);
        assert!(refusal(json!([{ "file": wide, "text": "x" }])).contains("not a file path"));
        let pointer = blob::pointer(SHA, 5);
        assert!(refusal(json!([{ "file": "big.bin", "text": pointer }])).contains("blob pointers"));
        use base64::Engine;
        let encoded = base64::engine::general_purpose::STANDARD.encode(pointer.as_bytes());
        assert!(refusal(json!([{ "file": "big.bin", "base64": encoded }])).contains("blob pointers"));
        assert!(refusal(json!([{ "file": "a", "text": "x", "base64": "eA==" }])).contains("text or base64"));
        assert!(refusal(json!([{ "file": "a", "base64": "not base64!" }])).contains("base64"));
        assert!(refusal(json!([{ "file": "a", "text": 7 }])).contains("text or base64"));
    }

    #[test]
    fn file_content_travels_as_text_or_base64() {
        assert_eq!(serde_json::to_value(FileContent::of(b"# A\n".to_vec())).unwrap(), json!({ "text": "# A\n" }));
        let bin = vec![0u8, 159, 146, 150];
        assert_eq!(serde_json::to_value(FileContent::of(bin.clone())).unwrap(), json!({ "base64": "AJ+Slg==" }));
        let back: FileContent = serde_json::from_value(json!({ "base64": "AJ+Slg==" })).unwrap();
        assert_eq!(back.into_bytes().unwrap(), bin);
        let fields = |v: Value| FileContent::from_fields(v.as_object().unwrap());
        assert_eq!(fields(json!({ "file": "a" })).unwrap(), None);
        assert_eq!(fields(json!({ "text": "x" })).unwrap(), Some(FileContent::Text("x".into())));
        assert!(fields(json!({ "text": "x", "base64": "eA==" })).is_err());
        assert!(fields(json!({ "base64": 7 })).is_err());
        assert!(FileContent::Base64("not base64!".into()).into_bytes().is_err());
    }

    #[test]
    fn pushes_and_shapes() {
        assert!(refusal(json!([{ "push": "w".repeat(limits::PUSH_WHO_MAX_CHARS + 1), "payload": {} }])).contains("who"));
        assert!(decode(&json!([{ "push": "\u{e9}".repeat(limits::PUSH_WHO_MAX_CHARS), "payload": {} }]), &declared(), None).is_ok());
        let big = json!({ "body": "x".repeat(webpush::PAYLOAD_MAX_BYTES) });
        assert!(refusal(json!([{ "push": "*", "payload": big }])).contains("push payload"));
        assert!(refusal(json!({ "channel": "room" })).contains("an array"));
        assert!(refusal(json!(["x"])).contains("an object"));
        assert!(refusal(json!([{ "shout": "hi" }])).contains("a record (channel)"));
        assert!(refusal(json!([{ "channel": "room", "kind": "k", "body": 1, "extra": 1 }])).contains("unknown key"));
        assert!(refusal(json!([{ "channel": 5, "kind": "k", "body": 1 }])).contains("channel must be a string"));
        // the refusal names the effect it found
        assert!(refusal(json!([{ "channel": "room", "kind": "k", "body": 1 }, { "channel": "events", "kind": "k", "body": 1 }])).starts_with("effect 1:"));
    }
}
