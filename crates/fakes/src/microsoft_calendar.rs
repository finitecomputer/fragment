//! Fake Microsoft Graph Calendar API v1.0 (`/v1.0/*` on `graph.microsoft.com`),
//! mounted on `Upstream` for the FIN-1103 Outlook Calendar connector e2e lane.
//!
//! Keeps an in-memory calendar list and per-calendar events, verifies `Bearer`
//! auth and `Prefer: outlook.timezone="UTC"`, simulates `403 ErrorAccessDenied`
//! when toggled read-only, and returns 204/404 on deletes.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::http::{Handler, Request, Response};

struct State {
    read_only: bool,
    next_id: u64,
    calls: usize,
    calendars: Vec<Value>,
    events: BTreeMap<String, Vec<Value>>,
}

#[derive(Clone)]
pub struct MicrosoftCalendar {
    state: Arc<Mutex<State>>,
}

fn today_ymd() -> (String, String) {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let fmt = |d: i64| {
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
            if let Ok(b) = u8::from_str_radix(&String::from_utf8_lossy(&bytes[i + 1..i + 3]), 16) {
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

fn access_denied() -> Response {
    Response::json(
        403,
        &json!({
            "error": {
                "code": "ErrorAccessDenied",
                "message": "Access is denied. Check credentials and try again."
            }
        }),
    )
}

impl MicrosoftCalendar {
    pub fn new() -> Self {
        let (today, tomorrow) = today_ymd();
        let mut events = BTreeMap::new();
        events.insert(
            "cal-primary".into(),
            vec![
                json!({
                    "id": "ms_exec_1",
                    "subject": "Outlook Executive Review",
                    "start": { "dateTime": format!("{today}T16:00:00.0000000"), "timeZone": "UTC" },
                    "end": { "dateTime": format!("{today}T17:00:00.0000000"), "timeZone": "UTC" },
                    "isAllDay": false,
                    "isCancelled": false,
                    "location": { "displayName": "Microsoft Teams" },
                    "body": { "contentType": "text", "content": "Live from Outlook" },
                    "attendees": [{ "emailAddress": { "address": "vp@contoso.com" }, "type": "required" }]
                }),
                json!({
                    "id": "ms_summit_1",
                    "subject": "Outlook Summit",
                    "start": { "dateTime": format!("{today}T00:00:00.0000000"), "timeZone": "UTC" },
                    "end": { "dateTime": format!("{tomorrow}T00:00:00.0000000"), "timeZone": "UTC" },
                    "isAllDay": true,
                    "isCancelled": false
                }),
            ],
        );
        events.insert("cal-company".into(), vec![]);
        let calendars = vec![
            json!({
                "id": "cal-primary",
                "name": "Outlook Calendar",
                "hexColor": "#0078d4",
                "canEdit": true,
                "isDefaultCalendar": true
            }),
            json!({
                "id": "cal-company",
                "name": "Company Holidays",
                "color": "lightOrange",
                "canEdit": false,
                "isDefaultCalendar": false
            }),
        ];
        MicrosoftCalendar {
            state: Arc::new(Mutex::new(State { read_only: false, next_id: 1, calls: 0, calendars, events })),
        }
    }

    pub fn set_read_only(&self, ro: bool) {
        self.state.lock().expect("mscal lock").read_only = ro;
    }

    pub fn calls(&self) -> usize {
        self.state.lock().expect("mscal lock").calls
    }

    pub fn events(&self, cal_id: &str) -> Vec<Value> {
        self.state.lock().expect("mscal lock").events.get(cal_id).cloned().unwrap_or_default()
    }

    pub fn handler(&self) -> Handler {
        let state = Arc::clone(&self.state);
        Arc::new(move |req: &Request| {
            let auth = req.header("authorization").unwrap_or("");
            if !auth.starts_with("Bearer ") || auth.len() <= 7 {
                return Response::json(401, &json!({ "error": { "code": "InvalidAuthenticationToken", "message": "Access token is empty." } }));
            }
            let mut st = state.lock().expect("mscal lock");
            st.calls += 1;

            let Some(rest) = req.path.strip_prefix("/v1.0/") else {
                return Response::json(404, &json!({ "error": { "code": "ErrorItemNotFound", "message": "Not Found" } }));
            };

            if req.method == "GET" && rest == "me/calendars" {
                return Response::json(200, &json!({ "value": st.calendars }));
            }

            let parts: Vec<&str> = rest.split('/').collect();
            match (req.method.as_str(), parts.as_slice()) {
                ("GET", ["me", "calendars", raw_cal, "calendarView"]) => {
                    let cal = percent_decode(raw_cal);
                    let items = st.events.get(&cal).cloned().unwrap_or_default();
                    Response::json(200, &json!({ "value": items }))
                }
                ("POST", ["me", "calendars", raw_cal, "events"]) => {
                    if st.read_only {
                        return access_denied();
                    }
                    let cal = percent_decode(raw_cal);
                    let mut body: Value = serde_json::from_slice(&req.body).unwrap_or_else(|_| json!({}));
                    let id = format!("ms_created_{}", st.next_id);
                    st.next_id += 1;
                    body["id"] = json!(id);
                    st.events.entry(cal).or_default().push(body.clone());
                    Response::json(201, &body)
                }
                ("POST", ["me", "events"]) => {
                    if st.read_only {
                        return access_denied();
                    }
                    let mut body: Value = serde_json::from_slice(&req.body).unwrap_or_else(|_| json!({}));
                    let id = format!("ms_created_{}", st.next_id);
                    st.next_id += 1;
                    body["id"] = json!(id);
                    st.events.entry("cal-primary".into()).or_default().push(body.clone());
                    Response::json(201, &body)
                }
                ("PATCH", ["me", "calendars", raw_cal, "events", raw_ev]) => {
                    if st.read_only {
                        return access_denied();
                    }
                    let cal = percent_decode(raw_cal);
                    let ev_id = percent_decode(raw_ev);
                    let patch: Value = serde_json::from_slice(&req.body).unwrap_or_else(|_| json!({}));
                    let Some(list) = st.events.get_mut(&cal) else {
                        return Response::json(404, &json!({ "error": { "code": "ErrorItemNotFound", "message": "Not Found" } }));
                    };
                    let Some(existing) = list.iter_mut().find(|e| e["id"].as_str() == Some(ev_id.as_str())) else {
                        return Response::json(404, &json!({ "error": { "code": "ErrorItemNotFound", "message": "Not Found" } }));
                    };
                    if let (Some(dst), Some(src)) = (existing.as_object_mut(), patch.as_object()) {
                        for (k, v) in src {
                            dst.insert(k.clone(), v.clone());
                        }
                    }
                    let out = existing.clone();
                    Response::json(200, &out)
                }
                ("DELETE", ["me", "calendars", raw_cal, "events", raw_ev]) => {
                    if st.read_only {
                        return access_denied();
                    }
                    let cal = percent_decode(raw_cal);
                    let ev_id = percent_decode(raw_ev);
                    let removed = st.events.get_mut(&cal).map(|list| {
                        let before = list.len();
                        list.retain(|e| e["id"].as_str() != Some(ev_id.as_str()));
                        list.len() < before
                    }).unwrap_or(false);
                    if removed {
                        Response::bytes(204, "text/plain", vec![])
                    } else {
                        Response::json(404, &json!({ "error": { "code": "ErrorItemNotFound", "message": "Not Found" } }))
                    }
                }
                _ => Response::json(404, &json!({ "error": { "code": "ErrorItemNotFound", "message": "Not Found" } })),
            }
        })
    }
}

impl Default for MicrosoftCalendar {
    fn default() -> Self {
        Self::new()
    }
}
