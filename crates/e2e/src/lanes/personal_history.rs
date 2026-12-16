//! Real member grants and retained personal chat search delivery on a private chat.
use anyhow::{ensure, Context, Result};
use serde_json::json;

use crate::{api::Api, Need, Suite};

pub fn personal_history(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("personal-history", &[Need::Levers]) {
        return Ok(());
    }
    let (owner, reader) = (api.person()?, api.person()?);
    let author = api.identity(&owner)?;
    let who = api.identity(&reader)?;
    let chat = s.named(api, &owner, "personal-history")?;
    let made = api.create_with(&owner, json!({"name":chat, "template":"chat"}))?;
    ensure!(made.status == 200 && made.body["visibility"] == "members", "{made}");

    let joined = format!("/api/f/{chat}/channels?joined=chat");
    let channel = format!("/api/f/{chat}/channels/chat");
    let post = |id: &str, text: &str| -> Result<()> {
        let r = api.signed(&owner, "POST", &channel, Some(&json!({"id":id,"body":{"text":text,"principal":who}})))?;
        ensure!(r.status == 200, "{r}");
        Ok(())
    };
    let read = || api.signed(&reader, "GET", &format!("{channel}?after=0"), None);
    let hits = |word: &str| -> Result<Vec<serde_json::Value>> {
        let r = api.signed(&reader, "GET", &format!("/api/search?q={word}"), None)?;
        ensure!(r.status == 200, "{r}");
        Ok(r.body["messages"].as_array().context("search hits")?.clone())
    };

    post("before", "beforejoining")?;
    let creator = api.signed(&owner, "GET", &joined, None)?;
    s.ok(
        "the creator starts at zero even when the app installs after creation",
        creator.status == 200 && creator.body["join"]["principal"] == author && creator.body["join"]["after"] == 0,
        &creator.body,
    );

    ensure!(api.share(&chat, &who, "viewer")?.status == 200);
    let joined_first = api.signed(&reader, "GET", &joined, None)?;
    s.ok(
        "a member's join grant begins after posts made before they joined",
        joined_first.status == 200 && joined_first.body["join"]["principal"] == who && joined_first.body["join"]["after"] == 1,
        &joined_first.body,
    );

    // Leave more than one page unsent. Removal must revoke channel reads
    // immediately while the alarm finishes the departing version's pending
    // pages once and excludes posts made after removal.
    let wait = std::time::Duration::from_secs(30);
    let deferred = s.eventually(wait, || {
        api.unsigned("POST", "/api/test/fragment", Some(&json!({"fragment":chat, "op":"defer-search"})))
            .is_ok_and(|r| r.status == 200 && r.body["deferred"] == true)
    });
    ensure!(deferred, "could not defer delivery on idle cursors");

    post("owedfirst", "departurestart")?;
    for i in 1..fragment_proto::limits::SEARCH_BATCH_MAX {
        post(&format!("pending{i}"), "pending")?;
    }
    post("owedlast", "departureend")?;
    ensure!(hits("departurestart")?.is_empty(), "expected a pending batch");

    let removed = api.signed(&owner, "DELETE", &format!("/api/f/{chat}/members/{who}"), None)?;
    ensure!(removed.status == 200, "{removed}");
    post("too-late", "afterremoval")?;
    let denied = read()?;
    let caught_up = s.eventually(wait, || hits("departureend").is_ok_and(|h| h.len() == 1 && h[0]["retained"] == true));
    let first = hits("departurestart")?;
    s.ok(
        "removal finishes both pending pages once and excludes subsequent posts",
        matches!(denied.status, 403 | 404)
            && caught_up
            && first.len() == 1
            && first[0]["retained"] == true
            && hits("beforejoining")?.is_empty()
            && hits("afterremoval")?.is_empty(),
        &denied,
    );
    Ok(())
}
