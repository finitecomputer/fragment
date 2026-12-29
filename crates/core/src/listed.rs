//! Listed records (docs/api.md, "Listed records"): a channel that declares
//! `listed` puts each member's newest record of the kinds it names on its
//! members' rows in their lists, so a list says what the people and agents
//! in each fragment are doing (a chat's agents: working, waiting) without
//! anyone reading the channel. The fragment keeps each member's newest
//! about each thing (`about`: its `ref`, else its channel), so a wait about
//! one thing stands beside a poster's others, and a chat's turns, about
//! their channel, are each its poster's last word there. The index outbox
//! that carries a row's face carries them, each row only the records of the
//! channels its role may read, those asking its member first (`for_row`).
//! An answer to one (docs/api.md, "Questions and answers") takes it off
//! every row at once: a question answered waits on no one.
//!
//! The platform never reads what a kind means. As search reads a message
//! (`search::record_text`), it reads a record's body by the chat's
//! convention (docs/chat-records.md): its kind is the body's `kind`, a
//! string, and what a list carries of it is the body's fields the channel
//! names that are strings, each cut short.

use std::collections::BTreeMap;

use fragment_proto::{limits, ListedDecl, ListedRecord, Role};
use serde_json::Value;

/// What a list carries of a record: its kind and its listed fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub kind: String,
    pub fields: BTreeMap<String, String>,
}

/// What `decl` lists of a record's body: `None` when the body names no kind
/// it lists. A listed field that is absent or no string is left out.
pub fn shown(decl: &ListedDecl, body: &Value) -> Option<Shown> {
    assert!(decl.fields.len() <= limits::LISTED_FIELDS_MAX, "a checked manifest's listed fields are bounded");
    let kind = body.as_object()?.get("kind")?.as_str()?;
    if !decl.kinds.iter().any(|k| k == kind) {
        return None;
    }
    let mut fields = BTreeMap::new();
    for field in &decl.fields {
        if let Some(text) = body.get(field).and_then(Value::as_str) {
            fields.insert(field.clone(), cut(text));
        }
    }
    assert!(fields.values().all(|v| v.chars().count() <= limits::LISTED_VALUE_MAX_CHARS), "a listed value is cut to its bound");
    Some(Shown { kind: kind.to_string(), fields })
}

/// What a record is about, the key its poster's records on `channel` are
/// kept by, one each: its body's `ref` (a string; one longer than a listed
/// value is kept by its SHA-256, so two never share a key by a prefix),
/// else its channel.
pub fn about(channel: &str, body: &Value) -> String {
    match body.get("ref").and_then(Value::as_str) {
        Some(r) if r.chars().count() > limits::LISTED_VALUE_MAX_CHARS => {
            use sha2::{Digest, Sha256};
            format!("sha256:{}", hex::encode(Sha256::digest(r.as_bytes())))
        }
        Some(r) if !r.is_empty() => r.to_string(),
        _ => channel.to_string(),
    }
}

/// Whom a record asks (its body's `asks`, cut as a listed value is), as
/// the platform reads a question (`permit::may_answer`).
pub fn asks(body: &Value) -> Option<String> {
    body.get("asks").and_then(Value::as_str).map(cut)
}

/// At most `LISTED_VALUE_MAX_CHARS` characters of `text`.
fn cut(text: &str) -> String {
    text.chars().take(limits::LISTED_VALUE_MAX_CHARS).collect()
}

/// A member's newest listed record as the fragment keeps it, and sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub shown: Shown,
    pub seq: i64,
    pub at: i64,
}

/// Whether a member's new record of a listed kind is sent to the lists:
/// when it shows something other than the one sent, or the same once it is
/// `LISTED_FRESH_MS` newer, so a list tells a poster still at it from one
/// gone quiet. Back-to-back records that change nothing send nothing,
/// except a question (`question`: it `asks` someone, `permit::may_answer`),
/// which is a new one however it reads: whom it asks answers it by its own
/// seq, which the lists name. A record no newer than the one kept (a
/// rebuild ahead of it) sends nothing either: a late record never undoes a
/// newer one.
pub fn moves(kept: Option<&Kept>, shown: &Shown, seq: i64, at: i64, question: bool) -> bool {
    let Some(kept) = kept else { return true };
    if seq <= kept.seq {
        return false;
    }
    question || kept.shown != *shown || at - kept.at >= limits::LISTED_FRESH_MS
}

/// What a kept record shows under `decl` as installed now: nothing when
/// its kind is listed no more, and only the fields listed still. The copy
/// may be older than the install (its rebuild failed, or has not run), so
/// every row is made through this.
pub fn still(decl: &ListedDecl, kept: Shown) -> Option<Shown> {
    if !decl.kinds.contains(&kept.kind) {
        return None;
    }
    let Shown { kind, mut fields } = kept;
    fields.retain(|field, _| decl.fields.contains(field));
    assert!(fields.len() <= decl.fields.len(), "a record shows the fields listed, at most");
    Some(Shown { kind, fields })
}

