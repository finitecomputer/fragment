//! Search across fragments (docs/api.md, "Search across fragments"): one
//! question asked of several fragments' indexes as one, as the signer.
//! Two fragments written through the upsert API, a third with no index:
//! the owner's question finds both indexes' sections merged, embedded
//! once, and says the third has none; a viewer of one finds that one's
//! alone, the other denied; a member removed finds nothing more; a source
//! a push deleted never shows; words alone embed nothing; by words, the
//! fragments' word statistics pool, so a word rare across them all ranks
//! as one index would rank it, and one fragment's answer is its own; a
//! question past its limits is refused before anything is embedded; an
//! agent acting for
//! someone (`for`) searches as them; and `fragment
//! search --in` and `fragment mcp`'s `fragment-search` tool ask it as the
//! signed-in person.

use std::io::Write;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::{json, Value};

use crate::api::Api;
use crate::Suite;

const MODEL: &str = fragment_core::embed::MODEL_DEFAULT;

/// How many texts the embeddings model was asked for since `from`.
fn embedded(s: &Suite, from: usize) -> usize {
    s.ai.calls()[from..].iter().filter(|c| c.model == MODEL).map(|c| c.body["text"].as_array().map_or(0, Vec::len)).sum()
}

fn upsert(source: &str, title: &str, text: &str) -> Value {
    json!({ "source": source, "revision": "r1", "title": title, "sections": [{ "id": "s0", "text": text }] })
}

/// One source of several sections, each its text.
fn sections(source: &str, texts: &[String]) -> Value {
    let sections: Vec<Value> = texts.iter().enumerate().map(|(i, t)| json!({ "id": format!("s{i}"), "text": t })).collect();
    json!({ "source": source, "revision": "r1", "title": "Log", "sections": sections })
}

/// Each hit of an answer: its fragment and its section, best first.
fn placed(answer: &Value) -> Vec<(String, String)> {
    answer["results"].as_array().into_iter().flatten().map(|h| (h["fragment"].as_str().unwrap_or("").to_string(), h["section"].as_str().unwrap_or("").to_string())).collect()
}

/// Each fragment's state in an answer, by name.
fn states(answer: &Value) -> Vec<(String, String)> {
    answer["fragments"].as_array().into_iter().flatten().map(|f| (f["name"].as_str().unwrap_or("").to_string(), f["state"].as_str().unwrap_or("").to_string())).collect()
}

/// The fragments the hits of an answer are from, best first.
fn from(answer: &Value) -> Vec<String> {
    answer["results"].as_array().into_iter().flatten().map(|h| h["fragment"].as_str().unwrap_or("").to_string()).collect()
}

