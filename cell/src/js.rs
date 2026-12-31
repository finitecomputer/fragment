//! The JavaScript surfaces workers-rs 0.8.5 does not wrap (the Worker
//! Loader, Durable Object facets, the Workflows binding, the AI binding's
//! options and multipart input, the Images binding, R2's read of a `Range` header as it came, and synchronous
//! storage transactions), and the blob store's calls, on workers-rs's R2.
//! Every `Reflect` call in the cell lives here, behind typed functions.

use fragment_core::facet::{self, Answer, LedgerRow, Mutated, Queried};
use fragment_proto::ErrorCode;
use worker::crypto::{DigestStream, DigestStreamAlgorithm};
use worker::js_sys::{self, Array, Function, Object, Promise, Reflect};
// the macro's generated code names `wasm_bindgen`: worker's re-export
use worker::wasm_bindgen::{self, closure::Closure, prelude::*, JsCast, JsValue};
use worker::wasm_bindgen_futures::JsFuture;
use worker::web_sys::{ReadableStream, WritableStream};
use worker::{Bucket, Env};

use crate::error::{CellError, CellResult};

fn js_message(e: &JsValue) -> String {
    e.dyn_ref::<js_sys::Error>()
        .map(|e| String::from(e.message()))
        .or_else(|| e.as_string())
        .unwrap_or_else(|| format!("{e:?}"))
}

fn get(obj: &JsValue, key: &str) -> CellResult<JsValue> {
    Reflect::get(obj, &JsValue::from_str(key)).map_err(|e| CellError::host(format!("{key}: {}", js_message(&e))))
}

fn set(obj: &Object, key: &str, value: impl Into<JsValue>) {
    let ok = Reflect::set(obj, &JsValue::from_str(key), &value.into()).expect("Reflect.set on a plain object");
    assert!(ok, "Reflect.set refused {key} on a plain object");
}

fn call(obj: &JsValue, method: &str, args: &[JsValue]) -> Result<JsValue, JsValue> {
    let f: Function = Reflect::get(obj, &JsValue::from_str(method))?
        .dyn_into()
        .map_err(|_| JsValue::from_str(&format!("{method} is not a function")))?;
    let list = Array::new();
    for a in args {
        list.push(a);
    }
    Reflect::apply(&f, obj, &list)
}

/// Awaits a promise or an RPC thenable (neither is `instanceof Promise`).
async fn settle(v: JsValue) -> Result<JsValue, JsValue> {
    JsFuture::from(Promise::resolve(&v)).await
}

pub(crate) fn to_js(v: &impl serde::Serialize) -> JsValue {
    js_sys::JSON::parse(&serde_json::to_string(v).expect("a value serializes")).expect("serde_json output is valid JSON")
}

pub(crate) fn from_js(v: &JsValue) -> Result<serde_json::Value, String> {
    if v.is_undefined() {
        return Ok(serde_json::Value::Null);
    }
    let text = js_sys::JSON::stringify(v).map_err(|e| format!("not JSON: {}", js_message(&e)))?;
    crate::json_text(&String::from(text)).map_err(|e| format!("not JSON: {e}"))
}

/// `obj.method(...args)`, settled (a value, a promise, or an RPC
/// thenable): for the objects entry.mjs hands the cell (a computer's
/// `ContainerHost`). A throw or a rejection is the host's failure, its
/// message kept.
#[cfg(feature = "computer")]
pub(crate) async fn invoke(obj: &JsValue, method: &str, args: &[JsValue]) -> CellResult<JsValue> {
    let out = call(obj, method, args).map_err(|e| CellError::host(format!("{method}: {}", js_message(&e))))?;
    settle(out).await.map_err(|e| CellError::host(format!("{method}: {}", js_message(&e))))
}

/// `obj.method(...args)` for a method that answers at once (no promise),
/// its answer as it is: a computer's `ContainerHost`'s `clock`.
#[cfg(feature = "computer")]
pub(crate) fn invoke_now(obj: &JsValue, method: &str, args: &[JsValue]) -> CellResult<JsValue> {
    call(obj, method, args).map_err(|e| CellError::host(format!("{method}: {}", js_message(&e))))
}

/// `obj[key]`.
#[cfg(feature = "computer")]
pub(crate) fn property(obj: &JsValue, key: &str) -> CellResult<JsValue> {
    get(obj, key)
}

/// `obj[key]` as text: a row's text column.
#[cfg(feature = "registry")]
pub(crate) fn text_property(obj: &JsValue, key: &str) -> CellResult<String> {
    get(obj, key)?.as_string().ok_or_else(|| CellError::host(format!("{key} is not text")))
}

/// `obj[key] = value`, on an object the cell reads and passes on (a row
/// the storage answered).
#[cfg(feature = "registry")]
pub(crate) fn set_property(obj: &JsValue, key: &str, value: &JsValue) -> CellResult<()> {
    match Reflect::set(obj, &JsValue::from_str(key), value) {
        Ok(true) => Ok(()),
        Ok(false) => Err(CellError::host(format!("{key} could not be set"))),
        Err(e) => Err(CellError::host(format!("{key}: {}", js_message(&e)))),
    }
}

/// `JSON.stringify(v)`: what the storage answered, written as JSON as it is.
#[cfg(feature = "registry")]
pub(crate) fn json_of(v: &JsValue) -> CellResult<String> {
    js_sys::JSON::stringify(v).map(String::from).map_err(|e| CellError::host(format!("not JSON: {}", js_message(&e))))
}

/// What the Worker Loader compiles for an app: the platform wrapper, the
/// limits it checks (`limits.js`, generated: `fragment_core::facet`), the
/// author's `app.mjs` (as `app.js`), and their `applib/` modules, with no
/// ambient network and bounded CPU. Read from the code row only when the
/// loader asks for it (`AppLoader`).
pub struct AppCode {
    /// The fragment its `FILES` and `SEARCH` capabilities are bound to.
    pub fragment: String,
    pub platform: &'static str,
    pub limits: &'static str,
    pub source: String,
    /// `applib/…` path → source.
    pub modules: std::collections::BTreeMap<String, String>,
    pub cpu_ms: u32,
}

/// The `app` facet of a Durable Object: author code in its own SQLite.
pub struct Facet {
    stub: JsValue,
    /// The facet table and this facet's name: a call that meets one of
    /// the runtime's limits on the facet stops it (`Facet::failed`).
    facets: JsValue,
    name: String,
}

/// The app facet's name, before its life's `@<incarnation>`: each life of
/// a fragment's name has its own (`Fragment::app_facet`).
pub const APP_FACET: &str = "app";

/// The capabilities an app's env holds: `FILES` and `SEARCH`, each bound
/// to `fragment` (`ctx.exports.Files({ props })`, the classes in entry.mjs).
fn app_env(ctx: &JsValue, fragment: &str) -> CellResult<Object> {
    let props = Object::new();
    set(&props, "fragment", fragment);
    let options = Object::new();
    set(&options, "props", props);
    let exports = get(ctx, "exports")?;
    let env = Object::new();
    for (name, class) in [("FILES", "Files"), ("SEARCH", "Search")] {
        let cap = call(&exports, class, &[options.clone().into()]).map_err(|e| CellError::host(format!("ctx.exports.{class}: {}", js_message(&e))))?;
        set(&env, name, cap);
    }
    Ok(env)
}

