//! A self-hosted box's prices (FIN-1238), the `box-prices` section. A
//! box's client pays each model provider directly, so the box charges its
//! people what the providers list, with no hosted credits fee or margin
//! (`FRAGMENT_PRICES=list`, which crates/box sets; docs/ledger.md, "The
//! price book").
//!
//! Goal: on the plain node (hosted), an agent's model call is charged as
//! the default book charges it: list, with the fee and the margin. Started
//! again as a box (`Shape::AtList`), the ledger's book is that book with
//! no fee and no margin and nothing else changed; the row charged before,
//! and the balance, are as they were (no past row is priced again); the
//! same call is charged its list price, and a quote says so. Started plain
//! again, the book is the hosted one, byte for byte.

use std::time::Duration;

use anyhow::Result;
use fragment_core::price::{PriceBook, Usage, CREDITS_FEE_BP_DEFAULT, MARGIN_BP_DEFAULT};
use fragment_fakes::workers_ai::Used;
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::ledger::{charge, charged, entries, ledger, CHEAP, MODEL_ROUTE};
use crate::api::Api;
use crate::{Need, Suite};

const WAIT: Duration = Duration::from_secs(40);
/// What each of the section's calls reports it used: tokens no other
/// section's call reports.
const USED: Used = Used { prompt: 2_345, cached: 0, completion: 678 };

fn usage() -> Usage {
    Usage::Tokens { model: CHEAP.into(), input: USED.prompt, cached_input: 0, cache_write: 0, output: USED.completion }
}

/// The book `identity`'s ledger charges with: its release's (the ledger's
/// `book` lever).
fn book_of(api: &Api, identity: &str) -> Result<Value> {
    let r = api.unsigned("POST", "/api/test/ledger", Some(&json!({ "identity": identity, "op": "book" })))?;
    anyhow::ensure!(r.status == 200 && r.body["book"].is_object(), "the ledger's book: {r}");
    Ok(r.body["book"].clone())
}

/// The balance of `owner`'s ledger, micro-dollars.
fn balance(api: &Api, owner: &Keys) -> i64 {
    ledger(api, owner)["balanceMicros"].as_i64().unwrap_or(i64::MIN)
}

/// One cheap call by `hand` reporting `USED`, and the charge of the row it
/// made in `owner_id`'s ledger once that lands (`None` if none does).
fn charged_call(s: &mut Suite, api: &Api, hand: &Keys, owner_id: &str) -> Result<Option<i64>> {
    let before = entries(api, owner_id, "aig:");
    s.ai.set_usage(&[USED]);
    let r = api.signed(hand, "POST", MODEL_ROUTE, Some(&json!({ "model": "cheap", "messages": [{ "role": "user", "content": "hello" }] })))?;
    anyhow::ensure!(r.status == 200, "the agent's call: {r}");
    let mut row = None;
    s.eventually(WAIT, || {
        row = entries(api, owner_id, "aig:").into_iter().find(|e| !before.contains(e)).and_then(|e| charged(&e));
        row.is_some()
    });
    Ok(row)
}

pub fn box_prices(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("box-prices", &[Need::Fakes, Need::Node, Need::Levers]) {
        return Ok(());
    }
    s.ai.clear_script();
    let owner = api.person()?;
    let owner_id = api.identity(&owner)?;
    let hand = Keys::generate();
    let reg = "/api/identities";
    let r = api.signed(&owner, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(&hand, "POST", reg, &owner) })))?;
    anyhow::ensure!(r.status == 200, "an agent of the owner's: {r}");
    let list = PriceBook::defaults().price(&usage()).map_err(|e| anyhow::anyhow!("the default book prices the cheap tier's model: {e:?}"))?.list;
    let marked = charge(&usage());
    anyhow::ensure!(marked > list, "the hosted charge is over list: {marked} against {list}");

    let hosted_book = book_of(api, &owner_id)?;
    let first = charged_call(s, api, &hand, &owner_id)?;
    s.ok(
        "hosted (FRAGMENT_PRICES unset), an agent's model call is charged list with the credits fee and the margin, as the default book charges it",
        first == Some(marked) && hosted_book["margin_bp"] == MARGIN_BP_DEFAULT && hosted_book["credits_fee_bp"] == CREDITS_FEE_BP_DEFAULT,
        json!({ "charged": first, "expected": marked, "list": list, "margin_bp": hosted_book["margin_bp"], "credits_fee_bp": hosted_book["credits_fee_bp"] }),
    );
    let (paid, rows) = (balance(api, &owner), entries(api, &owner_id, "aig:"));

    s.stop()?;
    // a start that failed leaves no node to stop, and says why itself
    let checked = match s.start_at_list() {
        Ok(api) => {
            let checked = (|| -> Result<()> {
                let book = book_of(&api, &owner_id)?;
                let mut expected = hosted_book.clone();
                expected["margin_bp"] = json!(0);
                expected["credits_fee_bp"] = json!(0);
                s.ok(
                    "started again as a self-hosted box (FRAGMENT_PRICES=list), the ledger charges with the hosted book less its credits fee and margin, nothing else changed",
                    book == expected,
                    json!({ "book": book, "hosted": hosted_book }),
                );
                let kept = (balance(&api, &owner), entries(&api, &owner_id, "aig:"));
                s.ok("the row charged before, and the balance, are as they were: no past row is priced again", kept == (paid, rows.clone()), json!({ "kept": kept, "before": [paid, rows] }));
                let at_list = charged_call(s, &api, &hand, &owner_id)?;
                let after = balance(&api, &owner);
                s.ok(
                    "the same call is charged its list price, and the balance moves by that alone",
                    at_list == Some(list) && after == paid - list,
                    json!({ "charged": at_list, "list": list, "balance": after, "before": paid }),
                );
                let quoted = api.signed(&hand, "POST", "/api/ledger/quote", Some(&json!({ "items": [{ "model": "cheap", "input": USED.prompt, "output": USED.completion }] })))?;
                s.ok("a quote says the list price too", quoted.status == 200 && quoted.body["items"][0]["chargeMicros"] == list, &quoted);
                Ok(())
            })();
            s.stop()?;
            checked
        }
        Err(e) => Err(e.context("starting the node as a box, at list")),
    };
    // the node as the sections after expect it: hosted
    let api = s.start(false)?;
    let back = book_of(&api, &owner_id)?;
    s.ok("started plain again, the book is the hosted one, byte for byte", back == hosted_book, json!({ "book": back, "hosted": hosted_book }));
    checked
}
