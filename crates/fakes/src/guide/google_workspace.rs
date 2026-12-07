//! Guide-capture stand-in (interim, dev only, FRAGMENT_DEV_GUIDE_PROVIDERS): fictional data for tutorial captures; replace with FIN-1137 scenario deploys.
//!
//! The rest of a fictional person's Google account, for the dev stack's
//! guide providers (`FRAGMENT_DEV_GUIDE_PROVIDERS`; `google_calendar` is
//! their Calendar): Gmail (`gmail.googleapis.com`, `/gmail/v1/users/me/*`),
//! the account's userinfo and a short Drive list (`www.googleapis.com`,
//! `/oauth2/v2/userinfo`, `/drive/v3/files`), and contacts
//! (`people.googleapis.com`, `/v1/people/*`).
//!
//! These are the calls `gws` and `fragment connection call google` make
//! for the google-workspace-finite skill's agenda, unread, read, reply and
//! send. Everything is `example.com` and made up; a send is answered and
//! kept in the mailbox's Sent, and goes nowhere. A request without a Bearer
//! token is a 401, as Google's.

use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::{json, Value};

use super::days;
use crate::http::{Handler, Request, Response};

/// Google's own discovery documents for the four services (the copies in
/// googleapiclient's cache: real, so `gws` reads every method it knows).
/// `gws` fetches one on first use of a service, from
/// `https://www.googleapis.com/discovery/v1/apis/<name>/<version>/rest`
/// (calendar, drive, gmail and people alike, as v0.22.5 does), and keeps it
/// a day under `~/.config/gws/cache`.
const DISCOVERY: [(&str, &str); 4] = [
    ("calendar", include_str!("../../data/google-discovery/calendar.v3.json")),
    ("gmail", include_str!("../../data/google-discovery/gmail.v1.json")),
    ("drive", include_str!("../../data/google-discovery/drive.v3.json")),
    ("people", include_str!("../../data/google-discovery/people.v1.json")),
];

/// `www.googleapis.com/discovery/v1/apis/<name>/<version>/rest`, and the
/// per-host form (`<host>/$discovery/rest?version=v1`, for the host's one
/// service, `only`). No sign-in is asked, as Google's.
pub fn discovery(only: Option<&'static str>) -> Handler {
    Arc::new(move |req: &Request| {
        let name = match only {
            Some(name) => Some(name),
            None => req.path.strip_prefix("/discovery/v1/apis/").and_then(|p| p.split('/').next()),
        };
        match DISCOVERY.iter().find(|(n, _)| Some(*n) == name) {
            Some((_, doc)) => Response::bytes(200, "application/json; charset=UTF-8", doc.as_bytes().to_vec()),
            None => not_found(),
        }
    })
}

/// The person whose account this is.
pub const ADDRESS: &str = "robin@example.com";

fn unauthorized() -> Response {
    Response::json(401, &json!({ "error": { "code": 401, "message": "Request had invalid authentication credentials.", "status": "UNAUTHENTICATED" } }))
}

fn not_found() -> Response {
    Response::json(404, &json!({ "error": { "code": 404, "message": "Requested entity was not found.", "status": "NOT_FOUND" } }))
}

fn signed_in(req: &Request) -> bool {
    req.header("authorization").is_some_and(|a| a.starts_with("Bearer ") && a.len() > 7)
}

struct Mail {
    id: String,
    thread: String,
    labels: Vec<String>,
    from: String,
    to: String,
    subject: String,
    body: String,
    ago_s: i64,
}

impl Mail {
    fn header_list(&self) -> Vec<Value> {
        vec![
            json!({ "name": "From", "value": self.from }),
            json!({ "name": "To", "value": self.to }),
            json!({ "name": "Subject", "value": self.subject }),
            json!({ "name": "Date", "value": days::rfc2822_ago(self.ago_s) }),
            json!({ "name": "Message-ID", "value": format!("<{}@mail.example.com>", self.id) }),
        ]
    }

    fn snippet(&self) -> String {
        self.body.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(100).collect()
    }

    fn raw(&self) -> String {
        let head: String = self.header_list().iter().map(|h| format!("{}: {}\r\n", h["name"].as_str().unwrap_or(""), h["value"].as_str().unwrap_or(""))).collect();
        URL_SAFE_NO_PAD.encode(format!("{head}Content-Type: text/plain; charset=\"UTF-8\"\r\n\r\n{}", self.body))
    }