/// The worker code object `LOADER.get` asks its callback for.
fn worker_code(ctx: &JsValue, code: &AppCode) -> CellResult<Object> {
    let modules = Object::new();
    set(&modules, "platform.js", code.platform);
    set(&modules, facet::LIMITS_MODULE, code.limits);
    set(&modules, "app.js", code.source.as_str());
    for (path, source) in &code.modules {
        // typed: the Loader infers a module's type only from `.js` and `.py`
        let module = Object::new();
        set(&module, "js", source.as_str());
        set(&modules, path, module);
    }
    // CPU is each call's (the runaway guard); subrequests are left the
    // account's: Cloudflare counts a facet's across its calls for its life
    // (docs/technical-debt-ledger.md), and a facet without network makes
    // none but its capability calls
    let limits = Object::new();
    set(&limits, "cpuMs", code.cpu_ms);
    let worker_code = Object::new();
    set(&worker_code, "compatibilityDate", "2026-01-01");
    set(&worker_code, "mainModule", "platform.js");
    set(&worker_code, "modules", modules);
    set(&worker_code, "env", app_env(ctx, &code.fragment)?);
    set(&worker_code, "globalOutbound", JsValue::NULL);
    set(&worker_code, "limits", limits);
    Ok(worker_code)
}

/// A callback's failure, thrown into JavaScript as an Error.
fn thrown(message: &str) -> JsValue {
    js_sys::Error::new(message).into()
}

/// A JavaScript callback the cell hands to the runtime, owned by Rust for
/// the life of the activation: the runtime may call it any number of
/// times, or never (a callback made for one call and never called was
/// leaked with everything it held).
type Callback = Closure<dyn FnMut() -> Result<JsValue, JsValue>>;

/// How this fragment's app facet starts, made once per activation. Each
/// call only asks the facet table for the running facet (`facet`); the two
/// callbacks run when there is none. `start` names the worker the installed
/// code needs by its loader id and asks the loader for it; the loader runs
/// `get_code` only when it holds no worker by that id (the runtime keeps
/// `LOADER.get` workers by id and skips the callback on a hit), and
/// only then are the app's modules read and copied for it.
pub struct AppLoader {
    start: Callback,
    /// How many times this activation built worker code for the loader (a
    /// test hook reads it: `/test/fragment code-builds`).
    builds: std::rc::Rc<std::cell::Cell<u32>>,
    /// How many times this activation started the facet (a test lever
    /// counts its capability calls by start: `facet-calls`).
    starts: std::rc::Rc<std::cell::Cell<u32>>,
}

impl AppLoader {
    /// `id` answers the loader id of the code installed now; `code` answers
    /// the code for a loader id, or why it cannot (that id is not installed
    /// any more), read when the loader asks.
    pub fn new(
        ctx: &JsValue,
        env: &JsValue,
        id: impl Fn() -> Result<String, String> + 'static,
        code: impl Fn(&str) -> Result<AppCode, String> + 'static,
    ) -> AppLoader {
        let ctx_for_code = ctx.clone();
        let builds = std::rc::Rc::new(std::cell::Cell::new(0u32));
        let built = builds.clone();
        let get_code: Closure<dyn FnMut(String) -> Result<JsValue, JsValue>> = Closure::new(move |id: String| -> Result<JsValue, JsValue> {
            let app = code(&id).map_err(|why| thrown(&why))?;
            built.set(built.get() + 1);
            Ok(worker_code(&ctx_for_code, &app).map_err(|e| thrown(&e.message))?.into())
        });
        let env = env.clone();
        let starts = std::rc::Rc::new(std::cell::Cell::new(0u32));
        let started = starts.clone();
        let start: Callback = Closure::new(move || -> Result<JsValue, JsValue> {
            started.set(started.get() + 1);
            let id = id().map_err(|why| thrown(&why))?;
            // the loader calls its callback with no arguments: bound, it
            // is told which id it builds (a fresh bound function a call,
            // collected with it; the closure itself lives here)
            let bound = call(get_code.as_ref(), "bind", &[JsValue::NULL, JsValue::from_str(&id)])?;
            let loader = Reflect::get(&env, &JsValue::from_str("LOADER"))?;
            let worker = call(&loader, "get", &[JsValue::from_str(&id), bound])?;
            let class = call(&worker, "getDurableObjectClass", &["App".into()])?;
            let options = Object::new();
            set(&options, "class", class);
            Ok(options.into())
        });
        AppLoader { start, builds, starts }
    }

    pub fn builds(&self) -> u32 {
        self.builds.get()
    }

    pub fn starts(&self) -> u32 {
        self.starts.get()
    }

    /// The running app facet `name`, or a new one started from the
    /// installed code (the caller has checked there is some).
    pub fn facet(&self, ctx: &JsValue, name: &str) -> CellResult<Facet> {
        let facets = get(ctx, "facets")?;
        let stub = call(&facets, "get", &[name.into(), self.start.as_ref().clone()]).map_err(|e| CellError::host(format!("facets.get: {}", js_message(&e))))?;
        Ok(Facet { stub, facets, name: name.to_string() })
    }
}

/// Stops the running app facet `name` (its database stays), so the next
/// call starts the newly installed class.
pub fn abort_app_facet(ctx: &JsValue, name: &str, reason: &str) -> CellResult<()> {
    let facets = get(ctx, "facets")?;
    call(&facets, "abort", &[name.into(), js_sys::Error::new(reason).into()])
        .map_err(|e| CellError::host(format!("facets.abort: {}", js_message(&e))))?;
    Ok(())
}

/// A failure calling into the app facet: the author's (a throw, or
/// `Worker exceeded CPU time limit.`), unless the runtime refused the call
/// for now: each request may have at most 10 dynamic worker invocations in
/// flight (spike S1), so that one is the platform's, and says so. Both
/// carry `overloaded: true`; nothing retries on it.
fn facet_error(message: String) -> CellError {
    if message.contains("Dynamic worker concurrency limit exceeded") {
        CellError::new(ErrorCode::NodeFull, "this fragment's app is answering as many calls at once as it may; try again shortly")
    } else {
        CellError::new(ErrorCode::AppFailed, message)
    }
}

impl Facet {
    /// Stops the facet when `message` is a runtime limit on it (its
    /// subrequests, which last its life, or a call's CPU), so the next call
    /// starts it fresh, its whole budget again: a call's failure thrown
    /// (`failed`), or one the platform code caught and answered (a job's).
    pub fn stop_at_limit(&self, message: &str) {
        if facet::at_limit(message) {
            // the runtime's words, never (FIN-1108)
            if call(&self.facets, "abort", &[self.name.as_str().into(), js_sys::Error::new(message).into()]).is_err() {
                worker::console_error!("{}", serde_json::json!({ "event": "app.facet-unstopped" }));
            }
        }
    }

    /// A call's failure, its facet stopped at a runtime limit.
    fn failed(&self, message: String) -> CellError {
        self.stop_at_limit(&message);
        facet_error(message)
    }

