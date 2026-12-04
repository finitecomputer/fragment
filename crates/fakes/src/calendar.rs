//! Google Calendar's API (v3), for the calendar template on a dev stack
//! (https://developers.google.com/calendar/api/v3/reference), for the
//! surface the template calls, under `/calendar/v3`: a person's calendar
//! list (`GET /users/me/calendarList`), a calendar's events in a range
//! (`GET /calendars/{id}/events`, `singleEvents`, `orderBy=startTime`,
//! `maxResults`; one page, its `pageToken` ignored), and an event added
//! (`POST`), changed (`PATCH`, the fields given merged in) and deleted
//! (`DELETE`, 204). `primary` names the account's primary calendar, as
//! Google's does; a reader's calendar refuses a write (403).
//!
//! Each bearer token is an account's as the fake's `Holders` say (dev's
//! are the WorkOS fake's Pipes tokens, `workos::WorkOs::token_holders`);
//! one they don't know is refused (401), as Google refuses a token it
//! never issued or revoked. An account is seeded the first time it is
//! seen: its primary calendar (its email), a Work calendar, and a
//! read-only Holidays one, with a believable six weeks of events around
//! that moment (two weeks back, four ahead) in New York's winter offset.
//! It keeps them in memory alone: a dev stack's restart seeds them again.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Map, Value};

use crate::http::{Handler, Request, Response, Server};

/// Where the fake answers, as `https://www.googleapis.com/calendar/v3`.
pub const BASE_PATH: &str = "/calendar/v3";

/// An account a token is: its key (which keeps its calendars apart from
/// another's) and its email (its primary calendar's id, and the organizer
/// of what it adds).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub key: String,
    pub email: String,
}

/// Whose a bearer token is, asked as each request comes; none: refused.
pub type Holders = Arc<Lookup>;
pub type Lookup = dyn Fn(&str) -> Option<Account> + Send + Sync;

/// The seeded accounts' zone, at a fixed offset: New York's in winter (the
/// fake knows no daylight saving), as a US person's calendar reads.
const ZONE: &str = "America/New_York";
const OFFSET: &str = "-05:00";
const OFFSET_MS: i64 = -5 * 3_600_000;
const DAY_MS: i64 = 86_400_000;
/// The days seeded around the moment an account is first seen.
const SEEDED_DAYS: std::ops::RangeInclusive<i64> = -14..=28;
/// Google's default page of events, and its most.
const EVENTS_PAGE: usize = 250;
const EVENTS_PAGE_MAX: usize = 2_500;
/// The fixed-date holidays the Holidays calendar holds: (month, day, name).
const HOLIDAYS: [(u32, u32, &str); 8] = [
    (1, 1, "New Year's Day"),
    (2, 14, "Valentine's Day"),
    (7, 4, "Independence Day"),
    (10, 31, "Halloween"),
    (11, 11, "Veterans Day"),
    (12, 24, "Christmas Eve"),
    (12, 25, "Christmas Day"),
    (12, 31, "New Year's Eve"),
];
const HOLIDAYS_ID: &str = "en.usa#holiday@group.v.calendar.google.com";

struct Cal {
    id: String,
    summary: String,
    color: &'static str,
    primary: bool,
    /// `owner`, or `reader`: one that refuses writes.
    role: &'static str,
    events: Vec<Value>,
}

impl Cal {
    fn entry(&self) -> Value {
        let mut e = json!({
            "kind": "calendar#calendarListEntry", "id": self.id, "summary": self.summary, "timeZone": ZONE,
            "backgroundColor": self.color, "foregroundColor": "#000000", "selected": true, "accessRole": self.role,
        });
        if self.primary {
            e["primary"] = json!(true);
        }
        e
    }
}

/// An account's calendars, primary first.
struct Book {
    email: String,
    calendars: Vec<Cal>,
}

#[derive(Default)]
struct World {
    books: BTreeMap<String, Book>,
    /// For the ids of events added.
    counter: u64,
    /// Each request: (method, its path and query as they arrived).
    hits: Vec<(String, String)>,
}

