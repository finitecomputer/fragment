//! A person's Vault (FIN-466; docs/secrets.md, "A person's Vault"), over
//! the API: the person puts, lists and removes their secrets, each a value
//! that no answer, list or log ever names; an agent, even their own, is
//! refused every route; another person sees none of them; each refusal of
//! a bad secret writes nothing; the limit holds; set again with no value,
//! one keeps its value and goes where it is set to; a restart keeps them;
//! and the CLI lends one to an app (FIN-615, PR 12; its fills are the jobs
//! lane's, `lent`).
use anyhow::Result;
use fragment_nip98::Keys;
use serde_json::{json, Value};

use crate::api::{Api, Reply};
use crate::{Need, Suite};

/// A value no answer or log may name, random per run.
fn sentinel() -> String {
    format!("vault-sentinel-{}", Keys::generate().pubkey_hex()[..24].to_owned())
}

/// The names in `keys`' vault, as `GET /api/vault` lists them.
fn names(api: &Api, keys: &Keys) -> Result<(Reply, Vec<String>)> {
    let r = api.signed(keys, "GET", "/api/vault", None)?;
    let names = r.body["secrets"].as_array().map(|l| l.iter().filter_map(|s| s["name"].as_str().map(str::to_string)).collect()).unwrap_or_default();
    Ok((r, names))
}

fn put(api: &Api, keys: &Keys, name: &str, body: &Value) -> Result<Reply> {
    api.signed(keys, "PUT", &format!("/api/vault/{name}"), Some(body))
}

/// The CLI in `home`, `value` and a line end piped on its stdin, as a
/// person's shell pipes a secret: never on its command line.
fn piped_cli(s: &Suite, api: &Api, home: &std::path::Path, args: &[&str], value: &str) -> Result<std::process::Output> {
    use std::io::Write;
    let mut c = s.bare_cli();
    c.args(args).env("HOME", home).env("FRAGMENT_HOST", &api.base).env_remove("FRAGMENT_OUTPUT");
    let mut child = c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn()?;
    child.stdin.take().expect("piped").write_all(format!("{value}\n").as_bytes())?;
    Ok(child.wait_with_output()?)
}

/// The checks `org_keys` makes (FIN-1299), and the restart's of them, as a
/// run without an operator skips them.
const ORG_KEYS: &[&str] = &[
    "an org's admin puts a key for its people: answered with its name, hosts and the people it names, never its value, and listed so; set again with no value it keeps its value and setAt, and the same put again answers the same",
    "a person it names sees it as their org's, naming them alone, with no value; a key that does not name them they do not see",
    "set again with a new value, an org's key is replaced whole, still one, its people kept",
    "no member who is not its admin writes the org's keys (403), nor an agent, even its admin's; someone in no org lists none and writes none (403); none writes anything",
    "a key that names someone outside the org, or something that is no npub, or an agent, is refused (400), in words that say who; a write meant for another org is refused (409), and one that names no org (400); nothing is written",
    "its admin lets a person go: the key is no longer theirs to see",
    "someone who leaves the org sees none of its keys at once; its admin still sees their npub on it, may not name them again (400), and the next edit lets it go",
    "removed, an org's key is gone from its list; removed again, nothing was there",
];
const ORG_KEPT: &str = "a restart keeps an org's keys as they were";

/// What `org_keys` leaves for the lane's restart and log checks: the org's
/// admin, its list as left, and every value its keys were put with.
struct OrgKept {
    admin: Keys,
    listed: Value,
    values: Vec<String>,
}