    /// Forwards a request to the facet's `fetch` (the author's custom routes).
    pub async fn fetch(&self, req: worker::Request) -> CellResult<worker::Response> {
        let raw = JsValue::from(req.inner());
        let pending = call(&self.stub, "fetch", &[raw]).map_err(|e| self.failed(js_message(&e)))?;
        let out = settle(pending).await.map_err(|e| self.failed(js_message(&e)))?;
        let resp: worker_sys::web_sys::Response =
            out.dyn_into().map_err(|_| CellError::new(ErrorCode::AppFailed, "the app's fetch did not return a Response"))?;
        // The app's response has immutable headers; the platform adds its
        // own (cookies), so it answers a copy around the same body.
        let headers = worker_sys::web_sys::Headers::new_with_headers(&resp.headers()).map_err(|e| CellError::host(js_message(&e)))?;
        let init = worker_sys::web_sys::ResponseInit::new();
        init.set_status(resp.status());
        init.set_headers(&headers);
        let copy = worker_sys::web_sys::Response::new_with_opt_readable_stream_and_init(resp.body().as_ref(), &init).map_err(|e| CellError::host(js_message(&e)))?;
        // the app's answer is never the platform's refusal, whatever it sent
        Ok(crate::error::foreign(worker::Response::from(copy))?)
    }

    /// Calls a platform method on the facet (a job's `__job`). An
    /// exception from author code comes back as `AppFailed`.
    pub async fn call(&self, method: &str, args: &[serde_json::Value]) -> CellResult<serde_json::Value> {
        let args: Vec<JsValue> = args.iter().map(to_js).collect();
        let out = self.invoke(method, &args).await?;
        from_js(&out).map_err(CellError::host)
    }

    async fn invoke(&self, method: &str, args: &[JsValue]) -> CellResult<JsValue> {
        let pending = call(&self.stub, method, args).map_err(|e| self.failed(js_message(&e)))?;
        settle(pending).await.map_err(|e| self.failed(js_message(&e)))
    }

    /// A platform method's answer, the JSON text it made (platform.mjs):
    /// one copy across, nothing stringified or parsed on the way. An answer
    /// that is not text is the app's failure: author code shares the
    /// platform code's realm and can break it.
    async fn answer_text(&self, method: &str, args: &[JsValue]) -> CellResult<String> {
        let out = self.invoke(method, args).await?;
        out.as_string().ok_or_else(|| app_answer(method, "not JSON text".into()))
    }

    /// Runs a query: `__query(op, input, meta)`, the input as its canonical JSON text.
    pub async fn query(&self, op: &str, input: &str, meta: &serde_json::Value) -> CellResult<Answer<Queried>> {
        let text = self.answer_text("__query", &[op.into(), input.into(), to_js(meta)]).await?;
        facet::decode(&text).map_err(|why| app_answer("__query", why))
    }

    /// Runs a mutation: `__mutate(ledger id, op, input sha, input, meta)`.
    pub async fn mutate(&self, m: Mutation<'_>) -> CellResult<Answer<Mutated>> {
        let args = [m.ledger_id.into(), m.op.into(), m.input_sha.into(), m.input.into(), to_js(m.meta)];
        let text = self.answer_text("__mutate", &args).await?;
        facet::decode(&text).map_err(|why| app_answer("__mutate", why))
    }

    /// The facet's ledger row for a ledger id: `__ledger(id)`.
    pub async fn ledger(&self, ledger_id: &str) -> CellResult<Option<LedgerRow>> {
        let text = self.answer_text("__ledger", &[ledger_id.into()]).await?;
        facet::decode_ledger(&text).map_err(|why| app_answer("__ledger", why))
    }
}

/// One mutation's call into the facet.
pub struct Mutation<'a> {
    pub ledger_id: &'a str,
    pub op: &'a str,
    pub input_sha: &'a str,
    /// The input's canonical JSON text, as it was hashed.
    pub input: &'a str,
    pub meta: &'a serde_json::Value,
}

/// An answer the platform code never gives: the app's realm broke it.
fn app_answer(method: &str, why: String) -> CellError {
    CellError::new(ErrorCode::AppFailed, format!("the app facet's {method} answered what its platform code never does: {why}"))
}

/// Stops the app facet `name` and deletes its database (a deleted
/// fragment), waiting until the runtime has.
pub async fn delete_app_facet(ctx: &JsValue, name: &str) -> CellResult<()> {
    let facets = get(ctx, "facets")?;
    let done = call(&facets, "delete", &[name.into()]).map_err(|e| CellError::host(format!("facets.delete: {}", js_message(&e))))?;
    JsFuture::from(Promise::resolve(&done)).await.map_err(|e| CellError::host(format!("facets.delete: {}", js_message(&e))))?;
    Ok(())
}

/// A binding of the node's; `section` is where wrangler.jsonc declares it.
fn binding(env: &JsValue, name: &str, section: &str) -> CellResult<JsValue> {
    let binding = get(env, name)?;
    if binding.is_undefined() {
        return Err(CellError::host(format!("this node has no {name} binding (wrangler.jsonc `{section}`)")));
    }
    Ok(binding)
}

/// The Workflows binding that runs jobs (`JOBS`, class `Job` in entry.mjs).
fn jobs(env: &JsValue) -> CellResult<JsValue> {
    binding(env, "JOBS", "workflows")
}

/// Starts jobs' Workflow instances, `(id, params)` each, in one
/// `createBatch` (at most 100); an instance that already exists is left
/// as it is, so starting twice is harmless.
pub async fn jobs_create_batch(env: &JsValue, items: &[(&str, &serde_json::Value)]) -> CellResult<()> {
    let batch = Array::new();
    for (id, params) in items {
        let item = Object::new();
        set(&item, "id", *id);
        set(&item, "params", to_js(params));
        batch.push(&item);
    }
    await_js(call(&jobs(env)?, "createBatch", &[batch.into()]), "createBatch").await?;
    Ok(())
}

/// A Workflow instance's `status()`: `{status, error?, output?}`, or
/// `None` when the binding has no such instance.
pub async fn jobs_status(env: &JsValue, id: &str) -> Result<Option<serde_json::Value>, String> {
    let binding = jobs(env).map_err(|e| e.message)?;
    let instance = match settle(call(&binding, "get", &[id.into()]).map_err(|e| js_message(&e))?).await {
        Ok(instance) => instance,
        Err(e) if fragment_core::steps::no_such_instance(&js_message(&e)) => return Ok(None),
        Err(e) => return Err(js_message(&e)),
    };
    let status = settle(call(&instance, "status", &[]).map_err(|e| js_message(&e))?).await.map_err(|e| js_message(&e))?;
    from_js(&status).map(Some)
}

/// The fleet's blob store (`BLOBS`, an R2 binding over the fleet bucket).
/// The platform's bucket of blobs, pictures, exports and saves; the
/// functions that take a bucket's binding name take this, or the move's
/// `STAGE` (migrations.rs).
pub const BLOBS: &str = "BLOBS";

fn blobs(env: &Env) -> CellResult<Bucket> {
    Ok(env.bucket(BLOBS)?)
}

async fn await_js(v: Result<JsValue, JsValue>, what: &str) -> CellResult<JsValue> {
    let pending = v.map_err(|e| CellError::host(format!("{what}: {}", js_message(&e))))?;
    settle(pending).await.map_err(|e| CellError::host(format!("{what}: {}", js_message(&e))))
}

