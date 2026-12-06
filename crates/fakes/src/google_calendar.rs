//! Fake Google Calendar API v3 (`/calendar/v3/*` on `www.googleapis.com`),
//! mounted on `Upstream` for the FIN-1102 Google Calendar connector e2e lane.
//!
//! Keeps an in-memory calendar list and per-calendar events, checks `Bearer`
//! auth, honors `sendUpdates`, simulates 403 `insufficientPermissions` when
//! toggled read-only, and returns 204/410 on deletes.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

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

fn today_ymd() -> (String, String) {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let fmt = |d: i64| {
        // Howard Hinnant civil_from_days
        let z = d + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = (z - era * 146_097) as u64;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let y = yoe as i64 + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = y + i64::from(month <= 2);
        format!("{year:04}-{month:02}-{day:02}")
    };
    (fmt(days), fmt(days + 1))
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
    pub fn new() -> Self {
        let (today, tomorrow) = today_ymd();
        let mut events = BTreeMap::new();
        events.insert(
            "primary".into(),
            vec![
                json!({
                    "id": "gcal_sync_1",
                    "summary": "Google Sync Review",
                    "start": { "dateTime": format!("{today}T11:00:00Z") },
                    "end": { "dateTime": format!("{today}T12:00:00Z") },
                    "location": "Google Meet",
                    "description": "Weekly sync from Google Calendar",
                    "attendees": [{ "email": "boss@example.com" }]
                }),
                json!({
                    "id": "gcal_offsite_1",
                    "summary": "Google Offsite",
                    "start": { "date": today },
                    "end": { "date": tomorrow }
                }),
            ],
        );
        events.insert("holidays@group.v.calendar.google.com".into(), vec![]);
        let calendars = vec![
            json!({
                "id": "primary",
                "summary": "Work",
                "backgroundColor": "#4285f4",
                "accessRole": "owner",
                "selected": true
            }),
            json!({
                "id": "holidays@group.v.calendar.google.com",
                "summary": "Holidays",
                "backgroundColor": "#0b8043",
                "accessRole": "reader",
                "selected": true
            }),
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

            if req.method == "GET" && rest == "users/me/calendarList" {
                return Response::json(200, &json!({ "items": st.calendars }));
            }

            let parts: Vec<&str> = rest.split('/').collect();
            match (req.method.as_str(), parts.as_slice()) {
                ("GET", ["calendars", raw_cal, "events"]) => {
                    let cal = percent_decode(raw_cal);
                    let items = st.events.get(&cal).cloned().unwrap_or_default();
                    Response::json(200, &json!({ "items": items }))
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
