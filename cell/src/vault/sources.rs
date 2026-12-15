//! A Vault's private adapter calls. Only the adapter interprets its auth and refs.

use std::rc::Rc;
use std::time::Duration;

use fragment_proto::vault::source_binding;
use fragment_proto::ErrorCode;
use futures_util::future::LocalBoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use worker::{Env, Headers, Method, Request, RequestInit, RequestRedirect};

use super::{cache, revision_of, rules, CellError, CellResult, VaultCell};
use crate::js;

pub(super) const LINK_KEY: &str = "link:";
const ADAPTER_TIMEOUT: Duration = Duration::from_secs(15);
const ANSWER_MAX_BYTES: usize = 512 * 1024;
const TOKEN_MAX_BYTES: usize = 16 * 1024;

/// A connected password-manager link kept in Vault DO KV storage under
/// `link:<source>` (no SQLite schema step, so rollbacks keep serving every Vault).
#[derive(Serialize, Deserialize)]
struct KeptLink {
    sealed: String,
    label: String,
    at: i64,
}

impl KeptLink {
    fn revision(&self) -> String {
        revision_of(&format!("{}\n{}\n{}", self.sealed, self.label, self.at))
    }
}

pub(super) struct Adapters {
    // `(source id, SourceInfo JSON)`: kept as `Value` so the cell avoids
    // monomorphizing Serde visitors for every UI/adapter wire struct.
    info: Vec<(String, Value)>,
    local: Option<String>,
}

impl Adapters {
    pub(super) fn from_env(env: &Env, local_fleet: bool) -> Self {
        let info = env.var("FRAGMENT_VAULT_SOURCES").ok().map_or_else(Vec::new, |v| {
            let list: Vec<Value> = crate::json_text(&v.to_string()).expect("FRAGMENT_VAULT_SOURCES is source metadata");
            list.into_iter()
                .map(|item| {
                    let source = item["source"].as_str().expect("FRAGMENT_VAULT_SOURCES entry has source").to_owned();
                    (source, item)
                })
                .collect()
        });
        let local = env.var("FRAGMENT_VAULT_ADAPTER_URL").ok().map(|v| v.to_string()).filter(|url| {
            local_fleet && url.strip_prefix("http://127.0.0.1:").is_some_and(|port| port.parse::<u16>().is_ok())
        });
        Self { info, local }
    }
}

pub(super) struct Resolution {
    pub sealed: String,
    pub values: Vec<(String, cache::Value)>,
    hits: usize,
}

impl Resolution {
    pub(super) fn remember(self, source: &str, cache: &mut cache::Cache, now_ms: i64) {
        if self.hits == self.values.len() {
            return;
        }
        let sealed: Rc<str> = self.sealed.into();
        for (reference, value) in self.values.into_iter().skip(self.hits) {
            cache.remember(source, sealed.clone(), reference, value, now_ms);
        }
    }
}

pub(super) fn not_connected() -> CellError {
    CellError::new(ErrorCode::NotConnected, "the vault connection or field is unavailable: reconnect or choose the field again in Settings")
}

fn limited() -> CellError {
    CellError::new(ErrorCode::RateLimited, "the vault adapter was rate limited: try again later")
}

fn unavailable() -> CellError {
    CellError::new(ErrorCode::UpstreamFailed, "the vault adapter did not answer as expected")
}

fn decode_value(answer: &[u8]) -> CellResult<Value> {
    serde_json::from_slice(answer).map_err(|_| unavailable())
}

