//! What a person's ledger tells them (FIN-458), in words: their standing
//! short of `Ok` for want of credit, as Settings said it, with Buy credit
//! where they may (`Ledger::said`). A seat canceled is the seat's to tell
//! (its holder's registry), and a guest has no agents to stop: neither is
//! told here.

use fragment_proto::ledger::{Standing, Why};
use fragment_proto::notice::{Notice, NoticeAction, NoticeLevel, NoticeList, Until};
use serde_json::{Map, Value};

use crate::notice::usd;
use crate::price::USD;
use crate::stripe::PACK_MICROS;

/// What its agents' calls on shared keys cost an hour, past which their
/// person is told (FIN-616; 2026-11-20: the hourly key pause's $5, a notice
/// now instead of a pause), and again at each doubling.
pub const SPENDING_MICROS: i64 = 5 * USD;

/// The step an hour's spend of `micros` has passed: `SPENDING_MICROS`,
/// then each doubling of it; none below it.
pub fn spending_step(micros: i64) -> Option<i64> {
    if micros < SPENDING_MICROS {
        return None;
    }
    let mut at = SPENDING_MICROS;
    // bounded: `at` doubles each pass and stays at most `micros`, an i64
    while at <= micros / 2 {
        at *= 2;
    }
    Some(at)
}

/// The notice for an hour's spend of `micros` on shared keys, at its step
/// (`spending_step`): the same words until it passes the next, so its
/// person is told once a step, and gone at `until_ms`, when the hour's
/// spend falls below the first step (`uses::spent_until`), so a page open
/// that long drops it with no read.
pub fn spending(micros: i64, until_ms: Option<i64>) -> Option<Notice> {
    let over = spending_step(micros)?;
    Some(Notice {
        id: SPENDING_ID.into(),
        kind: "spending".into(),
        level: NoticeLevel::Info,
        title: spending_title(over),
        text: Some("Their calls on shared keys are charged to you.".into()),
        detail: None,
        until: until_ms.map(|at| Until { at, said: "It clears".into() }),
        actions: vec![],
        must_answer: false,
        image: None,
        field: None,
        agent: None,
        quiet: false,
        read: false,
        dismissible: false,
        at: None,
    })
}

/// The notice for `standing`, if it is one of credit, with a pack to buy
/// (`/api/billing/packs`, whose answer opens its Checkout) when `may_buy`.
pub fn standing(standing: Standing, may_buy: bool) -> Option<Notice> {
    let (title, text) = match standing {
        Standing::AgentsStopped { why: Why::NoCredit } => ("Your agents are stopped", "The credit is used up; adding credit starts them again."),
        Standing::ReadOnly { why: Why::Overdrawn } => ("Your fragments are read-only, and your agents are stopped", "The balance reached the overdraft; credit that brings it above zero ends it."),
        _ => return None,
    };
    let buy = may_buy.then(|| NoticeAction::post(format!("Buy {} of credit", usd(PACK_MICROS)), "/api/billing/packs", Value::Object(Map::new())));
    Some(Notice {
        id: "credit".into(),
        kind: "credit".into(),
        level: NoticeLevel::Warn,
        title: title.into(),
        text: Some(text.into()),
        detail: None,
        until: None,
        actions: buy.into_iter().collect(),
        must_answer: false,
        image: None,
        field: None,
        agent: None,
        quiet: false,
        read: false,
        dismissible: false,
        at: None,
    })
}

/// Whether what a ledger says now (`Ledger::told_key`) is news to its
/// person's pages: anything but what was last told them (`kept`), none
/// told yet too (a ledger from before these notices, whose page may show
/// one already).
pub fn news(kept: Option<&str>, now: &str) -> bool {
    kept != Some(now)
}

/// The hour's spending notice's id: one, whatever its step, so a person's
/// read of it holds through a step down (`ledger_fresh_notices` says when it
/// is news again).
pub const SPENDING_ID: &str = "spending";

/// What the hour's spending notice says at its step `over`: its title, which
/// names the step (`told_step`).
fn spending_title(over: i64) -> String {
    format!("Your agents spent over {} on tools in the last hour", usd(over))
}

