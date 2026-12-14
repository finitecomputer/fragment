//! `fragment awake "<reason>" --for <time>` (FIN-1198): an agent, from a
//! turn, keeps its computer awake for a job the turn leaves running (a
//! build, a crawl), up to `AWAKE_FOR_MAX_MS` at a time; its owner is told
//! why, with Stop. `fragment awake --end` lets it sleep again. Its
//! computer's own route (`/api/computer/awake`, docs/api.md), so an agent's
//! alone (`FRAGMENT_AS_AGENT`).

use anyhow::Result;
use fragment_core::computer::{awake_ask_refused, AWAKE_FOR_MAX_MS};
#[cfg(test)]
use fragment_core::computer::AWAKE_REMIND_MS;
use fragment_proto::computer::{AwakeAsk, AwakeHeld};

use crate::api::Client;

pub const ROUTE: &str = "/api/computer/awake";

/// A time as a person writes one, `90m`, `2h` or `1h30m` (hours and
/// minutes, each once, hours first), in ms; none for anything else.
pub fn time_ms(s: &str) -> Option<i64> {
    let (hours, rest) = match s.split_once('h') {
        Some((h, rest)) => (Some(h), rest),
        None => (None, s),
    };
    let minutes = match rest {
        "" => None,
        m => Some(m.strip_suffix('m')?),
    };
    let n = |d: &str| (!d.is_empty() && d.len() <= 4 && d.bytes().all(|b| b.is_ascii_digit())).then(|| d.parse::<i64>().ok()).flatten();
    let ms = match (hours, minutes) {
        (None, None) => return None,
        (h, m) => h.map_or(Some(0), n)? * 3_600_000 + m.map_or(Some(0), n)? * 60_000,
    };
    Some(ms)
}

/// What an agent's ask (or its end) left, in words.
pub fn said(held: &AwakeHeld, now_ms: i64) -> String {
    match (held.always_on, held.until) {
        (true, _) => "your computer is always on: it stays awake anyway, and no hold was kept".into(),
        (false, Some(until)) => {
            let at = jiff::Timestamp::from_millisecond(until).map(|t| t.strftime("%H:%M UTC").to_string()).unwrap_or_default();
            format!("your computer stays awake until {at} (in {} min); its owner sees why, and can stop it. Run `fragment awake --end` when the job is done", ((until - now_ms).max(0) + 59_999) / 60_000)
        }
        (false, None) => "your computer can sleep again".into(),
    }
}

/// The ask, or its end, as the agent the CLI runs as.
pub fn run(c: &Client, reason: Option<String>, time: Option<String>, end: bool) -> Result<AwakeHeld> {
    if c.agent().is_none() {
        return Err(crate::usage("`fragment awake` is an agent's, on its computer: it keeps that computer awake (FRAGMENT_AS_AGENT)"));
    }
    if end {
        return c.call_as(c.delete(ROUTE)?);
    }
    let (Some(reason), Some(time)) = (reason, time) else {
        return Err(crate::usage("say why and for how long: fragment awake \"<reason>\" --for 2h, or --end"));
    };
    let for_ms = time_ms(&time).ok_or_else(|| crate::usage(format!("--for is a time like 90m, 2h or 1h30m, up to {}h, not {time:?}", AWAKE_FOR_MAX_MS / 3_600_000)))?;
    if let Some(why) = awake_ask_refused(&reason, for_ms) {
        return Err(crate::usage(why));
    }
    c.call_as(c.post_json(ROUTE, &AwakeAsk { reason, for_ms })?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: a time is hours, minutes or both, as a person writes one;
    /// nothing else is one (seconds, days, spaces, signs, a unit twice or
    /// out of order). Method: each form.
    #[test]
    fn a_time_is_hours_and_minutes() {
        for (s, ms) in [("90m", 90 * 60_000), ("2h", 2 * 3_600_000), ("1h30m", 90 * 60_000), ("8h", 8 * 3_600_000), ("0h1m", 60_000)] {
            assert_eq!(time_ms(s), Some(ms), "{s}");
        }
        for s in ["", "h", "m", "hm", "90", "30s", "1d", "1.5h", "-2h", "+2h", "2 h", "2H", "30m1h", "1h1h", "1m30m", "2hm", "99999m"] {
            assert_eq!(time_ms(s), None, "{s:?}");
        }
    }

    /// Goal: the agent's guide names a hold's bound and its reminder as the
    /// platform keeps them (`AWAKE_FOR_MAX_MS`, `AWAKE_REMIND_MS`), never a
    /// copy that drifts from them.
    #[test]
    fn the_guide_names_the_bound_the_platform_keeps() {
        let guide = include_str!("../GUIDE.md").split_whitespace().collect::<Vec<_>>().join(" ");
        let hours = AWAKE_FOR_MAX_MS / 3_600_000;
        assert_eq!(hours * 3_600_000, AWAKE_FOR_MAX_MS, "a bound in whole hours");
        let minutes = AWAKE_REMIND_MS / 60_000;
        for said in [format!("({hours} hours at most an ask; asking again moves the end later)"), format!("its computer awake for a job ({hours}h at most)"), format!("the agent reminded {minutes} minutes before its end")] {
            assert!(guide.contains(&said), "GUIDE.md says {said}");
        }
    }

    /// Goal: our Hermes image's computer page names them as the platform
    /// keeps them too (images/ has no `fragment_core` to read them from).
    #[test]
    fn the_hermes_page_names_the_bound_and_the_reminder_the_platform_keeps() {
        let page = include_str!("../../images/hermes/boot/src/computer.md").split_whitespace().collect::<Vec<_>>().join(" ");
        let (hours, minutes) = (AWAKE_FOR_MAX_MS / 3_600_000, AWAKE_REMIND_MS / 60_000);
        for said in [format!("{hours} hours at most an ask"), format!("you are reminded {minutes} minutes before it")] {
            assert!(page.contains(&said), "computer.md says {said}");
        }
    }

    /// Goal: an ask names its reason and time, or ends with `--end`
    /// alone; both at once is no ask. Method: the command lines clap takes.
    #[test]
    fn an_ask_or_its_end() {
        use clap::Parser;
        let parses = |args: &[&str]| crate::Cli::try_parse_from(args.iter().copied()).is_ok();
        assert!(parses(&["fragment", "awake", "an overnight crawl", "--for", "6h"]));
        assert!(parses(&["fragment", "awake", "--end"]));
        assert!(!parses(&["fragment", "awake", "an overnight crawl", "--end"]));
        assert!(!parses(&["fragment", "awake", "--for", "6h", "--end"]));
    }

    /// Goal: what an ask left, said: its end, and that its owner can stop
    /// it; always on, that it stays awake anyway; ended, that it can sleep.
    #[test]
    fn what_an_ask_left_in_words() {
        let at = 1_800_000_000_000;
        let held = AwakeHeld { since: Some(at), until: Some(at + 2 * 3_600_000), always_on: false };
        assert_eq!(said(&held, at), "your computer stays awake until 10:00 UTC (in 120 min); its owner sees why, and can stop it. Run `fragment awake --end` when the job is done");
        assert!(said(&AwakeHeld { since: None, until: None, always_on: true }, at).contains("always on"));
        assert_eq!(said(&AwakeHeld { since: None, until: None, always_on: false }, at), "your computer can sleep again");
    }
}