pub struct Calendar {
    pub url: String,
    world: Arc<Mutex<World>>,
    _server: Server,
}

impl Calendar {
    /// On `port` (0: any), each token's account as `holders` says.
    pub fn start(port: u16, holders: Holders) -> std::io::Result<Calendar> {
        let world: Arc<Mutex<World>> = Arc::default();
        let w = Arc::clone(&world);
        let handler: Handler = Arc::new(move |req: &Request| w.lock().expect("calendar").handle(req, &*holders, crate::codestorage::now_ms()));
        let server = Server::start(port, handler)?;
        Ok(Calendar { url: server.url.clone(), world, _server: server })
    }

    /// Its API's base, as a client names Google's.
    pub fn base(&self) -> String {
        format!("{}{BASE_PATH}", self.url)
    }

    /// Each request, oldest first: (method, path and query).
    pub fn hits(&self) -> Vec<(String, String)> {
        self.world.lock().expect("calendar").hits.clone()
    }
}

/// An error as Google's APIs answer one.
fn error(code: u16, status: &str, message: &str) -> Response {
    Response::json(code, &json!({ "error": { "code": code, "message": message, "status": status } }))
}

fn not_found() -> Response {
    error(404, "NOT_FOUND", "Not Found")
}

fn invalid(message: &str) -> Response {
    error(400, "INVALID_ARGUMENT", message)
}

/// When an event's time (`{dateTime}` or `{date}`) is, as text that sorts
/// as time does (`session::normal_iso`'s, in UTC): a date is its day's
/// start in UTC, the fake knowing no calendar's own zone. None: no time.
fn instant(t: &Value) -> Option<String> {
    if let Some(dt) = t["dateTime"].as_str() {
        return fragment_core::session::normal_iso(dt);
    }
    let d = t["date"].as_str().filter(|d| d.len() == 10)?;
    fragment_core::session::normal_iso(&format!("{d}T00:00:00Z"))
}

/// An event's (start, end), or why it has none Google would keep.
fn span(e: &Value) -> Result<(String, String), &'static str> {
    let (start, end) = (&e["start"], &e["end"]);
    if start.is_null() {
        return Err("Missing start time.");
    }
    if end.is_null() {
        return Err("Missing end time.");
    }
    if start["date"].is_string() != end["date"].is_string() {
        return Err("Start and end times must either both be date or both be dateTime.");
    }
    let (Some(s), Some(t)) = (instant(start), instant(end)) else { return Err("Invalid start or end time.") };
    if t <= s {
        return Err("The specified time range is empty.");
    }
    Ok((s, t))
}

/// Attendees as Google keeps them: each `{email}` given, its answer
/// (`responseStatus`) as it was (`before`), else `needsAction`; the
/// account itself marked `self`. Or why one is refused.
fn attendees(given: &Value, before: &Value, me: &str) -> Result<Value, &'static str> {
    let Some(list) = given.as_array() else { return Err("Invalid attendees.") };
    let mut out = Vec::with_capacity(list.len());
    for a in list {
        let email = a["email"].as_str().filter(|e| e.contains('@') && !e.contains(char::is_whitespace)).ok_or("Invalid attendee email.")?;
        let was = before.as_array().and_then(|b| b.iter().find(|x| x["email"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(email))));
        let mut kept = json!({ "email": email, "responseStatus": was.and_then(|w| w["responseStatus"].as_str()).unwrap_or("needsAction") });
        if email.eq_ignore_ascii_case(me) {
            kept["self"] = json!(true);
        }
        out.push(kept);
    }
    Ok(Value::Array(out))
}

/// The fields an event's write may set; the rest (its id, organizer,
/// status, times kept) are the fake's.
const WRITABLE: [&str; 6] = ["summary", "description", "location", "start", "end", "attendees"];

