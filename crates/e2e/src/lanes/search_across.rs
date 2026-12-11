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

    // ---- Blocker 2 & Blocker 1: owner-scoped Session Archive placement (`/api/sessions/placement`)
    // 1. Archiving an unrelated fragment (a chat or Brain) MUST remain completely invisible to the agent
    //    across both `GET /api/fragments?for=<owner>` (even with `?archived=false`) and
    //    `GET /api/sessions/placement?for=<owner>` (even its `version` stays unchanged).
    // 2. Archiving an owned `sessions` shard marks only that owned shard `active: false` in
    //    `GET /api/sessions/placement?for=<owner>` (preventing new chats from landing there while
    //    allowing in-place updates).
    // 3. `POST /api/sessions/placement` enforces `ifVersion`, rejects new chats onto archived shards,
    //    rejects conflicting placements for the same key, atomically creates new shards, and
    //    `POST /api/sessions/placement/confirm` clears pending placements once committed.
    // 4. Bare agents without `?for=<owner>` and agents acting for another person are refused (403).
    let cli_brain = s.named(api, &cli, "private-brain")?;
    let made_brain = api.create_with(&cli, json!({ "name": cli_brain, "template": "brain", "title": "Private Notes" }))?;
    anyhow::ensure!(made_brain.status == 200, "making cli brain failed: {made_brain}");
    s.owned(&made_brain.body, &cli);

    let agent_frags_before = api.signed(&cli_agent, "GET", &format!("/api/fragments?for={cli_id}"), None)?;
    let agent_place_before = api.signed(&cli_agent, "GET", &format!("/api/sessions/placement?for={cli_id}"), None)?;

    // Archive unrelated fragments (a chat and a Brain) as cli.
    let arch_chat2 = api.signed(&cli, "PUT", &format!("/api/fragments/{chat2}/archived"), Some(&json!({ "archived": true })))?;
    let arch_brain = api.signed(&cli, "PUT", &format!("/api/fragments/{cli_brain}/archived"), Some(&json!({ "archived": true })))?;
    anyhow::ensure!(arch_chat2.status == 200 && arch_brain.status == 200, "archiving unrelated fragments failed");

    let agent_frags_after = api.signed(&cli_agent, "GET", &format!("/api/fragments?for={cli_id}"), None)?;
    let agent_frags_with_q = api.signed(&cli_agent, "GET", &format!("/api/fragments?for={cli_id}&archived=false"), None)?;
    let agent_place_after_unrelated = api.signed(&cli_agent, "GET", &format!("/api/sessions/placement?for={cli_id}"), None)?;
    let placement_shard_names = |body: &Value| -> Vec<String> {
        body["shards"].as_array().into_iter().flatten().filter_map(|sh| sh["name"].as_str().map(str::to_string)).collect()
    };
    let unrelated_names = placement_shard_names(&agent_place_after_unrelated.body);
    s.ok(
        "archiving unrelated fragments (chat, brain) stays completely invisible to the owner's agent across both GET /api/fragments (with or without ?archived=false) and GET /api/sessions/placement",
        agent_frags_before.status == 200
            && agent_frags_after.status == 200
            && agent_frags_with_q.status == 200
            && agent_frags_before.body == agent_frags_after.body
            && agent_frags_before.body == agent_frags_with_q.body
            && agent_place_before.status == 200
            && agent_place_after_unrelated.status == 200
            && agent_place_before.body == agent_place_after_unrelated.body
            && !unrelated_names.contains(&chat2)
            && !unrelated_names.contains(&cli_brain)
            && unrelated_names.contains(&shard1)
            && unrelated_names.contains(&shard2),
        json!({
            "placeBefore": agent_place_before.body,
            "placeAfterUnrelated": agent_place_after_unrelated.body,
        }),
    );

    // Now archive owned Session Archive `shard1` and verify ONLY `shard1` becomes `active: false`
    // in `/api/sessions/placement` while `GET /api/fragments?for=<cli>` still hides `archived`.
    let arch_shard1 = api.signed(&cli, "PUT", &format!("/api/fragments/{shard1}/archived"), Some(&json!({ "archived": true })))?;
    anyhow::ensure!(arch_shard1.status == 200, "archiving {shard1}: {arch_shard1}");
    let agent_all = api.signed(&cli_agent, "GET", &format!("/api/fragments?for={cli_id}"), None)?;
    let agent_place = api.signed(&cli_agent, "GET", &format!("/api/sessions/placement?for={cli_id}"), None)?;
    let shard_active = |body: &Value, name: &str| -> Option<bool> {
        body["shards"].as_array()?.iter().find(|sh| sh["name"] == name)?.get("active")?.as_bool()
    };
    let shard1_row_archived_hidden = agent_all.body["fragments"]
        .as_array()
        .and_then(|a| a.iter().find(|f| f["name"] == shard1))
        .is_some_and(|f| !f["archived"].as_bool().unwrap_or(false));
    let v_before = agent_place_after_unrelated.body["version"].as_i64().unwrap_or(-1);
    let v_after = agent_place.body["version"].as_i64().unwrap_or(-1);
    let bare_agent_place = api.signed(&cli_agent, "GET", "/api/sessions/placement", None)?;
    let other_agent_place = api.signed(&cli_agent, "GET", &format!("/api/sessions/placement?for={asker_id}"), None)?;
    s.ok(
        "archiving an owned sessions shard marks only that shard active:false in /api/sessions/placement (bumping version) while GET /api/fragments?for=<owner> keeps archived:false and bare/other-asker agents are 403",
        agent_all.status == 200
            && agent_place.status == 200
            && shard1_row_archived_hidden
            && shard_active(&agent_place.body, &shard1) == Some(false)
            && shard_active(&agent_place.body, &shard2) == Some(true)
            && v_after > v_before
            && bare_agent_place.status == 403
            && other_agent_place.status == 403,
        json!({ "place": agent_place.body, "bare": bare_agent_place.body, "other": other_agent_place.body }),
    );

    // Placement CAS & convergence contract on `/api/sessions/placement`:
    // - stale `ifVersion` -> 409 Conflict
    // - new chat (`isNew: true`) targeting archived `shard1` -> 409 Conflict
    // - existing-shard placement on active `shard2` -> 200 OK (bumps version, records pending placement)
    // - replay with prior version -> 409 Conflict
    // - conflicting placement of same key on another shard (even at current version!) -> 409 Conflict
    // - atomic shard creation at current version -> 200 OK + confirm clears pending placements
    let test_key = "fragment-place-test--k111";
    let test_key2 = "fragment-place-test--k222";
    let cas_stale = api.signed(
        &cli,
        "POST",
        "/api/sessions/placement",
        Some(&json!({
            "ifVersion": v_after - 1,
            "existing": [{ "key": test_key, "shard": shard2, "isNew": true, "bytes": 1024, "chunks": 2, "files": 1 }],
            "create": []
        })),
    )?;
    let cas_archived = api.signed(
        &cli_agent,
        "POST",
        &format!("/api/sessions/placement?for={cli_id}"),
        Some(&json!({
            "ifVersion": v_after,
            "existing": [{ "key": test_key, "shard": shard1, "isNew": true, "bytes": 1024, "chunks": 2, "files": 1 }],
            "create": []
        })),
    )?;
    let place_existing_ok = api.signed(
        &cli_agent,
        "POST",
        &format!("/api/sessions/placement?for={cli_id}"),
        Some(&json!({
            "ifVersion": v_after,
            "existing": [{ "key": test_key, "shard": shard2, "isNew": true, "bytes": 4096, "chunks": 3, "files": 1 }],
            "create": []
        })),
    )?;
    let v_after_existing = place_existing_ok.body["version"].as_i64().unwrap_or(-1);
    let place_mid_read = api.signed(&cli_agent, "GET", &format!("/api/sessions/placement?for={cli_id}"), None)?;
    let mid_entry = &place_mid_read.body["placements"][test_key];
    let place_replay = api.signed(
        &cli,
        "POST",
        "/api/sessions/placement",
        Some(&json!({
            "ifVersion": v_after,
            "existing": [],
            "create": [{ "label": "sessions-3", "title": "Session Archive 3", "keys": [{ "key": test_key, "bytes": 4096, "chunks": 3, "files": 1 }] }]
        })),
    )?;
    let place_conflict_key = api.signed(
        &cli,
        "POST",
        "/api/sessions/placement",
        Some(&json!({
            "ifVersion": v_after_existing,
            "existing": [],
            "create": [{ "label": "sessions-3", "title": "Session Archive 3", "keys": [{ "key": test_key, "bytes": 4096, "chunks": 3, "files": 1 }] }]
        })),
    )?;
    let place_bad_replace = api.signed(
        &cli,
        "POST",
        "/api/sessions/placement",
        Some(&json!({
            "ifVersion": v_after_existing,
            "existing": [],
            "create": [{ "label": "sessions-3", "title": "Session Archive 3", "keys": [{ "key": test_key, "bytes": 4096, "chunks": 3, "files": 1, "replaceFrom": shard1 }] }]
        })),
    )?;
    let place_create_ok = api.signed(
        &cli_agent,
        "POST",
        &format!("/api/sessions/placement?for={cli_id}"),
        Some(&json!({
            "ifVersion": v_after_existing,
            "existing": [],
            "create": [{ "label": "sessions-3", "title": "Session Archive 3", "keys": [{ "key": test_key2, "bytes": 2048, "chunks": 2, "files": 1 }] }]
        })),
    )?;
    let v_after_create = place_create_ok.body["version"].as_i64().unwrap_or(-1);
    let shard3_name = place_create_ok.body["created"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|c| c["name"].as_str())
        .unwrap_or("")
        .to_string();
    if !shard3_name.is_empty() {
        s.owned(&json!({ "name": shard3_name }), &cli);
    }
    // Safely move unmaterialized `test_key` from `shard2` to `shard3_name` via `replaceFrom`.
    let place_move_ok = api.signed(
        &cli_agent,
        "POST",
        &format!("/api/sessions/placement?for={cli_id}"),
        Some(&json!({
            "ifVersion": v_after_create,
            "existing": [{ "key": test_key, "shard": shard3_name, "isNew": true, "bytes": 4096, "chunks": 3, "files": 1, "replaceFrom": shard2 }],
            "create": []
        })),
    )?;
    let lease_old = place_existing_ok.body["lease"].as_str().unwrap_or("").to_string();
    let lease_moved = place_move_ok.body["lease"].as_str().unwrap_or("").to_string();

    // ---- Blocking #1 (real Principal + Fragment DO): moving a pending reservation
    // via `replaceFrom` immediately invalidates the old writer's `lease` at commit time
    // (`409 Conflict`, `reason: "placement_stale"`), landing ZERO files in `shard2`,
    // while committing with the moved `lease` lands the file in `shard3_name` and
    // atomically clears the pending placement so later `replaceFrom` moves are refused.
    use base64::Engine as _;
    let b64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    let sess_file_path = format!("sessions/{test_key}.json");
    let sess_bytes = serde_json::to_vec(&json!({
        "format": "session-archive/1",
        "origin": "fragment",
        "id": "e2e-placed-chat",
        "kind": "chat",
        "title": "Placed chat",
        "messages": [{ "role": "user", "text": "hello from moved placement" }]
    }))?;
    let shard2_status = api.signed(&cli, "GET", &format!("/api/f/{shard2}/status"), None)?;
    let shard2_head = shard2_status.body["pins"]["main"].as_str().map(str::to_string);
    let stale_commit = api.signed(
        &cli,
        "POST",
        &format!("/api/f/{shard2}/sessions/commit"),
        Some(&json!({
            "expectedHead": shard2_head,
            "lease": lease_old,
            "message": "stale writer attempt",
            "files": [{ "path": sess_file_path, "base64": b64(&sess_bytes) }]
        })),
    )?;
    let shard2_still_absent = api.signed(&cli, "GET", &format!("/api/f/{shard2}/file?path={sess_file_path}"), None)?;

    let shard3_status = api.signed(&cli, "GET", &format!("/api/f/{shard3_name}/status"), None)?;
    let shard3_head = shard3_status.body["pins"]["main"].as_str().map(str::to_string);
    let moved_commit = api.signed(
        &cli_agent,
        "POST",
        &format!("/api/f/{shard3_name}/sessions/commit?for={cli_id}"),
        Some(&json!({
            "expectedHead": shard3_head,
            "lease": lease_moved,
            "message": "moved writer commit",
            "files": [{ "path": sess_file_path, "base64": b64(&sess_bytes) }]
        })),
    )?;
    let shard3_has_file = api.signed(&cli, "GET", &format!("/api/f/{shard3_name}/file?path={sess_file_path}"), None)?;
    let place_after_commit = api.signed(&cli_agent, "GET", &format!("/api/sessions/placement?for={cli_id}"), None)?;
    let v_after_commit = place_after_commit.body["version"].as_i64().unwrap_or(-1);
    let move_after_commit = api.signed(
        &cli_agent,
        "POST",
        &format!("/api/sessions/placement?for={cli_id}"),
        Some(&json!({
            "ifVersion": v_after_commit,
            "existing": [{ "key": test_key, "shard": shard2, "isNew": true, "bytes": 4096, "chunks": 3, "files": 1, "replaceFrom": shard3_name }],
            "create": []
        })),
    )?;

    let place_confirm = api.signed(
        &cli_agent,
        "POST",
        &format!("/api/sessions/placement/confirm?for={cli_id}"),
        Some(&json!({
            "confirmed": [
                { "key": test_key, "shard": shard3_name, "lease": lease_moved },
                { "key": test_key2, "shard": shard3_name }
            ]
        })),
    )?;
    let place_after_confirm = api.signed(&cli_agent, "GET", &format!("/api/sessions/placement?for={cli_id}"), None)?;
    s.ok(
        "POST /api/sessions/placement + POST /api/f/{name}/sessions/commit enforce fenced placement leases end-to-end (409 placement_stale for superseded lease with zero files written to old shard; 200 on live lease atomically clears pending row so post-commit replaceFrom is refused)",
        cas_stale.status == 409
            && cas_stale.body["error"] == "conflict"
            && cas_archived.status == 409
            && cas_archived.body["error"] == "conflict"
            && place_existing_ok.status == 200
            && !lease_old.is_empty()
            && v_after_existing > v_after
            && place_mid_read.status == 200
            && mid_entry["shard"] == shard2
            && mid_entry["bytes"] == 4096
            && mid_entry["chunks"] == 3
            && mid_entry["files"] == 1
            && place_replay.status == 409
            && place_replay.body["error"] == "conflict"
            && place_conflict_key.status == 409
            && place_conflict_key.body["error"] == "conflict"
            && place_bad_replace.status == 409
            && place_bad_replace.body["error"] == "conflict"
            && place_create_ok.status == 200
            && !shard3_name.is_empty()
            && place_move_ok.status == 200
            && !lease_moved.is_empty()
            && lease_moved != lease_old
            && stale_commit.status == 409
            && stale_commit.body["reason"] == "placement_stale"
            && shard2_still_absent.status == 404
            && moved_commit.status == 200
            && shard3_has_file.status == 200
            && place_after_commit.status == 200
            && place_after_commit.body["placements"].get(test_key).is_none()
            && move_after_commit.status == 409
            && place_confirm.status == 200
            && place_confirm.body["cleared"] == 1
            && place_after_confirm.status == 200
            && place_after_confirm.body["placements"].as_object().is_some_and(|m| m.is_empty()),
        json!({
            "stale": cas_stale.body,
            "archived": cas_archived.body,
            "midRead": place_mid_read.body,
            "badReplace": place_bad_replace.body,
            "moveOk": place_move_ok.body,
            "staleCommit": stale_commit.body,
            "shard2File": shard2_still_absent.status,
            "movedCommit": moved_commit.body,
            "shard3File": shard3_has_file.status,
            "afterCommit": place_after_commit.body,
            "moveAfterCommit": move_after_commit.body,
            "confirm": place_confirm.body,
            "afterConfirm": place_after_confirm.body,
        }),
    );

    // ---- Final Blocking #1 (real Principal DO + Fragment DO + CodeStorage):
    // Storage-outcome mutual exclusion between an admitted `session_commit` and
    // a `replaceFrom` move — BOTH orderings:
    //   (A) Writer 1 passes `BeginSessionCommit`, pauses BEFORE `CodeStorage::commit`,
    //       Principal's in-memory `committing` guard is cleared (restart / >60s expiry),
    //       Writer 2 moves the key via `replaceFrom` (revoking old lease + fencing
    //       `shard2`'s `main` ref via `.rollup-fence.json` CAS) onto `shard3_name`
    //       and commits there; Writer 1 resumes -> `CodeStorage` CAS rejects it
    //       (`409 head_moved`), leaving ZERO copies on `shard2` and ONE copy on `shard3_name`.
    //   (B) Writer 1's `CodeStorage::commit` lands on `shard2` BEFORE `replaceFrom`,
    //       but `EndSessionCommit` is lost (`drop-session-end` lever), leaving the
    //       stale pending row in Principal; Writer 2 tries `replaceFrom: shard2 -> shard3_name`
    //       -> `FenceSessionMove` detects `sessions/<key>.json` already on `shard2`,
    //       refuses `replaceFrom` (`409 placement_stale`), clears the stale row, and
    //       lands ZERO copies on `shard3_name`.
    let place_pre_fence = api.signed(&cli_agent, "GET", &format!("/api/sessions/placement?for={cli_id}"), None)?;
    let v_pre_fence = place_pre_fence.body["version"].as_i64().unwrap_or(-1);
    let k_fence_race = "fragment-fence-race--r101";
    let k_fence_race_path = format!("sessions/{k_fence_race}.json");
    let race_place_old = api.signed(
        &cli,
        "POST",
        "/api/sessions/placement",
        Some(&json!({
            "ifVersion": v_pre_fence,
            "existing": [{ "key": k_fence_race, "shard": shard2, "isNew": true, "bytes": 1024, "chunks": 1, "files": 1 }],
            "create": []
        })),
    )?;
    let lease_race_old = race_place_old.body["lease"].as_str().unwrap_or("").to_string();
    let v_race_old = race_place_old.body["version"].as_i64().unwrap_or(-1);
    // Ensure shard2's repo and main pin are materialized so we capture its exact pre-fence head.
    let _ = api.signed(&cli, "GET", &format!("/api/f/{shard2}/storage-token?access=read"), None)?;
    let _ = api.signed(&cli, "POST", &format!("/api/f/{shard2}/refresh"), Some(&json!({})))?;
    let shard2_pre_fence_head = api.signed(&cli, "GET", &format!("/api/f/{shard2}/status"), None)?.body["pins"]["main"]
        .as_str()
        .map(str::to_string);

    let arm_hold = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": shard2, "op": "hold-session-commit", "on": true })))?;
    anyhow::ensure!(arm_hold.status == 200, "arming hold-session-commit: {arm_hold}");

    let (race_w1_reply, race_move_ok, race_w2_commit, race_reset_gate) = std::thread::scope(|scope| -> Result<_> {
        let w1_handle = scope.spawn(|| {
            api.signed(
                &cli,
                "POST",
                &format!("/api/f/{shard2}/sessions/commit"),
                Some(&json!({
                    "expectedHead": shard2_pre_fence_head,
                    "lease": lease_race_old,
                    "message": "paused admitted writer 1",
                    "files": [{ "path": k_fence_race_path, "base64": b64(br#"{"format":"session-archive/1","origin":"fragment","id":"fence-race--r101","kind":"chat","messages":[{"role":"user","text":"stale writer 1"}]}"#) }]
                })),
            )
        });
        // Wait until Writer 1 is proven paused AFTER `BeginSessionCommit` and BEFORE `CodeStorage::commit`.
        let entered = s.eventually(Duration::from_secs(10), || {
            api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": shard2, "op": "hold-session-commit" })))
                .is_ok_and(|r| r.body["waiting"] == true)
        });
        anyhow::ensure!(entered, "writer 1 did not reach post-BeginSessionCommit hold");

        // Simulate Principal DO restart / >60s expiry clearing the in-memory `committing` guard!
        let reset_gate = api.unsigned("POST", "/api/test/list", Some(&json!({ "identity": cli_id, "op": "reset-placement-gate" })))?;
        anyhow::ensure!(reset_gate.status == 200, "reset-placement-gate: {reset_gate}");

        // Writer 2 moves `k_fence_race` from `shard2` -> `shard3_name` via `replaceFrom`!
        let move_ok = api.signed(
            &cli_agent,
            "POST",
            &format!("/api/sessions/placement?for={cli_id}"),
            Some(&json!({
                "ifVersion": v_race_old,
                "existing": [{ "key": k_fence_race, "shard": shard3_name, "isNew": true, "bytes": 2048, "chunks": 2, "files": 1, "replaceFrom": shard2 }],
                "create": []
            })),
        )?;
        let lease_race_new = move_ok.body["lease"].as_str().unwrap_or("").to_string();
        let shard3_head_now = moved_commit.body["commit"].as_str().map(str::to_string);
        let w2_commit = api.signed(
            &cli_agent,
            "POST",
            &format!("/api/f/{shard3_name}/sessions/commit?for={cli_id}"),
            Some(&json!({
                "expectedHead": shard3_head_now,
                "lease": lease_race_new,
                "message": "moved writer 2 after storage fence",
                "files": [{ "path": k_fence_race_path, "base64": b64(br#"{"format":"session-archive/1","origin":"fragment","id":"fence-race--r101","kind":"chat","messages":[{"role":"user","text":"moved writer 2"}]}"#) }]
            })),
        )?;

        // Release Writer 1's paused commit and observe atomic CodeStorage CAS rejection (`409 head_moved`)!
        let _ = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": shard2, "op": "hold-session-commit", "on": false })))?;
        let w1_reply = w1_handle.join().expect("writer 1 thread panicked")?;
        Ok((w1_reply, move_ok, w2_commit, reset_gate))
    })?;
    let race_shard2_file = api.signed(&cli, "GET", &format!("/api/f/{shard2}/file?path={k_fence_race_path}"), None)?;
    let race_shard3_file = api.signed(&cli, "GET", &format!("/api/f/{shard3_name}/file?path={k_fence_race_path}"), None)?;

    // Ordering B: Writer 1 lands on `shard2`, `EndSessionCommit` is dropped (`drop-session-end`),
    // then Writer 2 attempts `replaceFrom: shard2 -> shard3_name` -> MUST be refused (`409 placement_stale`)!
    let place_pre_lost = api.signed(&cli, "GET", "/api/sessions/placement", None)?;
    let v_pre_lost = place_pre_lost.body["version"].as_i64().unwrap_or(-1);
    let k_fence_lost = "fragment-fence-lost--r102";
    let k_fence_lost_path = format!("sessions/{k_fence_lost}.json");
    let lost_place = api.signed(
        &cli,
        "POST",
        "/api/sessions/placement",
        Some(&json!({
            "ifVersion": v_pre_lost,
            "existing": [{ "key": k_fence_lost, "shard": shard2, "isNew": true, "bytes": 1024, "chunks": 1, "files": 1 }],
            "create": []
        })),
    )?;
    let lease_lost = lost_place.body["lease"].as_str().unwrap_or("").to_string();
    let v_lost = lost_place.body["version"].as_i64().unwrap_or(-1);
    let _ = api.signed(&cli, "POST", &format!("/api/f/{shard2}/refresh"), Some(&json!({})))?;
    let shard2_head_lost = api.signed(&cli, "GET", &format!("/api/f/{shard2}/status"), None)?.body["pins"]["main"]
        .as_str()
        .map(str::to_string);
    let arm_drop = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": shard2, "op": "drop-session-end", "on": true })))?;
    anyhow::ensure!(arm_drop.status == 200, "arming drop-session-end: {arm_drop}");
    let lost_w1_commit = api.signed(
        &cli,
        "POST",
        &format!("/api/f/{shard2}/sessions/commit"),
        Some(&json!({
            "expectedHead": shard2_head_lost,
            "lease": lease_lost,
            "message": "writer 1 with lost EndSessionCommit",
            "files": [{ "path": k_fence_lost_path, "base64": b64(br#"{"format":"session-archive/1","origin":"fragment","id":"fence-lost--r102","kind":"chat","messages":[{"role":"user","text":"landed before lost response"}]}"#) }]
        })),
    )?;
    // Reset in-memory committing guard too (as after expiry or restart), verifying the stale pending row remains.
    let _ = api.unsigned("POST", "/api/test/list", Some(&json!({ "identity": cli_id, "op": "reset-placement-gate" })))?;
    let place_stale_present = api.signed(&cli, "GET", "/api/sessions/placement", None)?;
    let lost_move_refused = api.signed(
        &cli_agent,
        "POST",
        &format!("/api/sessions/placement?for={cli_id}"),
        Some(&json!({
            "ifVersion": v_lost,
            "existing": [{ "key": k_fence_lost, "shard": shard3_name, "isNew": true, "bytes": 2048, "chunks": 2, "files": 1, "replaceFrom": shard2 }],
            "create": []
        })),
    )?;
    let place_after_lost_refusal = api.signed(&cli, "GET", "/api/sessions/placement", None)?;
    let lost_shard2_file = api.signed(&cli, "GET", &format!("/api/f/{shard2}/file?path={k_fence_lost_path}"), None)?;
    let lost_shard3_file = api.signed(&cli, "GET", &format!("/api/f/{shard3_name}/file?path={k_fence_lost_path}"), None)?;

    s.ok(
        "storage-outcome Git-ref CAS fence makes admitted writes and replaceFrom moves mutually exclusive across Principal restart/expiry (paused writer rejected 409 head_moved) and lost EndSessionCommit (replaceFrom refused 409 placement_stale)",
        race_place_old.status == 200
            && race_reset_gate.body["clearedCommitting"].as_u64().unwrap_or(0) >= 1
            && race_move_ok.status == 200
            && race_w2_commit.status == 200
            && race_w1_reply.status == 409
            && race_w1_reply.body["reason"] == "head_moved"
            && race_shard2_file.status == 404
            && race_shard3_file.status == 200
            && lost_place.status == 200
            && lost_w1_commit.status == 200
            && place_stale_present.body["placements"].get(k_fence_lost).is_some()
            && lost_move_refused.status == 409
            && lost_move_refused.body["reason"] == "placement_stale"
            && place_after_lost_refusal.body["placements"].get(k_fence_lost).is_none()
            && lost_shard2_file.status == 200
            && lost_shard3_file.status == 404,
        json!({
            "resetGate": race_reset_gate.body,
            "raceMove": race_move_ok.body,
            "raceW2": race_w2_commit.body,
            "raceW1": race_w1_reply.body,
            "raceShard2": race_shard2_file.status,
            "raceShard3": race_shard3_file.status,
            "lostW1": lost_w1_commit.body,
            "lostStalePresent": place_stale_present.body["placements"].get(k_fence_lost),
            "lostMoveRefused": lost_move_refused.body,
            "lostAfterRefusal": place_after_lost_refusal.body["placements"].get(k_fence_lost),
            "lostShard2": lost_shard2_file.status,
            "lostShard3": lost_shard3_file.status,
        }),
    );

    // ---- Blocking #2 (real Fragment DO): enforce `only_you` atomically across
    // multi-batch commits, index commits, and `?onlyYou=1` search upserts so
    // adding a member, creating an invite, or widening visibility immediately
    // blocks later batches with `403 Forbidden` (`reason: "not_private"`).
    let v_priv = place_after_lost_refusal.body["version"].as_i64().unwrap_or(-1);
    let priv_key1 = "fragment-priv-batch1--1111";
    let priv_key2 = "fragment-priv-batch2--2222";
    let priv_path1 = format!("sessions/{priv_key1}.json");
    let priv_path2 = format!("sessions/{priv_key2}.json");
    let priv_place = api.signed(
        &cli,
        "POST",
        "/api/sessions/placement",
        Some(&json!({
            "ifVersion": v_priv,
            "existing": [
                { "key": priv_key1, "shard": shard3_name, "isNew": true, "bytes": 512, "chunks": 1, "files": 1 },
                { "key": priv_key2, "shard": shard3_name, "isNew": true, "bytes": 512, "chunks": 1, "files": 1 }
            ],
            "create": []
        })),
    )?;
    let lease_priv = priv_place.body["lease"].as_str().unwrap_or("").to_string();
    let shard3_head_b1 = race_w2_commit.body["commit"].as_str().map(str::to_string);
    let batch1_ok = api.signed(
        &cli,
        "POST",
        &format!("/api/f/{shard3_name}/sessions/commit"),
        Some(&json!({
            "expectedHead": shard3_head_b1,
            "lease": lease_priv,
            "message": "private batch 1",
            "files": [{ "path": priv_path1, "base64": b64(br#"{"format":"session-archive/1","origin":"fragment","id":"priv-batch1--1111","kind":"chat","messages":[]}"#) }]
        })),
    )?;
    let shard3_head_b2 = batch1_ok.body["commit"].as_str().map(str::to_string);

    // Add a non-owner member between batch 1 and batch 2.
    let reader_id = api.identity(&reader)?;
    let shared_s3 = api.share(&shard3_name, &reader_id, "viewer")?;
    let batch2_member_blocked = api.signed(
        &cli,
        "POST",
        &format!("/api/f/{shard3_name}/sessions/commit"),
        Some(&json!({
            "expectedHead": shard3_head_b2,
            "lease": lease_priv,
            "message": "private batch 2 after member add",
            "files": [{ "path": priv_path2, "base64": b64(br#"{"format":"session-archive/1","origin":"fragment","id":"priv-batch2--2222","kind":"chat","messages":[]}"#) }]
        })),
    )?;
    let index_blocked = api.signed(
        &cli,
        "POST",
        &format!("/api/f/{shard3_name}/sessions/commit"),
        Some(&json!({
            "expectedHead": shard3_head_b2,
            "message": "private index after member add",
            "files": [{ "path": "index/chat.json", "base64": b64(br#"{"format":"session-archive/1","kind":"chat","sessions":[]}"#) }]
        })),
    )?;
    let search_only_you_blocked = api.signed(
        &cli,
        "POST",
        &format!("/api/f/{shard3_name}/search/upsert?onlyYou=1"),
        Some(&upsert(&priv_path1, "Private", "Must not index after share")),
    )?;
    let priv2_absent_after_member = api.signed(&cli, "GET", &format!("/api/f/{shard3_name}/file?path={priv_path2}"), None)?;

    // Remove the member, then add a pending invite -> still blocked as non-private.
    let rm_reader = api.signed(&cli, "DELETE", &format!("/api/f/{shard3_name}/members/{reader_id}"), None)?;
    let invite_email = "pending-invite@example.test";
    let invited = api.signed(&cli, "POST", &format!("/api/f/{shard3_name}/invites"), Some(&json!({ "email": invite_email, "role": "viewer" })))?;
    let batch2_invite_blocked = api.signed(
        &cli,
        "POST",
        &format!("/api/f/{shard3_name}/sessions/commit"),
        Some(&json!({
            "expectedHead": shard3_head_b2,
            "lease": lease_priv,
            "message": "private batch 2 while invite pending",
            "files": [{ "path": priv_path2, "base64": b64(br#"{"format":"session-archive/1","origin":"fragment","id":"priv-batch2--2222","kind":"chat","messages":[]}"#) }]
        })),
    )?;
    let revoke = api.signed(&cli, "DELETE", &format!("/api/f/{shard3_name}/invites/{invite_email}"), None)?;
    let widen = api.signed(&cli, "PUT", &format!("/api/f/{shard3_name}/visibility"), Some(&json!({ "visibility": "link" })))?;
    let batch2_link_blocked = api.signed(
        &cli,
        "POST",
        &format!("/api/f/{shard3_name}/sessions/commit"),
        Some(&json!({
            "expectedHead": shard3_head_b2,
            "lease": lease_priv,
            "message": "private batch 2 while link visibility",
            "files": [{ "path": priv_path2, "base64": b64(br#"{"format":"session-archive/1","origin":"fragment","id":"priv-batch2--2222","kind":"chat","messages":[]}"#) }]
        })),
    )?;
    let priv2_still_absent = api.signed(&cli, "GET", &format!("/api/f/{shard3_name}/file?path={priv_path2}"), None)?;

    s.ok(
        "POST /api/f/{name}/sessions/commit and ?onlyYou=1 search upserts enforce strict only_you atomically on Fragment DO across later batches (403 not_private when a member is added, an invite waits, or visibility opens, with zero private files landing)",
        priv_place.status == 200
            && batch1_ok.status == 200
            && shared_s3.status == 200
            && batch2_member_blocked.status == 403
            && batch2_member_blocked.body["reason"] == "not_private"
            && index_blocked.status == 403
            && index_blocked.body["reason"] == "not_private"
            && search_only_you_blocked.status == 403
            && search_only_you_blocked.body["reason"] == "not_private"
            && priv2_absent_after_member.status == 404
            && rm_reader.status == 200
            && invited.status == 200
            && batch2_invite_blocked.status == 403
            && batch2_invite_blocked.body["reason"] == "not_private"
            && revoke.status == 200
            && widen.status == 200
            && batch2_link_blocked.status == 403
            && batch2_link_blocked.body["reason"] == "not_private"
            && priv2_still_absent.status == 404,
        json!({
            "batch1": batch1_ok.body,
            "memberBlocked": batch2_member_blocked.body,
            "indexBlocked": index_blocked.body,
            "searchBlocked": search_only_you_blocked.body,
            "inviteBlocked": batch2_invite_blocked.body,
            "linkBlocked": batch2_link_blocked.body,
        }),
    );

    // ---- Final Blocking #2 (real editor-held agent + real `fragment` CLI):
    // Hold `cli_agent` at `Role::Editor` via `PUT /api/identities/{agent}/held`.
    // 1. `GET /api/f/{shard2}/invites?for={cli_id}` returns `403 Forbidden` (`permit::agent_may_ask`).
    // 2. `GET /api/sessions/placement?for={cli_id}` returns `200` with live `private`
    //    booleans (`shard2: true`, shared `shard3_name: false`) and ZERO invite details.
    // 3. The real `fragment session rollup` CLI binary running as the editor-held
    //    agent (`FRAGMENT_AS_AGENT` + `FRAGMENT_FOR`) completes roll-up both into
    //    the owner's existing private shard (`shard2`) and into a newly created
    //    private shard (`--split-at 1`) with ZERO calls to `/invites`.
    // 4. Adding a pending invite on `shard2` flips `shard2.private` to `false`
    //    (still exposing no invite details) and causes atomic `403 not_private`
    //    rejection on `POST /api/f/{shard2}/sessions/commit?for={cli_id}`.
    let cli_agent_id = api.identity(&cli_agent)?;
    let held_set = api.signed(&cli, "PUT", &format!("/api/identities/{cli_agent_id}/held"), Some(&json!({ "held": "editor" })))?;
    anyhow::ensure!(held_set.status == 200, "holding cli_agent at editor: {held_set}");

    let held_invites_403 = api.signed(&cli_agent, "GET", &format!("/api/f/{shard2}/invites?for={cli_id}"), None)?;
    let held_place_check = api.signed(&cli_agent, "GET", &format!("/api/sessions/placement?for={cli_id}"), None)?;
    let shard_private = |body: &Value, name: &str| -> Option<bool> {
        body["shards"].as_array()?.iter().find(|sh| sh["name"] == name)?.get("private")?.as_bool()
    };
    let held_place_has_no_invites = !held_place_check.body.to_string().contains("invites");

    let held_chat1 = s.named(api, &cli, "held-rollup-one")?;
    let held_chat2 = s.named(api, &cli, "held-rollup-two")?;
    let mk_hc1 = api.create_with(&cli, json!({ "name": held_chat1, "template": "chat", "title": "Editor Held Rollup 1" }))?;
    let mk_hc2 = api.create_with(&cli, json!({ "name": held_chat2, "template": "chat", "title": "Editor Held Rollup 2" }))?;
    anyhow::ensure!(mk_hc1.status == 200 && mk_hc2.status == 200, "creating held-agent chats failed");
    s.owned(&mk_hc1.body, &cli);
    s.owned(&mk_hc2.body, &cli);
    let post_hc1 = api.signed(&cli, "POST", &format!("/api/f/{held_chat1}/channels/chat"), Some(&json!({ "id": "hc1", "body": { "text": "Editor held existing shard sentinel orchid42" } })))?;
    let post_hc2 = api.signed(&cli, "POST", &format!("/api/f/{held_chat2}/channels/chat"), Some(&json!({ "id": "hc2", "body": { "text": "Editor held fresh shard sentinel sapphire88" } })))?;
    anyhow::ensure!(post_hc1.status == 200 && post_hc2.status == 200, "posting held-agent chat messages failed");

    // Local NIP-98 egress-style signing proxy so the real compiled `fragment` CLI
    // runs in agent mode (`FRAGMENT_AS_AGENT` + `FRAGMENT_FOR`) against `wrangler dev`.
    let proxy_invites = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let proxy_invites_c = std::sync::Arc::clone(&proxy_invites);
    let proxy_base = api.base.clone();
    let proxy_secret = cli_agent.secret_hex();
    let proxy_http = reqwest::blocking::Client::builder().timeout(Duration::from_secs(60)).build()?;
    let agent_proxy = fragment_fakes::http::Server::start(
        0,
        std::sync::Arc::new(move |req: &fragment_fakes::http::Request| {
            if req.path.ends_with("/invites") {
                proxy_invites_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            let target_url = format!("{proxy_base}{}", req.target);
            let keys = fragment_nip98::Keys::from_secret_hex(&proxy_secret).expect("valid agent key");
            let now_s = crate::api::now_ms() / 1000;
            let auth = keys.header(&req.method, &target_url, &req.body, now_s);
            let method = reqwest::Method::from_bytes(req.method.as_bytes()).expect("valid method");
            let mut b = proxy_http.request(method, &target_url).header("authorization", auth);
            if let Some(ct) = req.header("content-type") {
                b = b.header("content-type", ct);
            }
            if !req.body.is_empty() {
                b = b.body(req.body.clone());
            }
            let resp = b.send().expect("proxy forward to wrangler dev");
            let status = resp.status().as_u16();
            let ct = resp
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("application/json")
                .to_string();
            let body = resp.bytes().expect("proxy read response").to_vec();
            fragment_fakes::http::Response {
                status,
                headers: vec![("content-type".into(), ct)],
                body,
                unanswered: false,
                upgrade: None,
            }
        }),
    )?;

    let agent_home = s.dir("search-across-editor-agent");
    let run_agent_cli = |args: &[&str]| -> Result<Value> {
        let mut cmd = s.bare_cli();
        cmd.args(args)
            .env("HOME", &agent_home)
            .env("FRAGMENT_HOST", &agent_proxy.url)
            .env("FRAGMENT_AS_AGENT", "editor-agent--k3x9")
            .env("FRAGMENT_FOR", &cli_id)
            .env_remove("FRAGMENT_OUTPUT");
        let out = cmd.output().context("run fragment CLI as editor-held agent")?;
        crate::cli_data(args, &out)
    };

    // Roll up held_chat1 into existing private shard2 as editor-held agent.
    let held_r1 = run_agent_cli(&["session", "rollup", "--chat", &held_chat1, "--json"])?;
    // Roll up held_chat2 with --split-at 1 so editor-held agent creates a brand-new private shard!
    let held_r2 = run_agent_cli(&["session", "rollup", "--chat", &held_chat2, "--split-at", "1", "--json"])?;
    let held_new_shard = held_r2["archive"].as_str().unwrap_or("").to_string();
    if !held_new_shard.is_empty() {
        s.owned(&json!({ "name": held_new_shard }), &cli);
    }
    let held_search1 = api.signed(&cli_agent, "POST", &format!("/api/search?for={cli_id}"), Some(&json!({ "q": "orchid42", "in": [&shard2], "mode": "lexical" })))?;
    let held_search2 = api.signed(&cli_agent, "POST", &format!("/api/search?for={cli_id}"), Some(&json!({ "q": "sapphire88", "in": [&held_new_shard], "mode": "lexical" })))?;

    // Now add a pending invite on shard2 -> editor-held agent sees `private: false`
    // without any invite email/details AND atomic commit still rejects `403 not_private`!
    let secret_invite = "secret-held-invite@example.test";
    let shard2_inv = api.signed(&cli, "POST", &format!("/api/f/{shard2}/invites"), Some(&json!({ "email": secret_invite, "role": "viewer" })))?;
    let held_place_after_inv = api.signed(&cli_agent, "GET", &format!("/api/sessions/placement?for={cli_id}"), None)?;
    let held_inv_leaked = held_place_after_inv.body.to_string().contains(secret_invite);
    let held_commit_blocked = api.signed(
        &cli_agent,
        "POST",
        &format!("/api/f/{shard2}/sessions/commit?for={cli_id}"),
        Some(&json!({
            "message": "editor-held commit to newly invited shard",
            "files": [{ "path": "index/chat.json", "base64": b64(br#"{"format":"session-archive/1","kind":"chat","sessions":[]}"#) }]
        })),
    )?;
    let _ = api.signed(&cli, "DELETE", &format!("/api/f/{shard2}/invites/{secret_invite}"), None)?;

    s.ok(
        "real editor-held agent (blocked 403 on GET /invites) completes owner roll-up via live private flag in /api/sessions/placement (both existing and newly created shards, 0 /invites calls, zero invite leakage) while keeping atomic 403 not_private commit check",
        held_invites_403.status == 403
            && held_place_check.status == 200
            && held_place_has_no_invites
            && shard_private(&held_place_check.body, &shard2) == Some(true)
            && shard_private(&held_place_check.body, &shard3_name) == Some(false)
            && held_r1["added"] == 1
            && held_r1["archive"] == shard2
            && held_r2["made"] == true
            && held_r2["added"] == 1
            && !held_new_shard.is_empty()
            && held_new_shard != shard2
            && held_search1.status == 200
            && from(&held_search1.body).contains(&shard2)
            && held_search2.status == 200
            && from(&held_search2.body).contains(&held_new_shard)
            && proxy_invites.load(std::sync::atomic::Ordering::SeqCst) == 0
            && shard2_inv.status == 200
            && held_place_after_inv.status == 200
            && shard_private(&held_place_after_inv.body, &shard2) == Some(false)
            && !held_inv_leaked
            && held_commit_blocked.status == 403
            && held_commit_blocked.body["reason"] == "not_private",
        json!({
            "invites403": held_invites_403.status,
            "placeBefore": held_place_check.body,
            "r1": held_r1,
            "r2": held_r2,
            "search1": held_search1.body,
            "search2": held_search2.body,
            "proxyInvites": proxy_invites.load(std::sync::atomic::Ordering::SeqCst),
            "placeAfterInv": held_place_after_inv.body,
            "commitBlocked": held_commit_blocked.body,
        }),
    );
    Ok(())
}