/// Streams `body`, `size` bytes as its upload declared, into the blob
/// store at `key`, each chunk hashed (`crypto.DigestStream`) before it is
/// handed on: in series, so a sender faster than the store fills nothing
/// (a `tee`'s branch would hold all the store had not read yet). A body of
/// another length fails the store, and so does one that is not the bytes
/// `sha` names: R2 checks it as it stores them, so no step, however it
/// ends, leaves other bytes under that name to be served (Codex's round on
/// 6f714bbde). Answers its SHA-256 hex, which is not `sha` when R2 refused
/// it for that.
pub async fn blob_put(env: &Env, key: &str, body: ReadableStream, size: u64, sha: &str) -> CellResult<String> {
    use futures_util::TryStreamExt;
    let expected = hex::decode(sha).map_err(|_| CellError::invalid(format!("{sha} is no SHA-256")))?;
    let digest = DigestStream::new(DigestStreamAlgorithm::Sha256);
    let writer = digest.raw().get_writer().map_err(|e| CellError::host(format!("hashing the blob: {}", js_message(&e))))?;
    let hashing = writer.clone();
    let hashed = worker::ByteStream::from(body).and_then(move |chunk| {
        let hashing = hashing.clone();
        async move {
            JsFuture::from(hashing.write_with_chunk(&js_sys::Uint8Array::from(chunk.as_slice()))).await.map_err(|e| worker::Error::RustError(format!("hashing the blob: {}", js_message(&e))))?;
            Ok(chunk)
        }
    });
    let put = blobs(env)?.put(key, worker::FixedLengthStream::wrap(hashed, size)).sha256(expected).execute().await;
    JsFuture::from(writer.close()).await.map_err(|e| CellError::host(format!("hashing the blob: {}", js_message(&e))))?;
    let got = hex::encode(digest.digest().await?.to_vec());
    match put {
        Ok(_) => Ok(got),
        Err(_) if got != sha => Ok(got),
        Err(e) => Err(CellError::host(format!("storing the blob: {e}"))),
    }
}

/// Reads a request's body to its end, keeping nothing, when nothing read
/// it: the router streams a blob upload from its client, and its stream
/// still flowing after the answer is an error there ("can't read from
/// request stream after response has been sent"), so an answer that
/// needed none of the bytes (a refusal, bytes already stored) waits for
/// them first.
pub async fn drain(req: &worker::Request) -> CellResult<()> {
    let inner = req.inner();
    let Some(body) = inner.body() else { return Ok(()) };
    if inner.body_used() || body.locked() {
        return Ok(());
    }
    let sink = WritableStream::new().map_err(|e| CellError::host(format!("WritableStream: {}", js_message(&e))))?;
    JsFuture::from(body.pipe_to(&sink)).await.map_err(|e| CellError::host(format!("draining the body: {}", js_message(&e))))?;
    Ok(())
}

/// Sends messages to a queue binding (`sendBatch`, at most 100 a call),
/// through the binding itself: its bodies are JSON values already.
pub async fn queue_send(env: &JsValue, binding: &str, bodies: &[serde_json::Value]) -> CellResult<()> {
    let queue = self::binding(env, binding, "queues")?;
    for chunk in bodies.chunks(100) {
        let list = Array::new();
        for b in chunk {
            let m = Object::new();
            set(&m, "body", to_js(b));
            list.push(&m);
        }
        await_js(call(&queue, "sendBatch", &[list.into()]), "sendBatch").await?;
    }
    Ok(())
}

/// A queue message's body, the JSON value a cell sent (`queue_send`), as
/// its JSON text: for serde_json to read as the routes read theirs, so its
/// types have that one decoder in the Wasm and not a second,
/// serde_wasm_bindgen one (`worker::Message::try_from`): the meter queue's
/// `MeterRow` alone was a 44 KB visitor.
pub(crate) fn queue_text(raw: &worker::RawMessage) -> Result<String, String> {
    let text = js_sys::JSON::stringify(&raw.body()).map_err(|e| format!("not JSON: {}", js_message(&e)))?;
    Ok(String::from(text))
}

/// A request to the Browser Rendering binding (`BROWSER`, wrangler.jsonc
/// `browser`), through its `fetch`: the routes `@cloudflare/puppeteer`
/// speaks to it, a WebSocket upgrade among them (card.rs).
pub async fn browser_fetch(env: &JsValue, req: worker::Request) -> CellResult<worker::Response> {
    let browser = self::binding(env, "BROWSER", "browser")?;
    let out = await_js(call(&browser, "fetch", &[JsValue::from(req.inner())]), "BROWSER").await?;
    let resp: worker_sys::web_sys::Response = out.dyn_into().map_err(|_| CellError::host("BROWSER answered no Response"))?;
    Ok(worker::Response::from(resp))
}

/// Stores bytes at `key` in `bucket` (a binding's name).
pub async fn blob_put_bytes(env: &Env, bucket: &str, key: &str, bytes: &[u8]) -> CellResult<()> {
    env.bucket(bucket)?.put(key, bytes.to_vec()).execute().await?;
    Ok(())
}

/// Sets the Durable Object's alarm at `at_ms`, not waiting for it: its
/// storage's writes are ordered and its output gate holds the answer until
/// they are durable.
pub fn set_alarm(state: &JsValue, at_ms: i64) -> CellResult<()> {
    let storage = get(state, "storage")?;
    call(&storage, "setAlarm", &[JsValue::from_f64(at_ms as f64)]).map_err(|e| CellError::host(format!("setAlarm: {}", js_message(&e))))?;
    Ok(())
}

/// `storage.put(key, value, { allowUnconfirmed: true })`: a write the
/// output gate does not hold the answer for, Cloudflare's own option for a
/// write the answer need not wait on (a crash can lose it); celld honors it
/// the same way. Settles once the write is in the object's storage.
pub async fn storage_put_unconfirmed(state: &JsValue, key: &str, value: &JsValue) -> CellResult<()> {
    let storage = get(state, "storage")?;
    let options = Object::new();
    Reflect::set(&options, &JsValue::from_str("allowUnconfirmed"), &JsValue::TRUE).map_err(|e| CellError::host(format!("put options: {}", js_message(&e))))?;
    let put = call(&storage, "put", &[JsValue::from_str(key), value.clone(), options.into()]).map_err(|e| CellError::host(format!("put: {}", js_message(&e))))?;
    settle(put).await.map(|_| ()).map_err(|e| CellError::host(format!("put: {}", js_message(&e))))
}

/// A blob's size, or `None` when absent.
pub async fn blob_head(env: &Env, key: &str) -> CellResult<Option<u64>> {
    Ok(blobs(env)?.head(key).await?.map(|o| o.size()))
}

/// An object's size in `bucket` (a binding's name), or `None` when absent.
pub async fn object_size(env: &Env, bucket: &str, key: &str) -> CellResult<Option<u64>> {
    Ok(env.bucket(bucket)?.head(key).await?.map(|o| o.size()))
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = TransformStream)]
    type PassThrough;
    #[wasm_bindgen(constructor, js_class = "TransformStream")]
    fn new() -> PassThrough;
    #[wasm_bindgen(js_name = ReadableStream)]
    type Passed;
    #[wasm_bindgen(method, js_name = pipeThrough)]
    fn pipe_through(this: &Passed, through: &PassThrough) -> JsValue;
}

/// A body one object passes on to another (a `ReadableStream`), piped
/// through a fresh `TransformStream` of its own. On Cloudflare, a Durable
/// Object's answer's body passed as it is into a request to a third object
/// arrives with one 4 KiB chunk moved ahead of the one to three before it,
/// within its first 28 KiB, in 7 to 17% of such transfers: Cloudflare's
/// reorder (FIN-775). A stream between them stops it (0 of 565). The
/// SHA-256 each such body carries, checked where it lands, and its bounded
/// re-asks stay as the net.
pub fn passed_on(body: JsValue) -> JsValue {
    body.unchecked_ref::<Passed>().pipe_through(&PassThrough::new())
}

