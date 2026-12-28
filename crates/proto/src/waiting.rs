//! Waiting on you (docs/api.md, "Waiting on you"; FIN-1306): one record any
//! fragment appends to say it waits on someone, with a title, a line, a
//! place to look and the answers it offers. Every client draws it the same
//! way, never reading what it is about: a quiet dot, a line read out, a card
//! with its buttons, or an agent's list of what its person has to decide.
//!
//! It is a convention over what exists, not a mechanism of its own:
//!
//! - **A question** (docs/api.md, "Questions and answers"): its `asks` is
//!   whom it waits on, so only they answer it (`fragment_core::permit::
//!   may_answer`), as themselves: never another member, an agent for them,
//!   app code or a door.
//! - **A listed record** (docs/api.md, "Listed records"): a channel that
//!   lists `KIND` with `LISTED_FIELDS` carries its poster's newest on its
//!   members' rows, so a person's list says what waits on them in every
//!   fragment without reading one. One wait a poster and channel, as every
//!   listed record: the poster's next listed record there replaces it.
//! - **Its way out:** whom it asks answers it (one of its actions, or
//!   `DISMISSED`) and the platform lists it no more; its poster takes it
//!   back with its next listed record (`DONE`); or its `until` passes.
//!
//! A client reads the record itself (its seq is the listed record's) only
//! for what a list does not carry: where to look and what to answer.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{limits, valid_channel_name, valid_listed_kind, ListedRecord};

/// The kind of a wait: its body's `kind`.
pub const KIND: &str = "waiting";
/// What a poster appends to take its own wait back: any listed record of
/// theirs on the channel does, and this is the one that says nothing else.
pub const DONE: &str = "waiting.done";
/// The answer that dismisses a wait, offered by every client beside its
/// actions: whom it asks has seen it and does nothing.
pub const DISMISSED: &str = "dismissed";
/// The fields a channel lists of a wait (`"listed": {"kinds": ["waiting",
/// "waiting.done"], "fields": LISTED_FIELDS}`): enough to say it without
/// reading the record.
pub const LISTED_FIELDS: [&str; 4] = ["asks", "title", "text", "until"];
/// The actions a client offers, at most: the first ones.
pub const ACTIONS_MAX: usize = 3;
/// An action's label, at most, in characters; a longer one is cut.
pub const LABEL_MAX_CHARS: usize = 32;
/// Where to look, at most, in bytes; a longer one is no place.
pub const OPEN_MAX_BYTES: usize = 512;

/// A wait, as its poster appends it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Waiting {
    /// Always `KIND`.
    pub kind: String,
    /// Whom it waits on: an identity, who alone answers it.
    pub asks: String,
    /// One short line ("Review “Trip plan”"), cut to
    /// `limits::LISTED_VALUE_MAX_CHARS` on a list.
    pub title: String,
    /// A sentence under it, cut the same way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub text: Option<String>,
    /// When it stops counting by the clock alone: ms since the epoch, as
    /// decimal digits (a list carries strings alone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub until: Option<String>,
    /// Where to look: a path in the fragment's own site (`/trip`), opened
    /// there. Anything else is no place, and the fragment's page is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub open: Option<String>,
    /// The answers it offers, each naming the fragment's operation that
    /// answering with it runs (through the channel's trigger for that kind).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = [])))]
    pub actions: Vec<WaitingAction>,
    /// The app's own name for what it asks about, which an answer carries
    /// back (`WaitingAnswer::ref`) so the app finds it. Whoever answers
    /// could send another: an app acts on it only after checking what it
    /// asked whom.
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub reference: Option<String>,
}

/// One answer a wait offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WaitingAction {
    /// What its button says ("Done").
    pub label: String,
    /// The answer's kind, and the operation the fragment runs on it
    /// (`valid_listed_kind`).
    pub op: String,
}

/// A wait's answer: a post by whom it asks, on the wait's own channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WaitingAnswer {
    /// An action's `op`, or `DISMISSED`.
    pub kind: String,
    pub answers: Answers,
    /// The wait's own `ref`, carried back.
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub reference: Option<String>,
}

/// The record an answer names (docs/api.md, "Questions and answers").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Answers {
    pub channel: String,
    pub seq: i64,
}

/// A wait as a list carries it: what a client draws without reading the
/// record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed<'a> {
    pub channel: &'a str,
    /// Who waits: the record's poster.
    pub from: &'a str,
    pub asks: &'a str,
    pub title: &'a str,
    pub text: Option<&'a str>,
    /// ms since the epoch.
    pub until: Option<i64>,
    /// The record's place in its channel, which an answer names; none on a
    /// list from before lists named it, which nothing answers.
    pub seq: Option<i64>,
    pub at: i64,
}

