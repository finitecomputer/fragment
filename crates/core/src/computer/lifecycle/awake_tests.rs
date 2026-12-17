//! Its agents' awake holds (FIN-1198): one asked from a turn keeps its start
//! awake to its end and no further; one asked otherwise, or out of bounds,
//! is refused; one asked again moves later, never earlier; one never
//! outlives its start, its agent's end or its owner's Stop.

use fragment_proto::computer::{ComputerNotice, LifeEnd};
use fragment_proto::notice::NoticeLevel;
use serde_json::json;

use super::*;
use crate::computer::testing::{save_asked, started, T};
use crate::computer::*;

const HOUR: i64 = 3_600_000;
const JUNIPER: &str = "juniper--k3x9";
const FRED: &str = "fred--k3x9";

fn ask(l: &mut Lifecycle, agent: &str, for_ms: i64, at: i64) -> Step {
    l.apply(Event::AwakeAsked { agent: agent.into(), reason: "an overnight crawl".into(), for_ms }, at)
}

/// Asked from a turn: its keepalive opens at `at`, the agent asks, and the
/// turn ends two seconds on. The ask's step.
fn asked_in_turn(l: &mut Lifecycle, agent: &str, for_ms: i64, at: i64) -> Step {
    l.apply(Event::Opened { socket: Socket::Keepalive }, at);
    let s = ask(l, agent, for_ms, at + 1_000);
    l.apply(Event::Closed { socket: Socket::Keepalive }, at + 2_000);
    s
}

/// Its alarms up to `until`, fired as the DO fires them, each awake save
/// answered (kept): when each was asked, when it began to sleep (if it
/// did), what it metered, and when each reminder came, of whom.
#[allow(clippy::type_complexity)]
fn alarms(l: &mut Lifecycle, until: i64) -> (Vec<i64>, Option<i64>, Vec<(i64, i64)>, Vec<(i64, String)>) {
    let (mut saves, mut metered, mut reminded) = (vec![], vec![], vec![]);
    let meter = |s: &Step, metered: &mut Vec<(i64, i64)>| metered.extend(s.actions.iter().filter_map(|a| if let Action::Meter { from_ms, to_ms } = a { Some((*from_ms, *to_ms)) } else { None }));
    // bounded: a day of alarms, every METER_EVERY_MS at the most
    for _ in 0..1_000 {
        let Some(at) = l.next_alarm().filter(|at| *at <= until) else { return (saves, None, metered, reminded) };
        let s = l.apply(Event::Alarm, at);
        meter(&s, &mut metered);
        reminded.extend(s.actions.iter().filter_map(|a| if let Action::Remind { agent, .. } = a { Some((at, agent.clone())) } else { None }));
        if s.actions.iter().any(|a| matches!(a, Action::Sleep { .. })) {
            return (saves, Some(at), metered, reminded);
        }
        if let Some(generation) = s.actions.iter().find_map(|a| if let Action::Hold { generation } = a { Some(*generation) } else { None }) {
            saves.push(at);
            let (_, _, seq) = save_asked(&l.apply(Event::Held { generation, held: true }, at + 100));
            assert_eq!(l.apply(Event::Saved { generation, seq }, at + 200).actions, vec![Action::Unhold { generation }]);
        }
    }
    panic!("more alarms than a day asks for");
}

/// The sleep begun at `at` saved and stopped: its life's end.
fn slept(l: &mut Lifecycle, at: i64) -> Ended {
    let g = l.generation();
    let (_, _, seq) = save_asked(&l.apply(Event::Held { generation: g, held: true }, at + 500));
    assert_eq!(l.apply(Event::Saved { generation: g, seq }, at + 1_000).actions, vec![Action::Stop { generation: g, saved: true }]);
    l.apply(Event::Asleep { generation: g }, at + 2_000).ended.expect("a life ends at its sleep")
}

fn told(l: &Lifecycle) -> Vec<ComputerNotice> {
    notices(l, &Saves::default(), &Images::default(), &Rules::default())
}

