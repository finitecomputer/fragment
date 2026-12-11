//! Fake CalDAV (RFC 4791) server over local HTTP (`127.0.0.1`), used by the
//! FIN-1104 CalDAV Calendar connector e2e lane.
//!
//! Speaks `PROPFIND` (calendar discovery), `REPORT` (`calendar-query`), `GET`,
//! `PUT` (with `If-None-Match` / `If-Match` ETag checks), and `DELETE`,
//! verifying `Authorization: Basic <token>` (from the owner's Vault-lent
//! `CALDAV_BASIC` secret) and enforcing read-only calendar permissions (`403`).
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use crate::http::{Handler, Request, Response, Server};

/// Default base64(`ada:secret`), containing no whitespace so it is a valid
/// Vault secret value (`fragment_core::vault::valid_value`).
pub const DEFAULT_BASIC_SECRET: &str = "YWRhOnNlY3JldA==";

#[derive(Clone)]
struct CalMeta {
    path: String,
    name: String,
    color: String,
    writable: bool,
}

#[derive(Clone)]
struct StoredIcs {
    etag: String,
    ics: String,
}

struct State {
    expected_auth: String,
    read_only: bool,
    calls: usize,
    etag_seq: u64,
    calendars: Vec<CalMeta>,
    resources: BTreeMap<String, StoredIcs>,
}

pub struct CalDav {
    _server: Server,
    base_url: String,
    state: Arc<Mutex<State>>,
}

fn today_ics_ymd() -> (String, String) {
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
        format!("{year:04}{month:02}{day:02}")
    };
    (fmt(days), fmt(days + 1))
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

