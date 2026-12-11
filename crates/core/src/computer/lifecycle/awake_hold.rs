//! Its agents' awake holds (FIN-1198; docs/computers.md, "Awake holds"):
//! an agent's ask, from a turn, that keeps the start that runs awake until
//! a time, for a job its turns leave running (a build, a crawl). The
//! Computer DO alone keeps them, beside its lifecycle, and its owner is told
//! of each (`ComputerNotice::Awake`, with Stop). Each ends at its time, at
//! its agent's end or its owner's Stop, or with its start: a hold names the
//! start that asked, and means nothing to another.

use serde::{Deserialize, Serialize};

use super::{Action, Event, Lifecycle, Phase, Step};
use crate::computer::limits::{AWAKE_FOR_MAX_MS, AWAKE_FOR_MIN_MS, AWAKE_HOLDS_MAX, AWAKE_REASON_MAX_CHARS, AWAKE_REMIND_MS, SAVE_SETTLE_MS};

/// One agent's awake hold: its agent (its fragment's name), why (its own
/// words, which its owner reads), the start that asked, when it was first
/// asked, its end (ms), and whether its agent was reminded of that end
/// (`AWAKE_REMIND_MS`; none in a hold stored before reminders: one is due).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AwakeHold {
    pub agent: String,
    pub reason: String,
    pub generation: u64,
    pub since_ms: i64,
    pub until_ms: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reminded: bool,
}

impl AwakeHold {
    /// Its reminder's key (`Action::Remind`): its start and its end, so a
    /// later end asked is reminded of again, and a replay posts nothing new.
    pub fn reminder_key(&self) -> String {
        format!("awake:{}:{}", self.since_ms, self.until_ms)
    }
}

/// What an agent is told `AWAKE_REMIND_MS` before its hold's end: a turn of
/// its own, in its owner's home, which may say nothing. The platform's
/// words alone: the routine is asked as its owner, and the hold's reason is
/// its agent's, which a turn of another's may have put there (their words,
/// never its owner's ask).
pub fn awake_reminder() -> String {
    format!(
        "Your computer stays awake for {} more minutes, then it can sleep: the awake hold you asked for (`fragment awake`) ends then. If the job you asked it for is still running and needs longer, run `fragment awake \"<why>\" --for <time>` now. If it is done, run `fragment awake --end`. Tell your person only what they need to know; say nothing otherwise.",
        AWAKE_REMIND_MS / 60_000
    )
}

/// Why an ask to hold a computer awake for `for_ms`, saying `reason`, is
/// refused before its computer looks (a 400): its reason one line of at
/// most `AWAKE_REASON_MAX_CHARS` characters, words and no control
/// character; its time from `AWAKE_FOR_MIN_MS` to `AWAKE_FOR_MAX_MS`.
pub fn awake_ask_refused(reason: &str, for_ms: i64) -> Option<String> {
    if reason.trim().is_empty() {
        return Some("say why it stays awake: a reason its owner reads".into());
    }
    if reason.chars().count() > AWAKE_REASON_MAX_CHARS || reason.chars().any(char::is_control) {
        return Some(format!("a reason is one line of at most {AWAKE_REASON_MAX_CHARS} characters"));
    }
    if !(AWAKE_FOR_MIN_MS..=AWAKE_FOR_MAX_MS).contains(&for_ms) {
        return Some(format!("a computer is kept awake for {} minute to {} hours at a time", AWAKE_FOR_MIN_MS / 60_000, AWAKE_FOR_MAX_MS / 3_600_000));
    }
    None
}

impl Lifecycle {
    /// The awake holds of the start that runs, while it is awake (none
    /// while it starts, sleeps or is asleep), each until its end.
    pub fn awake_holds(&self) -> impl Iterator<Item = &AwakeHold> {
        let running = match self.phase {
            Phase::Awake { generation, .. } => Some(generation),
            _ => None,
        };
        self.awake.iter().filter(move |h| Some(h.generation) == running)
    }

    /// The end of its latest awake hold, while it is awake.
    pub(super) fn awake_until_ms(&self) -> Option<i64> {
        self.awake_holds().map(|h| h.until_ms).max()
    }

    /// Whether an awake hold keeps it awake at `now`.
    pub(super) fn held_awake(&self, now_ms: i64) -> bool {
        self.awake_until_ms().is_some_and(|until| now_ms < until)
    }

    /// When its first awake hold began, while it is awake: its job's time
    /// is saved as a turn's is, every `SAVE_EVERY_MS`.
    pub(super) fn awake_since_ms(&self) -> Option<i64> {
        self.awake_holds().map(|h| h.since_ms).min()
    }

    /// The earliest end of its awake holds, while it is awake: its alarm
    /// comes then, so a hold that ends goes from its owner's notices then,
    /// whatever else keeps it awake.
    pub(super) fn awake_ends_ms(&self) -> Option<i64> {
        self.awake_holds().map(|h| h.until_ms).min()
    }

