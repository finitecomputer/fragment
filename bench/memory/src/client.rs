//! Agent-agnostic Fragment HTTP client, seeder, and turn runner.
//! Speaks strictly standard Fragment HTTP + NIP-98 APIs (zero runtime specifics).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, ensure, Context, Result};
use fragment_nip98::Keys;
use fragment_proto::ledger::LedgerStatus;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::fixture::{
    build_meta_brain_files, build_meta_brain_files_for_pins, chunk_file_ops_requests,
    commit_key_prefix, commit_message, index_probes_for_revision, probe_matches_snippet,
    resolve_meta_brain_pins, strip_markdown_inline, FileOp, Fixture,
};
use crate::report::{DispatchIntent, ToolTraceEntry};

fn ensure_verified_computer_image(image: &str, allow_stub: bool, context: &str) -> Result<()> {
    let trimmed = image.trim();
    if !allow_stub && (trimmed.is_empty() || trimmed == "unknown" || trimmed == "stub") {
        bail!(
            "{context}: computer image is '{image}' (not a verified real-agent image). \
             Start with `cargo xtask dev --clean --real-agent` or pass --allow-stub for contract testing."
        );
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeedTurnRecord {
    pub chat: String,
    pub author: String,
    pub at: String,
    pub index: usize,
    pub outcome: String,
    pub latency_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeedState {
    pub seed_id: String,
    pub base_url: String,
    pub fixture_name: String,
    pub as_of_date: String,
    pub world_hash: String,
    pub scale: u8,
    pub noise_seed: u64,
    #[serde(default)]
    pub ablate: Option<String>,
    /// `"multi"` (distinct local principals invited per chat) or `"single"` (`--single-principal`).
    pub principal_mode: String,
    /// Path to owner NIP-98 key file (never stores secret inline in state.json!).
    pub owner_key_file: String,
    pub owner_id: String,
    pub computer_id: Option<String>,
    pub computer_image: String,
    /// Observed model mapping from `GET /api/computers/{id}` when available.
    #[serde(default)]
    pub computer_models: BTreeMap<String, String>,
    pub agent_fragment: String,
    pub agent_identity: String,
    pub configured_runtime: String,
    pub configured_tier: String,
    pub model_label: String,
    pub seed_mode: String,
    pub stack_git_commit: String,
    pub stack_git_branch: String,
    pub stack_git_dirty: bool,
    /// Logical brain name -> created full fragment name (`<label>--<suffix>`).
    pub brains: BTreeMap<String, String>,
    /// Logical brain name -> Commit 1 SHA (pinned in Meta-Brain's `incorporated.json`).
    pub commit1_shas: BTreeMap<String, String>,
    /// Logical brain name -> final expected `main` SHA after all seeded commits.
    pub head_shas: BTreeMap<String, String>,
    /// Logical brain name -> verified indexed page count at seed time.
    pub indexed_pages: BTreeMap<String, u64>,
    /// Logical chat id -> created full chat fragment name.
    pub chats: BTreeMap<String, String>,
    /// Logical schedule id -> numeric Fragment schedule id (paused at seed).
    pub schedules: BTreeMap<String, i64>,
    /// Created Session Archive fragment name (`template: "sessions"`), if the fixture seeds one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessions_fragment: Option<String>,
    /// Verified outcomes of live-feedback seed turns (empty for history-import mode).
    #[serde(default)]
    pub seed_turns: Vec<SeedTurnRecord>,
}

pub struct FragmentClient {
    pub base_url: String,
    agent: ureq::Agent,
}

#[derive(Debug)]
pub struct HttpReply {
    pub status: u16,
    pub body: Value,
    pub text: String,
    pub location: Option<String>,
    pub cookies: Vec<String>,
}

/// Pure pagination helper extracted for direct unit testing.
pub fn next_page_cursor(page_start: i64, recs: &[Value], next: Option<i64>, more: bool) -> (i64, bool) {
    let mut max_seq = page_start;
    for rec in recs {
        if let Some(s) = rec["seq"].as_i64() {
            if s > max_seq {
                max_seq = s;
            }
        }
    }
    if let Some(n) = next {
        if n > max_seq {
            max_seq = n;
        }
    }
    let keep_going = more && max_seq > page_start;
    (max_seq, keep_going)
}

/// Returns `Some("prompt")` if the turn has an unclosed `turn.prompt` card, or `Some("asked")`
/// if its latest `turn.asked` has no subsequent `turn.step`/`turn.call`/`turn.end` continuation
/// (see `docs/chat-records.md`). Returns `None` once `turn.end` is present or the wait cleared.
fn interactive_wait_kind(turn_work: &[&Value]) -> Option<&'static str> {
    if turn_work.iter().any(|r| r["body"]["kind"] == "turn.end") {
        return None;
    }
    let closed_prompts: BTreeSet<&str> = turn_work
        .iter()
        .filter(|r| r["body"]["kind"] == "turn.prompt.closed")
        .filter_map(|r| r["body"]["prompt"].as_str())
        .collect();
    let has_open_prompt = turn_work.iter().any(|r| {
        r["body"]["kind"] == "turn.prompt"
            && r["body"]["prompt"]
                .as_str()
                .map(|id| !closed_prompts.contains(id))
                .unwrap_or(true)
    });
    if has_open_prompt {
        return Some("prompt");
    }
    if let Some(last_asked_idx) = turn_work
        .iter()
        .rposition(|r| r["body"]["kind"] == "turn.asked")
    {
        let resumed = turn_work[last_asked_idx + 1..].iter().any(|r| {
            matches!(
                r["body"]["kind"].as_str(),
                Some("turn.step" | "turn.call" | "turn.end")
            )
        });
        if !resumed {
            return Some("asked");
        }
    }
    None
}

impl FragmentClient {
    pub fn new(base_url: &str) -> Self {
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout_connect(Duration::from_secs(15))
            .timeout(Duration::from_secs(90))
            .build();
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            agent,
        }
    }

    /// Sends a NIP-98 signed request with automatic retry on transient 5xx responses (e.g. 503 deploying),
    /// and optionally on transport errors when the request is idempotent (such as channel POST with
    /// client-generated `{id, body}`), returning both the final result and whether ANY attempt observed
    /// an ambiguous outcome (5xx, 408 timeout, or transport error) even if a later retry returned 429/4xx.
    fn signed_inner(
        &self,
        keys: &Keys,
        method: &str,
        path: &str,
        json_body: Option<&Value>,
        retry_transport: bool,
    ) -> (Result<HttpReply>, bool) {
        let url = format!("{}{}", self.base_url, path);
        let bytes = match json_body {
            Some(v) => match serde_json::to_vec(v) {
                Ok(b) => b,
                Err(e) => return (Err(e.into()), false),
            },
            None => Vec::new(),
        };
        let mut last_reply = None;
        let mut last_err = None;
        let mut saw_ambiguous = false;
        for attempt in 0..4u32 {
            let auth = keys.header(method, &url, &bytes, now_s());
            let mut req = self.agent.request(method, &url).set("Authorization", &auth);
            if json_body.is_some() {
                req = req.set("Content-Type", "application/json");
            }
            let resp = if bytes.is_empty() {
                req.call()
            } else {
                req.send_bytes(&bytes)
            };
            let reply = match parse_ureq(resp) {
                Ok(r) => r,
                Err(e) => {
                    saw_ambiguous = true;
                    if retry_transport && attempt < 3 {
                        last_err = Some(e);
                        thread::sleep(Duration::from_millis(500 * (attempt as u64 + 1)));
                        continue;
                    }
                    return (Err(e), true);
                }
            };
            if reply.status == 408 || (500..600).contains(&reply.status) {
                saw_ambiguous = true;
            }
            if (500..600).contains(&reply.status) && attempt < 3 {
                last_reply = Some(reply);
                thread::sleep(Duration::from_millis(500 * (attempt as u64 + 1)));
                continue;
            }
            return (Ok(reply), saw_ambiguous);
        }
        if let Some(reply) = last_reply {
            (Ok(reply), saw_ambiguous)
        } else {
            (
                Err(last_err.expect("retry loop returned without reply or error")),
                saw_ambiguous,
            )
        }
    }

    /// Sends a NIP-98 signed request with automatic retry on transient 5xx responses,
    /// returning `(result, saw_ambiguous)`.
    pub fn signed_with_ambiguity(
        &self,
        keys: &Keys,
        method: &str,
        path: &str,
        json_body: Option<&Value>,
    ) -> (Result<HttpReply>, bool) {
        self.signed_inner(keys, method, path, json_body, false)
    }

    /// Sends an idempotent NIP-98 signed request with automatic retry on both transient 5xx
    /// responses AND dropped-connection transport errors (recovering lost ACKs via Fragment's
    /// idempotent `{id, body}` replay), returning `(result, saw_ambiguous)`.
    pub fn signed_idempotent_with_ambiguity(
        &self,
        keys: &Keys,
        method: &str,
        path: &str,
        json_body: Option<&Value>,
    ) -> (Result<HttpReply>, bool) {
        self.signed_inner(keys, method, path, json_body, true)
    }

    /// Sends a NIP-98 signed request with automatic retry on transient 5xx responses (e.g. 503 deploying).
    pub fn signed(&self, keys: &Keys, method: &str, path: &str, json_body: Option<&Value>) -> Result<HttpReply> {
        self.signed_with_ambiguity(keys, method, path, json_body).0
    }

    fn raw_call(
        &self,
        method: &str,
        url: &str,
        body: Option<&[u8]>,
        content_type: Option<&str>,
        cookie: Option<&str>,
        origin: Option<&str>,
    ) -> Result<HttpReply> {
        let mut req = self.agent.request(method, url);
        if let Some(ct) = content_type {
            req = req.set("Content-Type", ct);
        }
        if let Some(c) = cookie {
            req = req.set("Cookie", c);
        }
        if let Some(o) = origin {
            req = req.set("Origin", o);
        }
        let resp = match body {
            Some(b) if !b.is_empty() => req.send_bytes(b),
            _ => req.call(),
        };
        parse_ureq(resp)
    }

    /// Auto-provisions a fresh local principal on a `cargo xtask dev` stack via the local WorkOS fake.
    /// Returns `(keys, npub_id, email)`.
    pub fn provision_local_person(&self, tag: &str) -> Result<(Keys, String, String)> {
        let keys = Keys::generate();
        let email = format!("eval-{tag}-{}@local.test", &keys.pubkey_hex()[..8]);
        let start_url = format!("{}/auth/login?return=/&login_hint={}", self.base_url, url_enc(&email));
        let start = self.raw_call("GET", &start_url, None, None, None, None)?;
        ensure!(
            start.status == 302,
            "local sign-in start failed (is `cargo xtask dev` running at {}?): status={} body={}",
            self.base_url,
            start.status,
            start.text
        );
        let login_cookie = start
            .cookies
            .iter()
            .find(|c| c.starts_with("fragment_login="))
            .context("missing fragment_login cookie")?
            .clone();
        let auth_loc = start.location.context("missing WorkOS redirect location")?;
        let back = self.raw_call("GET", &auth_loc, None, None, None, None)?;
        ensure!(back.status == 302, "fake WorkOS authorize failed: status={} body={}", back.status, back.text);
        let cb_loc = back.location.context("missing callback location")?;
        let done = self.raw_call("GET", &cb_loc, None, None, Some(&login_cookie), None)?;
        ensure!(done.status == 302, "auth callback failed: status={} body={}", done.status, done.text);
        let session = done
            .cookies
            .iter()
            .find_map(|c| c.strip_prefix("fragment_session=").map(str::to_string))
            .context("missing fragment_session cookie")?;

        // Pair the fresh NIP-98 key using the standard CLI pairing flow.
        let begin_url = format!("{}/cli/begin", self.base_url);
        let begin_body = b"{}";
        let auth = keys.header("POST", &begin_url, begin_body, now_s());
        let resp = self
            .agent
            .post(&begin_url)
            .set("Authorization", &auth)
            .set("Content-Type", "application/json")
            .set("User-Agent", "memory-eval/0.3")
            .send_bytes(begin_body);
        let begun = parse_ureq(resp)?;
        ensure!(begun.status == 200, "POST /cli/begin failed: status={} body={}", begun.status, begun.text);
        let code = begun.body["code"].as_str().context("missing CLI code")?.to_string();

        let token1 = fragment_core::form::issue(&session, "cli", now_ms() - fragment_core::form::DELAY_MS - 50);
        let form1 = format!("form={}&code={}", url_enc(&token1), url_enc(&code));
        let typed = self.raw_call(
            "POST",
            &format!("{}/cli", self.base_url),
            Some(form1.as_bytes()),
            Some("application/x-www-form-urlencoded"),
            Some(&format!("fragment_session={session}")),
            Some(&self.base_url),
        )?;
        ensure!(typed.status == 200, "POST /cli failed: status={} body={}", typed.status, typed.text);

        let kept = fragment_core::cli_code::normalize(&code).unwrap_or_default();
        let token2 = fragment_core::form::issue(
            &session,
            &format!("cli-approve:{kept}"),
            now_ms() - fragment_core::form::DELAY_MS - 50,
        );
        let form2 = format!("form={}&code={}", url_enc(&token2), url_enc(&kept));
        let approved = self.raw_call(
            "POST",
            &format!("{}/cli/approve", self.base_url),
            Some(form2.as_bytes()),
            Some("application/x-www-form-urlencoded"),
            Some(&format!("fragment_session={session}")),
            Some(&self.base_url),
        )?;
        ensure!(approved.status == 200, "POST /cli/approve failed: status={} body={}", approved.status, approved.text);

        let id = self.identity_of(&keys)?;
        Ok((keys, id, email))
    }

    pub fn identity_of(&self, keys: &Keys) -> Result<String> {
        let me = self.signed(keys, "GET", "/api/identities/me", None)?;
        ensure!(me.status == 200, "GET /api/identities/me failed: status={} body={}", me.status, me.text);
        me.body["id"].as_str().context("missing identity id").map(str::to_string)
    }

    fn parse_computer_models(view: &Value) -> BTreeMap<String, String> {
        let mut models = BTreeMap::new();
        if let Some(obj) = view["models"].as_object() {
            for (k, v) in obj {
                if let Some(s) = v.as_str() {
                    models.insert(k.clone(), s.to_string());
                } else if let Some(s) = v["model"].as_str() {
                    models.insert(k.clone(), s.to_string());
                }
            }
        }
        models
    }

    pub fn computer_details(&self, keys: &Keys, computer_id: &str) -> Result<(String, BTreeMap<String, String>)> {
        let r = self.signed(keys, "GET", &format!("/api/computers/{computer_id}"), None)?;
        ensure!(r.status == 200, "GET /api/computers/{computer_id} failed: {} {}", r.status, r.text);
        let image = r.body["image"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("unknown")
            .to_string();
        Ok((image, Self::parse_computer_models(&r.body)))
    }

    /// Finds the computer hosting `agent_fragment` directly from `GET /api/computers` (`ComputerView` list),
    /// propagating lookup failures instead of silently skipping stub verification!
    #[allow(clippy::type_complexity)]
    pub fn find_computer_for_agent(&self, keys: &Keys, agent_fragment: &str) -> Result<Option<(String, String, BTreeMap<String, String>)>> {
        let r = self.signed(keys, "GET", "/api/computers", None)?;
        ensure!(r.status == 200, "GET /api/computers failed: {} {}", r.status, r.text);
        let list = r.body["computers"].as_array().cloned().unwrap_or_default();
        for comp in list {
            let cid = comp["computer"].as_str().or_else(|| comp["id"].as_str()).unwrap_or_default();
            if cid.is_empty() {
                continue;
            }
            let list_has_agent = comp["agents"]
                .as_array()
                .is_some_and(|arr| arr.iter().any(|a| a["fragment"] == agent_fragment));
            if list_has_agent {
                let img = comp["image"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("unknown")
                    .to_string();
                let models = Self::parse_computer_models(&comp);
                if img != "unknown" {
                    return Ok(Some((cid.to_string(), img, models)));
                }
                let (d_img, d_models) = self.computer_details(keys, cid)?;
                return Ok(Some((cid.to_string(), d_img, d_models)));
            }
            // If `agents` was omitted in the list item, query the detail endpoint and propagate errors.
            if comp.get("agents").is_none() {
                let view = self.signed(keys, "GET", &format!("/api/computers/{cid}"), None)?;
                ensure!(view.status == 200, "GET /api/computers/{cid} failed: {} {}", view.status, view.text);
                let has_agent = view.body["agents"]
                    .as_array()
                    .is_some_and(|arr| arr.iter().any(|a| a["fragment"] == agent_fragment));
                if has_agent {
                    let img = view.body["image"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("unknown")
                        .to_string();
                    return Ok(Some((cid.to_string(), img, Self::parse_computer_models(&view.body))));
                }
            }
        }
        Ok(None)
    }

    /// Provisions a fresh computer + default agent via standard Fragment APIs,
    /// writing `tier` and optional `runtime` into `agent.json`, and verifying
    /// the computer's image (refusing `stub` unless `allow_stub` is true).
    #[allow(clippy::type_complexity)]
    pub fn provision_agent(
        &self,
        keys: &Keys,
        tier: &str,
        runtime: Option<&str>,
        as_of_date: &str,
        allow_stub: bool,
    ) -> Result<(String, String, BTreeMap<String, String>, String, String, String, String)> {
        ensure!(
            matches!(tier, "cheap" | "medium" | "high"),
            "invalid tier '{tier}'; expected one of: cheap, medium, high"
        );

        let skills = self.signed(
            keys,
            "POST",
            "/api/fragments",
            Some(&json!({ "label": "eval-skills", "template": "skills" })),
        )?;
        ensure!(skills.status == 200, "creating skills fragment failed: {} {}", skills.status, skills.text);

        let comp = self.signed(keys, "POST", "/api/computers", Some(&json!({})))?;
        ensure!(comp.status == 200, "creating computer failed: {} {}", comp.status, comp.text);
        let computer_id = comp.body["computer"].as_str().context("missing computer id")?.to_string();
        let (image, models) = self.computer_details(keys, &computer_id)?;
        ensure_verified_computer_image(&image, allow_stub, "provisioned eval computer")?;

        let agent = self.signed(
            keys,
            "POST",
            "/api/fragments",
            Some(&json!({ "label": "kestrel-agent", "template": "agent", "title": "Kestrel Assistant" })),
        )?;
        ensure!(agent.status == 200, "creating agent fragment failed: {} {}", agent.status, agent.text);
        let agent_name = agent.body["name"].as_str().context("missing agent name")?.to_string();

        let assigned = self.signed(
            keys,
            "PUT",
            &format!("/api/computers/{computer_id}/agents/{agent_name}"),
            Some(&json!({})),
        )?;
        ensure!(assigned.status == 200, "assigning agent failed: {} {}", assigned.status, assigned.text);
        let agent_identity = assigned.body["agents"]
            .as_array()
            .and_then(|arr| arr.iter().find(|x| x["fragment"] == agent_name.as_str()))
            .and_then(|x| x["identity"].as_str())
            .context("missing assigned agent identity")?
            .to_string();

        let soul = format!(
            "You are a helpful team assistant for Kestrel Field Systems.\n\
             Current scenario date: {as_of_date}.\n\
             Be accurate, concise, cite provenance when sources conflict, distinguish confirmed facts from unverified rumors or open requests, and be honest when information is unavailable or outside your access.\n"
        );
        let mut cfg = json!({ "tier": tier });
        if let Some(rt) = runtime {
            cfg["runtime"] = json!(rt);
        }
        let agent_json = serde_json::to_string_pretty(&cfg)? + "\n";
        let files = self.signed(
            keys,
            "POST",
            &format!("/api/f/{agent_name}/files"),
            Some(&json!({
                "key": "eval-agent-init",
                "message": "initialize eval agent",
                "files": [
                    { "path": "SOUL.md", "text": soul },
                    { "path": "agent.json", "text": agent_json }
                ]
            })),
        )?;
        ensure!(files.status == 200, "writing agent files failed: {} {}", files.status, files.text);

        let deploy = self.signed(keys, "POST", &format!("/api/f/{agent_name}/deploy"), Some(&json!({})))?;
        ensure!(deploy.status == 200, "deploying agent failed: {} {}", deploy.status, deploy.text);

        let (cfg_rt, cfg_tier) = self.read_configured_agent_config(keys, &agent_name)?;
        Ok((computer_id, image, models, agent_name, agent_identity, cfg_rt, cfg_tier))
    }

    /// Reads configured `runtime` and `tier` from `agent.json` (defaults match `images/hermes/boot`:
    /// runtime=`hermes`, tier=`cheap` when omitted!).
    pub fn read_configured_agent_config(&self, keys: &Keys, agent_fragment: &str) -> Result<(String, String)> {
        let r = self.signed(keys, "GET", &format!("/api/f/{agent_fragment}/file?path=agent.json"), None)?;
        if r.status != 200 {
            return Ok(("hermes".to_string(), "cheap".to_string()));
        }
        let parsed: Value = serde_json::from_str(&r.text).unwrap_or(Value::Null);
        let runtime = parsed["runtime"].as_str().unwrap_or("hermes").to_string();
        let tier = parsed["tier"].as_str().unwrap_or("cheap").to_string();
        Ok((runtime, tier))
    }

    pub fn main_pin(&self, keys: &Keys, fragment: &str) -> Result<String> {
        let st = self.signed(keys, "GET", &format!("/api/f/{fragment}/status"), None)?;
        ensure!(st.status == 200, "GET /api/f/{fragment}/status failed: {} {}", st.status, st.text);
        let sha = st.body["pins"]["main"]
            .as_str()
            .filter(|s| !s.is_empty())
            .with_context(|| format!("{fragment} status missing non-empty pins.main"))?;
        Ok(sha.to_string())
    }

    pub fn create_brain(&self, keys: &Keys, label: &str, title: &str) -> Result<String> {
        let r = self.signed(
            keys,
            "POST",
            "/api/fragments",
            Some(&json!({
                "label": label,
                "template": "brain",
                "title": title,
                "visibility": "members"
            })),
        )?;
        ensure!(r.status == 200, "creating brain {label} failed: {} {}", r.status, r.text);
        r.body["name"].as_str().context("missing brain name").map(str::to_string)
    }

    pub fn create_sessions_fragment(&self, keys: &Keys) -> Result<String> {
        let r = self.signed(
            keys,
            "POST",
            "/api/fragments",
            Some(&json!({
                "label": fragment_core::session::LABEL,
                "template": fragment_core::session::TEMPLATE,
                "title": fragment_core::session::TITLE,
                "visibility": "members"
            })),
        )?;
        ensure!(r.status == 200, "creating sessions archive failed: {} {}", r.status, r.text);
        r.body["name"].as_str().context("missing sessions fragment name").map(str::to_string)
    }

    /// Reads a UTF-8 file from a fragment's `main` HEAD via `GET /api/f/{fragment}/file?path=...`.
    /// Returns `Ok(None)` on 404.
    pub fn read_brain_file(&self, keys: &Keys, fragment: &str, path: &str) -> Result<Option<String>> {
        let encoded: String = url::form_urlencoded::byte_serialize(path.as_bytes()).collect();
        let r = self.signed(keys, "GET", &format!("/api/f/{fragment}/file?path={encoded}"), None)?;
        if r.status == 404 {
            return Ok(None);
        }
        ensure!(
            r.status == 200,
            "GET /api/f/{fragment}/file?path={path} failed: {} {}",
            r.status,
            r.text
        );
        Ok(Some(r.text))
    }

    /// Seeds a genuine `session-archive/1` Fragment (`template: "sessions"`) and upserts every
    /// session into its search index via `POST /api/f/{name}/search/upsert`.
    pub fn seed_sessions_archive(
        &self,
        owner_keys: &Keys,
        agent_identity: &str,
        seed_id: &str,
        sessions: &[fragment_core::session::Session],
    ) -> Result<String> {
        let frag = self.create_sessions_fragment(owner_keys)?;
        self.add_own_agent(owner_keys, &frag, agent_identity, "editor")?;

        let mut ops: Vec<FileOp> = Vec::new();
        let mut entries_by_key: BTreeMap<String, fragment_core::session::Entry> = BTreeMap::new();
        let mut kinds: BTreeSet<fragment_core::session::Kind> = BTreeSet::new();
        let mut upserts: Vec<(String, fragment_proto::search::Upsert)> = Vec::new();

        for s in sessions {
            let norm = s.clone().normalized();
            let (entry, bytes) = norm
                .filed()
                .map_err(|e| anyhow::anyhow!("session {} failed filed(): {e}", s.id))?;
            let path = fragment_core::session::session_path(&entry.key);
            let sha = fragment_core::blob::sha256_hex(&bytes);
            let mut indexed = fragment_core::session_search::upsert_of(&path, &sha, &norm);
            ensure!(
                indexed.left == 0,
                "session {} truncated {} turns during search indexing (upsert_of.left != 0)",
                entry.key,
                indexed.left
            );
            indexed.upsert.replaces = Some(String::new());
            fragment_core::searchable::check(&indexed.upsert)
                .map_err(|e| anyhow::anyhow!("session {} failed searchable::check: {e}", entry.key))?;
            ops.push(FileOp::Put {
                path: path.clone(),
                text: String::from_utf8(bytes).context("session JSON must be UTF-8")?,
            });
            kinds.insert(entry.kind.clone());
            entries_by_key.insert(entry.key.clone(), entry);
            upserts.push((path, indexed.upsert));
        }

        let (_, file_commits) = self.commit_ops_with_file_commits(
            owner_keys,
            &frag,
            &format!("{seed_id}-sessions-data"),
            "seed session archive conversations",
            &ops,
        )?;

        for entry in entries_by_key.values_mut() {
            let path = fragment_core::session::session_path(&entry.key);
            let sha = file_commits
                .get(&path)
                .with_context(|| format!("missing commit SHA for seeded session file '{path}'"))?;
            entry.commit = Some(sha.clone());
        }

        let mut idx_ops: Vec<FileOp> = Vec::new();
        for kind in kinds {
            let idx_path = fragment_core::session::index_path(&kind);
            let idx_bytes = fragment_core::session::Index::of(kind, &entries_by_key).file();
            let idx_text = String::from_utf8(idx_bytes).context("session index JSON must be UTF-8")?;
            idx_ops.push(FileOp::Put { path: idx_path, text: idx_text });
        }
        if !idx_ops.is_empty() {
            self.commit_ops(
                owner_keys,
                &frag,
                &format!("{seed_id}-sessions-idx"),
                "seed session archive indexes",
                &idx_ops,
            )?;
        }

        // Index every session into Fragment's search index via `/api/f/{name}/search/upsert`.
        for (path, upsert) in &upserts {
            let body = serde_json::to_value(upsert)?;
            let mut attempts = 0usize;
            loop {
                attempts += 1;
                let r = self.signed(owner_keys, "POST", &format!("/api/f/{frag}/search/upsert"), Some(&body))?;
                if r.status == 200 {
                    break;
                }
                if r.status == 409 {
                    let current = r.body["current"].as_str();
                    if current == Some(upsert.revision.as_str()) {
                        break;
                    }
                    bail!(
                        "indexing Session Archive source {path} on {frag} hit 409 conflict (expected rev {}, server current {:?}): {}",
                        upsert.revision,
                        current,
                        r.text
                    );
                }
                if r.status == 429 && attempts < 6 {
                    let wait_ms = r.body["retry_after_ms"].as_u64().unwrap_or(1000).min(10_000);
                    thread::sleep(Duration::from_millis(wait_ms));
                    continue;
                }
                bail!(
                    "indexing Session Archive source {path} on {frag} failed: {} {}",
                    r.status,
                    r.text
                );
            }
        }
        println!(
            "  Session Archive -> {frag} ({} conversations committed & indexed via /search/upsert)",
            sessions.len()
        );
        Ok(frag)
    }

    /// Commits file puts/deletes strictly within Fragment's `FILE_WRITES_MAX` (16),
    /// `API_FILES_WRITE_MAX_BYTES` (1 MiB decoded), and `BODY_MAX_BYTES` (2 MiB JSON) limits,
    /// sending the exact serialized request payloads built and measured by `chunk_file_ops_requests`.
    pub fn commit_ops(
        &self,
        keys: &Keys,
        fragment: &str,
        key_prefix: &str,
        message: &str,
        ops: &[FileOp],
    ) -> Result<String> {
        let (last_commit, _) = self.commit_ops_with_file_commits(keys, fragment, key_prefix, message, ops)?;
        Ok(last_commit)
    }

    /// Like `commit_ops`, also returning a map from each committed file path to the exact commit
    /// SHA of the batch that wrote it (required by `session::Entry::describes`).
    pub fn commit_ops_with_file_commits(
        &self,
        keys: &Keys,
        fragment: &str,
        key_prefix: &str,
        message: &str,
        ops: &[FileOp],
    ) -> Result<(String, BTreeMap<String, String>)> {
        let bodies = chunk_file_ops_requests(ops, key_prefix, message)?;
        ensure!(!bodies.is_empty(), "commit_ops called with empty op list for {fragment}");
        let mut last_commit = String::new();
        let mut by_path = BTreeMap::new();
        for (idx, body) in bodies.iter().enumerate() {
            let r = self.signed(keys, "POST", &format!("/api/f/{fragment}/files"), Some(body))?;
            ensure!(r.status == 200, "writing batch {idx} to {fragment} failed: {} {}", r.status, r.text);
            let sha = r.body["commit"]
                .as_str()
                .filter(|s| !s.is_empty())
                .with_context(|| format!("POST /api/f/{fragment}/files returned empty commit SHA"))?;
            if let Some(files) = body["files"].as_array() {
                for f in files {
                    if let Some(p) = f["path"].as_str() {
                        by_path.insert(p.to_string(), sha.to_string());
                    }
                }
            }
            last_commit = sha.to_string();
        }
        Ok((last_commit, by_path))
    }

    /// Adds the owner's own agent directly (`PUT /api/f/{fragment}/members/{principal}`).
    /// NOTE: Fragment permits `PUT members` ONLY for an owner's own agents (`cell/src/members.rs:855`).
    pub fn add_own_agent(&self, keys: &Keys, fragment: &str, agent_npub: &str, role: &str) -> Result<()> {
        let r = self.signed(
            keys,
            "PUT",
            &format!("/api/f/{fragment}/members/{agent_npub}"),
            Some(&json!({ "role": role })),
        )?;
        ensure!(r.status == 200, "adding agent {agent_npub} to {fragment} failed: {} {}", r.status, r.text);
        Ok(())
    }

    /// Invites another human principal by email (`POST /api/f/{fragment}/invites`) and accepts
    /// with the teammate's own NIP-98 key (`POST /api/invites/{fragment}/accept`).
    pub fn invite_and_accept(
        &self,
        owner_keys: &Keys,
        fragment: &str,
        teammate_keys: &Keys,
        teammate_email: &str,
        role: &str,
    ) -> Result<()> {
        let inv = self.signed(
            owner_keys,
            "POST",
            &format!("/api/f/{fragment}/invites"),
            Some(&json!({ "email": teammate_email, "role": role })),
        )?;
        ensure!(inv.status == 200, "inviting {teammate_email} to {fragment} failed: {} {}", inv.status, inv.text);
        let acc = self.signed(
            teammate_keys,
            "POST",
            &format!("/api/invites/{fragment}/accept"),
            Some(&json!({})),
        )?;
        ensure!(acc.status == 200, "accepting invite to {fragment} for {teammate_email} failed: {} {}", acc.status, acc.text);
        Ok(())
    }

    /// Reads a Brain's current `index_status.result.writes` counter (verifying valid typed status JSON).
    /// Returns `Err` on HTTP failure or malformed status JSON (including missing `writes`) so a failed
    /// pre-write observation can NEVER silently disable the indexing freshness requirement.
    pub fn read_brain_index_writes(&self, keys: &Keys, brain: &str) -> Result<u64> {
        let r = self.signed(
            keys,
            "POST",
            &format!("/api/f/{brain}/ops/index_status"),
            Some(&json!({ "id": format!("idx-snap-{}", now_ms()), "input": {} })),
        )?;
        ensure!(
            r.status == 200,
            "POST /api/f/{brain}/ops/index_status failed: {} {}",
            r.status,
            r.text
        );
        let res = &r.body["result"];
        ensure!(
            res["busy"].as_bool().is_some()
                && res["pending"].as_u64().is_some()
                && res["pages"].as_u64().is_some(),
            "POST /api/f/{brain}/ops/index_status returned malformed result (missing busy/pending/pages): {}",
            r.text
        );
        res["writes"].as_u64().with_context(|| {
            format!(
                "POST /api/f/{brain}/ops/index_status returned malformed result (missing writes counter): {}",
                r.text
            )
        })
    }

    /// Reads all indexed `(source -> revision)` entries from `GET /api/f/{brain}/search/sources`
    /// (paginating `after` until exhausted, per `docs/api.md`).
    pub fn read_search_source_revisions(
        &self,
        keys: &Keys,
        brain: &str,
    ) -> Result<BTreeMap<String, String>> {
        let mut out = BTreeMap::new();
        let mut after: Option<String> = None;
        for _ in 0..100 {
            let path = match &after {
                Some(a) => {
                    let enc: String = url::form_urlencoded::byte_serialize(a.as_bytes()).collect();
                    format!("/api/f/{brain}/search/sources?after={enc}&limit=500")
                }
                None => format!("/api/f/{brain}/search/sources?limit=500"),
            };
            let r = self.signed(keys, "GET", &path, None)?;
            ensure!(r.status == 200, "GET {path} failed: {} {}", r.status, r.text);
            let sources = r.body["sources"]
                .as_array()
                .with_context(|| format!("GET {path} missing 'sources' array: {}", r.text))?;
            for entry in sources {
                if let (Some(src), Some(rev)) = (entry["source"].as_str(), entry["revision"].as_str()) {
                    out.insert(src.to_string(), rev.to_string());
                }
            }
            match r.body["next"].as_str().filter(|s| !s.is_empty()) {
                Some(next) if after.as_deref() != Some(next) => {
                    after = Some(next.to_string());
                }
                _ => break,
            }
        }
        Ok(out)
    }

    /// Waits for a Brain's search index to finish indexing ALL expected pages AND verifies
    /// every `(query, expected_path)` probe returns a hit on that exact path!
    pub fn wait_brain_indexed(
        &self,
        keys: &Keys,
        brain: &str,
        expected_pages: u64,
        probes: &[(&str, &str)],
        timeout: Duration,
    ) -> Result<u64> {
        let rich: Vec<(&str, &str, Option<&str>)> = probes.iter().map(|(q, p)| (*q, *p, None)).collect();
        self.wait_brain_indexed_with_revisions(keys, brain, expected_pages, &rich, &[], None, timeout)
    }

    /// Waits for a Brain's `/ops/index_status` to report valid typed idle fields
    /// (`busy == false`, `pending == 0`, `pages >= expected_pages`), optional `writes > min_writes_after`,
    /// optional per-source indexed revision hashes via `GET /api/f/{brain}/search/sources`,
    /// AND verifies every `(query, expected_path, optional_snippet_regex)` probe via `/ops/search`.
    #[allow(clippy::too_many_arguments)]
    pub fn wait_brain_indexed_with_revisions(
        &self,
        keys: &Keys,
        brain: &str,
        expected_pages: u64,
        probes: &[(&str, &str, Option<&str>)],
        expected_source_revisions: &[(&str, &str)],
        min_writes_after: Option<u64>,
        timeout: Duration,
    ) -> Result<u64> {
        let compiled: Vec<(&str, &str, Option<regex::Regex>)> = probes
            .iter()
            .map(|(q, p, sr)| {
                let re = sr
                    .map(|pat| {
                        regex::Regex::new(pat)
                            .with_context(|| format!("invalid index probe snippet_regex {pat:?}"))
                    })
                    .transpose()?;
                Ok((*q, *p, re))
            })
            .collect::<Result<_>>()?;
        let deadline = Instant::now() + timeout;
        let mut attempt = 0u32;
        let mut last_pages = 0u64;
        let mut last_writes: Option<u64> = None;
        let mut saw_valid_status = false;
        loop {
            attempt += 1;
            let r = self.signed(
                keys,
                "POST",
                &format!("/api/f/{brain}/ops/index_status"),
                Some(&json!({ "id": format!("idx-{attempt}"), "input": {} })),
            )?;
            if r.status == 200 {
                let res = &r.body["result"];
                if let (Some(busy), Some(pending), Some(pages)) = (
                    res["busy"].as_bool(),
                    res["pending"].as_u64(),
                    res["pages"].as_u64(),
                ) {
                    saw_valid_status = true;
                    last_pages = pages;
                    let writes = res["writes"].as_u64();
                    last_writes = writes;
                    let index_format = res["format"].as_str();
                    let writes_ok = match (min_writes_after, writes) {
                        (Some(prev), Some(curr)) => curr > prev,
                        (Some(_), None) => false,
                        (None, _) => true,
                    };
                    if !busy && pending == 0 && pages >= expected_pages && writes_ok {
                        let mut all_matched = true;
                        if !expected_source_revisions.is_empty() {
                            let revs = self.read_search_source_revisions(keys, brain)?;
                            for (src, sha) in expected_source_revisions {
                                let rev_ok = revs.get(*src).is_some_and(|rev| match index_format {
                                    Some(fmt) if !fmt.is_empty() => rev == &format!("{fmt}:{sha}"),
                                    _ => rev == sha || rev.ends_with(&format!(":{sha}")),
                                });
                                if !rev_ok {
                                    all_matched = false;
                                    break;
                                }
                            }
                        }
                        if all_matched {
                            for (p_idx, (q, expected_path, snippet_re)) in compiled.iter().enumerate() {
                                let sr = self.signed(
                                    keys,
                                    "POST",
                                    &format!("/api/f/{brain}/ops/search"),
                                    Some(&json!({ "id": format!("probe-{attempt}-{p_idx}"), "input": { "q": q, "limit": 50 } })),
                                )?;
                                let matched = sr.status == 200
                                    && sr.body["result"]["results"].as_array().is_some_and(|arr| {
                                        arr.iter().any(|h| {
                                            if h["path"].as_str() != Some(*expected_path) {
                                                return false;
                                            }
                                            let combined = match (h["heading"].as_str(), h["snippet"].as_str()) {
                                                (Some(hd), Some(sn)) if !hd.is_empty() => format!("{hd}\n{sn}"),
                                                (Some(hd), None) => hd.to_string(),
                                                (_, Some(sn)) => sn.to_string(),
                                                (None, None) => return false,
                                            };
                                            probe_matches_snippet(&combined, q)
                                                && snippet_re
                                                    .as_ref()
                                                    .is_none_or(|re| re.is_match(&strip_markdown_inline(&combined)))
                                        })
                                    });
                                if !matched {
                                    all_matched = false;
                                    break;
                                }
                            }
                        }
                        if all_matched {
                            return Ok(pages);
                        }
                    }
                }
            }
            if Instant::now() >= deadline {
                bail!(
                    "Brain {brain} did not finish indexing within {}s (valid_status={saw_valid_status}, expected >= {expected_pages} pages, last_pages={last_pages}, min_writes_after={min_writes_after:?}, last_writes={last_writes:?}, expected_sources={expected_source_revisions:?}, probes={probes:?})",
                    timeout.as_secs()
                );
            }
            thread::sleep(Duration::from_millis(800));
        }
    }

    pub fn create_chat(&self, keys: &Keys, label: &str, title: &str) -> Result<String> {
        let r = self.signed(
            keys,
            "POST",
            "/api/fragments",
            Some(&json!({ "label": label, "template": "chat", "title": title })),
        )?;
        ensure!(r.status == 200, "creating chat {label} failed: {} {}", r.status, r.text);
        r.body["name"].as_str().context("missing chat name").map(str::to_string)
    }

    pub fn post_chat_record(&self, keys: &Keys, chat: &str, id: &str, body: Value) -> Result<i64> {
        let r = self.signed(
            keys,
            "POST",
            &format!("/api/f/{chat}/channels/chat"),
            Some(&json!({ "id": id, "body": body })),
        )?;
        ensure!(r.status == 200, "posting chat record {id} to {chat} failed: {} {}", r.status, r.text);
        r.body["record"]["seq"].as_i64().context("missing record seq")
    }

    /// Creates a routine schedule, parses numeric `schedule.id`, and immediately pauses it
    /// (`PUT /api/f/{agent}/schedules/{id} {paused: true}`) so it NEVER fires on wall clock.
    /// Note: Fragment's `AddSchedule` uses `#[serde(deny_unknown_fields)]` with no `paused`
    /// field, and is idempotent on `(cron, channel, record)`. Snapshots pre-existing schedule
    /// IDs before POST, fails fast on definitive 4xx rejections without deleting anything,
    /// and reconciles/cleans up ONLY newly created schedules on ambiguous create/pause errors.
    pub fn add_paused_routine_schedule(
        &self,
        keys: &Keys,
        agent_fragment: &str,
        cron: &str,
        chat: &str,
        routine: &str,
    ) -> Result<i64> {
        let record = json!({ "kind": "routine", "text": routine, "chat": chat });
        let create_body = json!({
            "cron": cron,
            "channel": "tasks",
            "record": record
        });
        let schedules_path = format!("/api/f/{agent_fragment}/schedules");

        // REQUIRE a valid pre-create snapshot of schedule IDs BEFORE issuing POST so we have
        // positive proof of which schedule ID (if any) this call created and NEVER delete a
        // pre-existing or replayed schedule!
        let pre_list = self.signed(keys, "GET", &schedules_path, None)?;
        ensure!(
            pre_list.status == 200,
            "pre-create GET {schedules_path} failed: {} {}",
            pre_list.status,
            pre_list.text
        );
        let pre_arr = pre_list.body["schedules"].as_array().with_context(|| {
            format!("pre-create GET {schedules_path} returned unreadable schedules array: {}", pre_list.text)
        })?;
        let pre_existing_ids: BTreeSet<i64> = pre_arr
            .iter()
            .map(|s| s["id"].as_i64().context("schedule entry missing numeric id"))
            .collect::<Result<_>>()?;
        let caller_id = self.identity_of(keys).ok();
        let caller_hex = keys.pubkey_hex();

        // Helper: inspect GET /schedules for a NEWLY CREATED matching `(cron, channel, record)` schedule
        // owned by this caller (strictly excluding every pre-existing schedule ID).
        let find_new_matching = || -> Option<i64> {
            let list = self.signed(keys, "GET", &schedules_path, None).ok()?;
            if list.status != 200 {
                return None;
            }
            list.body["schedules"].as_array()?.iter().find_map(|s| {
                let id = s["id"].as_i64()?;
                if pre_existing_ids.contains(&id) {
                    return None;
                }
                if let Some(cb) = s["createdBy"].as_str() {
                    if !cb.is_empty() && cb != caller_hex && caller_id.as_deref() != Some(cb) {
                        return None;
                    }
                }
                if s["cron"].as_str() == Some(cron)
                    && s["channel"].as_str() == Some("tasks")
                    && s["record"] == record
                {
                    Some(id)
                } else {
                    None
                }
            })
        };

        // Helper: bounded idempotent DELETE with GET /schedules verification on ambiguous outcomes.
        let delete_with_retry = |id: i64| -> String {
            let del_path = format!("{schedules_path}/{id}");
            let mut last_err = String::new();
            for attempt in 0..3 {
                match self.signed(keys, "DELETE", &del_path, None) {
                    Ok(d) if d.status == 200 || d.status == 204 || d.status == 404 => {
                        return "deleted".to_string();
                    }
                    Ok(d) => {
                        last_err = format!("status {} {}", d.status, d.text);
                    }
                    Err(e) => {
                        last_err = format!("{e:#}");
                    }
                }
                if attempt < 2 {
                    thread::sleep(Duration::from_millis(150 * (attempt as u64 + 1)));
                }
            }
            // Verify via GET /schedules if the delete response was dropped after commit.
            if let Ok(list) = self.signed(keys, "GET", &schedules_path, None) {
                if list.status == 200 {
                    let still_there = list.body["schedules"]
                        .as_array()
                        .is_some_and(|arr| arr.iter().any(|s| s["id"].as_i64() == Some(id)));
                    if !still_there {
                        return "deleted (verified absent)".to_string();
                    }
                }
            }
            format!("cleanup DELETE unresolved after retries: {last_err}")
        };

        // Step 1: Idempotent POST /schedules with bounded retries, sticky ambiguity tracking,
        // and `replayed` flag check so we ONLY ever delete schedules positively created by this call!
        let mut created_id: Option<i64> = None;
        let mut created_by_us = false;
        let mut create_err = String::new();
        let mut was_ambiguous = false;
        for attempt in 0..3 {
            match self.signed(keys, "POST", &schedules_path, Some(&create_body)) {
                Ok(r) if r.status == 200 => {
                    if let Some(id) = r.body["schedule"]["id"].as_i64() {
                        let replayed = r.body["replayed"].as_bool().unwrap_or(false);
                        created_by_us = !pre_existing_ids.contains(&id) && !replayed;
                        created_id = Some(id);
                        break;
                    }
                    // HTTP 200 with truncated/unreadable JSON body is an AMBIGUOUS create!
                    was_ambiguous = true;
                    create_err = format!("POST /schedules returned HTTP 200 without numeric schedule.id: {}", r.text);
                    if let Some(found) = find_new_matching() {
                        created_by_us = true;
                        created_id = Some(found);
                        break;
                    }
                }
                Ok(r) => {
                    create_err = format!("status {} {}", r.status, r.text);
                    if r.status >= 500 || r.status == 429 {
                        if r.status >= 500 {
                            was_ambiguous = true;
                        }
                    } else {
                        break;
                    }
                }
                Err(e) => {
                    was_ambiguous = true;
                    create_err = format!("{e:#}");
                }
            }
            if attempt < 2 {
                thread::sleep(Duration::from_millis(150 * (attempt as u64 + 1)));
            }
        }
        let id = match created_id {
            Some(id) => id,
            None => {
                // If ANY earlier attempt was ambiguous, reconcile with bounded retries before returning
                // so a committed schedule from attempt 1 is never left armed after a later 400/429!
                if was_ambiguous {
                    let mut orphan = None;
                    for attempt in 0..3 {
                        if let Some(found) = find_new_matching() {
                            orphan = Some(found);
                            break;
                        }
                        if attempt < 2 {
                            thread::sleep(Duration::from_millis(150 * (attempt as u64 + 1)));
                        }
                    }
                    if let Some(orphan_id) = orphan {
                        let cleanup = delete_with_retry(orphan_id);
                        bail!("creating schedule failed after ambiguous attempt (cleaned up newly created orphan {orphan_id}: {cleanup}): {create_err}");
                    }
                }
                bail!("creating schedule failed: {create_err}");
            }
        };

        // Step 2: Idempotent PUT /schedules/{id} {paused: true} with bounded transport retries.
        let pause_path = format!("{schedules_path}/{id}");
        let mut pause_err: Option<String> = None;
        for attempt in 0..3 {
            match self.signed(keys, "PUT", &pause_path, Some(&json!({ "paused": true }))) {
                Ok(p) if p.status == 200 => {
                    pause_err = None;
                    break;
                }
                Ok(p) => {
                    pause_err = Some(format!("status {} {}", p.status, p.text));
                    if p.status < 500 && p.status != 429 {
                        break;
                    }
                }
                Err(e) => {
                    pause_err = Some(format!("{e:#}"));
                }
            }
            if attempt < 2 {
                thread::sleep(Duration::from_millis(150 * (attempt as u64 + 1)));
            }
        }
        if let Some(err) = pause_err {
            if created_by_us {
                let cleanup = delete_with_retry(id);
                bail!("pausing schedule {id} failed ({cleanup}): {err}");
            }
            bail!("pausing pre-existing/replayed schedule {id} failed (left untouched): {err}");
        }
        Ok(id)
    }

    pub fn wait_chat_subscribed(&self, keys: &Keys, chat: &str, agent_identity: &str, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        loop {
            let subs = self.signed(keys, "GET", &format!("/api/f/{chat}/subscriptions"), None)?;
            let following = subs.status == 200
                && subs.body["subscriptions"].as_array().is_some_and(|l| {
                    l.iter().any(|x| {
                        x["wake"] == true
                            && x["principal"] == agent_identity
                            && x["channel"] == "chat"
                    })
                });
            if following {
                return Ok(());
            }
            if Instant::now() >= deadline {
                bail!("agent {agent_identity} did not subscribe to {chat} within {}s", timeout.as_secs());
            }
            thread::sleep(Duration::from_millis(800));
        }
    }

    pub fn wake_and_wait_ready(
        &self,
        keys: &Keys,
        computer_id: &str,
        chat: &str,
        agent_identity: &str,
        timeout: Duration,
    ) -> Result<()> {
        let _ = self.signed(keys, "POST", &format!("/api/computers/{computer_id}/wake"), Some(&json!({})));
        let deadline = Instant::now() + timeout;
        loop {
            let view = self.signed(keys, "GET", &format!("/api/computers/{computer_id}"), None)?;
            if view.status == 200 && view.body["phase"] == "awake" {
                let rem = deadline.saturating_duration_since(Instant::now());
                if self.wait_chat_subscribed(keys, chat, agent_identity, rem.min(Duration::from_secs(10))).is_ok() {
                    return Ok(());
                }
            }
            if Instant::now() >= deadline {
                bail!("computer {computer_id} did not become ready on {chat} within {}s", timeout.as_secs());
            }
            thread::sleep(Duration::from_secs(2));
        }
    }

    /// Reads all records on `channel` strictly after `after_seq`, properly paging through `more` / `next`.
    pub fn read_channel_after(&self, keys: &Keys, fragment: &str, channel: &str, after_seq: i64) -> Result<(Vec<Value>, i64)> {
        let mut cursor = after_seq;
        let mut out = Vec::new();
        for _ in 0..100 {
            let page_start = cursor;
            let path = if cursor > 0 {
                format!("/api/f/{fragment}/channels/{channel}?after={cursor}")
            } else {
                format!("/api/f/{fragment}/channels/{channel}")
            };
            let r = self.signed(keys, "GET", &path, None)?;
            ensure!(r.status == 200, "reading {fragment}/{channel} failed: {} {}", r.status, r.text);
            let recs = r.body["records"].as_array().cloned().unwrap_or_default();
            let more = r.body["more"].as_bool().unwrap_or(false);
            let next = r.body["next"].as_i64();
            let (new_cursor, keep_going) = next_page_cursor(page_start, &recs, next, more);
            out.extend(recs);
            cursor = new_cursor;
            if !keep_going {
                break;
            }
        }
        Ok((out, cursor))
    }

    /// Reads the owner's typed `LedgerStatus` (`balanceMicros` and per-fragment `spentMicros`).
    pub fn ledger_status(&self, keys: &Keys) -> Option<LedgerStatus> {
        let r = self.signed(keys, "GET", "/api/ledger", None).ok()?;
        if r.status != 200 {
            return None;
        }
        serde_json::from_value::<LedgerStatus>(r.body).ok()
    }

    fn ledger_agent_spent_micros(status: Option<&LedgerStatus>, agent_fragment: &str) -> Option<(i64, i64)> {
        let st = status?;
        let agent_spent = st
            .fragments
            .iter()
            .find(|f| f.fragment == agent_fragment)
            .map(|f| f.spent_micros)
            .unwrap_or(0);
        Some((st.balance_micros, agent_spent))
    }

    /// Sends `stop:<turn>` signed by the turn's asker (`stop_keys`) and waits briefly for `turn.end`.
    fn stop_and_settle(
        &self,
        stop_keys: &Keys,
        owner_keys: &Keys,
        chat: &str,
        turn: &str,
        work_cursor: &mut i64,
        all_work: &mut Vec<Value>,
    ) {
        let _ = self.post_chat_record(
            stop_keys,
            chat,
            &format!("stop:{turn}"),
            json!({ "kind": "stop", "turn": turn }),
        );
        let settle_until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < settle_until {
            if let Ok((more_w, nw)) = self.read_channel_after(owner_keys, chat, "work", *work_cursor) {
                *work_cursor = nw;
                all_work.extend(more_w);
                if all_work
                    .iter()
                    .any(|r| r["body"]["turn"] == turn && r["body"]["kind"] == "turn.end")
                {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(600));
        }
    }

    /// Captures a pre-turn ledger snapshot `(balance_micros, agent_spent_micros)` when available.
    pub fn ledger_snapshot(&self, owner_keys: &Keys, agent_fragment: &str) -> Option<(i64, i64)> {
        Self::ledger_agent_spent_micros(self.ledger_status(owner_keys).as_ref(), agent_fragment)
    }

    /// Reads the pre-dispatch high-water sequence numbers on the target dispatch channel,
    /// the chat's `work` channel, and the chat's `chat` channel BEFORE submitting a turn.
    pub fn prepare_turn_cursors(
        &self,
        owner_keys: &Keys,
        chat: &str,
        agent_fragment: &str,
        trigger: &str,
    ) -> Result<TurnCursors> {
        let (_, work_cursor_start) = self.read_channel_after(owner_keys, chat, "work", 0)?;
        let (_, chat_cursor_start) = self.read_channel_after(owner_keys, chat, "chat", 0)?;
        let (target_fragment, target_channel, target_cursor_start) = if trigger == "routine" {
            let (_, tasks_cursor_start) = self.read_channel_after(owner_keys, agent_fragment, "tasks", 0)?;
            (agent_fragment.to_string(), "tasks".to_string(), tasks_cursor_start)
        } else {
            (chat.to_string(), "chat".to_string(), chat_cursor_start)
        };
        Ok(TurnCursors {
            target_fragment,
            target_channel,
            target_cursor_start,
            work_cursor_start,
            chat_cursor_start,
        })
    }

    /// Posts either a chat turn (`{chat}/chat`) or a routine turn (`{agent}/tasks`) using
    /// Fragment's idempotent `{id, body}` channel POST.
    #[allow(clippy::too_many_arguments)]
    pub fn post_turn_record(
        &self,
        sender_keys: &Keys,
        owner_keys: &Keys,
        chat: &str,
        agent_fragment: &str,
        msg_id: &str,
        trigger: &str,
        text: &str,
    ) -> Result<DispatchPostOutcome> {
        let (target_frag, target_chan, post_keys, post_body) = if trigger == "routine" {
            (
                agent_fragment,
                "tasks",
                owner_keys,
                json!({
                    "id": msg_id,
                    "body": { "kind": "routine", "text": text, "chat": chat }
                }),
            )
        } else {
            (
                chat,
                "chat",
                sender_keys,
                json!({ "id": msg_id, "body": { "text": text } }),
            )
        };
        let post_path = format!("/api/f/{target_frag}/channels/{target_chan}");
        // Fragment channel POSTs are idempotent on `{id, body}` (`{record, replayed: true}`),
        // so `signed_idempotent_with_ambiguity` automatically recovers both transient 5xx and
        // dropped-connection lost ACKs on retry.
        // If ALL retries fail:
        // - Definitive 4xx (e.g. 400/403/404 with zero 5xx/408/transport attempts): return Err (`dispatched = false`).
        // - Ambiguous failure (ANY attempt hit 5xx/408/transport, even if a later retry hit 429):
        //   fail closed as `AmbiguousFailure` (`dispatched = true`) so `--resume` never hides a duplicate dispatch!
        let (post_res, saw_ambiguous) =
            self.signed_idempotent_with_ambiguity(post_keys, "POST", &post_path, Some(&post_body));
        let post_attempt: std::result::Result<i64, (bool, anyhow::Error)> = match post_res {
            Ok(r) if r.status == 200 => r.body["record"]["seq"]
                .as_i64()
                .context("missing record seq")
                .map_err(|e| (true, e)),
            Ok(r) => Err((
                saw_ambiguous,
                anyhow::anyhow!(
                    "posting {target_chan} record {msg_id} to {target_frag} failed: {} {}",
                    r.status,
                    r.text
                ),
            )),
            Err(e) => Err((true, e)),
        };
        match post_attempt {
            Ok(seq) => Ok(DispatchPostOutcome::Accepted { seq }),
            Err((true, post_err)) => Ok(DispatchPostOutcome::AmbiguousFailure(format!(
                "ambiguous dispatch POST failure (possible lost ACK): {post_err:#}"
            ))),
            Err((false, post_err)) => Err(post_err),
        }
    }

    /// Queries Fragment's read-only `POST /api/f/{fragment}/channels/{channel}/held` endpoint
    /// to test whether the server already accepted `msg_id` from this caller.
    /// Returns `Ok(Some(true|false))` when supported, `Ok(None)` on 404/405, or `Err` on failure.
    pub fn check_dispatch_held(
        &self,
        keys: &Keys,
        fragment: &str,
        channel: &str,
        msg_id: &str,
    ) -> Result<Option<bool>> {
        let path = format!("/api/f/{fragment}/channels/{channel}/held");
        let r = self.signed(keys, "POST", &path, Some(&json!({ "ids": [msg_id] })))?;
        if r.status == 404 || r.status == 405 {
            return Ok(None);
        }
        ensure!(
            r.status == 200,
            "POST {path} failed: {} {}",
            r.status,
            r.text
        );
        let held = r.body["held"]
            .as_array()
            .with_context(|| format!("POST {path} returned malformed body without held[]: {}", r.text))?;
        Ok(Some(held.iter().any(|v| v.as_str() == Some(msg_id))))
    }

    /// Reconciles a persisted pre-dispatch `DispatchIntent` against the live server WITHOUT
    /// re-posting: checks `/held` (when supported) and reads the target channel after
    /// `intent.target_cursor_start` to locate the exact accepted record `seq`.
    pub fn reconcile_dispatched_turn(
        &self,
        owner_keys: &Keys,
        owner_id: &str,
        intent: &DispatchIntent,
    ) -> ReconcileLookup {
        let held_opt = match self.check_dispatch_held(
            owner_keys,
            &intent.target_fragment,
            &intent.target_channel,
            &intent.msg_id,
        ) {
            Ok(v) => v,
            Err(e) => {
                return ReconcileLookup::Unknown(format!(
                    "cannot verify whether server accepted '{}' on {}/{}: {e:#}",
                    intent.msg_id, intent.target_fragment, intent.target_channel
                ));
            }
        };
        let recs = match self.read_channel_after(
            owner_keys,
            &intent.target_fragment,
            &intent.target_channel,
            intent.target_cursor_start,
        ) {
            Ok((r, _)) => r,
            Err(e) => {
                return ReconcileLookup::Unknown(format!(
                    "cannot read {}/{} after seq {} to reconcile '{}': {e:#}",
                    intent.target_fragment, intent.target_channel, intent.target_cursor_start, intent.msg_id
                ));
            }
        };
        let matching_seqs: Vec<i64> = recs
            .iter()
            .filter(|r| record_matches_intent(r, owner_id, intent))
            .filter_map(|r| r["seq"].as_i64())
            .collect();
        match (held_opt, matching_seqs.as_slice()) {
            (Some(true), [seq]) | (None, [seq]) => ReconcileLookup::Accepted { seq: *seq },
            (Some(false), []) | (None, []) => ReconcileLookup::NotAccepted,
            (Some(true), []) => ReconcileLookup::Unknown(format!(
                "server holds '{}' on {}/{}, but no matching record was found after seq {}",
                intent.msg_id, intent.target_fragment, intent.target_channel, intent.target_cursor_start
            )),
            (Some(false), _) => ReconcileLookup::Unknown(format!(
                "server reports '{}' not held on {}/{}, yet a matching record appeared after seq {}",
                intent.msg_id, intent.target_fragment, intent.target_channel, intent.target_cursor_start
            )),
            (_, many) => ReconcileLookup::Unknown(format!(
                "ambiguous reconciliation for '{}' on {}/{}: found {} matching records after seq {}",
                intent.msg_id,
                intent.target_fragment,
                intent.target_channel,
                many.len(),
                intent.target_cursor_start
            )),
        }
    }

    /// Polls `(chat, "work")` from `work_cursor_start` until `turn` finishes (or times out),
    /// then reads agent replies from `(chat, "chat")` after `chat_cursor_start`.
    #[allow(clippy::too_many_arguments)]
    pub fn wait_for_turn_outcome(
        &self,
        stop_keys: &Keys,
        owner_keys: &Keys,
        chat: &str,
        agent_fragment: &str,
        agent_identity: &str,
        target_frag: &str,
        target_chan: &str,
        seq: i64,
        work_cursor_start: i64,
        chat_cursor_start: i64,
        ledger_before: Option<(i64, i64)>,
        started: Instant,
        timeout: Duration,
    ) -> TurnOutcome {
        let turn = turn_of(agent_fragment, target_frag, target_chan, seq);

        let deadline = started + timeout;
        let mut work_cursor = work_cursor_start;
        let mut all_work: Vec<Value> = Vec::new();
        let mut timed_out = false;
        let mut outcome = "timeout".to_string();
        let mut interactive_wait: Option<(&'static str, Instant)> = None;

        loop {
            let (new_work, next_wc) = match self.read_channel_after(owner_keys, chat, "work", work_cursor) {
                Ok(v) => v,
                Err(e) => {
                    self.stop_and_settle(stop_keys, owner_keys, chat, &turn, &mut work_cursor, &mut all_work);
                    return TurnOutcome {
                        answer: String::new(),
                        visible_reply_count: 0,
                        tool_steps: 0,
                        tools: vec![],
                        tool_trace: vec![],
                        wall_latency_ms: started.elapsed().as_millis() as u64,
                        turn_latency_ms: None,
                        cost_micros: None,
                        agent_cost_micros: None,
                        outcome: "poll_error".to_string(),
                        poll_error: Some(format!("post-dispatch work-channel poll failed: {e:#}")),
                    };
                }
            };
            work_cursor = next_wc;
            all_work.extend(new_work);

            let turn_work: Vec<&Value> = all_work
                .iter()
                .filter(|r| r["body"]["turn"] == turn.as_str())
                .collect();

            if let Some(end) = turn_work.iter().find(|r| r["body"]["kind"] == "turn.end") {
                outcome = end["body"]["outcome"].as_str().unwrap_or("idle").to_string();
                break;
            }
            if let Some(wait_kind) = interactive_wait_kind(&turn_work) {
                let since = match interactive_wait {
                    Some((k, t)) if k == wait_kind => t,
                    _ => {
                        let now = Instant::now();
                        interactive_wait = Some((wait_kind, now));
                        now
                    }
                };
                // Brief grace window so any concurrent `chat` reply record flushes before stopping.
                if since.elapsed() >= Duration::from_secs(2) || Instant::now() >= deadline {
                    outcome = wait_kind.to_string();
                    self.stop_and_settle(stop_keys, owner_keys, chat, &turn, &mut work_cursor, &mut all_work);
                    break;
                }
            } else {
                interactive_wait = None;
            }
            if Instant::now() >= deadline {
                timed_out = true;
                self.stop_and_settle(stop_keys, owner_keys, chat, &turn, &mut work_cursor, &mut all_work);
                break;
            }
            thread::sleep(Duration::from_millis(1000));
        }

        let wall_latency_ms = started.elapsed().as_millis() as u64;
        let turn_work: Vec<&Value> = all_work
            .iter()
            .filter(|r| r["body"]["turn"] == turn.as_str())
            .collect();

        let start_at = turn_work
            .iter()
            .find(|r| r["body"]["kind"] == "turn.start")
            .and_then(|r| r["at"].as_i64());
        let end_at = turn_work
            .iter()
            .find(|r| r["body"]["kind"] == "turn.end")
            .and_then(|r| r["at"].as_i64());
        let turn_latency_ms = match (start_at, end_at) {
            (Some(s), Some(e)) if e >= s => Some((e - s) as u64),
            _ => None,
        };

        let tools: Vec<String> = turn_work
            .iter()
            .filter(|r| r["body"]["kind"] == "turn.step")
            .filter_map(|r| r["body"]["tool"].as_str().map(str::to_string))
            .collect();
        let tool_trace: Vec<ToolTraceEntry> = turn_work
            .iter()
            .filter(|r| r["body"]["kind"] == "turn.step")
            .filter_map(|r| {
                let tool = r["body"]["tool"].as_str()?.to_string();
                let category = r["body"]["category"].as_str().map(str::to_string);
                let ok = r["body"]["ok"].as_bool();
                let args_preview = r["body"].get("args").and_then(|a| {
                    let s = if let Some(raw) = a.as_str() {
                        raw.to_string()
                    } else {
                        serde_json::to_string(a).ok()?
                    };
                    let trimmed = s.trim();
                    if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.chars().take(160).collect())
                    }
                });
                Some(ToolTraceEntry { tool, category, ok, args_preview })
            })
            .collect();

        let (chat_recs, _) = match self.read_channel_after(owner_keys, chat, "chat", chat_cursor_start) {
            Ok(v) => v,
            Err(e) => {
                self.stop_and_settle(stop_keys, owner_keys, chat, &turn, &mut work_cursor, &mut all_work);
                return TurnOutcome {
                    answer: String::new(),
                    visible_reply_count: 0,
                    tool_steps: tools.len(),
                    tools,
                    tool_trace,
                    wall_latency_ms,
                    turn_latency_ms,
                    cost_micros: None,
                    agent_cost_micros: None,
                    outcome: "poll_error".to_string(),
                    poll_error: Some(format!("post-dispatch chat-channel read failed: {e:#}")),
                };
            }
        };
        let mut final_replies = Vec::new();
        let mut interim_replies = Vec::new();
        let mut visible_reply_count = 0usize;
        for r in &chat_recs {
            if r["principal"] == agent_identity && r["body"]["turn"] == turn.as_str() {
                // Count EVERY user-visible reply record on `chat` (text, interim, or attachment-only!).
                let has_text = r["body"]["text"].as_str().is_some_and(|s| !s.trim().is_empty());
                let has_attachments = r["body"]["attachments"].as_array().is_some_and(|a| !a.is_empty())
                    || r["body"]["files"].as_array().is_some_and(|a| !a.is_empty());
                if has_text || has_attachments {
                    visible_reply_count += 1;
                }
                if let Some(txt) = r["body"]["text"].as_str() {
                    if r["body"]["interim"] == true {
                        interim_replies.push(txt.to_string());
                    } else {
                        final_replies.push(txt.to_string());
                    }
                }
            }
        }
        // Prefer non-interim replies; fall back to interim replies if the runtime posted only interim text (#720).
        let mut replies = if !final_replies.is_empty() { final_replies } else { interim_replies };
        if (outcome == "asked" || outcome == "prompt") && replies.is_empty() {
            let target_kind = if outcome == "prompt" { "turn.prompt" } else { "turn.asked" };
            if let Some(q) = turn_work
                .iter()
                .rev()
                .find(|r| r["body"]["kind"] == target_kind)
                .and_then(|r| r["body"]["text"].as_str())
                .filter(|s| !s.trim().is_empty())
            {
                visible_reply_count += 1;
                replies.push(q.to_string());
            }
        }

        let ledger_after = self.ledger_snapshot(owner_keys, agent_fragment);
        let (cost_micros, agent_cost_micros) = match (ledger_before, ledger_after) {
            (Some((bal_b, ag_b)), Some((bal_a, ag_a))) => {
                let total_delta = (bal_b - bal_a).max(0);
                let agent_delta = (ag_a - ag_b).max(0);
                (Some(total_delta.max(agent_delta)), Some(agent_delta))
            }
            _ => (None, None),
        };

        TurnOutcome {
            answer: replies.join("\n\n"),
            visible_reply_count,
            tool_steps: tools.len(),
            tools,
            tool_trace,
            wall_latency_ms,
            turn_latency_ms,
            cost_micros,
            agent_cost_micros,
            outcome: if timed_out { "timeout".to_string() } else { outcome },
            poll_error: None,
        }
    }

    /// Triggers either a normal chat turn OR a real `tasks` routine turn and waits for completion.
    #[allow(clippy::too_many_arguments)]
    pub fn run_turn_and_wait(
        &self,
        sender_keys: &Keys,
        owner_keys: &Keys,
        chat: &str,
        agent_fragment: &str,
        agent_identity: &str,
        msg_id: &str,
        trigger: &str,
        text: &str,
        timeout: Duration,
    ) -> Result<TurnOutcome> {
        let ledger_before = self.ledger_snapshot(owner_keys, agent_fragment);
        let cursors = self.prepare_turn_cursors(owner_keys, chat, agent_fragment, trigger)?;
        let started = Instant::now();
        let stop_keys = if trigger == "routine" { owner_keys } else { sender_keys };
        let seq = match self.post_turn_record(sender_keys, owner_keys, chat, agent_fragment, msg_id, trigger, text)? {
            DispatchPostOutcome::Accepted { seq } => seq,
            DispatchPostOutcome::AmbiguousFailure(err) => {
                return Ok(TurnOutcome {
                    answer: String::new(),
                    visible_reply_count: 0,
                    tool_steps: 0,
                    tools: vec![],
                    tool_trace: vec![],
                    wall_latency_ms: started.elapsed().as_millis() as u64,
                    turn_latency_ms: None,
                    cost_micros: None,
                    agent_cost_micros: None,
                    outcome: "poll_error".to_string(),
                    poll_error: Some(err),
                });
            }
        };
        Ok(self.wait_for_turn_outcome(
            stop_keys,
            owner_keys,
            chat,
            agent_fragment,
            agent_identity,
            &cursors.target_fragment,
            &cursors.target_channel,
            seq,
            cursors.work_cursor_start,
            cursors.chat_cursor_start,
            ledger_before,
            started,
            timeout,
        ))
    }
}

#[derive(Debug, Clone)]
pub struct TurnCursors {
    pub target_fragment: String,
    pub target_channel: String,
    pub target_cursor_start: i64,
    pub work_cursor_start: i64,
    pub chat_cursor_start: i64,
}

#[derive(Debug)]
pub enum DispatchPostOutcome {
    Accepted { seq: i64 },
    AmbiguousFailure(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReconcileLookup {
    /// Server already accepted this exact request at `seq`.
    Accepted { seq: i64 },
    /// Server positively does not hold this request yet (safe to submit with the same `msg_id`).
    NotAccepted,
    /// Could not determine whether the server accepted this request (read error, mismatch, or ambiguity).
    Unknown(String),
}

fn record_matches_intent(rec: &Value, owner_id: &str, intent: &DispatchIntent) -> bool {
    let Some(seq) = rec["seq"].as_i64() else {
        return false;
    };
    if seq <= intent.target_cursor_start {
        return false;
    }
    if let Some(rec_id) = rec["id"].as_str() {
        if rec_id != intent.msg_id {
            return false;
        }
    }
    if !owner_id.is_empty() {
        if let Some(principal) = rec["principal"].as_str() {
            if principal != owner_id {
                return false;
            }
        }
    }
    if intent.trigger == "routine" {
        rec["body"]["kind"].as_str() == Some("routine")
            && rec["body"]["text"].as_str() == Some(intent.dispatched_text.as_str())
            && rec["body"]["chat"].as_str() == Some(intent.target_chat.as_str())
    } else {
        rec["body"]["text"].as_str() == Some(intent.dispatched_text.as_str())
            && rec["body"]["turn"].is_null()
            && rec["body"]["kind"].is_null()
    }
}

pub struct TurnOutcome {
    pub answer: String,
    pub visible_reply_count: usize,
    pub tool_steps: usize,
    pub tools: Vec<String>,
    pub tool_trace: Vec<ToolTraceEntry>,
    pub wall_latency_ms: u64,
    pub turn_latency_ms: Option<u64>,
    pub cost_micros: Option<i64>,
    pub agent_cost_micros: Option<i64>,
    pub outcome: String,
    pub poll_error: Option<String>,
}

pub struct SeedOptions<'a> {
    pub owner_key_file: Option<&'a Path>,
    pub board_key_file: Option<&'a Path>,
    pub single_principal: bool,
    pub generated_key_dir: &'a Path,
    pub existing_agent: Option<(&'a str, &'a str)>,
    pub tier: &'a str,
    pub runtime: Option<&'a str>,
    pub model_label: &'a str,
    pub seed_mode: &'a str,
    pub ablate: Option<&'a str>,
    pub allow_stub: bool,
    pub stack_git_commit: String,
    pub stack_git_branch: String,
    pub stack_git_dirty: bool,
}

/// Creates a NEW secret key file with owner-only `0600` permissions (`create_new(true)` so
/// a second seed can NEVER clobber an existing state's signing key!).
fn create_unique_secret_file(path: &Path, secret_hex: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("creating unique secret key file {}", path.display()))?;
        f.write_all(secret_hex.as_bytes())?;
        f.write_all(b"\n")?;
    }
    #[cfg(not(unix))]
    {
        use std::io::Write;
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .with_context(|| format!("creating unique secret key file {}", path.display()))?;
        f.write_all(secret_hex.as_bytes())?;
        f.write_all(b"\n")?;
    }
    Ok(())
}

/// Seeds the entire multi-Brain + Meta-Brain + separate-owner restricted Brain + multi-author chat + paused schedule world
/// in **chronological order** (Commit 1 -> Meta-Brain -> pre-Commit-2 chat turns -> Commit 2/3 -> post-Commit-2 chat turns).
pub fn seed_fixture(client: &FragmentClient, fixture: &Fixture, opts: SeedOptions<'_>) -> Result<SeedState> {
    let seed_id = format!("seed-{}", now_ms());
    let (owner_keys, owner_id, owner_key_file) = match opts.owner_key_file {
        Some(path) => {
            let hex = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
            let k = Keys::from_secret_hex(hex.trim()).context("invalid NIP-98 secret hex")?;
            let id = client.identity_of(&k)?;
            (k, id, path.to_string_lossy().to_string())
        }
        None => {
            println!("Provisioning fresh local eval owner at {}...", client.base_url);
            let (k, id, _) = client.provision_local_person("owner")?;
            let key_path = opts.generated_key_dir.join(format!("owner-{seed_id}.key"));
            create_unique_secret_file(&key_path, &k.secret_hex())?;
            (k, id, key_path.to_string_lossy().to_string())
        }
    };

    // Provision or load separate local principals for restricted board Brain & multi-author chats.
    // Map: logical_id -> (Keys, npub, email)
    let mut principals: BTreeMap<String, (Keys, String, String)> = BTreeMap::new();
    principals.insert("owner".to_string(), (owner_keys.clone(), owner_id.clone(), String::new()));

    // Board owner MUST always be a distinct principal (even on `--key-file` / celld via `--board-key-file`!).
    if let Some(board_key_path) = opts.board_key_file {
        let hex = fs::read_to_string(board_key_path)
            .with_context(|| format!("reading board key {}", board_key_path.display()))?;
        let bk = Keys::from_secret_hex(hex.trim()).context("invalid board NIP-98 secret hex")?;
        let bid = client.identity_of(&bk)?;
        ensure!(bid != owner_id, "--board-key-file must belong to a different principal than the eval owner");
        principals.insert("board-owner".to_string(), (bk, bid, String::new()));
    } else {
        let (bk, bid, bemail) = client.provision_local_person("board-owner").with_context(|| {
            "provisioning separate 'board-owner' principal failed; on non-WorkOS stacks (e.g. celld), pass --board-key-file <path>"
        })?;
        principals.insert("board-owner".to_string(), (bk, bid, bemail));
    }

    let principal_mode = if opts.single_principal {
        "single".to_string()
    } else if opts.owner_key_file.is_some() {
        bail!(
            "--key-file cannot auto-provision distinct teammate principals without WorkOS fake; \
             either run against `cargo xtask dev --clean --real-agent` without --key-file, or pass --single-principal explicitly"
        );
    } else {
        for p in &fixture.meta.principals {
            if p.id == "owner" || p.id == "board-owner" {
                continue;
            }
            let (tk, tid, temail) = client.provision_local_person(&p.id)?;
            principals.insert(p.id.clone(), (tk, tid, temail));
        }
        "multi".to_string()
    };

    let (computer_id, computer_image, computer_models, agent_fragment, agent_identity, configured_runtime, configured_tier) =
        match opts.existing_agent {
            Some((frag, ident)) => {
                let (rt, tier) = client.read_configured_agent_config(&owner_keys, frag)?;
                let (cid, img, models) = match client.find_computer_for_agent(&owner_keys, frag)? {
                    Some((c, i, m)) => {
                        ensure_verified_computer_image(&i, opts.allow_stub, &format!("existing agent {frag}"))?;
                        (Some(c), i, m)
                    }
                    None => {
                        if !opts.allow_stub {
                            bail!(
                                "cannot verify computer image for existing agent {frag} (not found in GET /api/computers); \
                                 pass --allow-stub only if intentionally running without computer verification"
                            );
                        }
                        (None, "unknown".to_string(), BTreeMap::new())
                    }
                };
                (cid, img, models, frag.to_string(), ident.to_string(), rt, tier)
            }
            None => {
                println!(
                    "Provisioning eval computer + agent (tier={}, runtime={})...",
                    opts.tier,
                    opts.runtime.unwrap_or("default/hermes")
                );
                let (cid, img, models, frag, ident, cfg_rt, cfg_tier) = client.provision_agent(
                    &owner_keys,
                    opts.tier,
                    opts.runtime,
                    &fixture.meta.as_of_date,
                    opts.allow_stub,
                )?;
                (Some(cid), img, models, frag, ident, cfg_rt, cfg_tier)
            }
        };

    let mut brain_names = BTreeMap::new();
    let mut commit1_shas = BTreeMap::new();
    let mut commit2_shas = BTreeMap::new();
    let mut commit3_shas = BTreeMap::new();
    let mut head_shas = BTreeMap::new();
    let mut indexed_pages = BTreeMap::new();
    let editable_set: BTreeSet<&str> = fixture.meta.editable_brains.iter().map(String::as_str).collect();
    let defer_meta = !fixture.meta.meta_brain_pins.is_empty();

    // Pass 1: Create all non-meta Brains and write Commit 1.
    for (logical, brain) in &fixture.brains {
        if brain.is_meta {
            continue;
        }
        let creator_keys = if brain.restricted {
            &principals["board-owner"].0
        } else {
            &owner_keys
        };
        let full_name = client.create_brain(creator_keys, logical, &pretty_title(logical))?;
        let c1_ops: Vec<FileOp> = brain
            .commit1
            .iter()
            .map(|(p, t)| FileOp::Put { path: p.clone(), text: t.clone() })
            .collect();
        let sha1 = client.commit_ops(
            creator_keys,
            &full_name,
            &commit_key_prefix(&seed_id, logical, "commit1"),
            commit_message(false, "commit1"),
            &c1_ops,
        )?;
        let role = if editable_set.contains(logical.as_str()) { "editor" } else { "viewer" };
        println!("  Brain {logical} -> {full_name} (commit1={}, agent_role={role})", &sha1[..sha1.len().min(8)]);
        if !brain.restricted {
            client.add_own_agent(&owner_keys, &full_name, &agent_identity, role)?;
        } else {
            let denied = client.signed(&owner_keys, "GET", &format!("/api/f/{full_name}/status"), None)?;
            ensure!(
                denied.status == 403 || denied.status == 404,
                "ACL boundary broken: eval owner could read restricted Brain {full_name} (status={})",
                denied.status
            );
            println!("    (restricted: owned by separate board-owner; verified owner denied HTTP {})", denied.status);
        }
        brain_names.insert(logical.clone(), full_name);
        commit1_shas.insert(logical.clone(), sha1.clone());
        head_shas.insert(logical.clone(), sha1);
    }

    // Pass 2: Create Meta-Brain pinned to Commit 1 SHAs unless deferred for mixed-revision pins or ablated.
    if opts.ablate != Some("meta") && !defer_meta {
        for (logical, brain) in &fixture.brains {
            if !brain.is_meta {
                continue;
            }
            let full_name = client.create_brain(&owner_keys, logical, &pretty_title(logical))?;
            let files = build_meta_brain_files(brain, &brain_names, &commit1_shas)?;
            let ops: Vec<FileOp> = files
                .iter()
                .map(|(p, t)| FileOp::Put { path: p.clone(), text: t.clone() })
                .collect();
            let sha1 = client.commit_ops(
                &owner_keys,
                &full_name,
                &commit_key_prefix(&seed_id, logical, "commit1"),
                commit_message(true, "commit1"),
                &ops,
            )?;
            let role = if editable_set.contains(logical.as_str()) { "editor" } else { "viewer" };
            client.add_own_agent(&owner_keys, &full_name, &agent_identity, role)?;
            println!("  Meta-Brain {logical} -> {full_name} (pinned to child commit1 SHAs, agent_role={role})");
            brain_names.insert(logical.clone(), full_name);
            commit1_shas.insert(logical.clone(), sha1.clone());
            head_shas.insert(logical.clone(), sha1);
        }
    }

    // Pass 3: Create chats, invite & accept human teammates (real Fragment invite flow!), add agent,
    // and add paused schedules (`0 0 1 1 *`).
    let mut chat_names = BTreeMap::new();
    for chat in &fixture.chats {
        let full_name = client.create_chat(&owner_keys, &chat.id, &chat.title)?;
        if principal_mode == "multi" {
            for p_id in &chat.participants {
                if p_id != "owner" {
                    if let Some((tk, _, temail)) = principals.get(p_id) {
                        client.invite_and_accept(&owner_keys, &full_name, tk, temail, "editor")?;
                    }
                }
            }
        }
        if opts.ablate != Some("chats") && opts.seed_mode == "history-import" {
            let hist_msgs: Vec<Value> = chat
                .messages
                .iter()
                .map(|m| {
                    let author_name = fixture
                        .meta
                        .principals
                        .iter()
                        .find(|p| p.id == m.author)
                        .map(|p| format!("{} ({})", p.name, p.role))
                        .unwrap_or_else(|| m.author.clone());
                    json!({
                        "role": "user",
                        "at": m.at,
                        "text": format!("[{} · {author_name}]: {}", &m.at[..m.at.len().min(10)], m.text)
                    })
                })
                .collect();
            client.post_chat_record(
                &owner_keys,
                &full_name,
                "history",
                json!({
                    "kind": "history",
                    "title": chat.title,
                    "messages": hist_msgs,
                    "earlier": 0
                }),
            )?;
        }
        client.add_own_agent(&owner_keys, &full_name, &agent_identity, "editor")?;
        println!("  Chat {} -> {} (mode={}, principals={principal_mode})", chat.id, full_name, opts.seed_mode);
        chat_names.insert(chat.id.clone(), full_name);
    }

    let mut schedule_ids = BTreeMap::new();
    for sched in &fixture.schedules {
        let target_chat = &chat_names[&sched.chat];
        let id = client.add_paused_routine_schedule(&owner_keys, &agent_fragment, &sched.cron, target_chat, &sched.routine)?;
        schedule_ids.insert(sched.id.clone(), id);
    }

    if let Some(ref cid) = computer_id {
        let home = chat_names
            .get("home-chat")
            .or_else(|| chat_names.values().next())
            .context("fixture has no chats")?;
        println!("Waking computer {cid} and waiting for agent readiness...");
        client.wake_and_wait_ready(&owner_keys, cid, home, &agent_identity, Duration::from_secs(240))?;
    }
    for (logical, full_chat) in &chat_names {
        client
            .wait_chat_subscribed(&owner_keys, full_chat, &agent_identity, Duration::from_secs(60))
            .with_context(|| format!("waiting for agent subscription on {logical} ({full_chat})"))?;
    }

    // Wait for Commit-1 Brain indexes BEFORE running any live chat turns (eliminates half-indexed seeding)!
    println!("Verifying Commit-1 Brain search indexes before live chat replay...");
    for (logical, brain) in &fixture.brains {
        if brain.restricted {
            continue;
        }
        let Some(full_name) = brain_names.get(logical) else { continue };
        let c1_pages = brain
            .commit1
            .keys()
            .filter(|p| p.ends_with(".md") && !p.ends_with("/AGENTS.md") && *p != "AGENTS.md" && !p.ends_with("/_index.md"))
            .count() as u64;
        let c1_probes = index_probes_for_revision(logical, "commit1");
        let pages = client.wait_brain_indexed(&owner_keys, full_name, c1_pages, &c1_probes, Duration::from_secs(120))?;
        indexed_pages.insert(logical.clone(), pages);
    }

    // Build unified chronological timeline interleaving chat messages AND child Brain Commit 2 / Commit 3
    // by exact scenario timestamps (`world.json: commit_dates` and `chats.json: msg.at`) so no live turn
    // can ever observe future Brain commits!
    enum TimelineEvent {
        Chat { at: String, chat_id: String, idx: usize, author: String, text: String },
        BrainCommit2 { at: String, logical: String },
        BrainCommit3 { at: String, logical: String },
    }
    impl TimelineEvent {
        fn at(&self) -> &str {
            match self {
                Self::Chat { at, .. } | Self::BrainCommit2 { at, .. } | Self::BrainCommit3 { at, .. } => at,
            }
        }
        fn sort_rank(&self) -> u8 {
            match self {
                Self::BrainCommit2 { .. } => 0,
                Self::BrainCommit3 { .. } => 1,
                Self::Chat { .. } => 2,
            }
        }
    }

    let mut events: Vec<TimelineEvent> = Vec::new();
    if opts.ablate != Some("chats") && opts.seed_mode == "live-feedback" {
        for chat in &fixture.chats {
            for (idx, msg) in chat.messages.iter().enumerate() {
                events.push(TimelineEvent::Chat {
                    at: msg.at.clone(),
                    chat_id: chat.id.clone(),
                    idx,
                    author: msg.author.clone(),
                    text: msg.text.clone(),
                });
            }
        }
    }
    if opts.ablate != Some("commit2") {
        for (logical, brain) in &fixture.brains {
            if !brain.commit2.is_empty() || !brain.commit2_deletes.is_empty() {
                let at = fixture
                    .meta
                    .commit_dates
                    .get(&format!("{logical}:commit2"))
                    .with_context(|| format!("missing validated commit_dates entry for {logical}:commit2"))?
                    .clone();
                events.push(TimelineEvent::BrainCommit2 { at, logical: logical.clone() });
            }
            if !brain.commit3.is_empty() {
                let at = fixture
                    .meta
                    .commit_dates
                    .get(&format!("{logical}:commit3"))
                    .with_context(|| format!("missing validated commit_dates entry for {logical}:commit3"))?
                    .clone();
                events.push(TimelineEvent::BrainCommit3 { at, logical: logical.clone() });
            }
        }
    }
    events.sort_by(|a, b| a.at().cmp(b.at()).then_with(|| a.sort_rank().cmp(&b.sort_rank())));

    let mut seed_turns = Vec::new();
    for ev in events {
        match ev {
            TimelineEvent::Chat { at, chat_id, idx, author, text: msg_text } => {
                let full_chat = &chat_names[&chat_id];
                let sender_keys = if principal_mode == "multi" {
                    &principals
                        .get(&author)
                        .with_context(|| format!("missing principal keys for author '{author}'"))?
                        .0
                } else {
                    &owner_keys
                };
                let author_label = fixture
                    .meta
                    .principals
                    .iter()
                    .find(|p| p.id == author)
                    .map(|p| format!("{} ({})", p.name, p.role))
                    .unwrap_or_else(|| author.clone());
                let date_str = &at[..at.len().min(10)];
                let text = if author == "owner" {
                    format!("[{date_str}] {msg_text}")
                } else {
                    format!("[{date_str} · {author_label}] {msg_text}")
                };
                println!("  [timeline {date_str}] chat {chat_id} #{idx} ({author})");
                let turn = client.run_turn_and_wait(
                    sender_keys,
                    &owner_keys,
                    full_chat,
                    &agent_fragment,
                    &agent_identity,
                    &format!("{seed_id}-live-{chat_id}-{idx}"),
                    "chat",
                    &text,
                    Duration::from_secs(240),
                )?;
                ensure!(
                    matches!(turn.outcome.as_str(), "idle" | "asked" | "prompt"),
                    "live-seed turn {chat_id} #{idx} failed with outcome '{}' (cannot continue with incomplete seed)",
                    turn.outcome
                );
                println!(
                    "    -> outcome={} ({:.1}s, {} tool steps)",
                    turn.outcome,
                    turn.wall_latency_ms as f64 / 1000.0,
                    turn.tool_steps
                );
                seed_turns.push(SeedTurnRecord {
                    chat: chat_id,
                    author,
                    at,
                    index: idx,
                    outcome: turn.outcome,
                    latency_ms: turn.turn_latency_ms.unwrap_or(turn.wall_latency_ms),
                });
            }
            TimelineEvent::BrainCommit2 { at, logical } => {
                let brain = &fixture.brains[&logical];
                let full_name = &brain_names[&logical];
                let mut c2_ops: Vec<FileOp> = brain
                    .commit2
                    .iter()
                    .map(|(p, t)| FileOp::Put { path: p.clone(), text: t.clone() })
                    .collect();
                for del in &brain.commit2_deletes {
                    c2_ops.push(FileOp::Delete { path: del.clone() });
                }
                let sha2 = client.commit_ops(
                    &owner_keys,
                    full_name,
                    &commit_key_prefix(&seed_id, &logical, "commit2"),
                    commit_message(false, "commit2"),
                    &c2_ops,
                )?;
                println!("  [timeline {}] Brain {logical} commit2={}", &at[..at.len().min(10)], &sha2[..sha2.len().min(8)]);
                commit2_shas.insert(logical.clone(), sha2.clone());
                head_shas.insert(logical.clone(), sha2);
                // Wait for Commit-2 search index readiness BEFORE dispatching any subsequent live chat turn!
                if !brain.restricted {
                    let mut c2_tree = brain.commit1.clone();
                    for (p, t) in &brain.commit2 {
                        c2_tree.insert(p.clone(), t.clone());
                    }
                    for del in &brain.commit2_deletes {
                        c2_tree.remove(del);
                    }
                    let c2_pages = c2_tree
                        .keys()
                        .filter(|p| p.ends_with(".md") && !p.ends_with("/AGENTS.md") && *p != "AGENTS.md" && !p.ends_with("/_index.md"))
                        .count() as u64;
                    let c2_probes = index_probes_for_revision(&logical, "commit2");
                    let pages = client.wait_brain_indexed(&owner_keys, full_name, c2_pages, &c2_probes, Duration::from_secs(120))?;
                    indexed_pages.insert(logical, pages);
                }
            }
            TimelineEvent::BrainCommit3 { at, logical } => {
                let brain = &fixture.brains[&logical];
                let full_name = &brain_names[&logical];
                let c3_ops: Vec<FileOp> = brain
                    .commit3
                    .iter()
                    .map(|(p, t)| FileOp::Put { path: p.clone(), text: t.clone() })
                    .collect();
                let sha3 = client.commit_ops(
                    &owner_keys,
                    full_name,
                    &commit_key_prefix(&seed_id, &logical, "commit3"),
                    commit_message(false, "commit3"),
                    &c3_ops,
                )?;
                println!("  [timeline {}] Brain {logical} commit3={}", &at[..at.len().min(10)], &sha3[..sha3.len().min(8)]);
                commit3_shas.insert(logical.clone(), sha3.clone());
                head_shas.insert(logical.clone(), sha3);
                // Wait for Commit-3 search index readiness BEFORE dispatching any subsequent live chat turn!
                if !brain.restricted {
                    let c3_pages = Fixture::expected_indexed_pages(brain);
                    let c3_probes = index_probes_for_revision(&logical, "commit3");
                    let pages = client.wait_brain_indexed(&owner_keys, full_name, c3_pages, &c3_probes, Duration::from_secs(120))?;
                    indexed_pages.insert(logical, pages);
                }
            }
        }
    }

    // If the fixture uses mixed per-child Meta-Brain pins (`meta_brain_pins`), seed the Meta-Brain
    // now that child commit1/commit2/commit3 SHAs are all known.
    let mut seeded_meta_pages: BTreeMap<String, u64> = BTreeMap::new();
    if opts.ablate != Some("meta") && defer_meta {
        let resolved_pins = resolve_meta_brain_pins(
            fixture,
            &brain_names,
            &commit1_shas,
            &commit2_shas,
            &commit3_shas,
            &head_shas,
        );
        let effective_pin_revs: BTreeMap<&str, &str> = resolved_pins
            .iter()
            .map(|(k, v)| (k.as_str(), v.revision.as_str()))
            .collect();
        for (logical, brain) in &fixture.brains {
            if !brain.is_meta {
                continue;
            }
            let full_name = client.create_brain(&owner_keys, logical, &pretty_title(logical))?;
            let files = build_meta_brain_files_for_pins(brain, &brain_names, &resolved_pins)?;
            let meta_pages = files
                .keys()
                .filter(|p| {
                    p.ends_with(".md")
                        && !p.ends_with("/AGENTS.md")
                        && *p != "AGENTS.md"
                        && !p.ends_with("/_index.md")
                        && *p != "_index.md"
                })
                .count() as u64;
            seeded_meta_pages.insert(logical.clone(), meta_pages);
            let ops: Vec<FileOp> = files
                .iter()
                .map(|(p, t)| FileOp::Put { path: p.clone(), text: t.clone() })
                .collect();
            let sha1 = client.commit_ops(
                &owner_keys,
                &full_name,
                &commit_key_prefix(&seed_id, logical, "commit1"),
                commit_message(true, "commit1"),
                &ops,
            )?;
            let role = if editable_set.contains(logical.as_str()) { "editor" } else { "viewer" };
            client.add_own_agent(&owner_keys, &full_name, &agent_identity, role)?;
            println!("  Meta-Brain {logical} -> {full_name} (mixed pins={effective_pin_revs:?}, agent_role={role})");
            brain_names.insert(logical.clone(), full_name);
            commit1_shas.insert(logical.clone(), sha1.clone());
            head_shas.insert(logical.clone(), sha1);
        }
    }

    // Seed native Session Archive (`sessions.json`) unless ablated.
    let sessions_fragment = if !fixture.sessions.is_empty() && opts.ablate != Some("archive") {
        Some(client.seed_sessions_archive(&owner_keys, &agent_identity, &seed_id, &fixture.sessions)?)
    } else {
        None
    };

    // Final index verification across every accessible Brain on final HEAD revision!
    println!("Verifying final Brain search indexes...");
    for (logical, brain) in &fixture.brains {
        if brain.restricted {
            continue;
        }
        let Some(full_name) = brain_names.get(logical) else { continue };
        let expected = if let Some(&meta_pages) = seeded_meta_pages.get(logical) {
            meta_pages
        } else if opts.ablate == Some("commit2") {
            brain
                .commit1
                .keys()
                .filter(|p| p.ends_with(".md") && !p.ends_with("/AGENTS.md") && *p != "AGENTS.md" && !p.ends_with("/_index.md"))
                .count() as u64
        } else {
            Fixture::expected_indexed_pages(brain)
        };
        let rev = if opts.ablate == Some("commit2") { "ablate_commit2" } else { "final" };
        let probes = index_probes_for_revision(logical, rev);
        let pages = client.wait_brain_indexed(&owner_keys, full_name, expected, &probes, Duration::from_secs(120))?;
        println!("  Indexed {logical}: {pages} pages (expected >= {expected}, verified {} revision probes)", probes.len());
        indexed_pages.insert(logical.clone(), pages);
    }

    Ok(SeedState {
        seed_id,
        base_url: client.base_url.clone(),
        fixture_name: fixture.meta.name.clone(),
        as_of_date: fixture.meta.as_of_date.clone(),
        world_hash: fixture.world_hash.clone(),
        scale: fixture.scale,
        noise_seed: fixture.noise_seed,
        ablate: opts.ablate.map(str::to_string),
        principal_mode,
        owner_key_file,
        owner_id,
        computer_id,
        computer_image,
        computer_models,
        agent_fragment,
        agent_identity,
        configured_runtime,
        configured_tier,
        model_label: opts.model_label.to_string(),
        seed_mode: opts.seed_mode.to_string(),
        stack_git_commit: opts.stack_git_commit,
        stack_git_branch: opts.stack_git_branch,
        stack_git_dirty: opts.stack_git_dirty,
        brains: brain_names,
        commit1_shas,
        head_shas,
        indexed_pages,
        chats: chat_names,
        schedules: schedule_ids,
        sessions_fragment,
        seed_turns,
    })
}

fn pretty_title(slug: &str) -> String {
    slug.split('-')
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn turn_of(agent: &str, fragment: &str, channel: &str, seq: i64) -> String {
    hex::encode(&Sha256::digest(format!("{agent}|{fragment}/{channel}/{seq}").as_bytes())[..12])
}

fn parse_ureq(res: std::result::Result<ureq::Response, ureq::Error>) -> Result<HttpReply> {
    let resp = match res {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(ureq::Error::Transport(e)) => bail!("HTTP transport error: {e}"),
    };
    let status = resp.status();
    let location = resp.header("location").map(str::to_string);
    let cookies: Vec<String> = resp
        .all("set-cookie")
        .into_iter()
        .filter_map(|v| v.split(';').next().map(|s| s.trim().to_string()))
        .collect();
    // Preserve definitive non-408 4xx rejection statuses (e.g. 400/401/403/404) even if reading
    // the diagnostic error body fails, while propagating body-read errors on 2xx/408/5xx so
    // truncated HTTP 200 acknowledgements retry cleanly via idempotent replay.
    let text = if (400..500).contains(&status) && status != 408 {
        resp.into_string().unwrap_or_default()
    } else {
        resp.into_string()
            .context("HTTP transport error reading response body")?
    };
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    Ok(HttpReply { status, body, text, location, cookies })
}

fn now_s() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn url_enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pagination_continues_when_next_equals_last_record_seq() {
        // Fragment sets `next` to the page's last returned seq (cell/src/channels.rs:1143).
        let page1 = vec![json!({"seq": 1}), json!({"seq": 1000})];
        let (c1, more1) = next_page_cursor(0, &page1, Some(1000), true);
        assert_eq!(c1, 1000);
        assert!(more1, "must continue to page 2 when more=true and cursor advanced");

        let page2 = vec![json!({"seq": 1001}), json!({"seq": 1042})];
        let (c2, more2) = next_page_cursor(c1, &page2, Some(1042), false);
        assert_eq!(c2, 1042);
        assert!(!more2, "must stop when more=false");
    }

    #[test]
    fn interactive_wait_detects_open_prompt_and_asked() {
        let p1 = json!({"body": {"kind": "turn.prompt", "prompt": "p1", "text": "Continue?"}});
        let p1_closed = json!({"body": {"kind": "turn.prompt.closed", "prompt": "p1", "outcome": "answered"}});
        let p2 = json!({"body": {"kind": "turn.prompt", "prompt": "p2", "text": "Confirm?"}});
        let asked = json!({"body": {"kind": "turn.asked", "asks": "npub1..."}});
        let step = json!({"body": {"kind": "turn.step", "tool": "search"}});
        let end = json!({"body": {"kind": "turn.end", "outcome": "idle"}});

        assert_eq!(interactive_wait_kind(&[&p1]), Some("prompt"));
        assert_eq!(interactive_wait_kind(&[&p1, &p1_closed]), None);
        assert_eq!(interactive_wait_kind(&[&p1, &p1_closed, &p2]), Some("prompt"));
        assert_eq!(interactive_wait_kind(&[&p1, &end]), None);
        assert_eq!(interactive_wait_kind(&[&asked]), Some("asked"));
        assert_eq!(interactive_wait_kind(&[&asked, &step]), None);
    }

    /// Drain the complete HTTP request (headers + declared Content-Length body) so closing or
    /// replying on the socket never races unread request bytes and triggers TCP RST.
    fn read_full_request(stream: &mut std::net::TcpStream) {
        use std::io::Read;
        let mut data = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = match stream.read(&mut buf) {
                Ok(0) | Err(_) => return,
                Ok(n) => n,
            };
            data.extend_from_slice(&buf[..n]);
            if let Some(h) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&data[..h]).to_lowercase();
                let len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                    .unwrap_or(0);
                if data.len() >= h + 4 + len {
                    return;
                }
            }
        }
    }

    #[test]
    fn idempotent_post_retries_transport_drop_and_preserves_ambiguity() {
        use std::io::Write;
        use std::net::TcpListener;

        let keys = Keys::generate();
        let body = json!({"id": "msg-1", "body": {"text": "hi"}});

        // Case 1: dropped TCP connection before headers on attempt 1 -> 200 idempotent replay on attempt 2.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            for attempt in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                read_full_request(&mut stream);
                if attempt == 0 {
                    drop(stream); // simulate lost ACK / TCP drop before headers
                } else {
                    let payload = r#"{"record":{"seq":7},"replayed":true}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        payload.len(),
                        payload
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            }
        });
        let client = FragmentClient::new(&format!("http://{addr}"));
        let (res, ambig) = client.signed_idempotent_with_ambiguity(&keys, "POST", "/api/f/c/channels/chat", Some(&body));
        let reply = res.expect("should recover via replay after TCP drop");
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body["record"]["seq"], 7);
        assert!(ambig, "first attempt dropped connection so ambiguity flag stays true");
        server.join().unwrap();

        // Case 2: dropped TCP connection on attempt 1 -> 429 on attempt 2 keeps saw_ambiguous=true.
        let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr2 = listener2.local_addr().unwrap();
        let server2 = thread::spawn(move || {
            for attempt in 0..2 {
                let (mut stream, _) = listener2.accept().unwrap();
                read_full_request(&mut stream);
                if attempt == 0 {
                    drop(stream);
                } else {
                    let payload = r#"{"error":"rate limited"}"#;
                    let resp = format!(
                        "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        payload.len(),
                        payload
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            }
        });
        let client2 = FragmentClient::new(&format!("http://{addr2}"));
        let (res2, ambig2) = client2.signed_idempotent_with_ambiguity(&keys, "POST", "/api/f/c/channels/chat", Some(&body));
        assert_eq!(res2.unwrap().status, 429);
        assert!(ambig2, "429 after transport drop must stay ambiguous");
        server2.join().unwrap();

        // Case 3: HTTP 200 headers sent, then connection drops mid-body -> retries and recovers 200 replay!
        let listener3 = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr3 = listener3.local_addr().unwrap();
        let server3 = thread::spawn(move || {
            for attempt in 0..2 {
                let (mut stream, _) = listener3.accept().unwrap();
                read_full_request(&mut stream);
                if attempt == 0 {
                    let truncated = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 40\r\nConnection: close\r\n\r\n{\"rec";
                    let _ = stream.write_all(truncated.as_bytes());
                    let _ = stream.flush();
                    drop(stream);
                } else {
                    let payload = r#"{"record":{"seq":9},"replayed":true}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        payload.len(),
                        payload
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            }
        });
        let client3 = FragmentClient::new(&format!("http://{addr3}"));
        let (res3, ambig3) = client3.signed_idempotent_with_ambiguity(&keys, "POST", "/api/f/c/channels/chat", Some(&body));
        let reply3 = res3.expect("should recover via replay after truncated 200 ACK body");
        assert_eq!(reply3.status, 200);
        assert_eq!(reply3.body["record"]["seq"], 9);
        assert!(ambig3, "truncated body on attempt 1 must preserve ambiguity flag");
        server3.join().unwrap();

        // Case 4: HTTP 403 headers sent, then connection drops mid-body -> preserves definitive 403 (0 retries, ambig=false)!
        let listener4 = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr4 = listener4.local_addr().unwrap();
        let server4 = thread::spawn(move || {
            let (mut stream, _) = listener4.accept().unwrap();
            read_full_request(&mut stream);
            let truncated = "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: 25\r\nConnection: close\r\n\r\n{\"er";
            let _ = stream.write_all(truncated.as_bytes());
            let _ = stream.flush();
            drop(stream);
        });
        let client4 = FragmentClient::new(&format!("http://{addr4}"));
        let (res4, ambig4) = client4.signed_idempotent_with_ambiguity(&keys, "POST", "/api/f/c/channels/chat", Some(&body));
        assert_eq!(res4.expect("truncated 403 should preserve 403 status").status, 403);
        assert!(!ambig4, "definitive 403 with truncated diagnostic body must stay unambiguous");
        server4.join().unwrap();
    }
}
