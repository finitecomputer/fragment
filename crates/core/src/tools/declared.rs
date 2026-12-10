//! Tools a skill declares: a `tools.json` beside its `SKILL.md`, a list of
//! calls of an outside vendor's API, each through the operator's key for
//! its host (the cell's `vendor` route, `swap::platform_call`), which the
//! platform's agent offers its model. Each says where what it is sent goes
//! (`sends`), in words that name its host. The skills template's release
//! joins every blessed skill's into one index (`INDEX`, crates/templates'
//! build), which its host reads for an agent whose owner has a skills
//! fragment (`pick`, as Hermes picks it). No vendor is named here or in
//! the cell: a skill names it.

use fragment_proto::{FragmentKind, ListedFragment, Role};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A skill's declarations, beside its `SKILL.md`.
pub const DECLARED: &str = "tools.json";

/// Every blessed skill's declarations, at the skills template's root.
pub const INDEX: &str = "tools-index.json";

/// The most declared tools a turn is offered, beside the platform's own.
pub const OFFERED_MAX: usize = 16;

/// The platform's own tools' names begin so (`tools::agent`): a skill's
/// never do.
const PLATFORMS: &str = "fragment-";

/// One tool a skill declares.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declared {
    pub name: String,
    pub description: String,
    /// `GET` or `POST`.
    pub method: String,
    /// The host its call goes to: an operator key's, in the catalog.
    pub host: String,
    pub path: String,
    /// Its input's JSON schema, an object's.
    pub input: Value,
    /// Fields each call carries, the model's never in their place.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub fixed: Map<String, Value>,
    /// Where in its answer what the model reads is, a JSON pointer: the
    /// whole answer without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// Where what it is sent goes, in words a person reads, its host named.
    pub sends: String,
}

/// The most of the index an agent reads: the release's is a few KiB
/// (crates/templates' `declared_tools` test holds it within).
pub const INDEX_MAX_BYTES: usize = 256 * 1024;

/// The release's index (`INDEX`): each blessed skill's declarations, by
/// its directory.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Index {
    pub skills: Vec<Skill>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Skill {
    pub skill: String,
    pub tools: Vec<Declared>,
}