impl World {
    fn handle(&mut self, req: &Request, holders: &Lookup, now: i64) -> Response {
        self.hits.push((req.method.clone(), req.target.clone()));
        let Some(rest) = req.path.strip_prefix(BASE_PATH) else { return not_found() };
        let token = req.header("authorization").and_then(|h| h.strip_prefix("Bearer ")).map(str::trim).filter(|t| !t.is_empty());
        let Some(account) = token.and_then(holders) else {
            return error(401, "UNAUTHENTICATED", "Request had invalid authentication credentials.");
        };
        let book = self.books.entry(account.key.clone()).or_insert_with(|| seed(&account.email, now));
        let parts: Vec<&str> = rest.trim_start_matches('/').split('/').collect();
        match (req.method.as_str(), parts.as_slice()) {
            ("GET", ["users", "me", "calendarList"]) => {
                let items: Vec<Value> = book.calendars.iter().map(Cal::entry).collect();
                Response::json(200, &json!({ "kind": "calendar#calendarList", "items": items }))
            }
            (method, ["calendars", id, "events", event @ ..]) if event.len() <= 1 => {
                let me = book.email.clone();
                let Some(cal) = book.calendars.iter_mut().find(|c| c.id == *id || (*id == "primary" && c.primary)) else { return not_found() };
                match (method, event) {
                    ("GET", []) => list(cal, req),
                    ("POST" | "PATCH" | "DELETE", _) if cal.role == "reader" => error(403, "PERMISSION_DENIED", "You need to have writer access to this calendar."),
                    ("POST", []) => {
                        self.counter += 1;
                        let id = format!("ev{:06}", self.counter);
                        add(cal, &me, id, req, now)
                    }
                    ("PATCH", [event]) => change(cal, &me, event, req, now),
                    ("DELETE", [event]) => match cal.events.iter().position(|e| e["id"] == *event) {
                        Some(at) => {
                            cal.events.remove(at);
                            Response::bytes(204, "text/plain", vec![])
                        }
                        None => not_found(),
                    },
                    _ => not_found(),
                }
            }
            _ => not_found(),
        }
    }
}

/// A calendar's events overlapping `timeMin`..`timeMax` (either absent:
/// unbounded), by start, at most `maxResults`.
fn list(cal: &Cal, req: &Request) -> Response {
    let bound = |k: &str| match req.query.get(k) {
        None => Ok(None),
        Some(t) => fragment_core::session::normal_iso(t).map(Some).ok_or(()),
    };
    let (Ok(from), Ok(to)) = (bound("timeMin"), bound("timeMax")) else { return invalid("Bad Request") };
    if req.query.get("orderBy").is_some_and(|o| o == "startTime") && req.query.get("singleEvents").is_none_or(|s| s != "true") {
        return invalid("The requested ordering is not available for the particular query.");
    }
    let max = match req.query.get("maxResults").map(|m| m.parse::<usize>()) {
        None => EVENTS_PAGE,
        Some(Ok(n)) if n > 0 => n.min(EVENTS_PAGE_MAX),
        Some(_) => return invalid("Invalid value for: maxResults"),
    };
    let mut items: Vec<(String, &Value)> = cal
        .events
        .iter()
        .filter_map(|e| span(e).ok().map(|(s, t)| (s, t, e)))
        .filter(|(s, t, _)| to.as_ref().is_none_or(|to| s < to) && from.as_ref().is_none_or(|from| t > from))
        .map(|(s, _, e)| (s, e))
        .collect();
    items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1["id"].as_str().cmp(&b.1["id"].as_str())));
    let items: Vec<&Value> = items.into_iter().take(max).map(|(_, e)| e).collect();
    Response::json(200, &json!({ "kind": "calendar#events", "summary": cal.summary, "timeZone": ZONE, "accessRole": cal.role, "items": items }))
}

fn add(cal: &mut Cal, me: &str, id: String, req: &Request, now: i64) -> Response {
    let Ok(Value::Object(body)) = serde_json::from_slice::<Value>(&req.body) else { return invalid("Bad Request") };
    let stamp = fragment_core::export::rfc3339(now);
    let mut event = json!({ "kind": "calendar#event", "id": id, "status": "confirmed", "created": stamp, "updated": stamp, "organizer": { "email": me, "self": true }, "creator": { "email": me, "self": true } });
    if let Err(why) = merge(&mut event, &body, me) {
        return invalid(why);
    }
    if let Err(why) = span(&event) {
        return invalid(why);
    }
    cal.events.push(event.clone());
    Response::json(200, &event)
}

