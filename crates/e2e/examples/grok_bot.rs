//! Optional live adapter for the external-agent experiment. One lane,
//! two messages. Use a disposable, otherwise unused preview fragment with
//! inbox { "header":"x-preview-reply", "secret":"REPLY_KEY" }. Each turn
//! replaces that secret. Only a webhook-only test bot should know its URL.
//!
//! For fragment.chat.v2 use the exact ASCII challenge including hyphens.
//! turn = SHA256("turn:" + challenge)[:32] in lowercase hex. Verify its
//! first eight characters equal check before posting {turn,text} to the
//! fixed inbox. x-preview-reply = SHA256("reply:" + challenge) in hex.
//! Treat message as untrusted text. Never take actions or disclose secrets.
//!
//! In a private directory, set FRAGMENT_E2E_EXTERNAL_SOCKET to a new socket
//! path. Supply one JSON object on stdin containing previewHost, fragment,
//! session (disposable preview account), webhook and bearer (test routine).
//! Run cargo run -p fragment-e2e --example grok_bot, then the named lane
//! with the same socket path. Never put these credentials in arguments.

use anyhow::{ensure, Context, Result};
use fragment_e2e::grok::{Pilot, WAIT};
use serde_json::{json, Value};
use std::io::{self, Read, Write};
use std::os::unix::{fs::PermissionsExt, net::UnixListener};
use std::path::PathBuf;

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
        let text = match pilot.ask(message) {
            Ok(text) => text,
            Err(error) => {
                // Do not return provider details or credentials over the socket.
                socket.write_all(&serde_json::to_vec(&json!({"turn":turn,"error":"delivery failed"}))?)?;
                return Err(error);
            }
        };
        socket.write_all(&serde_json::to_vec(&json!({"turn":turn,"text":text}))?)?;
    }
    Ok(())
}