/// `r` as a wait, if it is one: of `KIND`, naming whom it asks and a title.
/// An `until` that is no time is none.
pub fn listed(r: &ListedRecord) -> Option<Listed<'_>> {
    if r.kind != KIND {
        return None;
    }
    let field = |name: &str| r.fields.get(name).map(String::as_str).filter(|v| !v.trim().is_empty());
    Some(Listed {
        channel: &r.channel,
        from: &r.principal,
        asks: field("asks")?,
        title: field("title")?,
        text: field("text"),
        until: field("until").and_then(|u| u.parse::<i64>().ok()).filter(|u| *u >= 0),
        seq: r.seq,
        at: r.at,
    })
}

impl Listed<'_> {
    /// Whether it waits on `who` at `now`: asks them, and its time has not
    /// passed.
    pub fn waits_on(&self, who: &str, now_ms: i64) -> bool {
        self.asks == who && self.until.is_none_or(|u| u > now_ms)
    }
}

impl Waiting {
    /// `body` as a wait, if it is one (of `KIND`, naming whom it asks and
    /// a title), keeping only what a client may offer: actions whose `op`
    /// is a kind (`valid_listed_kind`) and not `DISMISSED`, the first
    /// `ACTIONS_MAX`, labels cut to `LABEL_MAX_CHARS`. Every other field is
    /// read alone, as the shell's and iOS's reads take it: one that is no
    /// string (an `open` no path in the site, `actions` no list) is none,
    /// and the wait still a wait.
    pub fn read(body: &Value) -> Option<Waiting> {
        let text = |k: &str| body.get(k).and_then(Value::as_str);
        let said = |k: &str| text(k).filter(|v| !v.trim().is_empty()).map(str::to_string);
        if text("kind") != Some(KIND) {
            return None;
        }
        let action = |a: &Value| -> Option<WaitingAction> {
            let label = a.get("label")?.as_str().filter(|l| !l.trim().is_empty())?;
            let op = a.get("op")?.as_str().filter(|op| valid_listed_kind(op) && *op != DISMISSED)?;
            Some(WaitingAction { label: label.chars().take(LABEL_MAX_CHARS).collect(), op: op.into() })
        };
        let actions: Vec<WaitingAction> = body.get("actions").and_then(Value::as_array).map(|l| l.iter().filter_map(action).take(ACTIONS_MAX).collect()).unwrap_or_default();
        assert!(actions.len() <= ACTIONS_MAX, "a wait offers a bounded number of actions");
        Some(Waiting {
            kind: KIND.into(),
            asks: said("asks")?,
            title: said("title")?,
            text: text("text").map(str::to_string),
            until: text("until").map(str::to_string),
            open: text("open").filter(|p| place(p)).map(str::to_string),
            actions,
            reference: text("ref").map(str::to_string),
        })
    }
}

/// Whether `path` is a place in a fragment's own site: an absolute path
/// (`/trip`, `/#notes`), never another origin (`//x`, `/\x`) or a scheme.
pub fn place(path: &str) -> bool {
    let b = path.as_bytes();
    !b.is_empty() && b.len() <= OPEN_MAX_BYTES && b[0] == b'/' && b.get(1).is_none_or(|c| *c != b'/' && *c != b'\\') && !path.chars().any(char::is_control)
}

/// The answer whom a wait asks posts: `kind` one of its actions' `op` or
/// `DISMISSED`, naming the wait at (`channel`, `seq`), with its `ref`.
pub fn answer(kind: &str, channel: &str, seq: i64, reference: Option<&str>) -> WaitingAnswer {
    assert!(valid_listed_kind(kind) && valid_channel_name(channel) && seq >= 1, "an answer names a kind and a record");
    WaitingAnswer { kind: kind.into(), answers: Answers { channel: channel.into(), seq }, reference: reference.map(str::to_string) }
}

/// The post id of a person's answer to the wait at (`channel`, `seq`): one
/// per wait, so the same answer sent again from any client is one post, and
/// another answer to an answered wait is refused (409). A post id is the
/// poster's across the whole fragment, so it names the channel too: two
/// channels number their records apart.
pub fn answer_id(channel: &str, seq: i64) -> String {
    assert!(valid_channel_name(channel) && seq >= 1, "an answer's id names a record");
    format!("wait:{channel}:{seq}")
}