fn change(cal: &mut Cal, me: &str, id: &str, req: &Request, now: i64) -> Response {
    let Ok(Value::Object(body)) = serde_json::from_slice::<Value>(&req.body) else { return invalid("Bad Request") };
    let Some(held) = cal.events.iter_mut().find(|e| e["id"] == id) else { return not_found() };
    let mut event = held.clone();
    if let Err(why) = merge(&mut event, &body, me) {
        return invalid(why);
    }
    if let Err(why) = span(&event) {
        return invalid(why);
    }
    event["updated"] = json!(fragment_core::export::rfc3339(now));
    *held = event.clone();
    Response::json(200, &event)
}

/// A write's fields into `event`, as Google's patch merges them: each
/// given replaces what was (null clears it); attendees keep their answers.
fn merge(event: &mut Value, body: &Map<String, Value>, me: &str) -> Result<(), &'static str> {
    for k in WRITABLE {
        let Some(v) = body.get(k) else { continue };
        let fields = event.as_object_mut().expect("an event");
        match (k, v) {
            (_, Value::Null) => {
                fields.remove(k);
            }
            ("attendees", given) => {
                let kept = attendees(given, &fields.get("attendees").cloned().unwrap_or(Value::Null), me)?;
                fields.insert(k.into(), kept);
            }
            ("start" | "end", Value::Object(_)) => {
                fields.insert(k.into(), v.clone());
            }
            ("summary" | "description" | "location", Value::String(_)) => {
                fields.insert(k.into(), v.clone());
            }
            _ => return Err("Invalid value."),
        }
    }
    Ok(())
}

// ---- an account's seed ----

/// A day's date (`YYYY-MM-DD`), its days since 1970.
fn date(day: i64) -> String {
    let (y, m, d) = fragment_core::cron::civil(day);
    format!("{y:04}-{m:02}-{d:02}")
}

/// `h`:`m` on `day` (New York's days since 1970), as Google answers a
/// time: in its calendar's offset.
fn local(day: i64, h: i64, m: i64) -> String {
    let at = fragment_core::export::rfc3339(day * DAY_MS + (h * 60 + m) * 60_000);
    format!("{}{OFFSET}", at.trim_end_matches('Z'))
}

/// Who a seeded event invites: (email, their answer).
type People<'a> = &'a [(&'a str, &'a str)];