/// A kept record as rows are made of it: the role that may read its
/// channel (as the channel's one read check answered), whom it asks, if
/// anyone, and the record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub read: Role,
    pub asks: Option<String>,
    pub record: ListedRecord,
}

/// The listed records the row of `member` at `role` carries: of `all` (the
/// newest first), those its role may read, at most `LISTED_POSTERS_MAX`,
/// those asking `member` taken first, so no number of others crowds out
/// what waits on them, then the newest; the newest first.
pub fn for_row(all: &[Listing], role: Role, member: &str) -> Vec<ListedRecord> {
    let me = crate::npub::display(member);
    let readable: Vec<&Listing> = all.iter().filter(|l| role >= l.read).collect();
    let theirs: Vec<bool> = readable.iter().map(|l| l.asks.as_deref().is_some_and(|a| crate::npub::display(a) == me)).collect();
    let asking = theirs.iter().filter(|t| **t).count().min(limits::LISTED_POSTERS_MAX);
    let (mut taken_asking, mut taken_others) = (0, 0);
    let mut rows = Vec::with_capacity(limits::LISTED_POSTERS_MAX);
    for (l, theirs) in readable.iter().zip(&theirs) {
        let take = if *theirs { taken_asking < asking } else { taken_others < limits::LISTED_POSTERS_MAX - asking };
        if !take {
            continue;
        }
        if *theirs {
            taken_asking += 1;
        } else {
            taken_others += 1;
        }
        rows.push(l.record.clone());
    }
    assert!(rows.len() <= limits::LISTED_POSTERS_MAX, "a row carries a bounded number of listed records");
    rows
}

/// Of a row's listed records (each with the role that may read its
/// channel, the newest first), those `role` may read: an agent's list
/// read for its owner, from their row (cell/src/lib.rs `reachable`).
pub fn for_role(all: &[(Role, ListedRecord)], role: Role) -> Vec<ListedRecord> {
    let rows: Vec<ListedRecord> = all.iter().filter(|(read, _)| role >= *read).take(limits::LISTED_POSTERS_MAX).map(|(_, r)| r.clone()).collect();
    assert!(rows.len() <= limits::LISTED_POSTERS_MAX, "a row carries a bounded number of listed records");
    rows
}

