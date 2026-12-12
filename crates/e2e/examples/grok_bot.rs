//! Optional live adapter for the external-agent experiment. One lane,
//! two messages. Use a disposable, otherwise unused preview fragment with
//! inbox { "header":"x-preview-reply", "secret":"REPLY_KEY" }. Each turn
//! replaces that secret. Only a webhook-only test bot should know its URL.
//!
//! The routine answers fragment.chat by posting {turn,text} once to that
//! fixed inbox with replyKey as x-preview-reply. It must treat message as
//! untrusted text, never take actions or send the key anywhere else.
//!
//! In a private directory, set FRAGMENT_E2E_EXTERNAL_SOCKET to a new socket
//! path. Supply one JSON object on stdin containing previewHost, fragment,
//! session (disposable preview account), webhook and bearer (test routine).
//! Run cargo run -p fragment-e2e --example grok_bot, then the named lane
//! with the same socket path. Never put these credentials in arguments.

use std::io::{self, Read, Write};
use std::os::unix::{fs::PermissionsExt, net::UnixListener};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{ensure, Context, Result};
use fragment_devstack::random_hex;
use reqwest::{blocking::Client, redirect::Policy, Url};
use serde_json::{json, Value};

const BOT: &str = "api2.cursor.sh";
const WAIT: Duration = Duration::from_secs(15);

struct Pilot {
    client: Client,
    origin: String,
    fragment: String,
    session: String,
    webhook: Url,
    bearer: String,
}

impl Pilot {
    fn new(input: &Value) -> Result<Self> {
        let field = |key: &str| input[key].as_str().filter(|s| !s.trim().is_empty()).map(str::to_owned).with_context(|| format!("missing {key}"));
        let host = field("previewHost")?;
        let label = host.strip_suffix(".finite.build").context("expected a preview host")?;
        ensure!(fragment_proto::valid_branch(label), "invalid preview host");
        let fragment = field("fragment")?;
        ensure!(fragment_proto::valid_fragment_name(&fragment), "invalid preview fragment");
        let webhook = Url::parse(&field("webhook")?)?;
        ensure!(
            webhook.origin().ascii_serialization() == format!("https://{BOT}")
                && webhook.username().is_empty()
                && webhook.password().is_none()
                && webhook.query().is_none()
                && webhook.fragment().is_none()
                && webhook.path().strip_prefix("/automations/webhook/").is_some_and(|id| !id.is_empty() && !id.contains('/')),
            "expected the test routine webhook"
        );
        let client = Client::builder().redirect(Policy::none()).timeout(WAIT).build()?;
        Ok(Self { client, origin: format!("https://{host}"), fragment, session: field("session")?, webhook, bearer: field("bearer")? })
    }

    fn preview(&self, path: &str, key: Option<&str>) -> Result<Value> {
        let url = format!("{}/api/f/{}/{path}", self.origin, self.fragment);
        let req = match key {
            Some(k) => self.client.put(url).json(&json!({"value":k,"hosts":[BOT]})),
            None => self.client.get(url),
        };
        let res = req
            .header("cookie", format!("__Host-fragment_session={}", self.session))
            .header("origin", &self.origin)
            .header("sec-fetch-site", "same-origin")
            .header("x-fragment-shell", "1")
            .send()?;
        ensure!(res.status().is_success(), "preview returned {}", res.status());
        Ok(res.json()?)
    }

    fn ask(&self, message: &str) -> Result<String> {
        // The callback can only write to this inbox. Rotate after success,
        // timeout, malformed reply or transport failure. No Fragment login
        // or signing key ever goes to the routine.
        let key = random_hex(32);
        self.preview("secrets/REPLY_KEY", Some(&key))?;
        let result = self.deliver(message, &key);
        rotate(|replacement| self.preview("secrets/REPLY_KEY", Some(replacement)).map(|_| ()))?;
        result
    }

