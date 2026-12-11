//! Scheduled records (docs/api.md, "Scheduled records"): a fragment's data
//! schedules, which its editors add at run time (not its `fragment.json`),
//! each appending one record to one of its own channels, as the fragment
//! itself, at each minute its cron names. A record is what everything
//! already follows: an app's channel triggers run its jobs from it, its
//! pages show it live, and a computer that follows the channel wakes for it
//! (an agent's routine is one on its agent fragment's `tasks`:
//! docs/chat-records.md). The same alarm pass fires them as the installed
//! code's cron triggers (cell/src/jobs.rs `fire_cron`), by the same rule
//! for their next minute (`Cron::next_fire`).
//!
//! Here: what a schedule may be, checked once for every way one is added
//! (`check`, `admit_channel`), and what may append at its fire (`fires`:
//! a record that relays no one); the key that makes each fire append once
//! (`fire_key`); and a schedule in words (`said`).

use std::fmt;

use fragment_proto::{canonical_json, kept_raw, limits, valid_fragment_name, valid_op_name, AddSchedule, ChannelDecl, ErrorCode, Role, ScheduleWhen};
use serde_json::Value;

use crate::cron::Cron;

/// Why a schedule is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Its cron does not parse: the parser's why.
    Cron(String),
    /// It fires closer than `RECORD_SCHEDULE_EVERY_MIN_MINUTES`: its
    /// closest, in minutes.
    TooOften(i64),
    /// Its record's bytes, as JSON, past `RECORD_SCHEDULE_BODY_MAX_BYTES`.
    RecordTooLarge(usize),
    /// The fragment declares no channel of that name.
    NoChannel(String),
    /// The channel takes no posts (or is the platform's own: `events`,
    /// `ops`, `inbox`), so nothing appends to it as its fragment.
    TakesNoPosts(String),
    /// Only its members of one kind post there (`from`), and the fragment
    /// is no member: its record would be a forgery of theirs.
    FromMembers(String),
    /// The one adding it may not post there: the channel's post role.
    BelowPostRole { channel: String, post: Role },
    /// Its record says it relays someone (`relayed`, `door::relays`): a
    /// scheduled record is the fragment's own, and only a door its agent's
    /// owner opened carries their words (docs/chat-records.md).
    Relays,
    /// Its record answers a question (`answers`, `permit::answers`): a
    /// scheduled record is the fragment's own, and only whom a question
    /// asks answers it, in their own post.
    Answers,
    /// Whose ask it is (FIN-720) is no longer in the fragment: as if they
    /// asked now, they could not post there.
    AskerGone,
    /// Its pre-fire `when` guard is invalid (bad fragment name, op name, field
    /// path, or non-object input).
    When(String),
    /// Its pre-fire `when.input` exceeds `SCHEDULE_WHEN_INPUT_MAX_BYTES`.
    WhenInputTooLarge(usize),
    /// Its record, as kept, is JSON serde_json will not keep as raw JSON
    /// (`fragment_proto::kept_raw`): its fire's append would refuse it.
    Unkept(String),
}

impl Refusal {
    /// What the platform answers it with.
    pub fn code(&self) -> ErrorCode {
        match self {
            Refusal::RecordTooLarge(_) | Refusal::WhenInputTooLarge(_) => ErrorCode::TooLarge,
            Refusal::BelowPostRole { .. } | Refusal::Relays | Refusal::Answers | Refusal::AskerGone => ErrorCode::Forbidden,
            Refusal::Cron(_) | Refusal::TooOften(_) | Refusal::NoChannel(_) | Refusal::TakesNoPosts(_) | Refusal::FromMembers(_) | Refusal::When(_) | Refusal::Unkept(_) => ErrorCode::InvalidRequest,
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Cron(why) => write!(f, "a schedule's cron is five fields in UTC (minute hour day month weekday; weekdays by name: `mon-fri`): {why}"),
            Refusal::TooOften(closest) => write!(
                f,
                "this schedule fires {closest} minute{} apart at its closest; a scheduled record fires at most every {} minutes (an app's cron trigger runs more often)",
                if *closest == 1 { "" } else { "s" },
                limits::RECORD_SCHEDULE_EVERY_MIN_MINUTES
            ),
            Refusal::RecordTooLarge(bytes) => write!(f, "a scheduled record is {bytes} bytes as JSON; at most {}", limits::RECORD_SCHEDULE_BODY_MAX_BYTES),
            Refusal::NoChannel(c) => write!(f, "this fragment declares no channel {c:?}"),
            Refusal::TakesNoPosts(c) => write!(f, "channel {c} takes no posts, so nothing is appended to it on a schedule"),
            Refusal::FromMembers(c) => write!(f, "only its members of one kind post on channel {c}, and a scheduled record is the fragment's own"),
            Refusal::BelowPostRole { channel, post } => write!(f, "posting on channel {channel} needs the {} role, so scheduling a record there does too", post.as_str()),
            Refusal::Relays => write!(f, "a scheduled record is the fragment's own, and relays no one (`relayed`): an agent's owner's words come only through a door its owner opened"),
            Refusal::Answers => write!(f, "a scheduled record is the fragment's own, and answers no question (`answers`): only whom a question asks answers it, in their own post"),
            Refusal::AskerGone => write!(f, "whoever asked for this schedule is no longer in this fragment, so it fires no more for them"),
            Refusal::When(why) => write!(f, "a schedule's `when` guard is invalid: {why}"),
            Refusal::WhenInputTooLarge(bytes) => write!(f, "a schedule's `when.input` is {bytes} bytes as JSON; at most {}", limits::SCHEDULE_WHEN_INPUT_MAX_BYTES),
            Refusal::Unkept(why) => write!(f, "a scheduled record: {why}"),
        }
    }
}