/// The step a told spending notice names, from its title: each step is
/// `SPENDING_MICROS` doubled, so it is found within 63 doublings, or is none
/// (words another release wrote).
fn told_step(n: &Notice) -> Option<i64> {
    let mut at = SPENDING_MICROS;
    loop {
        if spending_title(at) == n.title {
            return Some(at);
        }
        at = at.checked_mul(2)?;
    }
}

/// Inspects the previous and current serialized notice lists (`Ledger::told_key`):
/// - `credit_fresh`: `"credit"` appeared or changed `(level, title, text)` (e.g.
///   `AgentsStopped` → `ReadOnly`).
/// - `spending_fresh`: the hour's spending notice (`SPENDING_ID`) appeared,
///   passed a higher step, or came back after its prior `until.at <= now_ms`
///   expiry without an observed gap; a step down is no news.
pub fn ledger_fresh_notices(kept: Option<&str>, now: &str, now_ms: i64) -> (bool, bool) {
    let parse = |s: &str| -> Vec<Notice> {
        serde_json::from_str::<NoticeList>(s).map(|l| l.notices).unwrap_or_default()
    };
    let prev = kept.map(parse).unwrap_or_default();
    let cur = parse(now);
    let cur_credit = cur.iter().find(|n| n.id == "credit").map(|n| (n.level, n.title.as_str(), n.text.as_deref()));
    let prev_credit = prev.iter().find(|n| n.id == "credit").map(|n| (n.level, n.title.as_str(), n.text.as_deref()));
    let credit_fresh = cur_credit.is_some() && cur_credit != prev_credit;

    let cur_spend = cur.iter().find(|n| n.id == SPENDING_ID);
    let prev_spend = prev.iter().find(|n| n.id == SPENDING_ID);
    let spending_fresh = match (prev_spend, cur_spend) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(old), Some(new)) => told_step(new) > told_step(old) || old.until.as_ref().is_some_and(|u| u.at <= now_ms),
    };
    (credit_fresh, spending_fresh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Goal: a page is told whenever what its ledger says differs from what
    /// it last told, none told yet too: a ledger from before these notices
    /// has none kept, and its page may show "Your agents are stopped"
    /// already, so the credit that lifts it must be told; the same again is
    /// not.
    #[test]
    fn what_is_said_is_news_unless_it_was_told_last() {
        let stopped = serde_json::to_string(&standing(Standing::AgentsStopped { why: Why::NoCredit }, true).into_iter().collect::<Vec<_>>()).expect("serializes");
        let quiet = "[]";
        assert!(news(None, quiet), "none told yet: told");
        assert!(news(Some(&stopped), quiet), "lifted: told");
        assert!(!news(Some(quiet), quiet), "the same again: not told");
    }

    /// FIN-616: an hour's spend on shared keys past $5 is told, at the step
    /// it passed (each doubling), in the same words until the next step;
    /// under it, nothing.
    #[test]
    fn an_hours_spend_is_told_at_its_step() {
        assert_eq!(spending_step(SPENDING_MICROS - 1), None);
        assert_eq!(spending_step(SPENDING_MICROS), Some(5_000_000));
        assert_eq!(spending_step(9_999_999), Some(5_000_000));
        assert_eq!(spending_step(10_000_000), Some(10_000_000));
        assert_eq!(spending_step(45_000_000), Some(40_000_000));
        assert_eq!(spending_step(i64::MAX), Some(SPENDING_MICROS << 40), "an i64's largest, bounded");
        assert!(spending(SPENDING_MICROS - 1, Some(1)).is_none());
        let told = spending(12_340_000, Some(9_000)).expect("past $10");
        assert_eq!(told.until, Some(Until { at: 9_000, said: "It clears".into() }), "gone as its spend ages out");
        assert_eq!((told.id.as_str(), told.kind.as_str(), told.level, told.title.as_str()), ("spending", "spending", NoticeLevel::Info, "Your agents spent over $10 on tools in the last hour"));
        assert!(told.actions.is_empty() && !told.must_answer);
        assert_eq!(spending(12_340_000, Some(9_000)), spending(19_000_000, Some(9_000)), "the same step, the same words: told once");
    }

    #[test]
    fn credit_in_words_with_a_pack_to_buy() {
        let out = standing(Standing::AgentsStopped { why: Why::NoCredit }, true).expect("out of credit is told");
        assert_eq!((out.id.as_str(), out.kind.as_str(), out.level, out.title.as_str()), ("credit", "credit", NoticeLevel::Warn, "Your agents are stopped"));
        assert_eq!(out.text.as_deref(), Some("The credit is used up; adding credit starts them again."));
        let buy: Vec<(&str, Option<&str>, Option<&Value>)> = out.actions.iter().map(|a| (a.label.as_str(), a.post.as_deref(), a.body.as_ref())).collect();
        assert_eq!(buy, vec![("Buy $25 of credit", Some("/api/billing/packs"), Some(&json!({})))]);
        let over = standing(Standing::ReadOnly { why: Why::Overdrawn }, false).expect("past the overdraft is told");
        assert_eq!(over.title, "Your fragments are read-only, and your agents are stopped");
        assert!(over.actions.is_empty(), "no pack where they may not buy one");
        for none in [Standing::Ok, Standing::AgentsStopped { why: Why::Guest }, Standing::AgentsStopped { why: Why::SeatCanceled }] {
            assert!(standing(none, true).is_none(), "{none:?} is no credit notice");
        }
    }

    /// Goal: a person who read the hour's spending warning is told again,
    /// unread, when it passes its next step, and when it comes back after it
    /// lapsed, with no read of their inbox between; the same step, still
    /// running, stays read, and so does a step down. Through what the platform runs: the warning as
    /// `spending` makes it, the ledger's freshness (`LedgerCell::told` keeps
    /// `spending_at` from `ledger_fresh_notices`), and the inbox's
    /// `notice::finalize` with the person's read ack.
    #[test]
    fn a_read_spending_warning_is_unread_again_past_its_next_step_and_after_it_lapses() {
        use crate::notice::{finalize, FreshSince, NoticeAck};
        let told = |n: &Notice| json!({ "notices": [n] }).to_string();
        // the ledger's tell, then the inbox, as the cell runs them: whether
        // the warning shows as read by an ack taken at `read_at`
        let inbox = |kept: &Notice, now: &Notice, now_ms: i64, read: &Notice, read_at: i64| -> bool {
            let (_, fresh) = ledger_fresh_notices(Some(&told(kept)), &told(now), now_ms);
            let watermark = FreshSince { credit_at: None, spending_at: fresh.then_some(now_ms) };
            let ack = NoticeAck { id: read.id.clone(), read_at: Some(read_at), dismissed_at: None };
            let list = finalize(&[told(now).as_bytes()], &[ack], true, "https://finite.chat", watermark).expect("the told list reads");
            list.list.notices.iter().find(|n| n.kind == "spending").expect("the warning is shown").read
        };
        let five = spending(5_100_000, Some(4_000)).expect("past $5");
        // the same step, its hour still running: read stays read
        let still = spending(5_400_000, Some(4_000)).expect("past $5");
        assert!(inbox(&five, &still, 2_000, &five, 1_010), "an unchanged step stays read");
        // past $10: unread again
        let ten = spending(10_200_000, Some(4_000)).expect("past $10");
        assert!(!inbox(&five, &ten, 2_500, &five, 1_010), "a doubling is unread");
        // past $10 and read; then an older charge ages out, $6 left in the
        // hour, nothing lapsed: a step down is no news, still read
        let six = spending(6_000_000, Some(4_000)).expect("past $5");
        assert!(inbox(&ten, &six, 3_000, &ten, 2_600), "a step down stays read");
        // the $5 warning lapsed at 4_000, nothing told since (no inbox read
        // pruned its ack), and $5 is passed again: unread
        let again = spending(5_200_000, Some(9_000)).expect("past $5");
        assert!(!inbox(&five, &again, 5_000, &five, 1_010), "a recurrence after it lapsed is unread");
    }
}