/// An org's Vault (FIN-1299; docs/secrets.md, "An org's Vault"), over the
/// API: an operator comps dee a seat in an org of their own, and eve one in
/// it; fay is in no org. Its admin alone writes its keys, each naming its
/// people; each person named sees theirs; every refusal writes nothing;
/// someone let go, or who leaves, sees none at once.
fn org_keys(s: &mut Suite, api: &Api) -> Result<Option<OrgKept>> {
    if !s.runs("vault", &[Need::Operator]) {
        for label in ORG_KEYS.iter().chain(&[ORG_KEPT]) {
            s.skip(label, "an org needs an operator's comp, and the run has no operator key");
        }
        return Ok(None);
    }
    let operator = s.operator.clone();
    let op_session = api.sign_in("operator@e2e.test")?;
    let _ = api.approve(&op_session, &operator);
    let (dee, eve, fay) = (api.person()?, api.person()?, api.person()?);
    let (dee_id, eve_id, fay_id) = (api.identity(&dee)?, api.identity(&eve)?, api.identity(&fay)?);
    let made = api.signed(&operator, "POST", "/api/admin/seats", Some(&json!({ "email": Api::email_of(&dee), "kind": "seat" })))?;
    let org = made.body["org"]["id"].as_str().unwrap_or("").to_string();
    let org_name = made.body["org"]["name"].clone();
    let joined = api.signed(&operator, "POST", "/api/admin/seats", Some(&json!({ "email": Api::email_of(&eve), "kind": "seat", "org": org })))?;
    anyhow::ensure!(made.status == 200 && org_name.is_string() && joined.status == 200 && joined.body["seat"]["person"] == eve_id.as_str(), "an org of dee's, eve in it: {made} {joined}");
    let key = |by: &Keys, name: &str, body: Value| api.signed(by, "PUT", &format!("/api/vault/org/{name}?org={org}"), Some(&body));
    let list = |by: &Keys| api.signed(by, "GET", "/api/vault/org", None);
    let secrets = |l: &Reply| l.body["secrets"].as_array().cloned().unwrap_or_default();
    let mut both = vec![dee_id.clone(), eve_id.clone()];
    both.sort();
    let (value, rotated, own) = (sentinel(), sentinel(), sentinel());

    // valid: put by its admin, kept again with no value, listed
    let r = key(&dee, "team-linear", json!({ "value": value, "hosts": ["api.linear.app"], "people": [eve_id, dee_id] }))?;
    let kept = key(&dee, "team-linear", json!({ "hosts": ["api.linear.app"], "people": both }))?;
    let again = key(&dee, "team-linear", json!({ "hosts": ["api.linear.app"], "people": both }))?;
    let l = list(&dee)?;
    s.ok(
        ORG_KEYS[0],
        r.status == 200
            && r.body["name"] == "team-linear"
            && r.body["hosts"] == json!(["api.linear.app"])
            && r.body["people"] == json!(both)
            && r.body["agents"].as_array().is_none_or(Vec::is_empty)
            && !r.text.contains(&value)
            && kept.status == 200
            && kept.body["setAt"] == r.body["setAt"]
            && again.body == kept.body
            && l.status == 200
            && l.body["org"] == org_name
            && l.body["id"] == org.as_str()
            && l.body["admin"] == true
            && secrets(&l).len() == 1
            && secrets(&l)[0]["people"] == json!(both)
            && !l.text.contains(&value),
        format!("{r} {kept} {again} {l}"),
    );
    let theirs = key(&dee, "team-own", json!({ "value": own, "hosts": ["api.example.com"], "people": [dee_id] }))?;
    let seen = list(&eve)?;
    s.ok(
        ORG_KEYS[1],
        theirs.status == 200 && seen.status == 200 && seen.body["org"] == org_name && seen.body["admin"] == false && secrets(&seen).len() == 1 && secrets(&seen)[0]["name"] == "team-linear" && secrets(&seen)[0]["people"] == json!([eve_id]) && !seen.text.contains(&value),
        format!("{theirs} {seen}"),
    );
    let r = key(&dee, "team-linear", json!({ "value": rotated, "hosts": ["api.linear.app"], "place": { "header": "x-api-key" }, "people": both }))?;
    let l = list(&dee)?;
    s.ok(
        ORG_KEYS[2],
        r.status == 200 && r.body["place"] == json!({ "header": "x-api-key", "format": "{}" }) && r.body["people"] == json!(both) && secrets(&l).len() == 2 && !l.text.contains(&rotated) && !r.text.contains(&rotated),
        format!("{r} {l}"),
    );

    // invalid: each refused, nothing written
    let before = list(&dee)?.body;
    let (dee_agent, _) = super::delegation::agent_of(api, &dee)?;
    let by_member = key(&eve, "team-linear", json!({ "value": "v", "hosts": ["api.linear.app"], "people": [eve_id] }))?;
    let rm_by_member = api.signed(&eve, "DELETE", &format!("/api/vault/org/team-linear?org={org}"), None)?;
    let by_agent = key(&dee_agent, "team-linear", json!({ "value": "v", "hosts": ["api.linear.app"], "people": [dee_id] }))?;
    let listed_by_agent = list(&dee_agent)?;
    let outside = list(&fay)?;
    let by_outsider = key(&fay, "team-fay", json!({ "value": "v", "hosts": ["api.linear.app"], "people": [fay_id] }))?;
    s.ok(
        ORG_KEYS[3],
        by_member.status == 403
            && rm_by_member.status == 403
            && by_agent.status == 403
            && listed_by_agent.status == 403
            && outside.status == 200
            && outside.body["org"].is_null()
            && outside.body["id"].is_null()
            && outside.body["admin"] == false
            && outside.body["secrets"] == json!([])
            && by_outsider.status == 403
            && list(&dee)?.body == before,
        format!("{by_member} {rm_by_member} {by_agent} {listed_by_agent} {outside} {by_outsider}"),
    );
    let stranger = key(&dee, "team-new", json!({ "value": "v", "hosts": ["api.linear.app"], "people": [fay_id] }))?;
    let no_npub = key(&dee, "team-new", json!({ "value": "v", "hosts": ["api.linear.app"], "people": ["dee"] }))?;
    let agents = key(&dee, "team-new", json!({ "value": "v", "hosts": ["api.linear.app"], "agents": ["dee--k3x9"] }))?;
    // a page drawn for another org (its admin since moved): a valid id, not theirs
    let elsewhere = api.signed(&dee, "PUT", "/api/vault/org/team-new?org=org-0000000000000000", Some(&json!({ "value": "v", "hosts": ["api.linear.app"], "people": [dee_id] })))?;
    let rm_elsewhere = api.signed(&dee, "DELETE", "/api/vault/org/team-linear?org=org-0000000000000000", None)?;
    let unmeant = api.signed(&dee, "PUT", "/api/vault/org/team-new", Some(&json!({ "value": "v", "hosts": ["api.linear.app"], "people": [dee_id] })))?;
    let rm_unmeant = api.signed(&dee, "DELETE", "/api/vault/org/team-linear", None)?;
    s.ok(
        ORG_KEYS[4],
        stranger.status == 400
            && stranger.body["message"].as_str().is_some_and(|m| m.contains(&fay_id) && m.contains("isn't in your org"))
            && no_npub.status == 400
            && agents.status == 400
            && elsewhere.status == 409
            && rm_elsewhere.status == 409
            && unmeant.status == 400
            && rm_unmeant.status == 400
            && list(&dee)?.body == before,
        format!("{stranger} {no_npub} {agents} {elsewhere} {rm_elsewhere} {unmeant} {rm_unmeant}"),
    );

    // reverse: let go, left, removed
    let r = key(&dee, "team-linear", json!({ "hosts": ["api.linear.app"], "place": { "header": "x-api-key" }, "people": [dee_id] }))?;
    let seen = list(&eve)?;
    s.ok(ORG_KEYS[5], r.status == 200 && r.body["people"] == json!([dee_id]) && seen.status == 200 && seen.body["secrets"] == json!([]), format!("{r} {seen}"));
    let back = key(&dee, "team-linear", json!({ "hosts": ["api.linear.app"], "place": { "header": "x-api-key" }, "people": both }))?;
    let had = list(&eve)?;
    let left = api.signed(&eve, "POST", "/api/seat/leave", Some(&json!({})))?;
    let after = list(&eve)?;
    let named = secrets(&list(&dee)?).into_iter().find(|k| k["name"] == "team-linear").unwrap_or(Value::Null);
    let renamed = key(&dee, "team-linear", json!({ "hosts": ["api.linear.app"], "place": { "header": "x-api-key" }, "people": both }))?;
    let edited = key(&dee, "team-linear", json!({ "hosts": ["api.linear.app"], "place": { "header": "x-api-key" }, "people": [dee_id] }))?;
    s.ok(
        ORG_KEYS[6],
        back.status == 200
            && secrets(&had).len() == 1
            && left.status == 200
            && after.status == 200
            && after.body["org"].is_null()
            && after.body["secrets"] == json!([])
            && named["people"] == json!(both)
            && renamed.status == 400
            && edited.status == 200
            && edited.body["people"] == json!([dee_id]),
        format!("{left} {after} {named} {renamed} {edited}"),
    );
    let r = api.signed(&dee, "DELETE", &format!("/api/vault/org/team-own?org={org}"), None)?;
    let again = api.signed(&dee, "DELETE", &format!("/api/vault/org/team-own?org={org}"), None)?;
    let l = list(&dee)?;
    s.ok(
        ORG_KEYS[7],
        r.status == 200 && r.body["removed"] == true && again.status == 200 && again.body["removed"] == false && secrets(&l).len() == 1 && secrets(&l)[0]["name"] == "team-linear",
        format!("{r} {again} {l}"),
    );
    Ok(Some(OrgKept { admin: dee, listed: l.body, values: vec![value, rotated, own] }))
}