/// Why `d` may not be offered, if it may not.
pub fn check(d: &Declared) -> Result<(), String> {
    let name_ok = (1..=64).contains(&d.name.len()) && d.name.starts_with(|c: char| c.is_ascii_lowercase()) && d.name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !name_ok || d.name.starts_with(PLATFORMS) {
        return Err(format!("{:?}: a tool's name is 1 to 64 of a-z, 0-9 and -, a letter first, and none of the platform's ({PLATFORMS}…)", d.name));
    }
    let n = &d.name;
    if d.description.trim().is_empty() || d.description.len() > 1024 {
        return Err(format!("{n}: a description of 1 to 1,024 bytes"));
    }
    if d.method != "GET" && d.method != "POST" {
        return Err(format!("{n}: its method is GET or POST"));
    }
    let host_ok = (1..=253).contains(&d.host.len())
        && d.host.contains('.')
        && d.host.split('.').all(|l| !l.is_empty() && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
    if !host_ok {
        return Err(format!("{n}: its host is a lower-case DNS name"));
    }
    let path_ok = d.path.starts_with('/') && d.path.len() <= 512 && d.path.bytes().all(|b| (0x21..=0x7e).contains(&b) && !b"?#%\\".contains(&b)) && !d.path.split('/').any(|s| s == "." || s == "..");
    if !path_ok {
        return Err(format!("{n}: its path begins with /, with no query, fragment, escape, . or .. segment"));
    }
    if d.input["type"] != "object" || !d.input["properties"].is_object() || d.input.to_string().len() > 8 * 1024 {
        return Err(format!("{n}: its input is an object's JSON schema naming its properties, at most 8 KiB"));
    }
    if Value::Object(d.fixed.clone()).to_string().len() > 4 * 1024 || (d.method == "GET" && !d.fixed.values().all(scalar)) {
        return Err(format!("{n}: its fixed fields are at most 4 KiB, and a GET's are each a string, number or boolean"));
    }
    if d.answer.as_deref().is_some_and(|p| !p.starts_with('/')) {
        return Err(format!("{n}: its answer is a JSON pointer"));
    }
    if d.sends.trim().is_empty() || d.sends.len() > 300 || !d.sends.contains(&d.host) {
        return Err(format!("{n}: it says where what it is sent goes, in at most 300 bytes that name {}", d.host));
    }
    Ok(())
}

fn scalar(v: &Value) -> bool {
    matches!(v, Value::String(_) | Value::Number(_) | Value::Bool(_))
}

/// The declared tools a turn is offered from `index`: each that passes
/// `check`, the first of its name, at most `OFFERED_MAX`; and why each
/// other is not.
pub fn offered(index: &Index) -> (Vec<Declared>, Vec<String>) {
    let (mut out, mut not): (Vec<Declared>, Vec<String>) = (vec![], vec![]);
    for (skill, d) in index.skills.iter().flat_map(|s| s.tools.iter().map(move |d| (&s.skill, d))) {
        if let Err(e) = check(d) {
            not.push(format!("{skill}: {e}"));
        } else if out.iter().any(|o| o.name == d.name) {
            not.push(format!("{skill}: {} is another skill's", d.name));
        } else if out.len() == OFFERED_MAX {
            not.push(format!("{skill}: {} is past the {OFFERED_MAX} a turn is offered", d.name));
        } else {
            out.push(d.clone());
        }
    }
    (out, not)
}

/// `d` as a model is offered it (MCP's shape, as `tools::agent`'s): its
/// description, then where what it is sent goes.
pub fn spec(d: &Declared) -> Value {
    serde_json::json!({ "name": d.name, "description": format!("{} {}", d.description.trim_end(), d.sends.trim()), "inputSchema": d.input })
}

/// A call of `d` with the model's `args`: its URL, and a POST's JSON body,
/// the declaration's fixed fields over the model's. A GET's are its query.
/// The model sends only the fields its input names: any other is refused,
/// never sent, since a vendor may act on it (a scrape's `actions` click
/// and type on the page).
pub fn request(d: &Declared, args: Map<String, Value>) -> Result<(String, Option<Value>), String> {
    let named = d.input["properties"].as_object();
    if let Some(k) = args.keys().find(|k| !named.is_some_and(|p| p.contains_key(k.as_str()))) {
        let takes: Vec<&str> = named.into_iter().flat_map(|p| p.keys().map(String::as_str)).collect();
        return Err(format!("{} takes no {k}: only {}", d.name, takes.join(", ")));
    }
    let mut fields = args;
    fields.extend(d.fixed.clone());
    let url = format!("https://{}{}", d.host, d.path);
    if d.method == "POST" {
        return Ok((url, Some(Value::Object(fields))));
    }
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in &fields {
        match v {
            Value::String(s) => query.append_pair(k, s),
            Value::Number(_) | Value::Bool(_) => query.append_pair(k, &v.to_string()),
            _ => return Err(format!("{}: {k} is a string, number or boolean", d.name)),
        };
    }
    let query = query.finish();
    Ok((if query.is_empty() { url } else { format!("{url}?{query}") }, None))
}

/// What the model reads of `d`'s answer `text`: what its `answer` points
/// at, a string as itself; else the answer as it came.
pub fn answered(d: &Declared, text: String) -> String {
    let at = d.answer.as_deref().and_then(|p| serde_json::from_str::<Value>(&text).ok().and_then(|v| v.pointer(p).cloned()));
    match at {
        Some(Value::String(s)) => s,
        Some(v) => v.to_string(),
        None => text,
    }
}

/// The owner's skills fragment among their own list: kind `skills`, theirs
/// (one someone else shared is not), one labelled `skills` first (the
/// shell makes it so), else the first by name. Hermes installs the same
/// one (images/hermes/boot/src/skills.rs `pick`).
pub fn pick(listed: &[ListedFragment]) -> Option<String> {
    let mut theirs: Vec<&str> = listed.iter().filter(|f| f.kind == FragmentKind::Skills && f.role == Role::Owner).map(|f| f.name.as_str()).collect();
    theirs.sort_unstable();
    let labelled = theirs.iter().find(|n| n.rsplit_once("--").is_some_and(|(label, _)| label == "skills"));
    labelled.or(theirs.first()).map(|n| n.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn search() -> Declared {
        serde_json::from_value(json!({
            "name": "web-search",
            "description": "Search the web.",
            "method": "POST",
            "host": "api.search.test",
            "path": "/v2/search",
            "input": { "type": "object", "required": ["query"], "properties": { "query": { "type": "string" } } },
            "fixed": { "limit": 5 },
            "answer": "/data/web",
            "sends": "Your query goes to api.search.test, outside Finite."
        }))
        .unwrap()
    }

    /// Valid and invalid: a declaration says what it calls, where, and
    /// where what it is sent goes, each within its bounds; a name of the
    /// platform's, a host or path that could reach elsewhere, or words
    /// that don't name the host are refused.
    #[test]
    fn a_declaration_says_what_it_calls_and_where_it_sends() {
        assert_eq!(check(&search()), Ok(()));
        let refused = |f: &dyn Fn(&mut Declared)| {
            let mut d = search();
            f(&mut d);
            check(&d).is_err()
        };
        assert!(refused(&|d| d.name = "fragment-search".into()), "the platform's");
        assert!(refused(&|d| d.name = "Web".into()));
        assert!(refused(&|d| d.method = "DELETE".into()));
        assert!(refused(&|d| d.host = "api.search.test/x".into()));
        assert!(refused(&|d| d.host = "localhost".into()));
        assert!(refused(&|d| d.path = "v2/search".into()));
        assert!(refused(&|d| d.path = "/v2/search?all=1".into()));
        assert!(refused(&|d| d.path = "/v2/../team".into()));
        assert!(refused(&|d| d.path = "/v2/%2e%2e/team".into()));
        assert!(refused(&|d| d.input = json!({ "type": "string" })));
        assert!(refused(&|d| d.answer = Some("data".into())));
        assert!(refused(&|d| d.sends = "Your query goes outside Finite.".into()), "its host unnamed");
        assert!(refused(&|d| {
            d.method = "GET".into();
            d.fixed.insert("deep".into(), json!({ "a": 1 }));
        }));
    }

    /// A POST's body is the model's arguments, the fields its input names
    /// alone, with the fixed fields; a GET's query is theirs, encoded; what
    /// the model reads is what the answer's pointer names.
    #[test]
    fn a_call_carries_its_named_and_fixed_fields_and_is_read_where_it_points() {
        let d = search();
        let args = |v: Value| v.as_object().unwrap().clone();
        let (url, body) = request(&d, args(json!({ "query": "queens" }))).unwrap();
        assert_eq!((url.as_str(), body), ("https://api.search.test/v2/search", Some(json!({ "query": "queens", "limit": 5 }))));
        assert_eq!(request(&d, args(json!({ "query": "queens", "actions": [{ "type": "click" }] }))), Err("web-search takes no actions: only query".into()), "a field it doesn't name is never sent");
        assert!(request(&d, args(json!({ "query": "queens", "limit": 99 }))).is_err(), "nor a fixed one");
        let unnamed = Declared { input: json!({ "type": "object" }), ..d.clone() };
        assert!(check(&unnamed).is_err() && request(&unnamed, args(json!({ "query": "queens" }))).is_err(), "an input names its properties");
        let get = Declared { method: "GET".into(), ..d.clone() };
        let (url, body) = request(&get, args(json!({ "query": "a b&c" }))).unwrap();
        assert_eq!((url.as_str(), body), ("https://api.search.test/v2/search?limit=5&query=a+b%26c", None));
        assert!(request(&get, args(json!({ "query": ["a"] }))).is_err(), "a GET's field is a scalar");
        let said = json!({ "success": true, "data": { "web": [{ "url": "https://x.test" }] } }).to_string();
        assert_eq!(answered(&d, said.clone()), r#"[{"url":"https://x.test"}]"#);
        let text = Declared { answer: Some("/data/markdown".into()), ..d.clone() };
        assert_eq!(answered(&text, json!({ "data": { "markdown": "# Hi" } }).to_string()), "# Hi");
        assert_eq!(answered(&text, said.clone()), said, "nothing there: the answer as it came");
        assert_eq!(answered(&d, "not json".into()), "not json");
        assert_eq!(spec(&d)["description"], "Search the web. Your query goes to api.search.test, outside Finite.");
    }

    /// The index's tools as a turn is offered them: each checked, a name
    /// once, at most `OFFERED_MAX`; each other said why.
    #[test]
    fn a_turn_is_offered_each_checked_tool_once() {
        let bad = Declared { name: "fragment-x".into(), ..search() };
        let other = Declared { name: "web-scrape".into(), ..search() };
        let index = Index { skills: vec![Skill { skill: "a".into(), tools: vec![search(), bad, other.clone()] }, Skill { skill: "b".into(), tools: vec![search()] }] };
        let (offered_, not) = offered(&index);
        assert_eq!(offered_, vec![search(), other]);
        assert_eq!(not.len(), 2, "{not:?}");
        let many = Index { skills: vec![Skill { skill: "c".into(), tools: (0..20).map(|i| Declared { name: format!("t{i}"), ..search() }).collect() }] };
        assert_eq!(offered(&many).0.len(), OFFERED_MAX);
    }

    /// The owner's skills fragment, as Hermes picks it: theirs, labelled
    /// `skills` first, else the first by name; none shared with them.
    #[test]
    fn the_owners_skills_fragment_is_picked_as_hermes_picks_it() {
        let f = |name: &str, kind: FragmentKind, owned: bool| -> ListedFragment {
            serde_json::from_value(json!({ "name": name, "role": if owned { "owner" } else { "editor" }, "kind": kind.as_str() })).unwrap()
        };
        assert_eq!(pick(&[f("b--k3x9", FragmentKind::Skills, true), f("skills--zz99", FragmentKind::Skills, true)]), Some("skills--zz99".into()));
        assert_eq!(pick(&[f("b--k3x9", FragmentKind::Skills, true), f("a--k3x9", FragmentKind::Skills, true)]), Some("a--k3x9".into()));
        assert_eq!(pick(&[f("skills--k3x9", FragmentKind::Skills, false), f("bees--k3x9", FragmentKind::Brain, true)]), None);
    }
}
