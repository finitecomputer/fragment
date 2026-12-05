//! `fragment search "<question>" --in a,b`: fragments' own indexes searched
//! by their words and their meaning as one (docs/api.md, "Search across
//! fragments"), through the platform's `POST /api/search`, as whoever the
//! CLI signs as (this machine's key, or on a computer its agent). Each
//! fragment asked decides alone, as if asked by itself: a reader's role
//! there at least. One fragment is `--in a`. `fragment mcp` serves the same
//! as its `fragment-search` tool.

use std::collections::{BTreeMap, HashSet};

use anyhow::Result;
use fragment_proto::search::{Across, FoundAcross, Mode, Reached, IN_MAX};
use fragment_proto::{FragmentKind, FragmentList, MessageHit, SearchAnswer};
use serde_json::{json, Value};

use crate::api::{encode_q, Client};

/// `fragment mcp`'s search tool: a name no operation can have (an
/// operation's is `a-z`, `0-9` and `_`: `valid_op_name`).
pub const TOOL: &str = "fragment-search";

/// The question `fragment search` asks: `fields` as `name=value`, each.
pub fn across(q: String, fragments: Vec<String>, limit: Option<usize>, mode: Option<Mode>, fields: &[String], after: Option<String>, before: Option<String>) -> Result<Across, String> {
    let mut named = BTreeMap::new();
    for f in fields {
        let (name, value) = f.split_once('=').filter(|(n, v)| !n.is_empty() && !v.is_empty()).ok_or_else(|| format!("--field is name=value (kind=chat), not {f:?}"))?;
        if named.insert(name.to_string(), value.to_string()).is_some() {
            return Err(format!("--field {name} is named twice"));
        }
    }
    Ok(Across { q, fragments, limit, mode: mode.unwrap_or_default(), fields: named, after, before })
}

/// What `--all` asks: the caller's brains and Session Archive (not one
/// they archived), at most `IN_MAX` of them by name, and how many more
/// there were.
pub fn all(list: &FragmentList) -> (Vec<String>, usize) {
    let mut names: Vec<String> = list
        .fragments
        .iter()
        .filter(|f| matches!(f.kind, FragmentKind::Brain | FragmentKind::Sessions) && !f.archived)
        .map(|f| f.name.clone())
        .collect();
    names.sort();
    let left = names.len().saturating_sub(IN_MAX);
    names.truncate(IN_MAX);
    (names, left)
}

/// `asked`, each fragment named in full (a bare label resolved), asked.
pub fn search(client: &Client, mut asked: Across) -> Result<FoundAcross> {
    asked.fragments = asked.fragments.iter().map(|f| client.fragment(f)).collect::<Result<_>>()?;
    client.call_as(client.post_json("/api/search", &asked)?)
}

/// Live chat & fragment message search via `GET /api/search?q=…[&in=…][&after=…][&before=…][&archived=false]`.
/// When `in_fragments` is `Some`, each name is resolved to its full fragment name.
pub fn live(
    client: &Client,
    q: &str,
    in_fragments: Option<&[String]>,
    after: Option<&str>,
    before: Option<&str>,
    active_only: bool,
) -> Result<SearchAnswer> {
    let mut path = format!("/api/search?q={}", encode_q(q));
    if let Some(names) = in_fragments {
        if !names.is_empty() {
            let resolved: Vec<String> = names.iter().map(|f| client.fragment(f)).collect::<Result<_>>()?;
            let joined = resolved.join(",");
            path.push_str("&in=");
            path.push_str(&encode_q(&joined));
        }
    }
    if let Some(a) = after {
        path.push_str("&after=");
        path.push_str(&encode_q(a));
    }
    if let Some(b) = before {
        path.push_str("&before=");
        path.push_str(&encode_q(b));
    }
    if active_only {
        path.push_str("&archived=false");
    }
    client.call_as(client.get(&path)?)
}

