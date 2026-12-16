//! MCP's envelope, JSON-RPC 2.0, as each server of fragment speaks it
//! whatever carries it: `fragment mcp` over stdio (cli/src/mcp.rs). It
//! holds no transport and no tools: a message read, its answer made, and
//! a tool's result in MCP's shape. Which tools a server offers, and what
//! each call asks of the platform, is `crate::tools`.

use serde_json::{json, Value};

/// The revisions a server answers in kind, newest first: it serves tools
/// alone, whose messages they share. A client offering another is
/// answered with the newest, and chooses whether to go on.
pub const PROTOCOL_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

// JSON-RPC's error codes (MCP answers an unknown tool with -32602).
pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const INTERNAL_ERROR: i64 = -32603;

/// An error answered as JSON-RPC's `error`, with the platform's (or the
/// CLI's) own error in its `data` when there is one.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> RpcError {
        RpcError { code, message: message.into(), data: None }
    }
}

/// A message, read.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// A request, to answer.
    Request { id: Value, method: String, params: Value },
    /// A notification (`initialized`, `cancelled`), or a client's answer
    /// (a server of ours asks nothing of a client): nothing to answer.
    Quiet,
    /// Not a message a server can take: answered with this.
    Refused(Value),
}

/// One message, as JSON-RPC reads it: an object (no batches) whose id is
/// a string or a number, naming its method.
pub fn read(message: Value) -> Incoming {
    let Value::Object(mut message) = message else {
        return Incoming::Refused(failure(Value::Null, RpcError::new(INVALID_REQUEST, "a message is one JSON-RPC object (no batches)")));
    };
    let id = match message.remove("id") {
        None => None,
        Some(id @ (Value::String(_) | Value::Number(_))) => Some(id),
        Some(_) => return Incoming::Refused(failure(Value::Null, RpcError::new(INVALID_REQUEST, "an id is a string or a number"))),
    };
    let Some(method) = message.get("method").and_then(Value::as_str).map(str::to_string) else {
        return match id {
            Some(id) if !message.contains_key("result") && !message.contains_key("error") => Incoming::Refused(failure(id, RpcError::new(INVALID_REQUEST, "a request names its method"))),
            _ => Incoming::Quiet,
        };
    };
    let params = message.remove("params").unwrap_or(Value::Null);
    match id {
        Some(id) => Incoming::Request { id, method, params },
        None => Incoming::Quiet,
    }
}

/// A request's answer.
pub fn answer(id: Value, result: Result<Value, RpcError>) -> Value {
    match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(e) => failure(id, e),
    }
}

/// A refusal, as JSON-RPC's `error`.
pub fn failure(id: Value, e: RpcError) -> Value {
    let mut error = json!({ "code": e.code, "message": e.message });
    if let Some(data) = e.data {
        error["data"] = data;
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": error })
}

/// The revision `initialize` is answered with: the client's, when it is
/// one a server answers in kind, else the newest.
pub fn version(params: &Value) -> &'static str {
    let offered = params.get("protocolVersion").and_then(Value::as_str);
    PROTOCOL_VERSIONS.iter().copied().find(|v| Some(*v) == offered).unwrap_or(PROTOCOL_VERSIONS[0])
}

/// `initialize`'s answer: the revision, a server of tools alone, its name
/// and what it says to the model first.
pub fn initialized(params: &Value, title: &str, version: &str, instructions: &str) -> Value {
    json!({
        "protocolVersion": self::version(params),
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": "fragment", "title": title, "version": version },
        "instructions": instructions,
    })
}

/// A tool's result, in words for a model.
pub fn said(text: String) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": false })
}

/// A tool call that did not do what it asked, in words a model can act on
/// (MCP's tool error: a result, not JSON-RPC's `error`).
pub fn refused(text: String) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: a request is read with its id and params, a notification or
    /// a client's answer is quiet, and anything else is refused as
    /// JSON-RPC says, with the id when there is one.
    #[test]
    fn a_message_is_read_as_json_rpc_says() {
        let r = read(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
        assert_eq!(r, Incoming::Request { id: json!(1), method: "tools/list".into(), params: Value::Null });
        assert_eq!(read(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })), Incoming::Quiet);
        assert_eq!(read(json!({ "jsonrpc": "2.0", "id": "a", "result": {} })), Incoming::Quiet, "a client's answer");
        let refused = |m: Value| match read(m) {
            Incoming::Refused(a) => (a["id"].clone(), a["error"]["code"].as_i64()),
            other => panic!("{other:?}"),
        };
        assert_eq!(refused(json!([1, 2])), (Value::Null, Some(INVALID_REQUEST)), "no batches");
        assert_eq!(refused(json!({ "id": [1], "method": "ping" })), (Value::Null, Some(INVALID_REQUEST)));
        assert_eq!(refused(json!({ "id": 7 })), (json!(7), Some(INVALID_REQUEST)), "a request names its method");
    }

    /// Goal: a client's revision is answered in kind when it is one of
    /// ours, else with the newest.
    #[test]
    fn a_revision_is_answered_in_kind_or_with_the_newest() {
        assert_eq!(version(&json!({ "protocolVersion": "2025-03-26" })), "2025-03-26");
        assert_eq!(version(&json!({ "protocolVersion": "1999-01-01" })), PROTOCOL_VERSIONS[0]);
        assert_eq!(version(&Value::Null), PROTOCOL_VERSIONS[0]);
        let i = initialized(&json!({ "protocolVersion": "2025-06-18" }), "t", "1", "say");
        assert_eq!((i["protocolVersion"].as_str(), i["serverInfo"]["name"].as_str(), i["instructions"].as_str()), (Some("2025-06-18"), Some("fragment"), Some("say")));
        let e = answer(json!(2), Err(RpcError { code: INVALID_PARAMS, message: "m".into(), data: Some(json!({ "code": "x" })) }));
        assert_eq!(e, json!({ "jsonrpc": "2.0", "id": 2, "error": { "code": INVALID_PARAMS, "message": "m", "data": { "code": "x" } } }));
    }
}