/// Every node log the run has written so far, whole.
pub(crate) fn logs(s: &Suite) -> String {
    let mut text = String::new();
    for entry in std::fs::read_dir(&s.scratch).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("node-") && name.ends_with(".log") {
            text.push_str(&std::fs::read_to_string(entry.path()).unwrap_or_default());
        }
    }
    text
}

pub fn vault(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("vault", &[Need::Node]) {
        return Ok(());
    }
    let ada = api.person()?;
    let bob = api.person()?;
    let (agent, _) = super::delegation::agent_of(api, &ada)?;
    let value = sentinel();
    let rotated = sentinel();
    let agents = json!(["ada--k3x9"]);

    // valid: put, answered and listed by name, never by value
    let r = put(api, &ada, "linear", &json!({ "value": value, "hosts": ["api.linear.app"], "agents": agents }))?;
    s.ok(
        "a person puts a secret: answered with its name, hosts, place (the default spelled out) and agents, never its value",
        r.status == 200
            && r.body["name"] == "linear"
            && r.body["hosts"] == json!(["api.linear.app"])
            && r.body["place"] == json!({ "header": "authorization", "format": "Bearer {}" })
            && r.body["agents"] == agents
            && r.body["setAt"].as_i64().is_some_and(|t| t > 0)
            && !r.text.contains(&value),
        &r,
    );
    let (l, listed) = names(api, &ada)?;
    s.ok("their list names it, and holds no value", l.status == 200 && listed == ["linear"] && !l.text.contains(&value), &l);
    let r = put(api, &ada, "linear", &json!({ "value": rotated, "hosts": ["api.linear.app"], "place": { "header": "x-api-key" }, "agents": agents }))?;
    let (l, listed) = names(api, &ada)?;
    s.ok(
        "set again, a secret is replaced whole (its value and its place), still one",
        r.status == 200 && r.body["place"] == json!({ "header": "x-api-key", "format": "{}" }) && listed == ["linear"] && !l.text.contains(&rotated),
        &r,
    );
    let r = put(api, &ada, "telegram-ada", &json!({ "value": "123456:abc-DEF", "hosts": [], "agents": agents }))?;
    s.ok("a secret with no hosts is kept, parked", r.status == 200 && r.body["hosts"] == json!([]), &r);
    let nsec = Keys::generate().secret_hex();
    let r = put(api, &ada, "nostr-ada", &json!({ "value": nsec, "hosts": ["finite.site"], "place": { "sign": "nip98" }, "agents": agents }))?;
    s.ok("a Nostr key is kept to sign, toward its hosts", r.status == 200 && r.body["place"] == json!({ "sign": "nip98" }) && !r.text.contains(&nsec), &r);

    // set again with no value: a key handed off parked, pointed at its host
    // by its person, keeps its value and the time it was set
    let kept_key = Keys::generate().secret_hex();
    let sign = json!({ "sign": "nip98" });
    let parked = put(api, &ada, "nostr-kept", &json!({ "value": kept_key, "hosts": [], "place": sign, "agents": agents }))?;
    let pointed = json!({ "hosts": ["finite.site"], "place": sign, "agents": agents });
    let r = put(api, &ada, "nostr-kept", &pointed)?;
    let again = put(api, &ada, "nostr-kept", &pointed)?;
    s.ok(
        "a parked Nostr key set again with no value goes to its new host, still a signer, its value and setAt kept; the same put again answers the same",
        parked.status == 200
            && parked.body["hosts"] == json!([])
            && r.status == 200
            && r.body["hosts"] == json!(["finite.site"])
            && r.body["place"] == sign
            && r.body["setAt"] == parked.body["setAt"]
            && again.body == r.body,
        format!("{parked} {r} {again}"),
    );
    let held = |api: &Api, name: &str| -> Result<Value> {
        let l = api.signed(&ada, "GET", "/api/vault", None)?;
        Ok(l.body["secrets"].as_array().and_then(|l| l.iter().find(|s| s["name"] == name).cloned()).unwrap_or(Value::Null))
    };
    let kept_before = held(api, "nostr-kept")?;

    // invalid: each refused, nothing written
    let before = names(api, &ada)?.1;
    for (why, name, body) in [
        ("an address for a host", "k1", json!({ "value": "v", "hosts": ["1.2.3.4"], "agents": agents })),
        ("the platform's internal host", "k1", json!({ "value": "v", "hosts": ["api.fragment.internal"], "agents": agents })),
        ("a host with a scheme", "k1", json!({ "value": "v", "hosts": ["https://api.linear.app"], "agents": agents })),
        ("no agent", "k1", json!({ "value": "v", "hosts": ["api.linear.app"], "agents": [] })),
        ("an agent that is no fragment name", "k1", json!({ "value": "v", "hosts": ["api.linear.app"], "agents": ["ada"] })),
        ("a value with a space for a query parameter", "k1", json!({ "value": "has space", "hosts": ["api.linear.app"], "place": { "query": "key" }, "agents": agents })),
        ("a value with an invisible character", "k1", json!({ "value": "has\u{200b}zwsp", "hosts": ["api.linear.app"], "agents": agents })),
        ("a name of another form", "Linear_1", json!({ "value": "v", "hosts": ["api.linear.app"], "agents": agents })),
        ("a provider's name", crate::SWAP_ROUTER, json!({ "value": "v", "hosts": ["api.linear.app"], "agents": agents })),
        ("two places", "k1", json!({ "value": "v", "hosts": ["api.linear.app"], "place": { "header": "authorization", "query": "key" }, "agents": agents })),
        ("a field it does not know", "k1", json!({ "value": "v", "hosts": ["api.linear.app"], "agents": agents, "env": "LINEAR" })),
        ("a signing key off the curve", "k1", json!({ "value": "0".repeat(64), "hosts": ["finite.site"], "place": { "sign": "nip98" }, "agents": agents })),
        ("no value for a secret not held", "k1", json!({ "hosts": ["finite.site"], "place": { "sign": "nip98" }, "agents": agents })),
        ("no value for a Nostr key set to fill", "nostr-kept", json!({ "hosts": ["finite.site"], "agents": agents })),
        ("no value for a token set to sign", "linear", json!({ "hosts": ["api.linear.app"], "place": { "sign": "nip98" }, "agents": agents })),
        ("no value toward an address", "nostr-kept", json!({ "hosts": ["1.2.3.4"], "place": { "sign": "nip98" }, "agents": agents })),
        ("no value and no agent", "nostr-kept", json!({ "hosts": ["finite.site"], "place": { "sign": "nip98" }, "agents": [] })),
    ] {
        let r = put(api, &ada, name, &body)?;
        let after = names(api, &ada)?.1;
        s.ok(&format!("{why} is refused (400), and nothing is written"), r.status == 400 && after == before, &r);
    }
    // FIN-1144: a paste's ends trimmed, a space inside kept for a header or
    // basic auth; a refusal says what and where, never the value
    let dee = api.person()?;
    let spaced = format!(" {} inside \n", sentinel());
    let header = put(api, &dee, "spaced-header", &json!({ "value": spaced, "hosts": ["api.example.com"], "place": { "header": "authorization", "format": "Token {}" }, "agents": agents }))?;
    let basic = put(api, &dee, "spaced-basic", &json!({ "value": spaced, "hosts": ["api.example.com"], "place": { "basic": "password" }, "agents": agents }))?;
    let again = put(api, &dee, "spaced-header", &json!({ "value": spaced, "hosts": ["api.example.com"], "place": { "header": "authorization", "format": "Token {}" }, "agents": agents }))?;
    s.ok(
        "a value with a space inside and spaces at its ends is kept for a header or basic auth, never named in an answer; put again, the same",
        header.status == 200 && basic.status == 200 && again.status == 200 && again.body["place"] == header.body["place"] && ![&header, &basic, &again].iter().any(|r| r.text.contains(spaced.trim())),
        format!("{header} {basic} {again}"),
    );
    let hidden = sentinel();
    let pasted = format!("{hidden}\u{200b}");
    let refused = put(api, &dee, "zwsp", &json!({ "value": pasted, "hosts": ["api.example.com"], "agents": agents }))?;
    let queried = put(api, &dee, "spaced-query", &json!({ "value": "ab cd", "hosts": ["api.example.com"], "place": { "query": "key" }, "agents": agents }))?;
    let at = hidden.chars().count();
    s.ok(
        "a refused paste says what kind of character and after which, never the value: an invisible one, and a space in a query parameter",
        refused.status == 400
            && refused.body["message"].as_str().is_some_and(|m| m.contains(&format!("an invisible character after the {at}th character")) && m.contains("copying from a message app"))
            && !refused.text.contains(&hidden)
            && queried.status == 400
            && queried.body["message"].as_str().is_some_and(|m| m.contains("a space after the 2nd character") && m.contains("query parameter")),
        format!("{refused} {queried}"),
    );
    s.ok("refused puts with no value leave the secret each named as it was", held(api, "nostr-kept")? == kept_before && held(api, "linear")?["place"] == json!({ "header": "x-api-key", "format": "{}" }), held(api, "nostr-kept")?);

    // with `held`, a put lands only on the secret as its writer read it
    // (Settings → Secrets): a new one for `none`
    let read = held(api, "linear")?;
    let rev = read["revision"].clone();
    let place = json!({ "header": "x-api-key" });
    let wider = json!({ "hosts": ["api.linear.app", "uploads.linear.app"], "place": place, "agents": agents, "held": rev });
    let stale = put(api, &ada, "linear", &json!({ "hosts": ["api.linear.app", "uploads.linear.app"], "place": place, "agents": agents, "held": "0".repeat(64) }))?;
    let taken = put(api, &ada, "linear", &json!({ "value": sentinel(), "hosts": [], "agents": agents, "held": "none" }))?;
    let unchanged = held(api, "linear")? == read;
    let onto = put(api, &ada, "linear", &wider)?;
    let behind = put(api, &ada, "linear", &json!({ "hosts": ["api.linear.app"], "place": place, "agents": agents, "held": rev }))?;
    let widened = held(api, "linear")?;
    let fresh = put(api, &ada, "k-held", &json!({ "value": "v", "hosts": [], "agents": agents, "held": "none" }))?;
    s.ok(
        "a put that names the revision it read lands only on that one: a stale one, or `none` for a name kept, is refused (409) and nothing is written; `none` makes a new one; its answer names the revision a list then reads",
        rev.as_str().is_some_and(|r| r.len() == 64)
            && stale.status == 409
            && taken.status == 409
            && unchanged
            && onto.status == 200
            && behind.status == 409
            && widened["hosts"] == json!(["api.linear.app", "uploads.linear.app"])
            && widened["revision"] != rev
            && onto.body["revision"] == widened["revision"]
            && fresh.status == 200,
        format!("{stale} {taken} {onto} {behind} {fresh}"),
    );
    // as it was, for the checks after
    put(api, &ada, "linear", &json!({ "hosts": ["api.linear.app"], "place": place, "agents": agents, "held": widened["revision"] }))?;
    // a removal that names the revision it read the same
    let k_rev = held(api, "k-held")?["revision"].as_str().unwrap_or_default().to_string();
    let stale_rm = api.signed(&ada, "DELETE", &format!("/api/vault/k-held?held={}", "0".repeat(64)), None)?;
    let kept = names(api, &ada)?.1.iter().any(|n| n == "k-held");
    let removed = api.signed(&ada, "DELETE", &format!("/api/vault/k-held?held={k_rev}"), None)?;
    s.ok(
        "a removal that names the revision it read removes only that one: a stale one is refused (409) and the secret stays",
        stale_rm.status == 409 && kept && removed.status == 200 && removed.body["removed"] == true && !names(api, &ada)?.1.iter().any(|n| n == "k-held"),
        format!("{stale_rm} {removed}"),
    );

    // who: their own agent, and another person
    let a = api.signed(&agent, "GET", "/api/vault", None)?;
    let p = put(api, &agent, "mine", &json!({ "value": "v", "hosts": ["api.linear.app"], "agents": agents }))?;
    let d = api.signed(&agent, "DELETE", "/api/vault/linear", None)?;
    let k = put(api, &agent, "nostr-kept", &json!({ "hosts": ["api.example.com"], "place": { "sign": "nip98" }, "agents": agents }))?;
    s.ok(
        "their own agent is refused every route (403), a put with no value too: it uses secrets, never sets, lists or removes one",
        a.status == 403 && p.status == 403 && d.status == 403 && k.status == 403 && names(api, &ada)?.1 == before && held(api, "nostr-kept")? == kept_before,
        format!("{a} {p} {d} {k}"),
    );
    let (b, bob_names) = names(api, &bob)?;
    let gone = api.signed(&bob, "DELETE", "/api/vault/linear", None)?;
    s.ok(
        "another person's vault is their own: it lists none of hers, and removing hers by name removes nothing",
        b.status == 200 && bob_names.is_empty() && gone.status == 200 && gone.body["removed"] == false && names(api, &ada)?.1 == before,
        format!("{b} {gone}"),
    );

    // a lend: one app's name for a secret, and nothing else of it; advances revision so a concurrent Settings edit cannot wipe it
    let lend = |keys: &Keys, secret: &str, app: &str, key: &str| api.signed(keys, "PUT", &format!("/api/vault/{secret}/apps/{app}"), Some(&json!({ "key": key })));
    let linear_before = held(api, "linear")?;
    let lent = lend(&ada, "linear", "dash--k3x9", "LINEAR")?;
    let renamed = lend(&ada, "linear", "dash--k3x9", "LINEAR_KEY")?;
    let linear_after = held(api, "linear")?;
    let stale_after_lend = put(api, &ada, "linear", &json!({ "hosts": ["api.linear.app"], "place": linear_before["place"], "agents": agents, "held": linear_before["revision"] }))?;
    let stale_rm_after_lend = api.signed(&ada, "DELETE", &format!("/api/vault/linear?held={}", linear_before["revision"].as_str().unwrap_or_default()), None)?;
    let still_lent = held(api, "linear")?;
    let keep_apps = put(
        api,
        &ada,
        "linear",
        &json!({ "hosts": ["api.linear.app"], "place": linear_after["place"], "agents": agents, "apps": linear_after["apps"], "held": linear_after["revision"] }),
    )?;
    let linear_after = held(api, "linear")?;
    s.ok(
        "a person lends a secret to an app: its binding alone changes (its hosts, place, agents and setAt as they were), its revision advances so stale puts/deletes are 409, and lent again under another name it is named once",
        lent.status == 200
            && lent.body["apps"] == json!([{ "app": "dash--k3x9", "key": "LINEAR" }])
            && lent.body["revision"].as_str().is_some_and(|r| r.len() == 64 && r != linear_before["revision"].as_str().unwrap_or_default())
            && renamed.body["apps"] == json!([{ "app": "dash--k3x9", "key": "LINEAR_KEY" }])
            && renamed.body["revision"] == still_lent["revision"]
            && renamed.body["revision"] != lent.body["revision"]
            && stale_after_lend.status == 409
            && stale_rm_after_lend.status == 409
            && still_lent["apps"] == json!([{ "app": "dash--k3x9", "key": "LINEAR_KEY" }])
            && keep_apps.status == 200
            && linear_after["apps"] == json!([{ "app": "dash--k3x9", "key": "LINEAR_KEY" }])
            && ["hosts", "place", "agents", "setAt"].iter().all(|f| linear_after[*f] == linear_before[*f])
            && !lent.text.contains(&rotated),
        format!("{lent} {renamed} {stale_after_lend} {stale_rm_after_lend} {keep_apps}"),
    );
    let (signer, missing, by_agent, bad_app) = (lend(&ada, "nostr-ada", "dash--k3x9", "NOSTR")?, lend(&ada, "nothing-here", "dash--k3x9", "K")?, lend(&agent, "linear", "dash--k3x9", "K")?, lend(&ada, "linear", "dash", "K")?);
    s.ok(
        "a lend of a key that signs is refused (400), of a secret not held 404, by their agent 403, to no app's name 400, and none writes anything",
        signer.status == 400 && missing.status == 404 && by_agent.status == 403 && bad_app.status == 400 && held(api, "linear")? == linear_after && held(api, "nostr-ada")?["apps"].is_null(),
        format!("{signer} {missing} {by_agent} {bad_app}"),
    );

    // the limit: at most 64, a 65th refused, setting one again still fine
    for i in 0..64 {
        let r = put(api, &bob, &format!("k{i}"), &json!({ "value": "v", "hosts": ["api.example.com"], "agents": agents }))?;
        anyhow::ensure!(r.status == 200, "put {i}: {r}");
    }
    let over = put(api, &bob, "k64", &json!({ "value": "v", "hosts": ["api.example.com"], "agents": agents }))?;
    let again = put(api, &bob, "k3", &json!({ "value": "w", "hosts": ["api.example.com"], "agents": agents }))?;
    s.ok("a vault keeps at most 64 secrets: a 65th is refused, and one set again is not a new one", over.status == 400 && again.status == 200 && names(api, &bob)?.1.len() == 64, format!("{over} {again}"));

    // its hosts: at most 8, the catalog's counted too, which a computer's
    // egress has room for (fragment_core::computer::egress)
    let cy = api.person()?;
    let to = |hosts: &[&str]| json!({ "value": "v", "hosts": hosts, "agents": agents });
    for i in 0..8 {
        let r = put(api, &cy, &format!("site{i}"), &to(&[&format!("h{i}.example.com")]))?;
        anyhow::ensure!(r.status == 200, "put {i}: {r}");
    }
    let ninth = put(api, &cy, "site8", &to(&["h8.example.com"]))?;
    let placed = put(api, &cy, "site0", &json!({ "hosts": ["h0.example.com", "h8.example.com"], "agents": agents }))?;
    let (_, listed) = names(api, &cy)?;
    s.ok(
        "a vault sends to at most 8 hosts: a ninth is refused (400), set with a value or without, in words that say so, and eight secrets are still listed",
        ninth.status == 400
            && ninth.body["message"].as_str().is_some_and(|m| m.contains("at most 8 hosts") && m.contains("would make 9"))
            && placed.status == 400
            && placed.body["message"].as_str().is_some_and(|m| m.contains("at most 8 hosts"))
            && listed.len() == 8,
        format!("{ninth} {placed}"),
    );
    let shared = put(api, &cy, "site8", &to(&["h3.example.com"]))?;
    let catalogs = put(api, &cy, "site9", &to(&[crate::SWAP_CONNECTION_HOST]))?;
    let moved = put(api, &cy, "site7", &to(&["h9.example.com"]))?;
    let gone = api.signed(&cy, "DELETE", "/api/vault/site1", None)?;
    let freed = put(api, &cy, "site9", &to(&["h10.example.com"]))?;
    s.ok(
        "a host another secret goes to costs nothing more, and the catalog's counts as any other; a secret moved to a new host keeps eight; one removed frees its host",
        shared.status == 200
            && catalogs.status == 400
            && catalogs.body["message"].as_str().is_some_and(|m| m.contains("at most 8 hosts") && m.contains("would make 9"))
            && moved.status == 200 && gone.status == 200 && freed.status == 200,
        format!("{shared} {catalogs} {moved} {gone} {freed}"),
    );

    // an org's Vault, kept across the restart below
    let org = org_keys(s, api)?;

    // restart: what was put is still there
    s.stop()?;
    let api = s.start(false)?;
    let (l, listed) = names(&api, &ada)?;
    s.ok("a restart keeps a vault's secrets", l.status == 200 && listed == before, &l);
    if let Some(org) = &org {
        let l = api.signed(&org.admin, "GET", "/api/vault/org", None)?;
        s.ok(ORG_KEPT, l.status == 200 && l.body == org.listed, &l);
    }
    let held = |api: &Api, name: &str| -> Result<Value> {
        let l = api.signed(&ada, "GET", "/api/vault", None)?;
        Ok(l.body["secrets"].as_array().and_then(|l| l.iter().find(|s| s["name"] == name).cloned()).unwrap_or(Value::Null))
    };
    let r = put(&api, &ada, "nostr-kept", &json!({ "hosts": ["api.example.com", "finite.site"], "place": { "sign": "nip98" }, "agents": agents }))?;
    s.ok(
        "after a restart, a kept value's secret is as it was set, and set again with no value once more",
        held(&api, "nostr-kept")? == r.body && r.status == 200 && r.body["hosts"] == json!(["api.example.com", "finite.site"]) && r.body["setAt"] == kept_before["setAt"],
        &r,
    );

    // remove: once, then nothing
    let r = api.signed(&ada, "DELETE", "/api/vault/linear", None)?;
    let again = api.signed(&ada, "DELETE", "/api/vault/linear", None)?;
    let (_, listed) = names(&api, &ada)?;
    s.ok(
        "removed, a secret is gone from the list; removed again, nothing was there",
        r.status == 200 && r.body["removed"] == true && again.status == 200 && again.body["removed"] == false && !listed.contains(&"linear".to_string()),
        format!("{r} {again}"),
    );
    let back = put(&api, &ada, "linear", &json!({ "hosts": ["api.linear.app"], "agents": agents }))?;
    s.ok("a removed secret set again with no value is refused (400), not brought back", back.status == 400 && !names(&api, &ada)?.1.contains(&"linear".to_string()), &back);

    // the CLI: a value piped on stdin, never on its command line, and never
    // in what it prints
    let home = s.dir("vault-home");
    s.login(&api, &home);
    let piped = sentinel();
    let out = piped_cli(s, &api, &home, &["vault", "set", "cli-key", "--agent", "ada--k3x9", "--to", "api.example.com", "--header", "x-api-key", "--json"], &piped)?;
    let printed = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let listed = s.cli(&api, &home, &["vault", "list"]);
    let listed_text = format!("{}{}", String::from_utf8_lossy(&listed.stdout), String::from_utf8_lossy(&listed.stderr));
    s.ok(
        "the CLI sets a secret from stdin (its line end trimmed) and lists it, never printing the value",
        out.status.success() && printed.contains("\"x-api-key\"") && !printed.contains(&piped) && listed.status.success() && listed_text.contains("cli-key  api.example.com  for ada--k3x9") && !listed_text.contains(&piped),
        format!("{printed} / {listed_text}"),
    );
    // --keep-value: no value read, its hosts set; then parked again. The
    // CLI's home is a person of its own: its key goes in parked first
    let cli_key = Keys::generate().secret_hex();
    let handed = piped_cli(s, &api, &home, &["vault", "set", "nostr-kept", "--agent", "ada--k3x9", "--sign", "nip98"], &cli_key)?;
    let kept = s.cli(&api, &home, &["vault", "set", "nostr-kept", "--agent", "ada--k3x9", "--to", "finite.site", "--sign", "nip98", "--keep-value"]);
    let kept_text = String::from_utf8_lossy(&kept.stdout).into_owned();
    let listed = String::from_utf8_lossy(&s.cli(&api, &home, &["vault", "list"]).stdout).into_owned();
    let parked = s.cli(&api, &home, &["vault", "set", "nostr-kept", "--agent", "ada--k3x9", "--sign", "nip98", "--keep-value"]);
    let parked_list = String::from_utf8_lossy(&s.cli(&api, &home, &["vault", "list"]).stdout).into_owned();
    let new = s.cli(&api, &home, &["vault", "set", "cli-new", "--agent", "ada--k3x9", "--to", "api.example.com", "--keep-value"]);
    let to_fill = s.cli(&api, &home, &["vault", "set", "nostr-kept", "--agent", "ada--k3x9", "--to", "finite.site", "--keep-value"]);
    let after = String::from_utf8_lossy(&s.cli(&api, &home, &["vault", "list"]).stdout).into_owned();
    s.ok(
        "the CLI's --keep-value points a parked key at its host and parks it again, reading no value; a new name, or a key set to fill, is refused",
        handed.status.success()
            && kept.status.success()
            && kept_text.contains("secret nostr-kept set for ada--k3x9, its value kept, toward finite.site")
            && listed.contains("nostr-kept  finite.site  for ada--k3x9")
            && parked.status.success()
            && parked_list.contains("nostr-kept  (parked)  for ada--k3x9")
            && !new.status.success()
            && String::from_utf8_lossy(&new.stderr).contains("a new one needs its value")
            && !to_fill.status.success()
            && String::from_utf8_lossy(&to_fill.stderr).contains("a Nostr key that signs")
            && after.contains("nostr-kept  (parked)  for ada--k3x9")
            && ![&kept_text, &listed, &parked_list, &after].iter().any(|t| t.contains(&cli_key)),
        format!("{kept_text} / {listed} / {parked_list} / {} / {} / {after}", String::from_utf8_lossy(&new.stderr), String::from_utf8_lossy(&to_fill.stderr)),
    );
    // an app lent one: said plainly where it is bound (SHIP IT, 2026-11-26)
    let app_value = sentinel();
    let lent = piped_cli(s, &api, &home, &["vault", "set", "cli-app", "--app", "dash--k3x9=API_KEY", "--to", "api.example.com"], &app_value)?;
    let lent_text = String::from_utf8_lossy(&lent.stdout).into_owned();
    let lent_list = String::from_utf8_lossy(&s.cli(&api, &home, &["vault", "list"]).stdout).into_owned();
    s.ok(
        "the CLI lends a secret to an app as the name its code fills, says anyone who can edit that app can make it use the key, and lists it so",
        lent.status.success()
            && lent_text.contains("secret cli-app set for dash--k3x9 as API_KEY, toward api.example.com")
            && lent_text.contains("Anyone who can edit dash--k3x9 can make it use this key.")
            && lent_list.contains("cli-app  api.example.com  for dash--k3x9=API_KEY")
            && !lent_text.contains(&app_value)
            && !lent_list.contains(&app_value),
        format!("{lent_text} / {lent_list} / {}", String::from_utf8_lossy(&lent.stderr)),
    );
    let invisible = format!("{}\u{ad}", sentinel());
    let soft = piped_cli(s, &api, &home, &["vault", "set", "cli-soft", "--agent", "ada--k3x9", "--to", "api.example.com"], &invisible)?;
    let soft_text = format!("{}{}", String::from_utf8_lossy(&soft.stdout), String::from_utf8_lossy(&soft.stderr));
    s.ok(
        "the CLI shows the Vault's words for a refused paste, what kind of character and after which, never the value",
        !soft.status.success() && soft_text.contains("an invisible character after the 39th character") && !soft_text.contains(invisible.trim_end_matches('\u{ad}')),
        &soft_text,
    );
    let empty = piped_cli(s, &api, &home, &["vault", "set", "cli-empty", "--agent", "ada--k3x9"], "")?;
    let argv = s.cli(&api, &home, &["vault", "set", "cli-argv", &piped, "--agent", "ada--k3x9"]);
    let gone = s.cli(&api, &home, &["vault", "rm", "cli-key"]);
    s.ok(
        "an empty value is refused before anything is sent, a value on the command line is no argument the CLI takes, and rm removes it",
        !empty.status.success() && !argv.status.success() && gone.status.success() && String::from_utf8_lossy(&gone.stdout).contains("secret cli-key removed"),
        format!("{} / {} / {}", String::from_utf8_lossy(&empty.stderr), String::from_utf8_lossy(&argv.stderr), String::from_utf8_lossy(&gone.stdout)),
    );

    // never in a log
    let text = logs(s);
    let org_values = org.map(|o| o.values).unwrap_or_default();
    s.ok(
        "no value put (a token, its rotation, a Nostr key, an org's key) is in any node log",
        !text.is_empty()
            && !text.contains(&value)
            && !text.contains(&rotated)
            && !text.contains(&nsec)
            && !text.contains(&kept_key)
            && !text.contains(&cli_key)
            && !text.contains(&piped)
            && !text.contains(&app_value)
            && !org_values.iter().any(|v| text.contains(v.as_str())),
        format!("{} bytes of logs", text.len()),
    );
    Ok(())
}