/// An account's calendars and events, first seen at `now`.
fn seed(email: &str, now: i64) -> Book {
    let today = (now + OFFSET_MS).div_euclid(DAY_MS);
    let (primary, work, holidays) = (0, 1, 2);
    let mut calendars = vec![
        Cal { id: email.into(), summary: email.into(), color: "#3b6fd8", primary: true, role: "owner", events: vec![] },
        Cal { id: "work@group.calendar.google.com".into(), summary: "Work".into(), color: "#2f9e6e", primary: false, role: "owner", events: vec![] },
        Cal { id: HOLIDAYS_ID.into(), summary: "Holidays in United States".into(), color: "#d9822b", primary: false, role: "reader", events: vec![] },
    ];
    let mut n = 0;
    let mut next = || {
        n += 1;
        format!("seed{n:04}")
    };
    let stamp = fragment_core::export::rfc3339(now);
    let base = |id: String, summary: &str, organizer: &str, location: Option<&str>| {
        let mut e = json!({ "kind": "calendar#event", "id": id, "status": "confirmed", "summary": summary, "created": stamp, "updated": stamp, "organizer": { "email": organizer } });
        if organizer == email {
            e["organizer"]["self"] = json!(true);
        }
        if let Some(l) = location {
            e["location"] = json!(l);
        }
        e
    };
    let mut timed = |cal: usize, day: i64, (h, m): (i64, i64), minutes: i64, summary: &str, location: Option<&str>, organizer: Option<&str>, people: People| {
        let mut e = base(next(), summary, organizer.unwrap_or(email), location);
        let end = h * 60 + m + minutes;
        e["start"] = json!({ "dateTime": local(day, h, m), "timeZone": ZONE });
        e["end"] = json!({ "dateTime": local(day, end / 60, end % 60), "timeZone": ZONE });
        if !people.is_empty() {
            let list: Vec<Value> = people
                .iter()
                .map(|(who, said)| {
                    let who: &str = if *who == "me" { email } else { who };
                    let mut a = json!({ "email": who, "responseStatus": said });
                    if who == email {
                        a["self"] = json!(true);
                    }
                    a
                })
                .collect();
            e["attendees"] = Value::Array(list);
        }
        calendars[cal].events.push(e);
    };
    for day in SEEDED_DAYS.map(|d| today + d) {
        // Monday 0 … Sunday 6 (1970-01-01 was a Thursday)
        match (day + 3).rem_euclid(7) {
            0 => timed(work, day, (10, 0), 30, "Weekly planning", None, None, &[("me", "accepted"), ("sam@example.com", "accepted"), ("priya@example.com", "accepted")]),
            1 => timed(work, day, (14, 0), 60, "Design review", Some("Room 4B"), Some("priya@example.com"), &[("priya@example.com", "accepted"), ("me", "accepted"), ("sam@example.com", "tentative")]),
            2 => timed(work, day, (11, 0), 30, "1:1 with Sam", None, None, &[("me", "accepted"), ("sam@example.com", "accepted")]),
            3 => timed(work, day, (16, 0), 45, "Roadmap sync", None, Some("lee@example.com"), &[("lee@example.com", "accepted"), ("me", "needsAction")]),
            4 => timed(primary, day, (12, 30), 60, "Lunch with Jordan", Some("Tartine"), None, &[]),
            _ => {}
        }
    }
    timed(primary, today, (15, 0), 30, "Coffee with Lee", Some("Blue Bottle Coffee"), None, &[("me", "accepted"), ("lee@example.com", "accepted")]);
    timed(primary, today + 2, (8, 30), 45, "Dentist", Some("Smile Dental, 120 Main St"), None, &[]);
    timed(primary, today + 4, (19, 30), 120, "Dinner with Ana", Some("Lupa"), None, &[("me", "accepted"), ("ana@example.com", "accepted")]);
    timed(primary, today - 3, (18, 0), 60, "Yoga", Some("Studio 9"), None, &[]);
    timed(work, today - 6, (9, 30), 60, "Quarterly all-hands", Some("Main hall"), Some("ceo@example.com"), &[("ceo@example.com", "accepted"), ("me", "declined")]);
    let mut all_day = |cal: usize, day: i64, days: i64, summary: &str, organizer: &str| {
        let mut e = base(next(), summary, organizer, None);
        e["start"] = json!({ "date": date(day) });
        e["end"] = json!({ "date": date(day + days) });
        e["transparency"] = json!("transparent");
        calendars[cal].events.push(e);
    };
    all_day(primary, today + 9, 1, "Ana's birthday", email);
    all_day(work, today + 15, 3, "Team offsite", email);
    for day in SEEDED_DAYS.map(|d| today + d) {
        let (_, m, d) = fragment_core::cron::civil(day);
        if let Some((_, _, name)) = HOLIDAYS.iter().find(|(hm, hd, _)| (*hm, *hd) == (m, d)) {
            all_day(holidays, day, 1, name, HOLIDAYS_ID);
        }
    }
    Book { email: email.into(), calendars }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-03T17:00:00Z, a Thursday: noon in New York.
    const NOW: i64 = 1_796_317_200_000;

    fn holders(token: &str) -> Option<Account> {
        match token {
            "tok-a" => Some(Account { key: "a".into(), email: "ana@example.com".into() }),
            "tok-b" => Some(Account { key: "b".into(), email: "bo@example.com".into() }),
            _ => None,
        }
    }

    fn call(w: &mut World, method: &str, target: &str, token: &str, body: Option<Value>) -> (u16, Value) {
        let auth = format!("Bearer {token}");
        let body = body.map(|b| b.to_string()).unwrap_or_default();
        let r = w.handle(&Request::new(method, target, &[("authorization", auth.as_str())], body.as_bytes()), &holders, NOW);
        (r.status, serde_json::from_slice(&r.body).unwrap_or(Value::Null))
    }

    fn events(w: &mut World, token: &str, cal: &str, from: &str, to: &str) -> Vec<Value> {
        let target = format!("/calendar/v3/calendars/{cal}/events?timeMin={from}&timeMax={to}&singleEvents=true&orderBy=startTime&maxResults=250");
        let (status, body) = call(w, "GET", &target, token, None);
        assert_eq!(status, 200, "{body}");
        body["items"].as_array().unwrap().clone()
    }

    fn summaries(items: &[Value]) -> Vec<&str> {
        items.iter().map(|e| e["summary"].as_str().unwrap()).collect()
    }

    #[test]
    fn the_seed_is_dated_as_expected() {
        assert_eq!(fragment_core::export::rfc3339(NOW), "2026-12-03T17:00:00Z");
        assert_eq!(local(20_790, 9, 30), "2026-12-03T09:30:00-05:00");
        assert_eq!(fragment_core::session::normal_iso(&local(20_790, 9, 30)).as_deref(), Some("2026-12-03T14:30:00.000Z"));
    }

    #[test]
    fn its_calendars_are_listed_primary_first() {
        let mut w = World::default();
        let (status, body) = call(&mut w, "GET", "/calendar/v3/users/me/calendarList", "tok-a", None);
        assert_eq!(status, 200);
        let items = body["items"].as_array().unwrap();
        let ids: Vec<&str> = items.iter().map(|c| c["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["ana@example.com", "work@group.calendar.google.com", HOLIDAYS_ID]);
        assert_eq!((items[0]["primary"].as_bool(), items[0]["accessRole"].as_str(), items[0]["backgroundColor"].as_str()), (Some(true), Some("owner"), Some("#3b6fd8")));
        assert_eq!((items[2].get("primary"), items[2]["accessRole"].as_str()), (None, Some("reader")));
    }

    #[test]
    fn events_are_those_in_range_by_start() {
        let mut w = World::default();
        // Thursday, New York's day
        let day = events(&mut w, "tok-a", "work@group.calendar.google.com", "2026-12-03T05:00:00.000Z", "2026-12-04T05:00:00.000Z");
        assert_eq!(summaries(&day), ["Roadmap sync"]);
        assert_eq!(day[0]["start"]["dateTime"], "2026-12-03T16:00:00-05:00");
        let primary = events(&mut w, "tok-a", "primary", "2026-12-03T05:00:00Z", "2026-12-06T05:00:00Z");
        assert_eq!(summaries(&primary), ["Coffee with Lee", "Lunch with Jordan", "Dentist"]);
        // a range that cuts an event's middle still holds it
        let cut = events(&mut w, "tok-a", "primary", "2026-12-03T20:10:00Z", "2026-12-03T20:20:00Z");
        assert_eq!(summaries(&cut), ["Coffee with Lee"]);
        let week = events(&mut w, "tok-a", "work@group.calendar.google.com", "2026-11-30T05:00:00Z", "2026-12-07T05:00:00Z");
        assert_eq!(summaries(&week), ["Weekly planning", "Design review", "1:1 with Sam", "Roadmap sync"]);
        let holidays = events(&mut w, "tok-a", "en.usa%23holiday%40group.v.calendar.google.com", "2026-12-01T00:00:00Z", "2027-01-01T00:00:00Z");
        assert_eq!(summaries(&holidays), ["Christmas Eve", "Christmas Day", "New Year's Eve"]);
        assert_eq!(holidays[1]["start"], json!({ "date": "2026-12-25" }));
        let offsite = events(&mut w, "tok-a", "work@group.calendar.google.com", "2026-12-19T12:00:00Z", "2026-12-19T13:00:00Z");
        assert_eq!(summaries(&offsite), ["Team offsite"], "an all-day span of days");
        let (status, _) = call(&mut w, "GET", "/calendar/v3/calendars/primary/events?timeMin=yesterday", "tok-a", None);
        assert_eq!(status, 400);
        let (status, _) = call(&mut w, "GET", "/calendar/v3/calendars/primary/events?orderBy=startTime", "tok-a", None);
        assert_eq!(status, 400, "startTime ordering needs single events");
        let (status, body) = call(&mut w, "GET", "/calendar/v3/calendars/primary/events?maxResults=2", "tok-a", None);
        assert_eq!((status, body["items"].as_array().unwrap().len()), (200, 2));
    }

    #[test]
    fn an_event_added_is_listed_changed_and_deleted() {
        let mut w = World::default();
        let new = json!({
            "summary": "Plan the trip", "location": "Home", "description": "flights",
            "start": { "dateTime": "2026-12-05T10:00:00.000Z", "timeZone": "America/New_York" }, "end": { "dateTime": "2026-12-05T11:00:00.000Z", "timeZone": "America/New_York" },
            "attendees": [{ "email": "sam@example.com" }],
        });
        let (status, added) = call(&mut w, "POST", "/calendar/v3/calendars/ana%40example.com/events?sendUpdates=all", "tok-a", Some(new));
        assert_eq!(status, 200, "{added}");
        assert_eq!((added["organizer"]["email"].as_str(), added["attendees"][0]["responseStatus"].as_str(), added["status"].as_str()), (Some("ana@example.com"), Some("needsAction"), Some("confirmed")));
        let id = added["id"].as_str().unwrap().to_string();
        let day = events(&mut w, "tok-a", "primary", "2026-12-05T00:00:00Z", "2026-12-06T00:00:00Z");
        assert!(day.iter().any(|e| e["id"] == id.as_str()), "{day:?}");

        let target = format!("/calendar/v3/calendars/primary/events/{id}?sendUpdates=all");
        let moved = json!({ "start": { "dateTime": "2026-12-08T15:00:00Z" }, "end": { "dateTime": "2026-12-08T16:00:00Z" }, "attendees": [{ "email": "sam@example.com" }, { "email": "lee@example.com" }] });
        let (status, changed) = call(&mut w, "PATCH", &target, "tok-a", Some(moved));
        assert_eq!((status, changed["summary"].as_str(), changed["location"].as_str()), (200, Some("Plan the trip"), Some("Home")), "the rest kept: {changed}");
        assert_eq!(changed["attendees"].as_array().unwrap().len(), 2);
        assert!(!events(&mut w, "tok-a", "primary", "2026-12-05T00:00:00Z", "2026-12-06T00:00:00Z").iter().any(|e| e["id"] == id.as_str()), "moved away");
        assert!(events(&mut w, "tok-a", "primary", "2026-12-08T00:00:00Z", "2026-12-09T00:00:00Z").iter().any(|e| e["id"] == id.as_str()), "moved here");
        let backwards = json!({ "end": { "dateTime": "2026-12-08T14:00:00Z" } });
        assert_eq!(call(&mut w, "PATCH", &target, "tok-a", Some(backwards)).0, 400, "an end before its start");

        let r = w.handle(&Request::new("DELETE", &target, &[("authorization", "Bearer tok-a")], b""), &holders, NOW);
        assert_eq!((r.status, r.body.len()), (204, 0));
        assert!(!events(&mut w, "tok-a", "primary", "2026-12-08T00:00:00Z", "2026-12-09T00:00:00Z").iter().any(|e| e["id"] == id.as_str()), "gone");
        assert_eq!(call(&mut w, "DELETE", &target, "tok-a", None).0, 404, "and a second delete finds none");
        assert_eq!(call(&mut w, "PATCH", &target, "tok-a", Some(json!({ "summary": "x" }))).0, 404);
    }

    #[test]
    fn an_all_day_event_and_a_readers_calendar() {
        let mut w = World::default();
        let new = json!({ "summary": "Day off", "start": { "date": "2026-12-11" }, "end": { "date": "2026-12-12" } });
        let (status, added) = call(&mut w, "POST", "/calendar/v3/calendars/primary/events", "tok-a", Some(new.clone()));
        assert_eq!((status, &added["start"]), (200, &json!({ "date": "2026-12-11" })));
        let mixed = json!({ "start": { "date": "2026-12-11" }, "end": { "dateTime": "2026-12-12T00:00:00Z" } });
        assert_eq!(call(&mut w, "POST", "/calendar/v3/calendars/primary/events", "tok-a", Some(mixed)).0, 400);
        assert_eq!(call(&mut w, "POST", "/calendar/v3/calendars/primary/events", "tok-a", Some(json!({ "summary": "no time" }))).0, 400);
        let (status, refused) = call(&mut w, "POST", "/calendar/v3/calendars/en.usa%23holiday%40group.v.calendar.google.com/events", "tok-a", Some(new));
        assert_eq!((status, refused["error"]["status"].as_str()), (403, Some("PERMISSION_DENIED")));
        let (status, missing) = call(&mut w, "GET", "/calendar/v3/calendars/nobody%40example.com/events", "tok-a", None);
        assert_eq!((status, missing["error"]["status"].as_str()), (404, Some("NOT_FOUND")));
    }

    #[test]
    fn a_bad_token_is_refused_as_google_refuses_it() {
        let mut w = World::default();
        let unauthenticated = json!({ "error": { "code": 401, "message": "Request had invalid authentication credentials.", "status": "UNAUTHENTICATED" } });
        assert_eq!(call(&mut w, "GET", "/calendar/v3/users/me/calendarList", "tok-z", None), (401, unauthenticated.clone()));
        let r = w.handle(&Request::new("GET", "/calendar/v3/users/me/calendarList", &[], b""), &holders, NOW);
        assert_eq!((r.status, serde_json::from_slice::<Value>(&r.body).unwrap()), (401, unauthenticated));
        let r = w.handle(&Request::new("GET", "/calendar/v3/users/me/calendarList", &[("authorization", "Bearer ")], b""), &holders, NOW);
        assert_eq!(r.status, 401);
        assert!(w.books.is_empty(), "no one seeded");
        assert_eq!(w.hits.len(), 3);
    }

    #[test]
    fn each_account_sees_its_own() {
        let mut w = World::default();
        let ids = |w: &mut World, token: &str| -> Vec<String> {
            let (_, body) = call(w, "GET", "/calendar/v3/users/me/calendarList", token, None);
            body["items"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(ids(&mut w, "tok-a")[0], "ana@example.com");
        assert_eq!(ids(&mut w, "tok-b")[0], "bo@example.com");
        let new = json!({ "summary": "Ana's alone", "start": { "dateTime": "2026-12-05T10:00:00Z" }, "end": { "dateTime": "2026-12-05T11:00:00Z" } });
        assert_eq!(call(&mut w, "POST", "/calendar/v3/calendars/work%40group.calendar.google.com/events", "tok-a", Some(new)).0, 200);
        let theirs = |w: &mut World, token: &str| summaries(&events(w, token, "work@group.calendar.google.com", "2026-12-05T00:00:00Z", "2026-12-06T00:00:00Z")).iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(theirs(&mut w, "tok-a"), ["Ana's alone"]);
        assert!(theirs(&mut w, "tok-b").is_empty(), "another account's calendar holds none of it");
        assert_eq!(call(&mut w, "GET", "/calendar/v3/calendars/ana%40example.com/events", "tok-b", None).0, 404, "nor names another's calendar");
    }

    #[test]
    fn it_serves_over_http() {
        let fake = Calendar::start(0, Arc::new(holders)).unwrap();
        let r = reqwest::blocking::Client::new().get(format!("{}/users/me/calendarList", fake.base())).bearer_auth("tok-b").send().unwrap();
        assert_eq!(r.status().as_u16(), 200);
        let body: Value = serde_json::from_slice(&r.bytes().unwrap()).unwrap();
        assert_eq!(body["items"][0]["id"], "bo@example.com");
        assert_eq!(fake.hits(), [("GET".to_string(), "/calendar/v3/users/me/calendarList".to_string())]);
    }
}