    fn json(&self, format: &str, metadata_headers: &[String]) -> Value {
        let mut m = json!({ "id": self.id, "threadId": self.thread, "labelIds": self.labels });
        if format == "minimal" {
            return m;
        }
        m["snippet"] = json!(self.snippet());
        m["historyId"] = json!("48210");
        m["internalDate"] = json!(days::ms_ago(self.ago_s).to_string());
        m["sizeEstimate"] = json!(self.body.len() + 600);
        if format == "raw" {
            m["raw"] = json!(self.raw());
            return m;
        }
        let headers: Vec<Value> = self.header_list().into_iter().filter(|h| metadata_headers.is_empty() || metadata_headers.iter().any(|n| n.eq_ignore_ascii_case(h["name"].as_str().unwrap_or("")))).collect();
        let mut payload = json!({ "partId": "", "mimeType": "text/plain", "filename": "", "headers": headers });
        if format != "metadata" {
            payload["body"] = json!({ "size": self.body.len(), "data": URL_SAFE_NO_PAD.encode(&self.body) });
        } else {
            payload["body"] = json!({ "size": 0 });
        }
        m["payload"] = payload;
        m
    }

    fn matches(&self, q: &str) -> bool {
        q.split_whitespace().all(|term| match term.split_once(':') {
            Some(("is", "unread")) => self.labels.iter().any(|l| l == "UNREAD"),
            Some(("is", "read")) => !self.labels.iter().any(|l| l == "UNREAD"),
            Some(("is", "starred")) => self.labels.iter().any(|l| l == "STARRED"),
            Some(("in", "inbox")) => self.labels.iter().any(|l| l == "INBOX"),
            Some(("in", "sent")) => self.labels.iter().any(|l| l == "SENT"),
            Some(("from", who)) => self.from.to_lowercase().contains(&who.to_lowercase()),
            Some(("to", who)) => self.to.to_lowercase().contains(&who.to_lowercase()),
            Some(("subject", s)) => self.subject.to_lowercase().contains(&s.to_lowercase()),
            // newer_than, label, has and the rest: not told apart here
            Some(_) => true,
            None => {
                let t = term.to_lowercase();
                [&self.subject, &self.from, &self.body].iter().any(|f| f.to_lowercase().contains(&t))
            }
        })
    }
}

/// A fictional mailbox: six messages from `example.com`, four unread.
#[derive(Clone)]
pub struct Gmail {
    mail: Arc<Mutex<Vec<Mail>>>,
}

impl Gmail {
    pub fn new() -> Gmail {
        let m = |n: u32, unread: bool, from: &str, subject: &str, body: &str, ago_s: i64| Mail {
            id: format!("18f2a0{n:02}c4d1e7b{n}"),
            thread: format!("18f2a0{n:02}c4d1e7b{n}"),
            labels: if unread { vec!["UNREAD".into(), "INBOX".into()] } else { vec!["INBOX".into()] },
            from: from.into(),
            to: ADDRESS.into(),
            subject: subject.into(),
            body: body.into(),
            ago_s,
        };
        let h = 3600;
        let mail = vec![
            m(1, true, "Maple Street Dental <reminders@example.com>", "Appointment reminder: tomorrow at 10:00 AM", "Hi Robin,\n\nThis is a reminder of your cleaning tomorrow at 10:00 AM with Dr. Alvarez at Maple Street Dental, 214 Maple St. Please arrive ten minutes early. Reply to this message or call the front desk to reschedule.\n\nSee you soon,\nMaple Street Dental", h / 2),
            m(2, true, "Priya Nair <priya@example.com>", "Standup notes and the seed order", "Hey Robin,\n\nNotes from today are in the shared doc. One open item: we still need to confirm the seed order before Friday. Can you check the quantities for tomatoes and basil?\n\nThanks,\nPriya", 2 * h),
            m(3, true, "Sam Okafor <sam@example.com>", "Our call tomorrow", "Robin, are you still good for our call tomorrow at 2pm? I would like to go over the spring planting plan and the compost order. Happy to move it if that is tight.\n\nSam", 4 * h),
            m(4, true, "Green Thumb Garden Center <orders@example.com>", "Your seedlings are ready for pickup", "Good news: your order of 12 tomato seedlings, 6 basil and 4 pepper plants is ready. We hold orders for 5 days. Pickup is at the garden center, open 8 to 6 every day.\n\nGreen Thumb Garden Center", 7 * h),
            m(5, false, "Garden Club Newsletter <news@example.com>", "Spring planting schedule", "Hello gardeners,\n\nThe spring planting schedule is out. Beds A and B open for planting in two weeks, and the seed swap is on the calendar. Volunteers are welcome for the compost day.\n\nThe Garden Club", 26 * h),
            m(6, false, "Marco Reyes <marco@example.com>", "Seed swap: who is bringing what", "Hi all,\n\nI started a list for the seed swap: Priya has sunflowers, Sam has beans, I will bring squash and zinnias. Robin, could you cover herbs?\n\nMarco", 30 * h),
        ];
        Gmail { mail: Arc::new(Mutex::new(mail)) }
    }