/// Goal (valid): an agent's hold, asked from a turn, keeps its computer
/// awake past every idle wait to the hold's end, saved every
/// `SAVE_EVERY_MS` as a turn is, metered as any awake time (one run of
/// intervals, nothing skipped or twice), and it sleeps at that end with no
/// idle wait after, its hold gone with its life. Its owner is told of it
/// while it holds, its agent's words and its end. Method: the DO's alarms.
#[test]
fn an_awake_hold_keeps_it_awake_to_its_end_and_no_further() {
    let mut l = Lifecycle::new();
    let g = started(&mut l, T);
    let s = asked_in_turn(&mut l, JUNIPER, 3 * HOUR, T + 10_000);
    assert_eq!(s.refused, None, "asked from a turn: taken");
    let until = T + 11_000 + 3 * HOUR;
    let hold = l.awake_holds().next().cloned().expect("its hold");
    assert_eq!(hold, AwakeHold { agent: JUNIPER.into(), reason: "an overnight crawl".into(), generation: g, since_ms: T + 11_000, until_ms: until, reminded: false });
    assert_eq!(told(&l), vec![ComputerNotice::Awake { agent: JUNIPER.into(), reason: "an overnight crawl".into(), since: T + 11_000, until }]);
    let (saves, slept_at, metered, reminded) = alarms(&mut l, T + 5 * HOUR);
    assert_eq!(slept_at, Some(until), "it sleeps at the hold's end, never before, no idle wait after");
    assert_eq!(reminded, vec![(until - AWAKE_REMIND_MS, JUNIPER.to_string())], "its agent reminded once, AWAKE_REMIND_MS before its end");
    // saved through its job as through a turn, its turn's end first
    assert!(saves.len() >= 11 && saves.windows(2).all(|w| w[1] - w[0] <= SAVE_EVERY_MS), "saved every SAVE_EVERY_MS while held: {saves:?}");
    // metered as any awake time: one run from its start to its sleep
    assert_eq!(metered.first().map(|m| m.0), Some(T + 3_000));
    assert_eq!(metered.last().map(|m| m.1), Some(until));
    assert!(metered.windows(2).all(|w| w[0].1 == w[1].0), "no time skipped or metered twice: {metered:?}");
    let ended = slept(&mut l, until);
    assert_eq!((ended.generation, ended.by, ended.saved), (g, LifeEnd::Sleep, true));
    assert!(l.awake.is_empty() && told(&l).is_empty(), "its hold went with its life: {l:?}");
}

/// Goal (invalid): an ask is refused before its computer looks when its
/// reason is no one line of at most `AWAKE_REASON_MAX_CHARS` characters or
/// its time is out of `AWAKE_FOR_MIN_MS..=AWAKE_FOR_MAX_MS`; and by its
/// computer when it is not awake, or not asked from its agents' work (no
/// keepalive open: a script its turn left running), keeping nothing, and
/// it sleeps as it would have. An always-on computer keeps none: it stays
/// awake anyway. A start keeps at most `AWAKE_HOLDS_MAX`. Method: the
/// pure check, and each event.
#[test]
fn an_awake_ask_outside_a_turn_or_out_of_bounds_is_refused() {
    let at_most = "x".repeat(AWAKE_REASON_MAX_CHARS);
    for (reason, for_ms, ok) in [
        ("a crawl", AWAKE_FOR_MIN_MS, true),
        ("a crawl", AWAKE_FOR_MAX_MS, true),
        (at_most.as_str(), HOUR, true),
        ("une compilation très longue 🌙", HOUR, true),
        ("", HOUR, false),
        ("   ", HOUR, false),
        ("a crawl\nthen more", HOUR, false),
        ("a\u{7}crawl", HOUR, false),
        (&format!("{at_most}x"), HOUR, false),
        ("a crawl", AWAKE_FOR_MIN_MS - 1, false),
        ("a crawl", AWAKE_FOR_MAX_MS + 1, false),
        ("a crawl", 0, false),
        ("a crawl", -HOUR, false),
    ] {
        assert_eq!(awake_ask_refused(reason, for_ms).is_none(), ok, "{reason:?} for {for_ms} ms");
    }
    // asleep, and starting: refused, starting nothing
    let mut l = Lifecycle::new();
    let s = ask(&mut l, JUNIPER, HOUR, T);
    assert!(s.refused.is_some() && s.actions.is_empty() && l.awake.is_empty(), "{s:?}");
    l.apply(Event::Wake { why: Wake::Record }, T);
    let s = ask(&mut l, JUNIPER, HOUR, T + 1_000);
    assert!(s.refused.is_some() && l.awake.is_empty(), "starting: {s:?}");
    // awake, but no turn: refused, and it sleeps at its idle wait's end
    let g = l.generation();
    l.apply(Event::Ready { generation: g }, T + 3_000);
    let s = ask(&mut l, JUNIPER, HOUR, T + 60_000);
    assert_eq!(s.refused.as_deref(), Some("a computer is kept awake only from a turn: ask while you are at work"));
    assert!(l.awake.is_empty() && told(&l).is_empty());
    assert_eq!(alarms(&mut l, T + HOUR).1, Some(T + IDLE_MS), "it sleeps as it would have");
    // always on: nothing kept, nothing told, nothing refused
    let mut l = Lifecycle::new();
    started(&mut l, T);
    l.apply(Event::AlwaysOn { on: true }, T + 4_000);
    let s = asked_in_turn(&mut l, JUNIPER, HOUR, T + 10_000);
    assert!(s.refused.is_none() && l.awake.is_empty() && told(&l).is_empty(), "{s:?}");
    // one an agent, AWAKE_HOLDS_MAX at most
    let mut l = Lifecycle::new();
    started(&mut l, T);
    l.apply(Event::Opened { socket: Socket::Keepalive }, T + 10_000);
    for i in 0..AWAKE_HOLDS_MAX {
        assert_eq!(ask(&mut l, &format!("agent{i}--k3x9"), HOUR, T + 11_000).refused, None);
    }
    let s = ask(&mut l, "one-more--k3x9", HOUR, T + 12_000);
    assert!(s.refused.is_some() && l.awake.len() == AWAKE_HOLDS_MAX, "{s:?}");
    assert_eq!(ask(&mut l, "agent0--k3x9", 2 * HOUR, T + 13_000).refused, None, "an agent holding one asks again");
}

