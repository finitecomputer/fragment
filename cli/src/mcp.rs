//! `fragment mcp [<fragment>] [--write]`: fragment's tools as an MCP
//! server's, over stdio (cli/GUIDE.md, "Your operations as tools";
//! docs/api.md, "Operations as MCP tools"). JSON-RPC 2.0, one message a
//! line each way, its envelope `fragment_core::mcp`. Stdout carries the
//! protocol's messages and nothing else: a failure to start goes to
//! stderr (main.rs).
//!
//! Named, a fragment's described operations are its tools. Which they
//! are, and what each is, is `fragment_core::tools` (the one mapping): a
//! described query the caller's role may call always, and a mutation or a
//! job only with `--write`, since they change state. A call's arguments
//! are the operation's input, flat: each call is
//! `POST /api/f/<fragment>/ops/<op>` with a fresh id, through the CLI's
//! own client, so this machine's key signs it, or inside a computer the
//! computer's egress signs it as the agent (`FRAGMENT_AS_AGENT`). A call
//! the platform refuses is the tool's error, carrying the platform's own
//! error (its `ErrorBody`: code, status and message).
//!
//! Beside its operations, a reader (a viewer up) has one tool more:
//! `fragment-search`, fragments' indexes searched as one, this fragment's
//! unless its `in` names others (docs/api.md, "Search across fragments").
//! Everyone has `fragment-quote`: what a planned job would cost the
//! caller's payer, and what they have left (docs/api.md, Ledger). Their
//! arguments are those routes' questions.
//!
//! Unnamed, every fragment the caller may reach, through the platform's
//! tools (`fragment_core::tools::agent`, which the platform's agent
//! offers read-only too): list, describe, query, read, search and quote,
//! and with `--write` an operation that changes a fragment and a fragment
//! made from a template. Each call is the platform's API asked as this
//! machine's key, as the mapping says (`Call::ask`, `then`, `said`).

use std::collections::BTreeMap;
use std::io::{BufRead, Read, Write};

use anyhow::Result;
use fragment_core::mcp::{self as envelope, Incoming, RpcError, INTERNAL_ERROR, INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, PARSE_ERROR};
use fragment_core::tools::agent::{self as platform, Ask, Call};
use fragment_core::tools::{self as mapping, tool, tools, NotTool, SearchIn};
use fragment_proto::{ErrorBody, FragmentStatus, OpCall, OpDecl, OpKind, OpResult, Role};
use serde_json::{json, Map, Value};

use crate::api::{Client, Code, CodedError, Resp};

/// One message, at most: an operation's input is at most 256 KiB
/// (`limits::INPUT_MAX_BYTES`), and the rest of a call is small. A longer
/// line is read to its end and refused, and the session goes on.
pub const MESSAGE_MAX_BYTES: usize = 1024 * 1024;

/// A server's answers to the requests it serves, whichever it is.
trait Handler {
    fn request(&mut self, method: &str, params: &Value) -> Result<Value, RpcError>;
}

/// Why `op` is no tool of this server, in words the caller can act on.
fn why(not: NotTool, op: &str, role: Role) -> String {
    match not {
        NotTool::Undescribed => format!("{op} is no tool: an operation is one when its fragment.json entry has a description"),
        NotTool::Writes => format!("{op} changes state, and this server only reads: start it with --write (`fragment mcp <fragment> --write`) to call it"),
        NotTool::Role(needs) => format!("{op} needs the {} role, and you are a {} here", needs.as_str(), role.as_str()),
        NotTool::NotObject => format!("{op} is no tool: its input is not an object, and a tool's arguments are one"),
    }
}

/// An operation's answer as a tool's result: its result as JSON text, and
/// structured too when it is an object (MCP's structured content is one).
fn called(result: &Value) -> Value {
    let text = serde_json::to_string(result).expect("a JSON value serializes");
    let mut answer = json!({ "content": [{ "type": "text", "text": text }], "isError": false });
    if result.is_object() {
        answer["structuredContent"] = result.clone();
    }
    answer
}

/// A call that did not run, or that the fragment refused, as a tool's
/// error the model can act on: its error (`Failed`) and the operation id
/// (`fragment call … --id <id>` replays it, and never runs it twice).
fn refused(f: &Failed, id: &str) -> Value {
    let replay = match f.code.as_str() {
        "outcome_unknown" => format!(" It may have run: `fragment call` it with --id {id} to find out, which never runs it twice."),
        _ => String::new(),
    };
    let text = format!("{}: {} (operation id {id}).{replay}", f.code, f.message);
    json!({ "content": [{ "type": "text", "text": text }], "structuredContent": { "error": f.json(), "id": id }, "isError": true })
}

impl Failed {
    /// `{code, status?, message}`.
    fn json(&self) -> Value {
        let mut error = json!({ "code": self.code, "message": self.message });
        if let Some(status) = self.status {
            error["status"] = json!(status);
        }
        error
    }
}

/// What a request that did not succeed carries: an error code, the answer's
/// status when one came, and why.
struct Failed {
    code: String,
    status: Option<u16>,
    message: String,
}

/// A request's answer, or what it failed with: the platform's own error
/// (its `ErrorBody`) when it refused, else the CLI's code (an answer that is
/// not the platform's names its status's; no answer, `unavailable` or
/// `outcome_unknown`; a bare label that names nothing, `not_found`).
fn answered(answer: Result<Resp>) -> Result<Vec<u8>, Failed> {
    match answer {
        Ok(r) if r.ok() => Ok(r.body),
        Ok(r) => Err(match serde_json::from_slice::<ErrorBody>(&r.body) {
            Ok(body) => {
                let code = serde_json::to_value(body.error).expect("an error code serializes");
                let code = code.as_str().expect("an error code serializes as a string").to_string();
                Failed { code, status: Some(r.status), message: body.message }
            }
            Err(_) => Failed { code: Code::of_status(r.status).as_str().into(), status: Some(r.status), message: "the answer is not the platform's".into() },
        }),
        Err(e) => {
            let code = e.downcast_ref::<CodedError>().map_or(Code::ServerError, |c| c.code);
            Err(Failed { code: code.as_str().into(), status: None, message: format!("{e:#}") })
        }
    }
}

/// The server of one fragment: the fragment it serves, and what it last
/// read of it.
pub struct Server<'a> {
    client: &'a Client,
    /// As the command named it (a bare label resolves at each request).
    fragment: String,
    write: bool,
    operations: BTreeMap<String, OpDecl>,
    role: Role,
}