    /// The ids of the messages in `label`, newest first.
    pub fn ids_with(&self, label: &str) -> Vec<String> {
        self.mail.lock().expect("gmail lock").iter().filter(|m| m.labels.iter().any(|l| l == label)).map(|m| m.id.clone()).collect()
    }

    pub fn handler(&self) -> Handler {
        let mail = Arc::clone(&self.mail);
        Arc::new(move |req: &Request| {
            if !signed_in(req) {
                return unauthorized();
            }
            let path = req.path.strip_prefix("/upload").unwrap_or(&req.path);
            let Some(rest) = path.strip_prefix("/gmail/v1/users/") else { return not_found() };
            let parts: Vec<&str> = rest.split('/').collect();
            let all = |k: &str| -> Vec<String> { req.pairs.iter().filter(|(n, _)| n == k).map(|(_, v)| v.clone()).collect() };
            let mut mail = mail.lock().expect("gmail lock");
            match (req.method.as_str(), &parts[1..]) {
                ("GET", ["profile"]) => Response::json(200, &json!({ "emailAddress": ADDRESS, "messagesTotal": mail.len(), "threadsTotal": mail.len(), "historyId": "48210" })),
                ("GET", ["labels"]) => {
                    let labels: Vec<Value> = ["INBOX", "SENT", "UNREAD", "STARRED", "TRASH"].iter().map(|l| json!({ "id": l, "name": l, "type": "system" })).collect();
                    Response::json(200, &json!({ "labels": labels }))
                }
                ("GET", ["messages"]) => {
                    let q = req.query.get("q").cloned().unwrap_or_default();
                    let wanted = all("labelIds");
                    let max = req.query.get("maxResults").and_then(|n| n.parse::<usize>().ok()).unwrap_or(100);
                    let hits: Vec<Value> = mail
                        .iter()
                        .filter(|m| !m.labels.iter().any(|l| l == "TRASH") && m.matches(&q) && wanted.iter().all(|w| m.labels.contains(w)))
                        .take(max)
                        .map(|m| json!({ "id": m.id, "threadId": m.thread }))
                        .collect();
                    Response::json(200, &json!({ "messages": hits, "resultSizeEstimate": hits.len() }))
                }
                ("GET", ["messages", id]) => match mail.iter().find(|m| m.id == *id) {
                    Some(m) => Response::json(200, &m.json(req.query.get("format").map(String::as_str).unwrap_or("full"), &all("metadataHeaders"))),
                    None => not_found(),
                },
                ("GET", ["threads", id]) => {
                    let messages: Vec<Value> = mail.iter().filter(|m| m.thread == *id).map(|m| m.json("full", &[])).collect();
                    if messages.is_empty() { not_found() } else { Response::json(200, &json!({ "id": id, "messages": messages })) }
                }
                ("POST", ["messages", "send"]) => {
                    let body: Value = serde_json::from_slice(&req.body).unwrap_or_default();
                    let text = body["raw"].as_str().and_then(|r| URL_SAFE_NO_PAD.decode(r.trim_end_matches('=')).ok()).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
                    let (head, message) = text.split_once("\r\n\r\n").or_else(|| text.split_once("\n\n")).unwrap_or((&text, ""));
                    let header = |name: &str| head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string())).unwrap_or_default();
                    let id = format!("18f2b1{:02}e5a2f8c{}", mail.len(), mail.len());
                    let thread = body["threadId"].as_str().map(String::from).unwrap_or_else(|| id.clone());
                    mail.insert(0, Mail { id: id.clone(), thread: thread.clone(), labels: vec!["SENT".into()], from: ADDRESS.into(), to: header("To"), subject: header("Subject"), body: message.into(), ago_s: 0 });
                    Response::json(200, &json!({ "id": id, "threadId": thread, "labelIds": ["SENT"] }))
                }
                ("POST", ["messages", id, "modify"]) => {
                    let body: Value = serde_json::from_slice(&req.body).unwrap_or_default();
                    let list = |k: &str| body[k].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect::<Vec<_>>()).unwrap_or_default();
                    match mail.iter_mut().find(|m| m.id == *id) {
                        Some(m) => {
                            m.labels.retain(|l| !list("removeLabelIds").contains(l));
                            for l in list("addLabelIds") {
                                if !m.labels.contains(&l) {
                                    m.labels.push(l);
                                }
                            }
                            Response::json(200, &m.json("minimal", &[]))
                        }
                        None => not_found(),
                    }
                }
                ("POST", ["messages", id, "trash"]) => match mail.iter_mut().find(|m| m.id == *id) {
                    Some(m) => {
                        m.labels = vec!["TRASH".into()];
                        Response::json(200, &m.json("minimal", &[]))
                    }
                    None => not_found(),
                },
                ("POST", ["drafts"]) => Response::json(200, &json!({ "id": "r-4105822100", "message": { "id": "18f2c2draft0001", "threadId": "18f2c2draft0001", "labelIds": ["DRAFT"] } })),
                _ => not_found(),
            }
        })
    }
}

