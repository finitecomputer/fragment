//! A fragment's operations as tools, and the platform's two tools beside
//! them: the one mapping that `fragment mcp` (cli/src/mcp.rs) and the
//! platform's agent (cell/src/finite_agent/tools.rs) both offer from
//! (docs/api.md, "Operations as MCP tools").
//!
//! A tool is an operation whose `fragment.json` entry has a `description`,
//! that the caller's role may call, and whose input is an object (a tool's
//! arguments are one): a query always, and a mutation or a job only where
//! writes are served, since they change state (`OpKind`: master's one mark
//! of a read). Its name and description are the operation's, its input
//! schema the operation's (`{"type": "object"}` when it declares none), and
//! its output schema the operation's `output` when that is an object's, as
//! MCP's `outputSchema` must be (the platform checks every answer against
//! it, so a result's `structuredContent` is always one it admits).
//!
//! Beside its operations, a reader has `fragment-search`: fragments'
//! indexes searched as one (`POST /api/search`), and everyone has
//! `fragment-quote`: what a planned job would cost the caller's payer, and
//! what they have left (`POST /api/ledger/quote`). Their arguments are
//! those routes' questions, and their names are none an operation can have
//! (an operation's is `a-z`, `0-9` and `_`: `valid_op_name`).

use std::collections::BTreeMap;

use fragment_proto::ledger::{QUOTE_CALLS_MAX, QUOTE_ITEMS_MAX};
use fragment_proto::search::{IN_MAX, RESULTS_MAX};
use fragment_proto::{OpDecl, OpKind, Role};
use serde_json::{json, Value};

pub mod agent;
pub mod declared;

/// The search tool's name.
pub const SEARCH: &str = "fragment-search";
/// The quote tool's name.
pub const QUOTE: &str = "fragment-quote";

/// Why an operation a fragment declares is no tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotTool {
    /// Its manifest entry says nothing of what it does.
    Undescribed,
    /// It changes state, and only reads are served.
    Writes,
    /// It needs a role the caller does not hold there.
    Role(Role),
    /// Its input is not an object, and a tool's arguments are one.
    NotObject,
}

/// An operation's input schema as a tool's: the operation's own when it
/// is an object's (one naming no type is made to say so), `{"type":
/// "object"}` when it declares none, and none when it is another type's.
pub fn input_schema(decl: &OpDecl) -> Option<Value> {
    let Some(input) = &decl.input else { return Some(json!({ "type": "object" })) };
    let Value::Object(schema) = input else { return None };
    match schema.get("type") {
        None => {
            let mut schema = schema.clone();
            schema.insert("type".into(), json!("object"));
            Some(Value::Object(schema))
        }
        Some(t) if t == "object" => Some(input.clone()),
        Some(_) => None,
    }
}

/// An operation's output schema as a tool's (MCP's `outputSchema`): its
/// `output` when that is an object's, as MCP's must be; none when it
/// declares none, or one that admits another type (its answers are still
/// checked against it).
pub fn output_schema(decl: &OpDecl) -> Option<Value> {
    decl.output.as_ref().filter(|o| o["type"] == "object").cloned()
}

/// `op` as a tool for a caller holding `role`, served read-only or with
/// `write`: its definition (`{name, description, inputSchema,
/// outputSchema?, annotations}`, MCP's), or why it is none.
pub fn tool(op: &str, decl: &OpDecl, role: Role, write: bool) -> Result<Value, NotTool> {
    let Some(description) = &decl.description else { return Err(NotTool::Undescribed) };
    if decl.kind != OpKind::Query && !write {
        return Err(NotTool::Writes);
    }
    if decl.role > role {
        return Err(NotTool::Role(decl.role));
    }
    let schema = input_schema(decl).ok_or(NotTool::NotObject)?;
    assert!(schema["type"] == "object", "a tool's arguments are an object");
    // a query reads; a mutation or a job changes state, each call once (a
    // fresh id), and a job may reach the world (`job.fetch`, AI steps)
    let annotations = match decl.kind {
        OpKind::Query => json!({ "readOnlyHint": true, "openWorldHint": false }),
        OpKind::Mutation => json!({ "readOnlyHint": false, "idempotentHint": false, "openWorldHint": false }),
        OpKind::Job => json!({ "readOnlyHint": false, "idempotentHint": false, "openWorldHint": true }),
    };
    let mut tool = json!({ "name": op, "description": description, "inputSchema": schema, "annotations": annotations });
    if let Some(output) = output_schema(decl) {
        tool["outputSchema"] = output;
    }
    Ok(tool)
}