/// The server of the platform's tools: every fragment the caller reaches.
struct Platform<'a> {
    client: &'a Client,
    write: bool,
}

/// Serves `fragment`'s tools, or with none the platform's, to the client
/// on `input` and `output` until the client closes `input`.
pub fn serve(client: &Client, fragment: Option<&str>, write: bool, input: impl BufRead, output: impl Write) -> Result<()> {
    match fragment {
        Some(fragment) => lines(&mut Server { client, fragment: fragment.to_string(), write, operations: BTreeMap::new(), role: Role::Public }, input, output),
        None => lines(&mut Platform { client, write }, input, output),
    }
}

/// One message a line, until the client closes its end.
fn lines(server: &mut impl Handler, mut input: impl BufRead, mut output: impl Write) -> Result<()> {
    let mut line = Vec::new();
    loop {
        let answer = match read_line(&mut input, &mut line)? {
            Line::End => return Ok(()),
            Line::TooLong => Some(envelope::failure(Value::Null, RpcError::new(INVALID_REQUEST, format!("a message is at most {MESSAGE_MAX_BYTES} bytes")))),
            Line::Text if line.iter().all(u8::is_ascii_whitespace) => None,
            Line::Text => match serde_json::from_slice::<Value>(&line) {
                Ok(message) => match envelope::read(message) {
                    Incoming::Request { id, method, params } => Some(envelope::answer(id, server.request(&method, &params))),
                    Incoming::Quiet => None,
                    Incoming::Refused(answer) => Some(answer),
                },
                Err(e) => Some(envelope::failure(Value::Null, RpcError::new(PARSE_ERROR, format!("not JSON: {e}")))),
            },
        };
        if let Some(answer) = answer {
            let mut text = serde_json::to_vec(&answer).expect("a JSON value serializes");
            assert!(!text.contains(&b'\n'), "a message is one line");
            text.push(b'\n');
            output.write_all(&text)?;
            output.flush()?;
        }
    }
}

enum Line {
    Text,
    TooLong,
    End,
}

/// The next line into `buf`, at most `MESSAGE_MAX_BYTES` of it: a longer
/// one is read to its end, 64 KiB at a time, and dropped.
fn read_line(input: &mut impl BufRead, buf: &mut Vec<u8>) -> std::io::Result<Line> {
    buf.clear();
    let limit = u64::try_from(MESSAGE_MAX_BYTES).expect("the limit fits") + 1;
    if input.by_ref().take(limit).read_until(b'\n', buf)? == 0 {
        return Ok(Line::End);
    }
    if buf.last() == Some(&b'\n') || buf.len() <= MESSAGE_MAX_BYTES {
        return Ok(Line::Text);
    }
    let mut rest = Vec::new();
    // bounded by the client's line: each pass reads at most 64 KiB of it
    loop {
        rest.clear();
        if input.by_ref().take(64 * 1024).read_until(b'\n', &mut rest)? == 0 || rest.last() == Some(&b'\n') {
            return Ok(Line::TooLong);
        }
    }
}

impl Handler for Server<'_> {
    fn request(&mut self, method: &str, params: &Value) -> Result<Value, RpcError> {
        match method {
            "initialize" => {
                self.read()?;
                let full = self.client.fragment(&self.fragment).unwrap_or_else(|_| self.fragment.clone());
                let reach = match self.write {
                    true => "its queries read it, and its mutations and jobs change it",
                    false => "its queries alone, which read it (`fragment mcp` with --write serves its mutations and jobs too)",
                };
                let instructions = format!(
                    "The operations of {full}, a fragment (a small web app with its own data), that say what they do, as tools: {reach}. A tool's arguments are its operation's input, and each call is one call, made as you, with your role there ({}).",
                    self.role.as_str()
                );
                Ok(envelope::initialized(params, &full, crate::VERSION, &instructions))
            }
            "ping" => Ok(json!({})),
            "tools/list" => {
                self.read()?;
                let mut tools = tools(&self.operations, self.role, self.write);
                if self.role >= Role::Viewer {
                    tools.push(mapping::search(SearchIn::Served));
                }
                tools.push(mapping::quote());
                Ok(json!({ "tools": tools }))
            }
            "tools/call" => self.call(params),
            other => Err(no_method(other)),
        }
    }
}

/// A method neither server serves.
fn no_method(method: &str) -> RpcError {
    RpcError::new(METHOD_NOT_FOUND, format!("no method {method:?}: this server serves tools (initialize, ping, tools/list, tools/call)"))
}

