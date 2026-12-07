//! Guide-capture stand-in (interim, dev only, FRAGMENT_DEV_GUIDE_PROVIDERS): fictional data for tutorial captures; replace with FIN-1137 scenario deploys.
//!
//! Fake Google Calendar API v3 (`/calendar/v3/*` on `www.googleapis.com`),
//! mounted on `Upstream` (its data the guide's: a fictional
//! person's week).
//!
//! Keeps an in-memory calendar list and per-calendar events, checks `Bearer`
//! auth, honors `sendUpdates`, simulates 403 `insufficientPermissions` when
//! toggled read-only, and returns 204/410 on deletes.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use super::days;
use crate::http::{Handler, Request, Response};

struct State {
    read_only: bool,
    next_id: u64,
    calls: usize,
    last_send_updates: Option<String>,
    calendars: Vec<Value>,
    events: BTreeMap<String, Vec<Value>>,
}

#[derive(Clone)]
pub struct GoogleCalendar {
    state: Arc<Mutex<State>>,
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Ok(hex_str), Ok(b)) = (std::str::from_utf8(&bytes[i + 1..i + 3]), u8::from_str_radix(&String::from_utf8_lossy(&bytes[i + 1..i + 3]), 16)) {
                let _ = hex_str;
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn insufficient_scope() -> Response {
    Response::json(
        403,
        &json!({
            "error": {
                "code": 403,
                "message": "Request had insufficient authentication scopes.",
                "status": "PERMISSION_DENIED",
                "errors": [{ "reason": "insufficientPermissions", "message": "Insufficient Permission" }]
            }
        }),
    )
}

impl GoogleCalendar {
    /// The calendar of a fictional person (robin@example.com): five events
    /// tomorrow and the day after, as of the clock.
    pub fn new() -> Self {
        let ev = |id: &str, summary: &str, day: i64, from: &str, to: &str, location: Option<&str>, who: Option<&str>| {
            let mut e = json!({
                "kind": "calendar#event", "id": id, "status": "confirmed", "summary": summary,
                "start": { "dateTime": days::at(day, from), "timeZone": "America/New_York" },
                "end": { "dateTime": days::at(day, to), "timeZone": "America/New_York" },
                "organizer": { "email": "robin@example.com", "self": true },
            });
            if let Some(l) = location {
                e["location"] = json!(l);
            }
            if let Some(w) = who {
                e["attendees"] = json!([{ "email": "robin@example.com", "self": true, "responseStatus": "accepted" }, { "email": w, "responseStatus": "accepted" }]);
            }
            e
        };
        let mut events = BTreeMap::new();
        events.insert(
            "primary".into(),
            vec![
                ev("guide_dentist", "Dentist", 1, "10:00", "11:00", Some("Maple Street Dental, 214 Maple St"), None),
                ev("guide_standup", "Team standup", 1, "11:30", "11:45", Some("Google Meet"), Some("priya@example.com")),
                ev("guide_sam", "Call with Sam", 1, "14:00", "14:30", Some("Google Meet"), Some("sam@example.com")),
                ev("guide_seedlings", "Pick up seedlings at the garden center", 1, "17:00", "17:45", Some("Green Thumb Garden Center"), None),
                ev("guide_seedswap", "Seed swap planning", 2, "18:30", "19:30", Some("Community room, Elm Street Library"), Some("marco@example.com")),
            ],
        );
        events.insert("holidays@group.v.calendar.google.com".into(), vec![]);
        let calendars = vec![
            json!({ "kind": "calendar#calendarListEntry", "id": "primary", "summary": "robin@example.com", "timeZone": "America/New_York", "backgroundColor": "#4285f4", "accessRole": "owner", "primary": true, "selected": true }),
            json!({ "kind": "calendar#calendarListEntry", "id": "holidays@group.v.calendar.google.com", "summary": "Holidays in United States", "timeZone": "America/New_York", "backgroundColor": "#0b8043", "accessRole": "reader", "selected": true }),
        ];
        GoogleCalendar {
            state: Arc::new(Mutex::new(State { read_only: false, next_id: 1, calls: 0, last_send_updates: None, calendars, events })),
        }
    }

    pub fn set_read_only(&self, ro: bool) {
        self.state.lock().expect("gcal lock").read_only = ro;
    }

    pub fn calls(&self) -> usize {
        self.state.lock().expect("gcal lock").calls
    }

    pub fn last_send_updates(&self) -> Option<String> {
        self.state.lock().expect("gcal lock").last_send_updates.clone()
    }

    pub fn events(&self, cal_id: &str) -> Vec<Value> {
        self.state.lock().expect("gcal lock").events.get(cal_id).cloned().unwrap_or_default()
    }

    pub fn handler(&self) -> Handler {
        let state = Arc::clone(&self.state);
        Arc::new(move |req: &Request| {
            let auth = req.header("authorization").unwrap_or("");
            if !auth.starts_with("Bearer ") || auth.len() <= 7 {
                return Response::json(401, &json!({ "error": { "code": 401, "message": "Invalid Credentials" } }));
            }
            let mut st = state.lock().expect("gcal lock");
            st.calls += 1;

            let Some(rest) = req.path.strip_prefix("/calendar/v3/") else {
                return Response::json(404, &json!({ "error": { "code": 404, "message": "Not Found" } }));
            };

            // settings: the account's time zone, which agents ask for first
            if req.method == "GET" && (rest == "users/me/settings/timezone" || rest == "users/me/settings") {
                let tz = json!({ "kind": "calendar#setting", "id": "timezone", "value": "America/New_York" });
                return Response::json(200, &if rest.ends_with("timezone") { tz } else { json!({ "kind": "calendar#settings", "items": [tz] }) });
            }

            if req.method == "GET" && rest == "users/me/calendarList" {
                return Response::json(200, &json!({ "items": st.calendars }));
            }

            let parts: Vec<&str> = rest.split('/').collect();
            match (req.method.as_str(), parts.as_slice()) {
                ("GET", ["calendars", raw_cal]) => {
                    // calendars.get: the calendar's own metadata, its time zone
                    let cal = percent_decode(raw_cal);
                    match st.calendars.iter().find(|c| c["id"].as_str() == Some(cal.as_str()) || c["summary"].as_str() == Some(cal.as_str())) {
                        Some(c) => Response::json(200, &json!({ "kind": "calendar#calendar", "id": c["summary"], "summary": c["summary"], "timeZone": c["timeZone"] })),
                        None => Response::json(404, &json!({ "error": { "code": 404, "message": "Not Found" } })),
                    }
                }
                ("GET", ["calendars", raw_cal, "events"]) => {
                    let cal = percent_decode(raw_cal);
                    let mut items = st.events.get(&cal).cloned().unwrap_or_default();
                    // timeMin and timeMax: the events that overlap [timeMin, timeMax)
                    let bound = |key: &str| req.query.get(key).and_then(|t| days::parse_rfc3339(t));
                    let (min, max) = (bound("timeMin"), bound("timeMax"));
                    let at = |e: &Value, edge: &str| e[edge]["dateTime"].as_str().or(e[edge]["date"].as_str()).and_then(days::parse_rfc3339);
                    items.retain(|e| match (at(e, "start"), at(e, "end")) {
                        (Some(start), Some(end)) => min.is_none_or(|m| end > m) && max.is_none_or(|m| start < m),
                        _ => true,
                    });
                    if req.query.get("orderBy").map(String::as_str) == Some("startTime") {
                        items.sort_by_key(|e| at(e, "start"));
                    }
                    if let Some(n) = req.query.get("maxResults").and_then(|n| n.parse::<usize>().ok()) {
                        items.truncate(n);
                    }
                    let zone = st.calendars.iter().find(|c| c["id"].as_str() == Some(cal.as_str())).and_then(|c| c["timeZone"].as_str()).unwrap_or("America/New_York").to_string();
                    Response::json(200, &json!({ "kind": "calendar#events", "summary": cal, "timeZone": zone, "accessRole": "owner", "items": items }))
                }
                ("POST", ["calendars", raw_cal, "events"]) => {
                    if st.read_only {
                        return insufficient_scope();
                    }
                    let cal = percent_decode(raw_cal);
                    st.last_send_updates = req.query.get("sendUpdates").cloned();
                    let mut body: Value = serde_json::from_slice(&req.body).unwrap_or_else(|_| json!({}));
                    let id = format!("gcal_created_{}", st.next_id);
                    st.next_id += 1;
                    body["id"] = json!(id);
                    st.events.entry(cal).or_default().push(body.clone());
                    Response::json(200, &body)
                }
                ("PATCH", ["calendars", raw_cal, "events", raw_ev]) => {
                    if st.read_only {
                        return insufficient_scope();
                    }
                    let cal = percent_decode(raw_cal);
                    let ev_id = percent_decode(raw_ev);
                    st.last_send_updates = req.query.get("sendUpdates").cloned();
                    let patch: Value = serde_json::from_slice(&req.body).unwrap_or_else(|_| json!({}));
                    let Some(list) = st.events.get_mut(&cal) else {
                        return Response::json(404, &json!({ "error": { "code": 404, "message": "Not Found" } }));
                    };
                    let Some(existing) = list.iter_mut().find(|e| e["id"].as_str() == Some(ev_id.as_str())) else {
                        return Response::json(404, &json!({ "error": { "code": 404, "message": "Not Found" } }));
                    };
                    if let (Some(dst), Some(src)) = (existing.as_object_mut(), patch.as_object()) {
                        for (k, v) in src {
                            dst.insert(k.clone(), v.clone());
                        }
                    }
                    let out = existing.clone();
                    Response::json(200, &out)
                }
                ("POST", ["calendars", raw_cal, "events", raw_ev, "move"]) => {
                    if st.read_only {
                        return insufficient_scope();
                    }
                    let cal = percent_decode(raw_cal);
                    let ev_id = percent_decode(raw_ev);
                    let Some(dest) = req.query.get("destination").map(|d| percent_decode(d)) else {
                        return Response::json(400, &json!({ "error": { "code": 400, "message": "Missing destination" } }));
                    };
                    let Some(list) = st.events.get_mut(&cal) else {
                        return Response::json(404, &json!({ "error": { "code": 404, "message": "Not Found" } }));
                    };
                    let Some(pos) = list.iter().position(|e| e["id"].as_str() == Some(ev_id.as_str())) else {
                        return Response::json(404, &json!({ "error": { "code": 404, "message": "Not Found" } }));
                    };
                    let moved = list.remove(pos);
                    st.events.entry(dest).or_default().push(moved.clone());
                    Response::json(200, &moved)
                }
                ("DELETE", ["calendars", raw_cal, "events", raw_ev]) => {
                    if st.read_only {
                        return insufficient_scope();
                    }
                    let cal = percent_decode(raw_cal);
                    let ev_id = percent_decode(raw_ev);
                    st.last_send_updates = req.query.get("sendUpdates").cloned();
                    let removed = st.events.get_mut(&cal).map(|list| {
                        let before = list.len();
                        list.retain(|e| e["id"].as_str() != Some(ev_id.as_str()));
                        list.len() < before
                    }).unwrap_or(false);
                    if removed {
                        Response::bytes(204, "text/plain", vec![])
                    } else {
                        Response::json(410, &json!({ "error": { "code": 410, "message": "Resource has been deleted" } }))
                    }
                }
                _ => Response::json(404, &json!({ "error": { "code": 404, "message": "Not Found" } })),
            }
        })
    }
}

impl Default for GoogleCalendar {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `gws calendar +agenda`: the calendar list, then each one's events.
    #[test]
    fn the_calendar_lists_the_weeks_events() {
        let h = GoogleCalendar::new().handler();
        let get = |target: &str, headers: &[(&str, &str)]| h(&Request::new("GET", target, headers, b""));
        assert_eq!(get("/calendar/v3/users/me/calendarList", &[]).status, 401);
        let auth = [("authorization", "Bearer mock_access_1")];
        let cals: Value = serde_json::from_slice(&get("/calendar/v3/users/me/calendarList", &auth).body).expect("json");
        assert_eq!(cals["items"][0]["id"], "primary");
        let events: Value = serde_json::from_slice(&get("/calendar/v3/calendars/primary/events?singleEvents=true&orderBy=startTime", &auth).body).expect("json");
        let titles: Vec<&str> = events["items"].as_array().expect("items").iter().filter_map(|e| e["summary"].as_str()).collect();
        assert_eq!(titles.len(), 5);
        assert_eq!(events["timeZone"], "America/New_York");
        // tomorrow's window holds four of them, in order; the day after's holds one
        let window = |from: i64, to: i64| {
            let target = format!("/calendar/v3/calendars/primary/events?singleEvents=true&orderBy=startTime&timeMin={}&timeMax={}", days::at(from, "00:00").replace('+', "%2B"), days::at(to, "00:00").replace('+', "%2B"));
            let v: Value = serde_json::from_slice(&get(&target, &auth).body).expect("json");
            v["items"].as_array().expect("items").iter().filter_map(|e| e["summary"].as_str().map(String::from)).collect::<Vec<_>>()
        };
        assert_eq!(window(1, 2), ["Dentist", "Team standup", "Call with Sam", "Pick up seedlings at the garden center"]);
        assert_eq!(window(2, 3), ["Seed swap planning"]);
        assert!(window(0, 1).is_empty());
        assert!(titles.contains(&"Dentist") && titles.contains(&"Call with Sam"), "{titles:?}");
    }
}