const _: () = assert!(LISTED_FIELDS.len() <= limits::LISTED_FIELDS_MAX, "a channel can list every field of a wait");

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn row(kind: &str, fields: &[(&str, &str)]) -> ListedRecord {
        ListedRecord { channel: "asks".into(), principal: "npub1alice".into(), kind: kind.into(), fields: fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>(), at: 5, seq: Some(9), read: Some(crate::Role::Viewer) }
    }

    /// Goal: a list's wait is one of `KIND` naming whom it asks and a
    /// title; a bad `until` is none, and it stops counting once it passes.
    /// Method: rows of every shape.
    #[test]
    fn a_list_carries_a_wait() {
        let r = row(KIND, &[("asks", "npub1bob"), ("title", "Buy tickets"), ("until", "100")]);
        let w = listed(&r).unwrap();
        assert_eq!((w.asks, w.title, w.text, w.until, w.seq, w.from), ("npub1bob", "Buy tickets", None, Some(100), Some(9), "npub1alice"));
        assert!(w.waits_on("npub1bob", 99) && !w.waits_on("npub1bob", 100), "it counts until its time");
        assert!(!w.waits_on("npub1carol", 0), "it waits on whom it asks alone");
        assert_eq!(listed(&row(KIND, &[("asks", "npub1bob"), ("title", "x"), ("until", "soon")])).unwrap().until, None);
        assert!(listed(&row(KIND, &[("asks", "npub1bob")])).is_none(), "no title, no wait");
        assert!(listed(&row(KIND, &[("asks", " "), ("title", "x")])).is_none(), "no one asked, no wait");
        assert!(listed(&row(DONE, &[("asks", "npub1bob"), ("title", "x")])).is_none(), "a wait taken back is none");
    }

    /// Goal: the record keeps only what a client may offer. Method: a body
    /// with too many actions, a bad one, a long label and a place elsewhere.
    #[test]
    fn a_wait_offers_what_a_client_may() {
        let body = json!({
            "kind": "waiting", "asks": "npub1bob", "title": "Buy tickets", "open": "//elsewhere.example", "ref": "5",
            "actions": [
                {"label": "Done", "op": "done"}, {"label": "x", "op": "not a kind"}, {"label": "No", "op": "dismissed"},
                {"label": "L".repeat(LABEL_MAX_CHARS + 5), "op": "a"}, {"label": "b", "op": "b"}, {"label": "c", "op": "c"},
            ],
        });
        let w = Waiting::read(&body).unwrap();
        assert_eq!(w.actions.iter().map(|a| a.op.as_str()).collect::<Vec<_>>(), ["done", "a", "b"]);
        assert_eq!(w.actions[1].label.chars().count(), LABEL_MAX_CHARS);
        assert_eq!((w.open, w.reference.as_deref()), (None, Some("5")));
        assert!(Waiting::read(&json!({"kind": "waiting", "asks": "npub1bob"})).is_none());
        // a field malformed is none, the wait still a wait (as the shell reads it)
        let odd = Waiting::read(&json!({"kind": "waiting", "asks": "npub1bob", "title": "Review", "actions": null, "open": 5, "ref": 7, "text": ["x"]})).unwrap();
        assert_eq!((odd.actions.len(), odd.open, odd.reference, odd.text), (0, None, None, None));
        assert_eq!(Waiting::read(&json!({"kind": "waiting", "asks": "npub1bob", "title": "Review", "actions": [5, {"label": "Done", "op": "done"}]})).unwrap().actions.len(), 1);
        assert!(Waiting::read(&json!({"kind": "turn.asked", "asks": "npub1bob", "title": "x"})).is_none());
    }

    /// Goal: a place is a path in the fragment's own site, never another.
    #[test]
    fn a_place_is_in_the_site() {
        for ok in ["/", "/trip", "/#notes", "/a?b=c"] {
            assert!(place(ok), "{ok}");
        }
        for bad in ["", "trip", "//x.example", "/\\x.example", "https://x.example", "javascript:alert(1)", "/a\nb", &format!("/{}", "a".repeat(OPEN_MAX_BYTES))] {
            assert!(!place(bad), "{bad}");
        }
    }

    /// Goal: an answer is the questions convention's, its `ref` carried.
    #[test]
    fn an_answer_names_its_wait() {
        let a = answer("done", "asks", 9, Some("5"));
        assert_eq!(serde_json::to_value(&a).unwrap(), json!({"kind": "done", "answers": {"channel": "asks", "seq": 9}, "ref": "5"}));
        assert_eq!(serde_json::to_value(answer(DISMISSED, "asks", 9, None)).unwrap(), json!({"kind": "dismissed", "answers": {"channel": "asks", "seq": 9}}));
    }

    /// Goal: two waits with one seq on two channels are answered apart, and
    /// the longest channel and seq still make a post id.
    #[test]
    fn an_answers_id_names_its_channel() {
        assert_eq!(answer_id("asks", 7), "wait:asks:7");
        assert_ne!(answer_id("asks", 7), answer_id("chores", 7));
        let longest = "a".repeat(64);
        assert!(valid_channel_name(&longest));
        assert!(crate::valid_op_id(&answer_id(&longest, i64::MAX)));
    }
}