impl Server<'_> {
    /// Reads the fragment's operations and the caller's role there again: a
    /// deploy changes them.
    fn read(&mut self) -> Result<(), RpcError> {
        let path = format!("/api/f/{}/status", self.fragment);
        let read = answered(self.client.get(&path)).and_then(|body| {
            serde_json::from_slice::<FragmentStatus>(&body).map_err(|e| Failed { code: Code::ServerError.as_str().into(), status: None, message: format!("the platform's answer is no status: {e}") })
        });
        let status = read.map_err(|f| RpcError { code: INTERNAL_ERROR, message: format!("reading {}'s operations: {}", self.fragment, f.message), data: Some(f.json()) })?;
        self.operations = status.code.operations;
        self.role = status.role;
        Ok(())
    }

    /// The `fragment-search` tool's call: the question its arguments are,
    /// asked of this fragment's index unless `in` names others.
    fn search(&self, mut input: Value) -> Result<Value, RpcError> {
        if input.get("in").is_none() {
            let full = self.client.fragment(&self.fragment).unwrap_or_else(|_| self.fragment.clone());
            input["in"] = json!([full]);
        }
        let asked: fragment_proto::search::Across = serde_json::from_value(input)
            .map_err(|e| RpcError::new(INVALID_PARAMS, format!("{}'s arguments are its question ({{q, in?, limit?, mode?, fields?, after?, before?}}): {e}", mapping::SEARCH)))?;
        let answer = answered(self.client.post_json("/api/search", &asked)).and_then(|body| {
            serde_json::from_slice::<Value>(&body).map_err(|e| Failed { code: Code::ServerError.as_str().into(), status: None, message: format!("the platform's answer is no search's: {e}") })
        });
        Ok(match answer {
            Ok(found) => called(&found),
            Err(f) => json!({ "content": [{ "type": "text", "text": format!("{}: {}", f.code, f.message) }], "structuredContent": { "error": f.json() }, "isError": true }),
        })
    }

    /// The `fragment-quote` tool's call: the quote its arguments ask,
    /// answered with the line a person reads first, then the quote.
    fn quote(&self, input: Value) -> Value {
        let asked = serde_json::from_value::<fragment_proto::ledger::QuoteAsk>(input)
            .map_err(|e| Failed { code: Code::InvalidUsage.as_str().into(), status: None, message: format!("{}'s arguments are {{items}}, each {{key, units?, calls?}}, {{model, input?, cachedInput?, cacheWrite?, output?, calls?}} or {{usage, calls?}}: {e}", mapping::QUOTE) });
        let answer = asked.and_then(|asked| {
            let body = answered(self.client.post_json("/api/ledger/quote", &asked))?;
            let quote = serde_json::from_slice::<fragment_proto::ledger::Quote>(&body).map_err(|e| Failed { code: Code::ServerError.as_str().into(), status: None, message: format!("the platform's answer is no quote: {e}") })?;
            Ok((asked, quote))
        });
        match answer {
            Ok((asked, quote)) => {
                let value = serde_json::to_value(&quote).expect("a quote serializes");
                let text = format!("{}\n{}", crate::quote::said(&asked.items, &quote).join("\n"), serde_json::to_string(&value).expect("a JSON value serializes"));
                json!({ "content": [{ "type": "text", "text": text }], "structuredContent": value, "isError": false })
            }
            Err(f) => json!({ "content": [{ "type": "text", "text": format!("{}: {}", f.code, f.message) }], "structuredContent": { "error": f.json() }, "isError": true }),
        }
    }

    fn call(&mut self, params: &Value) -> Result<Value, RpcError> {
        let name = params.get("name").and_then(Value::as_str).ok_or_else(|| RpcError::new(INVALID_PARAMS, "tools/call names its tool (params.name)"))?;
        let input = match params.get("arguments") {
            None | Some(Value::Null) => Value::Object(Map::new()),
            Some(args @ Value::Object(_)) => args.clone(),
            Some(_) => return Err(RpcError::new(INVALID_PARAMS, "a tool's arguments are an object: its operation's input")),
        };
        if name == mapping::SEARCH {
            return self.search(input);
        }
        if name == mapping::QUOTE {
            return Ok(self.quote(input));
        }
        // a tool the client knows and this server does not: deployed since
        if !self.operations.contains_key(name) {
            self.read()?;
        }
        let Some(decl) = self.operations.get(name) else {
            return Err(RpcError::new(INVALID_PARAMS, format!("no tool {name:?}: {} has no such operation (tools/list lists its tools)", self.fragment)));
        };
        if let Err(not) = tool(name, decl, self.role, self.write) {
            return Err(RpcError::new(INVALID_PARAMS, why(not, name, self.role)));
        }
        assert!(decl.kind == OpKind::Query || self.write, "a tool that writes is served only with --write");
        // a fresh id: each call is an action of its own, and the client's
        // retries of one request reuse it, so it runs once
        let id = format!("mcp-{:016x}", rand::random::<u64>());
        assert!(fragment_proto::valid_op_id(&id), "a call's id is one the platform takes");
        let path = format!("/api/f/{}/ops/{name}", self.fragment);
        let answer = answered(self.client.post_json_by_id(&path, &OpCall { id: id.clone(), input })).and_then(|body| {
            serde_json::from_slice::<OpResult>(&body).map_err(|e| Failed { code: Code::ServerError.as_str().into(), status: None, message: format!("the platform's answer is no operation's result: {e}") })
        });
        Ok(match answer {
            Ok(done) => called(&done.result),
            Err(f) => refused(&f, &id),
        })
    }
}

impl Handler for Platform<'_> {
    fn request(&mut self, method: &str, params: &Value) -> Result<Value, RpcError> {
        match method {
            "initialize" => Ok(envelope::initialized(params, "Your fragments", crate::VERSION, &platform::instructions(self.write))),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": platform::offered(self.write) })),
            "tools/call" => self.call(params),
            other => Err(no_method(other)),
        }
    }
}