/// A schedule to add, as it is kept: its cron's fields one space apart, its
/// record as canonical JSON, and its optional `when` guard as canonical JSON,
/// so the same one added again is found.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub cron: Cron,
    pub expr: String,
    pub channel: String,
    pub body: String,
    pub when: Option<ScheduleWhen>,
    pub when_json: Option<String>,
}

/// Validates a dotted JSON field path for `ScheduleWhen.field`: 1..=`SCHEDULE_WHEN_FIELD_SEGMENTS_MAX`
/// safe identifier segments, at most `SCHEDULE_WHEN_FIELD_MAX_BYTES` bytes.
pub fn valid_when_field(field: &str) -> bool {
    if field.is_empty() || field.len() > limits::SCHEDULE_WHEN_FIELD_MAX_BYTES {
        return false;
    }
    let segs: Vec<&str> = field.split('.').collect();
    if segs.is_empty() || segs.len() > limits::SCHEDULE_WHEN_FIELD_SEGMENTS_MAX {
        return false;
    }
    segs.iter().all(|s| {
        let mut bytes = s.bytes();
        let Some(first) = bytes.next() else { return false };
        (first.is_ascii_alphabetic() || first == b'_') && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}

/// Evaluates whether a query's JSON result satisfies `when.field`:
/// resolves the dotted object path and returns true for boolean `true`,
/// finite numbers `> 0`, or non-empty strings/arrays/objects.
pub fn when_matches(result: &Value, field: &str) -> bool {
    let mut cur = result;
    for seg in field.split('.') {
        match cur {
            Value::Object(map) => match map.get(seg) {
                Some(v) => cur = v,
                None => return false,
            },
            _ => return false,
        }
    }
    match cur {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x.is_finite() && x > 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn check_when(when: &ScheduleWhen) -> Result<(ScheduleWhen, String), Refusal> {
    if let Some(ref f) = when.fragment {
        if !valid_fragment_name(f) {
            return Err(Refusal::When(format!("fragment {f:?} must be a full fragment name (<label>--<suffix>)")));
        }
    }
    if !valid_op_name(&when.op) {
        return Err(Refusal::When(format!("op {:?} must be a valid operation name", when.op)));
    }
    if !valid_when_field(&when.field) {
        return Err(Refusal::When(format!("field {:?} must be 1 to {} dot-separated identifier segments", when.field, limits::SCHEDULE_WHEN_FIELD_SEGMENTS_MAX)));
    }
    let normalized_input = match &when.input {
        None => None,
        Some(v) => {
            if !v.is_object() {
                return Err(Refusal::When("input must be a JSON object".into()));
            }
            let encoded = canonical_json(v);
            if encoded.len() > limits::SCHEDULE_WHEN_INPUT_MAX_BYTES {
                return Err(Refusal::WhenInputTooLarge(encoded.len()));
            }
            if v.as_object().is_some_and(|m| m.is_empty()) {
                None
            } else {
                Some(v.clone())
            }
        }
    };
    let normalized = ScheduleWhen {
        fragment: when.fragment.clone(),
        op: when.op.clone(),
        input: normalized_input,
        field: when.field.clone(),
    };
    let json = canonical_json(&serde_json::to_value(&normalized).expect("ScheduleWhen serializes"));
    Ok((normalized, json))
}

/// `add`, checked: its cron parses and fires at most every
/// `RECORD_SCHEDULE_EVERY_MIN_MINUTES`, its record is within
/// `RECORD_SCHEDULE_BODY_MAX_BYTES` and relays no one (`fires`): the fire
/// appends it as the fragment's own key, no member's, which a computer's
/// bridge would take as its agent's owner's words. Its channel is its
/// fragment's to admit (`admit_channel`).
pub fn check(add: &AddSchedule) -> Result<Checked, Refusal> {
    let expr = add.cron.split_whitespace().collect::<Vec<_>>().join(" ");
    let cron = Cron::parse(&expr).map_err(Refusal::Cron)?;
    let closest = cron.closest_minutes();
    if closest < limits::RECORD_SCHEDULE_EVERY_MIN_MINUTES {
        return Err(Refusal::TooOften(closest));
    }
    let body = canonical_json(&add.record);
    if body.len() > limits::RECORD_SCHEDULE_BODY_MAX_BYTES {
        return Err(Refusal::RecordTooLarge(body.len()));
    }
    kept_raw(&body).map_err(Refusal::Unkept)?;
    const { assert!(limits::RECORD_SCHEDULE_BODY_MAX_BYTES < limits::RECORD_BODY_MAX_BYTES, "a scheduled record fits a channel record") };
    fires(&add.record)?;
    let (when, when_json) = match &add.when {
        Some(w) => {
            let (w, j) = check_when(w)?;
            (Some(w), Some(j))
        }
        None => (None, None),
    };
    Ok(Checked { cron, expr, channel: add.channel.clone(), body, when, when_json })
}

/// Whether a kept schedule's record may append at its fire: one that
/// relays someone does not (`Refusal::Relays`). `check` refuses such a
/// record at its add; a release before that kept some, and stored rows stay
/// readable (docs/MODEL.md), so its fire is refused too.
pub fn fires(record: &Value) -> Result<(), Refusal> {
    if crate::door::relays(record) {
        return Err(Refusal::Relays);
    }
    if crate::permit::answers(record).is_some() {
        return Err(Refusal::Answers);
    }
    Ok(())
}

/// Whether a record may be scheduled on `channel` (its fragment's
/// declaration, `None` when it declares none; `builtin`, one of the
/// platform's own) by someone holding `role`: a channel that takes posts,
/// from whoever holds its post role (not only its members of one kind),
/// that role theirs. The fire appends as the fragment, so no schedule
/// writes where its maker could not post.
pub fn admit_channel(channel: &str, decl: Option<&ChannelDecl>, builtin: bool, role: Role) -> Result<(), Refusal> {
    if builtin {
        return Err(Refusal::TakesNoPosts(channel.to_string()));
    }
    let decl = decl.ok_or_else(|| Refusal::NoChannel(channel.to_string()))?;
    let post = decl.post.ok_or_else(|| Refusal::TakesNoPosts(channel.to_string()))?;
    if decl.from.is_some() {
        return Err(Refusal::FromMembers(channel.to_string()));
    }
    if role < post {
        return Err(Refusal::BelowPostRole { channel: channel.to_string(), post });
    }
    Ok(())
}

/// Whether someone holding `role` sees a schedule on a channel whose read
/// role is `read` (`None`: the fragment declares it no longer). A schedule
/// carries the body each fire appends, so it is shown as that record is:
/// to a role that may read its channel (cell/src/channels.rs
/// `channel_read_role`, the one read check). One on a channel no longer
/// declared has no reader but its owner, who may still see and remove it.
pub fn shown(role: Role, read: Option<Role>) -> bool {
    role >= read.unwrap_or(Role::Owner)
}

/// Which kept schedule an add is the same as, its replay (FIN-720): the
/// same cron, channel, record, `when` guard, and bound target life (`when_life`),
/// asked by the same one. Including `when_life` guarantees that recreating a
/// target fragment under the same name creates a fresh schedule bound to the
/// new incarnation rather than replaying a permanently refused old-life row.
/// `record_schedules`' WHERE clause; binds cron, channel, record, when_spec
/// (empty string for none), when_life (empty string for none), asker, maker.
pub const SAME_SCHEDULE: &str = "cron = ? AND channel = ? AND body = ? AND COALESCE(when_spec, '') = ? AND COALESCE(when_life, '') = ? AND (asker = ? OR (asker IS NULL AND created_by = ?))";

/// The key a fire appends under: the schedule and the minute it was due,
/// so an alarm that fires it again (a retry, a pass cut short) appends
/// nothing twice (docs/cloudflare-v1.md, lesson 2).
pub fn fire_key(id: i64, due: i64) -> String {
    assert!(id > 0 && due > 0, "a fire names its schedule and its minute");
    format!("schedule:{id}:{due}")
}

/// The schedule id and due minute encoded by `fire_key`, or `None` for any
/// other record key (`post:…`, `<ledger>#<run>`, or a manual fire). Used when
/// exposing the scheduled due minute on authorized channel reads (FIN-1099).
pub fn fired_from(op: &str) -> Option<(i64, i64)> {
    let rest = op.strip_prefix("schedule:")?;
    let (id, due) = rest.split_once(':')?;
    if due.contains(':') {
        return None;
    }
    let id: i64 = id.parse().ok().filter(|&n| n > 0)?;
    let due: i64 = due.parse().ok().filter(|&n| n > 0)?;
    Some((id, due))
}

/// The key a manual fire (`POST /api/f/{name}/schedules/{id}/fire`) appends
/// under: unique per trigger so it never collides with a scheduled tick's key.
pub fn manual_fire_key(id: i64, now_ms: i64, nonce: u64) -> String {
    assert!(id > 0 && now_ms >= 0, "a manual fire names its schedule and time");
    format!("schedule:{id}:manual:{now_ms}:{nonce:08x}")
}

/// The schedule id that a fire key names, a tick's (`schedule:<id>:<due>`,
/// `fire_key`) or a manual fire's (`manual_fire_key`), or `None` for any
/// other record key.
pub fn id_of_fire_key(key: &str) -> Option<i64> {
    let rest = key.strip_prefix("schedule:")?;
    let (id, due) = rest.split_once(':')?;
    let id = id.parse::<i64>().ok().filter(|n| *n > 0)?;
    match due.strip_prefix("manual:") {
        Some(manual) => {
            let (at, nonce) = manual.split_once(':')?;
            at.parse::<i64>().ok().filter(|n| *n >= 0)?;
            (!nonce.is_empty() && nonce.len() <= 16 && nonce.bytes().all(|b| b.is_ascii_hexdigit())).then_some(())?;
        }
        None => {
            due.parse::<i64>().ok().filter(|n| *n > 0)?;
        }
    }
    Some(id)
}

const DAY_NAMES: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const DAY_SHORT: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
pub(crate) const MONTH_NAMES: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const MONTH_SHORT: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

/// A field that is one number within `lo..=hi`.
fn number(field: &str, lo: u32, hi: u32) -> Option<u32> {
    field.bytes().all(|b| b.is_ascii_digit()).then(|| field.parse().ok()).flatten().filter(|n| (lo..=hi).contains(n))
}

/// A weekday as the parser takes it (1 = Sunday … 7 = Saturday, or a name).
fn day(token: &str) -> Option<&'static str> {
    let i = match number(token, 1, 7) {
        Some(n) => n as usize - 1,
        None => DAY_SHORT.iter().position(|d| d.eq_ignore_ascii_case(token))?,
    };
    Some(DAY_NAMES[i])
}

fn month(token: &str) -> Option<&'static str> {
    let i = match number(token, 1, 12) {
        Some(n) => n as usize - 1,
        None => MONTH_SHORT.iter().position(|m| m.eq_ignore_ascii_case(token))?,
    };
    Some(MONTH_NAMES[i])
}

/// `a, b and c`.
fn listed(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// A weekday field in words (`mon-fri`: "Monday to Friday"), or none for
/// one with a step.
fn days(field: &str) -> Option<String> {
    let mut parts = vec![];
    for part in field.split(',') {
        parts.push(match part.split_once('-') {
            Some((a, b)) => format!("{} to {}", day(a)?, day(b)?),
            None => day(part)?.to_string(),
        });
    }
    Some(listed(&parts))
}

/// A schedule in words, as a fragment's page and the CLI list it: the
/// common shapes said plainly (every N minutes, every hour, every day,
/// some weekdays, a day of the month, a day of the year), any other as the
/// cron itself. Every time is UTC, and says so.
pub fn said(expr: &str) -> String {
    let fields: Vec<&str> = expr.split_whitespace().collect();
    let [minute, hour, dom, month_field, dow] = fields[..] else { return format!("at the times `{expr}` names (UTC)") };
    let at = |h: u32, m: u32| format!("{h:02}:{m:02} UTC");
    let shown = match (number(minute, 0, 59), number(hour, 0, 23), dom, month_field, dow) {
        (None, None, "*", "*", "*") if hour == "*" => match minute.strip_prefix("*/").and_then(|n| number(n, 1, 59)) {
            Some(n) if 60 % n == 0 => Some(format!("every {n} minutes")),
            _ => None,
        },
        (Some(m), None, "*", "*", "*") if hour == "*" => Some(format!("every hour at :{m:02}")),
        (Some(m), None, "*", "*", "*") => match hour.strip_prefix("*/").and_then(|n| number(n, 1, 23)) {
            Some(n) if 24 % n == 0 => Some(format!("every {n} hours at :{m:02} (from midnight UTC)")),
            _ => None,
        },
        (Some(m), Some(h), "*", "*", "*") => Some(format!("every day at {}", at(h, m))),
        (Some(m), Some(h), "*", "*", d) => days(d).map(|d| format!("every {d} at {}", at(h, m))),
        (Some(m), Some(h), d, "*", "*") => number(d, 1, 31).map(|d| format!("on day {d} of every month at {}", at(h, m))),
        (Some(m), Some(h), d, mo, "*") => match (number(d, 1, 31), month(mo)) {
            (Some(d), Some(mo)) => Some(format!("every year on {mo} {d} at {}", at(h, m))),
            _ => None,
        },
        _ => None,
    };
    shown.unwrap_or_else(|| format!("at the times `{expr}` names (UTC)"))
}

#[cfg(test)]
mod tests {
    use fragment_proto::IdentityKind;
    use serde_json::json;

    use super::*;

    const MINUTE: i64 = 60_000;
    // 2026-09-23 12:34:56 UTC
    const NOW: i64 = 1_790_166_896_000;

    fn add(cron: &str, record: serde_json::Value) -> AddSchedule {
        AddSchedule { cron: cron.into(), channel: "tasks".into(), record, when: None }
    }

    fn channel(post: Option<Role>, from: Option<IdentityKind>) -> ChannelDecl {
        ChannelDecl { read: Role::Viewer, post, signed_in: false, from, listed: None, newest: vec![] }
    }

    /// A record serde_json will not keep as raw JSON, kept as canonical
    /// JSON (an object whose least key is `fragment_proto::RESERVED_KEY`),
    /// is refused at its add, 400; with a key before it, it is kept.
    #[test]
    fn a_record_serde_json_will_not_keep_is_refused() {
        let named = |before: &str| -> serde_json::Value { serde_json::from_str(&format!(r#"{{"{before}":1,"{}":2}}"#, fragment_proto::RESERVED_KEY)).unwrap() };
        let refused = check(&add("0 * * * *", named("b"))).unwrap_err();
        assert!(matches!(refused, Refusal::Unkept(_)) && refused.code() == ErrorCode::InvalidRequest, "{refused}");
        assert!(refused.to_string().contains(fragment_proto::RESERVED_KEY), "{refused}");
        assert!(check(&add("0 * * * *", named("!"))).is_ok());
    }

    /// Valid: an hourly, a weekday and a quarter-hourly schedule, kept with
    /// its cron's fields one space apart and its record as canonical JSON
    /// (its keys in order: the same record however it was written); the
    /// bounds' own values pass.
    #[test]
    fn valid() {
        let c = check(&add(" 0  *  * * * ", json!({ "text": "check the shelf", "kind": "routine" }))).unwrap();
        assert_eq!((c.expr.as_str(), c.channel.as_str(), c.body.as_str()), ("0 * * * *", "tasks", r#"{"kind":"routine","text":"check the shelf"}"#));
        assert!(check(&add("30 9 * * mon-fri", json!({ "kind": "tick" }))).is_ok());
        assert!(check(&add("*/15 * * * *", json!("ping"))).is_ok(), "every 15 minutes is the bound's own; any JSON is a record");
        let pad = limits::RECORD_SCHEDULE_BODY_MAX_BYTES - r#"{"t":""}"#.len();
        assert!(check(&add("0 * * * *", json!({ "t": "w".repeat(pad) }))).is_ok(), "the record's bound is its own");
        let editor = channel(Some(Role::Editor), None);
        assert_eq!(admit_channel("tasks", Some(&editor), false, Role::Editor), Ok(()));
        assert_eq!(admit_channel("tasks", Some(&editor), false, Role::Owner), Ok(()));
    }

    /// Invalid: each bound refused, with its typed refusal and the code the
    /// platform answers it with.
    #[test]
    fn invalid() {
        let refused = |a: AddSchedule| check(&a).unwrap_err();
        assert!(matches!(refused(add("0 * * *", json!({}))), Refusal::Cron(_)));
        assert!(matches!(refused(add("0 9 * * 0", json!({}))), Refusal::Cron(_)), "weekday 0 is the parser's refusal");
        assert_eq!(refused(add("*/5 * * * *", json!({}))), Refusal::TooOften(5));
        assert_eq!(refused(add("* * * * *", json!({}))), Refusal::TooOften(1));
        assert_eq!(refused(add("0,10 * * * *", json!({}))), Refusal::TooOften(10));
        assert_eq!(refused(add("*/25 * * * *", json!({}))), Refusal::TooOften(10), "across the hour");
        let pad = limits::RECORD_SCHEDULE_BODY_MAX_BYTES - r#"{"t":""}"#.len() + 1;
        assert_eq!(refused(add("0 * * * *", json!({ "t": "w".repeat(pad) }))), Refusal::RecordTooLarge(limits::RECORD_SCHEDULE_BODY_MAX_BYTES + 1));
        let editor = channel(Some(Role::Editor), None);
        assert_eq!(admit_channel("events", None, true, Role::Owner), Err(Refusal::TakesNoPosts("events".into())));
        assert_eq!(admit_channel("nope", None, false, Role::Owner), Err(Refusal::NoChannel("nope".into())));
        assert_eq!(admit_channel("log", Some(&channel(None, None)), false, Role::Owner), Err(Refusal::TakesNoPosts("log".into())));
        assert_eq!(admit_channel("work", Some(&channel(Some(Role::Editor), Some(IdentityKind::Agent))), false, Role::Owner), Err(Refusal::FromMembers("work".into())));
        assert_eq!(admit_channel("tasks", Some(&editor), false, Role::Viewer), Err(Refusal::BelowPostRole { channel: "tasks".into(), post: Role::Editor }));
        assert_eq!(Refusal::RecordTooLarge(5000).code(), ErrorCode::TooLarge);
        assert_eq!(Refusal::BelowPostRole { channel: "tasks".into(), post: Role::Editor }.code(), ErrorCode::Forbidden);
        for r in [Refusal::Cron("x".into()), Refusal::TooOften(5), Refusal::NoChannel("x".into()), Refusal::TakesNoPosts("x".into()), Refusal::FromMembers("x".into())] {
            assert_eq!(r.code(), ErrorCode::InvalidRequest, "{r}");
        }
        assert!(Refusal::TooOften(5).to_string().contains("fires 5 minutes apart at its closest; a scheduled record fires at most every 15 minutes"));
    }

    /// Invalid: a scheduled record relays no one. `relayed` at all (as
    /// `door::relays` reads it: well-formed, malformed or null, at the top
    /// level only) is refused at its add, 403 as a post's would be, and a
    /// stored one (kept before this refusal) is refused at its fire; a record
    /// that only mentions it deeper, an ordinary one and an agent's routine
    /// pass both.
    #[test]
    fn a_scheduled_record_relays_no_one() {
        let door = json!({ "via": "simplex", "for": "npub1owner", "agent": "maple" });
        let relaying = [
            json!({ "text": "hi", "to": ["npub1agent"], "relayed": door }),
            json!({ "text": "hi", "relayed": { "via": "simplex", "for": "npub1owner", "agent": "maple", "at": 1, "sig": "ab".repeat(64) } }),
            json!({ "text": "hi", "relayed": "the owner" }),
            json!({ "text": "hi", "relayed": null }),
            json!({ "relayed": {} }),
        ];
        for record in &relaying {
            assert!(crate::door::relays(record), "{record}");
            assert_eq!(check(&add("0 * * * *", record.clone())), Err(Refusal::Relays), "{record}");
            assert_eq!(fires(record), Err(Refusal::Relays), "stored: {record}");
        }
        assert_eq!(Refusal::Relays.code(), ErrorCode::Forbidden);
        assert!(Refusal::Relays.to_string().contains("relays no one"), "{}", Refusal::Relays);
        // nor answers a question (permit.rs `may_answer`): refused at its
        // add, and a stored one at its fire, which moves on, never failing
        // the pass; an `answers` naming no seq is its record's own field
        for record in [json!({ "kind": "prompt_response", "option": "yes", "answers": { "channel": "work", "seq": 1 } }), json!({ "answers": { "seq": "1" } })] {
            assert_eq!(check(&add("0 * * * *", record.clone())), Err(Refusal::Answers), "{record}");
            assert_eq!(fires(&record), Err(Refusal::Answers), "stored: {record}");
        }
        assert_eq!((Refusal::Answers.code(), fires(&json!({ "answers": ["a"] }))), (ErrorCode::Forbidden, Ok(())));
        let passing = [
            json!({ "kind": "routine", "text": "check the shelf", "chat": "none" }),
            json!({ "source": "schedule", "payload": "water the plants" }),
            json!({ "text": "hi", "payload": { "relayed": door } }),
            json!("relayed"),
            json!(["relayed"]),
        ];
        for record in &passing {
            assert!(!crate::door::relays(record), "{record}");
            assert!(check(&add("0 * * * *", record.clone())).is_ok(), "{record}");
            assert_eq!(fires(record), Ok(()), "{record}");
        }
    }

    /// Replay: a fire's key names its schedule and the minute it was due, so
    /// the same fire appends under the same key (and appends once), and no
    /// two fires share one.
    #[test]
    fn a_fire_appends_once() {
        let due = NOW / MINUTE * MINUTE;
        assert_eq!(fire_key(3, due), fire_key(3, due));
        assert_ne!(fire_key(3, due), fire_key(3, due + 60 * MINUTE));
        assert_ne!(fire_key(3, due), fire_key(4, due));
        assert_eq!(id_of_fire_key(&fire_key(7, due)), Some(7));
        assert_eq!(id_of_fire_key("post:abc:1"), None);
        assert_eq!(id_of_fire_key("schedule:0:1"), None);
        assert_eq!(id_of_fire_key("schedule:7:bad"), None);
    }

    /// Goal: a manual fire ("Garden now", `fragment schedule fire`) names its
    /// schedule as a tick's fire does, so its agent is told which routine
    /// it runs (`#<id>`) and can edit it in place. Invalid: a manual key
    /// whose time or nonce is not one.
    #[test]
    fn a_manual_fire_names_its_schedule() {
        assert_eq!(id_of_fire_key(&manual_fire_key(7, NOW, 0xabc)), Some(7));
        assert_eq!(id_of_fire_key(&manual_fire_key(7, 0, u64::MAX)), Some(7));
        assert_ne!(manual_fire_key(7, NOW, 1), fire_key(7, NOW / MINUTE * MINUTE));
        assert_eq!(id_of_fire_key("schedule:7:manual"), None);
        assert_eq!(id_of_fire_key("schedule:7:manual:x:00000abc"), None);
        assert_eq!(id_of_fire_key("schedule:7:manual:1:"), None);
        assert_eq!(id_of_fire_key("schedule:7:manual:1:nothex!!"), None);
        assert_eq!(id_of_fire_key("schedule:0:manual:1:00000abc"), None);
    }

    #[test]
    fn said_in_words() {
        for (expr, words) in [
            ("*/15 * * * *", "every 15 minutes"),
            ("*/30 * * * *", "every 30 minutes"),
            ("0 * * * *", "every hour at :00"),
            ("5 * * * *", "every hour at :05"),
            ("0 */6 * * *", "every 6 hours at :00 (from midnight UTC)"),
            ("0 9 * * *", "every day at 09:00 UTC"),
            ("30 9 * * mon-fri", "every Monday to Friday at 09:30 UTC"),
            ("0 18 * * 1,7", "every Sunday and Saturday at 18:00 UTC"),
            ("0 8 * * mon,wed,fri", "every Monday, Wednesday and Friday at 08:00 UTC"),
            ("0 7 1 * *", "on day 1 of every month at 07:00 UTC"),
            ("0 0 1 jan *", "every year on January 1 at 00:00 UTC"),
            ("0 0 25 12 *", "every year on December 25 at 00:00 UTC"),
            ("*/25 * * * *", "at the times `*/25 * * * *` names (UTC)"),
            ("0 9,17 * * *", "at the times `0 9,17 * * *` names (UTC)"),
            ("0 9 * * */2", "at the times `0 9 * * */2` names (UTC)"),
        ] {
            assert_eq!(said(expr), words, "{expr}");
        }
    }

    /// A schedule's record is shown as its channel's records are: to a
    /// role that may read the channel, and to no one less (a viewer sees
    /// no record of an editors' or an owner's channel). One whose channel
    /// is no longer declared, to its owner alone.
    #[test]
    fn a_schedule_shows_as_its_channel_reads() {
        let roles = [Role::Public, Role::Viewer, Role::Editor, Role::Owner];
        for read in roles {
            for role in roles {
                assert_eq!(shown(role, Some(read)), role >= read, "{role:?} on a channel {read:?} reads");
            }
        }
        assert!(!shown(Role::Viewer, Some(Role::Editor)), "a viewer sees no schedule of an editors' channel");
        assert!(!shown(Role::Editor, Some(Role::Owner)), "an editor sees no schedule of an owner's channel");
        assert!(shown(Role::Viewer, Some(Role::Viewer)), "a viewer sees one of a viewers' channel");
        assert!(shown(Role::Owner, None) && !shown(Role::Editor, None) && !shown(Role::Viewer, None), "a channel no longer declared: its owner alone");
    }

    #[test]
    fn fired_from_round_trips_fire_key_and_rejects_other_keys() {
        assert_eq!(fired_from(&fire_key(7, 1_790_000_000_000)), Some((7, 1_790_000_000_000)));
        assert_eq!(fired_from(&fire_key(1, 60_000)), Some((1, 60_000)));
        for other in ["", "post:npub1a/1", "npub1a/op#2", "schedule:0:60000", "schedule:1:0", "schedule:-1:60000", "schedule:1:60000:extra", "schedule:abc:60000", "schedule:1"] {
            assert_eq!(fired_from(other), None, "{other:?}");
        }
    }

    #[test]
    fn when_guard_validation_and_matching() {
        let valid_when = ScheduleWhen {
            fragment: Some("eng-brain--k3x9".into()),
            op: "gardener_check".into(),
            input: Some(json!({ "agent": "juniper--m4p2" })),
            field: "due".into(),
        };
        let checked = check(&AddSchedule { cron: "0 9 * * *".into(), channel: "tasks".into(), record: json!({ "kind": "routine", "text": "garden" }), when: Some(valid_when.clone()) }).unwrap();
        assert_eq!(checked.when, Some(valid_when));
        assert!(checked.when_json.as_deref().is_some_and(|j| j.contains("\"gardener_check\"")));

        // Empty input `{}` normalizes to `None` so replays match.
        let c_empty = check(&AddSchedule {
            cron: "0 9 * * *".into(),
            channel: "tasks".into(),
            record: json!({ "kind": "routine", "text": "garden" }),
            when: Some(ScheduleWhen { fragment: None, op: "pending_captures".into(), input: Some(json!({})), field: "pending".into() }),
        })
        .unwrap();
        let c_none = check(&AddSchedule {
            cron: "0 9 * * *".into(),
            channel: "tasks".into(),
            record: json!({ "kind": "routine", "text": "garden" }),
            when: Some(ScheduleWhen { fragment: None, op: "pending_captures".into(), input: None, field: "pending".into() }),
        })
        .unwrap();
        assert_eq!(c_empty.when_json, c_none.when_json);

        // Invalid guards are refused.
        for bad in [
            ScheduleWhen { fragment: Some("not-a-name".into()), op: "check".into(), input: None, field: "due".into() },
            ScheduleWhen { fragment: None, op: "BadOp".into(), input: None, field: "due".into() },
            ScheduleWhen { fragment: None, op: "check".into(), input: None, field: "".into() },
            ScheduleWhen { fragment: None, op: "check".into(), input: None, field: "a..b".into() },
            ScheduleWhen { fragment: None, op: "check".into(), input: None, field: "a.b.c.d.e.f.g.h.i".into() },
            ScheduleWhen { fragment: None, op: "check".into(), input: Some(json!([1, 2])), field: "due".into() },
        ] {
            let err = check(&AddSchedule { cron: "0 9 * * *".into(), channel: "tasks".into(), record: json!({}), when: Some(bad) }).unwrap_err();
            assert!(matches!(err, Refusal::When(_)), "expected When refusal, got {err:?}");
            assert_eq!(err.code(), ErrorCode::InvalidRequest);
        }
        let big_input = ScheduleWhen { fragment: None, op: "check".into(), input: Some(json!({ "pad": "x".repeat(limits::SCHEDULE_WHEN_INPUT_MAX_BYTES) })), field: "due".into() };
        let too_big = check(&AddSchedule { cron: "0 9 * * *".into(), channel: "tasks".into(), record: json!({}), when: Some(big_input) }).unwrap_err();
        assert!(matches!(too_big, Refusal::WhenInputTooLarge(_)));
        assert_eq!(too_big.code(), ErrorCode::TooLarge);

        // Truthiness evaluation (`when_matches`).
        assert!(when_matches(&json!({ "pending": 3 }), "pending"));
        assert!(!when_matches(&json!({ "pending": 0 }), "pending"));
        assert!(!when_matches(&json!({ "pending": -1 }), "pending"));
        assert!(when_matches(&json!({ "due": true }), "due"));
        assert!(!when_matches(&json!({ "due": false }), "due"));
        assert!(!when_matches(&json!({ "due": null }), "due"));
        assert!(!when_matches(&json!({}), "due"));
        assert!(when_matches(&json!({ "counts": { "pending": 1 } }), "counts.pending"));
        assert!(!when_matches(&json!({ "counts": { "pending": 0 } }), "counts.pending"));
        assert!(when_matches(&json!({ "items": ["a"] }), "items"));
        assert!(!when_matches(&json!({ "items": [] }), "items"));
        assert!(when_matches(&json!({ "msg": "hi" }), "msg"));
        assert!(!when_matches(&json!({ "msg": "" }), "msg"));
    }
}