impl Default for Gmail {
    fn default() -> Self {
        Self::new()
    }
}

/// `www.googleapis.com`'s account and Drive: `/oauth2/v2/userinfo` and a
/// short read of `/drive/v3/files`.
pub fn account_and_drive() -> Handler {
    let file = |id: &str, name: &str, mime: &str, ago_s: i64| {
        json!({ "kind": "drive#file", "id": id, "name": name, "mimeType": mime, "modifiedTime": days::iso_ago(ago_s), "webViewLink": format!("https://drive.example.com/file/d/{id}/view"), "owners": [{ "displayName": "Robin Hale", "emailAddress": ADDRESS }] })
    };
    let files = [
        file("1SpringPlantingPlan", "Spring Planting Plan", "application/vnd.google-apps.document", 3600),
        file("1SeedInventory", "Seed inventory", "application/vnd.google-apps.spreadsheet", 5 * 3600),
        file("1GardenClubBudget", "Garden Club budget 2027", "application/vnd.google-apps.spreadsheet", 3 * 86_400),
        file("1SeedSwapFlyer", "Seed swap flyer.pdf", "application/pdf", 6 * 86_400),
    ];
    Arc::new(move |req: &Request| {
        if !signed_in(req) {
            return unauthorized();
        }
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/oauth2/v2/userinfo") => Response::json(200, &json!({ "id": "104000000000000000001", "email": ADDRESS, "verified_email": true, "name": "Robin Hale", "given_name": "Robin", "family_name": "Hale" })),
            ("GET", "/drive/v3/files") => {
                let q = req.query.get("q").cloned().unwrap_or_default().to_lowercase();
                // `name contains 'x'`
                let term = q.split_once("contains '").and_then(|(_, t)| t.split('\'').next()).unwrap_or("").to_string();
                let hits: Vec<&Value> = files.iter().filter(|f| term.is_empty() || f["name"].as_str().unwrap_or("").to_lowercase().contains(&term)).collect();
                Response::json(200, &json!({ "kind": "drive#fileList", "files": hits }))
            }
            ("GET", p) if p.starts_with("/drive/v3/files/") => match files.iter().find(|f| p.ends_with(f["id"].as_str().unwrap_or("-"))) {
                Some(f) => Response::json(200, f),
                None => not_found(),
            },
            _ => not_found(),
        }
    })
}