/// The tools of a fragment's operations, in name order.
pub fn tools(operations: &BTreeMap<String, OpDecl>, role: Role, write: bool) -> Vec<Value> {
    operations.iter().filter_map(|(op, d)| tool(op, d, role, write).ok()).collect()
}

/// Which fragments a search looks in when its question names none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchIn {
    /// The fragment a server serves (`fragment mcp`'s).
    Served,
    /// None: the question names them (an agent that serves no fragment).
    Named,
}

/// The search tool: the search route's question, its answer.
pub fn search(scope: SearchIn) -> Value {
    let (whose, in_named, required) = match scope {
        SearchIn::Served => ("this fragment's, or each named in `in`", "The fragments to search, each named in full (this one's, unless named)", json!(["q"])),
        SearchIn::Named => ("each named in `in`", "The fragments to search, each named in full", json!(["q", "in"])),
    };
    json!({
        "name": SEARCH,
        "description": format!("Search fragments' indexes by words and meaning, as one: {whose} (a parent brain and its sources, say). Each result is a section of one of their sources (a page, a conversation), best first, named by its fragment, with a snippet of its best part. Each fragment searched is one you may read; `fragments` says how each answered. Your question is embedded once on the platform's model, paid as you."),
        "inputSchema": {
            "type": "object",
            "required": required,
            "properties": {
                "q": { "type": "string", "description": "What to find, in words" },
                "in": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": IN_MAX, "description": in_named },
                "limit": { "type": "integer", "minimum": 1, "maximum": RESULTS_MAX, "description": "How many results, at most" },
                "mode": { "enum": ["hybrid", "lexical", "semantic"], "description": "By words and meaning (hybrid, the default), words alone, or meaning alone" },
                "fields": { "type": "object", "additionalProperties": { "type": "string" }, "description": "Only sources with each of these fields (\"kind\": \"chat\")" },
                "after": { "type": "string", "description": "Only sections at or after this time (RFC 3339)" },
                "before": { "type": "string", "description": "Only sections before this time" }
            },
            "additionalProperties": false
        },
        "annotations": { "readOnlyHint": true, "openWorldHint": false }
    })
}

