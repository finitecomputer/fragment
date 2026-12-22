//! cell/shell/wire.ts: the wire's types for the shell, from the same
//! document (mod.rs writes it, and `cargo xtask check` holds it to what
//! proto makes, as it does the OpenAPI document). Each component is a
//! TypeScript type of the same name, and `Routes` names each route by its
//! method and path, with what it takes and what it answers. The shell
//! reads it with `import type` alone: no byte of it is served.
//!
//! Only the subset of JSON Schema the document uses is read (each case
//! below); anything else is `unknown`, which TypeScript makes a reader
//! narrow before use, never a guess.

use std::fmt::Write;

use anyhow::{Context, Result};
use serde_json::{Map, Value};

/// How tightly a rendered type binds: a union's members and an array's
/// element are wrapped in parentheses when they bind more loosely.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Binds {
    Union,
    Intersection,
    Atom,
}

struct Ts {
    text: String,
    binds: Binds,
}

impl Ts {
    fn atom(text: impl Into<String>) -> Ts {
        Ts { text: text.into(), binds: Binds::Atom }
    }
    /// Its text, in parentheses when it binds more loosely than `at`.
    fn at(&self, at: Binds) -> String {
        if self.binds < at {
            format!("({})", self.text)
        } else {
            self.text.clone()
        }
    }
}

fn union(members: Vec<Ts>) -> Ts {
    let mut seen: Vec<Ts> = vec![];
    for m in members {
        if !seen.iter().any(|s| s.text == m.text) {
            seen.push(m);
        }
    }
    match seen.len() {
        0 => Ts::atom("never"),
        1 => seen.remove(0),
        _ => Ts { text: seen.iter().map(|m| m.at(Binds::Intersection)).collect::<Vec<_>>().join(" | "), binds: Binds::Union },
    }
}

fn intersection(parts: Vec<Ts>) -> Ts {
    let parts: Vec<String> = parts.iter().filter(|p| p.text != "unknown").map(|p| p.at(Binds::Atom)).collect();
    match parts.len() {
        0 => Ts::atom("unknown"),
        1 => Ts::atom(parts[0].clone()),
        _ => Ts { text: parts.join(" & "), binds: Binds::Intersection },
    }
}

/// A name TypeScript takes bare as a property; any other is quoted.
fn key(name: &str) -> String {
    let ident = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    if ident {
        name.to_string()
    } else {
        serde_json::to_string(name).expect("a string is JSON")
    }
}

/// A doc comment of `text`, at `indent`; nothing for none.
fn doc(text: Option<&str>, indent: &str) -> String {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else { return String::new() };
    let text = text.replace("*/", "*\\/");
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() == 1 {
        return format!("{indent}/** {} */\n", lines[0]);
    }
    let mut out = format!("{indent}/**\n");
    for line in lines {
        let line = line.trim_end();
        if line.is_empty() {
            let _ = writeln!(out, "{indent} *");
        } else {
            let _ = writeln!(out, "{indent} * {line}");
        }
    }
    let _ = writeln!(out, "{indent} */");
    out
}

const REF: &str = "#/components/schemas/";

/// Whether `s` is a closed set of strings a newer platform may add to (the
/// document's `x-fragment-open`): a reader must take a value it does not
/// know.
fn open(s: &Map<String, Value>) -> bool {
    s.get("x-fragment-open") == Some(&Value::Bool(true))
}

/// Each string value of a union of constants, if it is one.
fn string_consts(members: &[Value]) -> bool {
    !members.is_empty()
        && members.iter().all(|m| {
            m.get("const").is_some_and(Value::is_string) || m.get("enum").and_then(Value::as_array).is_some_and(|e| e.iter().all(Value::is_string))
        })
}

/// A string a newer platform may send that this build does not name: still
/// a string, without widening the named ones away in an editor.
const ANY_OTHER_STRING: &str = "(string & {})";