/// `before`, a stream of `size` bytes, then `after`, as one body of their
/// whole length (a `FixedLengthStream`, which a fetch sends with its
/// `content-length`): a form around a file too big to hold
/// (`multipart::around`; cell/src/jobs.rs), its chunks handed on as they
/// are read. A stream of another length fails the request.
pub fn between(before: Vec<u8>, body: ReadableStream, size: u64, after: Vec<u8>) -> JsValue {
    use futures_util::StreamExt;
    let length = before.len() as u64 + size + after.len() as u64;
    let parts = futures_util::stream::iter([Ok(before)]).chain(worker::ByteStream::from(body)).chain(futures_util::stream::iter([Ok(after)]));
    worker::Data::from(worker::FixedLengthStream::wrap(parts, length)).into()
}

/// The SHA-256 (hex) and CRC-32 of a stream's bytes, read to its end:
/// each chunk summed here for its CRC-32 (a zip's own check of a file,
/// which nothing native computes), then handed to `crypto.DigestStream`,
/// in series, as `blob_put` hashes.
pub async fn digest_and_crc(body: ReadableStream) -> CellResult<(String, u32)> {
    use futures_util::StreamExt;
    let digest = DigestStream::new(DigestStreamAlgorithm::Sha256);
    let writer = digest.raw().get_writer().map_err(|e| CellError::host(format!("hashing the bytes: {}", js_message(&e))))?;
    let mut crc = crc32fast::Hasher::new();
    let mut chunks = worker::ByteStream::from(body);
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|e| CellError::host(format!("reading the bytes: {e}")))?;
        crc.update(&chunk);
        JsFuture::from(writer.write_with_chunk(&js_sys::Uint8Array::from(chunk.as_slice()))).await.map_err(|e| CellError::host(format!("hashing the bytes: {}", js_message(&e))))?;
    }
    JsFuture::from(writer.close()).await.map_err(|e| CellError::host(format!("hashing the bytes: {}", js_message(&e))))?;
    Ok((hex::encode(digest.digest().await?.to_vec()), crc.finalize()))
}

/// The SHA-256 (hex) and length of a stream's bytes, read to its end
/// through `crypto.DigestStream` as `blob_put` hashes, keeping none of
/// them; `None` once they pass `max`, where reading stops.
pub async fn digest_within(body: ReadableStream, max: u64) -> CellResult<Option<(String, u64)>> {
    use futures_util::StreamExt;
    let digest = DigestStream::new(DigestStreamAlgorithm::Sha256);
    let writer = digest.raw().get_writer().map_err(|e| CellError::host(format!("hashing the bytes: {}", js_message(&e))))?;
    let mut size: u64 = 0;
    let mut chunks = worker::ByteStream::from(body);
    // bounded: reading stops at the chunk that passes `max`
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|e| CellError::host(format!("reading the bytes: {e}")))?;
        size += chunk.len() as u64;
        if size > max {
            let _ = JsFuture::from(writer.abort()).await;
            return Ok(None);
        }
        JsFuture::from(writer.write_with_chunk(&js_sys::Uint8Array::from(chunk.as_slice()))).await.map_err(|e| CellError::host(format!("hashing the bytes: {}", js_message(&e))))?;
    }
    JsFuture::from(writer.close()).await.map_err(|e| CellError::host(format!("hashing the bytes: {}", js_message(&e))))?;
    Ok(Some((hex::encode(digest.digest().await?.to_vec()), size)))
}

/// A blob's bytes as a stream: (body, whole size, the served range as
/// (offset, length) when `range` asked for one), or `None` when absent.
pub struct BlobBody {
    pub body: worker_sys::web_sys::ReadableStream,
    pub size: u64,
    pub range: Option<(u64, u64)>,
}

/// The request's own `Range` header goes to R2 as it came, which reads it
/// (workers-rs's `get` takes only a parsed range).
pub async fn blob_get(env: &Env, bucket: &str, key: &str, range: Option<&str>) -> CellResult<Option<BlobBody>> {
    let options = Object::new();
    if let Some(r) = range {
        let headers = worker_sys::web_sys::Headers::new().map_err(|e| CellError::host(js_message(&e)))?;
        headers.set("range", r).map_err(|e| CellError::host(js_message(&e)))?;
        set(&options, "range", JsValue::from(headers));
    }
    let object = await_js(call(env.bucket(bucket)?.as_ref(), "get", &[key.into(), options.into()]), "get").await?;
    if object.is_null() || object.is_undefined() {
        return Ok(None);
    }
    let size = get(&object, "size")?.as_f64().unwrap_or(0.0) as u64;
    let served = get(&object, "range")?;
    let range = if range.is_some() && !served.is_undefined() && !served.is_null() {
        let offset = get(&served, "offset")?.as_f64().unwrap_or(0.0) as u64;
        let length = get(&served, "length")?.as_f64().map_or(size.saturating_sub(offset), |l| l as u64);
        Some((offset, length))
    } else {
        None
    };
    let body = get(&object, "body")?.dyn_into().map_err(|_| CellError::host("a blob without a body stream"))?;
    Ok(Some(BlobBody { body, size, range }))
}

/// `length` bytes of `key` from `offset`, read whole (a piece: the caller
/// bounds it), or `None` when the object is absent.
pub async fn blob_range(env: &Env, key: &str, offset: u64, length: u64) -> CellResult<Option<Vec<u8>>> {
    assert!(length > 0, "a range reads something");
    let got = blobs(env)?.get(key).range(worker::Range::OffsetWithLength { offset, length }).execute().await?;
    let Some(object) = got else { return Ok(None) };
    let body = object.body().ok_or_else(|| CellError::host(format!("{key} has no body")))?;
    Ok(Some(body.bytes().await?))
}

/// Starts a multipart upload at `key` in `bucket` (a binding's name),
/// typed `content_type`: its id.
pub async fn upload_start(env: &Env, bucket: &str, key: &str, content_type: &str) -> CellResult<String> {
    let metadata = worker::HttpMetadata { content_type: Some(content_type.to_string()), ..Default::default() };
    let upload = env.bucket(bucket)?.create_multipart_upload(key).http_metadata(metadata).execute().await?;
    Ok(upload.upload_id().await)
}

/// Uploads part `part` (from 1) of the upload `upload` at `key`: its etag.
/// The same part again replaces it. `body` is its bytes, or a request's
/// own stream of the length it declared, which R2 reads unbuffered.
pub async fn upload_part(env: &Env, bucket: &str, key: &str, upload: &str, part: u16, body: impl Into<worker::Data>) -> CellResult<String> {
    assert!(part >= 1, "parts count from 1");
    let uploaded = env.bucket(bucket)?.resume_multipart_upload(key, upload)?.upload_part(part, body).await?;
    Ok(uploaded.etag())
}

/// Completes the upload with `parts` (number, etag), in order: the
/// object's size. workers-rs takes only the parts its own calls answered,
/// so the list goes as R2's binding takes it.
pub async fn upload_complete(env: &Env, bucket: &str, key: &str, upload: &str, parts: &[(u16, String)]) -> CellResult<u64> {
    assert!(!parts.is_empty() && parts.windows(2).all(|w| w[0].0 < w[1].0), "a completion names its parts once each, in order");
    let bucket = env.bucket(bucket)?;
    let pending = await_js(call(bucket.as_ref(), "resumeMultipartUpload", &[key.into(), upload.into()]), "resumeMultipartUpload").await?;
    let list = Array::new();
    for (n, etag) in parts {
        let p = Object::new();
        set(&p, "partNumber", JsValue::from_f64(f64::from(*n)));
        set(&p, "etag", etag.as_str());
        list.push(&p);
    }
    let object = await_js(call(&pending, "complete", &[list.into()]), "complete").await?;
    get(&object, "size")?.as_f64().map(|s| s as u64).ok_or_else(|| CellError::host("a completed upload names no size"))
}