/// The quote tool: the quote route's question, its answer.
pub fn quote() -> Value {
    let calls = json!({ "type": "integer", "minimum": 1, "maximum": QUOTE_CALLS_MAX, "description": "How many calls (absent, one)" });
    let tokens = |what: &str| json!({ "type": "integer", "minimum": 0, "description": format!("{what} tokens a call") });
    json!({
        "name": QUOTE,
        "description": "What a planned job would cost your owner (you, if you are a person), priced with the same book the platform charges with, and what they have left this month. Quote before anything likely to cost more than about $1, or repeated or looping, and say both in one sentence. Each item is calls on a vendor's unit (`elevenlabs:character`, its units each call's characters; `perplexity:call`), a model's calls with their tokens (`cheap`, `medium`), or any other usage. An item the book does not price is said to be unknown, never guessed. It spends nothing; with no items it reads what is left.",
        "inputSchema": {
            "type": "object",
            "required": ["items"],
            "properties": {
                "items": {
                    "type": "array",
                    "maxItems": QUOTE_ITEMS_MAX,
                    "items": { "oneOf": [
                        { "type": "object", "required": ["key"], "additionalProperties": false, "properties": {
                            "key": { "type": "string", "description": "A vendor's unit, `<vendor>:<unit>` (`perplexity:call`, `elevenlabs:character`, `xai:tick`)" },
                            "units": { "type": "integer", "minimum": 0, "description": "Each call's units: a unit its vendor counts must say them (`elevenlabs:character` its text's characters, `xai:tick` its cost in ticks, 10^10 a dollar); absent, one" },
                            "calls": calls,
                        } },
                        { "type": "object", "required": ["model"], "additionalProperties": false, "properties": {
                            "model": { "type": "string", "description": "A tier (`cheap`, `medium`) or a model's id" },
                            "input": tokens("Uncached input"), "cachedInput": tokens("Cached input"), "cacheWrite": tokens("Cache-written"), "output": tokens("Output"),
                            "calls": calls,
                        } },
                        { "type": "object", "required": ["usage"], "additionalProperties": false, "properties": {
                            "usage": { "type": "object", "description": "A ledger row's usage: {\"kind\": \"awake\", \"instance\": \"2vcpu-6gib\", \"ms\": 3600000}" },
                            "calls": calls,
                        } },
                    ] },
                },
            },
            "additionalProperties": false,
        },
        "annotations": { "readOnlyHint": true, "openWorldHint": false },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_operations_input_schema_is_its_tools() {
        let op = |input: Option<Value>| OpDecl { kind: OpKind::Query, role: Role::Viewer, input, output: None, ephemeral: false, description: Some("d".into()) };
        assert_eq!(input_schema(&op(None)), Some(json!({ "type": "object" })));
        assert_eq!(input_schema(&op(Some(json!({ "properties": {} })))), Some(json!({ "type": "object", "properties": {} })));
        let closed = json!({ "type": "object", "additionalProperties": false });
        assert_eq!(input_schema(&op(Some(closed.clone()))), Some(closed));
        assert_eq!(input_schema(&op(Some(json!({ "type": "string" })))), None);
        assert_eq!(input_schema(&op(Some(json!({ "type": ["object", "null"] })))), None, "only an object's");
        let job = OpDecl { kind: OpKind::Job, ..op(None) };
        assert_eq!(tool("j", &job, Role::Editor, false), Err(NotTool::Writes));
        assert_eq!(tool("j", &job, Role::Editor, true).map(|t| t["annotations"]["openWorldHint"].clone()), Ok(json!(true)), "a job may reach the world");
        assert_eq!(tool("q", &OpDecl { description: None, ..op(None) }, Role::Owner, true), Err(NotTool::Undescribed));
    }

    /// Goal: an operation's declared `output` is its tool's `outputSchema`
    /// where MCP's can be one (an object's), and no tool claims an output
    /// its operation never declared.
    #[test]
    fn an_operations_output_schema_is_its_tools() {
        let op = |output: Option<Value>| OpDecl { kind: OpKind::Query, role: Role::Viewer, input: None, output, ephemeral: false, description: Some("d".into()) };
        let todos = json!({ "type": "object", "required": ["todos"], "properties": { "todos": { "type": "array" } } });
        let listed = tool("list", &op(Some(todos.clone())), Role::Viewer, false).unwrap();
        assert_eq!(listed["outputSchema"], todos);
        assert!(tool("list", &op(None), Role::Viewer, false).unwrap().get("outputSchema").is_none(), "none declared, none claimed");
        for other in [json!({ "type": "array" }), json!({ "type": ["object", "null"] }), json!({ "properties": {} })] {
            let t = tool("list", &op(Some(other.clone())), Role::Viewer, false).unwrap();
            assert!(t.get("outputSchema").is_none(), "{other}: MCP's is an object's");
        }
    }

    /// Goal: the platform's tools are named as no operation can be, and a
    /// search that serves no fragment asks for the fragments it searches.
    #[test]
    fn the_platforms_tools_are_no_operations_and_a_search_says_where() {
        assert!(!fragment_proto::valid_op_name(SEARCH) && !fragment_proto::valid_op_name(QUOTE));
        assert_eq!(search(SearchIn::Served)["inputSchema"]["required"], json!(["q"]));
        assert_eq!(search(SearchIn::Named)["inputSchema"]["required"], json!(["q", "in"]));
        assert_eq!(quote()["name"], QUOTE);
    }
}
