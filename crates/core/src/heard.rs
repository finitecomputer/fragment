//! What an agent on the platform hears in a chat (docs/chat-records.md,
//! "`chat`"): the record a wake names starts a turn of its, or nothing.
//! The rule is the bridge's (images/bridge/src/engine.rs, `addressed`),
//! less what the platform's runtime does not do yet: another agent's words
//! (a hand-off), a door's and the platform's own records start nothing.

use serde_json::Value;

/// The agent that may answer, as its chat's members name it: its identity
/// (an npub), its name and its agent fragment's label, either of which a
/// mention names it by.
pub struct Me<'a> {
    pub identity: &'a str,
    pub name: &'a str,
    pub label: &'a str,
}

/// One of the chat's members: an npub, whether it is an agent, and when it
/// was added.
pub struct Member<'a> {
    pub principal: &'a str,
    pub agent: bool,
    pub added_at: i64,
}

/// A record of the chat, as the platform keeps it: its principal (an npub,
/// `anon:…` or `platform`), who wrote it (`author`, absent on an older
/// record), when, and its body.
pub struct Said<'a> {
    pub principal: &'a str,
    pub author: Option<&'a str>,
    pub at: i64,
    pub body: &'a Value,
}

/// A message the agent answers: its words, who asked (the record's
/// principal), and whether app code wrote it, so that no one asked.
#[derive(Debug, PartialEq, Eq)]
pub struct Message {
    pub text: String,
    pub asker: String,
    pub code: bool,
    pub visuals: bool,
    pub reply_to: Option<i64>,
}

/// The message `said` is for `me`, among `members`, or none. A person's
/// message, or app code's, posted since `me` joined is answered when its
/// `to` names `me`; with no `to`, when it mentions `me`, else when `me` is
/// the lead (the first agent added).
pub fn heard(me: &Me<'_>, members: &[Member<'_>], said: &Said<'_>) -> Option<Message> {
    if said.principal.starts_with(crate::npub::ANON_PREFIX) || matches!(said.author, Some("door" | "platform" | "agent")) {
        return None;
    }
    let mine = members.iter().find(|m| m.principal == me.identity)?;
    let from_agent = said.principal == me.identity || members.iter().any(|m| m.agent && m.principal == said.principal);
    if from_agent || said.at < mine.added_at {
        return None;
    }
    let (text, to) = match said.body {
        Value::String(text) => (text.as_str(), &[][..]),
        Value::Object(o) if o.get("kind").is_none_or(|k| k == "message") && !o.contains_key("heard") => {
            let to = o.get("to").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
            (o.get("text").and_then(Value::as_str)?, to)
        }
        _ => return None,
    };
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let answers = match to.is_empty() {
        false => to.iter().any(|t| t.as_str() == Some(me.identity)),
        true => {
            let named = |w: &String| w.eq_ignore_ascii_case(me.name) || w.eq_ignore_ascii_case(me.label);
            mentions(text).iter().any(named) || lead(members) == Some(me.identity)
        }
    };
    answers.then(|| Message {
        text: text.to_string(),
        asker: said.principal.to_string(),
        code: said.author == Some("code"),
        visuals: said.body.get("visuals").and_then(Value::as_u64) == Some(1),
        reply_to: said.body.get("reply_to").and_then(Value::as_i64).filter(|&seq| seq > 0),
    })
}

/// The chat's lead: its first agent added (by `added_at`, then principal).
fn lead<'a>(members: &[Member<'a>]) -> Option<&'a str> {
    members.iter().filter(|m| m.agent).min_by(|a, b| (a.added_at, a.principal).cmp(&(b.added_at, b.principal))).map(|m| m.principal)
}

/// The words a text `@mentions`, lower case: `[A-Za-z0-9_-]+` after an
/// `@` that no word character comes before (as the bridge's
/// `records::mentions` reads them).
pub fn mentions(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut out = Vec::new();
    let mut i = 0;
    // bounded by the text's length: each pass moves `i` forward
    while i < bytes.len() {
        if bytes[i] == b'@' && !(i > 0 && word(bytes[i - 1])) {
            let start = i + 1;
            let end = start + bytes[start..].iter().take_while(|&&b| word(b) || b == b'-').count();
            if end > start {
                out.push(text[start..end].to_ascii_lowercase());
            }
            i = end.max(i + 1);
        } else {
            i += 1;
        }
    }
    out
}