/// Aborts the upload: its parts go. One already gone (completed, aborted,
/// or expired) is no failure.
pub async fn upload_abort(env: &Env, bucket: &str, key: &str, upload: &str) -> CellResult<()> {
    match env.bucket(bucket)?.resume_multipart_upload(key, upload)?.abort().await {
        Ok(()) => Ok(()),
        Err(e) if e.to_string().contains("NoSuchUpload") || e.to_string().contains("10024") => Ok(()),
        Err(e) => Err(e.into()),
    }
}

pub async fn blob_delete(env: &Env, bucket: &str, keys: &[String]) -> CellResult<()> {
    Ok(env.bucket(bucket)?.delete_multiple(keys.to_vec()).await?)
}

/// The first page of keys under `prefix` in `bucket` (a binding's name),
/// and whether there are more.
pub async fn blob_list(env: &Env, bucket: &str, prefix: &str) -> CellResult<(Vec<String>, bool)> {
    let listed = env.bucket(bucket)?.list().prefix(prefix).execute().await?;
    Ok((listed.objects().iter().map(|o| o.key()).collect(), listed.truncated()))
}

/// The bytes `bucket` (a binding's name) holds under `prefix`, as R2 lists
/// them, at most `pages` pages (1000 objects each) and none after
/// `until_ms` (a page that has not answered by then is given up): none when
/// that was not the whole of it. Each object is handed to `each` (its key
/// below `prefix`, its size) as it is listed. A computer's disk is counted
/// so for its owner's ledger (computer/object.rs `Count`).
#[cfg(feature = "computer")]
pub async fn blob_bytes_under(env: &Env, bucket: &str, prefix: &str, pages: usize, until_ms: i64, each: &mut dyn FnMut(&str, u64)) -> CellResult<Option<u64>> {
    assert!(prefix.ends_with('/') && pages > 0, "a prefix of its own, a bounded number of pages");
    let bucket = env.bucket(bucket)?;
    let (mut bytes, mut after) = (0u64, None::<String>);
    for _ in 0..pages {
        let mut listing = bucket.list().prefix(prefix);
        if let Some(a) = after.take() {
            listing = listing.start_after(a);
        }
        let left = u64::try_from(until_ms - now_ms()).unwrap_or(0);
        let listed = match futures_util::future::select(Box::pin(listing.execute()), Box::pin(worker::Delay::from(std::time::Duration::from_millis(left)))).await {
            futures_util::future::Either::Left((listed, _)) => listed?,
            futures_util::future::Either::Right(_) => return Ok(None),
        };
        let objects = listed.objects();
        for o in &objects {
            each(o.key().strip_prefix(prefix).unwrap_or_default(), o.size());
        }
        bytes = objects.iter().map(|o| o.size()).fold(bytes, u64::saturating_add);
        if !listed.truncated() {
            return Ok(Some(bytes));
        }
        after = Some(objects.last().map(|o| o.key()).ok_or_else(|| CellError::host("R2 listed an empty page with more after it"))?);
    }
    Ok(None)
}

/// An object as R2 lists it: its key, size and upload time (ms).
pub struct Listed {
    pub key: String,
    pub size: u64,
    pub uploaded_ms: i64,
}

/// What `bucket` (a binding's name) holds under `prefix`, in key order, at
/// most `pages` pages (1000 objects each): the objects, and whether that was
/// all of them. The cleaner's listing of a disk (cleaner.rs).
pub async fn blob_listed(env: &Env, bucket: &str, prefix: &str, pages: usize) -> CellResult<(Vec<Listed>, bool)> {
    assert!(prefix.ends_with('/') && pages > 0, "a prefix of its own, a bounded number of pages");
    let bucket = env.bucket(bucket)?;
    let (mut out, mut after) = (Vec::new(), None::<String>);
    for _ in 0..pages {
        let mut listing = bucket.list().prefix(prefix);
        if let Some(a) = after.take() {
            listing = listing.start_after(a);
        }
        let listed = listing.execute().await?;
        out.extend(listed.objects().iter().map(|o| Listed { key: o.key(), size: o.size(), uploaded_ms: o.uploaded().as_millis() as i64 }));
        if !listed.truncated() {
            return Ok((out, true));
        }
        after = Some(out.last().map(|o| o.key.clone()).ok_or_else(|| CellError::host("R2 listed an empty page with more after it"))?);
    }
    Ok((out, false))
}

/// Puts `bytes` at `key` in `bucket` (a binding's name) only if nothing is
/// there (`if-none-match: *`, as a disk's route puts, cell/fpac.mjs), R2
/// checking them against their SHA-256 as it stores them: whether it was
/// put. A compaction's new objects (cleaner.rs).
pub async fn blob_put_new(env: &Env, bucket: &str, key: &str, bytes: &[u8], sha256: &[u8; 32]) -> CellResult<bool> {
    let bucket = env.bucket(bucket)?;
    let only = worker::web_sys::Headers::new().map_err(|e| CellError::host(format!("headers: {}", js_message(&e))))?;
    only.set("if-none-match", "*").map_err(|e| CellError::host(format!("headers: {}", js_message(&e))))?;
    let options = Object::new();
    set(&options, "onlyIf", only);
    set(&options, "sha256", js_sys::Uint8Array::from(&sha256[..]).buffer());
    let put = await_js(call(bucket.as_ref(), "put", &[key.into(), js_sys::Uint8Array::from(bytes).into(), options.into()]), "put").await?;
    Ok(!put.is_null())
}

/// The whole object `key` in `bucket`, at most `max` bytes, and the SHA-256
/// R2 recorded of it as it was put (none recorded: none); none when absent
/// or past `max`.
pub async fn blob_whole(env: &Env, bucket: &str, key: &str, max: u64) -> CellResult<Option<(Vec<u8>, Option<[u8; 32]>)>> {
    let bucket = env.bucket(bucket)?;
    let Some(head) = bucket.head(key).await? else { return Ok(None) };
    if head.size() > max {
        return Ok(None);
    }
    let Some(object) = bucket.get(key).execute().await? else { return Ok(None) };
    let sum = object.checksum().sha256.and_then(|s| <[u8; 32]>::try_from(s.as_slice()).ok());
    let body = object.body().ok_or_else(|| CellError::host(format!("{key} came with no body")))?.bytes().await?;
    Ok(Some((body, sum)))
}

/// Deletes what `bucket` (a binding's name) holds under `prefix`, at most
/// `pages` pages (R2's list, up to 1000 keys each) a call: how many it
/// deleted, and whether any are left (the caller's to call again). A
/// deleted fragment's blobs (ended.rs), a wiped computer's saves
/// (computer.rs) and a move's stages done with (migrations.rs) go so.
pub async fn blob_delete_under(env: &Env, bucket: &str, prefix: &str, pages: usize) -> CellResult<(u64, bool)> {
    assert!(prefix.ends_with('/') && pages > 0, "a prefix of its own, a bounded number of pages");
    let mut deleted = 0u64;
    for _ in 0..pages {
        // each page listed is deleted, so the next list starts afresh
        let (keys, more) = blob_list(env, bucket, prefix).await?;
        assert!(keys.iter().all(|k| k.starts_with(prefix)), "a listing under a prefix answers keys under it");
        if !keys.is_empty() {
            blob_delete(env, bucket, &keys).await?;
            deleted += keys.len() as u64;
        }
        if !more {
            return Ok((deleted, false));
        }
    }
    Ok((deleted, true))
}