/// Filters live chat `MessageHit`s by archived exclusion, optional allowed
/// fragment set (guards `--in` against older servers that ignore `&in=`),
/// optional date (`YYYY-MM-DD`) or RFC 3339 `after`/`before` bounds, and
/// optional `limit` (preserving newest-first order).
pub fn filter_messages(
    messages: Vec<MessageHit>,
    archived: &HashSet<String>,
    only_fragments: Option<&HashSet<String>>,
    after: Option<&str>,
    before: Option<&str>,
    limit: Option<usize>,
) -> Result<Vec<MessageHit>, String> {
    let parse_ms = |s: &str, flag: &str| -> Result<i64, String> {
        fragment_core::search::parse_time_ms(s).map_err(|e| format!("{flag} {e}"))
    };
    let after_ms = after.map(|s| parse_ms(s, "--after")).transpose()?;
    let before_ms = before.map(|s| parse_ms(s, "--before")).transpose()?;
    let mut out: Vec<MessageHit> = messages
        .into_iter()
        .filter(|m| !archived.contains(&m.fragment))
        .filter(|m| only_fragments.is_none_or(|only| only.contains(&m.fragment)))
        .filter(|m| after_ms.is_none_or(|a| m.at >= a))
        .filter(|m| before_ms.is_none_or(|b| m.at < b))
        .collect();
    if let Some(n) = limit {
        out.truncate(n);
    }
    Ok(out)
}

/// Splits a single total result budget (`limit`) between indexed hits and live
/// chat hits so neither source starves the other when both match, while never
/// exceeding `limit` total hits.
pub fn balance_counts(indexed_len: usize, live_len: usize, limit: usize) -> (usize, usize) {
    let live_share = live_len.min(limit / 2);
    let indexed_keep = indexed_len.min(limit - live_share);
    let live_keep = live_len.min(limit - indexed_keep);
    (indexed_keep, live_keep)
}

/// First sequence cursor for reading ~5 messages of context before `seq` (always >= 0).
fn context_after(seq: i64) -> i64 {
    (seq - 5).max(0)
}

/// Prints live chat message hits with UTC timestamp and lossless drill-down hint.
pub fn print_messages(messages: &[MessageHit]) {
    for (i, m) in messages.iter().enumerate() {
        let when = crate::chrono_like(m.at.max(0) as u64 / 1000);
        println!("{}. {} {} #{}  ({})", i + 1, m.fragment, m.channel, m.seq, when);
        println!("   {}", m.snippet.replace('\n', " "));
        println!("   context: fragment channel {} {} --after {} --limit 15", m.fragment, m.channel, context_after(m.seq));
    }
}

/// Prints unified Knowledge (`POST /api/search`) + live chat (`GET /api/search`)
/// results, suppressing `no_index` warnings for fragments that were searched live.
pub fn print_unified(answer: Option<&FoundAcross>, messages: &[MessageHit], live_searched: &HashSet<String>) {
    let mut any = false;
    if let Some(a) = answer {
        for r in &a.results {
            any = true;
            let h = &r.hit;
            let mut trail: Vec<&str> = vec![h.title.as_str()];
            trail.extend(h.context.iter().map(String::as_str));
            trail.extend(h.heading.as_deref());
            let trail: Vec<&str> = trail.into_iter().filter(|t| !t.is_empty()).collect();
            println!("{}. {} {} #{}  {}  ({})", h.rank, r.fragment, h.source, h.section, trail.join(" › "), h.signals.join("+"));
            println!("   {}", h.snippet.replace('\n', " "));
        }
        for f in a.fragments.iter().filter(|f| f.state != Reached::Searched) {
            if f.state == Reached::NoIndex && live_searched.contains(&f.name) {
                continue;
            }
            let state = serde_json::to_value(f.state).expect("a state serializes");
            let why = f.message.as_deref().map(|m| format!(": {m}")).unwrap_or_default();
            eprintln!("{} not searched ({}){why}", f.name, state.as_str().unwrap_or_default());
        }
        if a.semantic != "on" && !a.results.is_empty() {
            eprintln!("(by its words alone: you asked for words alone, or this deployment embeds nothing)");
        }
    }
    if !messages.is_empty() {
        if any {
            println!();
        }
        println!("Live chats:");
        print_messages(messages);
        any = true;
    }
    if !any {
        eprintln!("nothing found");
    }
}