/// Whether a listed record is one a fragment sends: a list refuses any
/// other (principal.rs).
pub fn valid(r: &ListedRecord) -> bool {
    let fields_valid = r.fields.len() <= limits::LISTED_FIELDS_MAX
        && r.fields.iter().all(|(k, v)| fragment_proto::valid_listed_field(k) && v.chars().count() <= limits::LISTED_VALUE_MAX_CHARS);
    fragment_proto::valid_channel_name(&r.channel) && crate::npub::is_identity(&r.principal) && fragment_proto::valid_listed_kind(&r.kind) && fields_valid && r.at >= 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn decl() -> ListedDecl {
        ListedDecl { kinds: vec!["turn.start".into(), "turn.asked".into(), "turn.end".into()], fields: vec!["asks".into(), "turn".into()] }
    }

    fn shown_of(kind: &str, fields: &[(&str, &str)]) -> Shown {
        Shown { kind: kind.into(), fields: fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }
    }

    /// Goal: only a body naming a listed kind counts, and a list carries its
    /// listed fields that are strings, cut short, and nothing else of it.
    /// Method: bodies of every shape against one declaration.
    #[test]
    fn a_record_shows_its_kind_and_listed_fields() {
        let d = decl();
        let asked = json!({ "kind": "turn.asked", "turn": "t1", "asks": "npub1paul", "text": "never carried" });
        assert_eq!(shown(&d, &asked), Some(shown_of("turn.asked", &[("asks", "npub1paul"), ("turn", "t1")])));
        assert_eq!(shown(&d, &json!({ "kind": "turn.end", "turn": 7, "asks": null })), Some(shown_of("turn.end", &[])), "a field that is no string is left out");
        for none in [json!({ "kind": "turn.step" }), json!({ "text": "a message" }), json!({ "kind": 1 }), json!("turn.start"), json!(["turn.start"]), json!(null)] {
            assert_eq!(shown(&d, &none), None, "{none} lists nothing");
        }
        let long = "x".repeat(limits::LISTED_VALUE_MAX_CHARS * 2);
        let s = shown(&d, &json!({ "kind": "turn.start", "turn": long })).unwrap();
        assert_eq!(s.fields["turn"].chars().count(), limits::LISTED_VALUE_MAX_CHARS, "a long value is cut");
        let wide = "é".repeat(limits::LISTED_VALUE_MAX_CHARS + 1);
        let s = shown(&d, &json!({ "kind": "turn.start", "turn": wide })).unwrap();
        assert_eq!(s.fields["turn"], "é".repeat(limits::LISTED_VALUE_MAX_CHARS), "cut on a character, never inside one");
    }

    /// Goal: a member's records send a change only when it shows something
    /// new, or the same once it has gone a minute; a replay or a record
    /// older than the one kept sends nothing. Method: `moves` over a kept
    /// record and its successors.
    #[test]
    fn a_record_moves_the_list_only_when_it_says_more() {
        let working = shown_of("turn.start", &[("turn", "t1")]);
        assert!(moves(None, &working, 1, 1000, false), "a member's first listed record is sent");
        let kept = Kept { shown: working.clone(), seq: 4, at: 1000 };
        assert!(!moves(Some(&kept), &working, 5, 1000 + limits::LISTED_FRESH_MS - 1, false), "the same again within a minute sends nothing");
        assert!(moves(Some(&kept), &working, 5, 1000 + limits::LISTED_FRESH_MS, false), "the same a minute on is sent, so its time moves");
        assert!(moves(Some(&kept), &shown_of("turn.end", &[("turn", "t1")]), 5, 1001, false), "another kind is sent at once");
        assert!(moves(Some(&kept), &shown_of("turn.start", &[("turn", "t2")]), 5, 1001, false), "another field is sent at once");
        assert!(!moves(Some(&kept), &shown_of("turn.end", &[]), 4, 9_999_999, false), "the record kept, again, sends nothing");
        assert!(!moves(Some(&kept), &shown_of("turn.end", &[]), 3, 9_999_999, false), "an older record never undoes a newer one");
        assert!(moves(Some(&kept), &working, 5, 1001, true), "a question asked again is a new one, sent at once: its seq is what it is answered by");
        assert!(!moves(Some(&kept), &working, 4, 1001, true), "and never undoes a newer one either");
    }

    /// Goal: a kept record older than the install shows only what is
    /// listed now. Method: one kept record under declarations that drop its
    /// kind, a field, or neither.
    #[test]
    fn a_kept_record_shows_only_what_is_listed_still() {
        let kept = shown_of("turn.asked", &[("asks", "npub1p"), ("turn", "t1")]);
        assert_eq!(still(&decl(), kept.clone()), Some(kept.clone()), "listed as it was: the same");
        let fewer = ListedDecl { kinds: vec!["turn.asked".into()], fields: vec!["asks".into()] };
        assert_eq!(still(&fewer, kept.clone()), Some(shown_of("turn.asked", &[("asks", "npub1p")])), "a field listed no more is dropped");
        let other = ListedDecl { kinds: vec!["turn.end".into()], fields: vec!["asks".into(), "turn".into()] };
        assert_eq!(still(&other, kept), None, "a kind listed no more shows nothing");
    }

    /// Goal: a row carries only the records of channels its role may read,
    /// the newest first and bounded. Method: records of a viewers' and an
    /// editors' channel, read at each role.
    #[test]
    fn a_row_carries_what_its_role_reads() {
        let record = |channel: &str, at: i64| ListedRecord { channel: channel.into(), principal: "npub1x".into(), kind: "k".into(), fields: BTreeMap::new(), at, seq: Some(at), read: None };
        let all = vec![(Role::Editor, record("secret", 3)), (Role::Viewer, record("work", 2)), (Role::Public, record("wall", 1))];
        let channels = |role| for_role(&all, role).into_iter().map(|r| r.channel).collect::<Vec<_>>();
        assert_eq!(channels(Role::Owner), ["secret", "work", "wall"]);
        assert_eq!(channels(Role::Editor), ["secret", "work", "wall"]);
        assert_eq!(channels(Role::Viewer), ["work", "wall"], "a viewer's row never carries an editors' channel");
        assert_eq!(channels(Role::Public), ["wall"]);
        let many: Vec<(Role, ListedRecord)> = (0..limits::LISTED_POSTERS_MAX as i64 + 5).map(|i| (Role::Viewer, record("work", 100 - i))).collect();
        let rows = for_role(&many, Role::Viewer);
        assert_eq!(rows.len(), limits::LISTED_POSTERS_MAX, "at most the bound");
        assert_eq!(rows[0].at, 100, "the newest first, as given");
    }

    /// Goal: a record is kept by what it is about: its `ref`, else its
    /// channel. Method: bodies with and without one.
    #[test]
    fn a_record_is_about_its_ref_else_its_channel() {
        assert_eq!(about("asks", &json!({ "kind": "waiting", "ref": "7" })), "7");
        for none in [json!({ "kind": "turn.asked" }), json!({ "ref": "" }), json!({ "ref": 7 }), json!({ "ref": null }), json!("x")] {
            assert_eq!(about("work", &none), "work", "{none} is about its channel");
        }
        let long = "r".repeat(limits::LISTED_VALUE_MAX_CHARS);
        assert_eq!(about("asks", &json!({ "ref": long })), long, "a ref as long as a listed value is itself");
        let (one, two) = (format!("{long}1"), format!("{long}2"));
        let (a, b) = (about("asks", &json!({ "ref": one })), about("asks", &json!({ "ref": two })));
        assert!(a.starts_with("sha256:") && a.chars().count() <= limits::LISTED_VALUE_MAX_CHARS, "a longer one is kept by its digest: {a}");
        assert_ne!(a, b, "two refs sharing a listed value's prefix are two things");
        assert_eq!(a, about("asks", &json!({ "ref": one })), "and the same ref is the same thing");
        assert_eq!(asks(&json!({ "asks": "npub1bob" })).as_deref(), Some("npub1bob"));
        assert_eq!(asks(&json!({ "asks": 3 })), None);
    }

    /// Goal: a row carries what waits on its member however many newer
    /// records are others', still the newest first and bounded. Method:
    /// more waits on someone else than a row carries, all newer than one on
    /// its member, and more on its member than a row carries.
    #[test]
    fn a_row_keeps_what_asks_its_member() {
        let (bob, carol) = (crate::npub::encode(&"b0".repeat(32)), crate::npub::encode(&"c0".repeat(32)));
        let listing = |asks: Option<&str>, at: i64| Listing {
            read: Role::Viewer,
            asks: asks.map(str::to_string),
            record: ListedRecord { channel: "asks".into(), principal: carol.clone(), kind: "waiting".into(), fields: BTreeMap::new(), at, seq: Some(at), read: Some(Role::Viewer) },
        };
        let mut all: Vec<Listing> = (0..limits::LISTED_POSTERS_MAX as i64 + 4).map(|i| listing(Some(&carol), 1000 - i)).collect();
        all.insert(0, listing(None, 2000));
        all.push(listing(Some(&bob), 10));
        let row = for_row(&all, Role::Viewer, &bob);
        assert_eq!(row.len(), limits::LISTED_POSTERS_MAX, "at most the bound");
        assert_eq!(row.last().map(|r| r.at), Some(10), "bob's wait rides his row, the oldest of all, last as the newest come first");
        assert!(row.windows(2).all(|w| w[0].at >= w[1].at), "the newest first");
        assert_eq!(for_row(&all, Role::Viewer, &carol).len(), limits::LISTED_POSTERS_MAX, "carol's row: what asks her fills it");
        assert!(for_row(&all, Role::Viewer, &carol).iter().all(|r| r.at != 10 && r.at != 2000), "and nothing else then");
        assert!(for_row(&all, Role::Public, &bob).is_empty(), "never what its role may not read");
        assert_eq!(crate::npub::display(&"b0".repeat(32)), bob, "whom it asks is matched as an identity, however written");
        let few = vec![listing(Some(&carol), 5), listing(None, 4), listing(Some(&bob), 3)];
        assert_eq!(for_row(&few, Role::Viewer, &bob).iter().map(|r| r.at).collect::<Vec<_>>(), [5, 4, 3], "under the bound, a row carries all it reads, as it did");
    }

    /// Goal: a list takes only what a fragment sends. Method: one valid
    /// record, then each of its parts made invalid.
    #[test]
    fn a_list_takes_only_valid_records() {
        let npub = crate::npub::encode(&"ab".repeat(32));
        let good = ListedRecord { channel: "work".into(), principal: npub, kind: "turn.asked".into(), fields: [("asks".to_string(), "npub1p".to_string())].into(), at: 1, seq: Some(1), read: Some(Role::Viewer) };
        assert!(valid(&good));
        let bad: Vec<ListedRecord> = vec![
            ListedRecord { channel: "Work".into(), ..good.clone() },
            ListedRecord { principal: "anon:abc".into(), ..good.clone() },
            ListedRecord { kind: "turn asked".into(), ..good.clone() },
            ListedRecord { fields: [("kind".to_string(), "x".to_string())].into(), ..good.clone() },
            ListedRecord { fields: [("asks".to_string(), "x".repeat(limits::LISTED_VALUE_MAX_CHARS + 1))].into(), ..good.clone() },
            ListedRecord { fields: (0..=limits::LISTED_FIELDS_MAX).map(|i| (format!("f{i}"), String::new())).collect(), ..good.clone() },
            ListedRecord { at: -1, ..good.clone() },
        ];
        for r in bad {
            assert!(!valid(&r), "{r:?} is refused");
        }
    }
}