fn render(schema: &Value, indent: usize) -> Ts {
    match schema {
        Value::Bool(true) => return Ts::atom("unknown"),
        Value::Bool(false) => return Ts::atom("never"),
        Value::Object(_) => {}
        _ => return Ts::atom("unknown"),
    }
    let s = schema.as_object().expect("an object");
    // a reference, and what is said beside it (the same value, narrowed)
    if let Some(r) = s.get("$ref").and_then(Value::as_str) {
        let name = Ts::atom(r.strip_prefix(REF).unwrap_or("unknown"));
        let mut rest = s.clone();
        rest.remove("$ref");
        rest.remove("description");
        if !rest.keys().any(|k| matches!(k.as_str(), "properties" | "required" | "oneOf" | "anyOf")) {
            return name;
        }
        return intersection(vec![name, render(&Value::Object(rest), indent)]);
    }
    if let Some(c) = s.get("const") {
        return Ts::atom(serde_json::to_string(c).expect("JSON"));
    }
    if let Some(values) = s.get("enum").and_then(Value::as_array) {
        let mut members: Vec<Ts> = values.iter().map(|v| Ts::atom(serde_json::to_string(v).expect("JSON"))).collect();
        if open(s) && values.iter().all(Value::is_string) {
            members.push(Ts::atom(ANY_OTHER_STRING));
        }
        return union(members);
    }
    for word in ["oneOf", "anyOf"] {
        if let Some(members) = s.get(word).and_then(Value::as_array) {
            let mut each: Vec<Ts> = members.iter().map(|m| render(m, indent)).collect();
            if open(s) && string_consts(members) {
                each.push(Ts::atom(ANY_OTHER_STRING));
            }
            let either = union(each);
            let mut rest = s.clone();
            rest.remove(word);
            if !rest.contains_key("properties") && !rest.contains_key("required") {
                return either;
            }
            return intersection(vec![object(&rest, indent), either]);
        }
    }
    match s.get("type") {
        Some(Value::Array(types)) => {
            let members = types
                .iter()
                .map(|t| {
                    let mut one = s.clone();
                    one.insert("type".into(), t.clone());
                    render(&Value::Object(one), indent)
                })
                .collect();
            union(members)
        }
        Some(Value::String(t)) => match t.as_str() {
            "string" => Ts::atom("string"),
            "integer" | "number" => Ts::atom("number"),
            "boolean" => Ts::atom("boolean"),
            "null" => Ts::atom("null"),
            "array" => {
                let item = s.get("items").map_or_else(|| Ts::atom("unknown"), |i| render(i, indent));
                Ts::atom(format!("{}[]", item.at(Binds::Atom)))
            }
            "object" => object(s, indent),
            _ => Ts::atom("unknown"),
        },
        _ if s.contains_key("properties") || s.contains_key("required") || s.contains_key("additionalProperties") => object(s, indent),
        _ => Ts::atom("unknown"),
    }
}