pub(super) fn item_ok(item: &str) -> bool {
    (1..=128).contains(&item.len()) && !matches!(item, "." | "..") && item.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn parse_connect_token(body: &[u8]) -> CellResult<String> {
    let invalid = || CellError::invalid("expected a vault source token");
    let value: Value = serde_json::from_slice(body).map_err(|_| invalid())?;
    let obj = value.as_object().ok_or_else(invalid)?;
    if obj.len() != 1 {
        return Err(invalid());
    }
    obj.get("token").and_then(Value::as_str).map(str::to_owned).ok_or_else(invalid)
}

impl VaultCell {
    fn kept_link(&self, source: &str) -> CellResult<Option<KeptLink>> {
        js::kv_get(&self.raw, &format!("{LINK_KEY}{source}"))?
            .map(|text| crate::json_text(&text).map_err(|e| CellError::host(format!("a kept vault link: {e}"))))
            .transpose()
    }

    fn kept_links(&self) -> CellResult<Vec<(String, KeptLink)>> {
        let mut links: Vec<(String, KeptLink)> = js::kv_list(&self.raw, LINK_KEY)?
            .into_iter()
            .map(|(key, text)| {
                let kept: KeptLink = crate::json_text(&text).map_err(|e| CellError::host(format!("a kept vault link: {e}")))?;
                Ok((key.strip_prefix(LINK_KEY).unwrap_or(&key).to_string(), kept))
            })
            .collect::<CellResult<Vec<_>>>()?;
        links.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(links)
    }

    fn keep_link(&self, source: &str, kept: &KeptLink) -> CellResult<()> {
        let text = serde_json::to_string(kept).map_err(|e| CellError::host(format!("a vault link's JSON: {e}")))?;
        js::kv_put(&self.raw, &format!("{LINK_KEY}{source}"), &text)
    }

    pub(super) fn has_links(&self) -> CellResult<bool> {
        Ok(!js::kv_list(&self.raw, LINK_KEY)?.is_empty())
    }

    pub(super) fn forget_links(&self) -> CellResult<()> {
        for (key, _) in js::kv_list(&self.raw, LINK_KEY)? {
            js::kv_delete(&self.raw, &key)?;
        }
        self.connecting.borrow_mut().clear();
        self.external_cache.borrow_mut().invalidate();
        Ok(())
    }

    pub(super) fn source(&self, source: &str) -> CellResult<()> {
        if self.adapters.info.iter().any(|(id, _)| id == source) {
            Ok(())
        } else {
            Err(CellError::new(ErrorCode::NotFound, "this deployment offers no such vault source"))
        }
    }

    pub(super) fn sources(&self) -> CellResult<String> {
        let links = self.kept_links()?;
        let mut sources = Vec::with_capacity(self.adapters.info.len());
        for (id, info) in &self.adapters.info {
            let mut entry = Map::new();
            entry.insert("info".into(), info.clone());
            if let Some((_, kept)) = links.iter().find(|(s, _)| s == id) {
                entry.insert("link".into(), json!({ "label": kept.label, "at": kept.at, "revision": kept.revision() }));
            }
            sources.push(Value::Object(entry));
        }
        let disabled: Vec<Value> = links
            .into_iter()
            .filter(|(s, _)| !self.adapters.info.iter().any(|(id, _)| id == s))
            .map(|(source, kept)| json!({ "source": source, "label": kept.label, "at": kept.at, "revision": kept.revision() }))
            .collect();
        let mut out = Map::new();
        out.insert("sources".into(), Value::Array(sources));
        if !disabled.is_empty() {
            out.insert("disabled".into(), Value::Array(disabled));
        }
        Ok(Value::Object(out).to_string())
    }

    pub(super) fn link_seal(&self, source: &str) -> CellResult<Option<String>> {
        Ok(self.kept_link(source)?.map(|k| k.sealed))
    }

    pub(super) fn check_link(&self, source: &str, sealed: &str) -> CellResult<()> {
        if self.wiped.get() || self.link_seal(source)?.as_deref() != Some(sealed) {
            return Err(not_connected());
        }
        Ok(())
    }

    fn link_scope(&self, source: &str) -> String {
        format!("{}:{source}", crate::keys::scope("VaultLink", &self.state))
    }

    #[inline(never)]
    fn open_link<'a>(&'a self, source: &'a str, sealed: String) -> LocalBoxFuture<'a, CellResult<(String, String)>> {
        Box::pin(async move {
            let opened = crate::keys::open(&self.env, &self.link_scope(source), &sealed).await?;
            self.check_link(source, &sealed)?;
            let sealed = if let Some(resealed) = opened.resealed {
                if let Some(mut kept) = self.kept_link(source)? {
                    if kept.sealed == sealed {
                        kept.sealed = resealed.clone();
                        self.keep_link(source, &kept)?;
                    }
                }
                resealed
            } else {
                sealed
            };
            let auth = String::from_utf8(opened.plaintext).map_err(|_| CellError::host("a vault authorization is not text"))?;
            Ok((sealed, auth))
        })
    }

    #[inline(never)]
    pub(super) fn connect<'a>(&'a self, source: &'a str, body: Vec<u8>) -> LocalBoxFuture<'a, CellResult<String>> {
        Box::pin(async move {
            self.source(source)?;
            let token = parse_connect_token(&body)?;
            if !(1..=TOKEN_MAX_BYTES).contains(&token.len()) || !token.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
                return Err(CellError::invalid("paste the source's token"));
            }
            let wiped = || CellError::new(ErrorCode::Forbidden, "this person was wiped: their vault keeps nothing");
            if self.wiped.get() {
                return Err(wiped());
            }
            // A disconnect, newer connect or wipe cancels a connect still in flight.
            let ticket = js::random_hex::<16>();
            {
                let mut connecting = self.connecting.borrow_mut();
                if let Some(slot) = connecting.iter_mut().find(|(s, _)| s == source) {
                    slot.1 = ticket.clone();
                } else {
                    connecting.push((source.to_owned(), ticket.clone()));
                }
            }
            let result = async {
                let reply = decode_value(&self.adapter(source, "connect", json!({ "token": token })).await?)?;
                let auth = reply.get("auth").and_then(Value::as_str).ok_or_else(unavailable)?;
                let label = reply.get("label").and_then(Value::as_str).ok_or_else(unavailable)?.to_owned();
                if auth.is_empty() || auth.len() > fragment_core::seal::PLAINTEXT_MAX_BYTES || !rules::label_ok(&label) {
                    return Err(unavailable());
                }
                let sealed = crate::keys::seal(&self.env, &self.link_scope(source), auth.as_bytes()).await?;
                Ok((sealed, label))
            }
            .await;
            if self.wiped.get() {
                return Err(wiped());
            }
            {
                let mut connecting = self.connecting.borrow_mut();
                let Some(pos) = connecting.iter().position(|(s, t)| s == source && t == &ticket) else {
                    return Err(CellError::new(ErrorCode::Conflict, "the vault connection changed while connecting"));
                };
                connecting.swap_remove(pos);
            }
            let (sealed, label) = result?;
            let at = js::now_ms();
            let kept = KeptLink { sealed, label, at };
            let revision = kept.revision();
            self.keep_link(source, &kept)?;
            self.external_cache.borrow_mut().invalidate();
            Ok(json!({ "label": kept.label, "at": kept.at, "revision": revision }).to_string())
        })
    }

    pub(super) fn disconnect(&self, source: &str, held: Option<&str>) -> CellResult<String> {
        // Also permits disconnecting a source a deployment has since disabled.
        let existing = self.kept_link(source)?;
        if let Some(want) = held {
            let Some(kept) = &existing else {
                return Ok("{\"removed\":false}".into());
            };
            if kept.revision() != want {
                return Err(CellError::new(ErrorCode::Conflict, "this vault connection changed since you read it: look at it again"));
            }
        }
        self.connecting.borrow_mut().retain(|(s, _)| s != source);
        let removed = existing.is_some();
        if removed {
            js::kv_delete(&self.raw, &format!("{LINK_KEY}{source}"))?;
        }
        self.external_cache.borrow_mut().invalidate();
        Ok(format!("{{\"removed\":{removed}}}"))
    }

    #[inline(never)]
    pub(super) fn browse<'a>(&'a self, source: &'a str, item: Option<&'a str>) -> LocalBoxFuture<'a, CellResult<String>> {
        Box::pin(async move {
            self.source(source)?;
            let sealed = self.link_seal(source)?.ok_or_else(not_connected)?;
            let (sealed, auth) = self.open_link(source, sealed).await?;
            let (op, body) = match item {
                None => ("items", json!({ "auth": auth })),
                Some(item) => ("fields", json!({ "auth": auth, "item": item })),
            };
            let reply = decode_value(&self.adapter(source, op, body).await?)?;
            self.check_link(source, &sealed)?;
            if item.is_none() {
                let raw_items = reply.get("items").and_then(Value::as_array).ok_or_else(unavailable)?;
                let mut items = Vec::with_capacity(raw_items.len());
                for entry in raw_items {
                    let id = entry.get("item").and_then(Value::as_str).ok_or_else(unavailable)?;
                    let title = entry.get("title").and_then(Value::as_str).ok_or_else(unavailable)?;
                    items.push(json!({ "item": id, "title": title }));
                }
                Ok(json!({ "items": items }).to_string())
            } else {
                let raw_fields = reply.get("fields").and_then(Value::as_array).ok_or_else(unavailable)?;
                let raw_hosts = reply.get("hosts").and_then(Value::as_array).ok_or_else(unavailable)?;
                let mut fields = Vec::with_capacity(raw_fields.len());
                for entry in raw_fields {
                    let reference = entry.get("ref").and_then(Value::as_str).ok_or_else(unavailable)?;
                    let label = entry.get("label").and_then(Value::as_str).ok_or_else(unavailable)?;
                    fields.push(json!({ "ref": reference, "label": label }));
                }
                let mut hosts = Vec::with_capacity(raw_hosts.len());
                for host in raw_hosts {
                    hosts.push(Value::String(host.as_str().ok_or_else(unavailable)?.to_owned()));
                }
                Ok(json!({ "fields": fields, "hosts": hosts }).to_string())
            }
        })
    }

    pub(super) fn check_cache_revision(&self, revision: u64) -> CellResult<()> {
        if self.wiped.get() || self.external_cache.borrow().revision() != revision {
            return Err(not_connected());
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn resolve<'a>(&'a self, source: &'a str, refs: Vec<String>, revision: u64) -> LocalBoxFuture<'a, CellResult<Resolution>> {
        Box::pin(async move {
            if self.source(source).is_err() {
                return Err(not_connected());
            }
            assert!((1..=fragment_core::swap::PLACEHOLDERS_MAX).contains(&refs.len()));
            self.check_cache_revision(revision)?;
            let sealed = self.link_seal(source)?.ok_or_else(not_connected)?;
            let mut values = Vec::with_capacity(refs.len());
            let mut misses = Vec::new();
            {
                let now_ms = js::now_ms();
                // Refresh values within ADAPTER_TIMEOUT + 5s of their 5-minute
                // deadline to avoid crossing the hard cutoff during normal
                // in-flight I/O; multi-source fills still fail closed in fill().
                const REFRESH_MARGIN_MS: i64 = ADAPTER_TIMEOUT.as_millis() as i64 + 5_000;
                let mut cache = self.external_cache.borrow_mut();
                for reference in refs {
                    if let Some(value) = cache.get(source, &sealed, &reference, now_ms).filter(|v| v.live_for(now_ms, REFRESH_MARGIN_MS)) {
                        values.push((reference, value));
                    } else {
                        misses.push(reference);
                    }
                }
            }
            let hits = values.len();
            if misses.is_empty() {
                return Ok(Resolution { sealed, values, hits });
            }

            // Auth may reseal the same link when the host secret rotates.
            let (sealed, auth) = self.open_link(source, sealed).await?;
            self.check_cache_revision(revision)?;
            let asked_ms = js::now_ms();
            match self.external_cache.borrow().cooldown(source, asked_ms) {
                Some(cache::Cooldown::Auth) => return Err(not_connected()),
                Some(cache::Cooldown::Limited) => return Err(limited()),
                None => {}
            }
            let reply = self.adapter(source, "resolve", json!({ "auth": auth, "refs": misses })).await;
            self.check_cache_revision(revision)?;
            self.check_link(source, &sealed)?;
            let mut response = match reply {
                Ok(response) => decode_value(&response)?,
                Err(error) => {
                    // These codes from the adapter call represent whole-call
                    // refusals. A missing or malformed field below never pauses it.
                    let cooldown = match error.code {
                        ErrorCode::NotConnected => Some(cache::Cooldown::Auth),
                        ErrorCode::RateLimited => Some(cache::Cooldown::Limited),
                        _ => None,
                    };
                    if let Some(cooldown) = cooldown {
                        self.external_cache.borrow_mut().pause(source, cooldown, js::now_ms());
                    }
                    return Err(error);
                }
            };
            let resolved = response.get_mut("values").and_then(Value::as_object_mut).ok_or_else(unavailable)?;
            if resolved.values().any(|value| !value.is_string() && !value.is_null()) {
                return Err(unavailable());
            }
            for reference in misses {
                let Some(Value::String(text)) = resolved.remove(&reference) else {
                    return Err(not_connected());
                };
                let value = cache::Value::checked(text, asked_ms).ok_or_else(|| {
                    CellError::invalid(format!("an external field must be 1 to {} printable characters, with no space", rules::VALUE_MAX_BYTES))
                })?;
                values.push((reference, value));
            }
            Ok(Resolution { sealed, values, hits })
        })
    }

    /// The adapter is a private service binding. Local fleets use a loopback
    /// fake of the same protocol. Never include upstream bodies or exceptions
    /// in a refusal, as they may contain credentials.
    /// Boxing shares this I/O future across all four adapter operations
    /// and keeps the cell within its Wasm budget.
    #[inline(never)]
    fn adapter<'a>(&'a self, source: &'a str, op: &'static str, body: Value) -> LocalBoxFuture<'a, CellResult<Vec<u8>>> {
        Box::pin(async move {
            let local = self.adapters.local.as_deref();
            let base = local.unwrap_or("https://vault-adapter.internal");
            let headers = Headers::new();
            headers.set("content-type", "application/json")?;
            let mut init = RequestInit::new();
            init.with_method(Method::Post).with_headers(headers).with_redirect(RequestRedirect::Manual).with_body(Some(body.to_string().into()));
            let req = Request::new_with_init(&format!("{base}/{op}"), &init)?;
            let response = if local.is_some() {
                crate::cs::fetch_all(req, ADAPTER_TIMEOUT, ANSWER_MAX_BYTES).await
            } else {
                let service = self.env.service(&source_binding(source)).map_err(|_| unavailable())?;
                crate::cs::answer_all(async { Ok(service.fetch_request(req).await?) }, ADAPTER_TIMEOUT, ANSWER_MAX_BYTES).await
            }
            .map_err(|_| unavailable())?;
            if response.cut {
                return Err(unavailable());
            }
            if response.status != 200 {
                let error = decode_value(&response.body)?;
                return Err(match error["error"].as_str() {
                    Some("auth") if op == "connect" => CellError::new(ErrorCode::NotConnected, "use a valid token scoped to a single vault"),
                    Some("auth") => not_connected(),
                    Some("invalid") if op == "connect" => CellError::invalid("use a valid token scoped to a single vault"),
                    Some("invalid") => CellError::invalid("the vault adapter refused the item or field"),
                    Some("limited") => limited(),
                    _ => unavailable(),
                });
            }
            Ok(response.body)
        })
    }
}