impl CalDav {
    pub fn start() -> std::io::Result<Self> {
        let (today, tomorrow) = today_ics_ymd();
        let mut resources = BTreeMap::new();
        resources.insert(
            "/dav/personal/dentist.ics".into(),
            StoredIcs {
                etag: "\"etag-1\"".into(),
                ics: format!(
                    "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//CalDAV Fake//EN\r\nBEGIN:VEVENT\r\nUID:caldav-dentist-1@fake.test\r\nDTSTAMP:{today}T080000Z\r\nDTSTART:{today}T130000Z\r\nDTEND:{today}T140000Z\r\nSUMMARY:CalDAV Dentist\r\nLOCATION:Oak Dental\r\nDESCRIPTION:Live from CalDAV\r\nATTENDEE:mailto:dentist@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
                ),
            },
        );
        resources.insert(
            "/dav/personal/retreat.ics".into(),
            StoredIcs {
                etag: "\"etag-2\"".into(),
                ics: format!(
                    "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//CalDAV Fake//EN\r\nBEGIN:VEVENT\r\nUID:caldav-retreat-1@fake.test\r\nDTSTAMP:{today}T080000Z\r\nDTSTART;VALUE=DATE:{today}\r\nDTEND;VALUE=DATE:{tomorrow}\r\nSUMMARY:CalDAV Retreat\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
                ),
            },
        );

        let calendars = vec![
            CalMeta {
                path: "/dav/personal/".into(),
                name: "CalDAV Personal".into(),
                color: "#00a878ff".into(),
                writable: true,
            },
            CalMeta {
                path: "/dav/readonly/".into(),
                name: "CalDAV Holidays".into(),
                color: "#d97ba3".into(),
                writable: false,
            },
        ];

        let state = Arc::new(Mutex::new(State {
            expected_auth: format!("Basic {DEFAULT_BASIC_SECRET}"),
            read_only: false,
            calls: 0,
            etag_seq: 10,
            calendars,
            resources,
        }));
        let handler = make_handler(Arc::clone(&state));
        let server = Server::start(0, handler)?;
        let base_url = server.url.clone();
        Ok(Self { _server: server, base_url, state })
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    pub fn calls(&self) -> usize {
        self.state.lock().unwrap().calls
    }

    pub fn set_read_only(&self, read_only: bool) {
        self.state.lock().unwrap().read_only = read_only;
    }

    pub fn resources_in(&self, calendar_path: &str) -> Vec<(String, String)> {
        self.state
            .lock()
            .unwrap()
            .resources
            .iter()
            .filter(|(k, _)| k.starts_with(calendar_path))
            .map(|(k, v)| (k.clone(), v.ics.clone()))
            .collect()
    }
}

fn make_handler(state: Arc<Mutex<State>>) -> Handler {
    Arc::new(move |req: &Request| handle(&state, req))
}

fn handle(state: &Arc<Mutex<State>>, req: &Request) -> Response {
    let mut g = state.lock().unwrap();
    g.calls += 1;

    let auth = req.header("authorization").unwrap_or_default();
    if auth != g.expected_auth {
        return Response::bytes(401, "text/plain", b"Unauthorized".to_vec())
            .with_header("www-authenticate", "Basic realm=\"CalDAV\"");
    }

    let method = req.method.as_str();
    let path = req.path.as_str();

    match method {
        "PROPFIND" => {
            let mut body = String::from(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\" xmlns:A=\"http://apple.com/ns/ical/\">",
            );
            if path == "/dav/" || path == "/dav" {
                body.push_str(
                    "<D:response><D:href>/dav/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype><D:displayname>Home</D:displayname></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",
                );
            }
            for cal in &g.calendars {
                if path != "/dav/" && path != "/dav" && path != cal.path {
                    continue;
                }
                let can_write = cal.writable && !g.read_only;
                let privs = if can_write {
                    "<D:privilege><D:read/></D:privilege><D:privilege><D:write/></D:privilege>"
                } else {
                    "<D:privilege><D:read/></D:privilege>"
                };
                body.push_str(&format!(
                    "<D:response><D:href>{}</D:href><D:propstat><D:prop><D:resourcetype><D:collection/><C:calendar/></D:resourcetype><D:displayname>{}</D:displayname><A:calendar-color>{}</A:calendar-color><D:current-user-privilege-set>{}</D:current-user-privilege-set></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",
                    xml_escape(&cal.path),
                    xml_escape(&cal.name),
                    xml_escape(&cal.color),
                    privs,
                ));
            }
            body.push_str("</D:multistatus>");
            Response::bytes(207, "application/xml; charset=utf-8", body.into_bytes())
        }
        "REPORT" => {
            let cal_prefix = if path.ends_with('/') { path.to_string() } else { format!("{path}/") };
            if !g.calendars.iter().any(|c| c.path == cal_prefix) {
                return Response::bytes(404, "text/plain", b"Calendar not found".to_vec());
            }
            let mut body = String::from(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\">",
            );
            for (res_path, stored) in &g.resources {
                if !res_path.starts_with(&cal_prefix) {
                    continue;
                }
                body.push_str(&format!(
                    "<D:response><D:href>{}</D:href><D:propstat><D:prop><D:getetag>{}</D:getetag><C:calendar-data>{}</C:calendar-data></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",
                    xml_escape(res_path),
                    xml_escape(&stored.etag),
                    xml_escape(&stored.ics),
                ));
            }
            body.push_str("</D:multistatus>");
            Response::bytes(207, "application/xml; charset=utf-8", body.into_bytes())
        }
        "GET" => match g.resources.get(path) {
            Some(stored) => Response::bytes(200, "text/calendar; charset=utf-8", stored.ics.as_bytes().to_vec())
                .with_header("etag", &stored.etag),
            None => Response::bytes(404, "text/plain", b"Not Found".to_vec()),
        },
        "PUT" => {
            let cal = g.calendars.iter().find(|c| path.starts_with(&c.path)).cloned();
            let Some(cal) = cal else {
                return Response::bytes(404, "text/plain", b"Calendar not found".to_vec());
            };
            if g.read_only || !cal.writable {
                return Response::bytes(403, "text/plain", b"Forbidden: read-only calendar".to_vec());
            }
            if req.header("if-none-match") == Some("*") && g.resources.contains_key(path) {
                return Response::bytes(412, "text/plain", b"Precondition Failed".to_vec());
            }
            if let Some(expected_etag) = req.header("if-match") {
                match g.resources.get(path) {
                    Some(existing) if existing.etag == expected_etag => {}
                    _ => return Response::bytes(412, "text/plain", b"Precondition Failed".to_vec()),
                }
            }
            let existed = g.resources.contains_key(path);
            g.etag_seq += 1;
            let etag = format!("\"etag-{}\"", g.etag_seq);
            let ics = String::from_utf8_lossy(&req.body).into_owned();
            g.resources.insert(path.to_string(), StoredIcs { etag: etag.clone(), ics });
            let status = if existed { 204 } else { 201 };
            Response::bytes(status, "text/plain", Vec::new()).with_header("etag", &etag)
        }
        "DELETE" => {
            let cal = g.calendars.iter().find(|c| path.starts_with(&c.path)).cloned();
            let Some(cal) = cal else {
                return Response::bytes(404, "text/plain", b"Calendar not found".to_vec());
            };
            if g.read_only || !cal.writable {
                return Response::bytes(403, "text/plain", b"Forbidden: read-only calendar".to_vec());
            }
            if g.resources.remove(path).is_some() {
                Response::bytes(204, "text/plain", Vec::new())
            } else {
                Response::bytes(404, "text/plain", b"Not Found".to_vec())
            }
        }
        _ => Response::bytes(405, "text/plain", b"Method Not Allowed".to_vec()),
    }
}