/// `people.googleapis.com`: the person and four contacts.
pub fn people() -> Handler {
    let person = |n: u32, name: &str, email: &str| json!({ "resourceName": format!("people/c{n}"), "names": [{ "displayName": name }], "emailAddresses": [{ "value": email }] });
    let contacts = vec![
        person(1, "Priya Nair", "priya@example.com"),
        person(2, "Sam Okafor", "sam@example.com"),
        person(3, "Marco Reyes", "marco@example.com"),
        person(4, "Green Thumb Garden Center", "orders@example.com"),
    ];
    Arc::new(move |req: &Request| {
        if !signed_in(req) {
            return unauthorized();
        }
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/v1/people/me/connections") => Response::json(200, &json!({ "connections": contacts, "totalPeople": contacts.len(), "totalItems": contacts.len() })),
            ("GET", "/v1/people/me") => Response::json(200, &json!({ "resourceName": "people/me", "names": [{ "displayName": "Robin Hale" }], "emailAddresses": [{ "value": ADDRESS }] })),
            _ => not_found(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BEARER: [(&str, &str); 1] = [("authorization", "Bearer mock_access_1")];

    fn call(h: &Handler, method: &str, target: &str, body: &[u8]) -> (u16, Value) {
        let r = h(&Request::new(method, target, &BEARER, body));
        (r.status, serde_json::from_slice(&r.body).unwrap_or(Value::Null))
    }

    /// `gws gmail +triage` and `messages list --params {"q": "is:unread"}`.
    #[test]
    fn gmail_lists_unread_and_reads_one() {
        let g = Gmail::new();
        let h = g.handler();
        let (status, list) = call(&h, "GET", "/gmail/v1/users/me/messages?q=is%3Aunread&maxResults=10", b"");
        assert_eq!((status, list["messages"].as_array().map(Vec::len)), (200, Some(4)));
        let id = list["messages"][0]["id"].as_str().expect("id").to_string();
        let (_, meta) = call(&h, "GET", &format!("/gmail/v1/users/me/messages/{id}?format=metadata&metadataHeaders=From&metadataHeaders=Subject"), b"");
        assert_eq!(meta["payload"]["headers"].as_array().map(Vec::len), Some(2), "{meta}");
        let (_, full) = call(&h, "GET", &format!("/gmail/v1/users/me/messages/{id}?format=full"), b"");
        let body = URL_SAFE_NO_PAD.decode(full["payload"]["body"]["data"].as_str().expect("body")).expect("base64url");
        assert!(String::from_utf8_lossy(&body).contains("Dr. Alvarez"));
        assert_eq!(call(&h, "GET", "/gmail/v1/users/me/messages/nope", b"").0, 404);
        assert_eq!(h(&Request::new("GET", "/gmail/v1/users/me/messages", &[], b"")).status, 401);
    }

    /// A send is answered, kept in Sent, and goes nowhere.
    #[test]
    fn gmail_accepts_a_send() {
        let g = Gmail::new();
        let h = g.handler();
        let raw = URL_SAFE_NO_PAD.encode("To: sam@example.com\r\nSubject: Thursday works\r\n\r\nSee you at 1.");
        let (status, sent) = call(&h, "POST", "/gmail/v1/users/me/messages/send", json!({ "raw": raw }).to_string().as_bytes());
        assert_eq!((status, &sent["labelIds"]), (200, &json!(["SENT"])));
        assert_eq!(g.ids_with("SENT").len(), 1);
        let (_, sentbox) = call(&h, "GET", "/gmail/v1/users/me/messages?q=in%3Asent+subject%3Athursday", b"");
        assert_eq!(sentbox["messages"].as_array().map(Vec::len), Some(1));
    }

    /// `gws`'s first call of a service: its discovery document, valid and
    /// naming the methods the skill uses.
    #[test]
    fn discovery_documents_are_served_for_the_skills_methods() {
        let h = discovery(None);
        let doc = |name: &str, version: &str| {
            let r = h(&Request::new("GET", &format!("/discovery/v1/apis/{name}/{version}/rest"), &[], b""));
            assert_eq!(r.status, 200, "{name}");
            serde_json::from_slice::<Value>(&r.body).expect("json")
        };
        let cal = doc("calendar", "v3");
        assert!(cal["resources"]["events"]["methods"]["list"].is_object() && cal["resources"]["events"]["methods"]["insert"].is_object());
        let gmail = doc("gmail", "v1");
        let messages = &gmail["resources"]["users"]["resources"]["messages"]["methods"];
        assert!(["list", "get", "send", "modify"].iter().all(|m| messages[m].is_object()));
        assert!(gmail["resources"]["users"]["resources"]["threads"]["methods"]["get"].is_object());
        assert!(doc("drive", "v3")["resources"]["files"]["methods"]["list"].is_object());
        assert!(doc("people", "v1")["resources"]["people"]["resources"]["connections"]["methods"]["list"].is_object());
        assert_eq!(h(&Request::new("GET", "/discovery/v1/apis/nope/v1/rest", &[], b"")).status, 404);
        let r = discovery(Some("gmail"))(&Request::new("GET", "/$discovery/rest?version=v1", &[], b""));
        assert_eq!(r.status, 200);
    }

    #[test]
    fn account_drive_and_contacts_answer() {
        let h = account_and_drive();
        assert_eq!(call(&h, "GET", "/oauth2/v2/userinfo", b"").1["email"], ADDRESS);
        let (_, files) = call(&h, "GET", "/drive/v3/files?q=name%20contains%20%27seed%27&pageSize=10", b"");
        assert_eq!(files["files"].as_array().map(Vec::len), Some(2), "{files}");
        let (_, people) = call(&people(), "GET", "/v1/people/me/connections?personFields=names", b"");
        assert_eq!(people["totalPeople"], 4);
    }
}
