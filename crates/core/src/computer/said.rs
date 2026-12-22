//! What a computer's owner is told of it, in words (FIN-458): each notice
//! `notices` works out, as the `Notice` every client draws the same way,
//! with its actions' routes. Short and calm, and a warning only where one
//! is literally true.

use fragment_proto::computer::ComputerNotice;
use fragment_proto::notice::{Notice, NoticeAction, NoticeLevel, Until};
use serde_json::{Map, Value};

use crate::computer::lifecycle::NO_ROOM;
use crate::computer::limits::SET_ASIDE_KEPT_MS;
use crate::notice::{size, span};

/// What the words need of the computer beyond its notices.
pub struct Facts<'a> {
    pub computer: &'a str,
    /// The start its owner sees: what a Restart names (`RestartAsk`).
    pub generation: u64,
    pub always_on: bool,
    /// Where its owner gets help when it won't start (`support_url_ok`).
    pub support: Option<&'a str>,
    /// The deployment's changelog fragment URL (`changelog_fragment`), linked
    /// from update notices as "What's new".
    pub changelog: Option<&'a str>,
    pub now_ms: i64,
    /// An agent's own computer (docs/computers.md, "What a computer is"):
    /// its notices' ids name it, as its person's other computers tell the
    /// same notices beside it (an update each, at a release), each read or
    /// dismissed by its id.
    pub agents_own: bool,
}

/// `told` (`notices`, in its order), in words. Their ids are their
/// person's own computer's as they were (what they read and dismissed
/// stays so), and an agent's own's with its id after them.
pub fn said(told: &[ComputerNotice], f: &Facts) -> Vec<Notice> {
    told.iter()
        .map(|n| one(n, f))
        .map(|mut n| {
            if f.agents_own {
                n.id = format!("{}@{}", n.id, f.computer);
            }
            n
        })
        .collect()
}

/// An action's body: `{key: value}`.
fn body(key: &str, value: impl Into<Value>) -> Value {
    let mut m = Map::new();
    m.insert(key.to_string(), value.into());
    Value::Object(m)
}

/// An awake notice's Stop: `{agent, since}` (`AwakeStop`), that hold's.
fn stop_hold(agent: &str, since: i64) -> Value {
    let mut b = body("agent", agent);
    b["since"] = since.into();
    b
}

/// The OK of a notice that its newest save did not fit its disk:
/// `{life, tooBig}` (`NoticeSeen`).
fn seen_too_big(life: u64) -> Value {
    let mut m = Map::new();
    m.insert("life".into(), life.into());
    m.insert("tooBig".into(), true.into());
    Value::Object(m)
}

fn notice(id: String, kind: &str, level: NoticeLevel, title: String) -> Notice {
    Notice {
        id,
        kind: kind.into(),
        level,
        title,
        text: None,
        detail: None,
        until: None,
        actions: vec![],
        must_answer: false,
        image: None,
        field: None,
        agent: None,
        quiet: false,
        read: false,
        dismissible: false,
        at: None,
    }
}