/// The synchronous key-value storage of the Durable Object whose state is
/// `state` (`storage.kv`, a SQLite-backed object's): one transaction with
/// its SQL, nothing awaited, so a read, a check and a write stay one turn.
/// workers-rs 0.8.5 binds no `kv`, so it is called by name, as
/// `transaction_sync` calls `transactionSync`. Its keys sit outside the
/// object's tables and its schema's steps: a release that never wrote one
/// never reads one, so what is kept here needs no step a rollback would
/// refuse (the Vault's asks, docs/secrets.md "An agent asks").
fn kv(state: &JsValue) -> CellResult<JsValue> {
    get(&get(state, "storage")?, "kv")
}

/// `storage.kv.get(key)`: the string kept under `key`, or none.
pub fn kv_get(state: &JsValue, key: &str) -> CellResult<Option<String>> {
    let v = call(&kv(state)?, "get", &[JsValue::from_str(key)]).map_err(|e| CellError::host(format!("kv.get: {}", js_message(&e))))?;
    if v.is_undefined() || v.is_null() {
        return Ok(None);
    }
    v.as_string().map(Some).ok_or_else(|| CellError::host(format!("kv.get {key}: not a string")))
}

/// `storage.kv.put(key, value)`.
pub fn kv_put(state: &JsValue, key: &str, value: &str) -> CellResult<()> {
    call(&kv(state)?, "put", &[JsValue::from_str(key), JsValue::from_str(value)]).map(|_| ()).map_err(|e| CellError::host(format!("kv.put: {}", js_message(&e))))
}

/// `storage.kv.delete(key)`.
pub fn kv_delete(state: &JsValue, key: &str) -> CellResult<()> {
    call(&kv(state)?, "delete", &[JsValue::from_str(key)]).map(|_| ()).map_err(|e| CellError::host(format!("kv.delete: {}", js_message(&e))))
}

/// `storage.kv.list({ prefix })`: each key under `prefix` and its string,
/// in key order.
pub fn kv_list(state: &JsValue, prefix: &str) -> CellResult<Vec<(String, String)>> {
    let options = Object::new();
    set(&options, "prefix", prefix);
    let listed = call(&kv(state)?, "list", &[options.into()]).map_err(|e| CellError::host(format!("kv.list: {}", js_message(&e))))?;
    let each = js_sys::try_iter(&listed).map_err(|e| CellError::host(format!("kv.list: {}", js_message(&e))))?.ok_or_else(|| CellError::host("kv.list: not iterable"))?;
    let mut out = vec![];
    for entry in each {
        let pair: Array = entry.map_err(|e| CellError::host(format!("kv.list: {}", js_message(&e))))?.dyn_into().map_err(|_| CellError::host("kv.list: an entry is no pair"))?;
        let (Some(key), Some(value)) = (pair.get(0).as_string(), pair.get(1).as_string()) else {
            return Err(CellError::host(format!("kv.list {prefix}: an entry not of strings")));
        };
        out.push((key, value));
    }
    Ok(out)
}

/// Runs `f` as one `storage.transactionSync` of the Durable Object whose
/// state is `state` (workers-rs 0.8.5 has no synchronous transaction): it
/// commits when `f` answers `Ok`, and rolls back when `f` answers `Err`,
/// which is thrown into the runtime so that it rolls back, then answered
/// here as it was. `f` is synchronous, as SQL in a Durable Object is: no
/// other event runs inside it.
pub fn transaction_sync<T: 'static>(state: &JsValue, f: impl FnOnce() -> CellResult<T> + 'static) -> CellResult<T> {
    let storage = get(state, "storage")?;
    let slot: std::rc::Rc<std::cell::RefCell<Option<CellResult<T>>>> = std::rc::Rc::default();
    let out = slot.clone();
    let body = Closure::once(move || -> Result<JsValue, JsValue> {
        let answer = f();
        let failed = answer.is_err();
        *out.borrow_mut() = Some(answer);
        if failed {
            return Err(thrown("rolled back"));
        }
        Ok(JsValue::UNDEFINED)
    });
    let ran = call(&storage, "transactionSync", &[body.as_ref().clone()]);
    let answered = slot.borrow_mut().take();
    match (ran, answered) {
        (Ok(_), Some(Ok(v))) => Ok(v),
        // f's own refusal: the runtime rolled back and threw it back here
        (Err(_), Some(Err(e))) => Err(e),
        // f answered, and the commit failed; or the runtime never ran f
        (Err(e), _) => Err(CellError::host(format!("transactionSync: {}", js_message(&e)))),
        (Ok(_), Some(Err(_))) => unreachable!("transactionSync returned past a callback that threw"),
        (Ok(_), None) => unreachable!("transactionSync returned without running its callback"),
    }
}

/// A platform agent's request through the cell's egress, on `route`
/// (`api` or `model`): its runtime object's `ctx.platform.egress`
/// (entry.mjs's `FiniteAgent`), which hands it to the cell's module
/// (finite_agent.rs `PlatformEgress`) in this isolate.
#[cfg(feature = "finite_agent")]
pub(crate) async fn platform_egress(state: &JsValue, request: worker::Request, route: &str) -> CellResult<worker::Response> {
    let platform = get(state, "platform")?;
    // the same request, handed on (not a copy of its body)
    let request: JsValue = AsRef::<JsValue>::as_ref(request.inner()).clone();
    let out = await_js(call(&platform, "egress", &[request, route.into()]), "platform.egress").await?;
    let resp: worker_sys::web_sys::Response = out.dyn_into().map_err(|_| CellError::host("platform.egress answered no Response"))?;
    Ok(worker::Response::from(resp))
}

/// `env.AI.run(model, input, {gateway, returnRawResponse: true})`: the
/// model's answer as the vendor sent it, through the named AI Gateway
/// (spike S4: the binding is pre-authenticated, so the Worker holds no
/// token). `options` is `{gateway: {id, metadata, collectLog}, extraHeaders}`.
pub async fn ai_run(env: &JsValue, model: &str, input: &serde_json::Value, options: &serde_json::Value) -> CellResult<worker::Response> {
    let ai = binding(env, "AI", "ai")?;
    let opts = to_js(options);
    set(opts.unchecked_ref::<Object>(), "returnRawResponse", true);
    let out = await_js(call(&ai, "run", &[model.into(), to_js(input), opts]), "AI.run").await?;
    let resp: worker_sys::web_sys::Response = out.dyn_into().map_err(|_| CellError::host("AI.run answered no Response"))?;
    Ok(worker::Response::from(resp))
}