/// An object's type: each property, optional unless required, with its
/// doc; a map's values where it names no property.
fn object(s: &Map<String, Value>, indent: usize) -> Ts {
    let empty = Map::new();
    let props = s.get("properties").and_then(Value::as_object).unwrap_or(&empty);
    let required: Vec<&str> = s.get("required").and_then(Value::as_array).map(|r| r.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let extra = s.get("additionalProperties").filter(|v| **v != Value::Bool(false));
    if props.is_empty() && required.is_empty() {
        return match extra {
            Some(values) => Ts::atom(format!("Record<string, {}>", render(values, indent).text)),
            None => Ts::atom("Record<string, never>"),
        };
    }
    let inner = "  ".repeat(indent + 1);
    let mut out = String::from("{\n");
    for (name, p) in props {
        out.push_str(&doc(p.get("description").and_then(Value::as_str), &inner));
        let mark = if required.contains(&name.as_str()) { "" } else { "?" };
        let _ = writeln!(out, "{inner}{}{mark}: {};", key(name), render(p, indent + 1).text);
    }
    // named as required, and said nowhere here: some value, as the members
    // beside it narrow it
    for name in required.iter().filter(|n| !props.contains_key(**n)) {
        let _ = writeln!(out, "{inner}{}: unknown;", key(name));
    }
    if extra.is_some() {
        let _ = writeln!(out, "{inner}[key: string]: unknown;");
    }
    let _ = write!(out, "{}}}", "  ".repeat(indent));
    Ts::atom(out)
}

/// A route's answer: its success's JSON, bytes as a Blob, nothing for a
/// socket's upgrade or an empty success.
fn answer(op: &Value) -> String {
    let Some(responses) = op["responses"].as_object() else { return "unknown".into() };
    let Some((code, ok)) = responses.iter().find(|(c, _)| c.starts_with('2') || c.as_str() == "101") else { return "unknown".into() };
    if code == "101" {
        return "never".into();
    }
    match ok.get("content").and_then(Value::as_object) {
        Some(content) => match content.get("application/json") {
            Some(json) => render(&json["schema"], 2).text,
            None => "Blob".into(),
        },
        None => "undefined".into(),
    }
}

fn body(op: &Value) -> String {
    let Some(content) = op.get("requestBody").and_then(|b| b["content"].as_object()) else { return "undefined".into() };
    match content.get("application/json") {
        Some(json) => render(&json["schema"], 2).text,
        None => "Blob | ArrayBuffer | ArrayBufferView".into(),
    }
}

fn query(op: &Value) -> Option<String> {
    let params: Vec<&Value> = op["parameters"].as_array().map(|p| p.iter().filter(|p| p["in"] == "query").collect()).unwrap_or_default();
    if params.is_empty() {
        return None;
    }
    let mut out = String::from("{\n");
    for p in params {
        let name = p["name"].as_str().unwrap_or_default();
        out.push_str(&doc(p.get("description").and_then(Value::as_str), "      "));
        let mark = if p["required"] == Value::Bool(true) { "" } else { "?" };
        let _ = writeln!(out, "      {}{mark}: {};", key(name), render(&p["schema"], 3).text);
    }
    out.push_str("    }");
    Some(out)
}

pub fn render_file(doc_: &Value) -> Result<String> {
    let schemas = doc_["components"]["schemas"].as_object().context("the document has components")?;
    let paths = doc_["paths"].as_object().context("the document has paths")?;
    let mut ts = String::from(
        "// Generated by `cargo xtask wire` from crates/proto (its src/routes.rs and\n\
         // the types it names, through docs/wire/openapi.json): edit those, never\n\
         // this file (xtask/src/wire/typescript.rs). docs/api.md says what each\n\
         // route means; the shell reads these with `import type` alone.\n",
    );
    for (name, schema) in schemas {
        ts.push('\n');
        ts.push_str(&doc(schema.get("description").and_then(Value::as_str), ""));
        let _ = writeln!(ts, "export type {name} = {};", render(schema, 0).text);
    }
    ts.push_str("\n/** Each route the wire names, as `<METHOD> <path>` (its parameters in braces): what it takes and what it answers on success. */\nexport interface Routes {\n");
    for (path, ops) in paths {
        let Some(ops) = ops.as_object() else { continue };
        for (method, op) in ops {
            let summary = [op.get("operationId").and_then(Value::as_str).map(|id| format!("`{id}`")), op.get("summary").and_then(Value::as_str).map(str::to_string)];
            let said: Vec<String> = summary.into_iter().flatten().collect();
            ts.push_str(&doc(Some(&said.join(": ")), "  "));
            let _ = writeln!(ts, "  {}: {{", key(&format!("{} {path}", method.to_ascii_uppercase())));
            if let Some(q) = query(op) {
                let _ = writeln!(ts, "    query: {q};");
            }
            let _ = writeln!(ts, "    body: {};", body(op));
            let _ = writeln!(ts, "    answer: {};", answer(op));
            ts.push_str("  };\n");
        }
    }
    ts.push_str("}\n");
    Ok(ts)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{render, render_file};

    fn ts(schema: serde_json::Value) -> String {
        render(&schema, 0).text
    }

    /// Goal: each shape the document uses reads as the TypeScript a reader
    /// expects. Valid: scalars, nullables, arrays, references, literals,
    /// unions and objects, optional unless required.
    #[test]
    fn each_shape_the_document_uses_is_its_typescript() {
        assert_eq!(ts(json!({"type": "string"})), "string");
        assert_eq!(ts(json!({"type": "integer", "format": "int64"})), "number");
        assert_eq!(ts(json!({"type": ["string", "null"]})), "string | null");
        assert_eq!(ts(json!({"type": "array", "items": {"$ref": "#/components/schemas/Row"}})), "Row[]");
        assert_eq!(ts(json!({"type": "array", "items": {"type": ["string", "null"]}})), "(string | null)[]");
        assert_eq!(ts(json!({"const": "hello", "type": "string"})), "\"hello\"");
        assert_eq!(ts(json!({"enum": ["a", "b"], "type": "string"})), "\"a\" | \"b\"");
        assert_eq!(ts(json!({"anyOf": [{"$ref": "#/components/schemas/Role"}, {"type": "null"}]})), "Role | null");
        assert_eq!(ts(json!({"type": "object", "additionalProperties": {"type": "integer"}})), "Record<string, number>");
        let obj = ts(json!({"type": "object", "properties": {"a": {"type": "string", "description": "An a."}, "b-c": {"type": "boolean"}}, "required": ["a"]}));
        assert_eq!(obj, "{\n  /** An a. */\n  a: string;\n  \"b-c\"?: boolean;\n}");
    }

    /// Goal: a value a newer platform may add (`x-fragment-open`) is still
    /// read. Valid: an open set of strings takes any string too; a closed
    /// one does not.
    #[test]
    fn an_open_set_of_strings_takes_any_other_string() {
        assert_eq!(ts(json!({"oneOf": [{"const": "info"}, {"const": "warn"}], "x-fragment-open": true})), "\"info\" | \"warn\" | (string & {})");
        assert_eq!(ts(json!({"enum": ["x"], "x-fragment-open": true})), "\"x\" | (string & {})");
        assert_eq!(ts(json!({"oneOf": [{"const": "info"}, {"const": "warn"}]})), "\"info\" | \"warn\"");
    }

    /// Goal: what is said beside a reference or a union narrows it, and
    /// nothing unknown is guessed. Valid: a reference with properties is
    /// their intersection. Invalid: a schema the document never uses is
    /// `unknown`, `false` is `never`.
    #[test]
    fn what_is_said_beside_narrows_and_nothing_is_guessed() {
        let narrowed = ts(json!({"$ref": "#/components/schemas/Present", "properties": {"type": {"const": "presence"}}, "required": ["type"]}));
        assert_eq!(narrowed, "Present & {\n  type: \"presence\";\n}");
        assert_eq!(ts(json!({"not": {"type": "string"}})), "unknown");
        assert_eq!(ts(json!(true)), "unknown");
        assert_eq!(ts(json!(false)), "never");
        let union = ts(json!({"properties": {"id": {"type": "string"}}, "required": ["id"], "oneOf": [{"properties": {"ok": {"const": true}}}, {"properties": {"ok": {"const": false}}}]}));
        assert!(union.starts_with("{\n  id: string;\n} & ("), "{union}");
    }

    /// Goal: routes read as their method and path, with what they take and
    /// answer. Replay: the same document renders the same text.
    #[test]
    fn routes_name_what_they_take_and_answer_the_same_each_time() {
        let doc = json!({
            "components": {"schemas": {"Done": {"type": "object", "properties": {"ok": {"type": "boolean"}}, "required": ["ok"]}}},
            "paths": {"/api/f/{name}/x": {"put": {
                "operationId": "x.put", "summary": "Puts x.",
                "parameters": [{"in": "path", "name": "name", "required": true, "schema": {"type": "string"}}, {"in": "query", "name": "at", "schema": {"type": "integer"}}],
                "requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/Done"}}}},
                "responses": {"200": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/Done"}}}}, "400": {}}
            }}}
        });
        let file = render_file(&doc).unwrap();
        assert!(file.contains("export type Done = {\n  ok: boolean;\n};"), "{file}");
        assert!(file.contains("  /** `x.put`: Puts x. */\n  \"PUT /api/f/{name}/x\": {\n    query: {\n      at?: number;\n    };\n    body: Done;\n    answer: Done;\n  };"), "{file}");
        assert_eq!(file, render_file(&doc).unwrap());
    }
}