/// Whether a turn in a chat may draw on all of its agent's memory: only
/// where no one but the agent's owner may read it (`visibility` `members`,
/// the chat theirs) and its members are only them and the agent. Another's
/// agent reads for its owner, and the owner's other agents for whoever
/// asks them; anywhere else a turn draws on that chat's memory alone.
/// Npubs, as the chat lists them.
pub fn owner_alone(me: &str, owner: &str, chat_owner: &str, visibility: &str, members: &[&str]) -> bool {
    visibility == "members" && chat_owner == owner && members.iter().all(|m| *m == owner || *m == me)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: all of an agent's memory reaches only a chat its owner alone
    /// reads with it; any other member, person or agent (even the owner's
    /// own), another owner, or a chat anyone else may open keeps it to that
    /// chat's.
    #[test]
    fn all_its_memory_only_where_its_owner_alone_reads() {
        let (me, owner) = ("npub1me", "npub1owner");
        assert!(owner_alone(me, owner, owner, "members", &[owner, me]));
        assert!(owner_alone(me, owner, owner, "members", &[me]));
        for others in [&[owner, me, "npub1friend"][..], &[owner, me, "npub1owners-other-agent"], &[owner, me, "npub1someones-agent"]] {
            assert!(!owner_alone(me, owner, owner, "members", others), "{others:?}");
        }
        assert!(!owner_alone(me, owner, "npub1friend", "members", &[owner, me]), "another's chat");
        for open in ["link", "public", ""] {
            assert!(!owner_alone(me, owner, owner, open, &[owner, me]), "{open:?}");
        }
    }
    use serde_json::json;

    const ME: Me<'static> = Me { identity: "npub1me", name: "Juniper", label: "juniper" };
    const PERSON: &str = "npub1person";
    const OTHER_AGENT: &str = "npub1rowan";

    fn members(lead: bool) -> Vec<Member<'static>> {
        let (mine, theirs) = if lead { (10, 20) } else { (20, 10) };
        vec![
            Member { principal: PERSON, agent: false, added_at: 1 },
            Member { principal: ME.identity, agent: true, added_at: mine },
            Member { principal: OTHER_AGENT, agent: true, added_at: theirs },
        ]
    }

    fn said<'a>(principal: &'a str, author: Option<&'a str>, body: &'a Value) -> Said<'a> {
        Said { principal, author, at: 100, body }
    }

    fn answered(lead: bool, s: &Said<'_>) -> Option<Message> {
        heard(&ME, &members(lead), s)
    }

    /// Goal: a person's message is answered by whom it names (`to`, else a
    /// mention by name or label, any case), else by the lead alone.
    #[test]
    fn a_message_is_answered_by_whom_it_names_else_by_the_lead() {
        let plain = json!({ "text": " hi there " });
        let got = answered(true, &said(PERSON, Some("person"), &plain)).expect("the lead answers");
        assert_eq!(got, Message { text: "hi there".into(), asker: PERSON.into(), code: false, visuals: false, reply_to: None });
        assert_eq!(answered(false, &said(PERSON, Some("person"), &plain)), None, "not the lead, not named");
        for text in ["hey @Juniper look", "@juniper", "(@JUNIPER)"] {
            let b = json!({ "text": text });
            assert!(answered(false, &said(PERSON, None, &b)).is_some(), "{text}");
        }
        let to_me = json!({ "text": "for you", "to": [ME.identity] });
        assert!(answered(false, &said(PERSON, None, &to_me)).is_some());
        // `to` outranks a mention and the lead
        let to_them = json!({ "text": "@juniper look", "to": [OTHER_AGENT] });
        assert_eq!(answered(true, &said(PERSON, None, &to_them)), None);
        let bare = json!("just words");
        assert!(answered(true, &said(PERSON, None, &bare)).is_some(), "a bare string is a message");
        let kind = json!({ "kind": "message", "text": "typed" });
        assert!(answered(true, &said(PERSON, None, &kind)).is_some());
    }

    #[test]
    fn only_known_visuals_and_positive_quote_sequences_are_heard() {
        let read = |body: Value| answered(true, &said(PERSON, None, &body)).unwrap();
        let m = read(json!({"text":"change it", "visuals":1, "reply_to":123}));
        assert!(m.visuals);
        assert_eq!(m.reply_to, Some(123));
        for bad in [json!(null), json!(true), json!("1"), json!(0), json!(-1), json!(1.5), json!(u64::MAX)] {
            let m = read(json!({"text":"plain", "visuals":bad, "reply_to":bad}));
            assert!(!m.visuals);
            assert_eq!(m.reply_to, None);
        }
        assert!(!read(json!({"text":"future", "visuals":2})).visuals);
    }

    /// Goal: app code's words are heard as a message credited to no one.
    #[test]
    fn app_codes_words_are_heard_as_no_ones() {
        let b = json!({ "text": "a form was sent" });
        let got = answered(true, &said(PERSON, Some("code"), &b)).expect("heard");
        assert!(got.code);
    }

    /// Goal: nothing else starts a turn: an anonymous visitor's, another
    /// agent's or its own words, a door's or the platform's records, a
    /// record from before it joined, one of another kind or with no words,
    /// and any record of a chat it is no member of.
    #[test]
    fn nothing_else_starts_a_turn() {
        let b = json!({ "text": "hello" });
        for (principal, author) in [("anon:abc", None), (OTHER_AGENT, None), (ME.identity, Some("agent")), (PERSON, Some("door")), (PERSON, Some("platform")), (PERSON, Some("agent"))] {
            assert_eq!(answered(true, &said(principal, author, &b)), None, "{principal} {author:?}");
        }
        let early = Said { at: 5, ..said(PERSON, None, &b) };
        assert_eq!(answered(true, &early), None, "posted before it joined");
        for body in [json!({ "kind": "stop", "turn": "t" }), json!({ "text": "   " }), json!({ "text": 3 }), json!({ "text": "x", "heard": { "via": "slack" } }), json!(7)] {
            assert_eq!(answered(true, &said(PERSON, None, &body)), None, "{body}");
        }
        let gone: Vec<Member<'_>> = members(true).into_iter().filter(|m| m.principal != ME.identity).collect();
        assert_eq!(heard(&ME, &gone, &said(PERSON, None, &b)), None, "not a member");
    }

    /// Goal: mentions are read as the bridge reads them.
    #[test]
    fn mentions_read_as_the_bridges() {
        assert_eq!(mentions("@a hi @B-c, mail@x.org @ @_d"), ["a", "b-c", "_d"]);
        assert!(mentions("").is_empty());
    }
}