impl Platform<'_> {
    /// A tool's call: its words, or why it did not do what it asked (the
    /// tool's error, which the model can act on). A tool this server does
    /// not offer is JSON-RPC's error, as MCP says.
    fn call(&self, params: &Value) -> Result<Value, RpcError> {
        let name = params.get("name").and_then(Value::as_str).ok_or_else(|| RpcError::new(INVALID_PARAMS, "tools/call names its tool (params.name)"))?;
        let args = match params.get("arguments") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(args)) => args.clone(),
            Some(_) => return Err(RpcError::new(INVALID_PARAMS, "a tool's arguments are an object")),
        };
        if !platform::offered(self.write).iter().any(|t| t["name"] == name) {
            let why = match self.write {
                true => format!("no tool {name:?} (tools/list lists them)"),
                false => format!("no tool {name:?} (tools/list lists them; `fragment mcp --write` serves those that change things too)"),
            };
            return Err(RpcError::new(INVALID_PARAMS, why));
        }
        Ok(match self.run(name, args) {
            Ok(text) => envelope::said(text),
            Err(text) => envelope::refused(text),
        })
    }

    /// Tool `name` called with `args`: its words, or why not.
    fn run(&self, name: &str, args: Map<String, Value>) -> Result<String, String> {
        let call = Call::read(name, args, self.write)?;
        let first = self.ask(&call.ask()).map_err(|f| format!("{}: {}", f.code, f.message))?;
        // a fresh id: each call is an action of its own, and the client's
        // retries of one request reuse it, so it runs once
        let id = format!("mcp-{:016x}", rand::random::<u64>());
        let Some(then) = call.then(&first, &id)? else { return call.said(&first) };
        let last = self.ask(&then).map_err(|f| platform::failed_then(&then, Some(&f.code), &f.message))?;
        // it ran: an answer this tool can't read still names its id
        call.said(&last).map_err(|why| platform::failed_then(&then, None, &why))
    }

    /// `ask`'s answer, asked as this machine's key; or what it failed with.
    fn ask(&self, ask: &Ask) -> Result<Vec<u8>, Failed> {
        answered(match (ask.method, &ask.body) {
            ("GET", _) => self.client.get(&ask.path),
            // a body that carries its call's id (an operation's) is sent
            // again by it, and runs once
            (_, Some(body)) if body.get("id").is_some() => self.client.post_json_by_id(&ask.path, body),
            (_, body) => self.client.post_json(&ask.path, body.as_ref().unwrap_or(&Value::Null)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fragment_core::mcp::PROTOCOL_VERSIONS;
    use fragment_fakes::http::{Request, Response, Server as FakeHost};
    use std::sync::{Arc, Mutex};

    const NAME: &str = "todo--k3x9";

    /// A fragment's status as a host answers it, the caller holding `role`.
    fn status(role: &str) -> Value {
        json!({
            "name": NAME, "npub": "n", "owner": "id:p", "role": role, "visibility": "members", "repo": "r",
            "pins": { "main": "a", "live": "a" }, "counts": { "files": 1, "events": 0, "members": 2 },
            "code": { "sha": "a", "id": "app:x", "error": null, "operations": {
                "list":   { "kind": "query", "role": "viewer", "description": "Every todo." },
                "find":   { "kind": "query", "role": "viewer", "description": "The todos with this text.",
                            "input": { "required": ["q"], "properties": { "q": { "type": "string" } } } },
                "count":  { "kind": "query", "role": "viewer" },
                "secret": { "kind": "query", "role": "owner", "description": "The owner's own." },
                "shout":  { "kind": "query", "role": "viewer", "description": "Takes a string.", "input": { "type": "string" } },
                "add":    { "kind": "mutation", "role": "editor", "description": "Add a todo.",
                            "input": { "type": "object", "required": ["text"], "properties": { "text": { "type": "string" } } } },
                "remove": { "kind": "mutation", "role": "editor" },
                "digest": { "kind": "job", "role": "editor", "description": "Sum it up." },
            } },
            "viewToken": null, "inboxToken": null, "urls": { "canonical": "https://todo--k3x9.x/", "platform": "https://x" },
        })
    }

    /// Each request the host saw: method, path, body, and its signature's scheme.
    type Seen = Arc<Mutex<Vec<(String, String, Value, Option<String>)>>>;

    /// A host serving the fragment, the caller holding `role`: its
    /// status, and each operation as its app would answer it.
    fn host(role: &'static str) -> (FakeHost, Seen) {
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let host = FakeHost::start(
            0,
            Arc::new(move |r: &Request| {
                let body: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
                let scheme = r.header("authorization").map(|a| a.split(' ').next().unwrap_or("").to_string());
                log.lock().unwrap().push((r.method.clone(), r.path.clone(), body.clone(), scheme));
                let prefix = format!("/api/f/{NAME}/ops/");
                match (r.method.as_str(), r.path.strip_prefix(&prefix)) {
                    ("GET", _) if r.path == format!("/api/f/{NAME}/status") => Response::json(200, &status(role)),
                    ("GET", _) => Response::json(404, &json!({ "error": "not_found", "message": "no fragment named nope--a2b3" })),
                    (_, Some("list")) => Response::json(200, &json!({ "result": { "todos": [{ "id": 1, "text": "milk" }] }, "replayed": false })),
                    (_, Some("find")) if body["input"]["q"] == "boom" => Response::json(422, &json!({ "error": "app_failed", "message": "the app threw: boom" })),
                    (_, Some("find")) => Response::json(200, &json!({ "result": [body["input"]["q"].clone()], "replayed": false })),
                    (_, Some("add")) if body["input"].get("text").is_none() => {
                        Response::json(400, &json!({ "error": "invalid_request", "message": "input /text: is required" }))
                    }
                    (_, Some("add")) => Response::json(200, &json!({ "result": { "id": 7 }, "replayed": false })),
                    (_, Some("digest")) => Response::unanswered(),
                    _ => Response::json(404, &json!({ "error": "unknown_operation", "message": "no operation" })),
                }
            }),
        )
        .expect("start the fake host");
        (host, seen)
    }

    /// The server's answers to `lines`, one JSON value per line it wrote.
    fn session(client: &Client, fragment: &str, write: bool, lines: &[Value]) -> Vec<Value> {
        served(client, Some(fragment), write, lines)
    }

    /// The answers of the server of `fragment`, or of the platform's tools.
    fn served(client: &Client, fragment: Option<&str>, write: bool, lines: &[Value]) -> Vec<Value> {
        let input: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let mut out = Vec::new();
        serve(client, fragment, write, std::io::Cursor::new(input), &mut out).expect("the session ends at the input's end");
        let text = String::from_utf8(out).expect("UTF-8");
        text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("stdout carries only JSON-RPC: {l:?}: {e}"))).collect()
    }

    fn initialize(id: i64, version: &str) -> Value {
        json!({ "jsonrpc": "2.0", "id": id, "method": "initialize",
                "params": { "protocolVersion": version, "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } } })
    }

    fn request(id: i64, method: &str, params: Value) -> Value {
        json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
    }

    fn call(id: i64, name: &str, arguments: Value) -> Value {
        request(id, "tools/call", json!({ "name": name, "arguments": arguments }))
    }

    fn names(list: &Value) -> Vec<&str> {
        list["result"]["tools"].as_array().map(|t| t.iter().filter_map(|t| t["name"].as_str()).collect()).unwrap_or_default()
    }

    fn text(answer: &Value) -> String {
        answer["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
    }

    /// Goal: a client sees the fragment's described operations as tools,
    /// read-only unless --write, and calls them; a refusal is the tool's
    /// error with the platform's code. Method: a whole session against a
    /// fake host (initialize, the initialized notification, a ping,
    /// tools/list, calls), read-only and then with --write; each answer
    /// checked, and each request the host saw.
    #[test]
    fn a_session_serves_the_described_operations() {
        let (host, seen) = host("editor");
        let client = Client::new(&host.url, crate::auth::fixed(7));
        let answers = session(
            &client,
            NAME,
            false,
            &[
                initialize(1, "2025-06-18"),
                json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
                request(2, "ping", json!({})),
                request(3, "tools/list", json!({})),
                call(4, "list", json!({})),
                call(5, "find", json!({ "q": "milk" })),
                call(6, "add", json!({ "text": "eggs" })),
                call(7, "find", json!({ "q": "boom" })),
                request(8, "tools/call", json!({ "name": "list" })),
            ],
        );
        assert_eq!(answers.len(), 8, "every request answered, the notification not: {answers:?}");
        assert!(answers.iter().all(|a| a["jsonrpc"] == "2.0"));
        let init = &answers[0]["result"];
        assert_eq!(init["protocolVersion"], "2025-06-18", "a revision it knows is answered in kind");
        assert_eq!(init["capabilities"], json!({ "tools": { "listChanged": false } }));
        assert_eq!((init["serverInfo"]["name"].as_str(), init["serverInfo"]["title"].as_str()), (Some("fragment"), Some(NAME)));
        assert!(init["instructions"].as_str().is_some_and(|i| i.contains(NAME) && i.contains("--write") && i.contains("(editor)")), "{init}");
        assert_eq!(answers[1], json!({ "jsonrpc": "2.0", "id": 2, "result": {} }), "ping");
        assert_eq!(names(&answers[2]), ["find", "list", mapping::SEARCH, mapping::QUOTE], "read-only: the described queries the caller may call, whose input is an object, a reader's search, and a quote");
        let tools = answers[2]["result"]["tools"].as_array().unwrap();
        let list = json!({ "name": "list", "description": "Every todo.", "inputSchema": { "type": "object" }, "annotations": { "readOnlyHint": true, "openWorldHint": false } });
        assert_eq!(tools[1], list, "no input declared: any object");
        let find = json!({ "type": "object", "required": ["q"], "properties": { "q": { "type": "string" } } });
        assert_eq!(tools[0]["inputSchema"], find, "its own schema, saying it is an object's");
        assert_eq!((text(&answers[3]), &answers[3]["result"]["isError"]), (r#"{"todos":[{"id":1,"text":"milk"}]}"#.to_string(), &json!(false)), "a result as JSON");
        assert_eq!(answers[3]["result"]["structuredContent"], json!({ "todos": [{ "id": 1, "text": "milk" }] }), "and structured, an object");
        assert_eq!(text(&answers[4]), r#"["milk"]"#);
        assert!(answers[4]["result"].get("structuredContent").is_none(), "a result that is no object is text alone");
        assert_eq!(answers[5]["error"]["code"], INVALID_PARAMS, "a write without --write is refused: {}", answers[5]);
        assert!(answers[5]["error"]["message"].as_str().is_some_and(|m| m.contains("--write")), "{}", answers[5]);
        let refused = &answers[6]["result"];
        assert_eq!(refused["isError"], true, "the fragment's refusal is the tool's error: {refused}");
        assert_eq!(refused["structuredContent"]["error"], json!({ "code": "app_failed", "status": 422, "message": "the app threw: boom" }), "with the platform's code");
        assert!(text(&answers[6]).starts_with("app_failed: the app threw: boom (operation id mcp-"), "{}", text(&answers[6]));
        assert_eq!(text(&answers[7]), text(&answers[3]), "arguments may be left out");

        let seen = seen.lock().unwrap();
        let calls: Vec<_> = seen.iter().filter(|r| r.0 == "POST").collect();
        assert_eq!(calls.len(), 4, "list, find, the refused find, list: the write never left");
        let ids: std::collections::BTreeSet<&str> = calls.iter().filter_map(|c| c.2["id"].as_str()).collect();
        assert_eq!(ids.len(), 4, "a fresh id a call");
        assert!(ids.iter().all(|id| fragment_proto::valid_op_id(id) && id.starts_with("mcp-")));
        assert_eq!(calls[1].1, format!("/api/f/{NAME}/ops/find"));
        assert_eq!(calls[1].2["input"], json!({ "q": "milk" }), "the arguments are the input, flat");
        assert_eq!(calls[3].2["input"], json!({}));
        assert!(seen.iter().all(|r| r.3.as_deref() == Some("Nostr")), "each request signed with the key, as the CLI's are");
        assert_eq!(seen.iter().filter(|r| r.0 == "GET").count(), 2, "the operations read at initialize and at tools/list (add is among them: no read for it)");
        drop(seen);

        // with --write: the described mutations and jobs too
        let answers = session(&client, NAME, true, &[initialize(1, "2025-06-18"), request(2, "tools/list", json!({})), call(3, "add", json!({ "text": "eggs" })), call(4, "add", json!({}))]);
        assert!(answers[0]["result"]["instructions"].as_str().is_some_and(|i| i.contains("change it")), "{}", answers[0]);
        assert_eq!(names(&answers[1]), ["add", "digest", "find", "list", mapping::SEARCH, mapping::QUOTE]);
        let add = &answers[1]["result"]["tools"][0];
        assert_eq!(add["annotations"], json!({ "readOnlyHint": false, "idempotentHint": false, "openWorldHint": false }), "{add}");
        assert_eq!(answers[2]["result"]["structuredContent"], json!({ "id": 7 }));
        let schema_refusal = json!({ "code": "invalid_request", "status": 400, "message": "input /text: is required" });
        assert_eq!(answers[3]["result"]["structuredContent"]["error"], schema_refusal, "a schema refusal, with its code");
    }

    /// The caller's role there bounds the tools, and a call to one beyond
    /// it is refused here, saying why.
    #[test]
    fn the_callers_role_bounds_the_tools() {
        let (owner, _) = host("owner");
        let client = Client::new(&owner.url, crate::auth::fixed(7));
        assert_eq!(names(&session(&client, NAME, false, &[request(1, "tools/list", json!({}))])[0]), ["find", "list", "secret", mapping::SEARCH, mapping::QUOTE]);
        let (viewer, seen) = host("viewer");
        let client = Client::new(&viewer.url, crate::auth::fixed(7));
        let answers = session(&client, NAME, true, &[request(1, "tools/list", json!({})), call(2, "add", json!({ "text": "x" })), call(3, "secret", json!({}))]);
        assert_eq!(names(&answers[0]), ["find", "list", mapping::SEARCH, mapping::QUOTE], "a viewer's --write adds nothing an editor calls");
        assert!(answers[1]["error"]["message"].as_str().is_some_and(|m| m.contains("needs the editor role, and you are a viewer")), "{}", answers[1]);
        assert!(answers[2]["error"]["message"].as_str().is_some_and(|m| m.contains("needs the owner role")), "{}", answers[2]);
        assert!(seen.lock().unwrap().iter().all(|r| r.0 == "GET"), "nothing was called");
    }

    /// Goal: what is not a well-formed request is answered as JSON-RPC
    /// says, and the session goes on. Method: a revision it does not know,
    /// a line that is not JSON, a blank line, a batch, an id that is no
    /// id, a request with no method, an unknown method, a client's own
    /// answer, bad tool params, an operation that is no tool (undescribed,
    /// unknown, taking a string), a line over the limit; then a fragment
    /// it cannot read.
    #[test]
    fn what_is_not_a_request_is_answered_as_json_rpc_says() {
        let (host, seen) = host("editor");
        let client = Client::new(&host.url, crate::auth::fixed(7));
        let mut input = String::new();
        for line in [
            initialize(1, "2099-01-01").to_string(),
            "{not json".into(),
            String::new(),
            json!([request(2, "ping", json!({}))]).to_string(),
            json!({ "jsonrpc": "2.0", "id": {}, "method": "ping" }).to_string(),
            json!({ "jsonrpc": "2.0", "id": 3 }).to_string(),
            request(4, "resources/list", json!({})).to_string(),
            json!({ "jsonrpc": "2.0", "id": 77, "result": {} }).to_string(),
            request(5, "tools/call", json!({ "arguments": {} })).to_string(),
            call(6, "list", json!([1])).to_string(),
            call(7, "count", json!({})).to_string(),
            call(8, "nothing", json!({})).to_string(),
            call(9, "shout", json!({})).to_string(),
            "x".repeat(MESSAGE_MAX_BYTES + 10),
            json!({ "jsonrpc": "2.0", "id": "s", "method": "ping" }).to_string(),
        ] {
            input.push_str(&line);
            input.push_str("\r\n");
        }
        let mut out = Vec::new();
        serve(&client, Some(NAME), false, std::io::Cursor::new(input), &mut out).unwrap();
        let answers: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        let code = |i: usize| (answers[i]["error"]["code"].as_i64(), answers[i]["id"].clone());
        let message = |i: usize| answers[i]["error"]["message"].as_str().unwrap_or("").to_string();
        assert_eq!(answers[0]["result"]["protocolVersion"], PROTOCOL_VERSIONS[0], "a revision it does not know, with its newest");
        assert_eq!(code(1), (Some(PARSE_ERROR), Value::Null), "not JSON (and a blank line is no message)");
        assert_eq!(code(2), (Some(INVALID_REQUEST), Value::Null), "a batch");
        assert_eq!(code(3), (Some(INVALID_REQUEST), Value::Null), "an id that is no string or number");
        assert_eq!(code(4), (Some(INVALID_REQUEST), json!(3)), "no method");
        assert_eq!(code(5), (Some(METHOD_NOT_FOUND), json!(4)));
        assert_eq!(code(6), (Some(INVALID_PARAMS), json!(5)), "the client's own answer is not answered; a call names its tool");
        assert_eq!(code(7), (Some(INVALID_PARAMS), json!(6)), "arguments are an object");
        assert!(message(8).contains("description"), "an undescribed operation is no tool: {}", message(8));
        assert!(message(9).contains("no such operation"), "{}", message(9));
        assert!(message(10).contains("not an object"), "{}", message(10));
        assert_eq!(code(11).0, Some(INVALID_REQUEST), "a line over the limit");
        assert_eq!(answers[12], json!({ "jsonrpc": "2.0", "id": "s", "result": {} }), "and the session goes on");
        assert_eq!(answers.len(), 13);
        assert!(seen.lock().unwrap().iter().all(|r| r.0 == "GET"), "nothing was called");

        // a fragment it cannot read: initialize fails, with the platform's error
        let answers = session(&client, "nope--a2b3", false, &[initialize(1, "2025-06-18"), request(2, "tools/list", json!({}))]);
        for a in &answers {
            assert_eq!(a["error"]["code"].as_i64(), Some(INTERNAL_ERROR), "{a}");
            assert_eq!((&a["error"]["data"]["code"], &a["error"]["data"]["status"]), (&json!("not_found"), &json!(404)), "{a}");
            assert!(a["error"]["message"].as_str().is_some_and(|m| m.contains("nope--a2b3") && m.contains("no fragment named")), "{a}");
        }
    }

    /// A call whose answer was lost may have run: the tool's error says
    /// so, with the id that replays it, and the client's retries reused it.
    #[test]
    fn a_call_whose_answer_was_lost_names_its_id() {
        let (host, seen) = host("editor");
        let client = Client::new(&host.url, crate::auth::fixed(7));
        let answers = session(&client, NAME, true, &[call(1, "digest", json!({}))]);
        let error = &answers[0]["result"];
        assert_eq!((&error["isError"], &error["structuredContent"]["error"]["code"]), (&json!(true), &json!("outcome_unknown")), "{error}");
        let id = error["structuredContent"]["id"].as_str().unwrap_or("");
        assert!(text(&answers[0]).contains(&format!("--id {id}")), "{error}");
        let tries: Vec<Value> = seen.lock().unwrap().iter().filter(|r| r.0 == "POST").map(|r| r.2["id"].clone()).collect();
        assert!(tries.len() == 3 && tries.iter().all(|t| t == id), "the client's retries reuse the call's id: {tries:?}");
    }

    /// Goal: a reader has the `fragment-search` tool beside the
    /// operations: this fragment's index searched unless its `in` names
    /// others, its answer as the route's, a refusal the tool's error with
    /// the platform's code, an argument the route does not take refused
    /// before anything is sent; a caller with no role has no such tool.
    #[test]
    fn a_reader_searches_through_one_tool_more() {
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let reader = FakeHost::start(
            0,
            Arc::new(move |r: &Request| {
                let body: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
                log.lock().unwrap().push((r.method.clone(), r.path.clone(), body.clone(), None));
                match (r.method.as_str(), r.path.as_str()) {
                    ("GET", p) if p == format!("/api/f/{NAME}/status") => Response::json(200, &status("viewer")),
                    ("POST", "/api/search") if body["q"] == "boom" => Response::json(403, &json!({ "error": "forbidden", "message": "viewers and up" })),
                    ("POST", "/api/search") => Response::json(200, &json!({ "semantic": "on", "fragments": [{ "name": NAME, "state": "searched" }], "results": [{
                        "fragment": NAME, "rank": 1, "source": "notes/a.md", "section": "s0", "revision": "r1", "title": "Trip", "snippet": "the harbour lantern", "score": 0.03, "signals": ["lexical"] }] })),
                    _ => Response::json(404, &json!({ "error": "not_found", "message": "no such route" })),
                }
            }),
        )
        .expect("start the fake host");
        let client = Client::new(&reader.url, crate::auth::fixed(7));
        let answers = session(
            &client,
            NAME,
            false,
            &[
                call(1, mapping::SEARCH, json!({ "q": "harbour lantern" })),
                call(2, mapping::SEARCH, json!({ "q": "lantern", "in": ["notes--m4p7", NAME] })),
                call(3, mapping::SEARCH, json!({ "q": "boom" })),
                call(4, mapping::SEARCH, json!({ "q": "x", "order": "newest" })),
            ],
        );
        assert_eq!(answers[0]["result"]["structuredContent"]["results"][0]["fragment"], NAME, "{}", answers[0]);
        assert_eq!(answers[2]["result"]["isError"], true);
        assert_eq!(answers[2]["result"]["structuredContent"]["error"]["code"], "forbidden");
        assert_eq!(answers[3]["error"]["code"], INVALID_PARAMS, "{}", answers[3]);
        let asked: Vec<Value> = seen.lock().unwrap().iter().filter(|r| r.1 == "/api/search").map(|r| r.2.clone()).collect();
        assert_eq!(asked.len(), 3, "the refused argument sent nothing");
        assert_eq!((asked[0]["in"].clone(), asked[1]["in"].clone()), (json!([NAME]), json!(["notes--m4p7", NAME])), "this fragment unless named");
        // an agent acting for someone asks as them: `for`, as `fragment search` does
        let pairs: Arc<Mutex<Vec<Option<String>>>> = Arc::default();
        let log = Arc::clone(&pairs);
        let egress = FakeHost::start(
            0,
            Arc::new(move |r: &Request| match (r.method.as_str(), r.path.as_str()) {
                ("GET", _) => Response::json(200, &status("viewer")),
                _ => {
                    log.lock().unwrap().push(r.pairs.iter().find(|(k, _)| k == "for").map(|(_, v)| v.clone()));
                    Response::json(200, &json!({ "semantic": "on", "fragments": [{ "name": NAME, "state": "denied" }], "results": [] }))
                }
            }),
        )
        .expect("start the fake host");
        let agent = Client::new(&egress.url, crate::api::Signer::Agent(crate::api::AgentMode { agent: "juniper--k3x9".into(), acting_for: Some("id:paul".into()) }));
        let answered = session(&agent, NAME, false, &[call(1, mapping::SEARCH, json!({ "q": "lantern" }))]);
        assert_eq!(answered[0]["result"]["structuredContent"]["fragments"][0]["state"], "denied", "{}", answered[0]);
        assert_eq!(*pairs.lock().unwrap(), [Some("id:paul".to_string())]);
        let (stranger, _) = host("public");
        let client = Client::new(&stranger.url, crate::auth::fixed(7));
        assert!(!names(&session(&client, NAME, false, &[request(1, "tools/list", json!({}))])[0]).contains(&mapping::SEARCH), "no reader, no search");
    }

    /// Goal: anyone has the `fragment-quote` tool, whatever their role
    /// here: the quote route's question its arguments, its answer the
    /// route's with the line a person reads first, a refusal the tool's
    /// error with the platform's code, arguments the route does not take
    /// refused before anything is sent. Method: a session against a host
    /// answering the route, as a stranger to the fragment.
    #[test]
    fn anyone_quotes_through_one_tool_more() {
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let ledger = json!({ "plan": "seat", "seat": "active", "month": "2026-11", "balanceMicros": 95_400_000, "includedMicros": 95_400_000, "includedGrantedMicros": 100_000_000,
            "purchasedMicros": 0, "reservedMicros": 0, "availableMicros": 97_400_000, "overdraftMicros": 2_000_000, "standing": { "standing": "ok" }, "priceBook": 9, "fragments": [] });
        let platform = FakeHost::start(
            0,
            Arc::new(move |r: &Request| {
                let body: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
                log.lock().unwrap().push((r.method.clone(), r.path.clone(), body.clone(), None));
                match (r.method.as_str(), r.path.as_str()) {
                    ("GET", p) if p == format!("/api/f/{NAME}/status") => Response::json(200, &status("public")),
                    ("POST", "/api/ledger/quote") if body["items"][0]["key"] == "boom" => Response::json(402, &json!({ "error": "budget_used_up", "message": "no credit" })),
                    ("POST", "/api/ledger/quote") => Response::json(200, &json!({
                        "items": [{ "pricedAs": "elevenlabs:character", "eachMicros": 4_800_000, "calls": 1, "chargeMicros": 4_800_000 }],
                        "totalMicros": 4_800_000, "leftMicros": 95_400_000, "ledger": ledger })),
                    _ => Response::json(404, &json!({ "error": "not_found", "message": "no such route" })),
                }
            }),
        )
        .expect("start the fake host");
        let client = Client::new(&platform.url, crate::auth::fixed(7));
        let speech = json!({ "items": [{ "key": "elevenlabs:character", "units": 60000 }] });
        let answers = session(
            &client,
            NAME,
            false,
            &[
                request(1, "tools/list", json!({})),
                call(2, mapping::QUOTE, speech.clone()),
                call(3, mapping::QUOTE, json!({ "items": [{ "key": "boom" }] })),
                call(4, mapping::QUOTE, json!({ "items": [{ "key": "fal", "unit": 3 }] })),
                call(5, mapping::QUOTE, json!({})),
            ],
        );
        assert_eq!(names(&answers[0]), [mapping::QUOTE], "a stranger here has the quote alone");
        assert_eq!(answers[0]["result"]["tools"][0]["annotations"]["readOnlyHint"], true);
        let q = &answers[1]["result"];
        assert_eq!((q["isError"].clone(), q["structuredContent"]["totalMicros"].clone()), (json!(false), json!(4_800_000)), "{q}");
        assert!(text(&answers[1]).starts_with("about $4.80; you have $95.40 left this month\n{"), "{}", text(&answers[1]));
        assert_eq!(answers[2]["result"]["isError"], true);
        assert_eq!(answers[2]["result"]["structuredContent"]["error"], json!({ "code": "budget_used_up", "status": 402, "message": "no credit" }));
        for refused in &answers[3..] {
            assert_eq!((refused["result"]["isError"].clone(), refused["result"]["structuredContent"]["error"]["code"].clone()), (json!(true), json!("invalid_usage")), "{refused}");
        }
        let asked: Vec<Value> = seen.lock().unwrap().iter().filter(|r| r.1 == "/api/ledger/quote").map(|r| r.2.clone()).collect();
        assert_eq!(asked, [speech, json!({ "items": [{ "key": "boom" }] })], "the arguments as they came; the refused ones sent nothing");
    }

    /// A host serving the caller's fragments as the platform's tools ask
    /// them: the list, a fragment's status, a query, an operation (one whose
    /// answer is lost), and a create.
    fn platform_host() -> (FakeHost, Seen) {
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let host = FakeHost::start(
            0,
            Arc::new(move |r: &Request| {
                let body: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
                let scheme = r.header("authorization").map(|a| a.split(' ').next().unwrap_or("").to_string());
                log.lock().unwrap().push((r.method.clone(), r.path.clone(), body.clone(), scheme));
                let ops = format!("/api/f/{NAME}/");
                match (r.method.as_str(), r.path.as_str(), r.path.strip_prefix(&ops)) {
                    ("GET", "/api/fragments", _) => Response::json(200, &json!({ "fragments": [{ "name": NAME, "role": "editor", "kind": "app", "title": "Todo" }] })),
                    ("POST", "/api/fragments", _) => Response::json(200, &json!({
                        "name": "todo--n3w1", "npub": "npub1f", "owner": "npub1o", "visibility": "link", "viewToken": "v", "inboxToken": "i", "repo": "r", "canonical": "https://todo--n3w1.x/",
                    })),
                    ("GET", _, Some("status")) => Response::json(200, &status("editor")),
                    ("POST", _, Some("reads/list")) => Response::json(200, &json!({ "result": { "todos": [{ "id": 1, "text": "milk" }] }, "replayed": false })),
                    ("POST", _, Some("ops/add")) if body["input"]["text"] == "spill" => {
                        Response::json(422, &json!({ "error": "app_failed", "message": "add committed, but the platform refused its effects: no" }))
                    }
                    ("POST", _, Some("ops/add")) => Response::json(200, &json!({ "result": { "id": 7 }, "replayed": false })),
                    ("POST", _, Some("ops/digest")) => Response::unanswered(),
                    _ => Response::json(404, &json!({ "error": "not_found", "message": "no such route" })),
                }
            }),
        )
        .expect("start the fake host");
        (host, seen)
    }

    /// Goal: with no fragment named, a client sees the platform's tools,
    /// read-only unless --write, and each call asks the routes the mapping
    /// says, signed as this machine's key: the list, a fragment's status
    /// then its query, and with --write an operation by a fresh id (or the
    /// call's own) and a create. A write without --write is no tool, and a
    /// call whose answer was lost, or that failed, says its id.
    #[test]
    fn with_no_fragment_named_it_serves_the_platforms_tools() {
        let (host, seen) = platform_host();
        let client = Client::new(&host.url, crate::auth::fixed(7));
        let read = served(&client, None, false, &[
            initialize(1, "2025-06-18"),
            request(2, "tools/list", json!({})),
            call(3, platform::LIST, json!({})),
            call(4, platform::QUERY, json!({ "fragment": NAME, "operation": "list" })),
            call(5, platform::CALL, json!({ "fragment": NAME, "operation": "add", "input": { "text": "eggs" } })),
            call(6, platform::QUERY, json!({ "fragment": NAME, "operation": "add" })),
        ]);
        assert_eq!(read[0]["result"]["serverInfo"]["name"], "fragment");
        assert!(read[0]["result"]["instructions"].as_str().is_some_and(|i| i.contains("Nothing here changes them")), "{}", read[0]);
        assert_eq!(names(&read[1]), [platform::LIST, platform::DESCRIBE, platform::QUERY, platform::READ, mapping::SEARCH, mapping::QUOTE]);
        assert_eq!(text(&read[2]), format!("{NAME} (app, editor): Todo"));
        assert_eq!(text(&read[3]), r#"{"todos":[{"id":1,"text":"milk"}]}"#);
        assert_eq!(read[4]["error"]["code"], INVALID_PARAMS, "no write tool without --write: {}", read[4]);
        assert!(read[4]["error"]["message"].as_str().is_some_and(|m| m.contains("--write")));
        assert_eq!(read[5]["result"]["isError"], true, "a mutation is no query: the tool's error, in words: {}", read[5]);
        assert!(text(&read[5]).contains("only reads"), "{}", text(&read[5]));

        let wrote = served(&client, None, true, &[
            request(1, "tools/list", json!({})),
            call(2, platform::CALL, json!({ "fragment": NAME, "operation": "add", "input": { "text": "eggs" } })),
            call(3, platform::CALL, json!({ "fragment": NAME, "operation": "add", "id": "mine-1" })),
            call(4, platform::CALL, json!({ "fragment": NAME, "operation": "digest" })),
            call(5, platform::CREATE, json!({ "template": "todo", "title": "Shopping" })),
            call(6, platform::CALL, json!({ "fragment": NAME, "operation": "add", "input": { "text": "spill" } })),
        ]);
        assert_eq!(names(&wrote[0]).len(), 8, "two tools more: {:?}", names(&wrote[0]));
        assert_eq!(text(&wrote[1]), r#"{"id":7}"#);
        assert_eq!(wrote[3]["result"]["isError"], true);
        assert!(text(&wrote[3]).contains("It may have run: call it again with id mcp-"), "{}", text(&wrote[3]));
        assert!(text(&wrote[4]).starts_with("Made todo--n3w1, yours: https://todo--n3w1.x/"), "{}", text(&wrote[4]));
        // it committed, then failed: its id still named, so calling it again with it runs nothing twice
        assert!(text(&wrote[5]).starts_with("app_failed: add committed, but the platform refused its effects: no (operation id mcp-"), "{}", text(&wrote[5]));

        let seen = seen.lock().unwrap();
        let posts = |path: &str| seen.iter().filter(|r| r.0 == "POST" && r.1 == path).map(|r| r.2.clone()).collect::<Vec<_>>();
        assert_eq!(posts(&format!("/api/f/{NAME}/reads/list")).len(), 1, "read-only, the query alone left");
        let adds = posts(&format!("/api/f/{NAME}/ops/add"));
        assert_eq!(adds.len(), 3, "each write once, and none read-only: {adds:?}");
        assert!(adds[0]["id"].as_str().is_some_and(|id| id.starts_with("mcp-") && fragment_proto::valid_op_id(id)), "a fresh id");
        assert_eq!((&adds[0]["input"], &adds[1]["id"], &adds[1]["input"]), (&json!({ "text": "eggs" }), &json!("mine-1"), &json!({})), "the call's own id");
        let digests = posts(&format!("/api/f/{NAME}/ops/digest"));
        assert!(!digests.is_empty() && digests.iter().all(|d| d["id"] == digests[0]["id"]), "sent again only by its id: {digests:?}");
        assert_eq!(posts("/api/fragments"), [json!({ "label": "todo", "template": "todo", "title": "Shopping" })]);
        assert!(seen.iter().all(|r| r.3.as_deref() == Some("Nostr")), "each request signed with the key, as the CLI's are");
    }
}