fn one(n: &ComputerNotice, f: &Facts) -> Notice {
    let at = |path: &str| format!("/api/computers/{}/{path}", f.computer);
    let restart = |label: &str| NoticeAction::post(label, at("restart"), body("generation", f.generation));
    match n {
        ComputerNotice::WontWake { why } => Notice {
            text: Some(format!("{} Your agents can't answer until it does.", wont_start(why))),
            detail: Some(format!("{}: {why}", f.computer)),
            actions: [Some(restart("Restart")), f.support.map(|url| NoticeAction::open("Get help", url))].into_iter().flatten().collect(),
            ..notice("wont_wake".into(), "wont_wake", NoticeLevel::Warn, "Your computer won't start".into())
        },
        // its stop in words, never as `until`: a stop's own save may run on
        // past that time, and the warning holds until the computer says so
        ComputerNotice::Unsaved { since, why, stops_at, .. } => Notice {
            text: Some(format!(
                "It hasn't saved for {}, so what its agents did since isn't kept yet. It keeps trying, and Restart tries to save first.{}",
                span(f.now_ms - since),
                match stops_at {
                    Some(at) if *at > f.now_ms => format!(" If it still can't, it stops in about {}.", span(at - f.now_ms)),
                    Some(_) => " If it still can't, it stops soon.".to_string(),
                    None => String::new(),
                }
            )),
            detail: Some(why.clone()),
            actions: vec![restart("Restart now")],
            ..notice("unsaved".into(), "unsaved", NoticeLevel::Warn, "Your computer can't save right now".into())
        },
        ComputerNotice::WentBack { life, pending, save, saved_at, ended_at, unchanged, too_big, .. } => {
            // the span between the save it goes back to and its stop, which
            // stays true however long the notice waits
            let since = match (saved_at, ended_at) {
                (Some(saved), Some(ended)) => Some(span(ended - saved)),
                _ => None,
            };
            let said = match (save, unchanged, since, pending) {
                // its newest save did not fit its disk (Paul, 2026-11-20):
                // where it went back to, and that the newer files are kept
                (Some(_), _, since, false) if *too_big => {
                    let back_to = since.map_or("an older save".to_string(), |since| format!("its save from {since} before it stopped"));
                    format!("It went back to {back_to}. The newer files are kept for {} days: you can still export them in Settings.", SET_ASIDE_KEPT_MS / (24 * 60 * 60_000))
                }
                (None, _, _, true) => "Nothing on it was saved yet, so it will start fresh. Your chats are all here.".into(),
                (None, unchanged, _, false) => format!("Nothing on it was saved yet, so it started fresh. Your chats are all here.{}", ask_again(*unchanged)),
                // nothing ran on it after that save that may change its
                // files: where it went back to, and no loss (a warning only
                // where one is literally true)
                (Some(_), true, since, pending) => {
                    let back_to = since.map_or("its last save".to_string(), |since| format!("its save from {since} before it stopped"));
                    let goes = if *pending { "When it starts again, it goes back to" } else { "It went back to" };
                    format!("{goes} {back_to}. Your agents' work and chats are all here.")
                }
                (Some(_), false, since, pending) => {
                    let lost = since.map_or("on it since its last save".to_string(), |since| format!("made in the {since} before it stopped"));
                    match pending {
                        true => format!("When it starts again, changes {lost} won't be there. Your chats are all here."),
                        false => format!("Changes {lost} weren't kept. Your chats are all here.{}", ask_again(false)),
                    }
                }
            };
            let title = match (pending, too_big, save) {
                (true, _, _) => "Your computer stopped",
                (false, true, Some(_)) => "Your computer's newest save didn't fit its disk",
                (false, _, _) => "Your computer restarted",
            };
            Notice {
                text: Some(said),
                // its OK names which notice of that life it is (`saw_notice`)
                actions: vec![NoticeAction::post("OK", at("notices/seen"), if *too_big && !*pending && save.is_some() { seen_too_big(*life) } else { body("life", *life) })],
                ..notice(format!("went_back:{life}"), "went_back", NoticeLevel::Info, title.into())
            }
        }
        // its save may not restore beside the new image: it stays on the
        // one it has, and a restart (which would take the new one) is not
        // offered until there is room (docs/computers.md, "An image's share
        // of the disk")
        ComputerNotice::Update { version, room_first: true } => Notice {
            text: Some("Make room first: ask your agent to move big files to storage. Until then your computer stays as it is.".into()),
            actions: [
                f.changelog.map(|base| NoticeAction::open("What's new", format!("{base}#{version}"))),
                Some(NoticeAction::post("Later", at("notices/later"), body("version", version.as_str()))),
            ]
            .into_iter()
            .flatten()
            .collect(),
            ..notice(format!("update:{version}:room"), "update", NoticeLevel::Info, "An update is ready for your computer".into())
        },
        ComputerNotice::Update { version, room_first: false } => Notice {
            // never restarted behind their agents' backs; an always-on
            // computer never sleeps, so never updates by itself
            text: Some(format!("Restart to get it; your chats and work are kept.{}", if f.always_on { "" } else { " It also updates by itself the next time your computer sleeps." })),
            actions: [
                Some(restart("Restart")),
                f.changelog.map(|base| NoticeAction::open("What's new", format!("{base}#{version}"))),
                Some(NoticeAction::post("Later", at("notices/later"), body("version", version.as_str()))),
            ]
            .into_iter()
            .flatten()
            .collect(),
            ..notice(format!("update:{version}"), "update", NoticeLevel::Info, "An update is ready for your computer".into())
        },
        ComputerNotice::DiskFilling { room, .. } => Notice {
            // Paul, 2026-11-18: its agent makes room (`fragment offload`, the
            // `disk-space-finite` skill). The room is what a restore of its
            // save leaves (docs/computers.md, "Room to restore"), never what
            // `df` says: at none, its next start may not restore it.
            text: Some(if *room == 0 { "It may not start again until there is room. Ask your agent to move big files to storage." } else { "Ask your agent to move big files to storage." }.into()),
            ..notice("disk_filling".into(), "disk_filling", NoticeLevel::Warn, if *room == 0 { "Your computer is full".into() } else { format!("Your computer is almost full ({} left)", size(*room)) })
        },
        // Paul, 2026-12-05 (FIN-1108): show the owner first, as a trial's end
        // is told; nothing of it is logged naming the computer
        ComputerNotice::Unreached { dns_since: Some(since), .. } => Notice {
            text: Some(format!("For {}, the name servers where it runs haven't answered, so your agents may not reach websites. Your chats and Finite itself still work.", span(f.now_ms.saturating_sub(*since)))),
            ..notice("unreached:dns".into(), "unreached", NoticeLevel::Warn, "Your computer can't look up web addresses".into())
        },
        // what its agent asked, in its agent's open chat (FIN-1198): calm,
        // its agent's own words, its countdown, and Stop, which ends the
        // hold at once: it then sleeps as it would have with none (an open
        // chat's wait still applies), so its words promise no "now"
        ComputerNotice::Awake { agent, reason, since, until } => Notice {
            text: Some(format!("Your agent asked, for: {reason}")),
            until: Some(Until { at: *until, said: "It can sleep again".into() }),
            actions: vec![NoticeAction::post("Stop", at("awake/stop"), stop_hold(agent, *since)).done("Stopped. Your computer will sleep once it's idle.")],
            agent: Some(agent.clone()),
            ..notice(format!("awake:{agent}:{since}"), "awake", NoticeLevel::Info, "Your computer is staying awake".into())
        },
        ComputerNotice::Unreached { from, to, .. } => {
            let (from, to) = (from.unwrap_or(f.now_ms), to.unwrap_or(f.now_ms));
            Notice {
                text: Some(format!("For {}, ending {} ago, your agents couldn't reach Finite, so they may have missed messages then. It's back now.", span(to.saturating_sub(from)), span(f.now_ms.saturating_sub(to)))),
                ..notice(format!("unreached:{to}"), "unreached", NoticeLevel::Info, "Your computer couldn't reach Finite".into())
            }
        }
    }
}