/// The tool's definition: a reader's, and a read. `in` is this fragment
/// unless named.
pub fn tool() -> Value {
    json!({
        "name": TOOL,
        "description": "Search fragments' indexes by words and meaning, as one: this fragment's, or each named in `in` (a parent brain and its sources, say). Each result is a section of one of their sources (a page, a conversation), best first, named by its fragment, with a snippet of its best part. Each fragment searched is one you may read; `fragments` says how each answered. Your question is embedded once on the platform's model, paid as you.",
        "inputSchema": {
            "type": "object",
            "required": ["q"],
            "properties": {
                "q": { "type": "string", "description": "What to find, in words" },
                "in": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": IN_MAX, "description": "The fragments to search, each named in full (this one's, unless named)" },
                "limit": { "type": "integer", "minimum": 1, "maximum": fragment_proto::search::RESULTS_MAX, "description": "How many results, at most" },
                "mode": { "enum": ["hybrid", "lexical", "semantic"], "description": "By words and meaning (hybrid, the default), words alone, or meaning alone" },
                "fields": { "type": "object", "additionalProperties": { "type": "string" }, "description": "Only sources with each of these fields (\"kind\": \"chat\")" },
                "after": { "type": "string", "description": "Only sections at or after this time (RFC 3339)" },
                "before": { "type": "string", "description": "Only sections before this time" }
            },
            "additionalProperties": false
        },
        "annotations": { "readOnlyHint": true, "openWorldHint": false }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fragment_proto::{ListedFragment, Role};

    #[test]
    fn a_question_is_checked_as_it_is_named() {
        let a = across("ferry".into(), vec!["notes--k3x9".into()], Some(5), Some(Mode::Lexical), &["kind=chat".into()], None, None).unwrap();
        assert_eq!(serde_json::to_value(&a).unwrap(), json!({ "q": "ferry", "in": ["notes--k3x9"], "limit": 5, "mode": "lexical", "fields": { "kind": "chat" } }));
        assert!(across("x".into(), vec![], None, None, &["kind".into()], None, None).unwrap_err().contains("name=value"));
        assert!(across("x".into(), vec![], None, None, &["kind=a".into(), "kind=b".into()], None, None).unwrap_err().contains("twice"));
        assert_eq!(across("x".into(), vec![], None, None, &[], None, None).unwrap().mode, Mode::Hybrid);
    }

    #[test]
    fn the_tool_is_one_no_operation_can_be() {
        assert!(!fragment_proto::valid_op_name(TOOL));
        assert_eq!(tool()["inputSchema"]["required"], json!(["q"]));
        // its arguments, with `in`, are the route's question as they are
        let args = json!({ "q": "ferry", "in": ["notes--k3x9"], "mode": "semantic", "limit": 3 });
        assert!(serde_json::from_value::<Across>(args).is_ok());
    }

    /// Goal (Alex's review of #848): an agent acting for someone searches
    /// as them, so each fragment caps it by their role: the question names
    /// `for`; one acting for no one, or a key, names none.
    #[test]
    fn an_agent_acting_for_someone_searches_as_them() {
        use crate::api::{AgentMode, Signer};
        use fragment_fakes::http::{Request, Response, Server};
        use std::sync::{Arc, Mutex};
        let seen: Arc<Mutex<Vec<Option<String>>>> = Arc::default();
        let log = Arc::clone(&seen);
        let host = Server::start(
            0,
            Arc::new(move |r: &Request| {
                log.lock().unwrap().push(r.pairs.iter().find(|(k, _)| k == "for").map(|(_, v)| v.clone()));
                Response::json(200, &json!({ "results": [], "fragments": [{ "name": "notes--k3x9", "state": "denied" }], "semantic": "on" }))
            }),
        )
        .expect("start the fake host");
        let asked = || across("ferry".into(), vec!["notes--k3x9".into()], None, None, &[], None, None).unwrap();
        let for_paul = Client::new(&host.url, Signer::Agent(AgentMode { agent: "juniper--k3x9".into(), acting_for: Some("id:paul".into()) }));
        let alone = Client::new(&host.url, Signer::Agent(AgentMode { agent: "juniper--k3x9".into(), acting_for: None }));
        let key = Client::new(&host.url, crate::auth::fixed(7));
        let answer = search(&for_paul, asked()).unwrap();
        assert_eq!(answer.fragments[0].state, Reached::Denied);
        search(&alone, asked()).unwrap();
        search(&key, asked()).unwrap();
        assert_eq!(*seen.lock().unwrap(), [Some("id:paul".to_string()), None, None]);
    }

    #[test]
    fn all_is_your_brains_and_archive_by_name() {
        let row = |name: &str, kind: FragmentKind, archived: bool| {
            let mut f: ListedFragment = serde_json::from_value(json!({ "name": name, "role": "owner" })).unwrap();
            f.kind = kind;
            f.role = Role::Owner;
            f.archived = archived;
            f
        };
        let list = FragmentList {
            fragments: vec![
                row("zeta--k3x9", FragmentKind::Brain, false),
                row("chat--k3x9", FragmentKind::Chat, false),
                row("archive--k3x9", FragmentKind::Sessions, false),
                row("old--k3x9", FragmentKind::Brain, true),
                row("todo--k3x9", FragmentKind::App, false),
            ],
            limits: None,
        };
        assert_eq!(all(&list), (vec!["archive--k3x9".to_string(), "zeta--k3x9".to_string()], 0));
        let many = FragmentList { fragments: (0..IN_MAX + 3).map(|i| row(&format!("b{i:02}--k3x9"), FragmentKind::Brain, false)).collect(), limits: None };
        let (names, left) = all(&many);
        assert_eq!((names.len(), left, names[0].as_str()), (IN_MAX, 3, "b00--k3x9"));
    }

    #[test]
    fn live_search_names_for_and_optional_in() {
        use crate::api::{AgentMode, Signer};
        use fragment_fakes::http::{Request, Response, Server};
        use std::sync::{Arc, Mutex};
        type QueryLog = Arc<Mutex<Vec<Vec<(String, String)>>>>;
        let seen: QueryLog = Arc::default();
        let log = Arc::clone(&seen);
        let host = Server::start(
            0,
            Arc::new(move |r: &Request| {
                log.lock().unwrap().push(r.pairs.clone());
                Response::json(200, &json!({
                    "fragments": [],
                    "messages": [{ "fragment": "talk--k3x9", "channel": "chat", "seq": 12, "at": 1761500000000_i64, "snippet": "Kaspar prefers Tuesday email" }]
                }))
            }),
        )
        .expect("start the fake host");
        let agent = Client::new(&host.url, Signer::Agent(AgentMode { agent: "juniper--k3x9".into(), acting_for: Some("id:paul".into()) }));
        let ans = live(&agent, "Kaspar Tuesday", Some(&["talk--k3x9".into()]), Some("2025-10-01"), None, true).unwrap();
        assert_eq!(ans.messages.len(), 1);
        assert_eq!(ans.messages[0].seq, 12);
        let pairs = &seen.lock().unwrap()[0];
        assert!(pairs.iter().any(|(k, v)| k == "q" && v == "Kaspar Tuesday"), "{pairs:?}");
        assert!(pairs.iter().any(|(k, v)| k == "in" && v == "talk--k3x9"), "{pairs:?}");
        assert!(pairs.iter().any(|(k, v)| k == "after" && v == "2025-10-01"), "{pairs:?}");
        assert!(pairs.iter().any(|(k, v)| k == "archived" && v == "false"), "{pairs:?}");
        assert!(pairs.iter().any(|(k, v)| k == "for" && v == "id:paul"), "{pairs:?}");
    }

    #[test]
    fn filter_messages_excludes_archived_and_bounds_time_and_limit() {
        let hit = |f: &str, seq: i64, at: i64| MessageHit {
            fragment: f.into(),
            channel: "chat".into(),
            seq,
            at,
            snippet: format!("msg {seq}"),
        };
        let archived: HashSet<String> = ["old--k3x9".into()].into_iter().collect();
        let input = vec![
            hit("old--k3x9", 5, 1_761_800_000_000),
            hit("live--k3x9", 4, 1_761_700_000_000),
            hit("live--k3x9", 3, 1_761_500_000_000),
            hit("live--k3x9", 2, 1_761_000_000_000),
        ];
        // Date-only 2025-10-25 == 2025-10-25T00:00:00Z == 1_761_350_400_000 ms
        let kept = filter_messages(input.clone(), &archived, None, Some("2025-10-25"), None, Some(1)).unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].seq, 4);
        let kept_rfc = filter_messages(input, &archived, None, Some("2025-10-25T00:00:00Z"), None, Some(2)).unwrap();
        assert_eq!(kept_rfc.len(), 2);
        // Older-server compat: when `--in A` talks to a cell ignoring `&in=`,
        // a newer hit from B must be filtered out BEFORE applying `limit`.
        let only_a: HashSet<String> = ["chat-a--k3x9".into()].into_iter().collect();
        let older_server = vec![
            hit("chat-b--m4n5", 9, 1_761_900_000_000),
            hit("chat-a--k3x9", 4, 1_761_700_000_000),
            hit("chat-a--k3x9", 3, 1_761_500_000_000),
        ];
        let scoped = filter_messages(older_server, &HashSet::new(), Some(&only_a), None, None, Some(1)).unwrap();
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].fragment, "chat-a--k3x9");
        assert_eq!(scoped[0].seq, 4);
        assert_eq!((context_after(1), context_after(3), context_after(5), context_after(12)), (0, 0, 0, 7));
        assert_eq!(balance_counts(10, 10, 10), (5, 5));
        assert_eq!(balance_counts(8, 10, 10), (5, 5));
        assert_eq!(balance_counts(2, 10, 10), (2, 8));
        assert_eq!(balance_counts(10, 0, 10), (10, 0));
        assert_eq!(balance_counts(1, 1, 1), (1, 0));
    }
}