/// `env.AI.run(model, {multipart: {body, contentType}}, {returnRawResponse:
/// true})`: a model whose input is a multipart form (FLUX.2's), its fields
/// `fields`'s, each sent as text, then `files`'s, each a JPEG. Not through the AI Gateway: the binding
/// refuses a gateway for a form's streamed body ("AI Gateway does not
/// support ReadableStreams yet", 2026-10-24), and as bytes the gateway
/// answers 400 (docs/technical-debt-ledger.md).
pub async fn ai_run_form(env: &JsValue, model: &str, fields: &serde_json::Map<String, serde_json::Value>, files: &[(String, Vec<u8>)]) -> CellResult<worker::Response> {
    use worker::web_sys::{Blob, FormData, Response};
    let ai = binding(env, "AI", "ai")?;
    let failed = |what: &str, e: JsValue| CellError::host(format!("{what}: {}", js_message(&e)));
    let form = FormData::new().map_err(|e| failed("FormData", e))?;
    // bounded: the fields a model's input names
    for (name, value) in fields {
        let text = match value {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        form.append_with_str(name, &text).map_err(|e| failed("FormData.append", e))?;
    }
    // bounded: picture::SOURCES_MAX
    for (name, bytes) in files {
        let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes.as_slice()));
        // typed by a slice of the whole: a Blob's options need a web-sys feature worker leaves out
        let blob = Blob::new_with_u8_array_sequence(&parts).and_then(|b| b.slice_with_f64_and_f64_and_content_type(0.0, bytes.len() as f64, "image/jpeg")).map_err(|e| failed("new Blob", e))?;
        form.append_with_blob_and_filename(name, &blob, name).map_err(|e| failed("FormData.append", e))?;
    }
    // a Response frames the form, and says its boundary
    let framed = Response::new_with_opt_form_data(Some(&form)).map_err(|e| failed("new Response(form)", e))?;
    let content_type = framed.headers().get("content-type").ok().flatten().ok_or_else(|| CellError::host("a framed form has its content-type"))?;
    let multipart = Object::new();
    set(&multipart, "body", framed.body().ok_or_else(|| CellError::host("a framed form has its body"))?);
    set(&multipart, "contentType", content_type);
    let input = Object::new();
    set(&input, "multipart", multipart);
    let opts = Object::new();
    set(&opts, "returnRawResponse", true);
    let out = await_js(call(&ai, "run", &[model.into(), input.into(), opts.into()]), "AI.run").await?;
    let resp: Response = out.dyn_into().map_err(|_| CellError::host("AI.run answered no Response"))?;
    Ok(worker::Response::from(resp))
}

/// The Images binding (`IMAGES`): `bytes` through each of `steps` in
/// order (`input(…).transform(step)…`), then out as `format`
/// (`image/png`, `image/jpeg`), its bytes. Under `wrangler dev` the
/// binding is a local one that ignores `segment` and `trim`.
pub async fn images(env: &JsValue, bytes: &[u8], steps: &[serde_json::Value], format: &str) -> CellResult<Vec<u8>> {
    use worker::web_sys::Response;
    let images = binding(env, "IMAGES", "images")?;
    let failed = |what: &str, e: JsValue| CellError::host(format!("IMAGES {what}: {}", js_message(&e)));
    let source = Response::new_with_opt_buffer_source(Some(&js_sys::Uint8Array::from(bytes))).map_err(|e| failed("source", e))?;
    let mut image = call(&images, "input", &[source.body().ok_or_else(|| CellError::host("a framed image has its body"))?.into()]).map_err(|e| failed("input", e))?;
    // bounded: an icon's few steps
    for step in steps {
        image = call(&image, "transform", &[to_js(step)]).map_err(|e| failed("transform", e))?;
    }
    let options = Object::new();
    set(&options, "format", format);
    let result = await_js(call(&image, "output", &[options.into()]), "IMAGES output").await?;
    let resp: Response = call(&result, "response", &[]).map_err(|e| failed("response", e))?.dyn_into().map_err(|_| CellError::host("IMAGES answered no Response"))?;
    let buffer = await_js(resp.array_buffer().map(JsValue::from), "IMAGES bytes").await?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}

/// Sends one message through Cloudflare Email Sending (`EMAIL`, the
/// `send_email` binding; its input is `fragment_core::mail::message`):
/// its message id, or the service's error code (`E_…`) and message.
pub async fn email_send(env: &JsValue, message: &serde_json::Value) -> Result<String, (String, String)> {
    let email = binding(env, "EMAIL", "send_email").map_err(|e| (String::new(), e.message))?;
    let sent = match call(&email, "send", &[to_js(message)]) {
        Ok(pending) => settle(pending).await,
        Err(e) => Err(e),
    };
    match sent {
        Ok(answer) => get(&answer, "messageId")
            .ok()
            .and_then(|id| id.as_string())
            .ok_or_else(|| (String::new(), "EMAIL.send answered no messageId".to_string())),
        Err(e) => Err((get(&e, "code").ok().and_then(|c| c.as_string()).unwrap_or_default(), js_message(&e))),
    }
}

pub fn now_ms() -> i64 {
    js_sys::Date::now() as i64
}

/// Where one piece of work waited, step by step, for its log line. The
/// Workers clock moves only across I/O, so a step that waited on nothing
/// reads 0: a line shows the work's waits, not its computing.
pub struct Laps {
    start: i64,
    last: i64,
    waits: serde_json::Map<String, serde_json::Value>,
}

impl Laps {
    pub fn start() -> Laps {
        let now = now_ms();
        Laps { start: now, last: now, waits: serde_json::Map::new() }
    }

    /// The wait since the last lap (or the start), added to `step`'s.
    pub fn lap(&mut self, step: &'static str) {
        let now = now_ms();
        self.took(step, now - self.last);
        self.last = now;
    }

    /// A wait measured apart (steps that ran side by side), added to
    /// `step`'s. A clock set back reads as no wait.
    pub fn took(&mut self, step: &'static str, ms: i64) {
        let waited = ms.max(0) + self.waits.get(step).and_then(serde_json::Value::as_i64).unwrap_or(0);
        self.waits.insert(step.to_string(), waited.into());
    }

    /// Its steps' waits as a `Server-Timing` value, `step;dur=<ms>` each:
    /// names and durations only. None for no steps.
    pub fn server_timing(&self) -> Option<String> {
        let steps: Vec<String> = self.waits.iter().map(|(step, ms)| format!("{step};dur={ms}")).collect();
        (!steps.is_empty()).then(|| steps.join(", "))
    }

    /// `resp` with these waits' `Server-Timing` first, before any it holds
    /// already (a forwarded object's own), so one answer carries both.
    pub fn stamp(&self, resp: worker::Response) -> worker::Result<worker::Response> {
        let Some(mine) = self.server_timing() else { return Ok(resp) };
        let h = resp.headers().clone();
        let value = match h.get("server-timing")? {
            Some(theirs) if !theirs.is_empty() => format!("{mine}, {theirs}"),
            _ => mine,
        };
        h.set("server-timing", &value)?;
        Ok(resp.with_headers(h))
    }

    /// One line (lesson 14): `fields`, then `event`, `at` (when the work
    /// began, ms), its steps' `waits`, and `ms`, its whole.
    pub fn log(self, event: &str, mut fields: serde_json::Value) {
        assert!(fields.is_object(), "a line's fields are an object");
        fields["event"] = event.into();
        fields["at"] = self.start.into();
        fields["ms"] = (now_ms() - self.start).into();
        fields["waits"] = serde_json::Value::Object(self.waits);
        worker::console_log!("{fields}");
    }
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = crypto, js_name = getRandomValues)]
    fn get_random_values(buf: &mut [u8]);
}

/// Cryptographically random bytes (the runtime's `crypto.getRandomValues`).
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    get_random_values(&mut out);
    out
}

pub fn random_hex<const N: usize>() -> String {
    hex::encode(random_bytes::<N>())
}