/// What a lost life's notice adds once its computer is back (not
/// `pending`) when a turn may have run on it after its save (not
/// `unchanged`): a message its agent was answering then may never be
/// answered, as its computer came back from before it (FIN-1097: a Mac's
/// power cut on a box). Its bridge takes a cut turn up again by itself
/// when it can (FIN-501), and a message sent again while it does runs
/// after it, twice over, so it asks for one only with no reply and no
/// work on one; never while it is still stopped.
fn ask_again(unchanged: bool) -> &'static str {
    if unchanged {
        ""
    } else {
        " If an agent was answering you when it stopped, it may carry on by itself. If a minute later its chat shows no reply and it isn't working on one, send your message again."
    }
}

/// Why a computer won't start, in plain words; the platform's own stay in
/// the notice's detail, for whoever helps. No time it may not keep: a big
/// restore takes a start up to 15 minutes (#1001).
fn wont_start(why: &str) -> &'static str {
    let lower = why.to_ascii_lowercase();
    if why.contains(NO_ROOM) {
        "There's no room on its server for another computer right now, so it can't start."
    } else if why.contains("not ready within") {
        "It didn't finish starting in time."
    } else if why.contains("kept stopping") {
        "It kept stopping as soon as it started."
    } else if why.contains("check") {
        "Its saved files didn't pass their check."
    } else if ["restore", "archive", "backup"].iter().any(|w| lower.contains(w)) {
        "Its save couldn't be restored."
    } else {
        "It couldn't start."
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fragment_proto::computer::LossCause;
    use serde_json::json;

    const MIN: i64 = 60_000;

    fn facts() -> Facts<'static> {
        Facts { computer: "computer:0123456789abcdef01234567", generation: 7, always_on: false, support: Some("mailto:help@example.com"), changelog: None, now_ms: 100 * MIN, agents_own: false }
    }

    /// Goal: a person's computers never tell two notices by one id, so a
    /// read or a dismiss of one is never another's: their own computer's ids
    /// as they were, an agent's own's naming it. Invalid: an update ready on
    /// both told as one `update:<version>`.
    #[test]
    fn an_agents_own_computers_notices_name_it() {
        let told = [ComputerNotice::Update { version: "0123456789ab".into(), room_first: false }, ComputerNotice::WontWake { why: "x".into() }];
        let theirs: Vec<String> = said(&told, &facts()).into_iter().map(|n| n.id).collect();
        let agents = Facts { computer: "computer:fedcba9876543210fedcba98", agents_own: true, ..facts() };
        let its: Vec<String> = said(&told, &agents).into_iter().map(|n| n.id).collect();
        assert_eq!(theirs, ["update:0123456789ab", "wont_wake"], "their own computer's ids are as they were");
        assert_eq!(its, ["update:0123456789ab@computer:fedcba9876543210fedcba98", "wont_wake@computer:fedcba9876543210fedcba98"]);
        assert!(its.iter().all(|id| crate::notice::valid_notice_id(id)), "a notice id still: {its:?}");
    }

    fn post(n: &Notice) -> Vec<(String, String, serde_json::Value)> {
        n.actions.iter().map(|a| (a.label.clone(), a.post.clone().unwrap_or_default(), a.body.clone().unwrap_or_default())).collect()
    }

    /// Goal: each kind says what is so, calmly, and carries the route that
    /// answers it, so a client draws it with no code of its own.
    #[test]
    fn each_kind_in_words_with_its_routes() {
        let f = facts();
        let at = "/api/computers/computer:0123456789abcdef01234567";
        let wont = &said(&[ComputerNotice::WontWake { why: "the container was not ready within 600 s".into() }], &f)[0];
        assert_eq!((wont.level, wont.title.as_str()), (NoticeLevel::Warn, "Your computer won't start"));
        assert_eq!(wont.text.as_deref(), Some("It didn't finish starting in time. Your agents can't answer until it does."));
        assert_eq!(wont.detail.as_deref(), Some("computer:0123456789abcdef01234567: the container was not ready within 600 s"));
        assert_eq!(post(wont)[0], ("Restart".into(), format!("{at}/restart"), json!({ "generation": 7 })));
        assert_eq!(wont.actions[1].open.as_deref(), Some("mailto:help@example.com"));
        let no_help = said(&[ComputerNotice::WontWake { why: "x".into() }], &Facts { support: None, ..facts() });
        assert_eq!(no_help[0].actions.len(), 1, "no support link, no Get help");

        let unsaved = &said(&[ComputerNotice::Unsaved { since: 88 * MIN, save: Some(3), failing_since: 90 * MIN, failures: 3, why: "R2 is down".into(), stops_at: Some(130 * MIN) }], &f)[0];
        assert_eq!(unsaved.text.as_deref(), Some("It hasn't saved for 12 minutes, so what its agents did since isn't kept yet. It keeps trying, and Restart tries to save first. If it still can't, it stops in about 30 minutes."));
        // its stop is no end of what it tells: a stop's own save may run on
        // past it, so the notice keeps no expiry (`until`: ends by the clock)
        assert_eq!(unsaved.until, None);
        let past = &said(&[ComputerNotice::Unsaved { since: 88 * MIN, save: Some(3), failing_since: 90 * MIN, failures: 3, why: "R2 is down".into(), stops_at: Some(99 * MIN) }], &f)[0];
        assert!(past.text.as_deref().is_some_and(|t| t.ends_with("If it still can't, it stops soon.")), "{:?}", past.text);
        assert_eq!(post(unsaved), vec![("Restart now".into(), format!("{at}/restart"), json!({ "generation": 7 }))]);

        let back = |pending, save: Option<u64>, ended_at: Option<i64>| {
            said(&[ComputerNotice::WentBack { life: 6, cause: LossCause::Crash, ended_at, pending, save, saved_at: save.map(|_| 20 * MIN), at: None, unchanged: false, too_big: false }], &f).remove(0)
        };
        let told = back(false, Some(2), Some(60 * MIN));
        assert_eq!((told.level, told.title.as_str(), told.id.as_str()), (NoticeLevel::Info, "Your computer restarted", "went_back:6"));
        assert_eq!(told.text.as_deref(), Some("Changes made in the 40 minutes before it stopped weren't kept. Your chats are all here. If an agent was answering you when it stopped, it may carry on by itself. If a minute later its chat shows no reply and it isn't working on one, send your message again."));
        assert_eq!(post(&told), vec![("OK".into(), format!("{at}/notices/seen"), json!({ "life": 6 }))]);
        assert_eq!(back(true, Some(2), Some(60 * MIN)).text.as_deref(), Some("When it starts again, changes made in the 40 minutes before it stopped won't be there. Your chats are all here."));
        assert_eq!(back(true, Some(2), None).text.as_deref(), Some("When it starts again, changes on it since its last save won't be there. Your chats are all here."));
        // a turn may have run after its save, and its message may never be
        // answered (FIN-1097): once it's back, its owner is asked to send it
        // again if no reply and no work on one shows; while it's still
        // stopped, not yet (its bridge may take the turn up when it starts)
        assert_eq!(back(false, None, None).text.as_deref(), Some("Nothing on it was saved yet, so it started fresh. Your chats are all here. If an agent was answering you when it stopped, it may carry on by itself. If a minute later its chat shows no reply and it isn't working on one, send your message again."));
        assert_eq!(back(true, None, None).text.as_deref(), Some("Nothing on it was saved yet, so it will start fresh. Your chats are all here."));
        // a loss within a minute of its save reads as words too (the e2e's shot: "in the a minute")
        let quick = said(&[ComputerNotice::WentBack { life: 6, cause: LossCause::Crash, ended_at: Some(20 * MIN + 30_000), pending: false, save: Some(2), saved_at: Some(20 * MIN), at: None, unchanged: false, too_big: false }], &f);
        assert_eq!(quick[0].text.as_deref(), Some("Changes made in the 1 minute before it stopped weren't kept. Your chats are all here. If an agent was answering you when it stopped, it may carry on by itself. If a minute later its chat shows no reply and it isn't working on one, send your message again."));
        assert_eq!(back(true, None, Some(60 * MIN)).title, "Your computer stopped");
        // no turn ran and no port tab was used after its save (11-18: a
        // tab left open overnight was told as 11 hours of changes lost):
        // it says what it went back to, and no loss
        let unchanged = |pending, ended_at: Option<i64>| {
            said(&[ComputerNotice::WentBack { life: 6, cause: LossCause::Crash, ended_at, pending, save: Some(2), saved_at: Some(20 * MIN), at: None, unchanged: true, too_big: false }], &f).remove(0)
        };
        let told = unchanged(false, Some(20 * MIN + 11 * 60 * MIN));
        assert_eq!((told.level, told.title.as_str()), (NoticeLevel::Info, "Your computer restarted"));
        assert_eq!(told.text.as_deref(), Some("It went back to its save from 11 hours before it stopped. Your agents' work and chats are all here."));
        assert_eq!(unchanged(true, Some(60 * MIN)).text.as_deref(), Some("When it starts again, it goes back to its save from 40 minutes before it stopped. Your agents' work and chats are all here."));
        assert_eq!(unchanged(false, None).text.as_deref(), Some("It went back to its last save. Your agents' work and chats are all here."));
        assert_eq!(unchanged(true, None).text.as_deref(), Some("When it starts again, it goes back to its last save. Your agents' work and chats are all here."));
        let fresh = said(&[ComputerNotice::WentBack { life: 6, cause: LossCause::Crash, ended_at: None, pending: false, save: None, saved_at: None, at: None, unchanged: true, too_big: false }], &f);
        assert_eq!(fresh[0].text.as_deref(), Some("Nothing on it was saved yet, so it started fresh. Your chats are all here."), "no save: as ever");
        // its newest save did not fit its disk (Paul, 2026-11-20): plainly
        // so, where it went back to, and that the newer files are kept
        let too_big = |ended_at: Option<i64>| {
            said(&[ComputerNotice::WentBack { life: 6, cause: LossCause::Unusable, ended_at, pending: false, save: Some(2), saved_at: Some(20 * MIN), at: Some(90 * MIN), unchanged: false, too_big: true }], &f).remove(0)
        };
        let told = too_big(Some(20 * MIN + 8 * 60 * MIN));
        assert_eq!((told.level, told.title.as_str(), told.id.as_str()), (NoticeLevel::Info, "Your computer's newest save didn't fit its disk", "went_back:6"));
        assert_eq!(told.text.as_deref(), Some("It went back to its save from 8 hours before it stopped. The newer files are kept for 30 days: you can still export them in Settings."));
        assert_eq!(post(&told), vec![("OK".into(), format!("{at}/notices/seen"), json!({ "life": 6, "tooBig": true }))]);
        assert_eq!(too_big(None).text.as_deref(), Some("It went back to an older save. The newer files are kept for 30 days: you can still export them in Settings."));

        let update = &said(&[ComputerNotice::Update { version: "0123456789ab".into(), room_first: false }], &f)[0];
        assert_eq!(update.text.as_deref(), Some("Restart to get it; your chats and work are kept. It also updates by itself the next time your computer sleeps."));
        assert_eq!(post(update)[1], ("Later".into(), format!("{at}/notices/later"), json!({ "version": "0123456789ab" })));
        let always = said(&[ComputerNotice::Update { version: "0123456789ab".into(), room_first: false }], &Facts { always_on: true, ..facts() });
        assert_eq!(always[0].text.as_deref(), Some("Restart to get it; your chats and work are kept."), "an always-on computer never sleeps");
        let with_changelog = said(&[ComputerNotice::Update { version: "0123456789ab".into(), room_first: false }], &Facts { changelog: Some("https://changelog--k3x9.finite.place"), ..facts() });
        assert_eq!(with_changelog[0].actions.len(), 3);
        assert_eq!(with_changelog[0].actions[1].label, "What's new");
        assert_eq!(with_changelog[0].actions[1].open.as_deref(), Some("https://changelog--k3x9.finite.place#0123456789ab"));
        // its save may not restore beside the new image: room first, no restart
        let waits = &said(&[ComputerNotice::Update { version: "0123456789ab".into(), room_first: true }], &f)[0];
        assert_eq!(waits.text.as_deref(), Some("Make room first: ask your agent to move big files to storage. Until then your computer stays as it is."));
        assert_eq!(post(waits), vec![("Later".into(), format!("{at}/notices/later"), json!({ "version": "0123456789ab" }))], "Later alone: no Restart");
        assert_ne!(waits.id, update.id, "another thing told: another id");

        // its room, never df's free (2026-11-20: 2.1 GB free, and no room to restore)
        let disk = &said(&[ComputerNotice::DiskFilling { total: 20_000_002_048, free: 9_000_000_000, room: 2_972_226_560 }], &f)[0];
        assert_eq!(disk.title, "Your computer is almost full (3.0 GB left)");
        assert_eq!(disk.text.as_deref(), Some("Ask your agent to move big files to storage."));
        assert!(disk.actions.is_empty());
        let full = &said(&[ComputerNotice::DiskFilling { total: 20_000_002_048, free: 2_100_000_000, room: 0 }], &f)[0];
        assert_eq!(full.title, "Your computer is full");
        assert_eq!(full.text.as_deref(), Some("It may not start again until there is room. Ask your agent to move big files to storage."));
    }

    /// Goal (FIN-1108): its owner is told, in plain words, that public DNS
    /// isn't answering where it runs (a warning: true while it lasts), and
    /// of a long run its agents couldn't reach Finite (an info, after it).
    #[test]
    fn an_unreached_computer_is_told_in_plain_words() {
        let f = facts();
        let dns = &said(&[ComputerNotice::Unreached { dns_since: Some(f.now_ms - 12 * MIN), from: None, to: None }], &f)[0];
        assert_eq!((dns.level, dns.title.as_str(), dns.id.as_str()), (NoticeLevel::Warn, "Your computer can't look up web addresses", "unreached:dns"));
        assert_eq!(dns.text.as_deref(), Some("For 12 minutes, the name servers where it runs haven't answered, so your agents may not reach websites. Your chats and Finite itself still work."));
        assert!(dns.actions.is_empty() && dns.detail.is_none(), "nothing to press, and nothing of the platform's");
        let run = &said(&[ComputerNotice::Unreached { dns_since: None, from: Some(f.now_ms - 90 * MIN), to: Some(f.now_ms - 41 * MIN) }], &f)[0];
        assert_eq!((run.level, run.title.as_str()), (NoticeLevel::Info, "Your computer couldn't reach Finite"));
        assert_eq!(run.text.as_deref(), Some("For 49 minutes, ending 41 minutes ago, your agents couldn't reach Finite, so they may have missed messages then. It's back now."));
    }

    /// Goal: a client keys its rows by id: unique among one computer's
    /// notices, the same across reads while each tells the same thing.
    #[test]
    fn ids_are_unique_and_stable() {
        let told = vec![
            ComputerNotice::WontWake { why: "x".into() },
            ComputerNotice::Update { version: "0123456789ab".into(), room_first: false },
            ComputerNotice::Update { version: "0123456789ab".into(), room_first: true },
            ComputerNotice::DiskFilling { total: 2, free: 1, room: 0 },
            ComputerNotice::Unreached { dns_since: Some(1), from: None, to: None },
            ComputerNotice::Unreached { dns_since: None, from: Some(1), to: Some(2) },
        ];
        let ids: Vec<String> = said(&told, &facts()).into_iter().map(|n| n.id).collect();
        let unique: std::collections::BTreeSet<&String> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len(), "{ids:?}");
        let later = said(&told, &Facts { now_ms: facts().now_ms + 10 * MIN, ..facts() });
        assert_eq!(later.into_iter().map(|n| n.id).collect::<Vec<_>>(), ids);
    }

    #[test]
    fn why_a_start_failed_in_plain_words() {
        assert_eq!(wont_start("the guest kept stopping"), "It kept stopping as soon as it started.");
        assert_eq!(wont_start("the image's check of the save failed"), "Its saved files didn't pass their check.");
        assert_eq!(wont_start("Restore of archive 4 failed"), "Its save couldn't be restored.");
        assert_eq!(wont_start("the image would not pull"), "It couldn't start.");
        // a box out of room for it, as the lifecycle keeps the runtime's
        // refusal (FIN-1237), never a computer that kept stopping
        let refused = format!("its container kept stopping: start 4 stopped before it was ready: {NO_ROOM}");
        assert_eq!(wont_start(&refused), "There's no room on its server for another computer right now, so it can't start.");
    }

    /// Goal: a changelog configured at a path of its own
    /// (`https://docs.example.com/releases/`) is opened at that path, as
    /// written: the inbox's View full changelog at it (`NoticeList.changelog`,
    /// the target resolved), an update's What's new at it with the version as
    /// its anchor. A host that serves only `/releases/` answers both. One at
    /// a path with no slash is kept as written too, and one at its root is
    /// its origin.
    #[test]
    fn a_changelog_at_a_path_is_opened_at_that_exact_path() {
        use crate::notice::ChangelogTarget;
        let opened = |configured: &str| {
            let base = ChangelogTarget::parse(configured).expect("an https URL").resolve(|_| unreachable!("not a fragment"));
            let update = said(&[ComputerNotice::Update { version: "0123456789ab".into(), room_first: false }], &Facts { changelog: Some(&base), ..facts() });
            let whats_new = update[0].actions.iter().find(|a| a.label == "What's new").and_then(|a| a.open.clone()).expect("What's new");
            (base, whats_new)
        };
        assert_eq!(opened("https://docs.example.com/releases/"), ("https://docs.example.com/releases/".into(), "https://docs.example.com/releases/#0123456789ab".into()));
        assert_eq!(opened("https://docs.example.com/releases"), ("https://docs.example.com/releases".into(), "https://docs.example.com/releases#0123456789ab".into()));
        assert_eq!(opened("https://changelog.example.com/"), ("https://changelog.example.com".into(), "https://changelog.example.com#0123456789ab".into()));
    }
}
