//! The private VaultAdapter boundary for local fleets. No vendor protocol
//! or SDK runs in dev. Only these fixture tokens and values work here.

use std::sync::{mpsc, Arc, Mutex};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{json, Value};

use crate::http::{Request, Response, Server};

pub const TOKEN: &str = "fake-single-vault";
pub const ROTATED: &str = "fake-rotated-vault";
pub const OTHER: &str = "fake-other-vault";
pub const EMPTY: &str = "fake-no-vaults";
pub const MANY: &str = "fake-many-vaults";
pub const VALUE: &str = "fake-external-key";
pub const ROTATED_VALUE: &str = "fake-rotated-key";
pub const REFERENCE: &str = "op://finite/api/token";

struct Pending {
    entered: mpsc::Sender<Vec<String>>,
    resume: mpsc::Receiver<()>,
}

pub struct PausedResolve {
    entered: mpsc::Receiver<Vec<String>>,
    resume: mpsc::Sender<()>,
}

impl PausedResolve {
    pub fn refs(&self) -> Result<Vec<String>, mpsc::RecvTimeoutError> {
        self.entered.recv_timeout(Duration::from_secs(8))
    }

    /// Dropping also resumes the request if a test errors while it waits.
    pub fn resume(self) {
        let _ = self.resume.send(());
    }
}

pub struct VaultAdapter {
    pub url: String,
    next: Arc<Mutex<Option<Pending>>>,
    resolves: Arc<AtomicUsize>,
    _server: Server,
}

impl VaultAdapter {
    pub fn start(port: u16) -> std::io::Result<Self> {
        let next = Arc::new(Mutex::new(None));
        let pending = next.clone();
        let resolves = Arc::new(AtomicUsize::new(0));
        let count = resolves.clone();
        let server = Server::start(port, Arc::new(move |req| {
            if req.path == "/resolve" {
                count.fetch_add(1, Ordering::Relaxed);
            }
            handle(req, &pending)
        }))?;
        Ok(Self { url: server.url.clone(), next, resolves, _server: server })
    }

    pub fn resolves(&self) -> usize {
        self.resolves.load(Ordering::Relaxed)
    }

    pub fn pause_resolve(&self) -> PausedResolve {
        let (entered, arriving) = mpsc::channel();
        let (resume, waiting) = mpsc::channel();
        assert!(self.next.lock().unwrap().replace(Pending { entered, resume: waiting }).is_none(), "one resolve paused at a time");
        PausedResolve { entered: arriving, resume }
    }
}

fn error(status: u16, code: &str) -> Response {
    Response::json(status, &json!({ "error": code }))
}

fn handle(req: &Request, next: &Mutex<Option<Pending>>) -> Response {
    if req.method != "POST" {
        return error(405, "invalid");
    }
    let Ok(body) = serde_json::from_slice::<Value>(&req.body) else {
        return error(400, "invalid");
    };
    if req.path == "/connect" {
        return match body["token"].as_str() {
            Some(TOKEN) => Response::json(200, &json!({ "auth": "finite:v1", "label": "Finite Agents" })),
            Some(ROTATED) => Response::json(200, &json!({ "auth": "finite:v2", "label": "Finite Agents" })),
            Some(OTHER) => Response::json(200, &json!({ "auth": "other:v1", "label": "Other Vault" })),
            Some(MANY) => error(400, "invalid"),
            _ => error(401, "auth"),
        };
    }
    let vault = match body["auth"].as_str() {
        Some("finite:v1" | "finite:v2") => "finite",
        Some("other:v1") => "other",
        _ => return error(401, "auth"),
    };
    let prefix = format!("op://{vault}/api/");
    match req.path.as_str() {
        "/items" => Response::json(200, &json!({"items": [{ "item": "api", "title": "Example API" }]})),
        "/fields" if body["item"] == "api" => Response::json(200, &json!({
            "fields": [
                { "ref": format!("{prefix}token"), "label": "API token" },
                { "ref": format!("{prefix}second"), "label": "Second token" },
            ],
            "hosts": ["api.example.com"],
        })),
        "/resolve" => {
            let Ok(refs) = serde_json::from_value::<Vec<String>>(body["refs"].clone()) else {
                return error(400, "invalid");
            };
            if !(1..=4).contains(&refs.len()) {
                return error(400, "invalid");
            }
            let pause = next.lock().unwrap().take();
            if let Some(pause) = pause {
                let _ = pause.entered.send(refs.clone());
                let _ = pause.resume.recv_timeout(Duration::from_secs(10));
            }
            let mut values = serde_json::Map::new();
            for reference in refs {
                let value = match reference.strip_prefix(&prefix) {
                    Some("token") if body["auth"] == "finite:v2" => Some(ROTATED_VALUE),
                    Some("token") => Some(VALUE),
                    Some("second") => Some("fake-second-key"),
                    Some("space") => Some("a value with spaces"),
                    Some("auth") => return error(401, "auth"),
                    Some("limited") => return error(429, "limited"),
                    Some("down") => return error(502, "down"),
                    Some(_) | None => None,
                };
                values.insert(reference, json!(value));
            }
            Response::json(200, &json!({ "values": values }))
        }
        _ => error(400, "invalid"),
    }
}