pub fn search_across(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("search-across", &[crate::Need::Node, crate::Need::Levers, crate::Need::Fakes]) {
        return Ok(());
    }
    let wait = Duration::from_secs(60);
    let owner = api.person()?;
    let reader = api.person()?;
    let made = |label: &str| -> Result<(Value, String)> {
        let created = s.create(api, &owner, label)?;
        let name = created["name"].as_str().context("its name")?.to_string();
        Ok((created, name))
    };
    let (research, alpha) = made("research")?;
    let (_, beta) = made("delivery")?;
    let (_, gamma) = made("unindexed")?;
    s.ai.clear_script();
    for (name, body) in [
        (&alpha, upsert("wiki/launch.md", "Launch", "The harbour lantern launch moves to November, research says")),
        (&beta, upsert("wiki/launch.md", "Launch", "Delivery plans the harbour lantern launch for the second week of November")),
    ] {
        let w = api.signed(&owner, "POST", &format!("/api/f/{name}/search/upsert"), Some(&body))?;
        anyhow::ensure!(w.status == 200, "{name}'s write: {w}");
    }
    let r = api.share(&alpha, &api.identity(&reader)?, "viewer")?;
    anyhow::ensure!(r.status == 200, "a viewer: {r}");
    let ask = |who, fragments: &[&str], extra: Value| {
        let mut body = json!({ "q": "harbour lantern launch", "in": fragments });
        body.as_object_mut().expect("an object").extend(extra.as_object().cloned().unwrap_or_default());
        api.signed(who, "POST", "/api/search", Some(&body))
    };

    // ---- the owner's question: both indexes merged, the question embedded once
    let calls = s.ai.calls().len();
    let both = ask(&owner, &[&alpha, &beta, &gamma], json!({}))?;
    let asked = embedded(s, calls);
    let ranks: Vec<u64> = both.body["results"].as_array().into_iter().flatten().filter_map(|h| h["rank"].as_u64()).collect();
    let scores: Vec<f64> = both.body["results"].as_array().into_iter().flatten().filter_map(|h| h["score"].as_f64()).collect();
    s.ok(
        "a question across fragments finds each index's sections, merged best first and named by their fragment; the question is embedded once for all of them; a fragment with no index says so",
        both.status == 200 && both.body["semantic"] == "on" && asked == 1
            && from(&both.body).contains(&alpha) && from(&both.body).contains(&beta)
            && ranks == (1..=ranks.len() as u64).collect::<Vec<_>>() && scores.windows(2).all(|w| w[0] >= w[1])
            && states(&both.body) == [(alpha.clone(), "searched".into()), (beta.clone(), "searched".into()), (gamma.clone(), "no_index".into())],
        json!({ "answer": both.body, "embedded": asked }),
    );

    // ---- by meaning alone: cosines compare across fragments, so the merge is by cosine
    // nearer the second fragment's section than the first's, so an
    // interleave by rank (cosines that did not compare) puts them wrong
    let meaning = api.signed(&owner, "POST", "/api/search", Some(&json!({ "q": "delivery plans the second week", "in": [&alpha, &beta], "mode": "semantic" })))?;
    let cosines: Vec<f64> = meaning.body["results"].as_array().into_iter().flatten().filter_map(|h| h["semantic"]["cosine"].as_f64()).collect();
    s.ok(
        "by meaning alone, the hits of both fragments merge by their cosines, nearest first: one space, one scheme",
        meaning.status == 200 && from(&meaning.body).contains(&alpha) && from(&meaning.body).contains(&beta)
            && cosines.len() == from(&meaning.body).len() && cosines.windows(2).all(|w| w[0] >= w[1]),
        &meaning.body,
    );

    // ---- a viewer of one: that one's alone, the others denied, a name that is no fragment missing
    let missing = "nothere--k3x9";
    let viewer = ask(&reader, &[&alpha, &beta, missing], json!({}))?;
    s.ok(
        "a reader of one fragment finds its sections alone: the one they may not read is denied, a name that is no fragment missing, and none of their hits shows",
        viewer.status == 200 && !from(&viewer.body).is_empty() && from(&viewer.body).iter().all(|f| *f == alpha)
            && states(&viewer.body) == [(alpha.clone(), "searched".into()), (beta.clone(), "denied".into()), (missing.to_string(), "missing".into())],
        &viewer.body,
    );

    // ---- words alone embed nothing; a question past its limits is refused first
    let calls = s.ai.calls().len();
    let words = ask(&owner, &[&alpha, &beta], json!({ "mode": "lexical" }))?;
    let many: Vec<String> = (0..=fragment_proto::search::IN_MAX).map(|i| format!("b{i}--k3x9")).collect();
    let too_many = api.signed(&owner, "POST", "/api/search", Some(&json!({ "q": "launch", "in": many })))?;
    let bare = api.signed(&owner, "POST", "/api/search", Some(&json!({ "q": "launch", "in": ["research"] })))?;
    let twice = ask(&owner, &[&alpha, &alpha], json!({}))?;
    let unknown = ask(&owner, &[&alpha], json!({ "order": "newest" }))?;
    s.ok(
        "words alone embed nothing (semantic off); more than 32 fragments, a bare label, a fragment named twice and a field the route does not know are refused (400), nothing embedded",
        words.status == 200 && words.body["semantic"] == "off" && from(&words.body).len() >= 2
            && [&too_many, &bare, &twice, &unknown].iter().all(|r| r.status == 400) && embedded(s, calls) == 0,
        json!({ "words": words.body, "refused": [too_many.status, bare.status, twice.status, unknown.status] }),
    );

    // ---- by words, statistics pool: "kelp" is rare in the first fragment and
    // common in the second, small one, but rare across both; "tide" the other way
    let mut big: Vec<String> = (0..11).map(|i| format!("Tide table for morning {i}")).collect();
    big.push("Kelp survey for the reef".into());
    let small: Vec<String> = vec!["Tide table for the bay".into(), "Kelp survey for the cove".into(), "Kelp survey for the point".into()];
    for (name, body) in [(&alpha, sections("log/big.md", &big)), (&beta, sections("log/small.md", &small))] {
        let w = api.signed(&owner, "POST", &format!("/api/f/{name}/search/upsert"), Some(&body))?;
        anyhow::ensure!(w.status == 200, "{name}'s log: {w}");
    }
    let kelp = json!({ "q": "kelp tide", "mode": "lexical" });
    let pooled = ask(&owner, &[&alpha, &beta], kelp.clone())?;
    let mut first: Vec<(String, String)> = placed(&pooled.body).into_iter().take(3).collect();
    first.sort();
    let mut rare = vec![(alpha.clone(), "s11".to_string()), (beta.clone(), "s1".to_string()), (beta.clone(), "s2".to_string())];
    rare.sort();
    let one = ask(&owner, &[&beta], kelp.clone())?;
    let own = api.signed(&owner, "POST", &format!("/api/f/{beta}/search"), Some(&kelp))?;
    let sections_of = |answer: &Value| -> Vec<String> { answer["results"].as_array().into_iter().flatten().map(|h| h["section"].as_str().unwrap_or("").to_string()).collect() };
    let no_scores = |answer: &Value| answer.get("words").is_none() && answer["results"].as_array().is_some_and(|h| h.iter().all(|h| h.get("words").is_none()));
    s.ok(
        "by words across fragments, their word statistics pool: the sections holding the word rare across both come first, though the small fragment holds it often; asked of one fragment, its own order; neither answer carries the statistics",
        pooled.status == 200 && first == rare
            && one.status == 200 && own.status == 200 && !sections_of(&own.body).is_empty() && sections_of(&one.body) == sections_of(&own.body)
            && sections_of(&own.body).first().map(String::as_str) == Some("s0")
            && no_scores(&pooled.body) && no_scores(&one.body) && no_scores(&own.body),
        json!({ "pooled": pooled.body, "one": one.body, "own": own.body }),
    );

    // ---- a source a push deleted never shows
    s.commit(&research, &[("wiki/old.md", Some(b"# old".as_slice()))]);
    let w = api.signed(&owner, "POST", &format!("/api/f/{alpha}/search/upsert"), Some(&upsert("wiki/old.md", "Old", "The zebra crossing permit")))?;
    let held = api.signed(&owner, "POST", "/api/search", Some(&json!({ "q": "zebra permit", "in": [&alpha, &beta], "mode": "lexical" })))?;
    s.commit(&research, &[("wiki/old.md", None)]);
    let gone = s.eventually(wait, || {
        api.signed(&owner, "POST", "/api/search", Some(&json!({ "q": "zebra permit", "in": [&alpha, &beta], "mode": "lexical" })))
            .is_ok_and(|r| r.status == 200 && r.body["results"].as_array().is_some_and(|h| h.iter().all(|h| h["source"] != "wiki/old.md")))
    });
    s.ok(
        "a source whose file a push deleted is left out of a search across fragments, as out of its own",
        w.status == 200 && held.body["results"][0]["source"] == "wiki/old.md" && gone,
        &held.body,
    );

    // ---- the CLI, and an MCP client through it, ask it as the signed-in person
    let home = s.dir("search-across-cli");
    s.login(api, &home);
    let cli = s.cli_keys(&home).context("the CLI's key")?;
    let shared = api.share(&beta, &api.identity(&cli)?, "viewer")?;
    let found = s.cli_json(api, &home, &["search", "harbour lantern launch", "--in", &format!("{alpha},{beta}"), "--json"])?;
    let printed = String::from_utf8_lossy(&s.cli(api, &home, &["search", "harbour lantern launch", "--in", &beta, "--limit", "1"]).stdout).into_owned();
    s.ok(
        "fragment search --in asks as the signed-in person: a fragment they may read searched, the other denied; printed, a hit a line with its fragment, its snippet under it",
        shared.status == 200 && from(&found).iter().all(|f| *f == beta) && !from(&found).is_empty()
            && states(&found) == [(alpha.clone(), "denied".into()), (beta.clone(), "searched".into())]
            && printed.starts_with(&format!("1. {beta} wiki/launch.md #s0")) && printed.contains("November"),
        json!({ "json": found, "printed": printed }),
    );
    let mut mcp = s.bare_cli().args(["mcp", &beta]).env("HOME", &home).env("FRAGMENT_HOST", &api.base).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    {
        let mut stdin = mcp.stdin.take().context("its stdin is piped")?;
        let init = json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "e2e", "version": "1" } });
        for line in [
            json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": init }),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "fragment-search", "arguments": { "q": "second week of November" } } }),
        ] {
            writeln!(stdin, "{line}")?;
        }
    }
    let out = mcp.wait_with_output()?;
    let answers: Vec<Value> = String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap_or_else(|_| json!({ "not JSON-RPC": l }))).collect();
    let listed = answers.get(1).and_then(|a| a["result"]["tools"].as_array().cloned()).unwrap_or_default();
    let tool = answers.get(2).map(|a| a["result"]["structuredContent"].clone()).unwrap_or(Value::Null);
    s.ok(
        "fragment mcp serves fragment-search to a reader, asking its own fragment's index unless told others",
        listed.iter().any(|t| t["name"] == "fragment-search") && from(&tool).first() == Some(&beta) && states(&tool) == [(beta.clone(), "searched".into())],
        json!({ "mcp": answers }),
    );

    // ---- an agent names only its own owner in `for` (permit::may_act_for):
    // naming anyone else is refused before any fragment is asked
    let hand = fragment_nip98::Keys::generate();
    let reg = "/api/identities";
    let registered = api.signed(&reader, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(&hand, "POST", reg, &reader) })))?;
    let hand_id = registered.body["id"].as_str().context("the agent's id")?.to_string();
    let asker = api.person()?;
    let asker_id = api.identity(&asker)?;
    let r = api.share(&alpha, &asker_id, "viewer")?;
    anyhow::ensure!(r.status == 200, "the asker in {alpha}: {r}");
    // a membership of the agent's own where the asker has none (a lever makes it)
    let own = api.share(&beta, &hand_id, "viewer")?;
    anyhow::ensure!(own.status == 200, "the agent on its own in {beta}: {own}");
    let body = json!({ "q": "harbour lantern launch", "in": [&alpha, &beta] });
    let for_asker = api.signed(&hand, "POST", &format!("/api/search?for={asker_id}"), Some(&body))?;
    let as_itself = api.signed(&hand, "POST", "/api/search", Some(&body))?;
    s.ok(
        "an agent naming someone other than its owner (`for`) searches nothing, 403; as itself, it reads what it reads",
        for_asker.status == 403 && for_asker.message().contains("its own owner")
            && as_itself.status == 200 && states(&as_itself.body).get(1) == Some(&(beta.clone(), "searched".into())) && from(&as_itself.body).contains(&beta),
        json!({ "for": for_asker.body, "itself": as_itself.body }),
    );

    // ---- a member removed finds nothing more
    let gone = api.signed(&owner, "DELETE", &format!("/api/f/{alpha}/members/{}", api.identity(&reader)?), None)?;
    let after = ask(&reader, &[&alpha], json!({}))?;
    s.ok(
        "a member removed finds nothing more there: denied, no hits",
        gone.status == 200 && after.status == 200 && from(&after.body).is_empty() && states(&after.body) == [(alpha.clone(), "denied".into())],
        &after.body,
    );

    // ---- quiet-chat roll-up into sharded personal Session Archives + email-style snapshot rule (FIN-1116, Phase 2)
    let chat1 = s.named(api, &owner, "quiet-one")?;
    let chat2 = s.named(api, &owner, "quiet-two")?;
    let made1 = api.create_with(&owner, json!({ "name": chat1, "template": "chat", "title": "Launch schedule" }))?;
    let made2 = api.create_with(&owner, json!({ "name": chat2, "template": "chat", "title": "Pricing review" }))?;
    anyhow::ensure!(made1.status == 200 && made2.status == 200, "making quiet chats failed");
    s.owned(&made1.body, &owner);
    s.owned(&made2.body, &owner);
    // Share chat1 with cli user so cli user can test email-style snapshot + leave
    let cli_id = api.identity(&cli)?;
    let sh1 = api.share(&chat1, &cli_id, "viewer")?;
    let sh2 = api.share(&chat2, &cli_id, "viewer")?;
    anyhow::ensure!(sh1.status == 200 && sh2.status == 200, "sharing quiet chats with cli failed");
    let m1 = api.signed(&owner, "POST", &format!("/api/f/{chat1}/channels/chat"), Some(&json!({ "id": "r1", "body": { "text": "Why did we delay the harbour lantern launch?" } })))?;
    let m2 = api.signed(&owner, "POST", &format!("/api/f/{chat1}/channels/chat"), Some(&json!({ "id": "r2", "body": { "text": "Translation arrives Thursday night." } })))?;
    let m3 = api.signed(&owner, "POST", &format!("/api/f/{chat2}/channels/chat"), Some(&json!({ "id": "r3", "body": { "text": "Annual billing gets a twenty percent discount." } })))?;
    anyhow::ensure!([&m1, &m2, &m3].iter().all(|r| r.status == 200), "posting quiet chat messages failed");

    // First roll-up creates Archive shard #1; --split-at 1 forces the second roll-up to create Archive shard #2
    let r1 = s.cli_json(api, &home, &["session", "rollup", "--chat", &chat1, "--split-at", "1", "--json"])?;
    let shard1 = r1["archive"].as_str().context("shard1 name")?.to_string();
    let r2 = s.cli_json(api, &home, &["session", "rollup", "--chat", &chat2, "--split-at", "1", "--json"])?;
    let shard2 = r2["archive"].as_str().context("shard2 name")?.to_string();
    let across_shards = api.signed(&cli, "POST", "/api/search", Some(&json!({ "q": "translation arrives Thursday annual billing discount", "in": [&shard1, &shard2] })))?;

    // Email-style snapshot: removing cli from chat1 keeps shard1's snapshot searchable,
    // while new messages posted to chat1 after cli leaves cannot be rolled up by cli.
    let rm = api.signed(&owner, "DELETE", &format!("/api/f/{chat1}/members/{cli_id}"), None)?;
    anyhow::ensure!(rm.status == 200, "removing cli from chat1: {rm}");
    let after_leave_post = api.signed(&owner, "POST", &format!("/api/f/{chat1}/channels/chat"), Some(&json!({ "id": "r4", "body": { "text": "Secret post-leave addendum flamingo99" } })))?;
    anyhow::ensure!(after_leave_post.status == 200, "post after leave failed");
    let r3 = s.cli_json(api, &home, &["session", "rollup", "--chat", &chat1, "--json"])?;
    let still_kept = api.signed(&cli, "POST", "/api/search", Some(&json!({ "q": "translation arrives Thursday", "in": [&shard1, &shard2] })))?;
    let no_secret = api.signed(&cli, "POST", "/api/search", Some(&json!({ "q": "flamingo99", "in": [&shard1, &shard2], "mode": "lexical" })))?;
    // Owner's agent acting `for=<cli>` inherits read access to cli's personal Archive shards
    let cli_agent = fragment_nip98::Keys::generate();
    let reg_cli_agent = api.signed(&cli, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(&cli_agent, "POST", reg, &cli) })))?;
    anyhow::ensure!(reg_cli_agent.status == 200, "registering cli agent failed");
    let agent_archive = api.signed(&cli_agent, "POST", &format!("/api/search?for={cli_id}"), Some(&json!({ "q": "translation arrives Thursday", "in": [&shard1, &shard2] })))?;

    s.ok(
        "fragment session rollup archives quiet chats across sharded personal Session Archives (splitting at --split-at), preserves email-style snapshots after leaving a shared chat without leaking post-leave messages, and lets owner agents search via `for=`",
        r1["made"] == true
            && r1["added"] == 1
            && r2["made"] == true
            && r2["added"] == 1
            && shard1 != shard2
            && across_shards.status == 200
            && from(&across_shards.body).contains(&shard1)
            && from(&across_shards.body).contains(&shard2)
            && r3["chats_converted"] == 0
            && still_kept.status == 200
            && from(&still_kept.body).contains(&shard1)
            && no_secret.status == 200
            && from(&no_secret.body).is_empty()
            && agent_archive.status == 200
            && from(&agent_archive.body).contains(&shard1),
        json!({ "r1": r1, "r2": r2, "r3": r3, "across": across_shards.body, "kept": still_kept.body, "secret": no_secret.body, "agent": agent_archive.body }),
    );

    // ---- authoritative archived-shard eligibility (`?archived=false`) for owner agents + `ifOwnedOfKind` CAS on shard creation
    let arch_shard1 = api.signed(&cli, "PUT", &format!("/api/fragments/{shard1}/archived"), Some(&json!({ "archived": true })))?;
    anyhow::ensure!(arch_shard1.status == 200, "archiving {shard1}: {arch_shard1}");
    let agent_all = api.signed(&cli_agent, "GET", &format!("/api/fragments?for={cli_id}"), None)?;
    let agent_active = api.signed(&cli_agent, "GET", &format!("/api/fragments?for={cli_id}&archived=false"), None)?;
    let agent_bad_q = api.signed(&cli_agent, "GET", &format!("/api/fragments?for={cli_id}&archived=true"), None)?;
    let list_names = |body: &Value| -> Vec<String> {
        body["fragments"].as_array().into_iter().flatten().filter_map(|f| f["name"].as_str().map(str::to_string)).collect()
    };
    let all_names = list_names(&agent_all.body);
    let active_names = list_names(&agent_active.body);
    let shard1_row_archived_hidden = agent_all.body["fragments"]
        .as_array()
        .and_then(|a| a.iter().find(|f| f["name"] == shard1))
        .is_some_and(|f| !f["archived"].as_bool().unwrap_or(false));
    s.ok(
        "GET /api/fragments?for=<owner>&archived=false excludes owner-archived shards while normal ?for=<owner> keeps them reachable with archived:false (and invalid archived=true is 400)",
        agent_all.status == 200
            && agent_active.status == 200
            && agent_bad_q.status == 400
            && all_names.contains(&shard1)
            && all_names.contains(&shard2)
            && shard1_row_archived_hidden
            && !active_names.contains(&shard1)
            && active_names.contains(&shard2),
        json!({ "all": all_names, "active": active_names, "bad": agent_bad_q.body }),
    );

    // `ifOwnedOfKind` CAS guard: stale set -> 409 Conflict; matching set -> 200; replay with prior set -> 409 Conflict; non-sessions template -> 400
    let mut current_shards = vec![shard1.clone(), shard2.clone()];
    current_shards.sort();
    let cas_stale = api.signed(
        &cli,
        "POST",
        "/api/fragments",
        Some(&json!({ "label": "sessions-3", "template": "sessions", "title": "Session Archive 3", "ifOwnedOfKind": [] })),
    )?;
    let cas_bad_tpl = api.signed(
        &cli,
        "POST",
        "/api/fragments",
        Some(&json!({ "label": "chat-cas", "template": "chat", "ifOwnedOfKind": current_shards })),
    )?;
    let cas_ok = api.signed(
        &cli_agent,
        "POST",
        &format!("/api/fragments?for={cli_id}"),
        Some(&json!({ "label": "sessions-3", "template": "sessions", "title": "Session Archive 3", "ifOwnedOfKind": current_shards })),
    )?;
    if cas_ok.status == 200 {
        s.owned(&cas_ok.body, &cli);
    }
    let cas_replay = api.signed(
        &cli,
        "POST",
        "/api/fragments",
        Some(&json!({ "label": "sessions-3", "template": "sessions", "title": "Session Archive 3", "ifOwnedOfKind": current_shards })),
    )?;
    s.ok(
        "POST /api/fragments with ifOwnedOfKind serializes session shard creation through the owner Principal DO (409 on stale/replayed set, 200 on matching set, 400 on non-sessions template)",
        cas_stale.status == 409
            && cas_stale.body["error"] == "conflict"
            && cas_bad_tpl.status == 400
            && cas_ok.status == 200
            && cas_replay.status == 409
            && cas_replay.body["error"] == "conflict",
        json!({ "stale": cas_stale.body, "badTpl": cas_bad_tpl.body, "ok": cas_ok.body, "replay": cas_replay.body }),
    );
    Ok(())
}