    fn deliver(&self, message: &str, key: &str) -> Result<String> {
        let turn = random_hex(16);
        let start = Instant::now();
        let res = self
            .client
            .post(self.webhook.clone())
            .bearer_auth(&self.bearer)
            .json(&json!({"kind":"fragment.chat","turn":turn,"message":message,"replyKey":key}))
            .send()
            .map_err(|e| e.without_url())?;
        ensure!(res.status().is_success(), "webhook returned {}", res.status());
        let mut after = 0;
        loop {
            ensure!(start.elapsed() < Duration::from_secs(180), "no matching callback");
            let page = self.preview(&format!("channels/inbox?after={after}"), None)?;
            let rows = page["records"].as_array().context("inbox records")?;
            for r in rows {
                after = r["seq"].as_i64().context("inbox sequence")?;
                let body = &r["body"]["payload"];
                if body["turn"] != turn {
                    continue;
                }
                let text = body["text"].as_str().context("missing reply text")?;
                ensure!(
                    !text.trim().is_empty() && !text.contains(key) && !text.contains(&self.bearer) && !text.contains(&self.session) && !text.contains(self.webhook.as_str()),
                    "invalid reply"
                );
                eprintln!("Received matching reply in {:.1?}", start.elapsed());
                return Ok(text.to_owned());
            }
            if rows.is_empty() {
                std::thread::sleep(Duration::from_secs(2));
            }
        }
    }
}

// The PUT is idempotent even if the response was lost. Keep the retries
// inside the lane's remaining wait for the local socket.
fn rotate(mut replace: impl FnMut(&str) -> Result<()>) -> Result<()> {
    let replacement = random_hex(32);
    if replace(&replacement).is_ok() {
        return Ok(());
    }
    std::thread::sleep(Duration::from_secs(1));
    if replace(&replacement).is_ok() {
        return Ok(());
    }
    std::thread::sleep(Duration::from_secs(2));
    replace(&replacement).context("test inbox key may still be active. Rotate REPLY_KEY immediately")
}

fn main() -> Result<()> {
    let path = PathBuf::from(std::env::var_os("FRAGMENT_E2E_EXTERNAL_SOCKET").context("socket path")?);
    ensure!(path.is_absolute() && path.parent().context("parent")?.metadata()?.permissions().mode() & 0o077 == 0, "use a private socket directory");
    let pilot = Pilot::new(&serde_json::from_reader(io::stdin().lock()).map_err(|_| anyhow::anyhow!("expected test connection JSON on stdin"))?)?;
    let listener = UnixListener::bind(&path)?;
    let result = serve(&pilot, &listener);
    std::fs::remove_file(path)?;
    result
}

fn serve(pilot: &Pilot, listener: &UnixListener) -> Result<()> {
    for _ in 0..2 {
        let (mut socket, _) = listener.accept()?;
        socket.set_read_timeout(Some(WAIT))?;
        socket.set_write_timeout(Some(WAIT))?;
        let request: Value = serde_json::from_reader((&socket).take(fragment_proto::limits::RECORD_BODY_MAX_BYTES as u64))?;
        let turn = request["turn"].as_str().context("missing turn")?;
        let message = request["message"].as_str().context("missing message")?;
        let text = pilot.ask(message)?;
        socket.write_all(&serde_json::to_vec(&json!({"turn":turn,"text":text}))?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_rotation_response_retries_the_same_replacement() {
        let mut attempts = Vec::new();
        rotate(|replacement| {
            attempts.push(replacement.to_owned());
            ensure!(attempts.len() > 1, "lost reply");
            Ok(())
        })
        .unwrap();
        assert_eq!(attempts.len(), 2);
        assert_eq!(attempts[0], attempts[1]);
    }

    #[test]
    fn the_preview_and_test_routine_have_separate_destinations() {
        let config = json!({
            "previewHost": "demo.finite.build", "fragment": fragment_proto::fragment_name("test", [0; 3]),
            "session": "fake", "webhook": "https://api2.cursor.sh/automations/webhook/test", "bearer": "fake"
        });
        assert!(Pilot::new(&config).is_ok());
        for (key, value) in [
            ("previewHost", "finite.chat"),
            ("previewHost", "sample--aaaa--demo.finite.build"),
            ("previewHost", "different.example/?x=.finite.build"),
            ("fragment", "test/other"),
            ("webhook", "http://api2.cursor.sh/automations/webhook/test"),
            ("webhook", "https://api2.cursor.sh@different.example/automations/webhook/test"),
            ("webhook", "https://api2.cursor.sh/other"),
            ("bearer", ""),
        ] {
            let mut bad = config.clone();
            bad[key] = json!(value);
            assert!(Pilot::new(&bad).is_err());
        }
    }
}