    /// When its first reminder of a hold's end is due, while it is awake.
    pub(super) fn awake_reminder_ms(&self) -> Option<i64> {
        self.awake_holds().filter(|h| !h.reminded).map(|h| h.until_ms - AWAKE_REMIND_MS).min()
    }

    /// Each hold whose reminder is due at `now`, reminded: a routine of its
    /// own (`Action::Remind`), once, its key its hold's and its end's.
    pub(super) fn awake_reminds(&mut self, now_ms: i64, step: &mut Step) {
        if !matches!(self.phase, Phase::Awake { .. }) {
            return;
        }
        for h in self.awake.iter_mut().filter(|h| !h.reminded && now_ms >= h.until_ms - AWAKE_REMIND_MS) {
            h.reminded = true;
            step.actions.push(Action::Remind { agent: h.agent.clone(), key: h.reminder_key(), text: awake_reminder() });
        }
    }

    /// Whether a reminder (`Action::Remind`) is of a hold held still at
    /// `now`, as its DO posts it: one its owner stopped, its agent ended or
    /// asked a later end of meanwhile (heard while an action before it was
    /// under way), or past its end, is not, and is posted never.
    pub fn awake_reminds_of(&self, agent: &str, key: &str, now_ms: i64) -> bool {
        self.awake_holds().any(|h| h.agent == agent && h.reminder_key() == key && now_ms < h.until_ms)
    }

    /// An awake hold asked or ended (`Event::AwakeAsked`, `AwakeEnded`).
    pub(super) fn awake_event(&mut self, event: Event, now_ms: i64, step: &mut Step) {
        match event {
            Event::AwakeAsked { agent, reason, for_ms } => {
                assert!(awake_ask_refused(&reason, for_ms).is_none(), "an awake ask is checked before it is told");
                let Phase::Awake { generation, .. } = self.phase else {
                    step.refused = Some("your computer is not awake: ask again from a turn".into());
                    return;
                };
                // its agents at work: a turn queued or running, or its
                // runtime's own work, holds its keepalive. A job left running
                // after its turn asks nothing more of its own
                if self.keepalives == 0 {
                    step.refused = Some("a computer is kept awake only from a turn: ask while you are at work".into());
                    return;
                }
                // an always-on computer stays awake anyway: nothing kept
                if self.always_on {
                    return;
                }
                // a hold of another start's, or one whose time passed, is
                // none: an ask after it is a hold of its own
                self.awake_kept(now_ms);
                let until_ms = now_ms + for_ms;
                let full = self.awake.len() >= AWAKE_HOLDS_MAX;
                // the turn that asks knows its end: reminded once it is near
                let reminded = |until: i64| until - now_ms <= AWAKE_REMIND_MS;
                match self.awake.iter_mut().find(|h| h.agent == agent) {
                    // asked again: its end moves later, never earlier, and a
                    // later end is reminded of again
                    Some(h) => {
                        h.until_ms = h.until_ms.max(until_ms);
                        h.reason = reason;
                        h.reminded = reminded(h.until_ms);
                    }
                    None if full => step.refused = Some(format!("a computer keeps at most {AWAKE_HOLDS_MAX} awake holds")),
                    None => self.awake.push(AwakeHold { agent, reason, generation, since_ms: now_ms, until_ms, reminded: reminded(until_ms) }),
                }
            }
            Event::AwakeEnded { agent, since } => {
                let ends = |h: &AwakeHold| h.agent == agent && since.is_none_or(|s| s == h.since_ms);
                let held = self.awake_holds().any(ends);
                self.awake.retain(|h| !ends(h));
                if held {
                    self.awake_settles(now_ms);
                }
            }
            _ => unreachable!("awake_event takes an awake hold's events"),
        }
    }

    /// Its awake holds as they stand after an event at `now`: each of the
    /// start that runs, awake, until its end. One of another start, or one
    /// whose time passed, is gone; one whose time passed awake ended its
    /// job's hold (`awake_settles`).
    pub(super) fn awake_kept(&mut self, now_ms: i64) {
        let ended = self.awake_holds().any(|h| now_ms >= h.until_ms);
        let running = match self.phase {
            Phase::Awake { generation, .. } => Some(generation),
            _ => None,
        };
        self.awake.retain(|h| Some(h.generation) == running && now_ms < h.until_ms);
        if ended {
            self.awake_settles(now_ms);
        }
        assert!(self.awake.len() <= AWAKE_HOLDS_MAX, "a start keeps at most AWAKE_HOLDS_MAX awake holds");
    }

    /// An awake hold ended, awake: what its job wrote is saved once it
    /// settles, as a turn's end is (`SAVE_SETTLE_MS`), unless a keepalive is
    /// open (its close saves). A save under way may have copied its files
    /// before the job's last writes: this one follows it, as a turn's does.
    fn awake_settles(&mut self, now_ms: i64) {
        if matches!(self.phase, Phase::Awake { .. }) && self.keepalives == 0 {
            self.save_due_ms = Some(now_ms + SAVE_SETTLE_MS);
        }
    }
}