/// Goal (replay): an agent that asks again keeps one hold, its first ask's,
/// its end moved later and never earlier, its newest words; another agent's
/// is its own, and the computer sleeps at the later end. An end of no hold
/// is nothing, and so is an end asked twice. Stored and read again, a
/// lifecycle keeps its holds; one stored before them reads none, and an
/// empty list is never written. Method: each event, and the stored text.
#[test]
fn an_awake_ask_again_moves_its_end_later_never_earlier() {
    let mut l = Lifecycle::new();
    let g = started(&mut l, T);
    l.apply(Event::Opened { socket: Socket::Keepalive }, T + 10_000);
    ask(&mut l, JUNIPER, 3 * HOUR, T + 11_000);
    // again, sooner: nothing earlier, its words the newest
    let s = l.apply(Event::AwakeAsked { agent: JUNIPER.into(), reason: "the crawl, part two".into(), for_ms: HOUR }, T + 12_000);
    assert_eq!(s.refused, None);
    let want = AwakeHold { agent: JUNIPER.into(), reason: "the crawl, part two".into(), generation: g, since_ms: T + 11_000, until_ms: T + 11_000 + 3 * HOUR, reminded: false };
    assert_eq!(l.awake, vec![want.clone()]);
    // again, later: its end moves, its first ask stays
    ask(&mut l, JUNIPER, AWAKE_FOR_MAX_MS, T + 2 * HOUR);
    assert_eq!(l.awake.len(), 1);
    assert_eq!((l.awake[0].since_ms, l.awake[0].until_ms), (T + 11_000, T + 2 * HOUR + AWAKE_FOR_MAX_MS));
    // another agent's, its own
    ask(&mut l, FRED, HOUR, T + 2 * HOUR + 1_000);
    assert_eq!(l.awake.len(), 2);
    // an end of none, and one asked twice: nothing
    let s = l.apply(Event::AwakeEnded { agent: "nobody--k3x9".into(), since: None }, T + 2 * HOUR + 2_000);
    assert!(s.actions.is_empty() && s.refused.is_none() && l.awake.len() == 2, "{s:?}");
    l.apply(Event::AwakeEnded { agent: FRED.into(), since: None }, T + 2 * HOUR + 3_000);
    let once = l.clone();
    l.apply(Event::AwakeEnded { agent: FRED.into(), since: None }, T + 2 * HOUR + 3_000);
    assert_eq!(l, once, "an end asked twice is the first");
    assert_eq!(l.awake.iter().map(|h| h.agent.as_str()).collect::<Vec<_>>(), vec![JUNIPER]);
    // stored and read again: the same, holds and all
    let text = serde_json::to_string(&l).unwrap();
    assert!(text.contains(r#""awake":[{"agent":"juniper--k3x9""#), "{text}");
    assert_eq!(Lifecycle::read(&text).unwrap(), (l.clone(), false));
    // one stored before holds were kept reads none, and none is never written
    let mut before: serde_json::Value = serde_json::from_str(&text).unwrap();
    before.as_object_mut().unwrap().remove("awake");
    let (read, _) = Lifecycle::read(&before.to_string()).unwrap();
    assert!(read.awake.is_empty() && !serde_json::to_string(&read).unwrap().contains(r#""awake":"#));
}

/// Goal: the end of an agent's hold (its own `fragment awake --end`, or its
/// owner's Stop) lets it sleep as it would have with none: at once when
/// nothing else holds it, once what does runs out otherwise, what its job
/// wrote saved first, after a save under way. Invalid: a Stop of an older
/// hold's notice ends none asked since. Method: each end, and the alarms
/// after it.
#[test]
fn an_end_or_its_owners_stop_lets_it_sleep_as_it_would_have() {
    // nothing else holds it: it sleeps at the next alarm, a sleep's save
    let mut l = Lifecycle::new();
    let g = started(&mut l, T);
    asked_in_turn(&mut l, JUNIPER, AWAKE_FOR_MAX_MS, T + 10_000);
    let s = l.apply(Event::AwakeEnded { agent: JUNIPER.into(), since: None }, T + HOUR);
    assert_eq!(s.alarm_ms, Some(T + 12_000 + IDLE_MS), "its turn's hold long past: due at once");
    assert!(told(&l).is_empty(), "its owner is told it no more");
    assert_eq!(l.apply(Event::Alarm, T + HOUR + 1).actions.last(), Some(&Action::Sleep { generation: g }));
    // a wake holds it: it sleeps at that hold's end, its job's work saved
    // once it settles before then
    let mut l = Lifecycle::new();
    started(&mut l, T);
    asked_in_turn(&mut l, JUNIPER, AWAKE_FOR_MAX_MS, T + 10_000);
    l.apply(Event::Wake { why: Wake::Record }, T + HOUR);
    l.apply(Event::AwakeEnded { agent: JUNIPER.into(), since: None }, T + HOUR + 1_000);
    assert_eq!(l.save_due_ms(), Some(T + HOUR + 1_000 + SAVE_SETTLE_MS), "its job's end is saved as a turn's end is");
    let (saves, slept_at, _, _) = alarms(&mut l, T + 3 * HOUR);
    assert_eq!((saves.first().copied(), slept_at), (Some(T + HOUR + 1_000 + SAVE_SETTLE_MS), Some(T + HOUR + IDLE_MS)));
    // a hold that ran out while a wake holds it: saved the same way
    let mut l = Lifecycle::new();
    started(&mut l, T);
    asked_in_turn(&mut l, JUNIPER, HOUR, T + 10_000);
    l.apply(Event::Wake { why: Wake::Record }, T + HOUR);
    let end = T + 11_000 + HOUR;
    assert!(l.next_alarm().is_some_and(|at| at <= end), "its alarm comes by its end, whatever else holds it");
    alarms(&mut l, end);
    assert!(l.awake.is_empty() && told(&l).is_empty() && l.save_due_ms() == Some(end + SAVE_SETTLE_MS), "gone at its end, its job saved once it settles: {l:?}");
    // its end while an awake save is under way: that save may have copied
    // before its job's last writes, so another follows it once it settles,
    // as one follows a turn that ends during a save
    let mut l = Lifecycle::new();
    let g = started(&mut l, T);
    asked_in_turn(&mut l, JUNIPER, AWAKE_FOR_MAX_MS, T + 10_000);
    let due = T + 12_000 + SAVE_SETTLE_MS;
    assert_eq!(l.apply(Event::Alarm, due).actions.last(), Some(&Action::Hold { generation: g }));
    let (_, _, seq) = save_asked(&l.apply(Event::Held { generation: g, held: true }, due + 100));
    l.apply(Event::AwakeEnded { agent: JUNIPER.into(), since: None }, due + 200);
    l.apply(Event::Saved { generation: g, seq }, due + 300);
    assert_eq!(l.save_due_ms(), Some(due + 200 + SAVE_SETTLE_MS), "its job's end saved after the save under way: {l:?}");
    let (saves, slept_at, _, _) = alarms(&mut l, T + 3 * HOUR);
    assert_eq!(saves.first().copied(), Some(due + 200 + SAVE_SETTLE_MS), "saved before it sleeps ({slept_at:?})");
    // its owner's Stop of an older hold's notice: a hold its agent asked
    // since goes on; its own notice's Stop ends it
    let mut l = Lifecycle::new();
    started(&mut l, T);
    asked_in_turn(&mut l, JUNIPER, HOUR, T + 10_000);
    l.apply(Event::AwakeEnded { agent: JUNIPER.into(), since: None }, T + 20_000);
    asked_in_turn(&mut l, JUNIPER, HOUR, T + 30_000);
    let s = l.apply(Event::AwakeEnded { agent: JUNIPER.into(), since: Some(T + 11_000) }, T + 40_000);
    assert!(s.actions.is_empty() && l.awake.len() == 1 && l.awake[0].since_ms == T + 31_000, "the newer hold goes on: {l:?}");
    assert_eq!(told(&l).len(), 1, "and its owner is told of it still");
    l.apply(Event::AwakeEnded { agent: JUNIPER.into(), since: Some(T + 31_000) }, T + 50_000);
    assert!(l.awake.is_empty() && told(&l).is_empty(), "{l:?}");
}

/// Goal (restart): a hold never outlives its start. Its owner's restart or
/// sleep ends it, and the start after holds none; a container its host
/// stops under it is a crash, never a quiet sleep (its job was running, so
/// its owner is told what went back), and nothing starts it again for the
/// hold; a hold of another start, as one stored across an isolate's end
/// may be, keeps nothing and tells nothing. Method: each end, then the
/// start after it.
#[test]
fn an_awake_hold_never_outlives_its_start() {
    // its owner's restart: gone, and the start after has none
    let mut l = Lifecycle::new();
    let g = started(&mut l, T);
    asked_in_turn(&mut l, JUNIPER, AWAKE_FOR_MAX_MS, T + 10_000);
    l.apply(Event::Restart { generation: g }, T + HOUR);
    assert!(l.awake.is_empty() && told(&l).is_empty(), "{l:?}");
    // its owner's sleep: the same
    let mut l = Lifecycle::new();
    started(&mut l, T);
    asked_in_turn(&mut l, JUNIPER, AWAKE_FOR_MAX_MS, T + 10_000);
    let s = l.apply(Event::Sleep, T + HOUR);
    assert!(s.actions.iter().any(|a| matches!(a, Action::Sleep { .. })) && l.awake.is_empty(), "{s:?}");
    // its host stops it under the hold: a crash, its job lost, told
    let mut l = Lifecycle::new();
    let g = started(&mut l, T);
    l.apply(Event::Opened { socket: Socket::Keepalive }, T + 10_000);
    ask(&mut l, JUNIPER, AWAKE_FOR_MAX_MS, T + 11_000);
    l.apply(Event::Closed { socket: Socket::Keepalive }, T + 12_000);
    let (saves, _, _, _) = alarms(&mut l, T + HOUR);
    assert!(!saves.is_empty(), "saved while held");
    let s = l.apply(Event::Exited { generation: g, no_room: false }, T + HOUR + 60_000);
    let ended = s.ended.expect("its life ended");
    assert_eq!((ended.by, ended.quiet, ended.unchanged), (LifeEnd::Exit, false, false), "a crash whose job may have written since its save");
    assert!(l.failures() == 1 && matches!(l.phase, Phase::Asleep { .. }), "a strike, and asleep: {l:?}");
    assert!(!l.start_due(T + HOUR + 60_000) && l.awake.is_empty(), "nothing starts it again for its hold: {l:?}");
    // the same stop with no hold, all its work saved: a quiet sleep
    let mut l = Lifecycle::new();
    let g = started(&mut l, T);
    asked_in_turn(&mut l, JUNIPER, HOUR, T + 10_000);
    l.apply(Event::AwakeEnded { agent: JUNIPER.into(), since: None }, T + 20_000);
    alarms(&mut l, T + 20_000 + SAVE_SETTLE_MS);
    assert_eq!(l.apply(Event::Exited { generation: g, no_room: false }, T + 60_000).ended.map(|e| (e.by, e.quiet)), Some((LifeEnd::Sleep, true)));
    // a hold of another start: nothing kept, nothing told, gone at the next event
    let mut l = Lifecycle::new();
    let g = started(&mut l, T);
    l.awake.push(AwakeHold { agent: JUNIPER.into(), reason: "a crawl".into(), generation: g - 1, since_ms: T, until_ms: T + HOUR, reminded: false });
    assert!(l.awake_holds().next().is_none() && !l.wanted(T + IDLE_MS) && told(&l).is_empty());
    l.apply(Event::Alarm, T + 60_000);
    assert!(l.awake.is_empty());
}

/// Goal: its owner is told of each hold in words, calmly, in its agent's
/// chat: its agent's own reason, its countdown to its end, and Stop, which
/// posts the agent to its computer's stop route. Its id is the hold's, so
/// an ask again (the same hold) keeps its row. Method: `said`.
#[test]
fn its_owner_is_told_of_a_hold_with_stop() {
    let n = ComputerNotice::Awake { agent: JUNIPER.into(), reason: "an overnight crawl".into(), since: T, until: T + HOUR };
    let facts = said::Facts { computer: "computer:aa", generation: 3, always_on: false, support: None, changelog: None, now_ms: T, agents_own: false };
    let said = said::said(&[n], &facts).remove(0);
    assert_eq!((said.id.as_str(), said.kind.as_str(), said.level, said.agent.as_deref()), (&*format!("awake:{JUNIPER}:{T}"), "awake", NoticeLevel::Info, Some(JUNIPER)));
    assert_eq!(said.title, "Your computer is staying awake");
    assert_eq!(said.text.as_deref(), Some("Your agent asked, for: an overnight crawl"));
    let until = said.until.expect("its countdown");
    assert_eq!((until.at, until.said.as_str()), (T + HOUR, "It can sleep again"));
    let stop = &said.actions[0];
    assert_eq!((stop.label.as_str(), stop.post.as_deref(), stop.body.clone(), stop.done.as_deref()), ("Stop", Some("/api/computers/computer:aa/awake/stop"), Some(json!({ "agent": JUNIPER, "since": T })), Some("Stopped. Your computer will sleep once it's idle.")));
    assert!(!said.must_answer && !said.dismissible && !said.quiet && said.actions.len() == 1);
}

/// Goal (FIN-1198, approved on 2026-12-09: one reminder a hold): its agent
/// is reminded of its hold's end `AWAKE_REMIND_MS` before it, once, as a
/// routine on its own `tasks` keyed by its hold and its end, which says how
/// to ask again or end in the platform's words, never the hold's reason
/// (its agent's, asked as its owner); replayed, the same key. Asked again
/// later, the new end is reminded of again; asked with no more than
/// `AWAKE_REMIND_MS` left, or again so, nothing (the asking turn knows).
/// A hold stored before reminders is reminded once. Method: each event at
/// the reminder's edge, and the stored text.
#[test]
fn its_agent_is_reminded_once_before_its_end() {
    let mut l = Lifecycle::new();
    started(&mut l, T);
    asked_in_turn(&mut l, JUNIPER, 2 * HOUR, T + 10_000);
    let until = T + 11_000 + 2 * HOUR;
    let due = until - AWAKE_REMIND_MS;
    assert!(l.next_alarm().is_some_and(|at| at <= due), "its alarm comes by its reminder");
    let reminds = |s: &Step| s.actions.iter().filter(|a| matches!(a, Action::Remind { .. })).cloned().collect::<Vec<_>>();
    assert!(reminds(&l.apply(Event::Alarm, due - 1)).is_empty(), "not a ms before");
    let at_due = reminds(&l.apply(Event::Alarm, due));
    let key = format!("awake:{}:{until}", T + 11_000);
    assert_eq!(at_due, vec![Action::Remind { agent: JUNIPER.into(), key: key.clone(), text: awake_reminder() }]);
    let Action::Remind { text, .. } = &at_due[0] else { unreachable!() };
    assert!(text.contains("30 more minutes") && text.contains("fragment awake --end") && text.contains("--for <time>"), "{text}");
    assert!(!text.contains("crawl"), "the platform's words, never its agent's reason, in a routine asked as its owner: {text}");
    assert_eq!(key, l.awake[0].reminder_key());
    // as its DO posts it: of a hold held still, never one ended or moved
    // meanwhile (an owner's Stop heard while a save before it was under way)
    assert!(l.awake_reminds_of(JUNIPER, &key, due) && !l.awake_reminds_of(FRED, &key, due));
    assert!(!l.awake_reminds_of(JUNIPER, &key, until), "past its end (no event since to drop it): posted never");
    let mut stopped = l.clone();
    stopped.apply(Event::AwakeEnded { agent: JUNIPER.into(), since: Some(T + 11_000) }, due + 10);
    assert!(!stopped.awake_reminds_of(JUNIPER, &key, due + 20), "stopped meanwhile: posted never");
    let mut moved = l.clone();
    moved.apply(Event::Opened { socket: Socket::Keepalive }, due + 10);
    ask(&mut moved, JUNIPER, 2 * HOUR, due + 20);
    assert!(!moved.awake_reminds_of(JUNIPER, &key, due + 30), "a later end asked meanwhile: its own reminder, not this one");
    assert!(reminds(&l.apply(Event::Alarm, due + 1)).is_empty() && reminds(&l.apply(Event::Alarm, due + 60_000)).is_empty(), "once");
    // stored, read again: reminded still, never again
    let text = serde_json::to_string(&l).unwrap();
    assert!(text.contains(r#""reminded":true"#), "{text}");
    let (mut read, _) = Lifecycle::read(&text).unwrap();
    assert!(reminds(&read.apply(Event::Alarm, due + 120_000)).is_empty());
    // asked again sooner, from a turn: its end stays, and so does its reminder
    l.apply(Event::Opened { socket: Socket::Keepalive }, due + 180_000);
    let s = ask(&mut l, JUNIPER, 20 * 60_000, due + 180_000);
    assert!(reminds(&s).is_empty() && l.awake[0].until_ms == until && l.awake[0].reminded, "{l:?}");
    // asked again later: a new end, reminded of again, at its own time
    let later = due + 240_000 + 2 * HOUR;
    let s = ask(&mut l, JUNIPER, 2 * HOUR, due + 240_000);
    l.apply(Event::Closed { socket: Socket::Keepalive }, due + 250_000);
    assert!(reminds(&s).is_empty() && l.awake[0].until_ms == later && !l.awake[0].reminded, "{l:?}");
    assert_eq!(reminds(&l.apply(Event::Alarm, later - AWAKE_REMIND_MS)), vec![Action::Remind { agent: JUNIPER.into(), key: format!("awake:{}:{later}", T + 11_000), text: awake_reminder() }]);
    // a hold asked with no more than AWAKE_REMIND_MS left: never reminded
    let mut l = Lifecycle::new();
    started(&mut l, T);
    asked_in_turn(&mut l, FRED, AWAKE_REMIND_MS, T + 10_000);
    assert!(l.awake[0].reminded && l.awake_reminder_ms().is_none());
    let (_, slept_at, _, reminded) = alarms(&mut l, T + HOUR);
    assert_eq!((slept_at, reminded), (Some(T + 11_000 + AWAKE_REMIND_MS), vec![]), "it sleeps at its end, its agent told nothing more");
    // a hold stored before reminders were kept: reminded once, at its time
    let mut l = Lifecycle::new();
    let g = started(&mut l, T);
    l.awake.push(AwakeHold { agent: FRED.into(), reason: "a crawl".into(), generation: g, since_ms: T, until_ms: T + 2 * HOUR, reminded: false });
    let mut stored: serde_json::Value = serde_json::to_value(&l).unwrap();
    assert!(stored["awake"][0].get("reminded").is_none(), "false is never written");
    stored["awake"][0].as_object_mut().unwrap().remove("reminded");
    let (mut read, _) = Lifecycle::read(&stored.to_string()).unwrap();
    assert_eq!(reminds(&read.apply(Event::Alarm, T + 2 * HOUR - AWAKE_REMIND_MS)).len(), 1);
}
