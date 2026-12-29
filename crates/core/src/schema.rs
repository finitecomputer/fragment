//! Operation schemas, `input` and `output`: a bounded subset of JSON
//! Schema, checked when `fragment.json` is read and enforced on every call,
//! an input before it runs and an answer before it is passed on. An
//! operation's schemas are also its tool's for agents (MCP's `inputSchema`
//! and `outputSchema`), so the subset is the part model tool-calling uses.
//!
//! Validation keywords: `type` (one or a list of `null`, `boolean`,
//! `integer`, `number`, `string`, `array`, `object`), `enum`, `const`,
//! `minLength`/`maxLength` (characters), `minimum`/`maximum`/
//! `exclusiveMinimum`/`exclusiveMaximum`, `items`, `minItems`/`maxItems`,
//! `uniqueItems`, `properties`, `required`, `additionalProperties`
//! (boolean or schema), `minProperties`/`maxProperties`. Annotations
//! (`title`, `description`, `default`, `examples`, `$comment`, `$schema`)
//! are allowed and ignored. Anything else is refused at deploy rather than
//! silently not enforced.

use std::collections::HashSet;

use serde_json::{Map, Value};

/// A schema's JSON text.
pub const SCHEMA_MAX_BYTES: usize = 16 * 1024;
/// Nesting of schemas within a schema.
pub const SCHEMA_MAX_DEPTH: usize = 16;

const ANNOTATIONS: [&str; 6] = ["title", "description", "default", "examples", "$comment", "$schema"];
const KEYWORDS: [&str; 18] = [
    "type",
    "enum",
    "const",
    "minLength",
    "maxLength",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "items",
    "minItems",
    "maxItems",
    "uniqueItems",
    "properties",
    "required",
    "additionalProperties",
    "minProperties",
    "maxProperties",
];
const TYPES: [&str; 7] = ["null", "boolean", "integer", "number", "string", "array", "object"];

/// Checks that `schema` is inside the subset.
pub fn check(schema: &Value) -> Result<(), String> {
    let text = schema.to_string();
    if text.len() > SCHEMA_MAX_BYTES {
        return Err(format!("the schema is over {SCHEMA_MAX_BYTES} bytes"));
    }
    check_at(schema, "", 0)
}

fn check_at(schema: &Value, at: &str, depth: usize) -> Result<(), String> {
    if depth > SCHEMA_MAX_DEPTH {
        return Err(format!("{at}: schemas nest at most {SCHEMA_MAX_DEPTH} deep"));
    }
    let obj = match schema {
        Value::Bool(_) => return Ok(()),
        Value::Object(o) => o,
        _ => return Err(format!("{at}: a schema is an object or a boolean")),
    };
    for (k, v) in obj {
        if ANNOTATIONS.contains(&k.as_str()) {
            continue;
        }
        if !KEYWORDS.contains(&k.as_str()) {
            return Err(format!("{at}: `{k}` is not in the supported schema subset"));
        }
        let bad = |what: &str| Err(format!("{at}/{k}: must be {what}"));
        match k.as_str() {
            "type" => {
                let ok = |t: &Value| t.as_str().is_some_and(|t| TYPES.contains(&t));
                let valid = match v {
                    Value::Array(a) => !a.is_empty() && a.iter().all(ok),
                    t => ok(t),
                };
                if !valid {
                    return bad("a type name or a list of them");
                }
            }
            "enum" if !v.as_array().is_some_and(|a| !a.is_empty()) => return bad("a non-empty array"),
            "minLength" | "maxLength" | "minItems" | "maxItems" | "minProperties" | "maxProperties" if v.as_u64().is_none() => {
                return bad("a non-negative integer")
            }
            "minimum" | "maximum" | "exclusiveMinimum" | "exclusiveMaximum" if !v.is_number() => return bad("a number"),
            "uniqueItems" if !v.is_boolean() => return bad("a boolean"),
            "required" if !v.as_array().is_some_and(|a| a.iter().all(Value::is_string)) => return bad("an array of property names"),
            "items" => check_at(v, &format!("{at}/items"), depth + 1)?,
            "additionalProperties" => check_at(v, &format!("{at}/additionalProperties"), depth + 1)?,
            "properties" => {
                let props = v.as_object().ok_or_else(|| format!("{at}/properties: must be an object"))?;
                for (name, s) in props {
                    check_at(s, &format!("{at}/properties/{name}"), depth + 1)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn type_of(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn type_matches(want: &str, v: &Value) -> bool {
    let got = type_of(v);
    want == got || (want == "number" && got == "integer") || (want == "integer" && v.as_f64().is_some_and(|f| f.fract() == 0.0 && f.is_finite()))
}

/// What a schema checks, which decides how its refusal reads. An input's
/// refusal goes back to the caller who sent it. An answer's is also kept in
/// the app's events, which every viewer reads, so it names only what the
/// schema declares: a key the schema does not name is the answer's data,
/// and its place in a path reads `<key>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checked {
    Input,
    Answer,
}

impl Checked {
    fn root(self) -> &'static str {
        match self {
            Checked::Input => "the input",
            Checked::Answer => "the answer",
        }
    }
}

/// Validates `v` against a schema that passed [`check`]. The error names
/// the JSON pointer of the first offending value, or "the input" / "the
/// answer" when that is `v` itself.
pub fn validate(schema: &Value, v: &Value, checked: Checked) -> Result<(), String> {
    validate_at(schema, v, "", checked)
}

/// Checks an operation's answer, as the app wrote its JSON, against its
/// declared `output`. An app's answer passes through the cell unread, at any
/// depth, unless its operation declares one; an answer that cannot be read
/// to check (one nested 128 levels deep or more, past serde_json's recursion
/// limit) is refused as one that does not match, the app's to fix and never
/// a retry's.
pub fn check_answer(schema: &Value, raw: &str) -> Result<(), String> {
    // Read as bytes, as the cell reads all JSON text (`json_text`): one
    // decoder for `Value` in its Wasm.
    let answer: Value = serde_json::from_slice(raw.as_bytes()).map_err(|e| format!("the answer: could not be read to check it ({e})"))?;
    validate(schema, &answer, Checked::Answer)
}

fn plural(n: u64, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

fn at_or_root(at: &str, checked: Checked) -> &str {
    if at.is_empty() {
        checked.root()
    } else {
        at
    }
}

fn validate_at(schema: &Value, v: &Value, at: &str, checked: Checked) -> Result<(), String> {
    let s = match schema {
        Value::Bool(true) => return Ok(()),
        Value::Bool(false) => return Err(format!("{}: no value is allowed here", at_or_root(at, checked))),
        Value::Object(o) => o,
        _ => return Ok(()),
    };
    let fail = |msg: String| Err(format!("{}: {msg}", at_or_root(at, checked)));
    let num = |k: &str| s.get(k).and_then(Value::as_f64);
    let count = |k: &str| s.get(k).and_then(Value::as_u64);
    if let Some(t) = s.get("type") {
        let wants: Vec<&str> = match t {
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
            t => t.as_str().into_iter().collect(),
        };
        if !wants.iter().any(|w| type_matches(w, v)) {
            return fail(format!("must be {}, not {}", wants.join(" or "), type_of(v)));
        }
    }
    if let Some(allowed) = s.get("enum").and_then(Value::as_array) {
        if !allowed.contains(v) {
            return fail(format!("must be one of {}", Value::Array(allowed.clone())));
        }
    }
    if let Some(c) = s.get("const") {
        if c != v {
            return fail(format!("must be {c}"));
        }
    }
    match v {
        Value::String(text) => {
            let n = text.chars().count() as u64;
            if let Some(m) = count("minLength").filter(|m| n < *m) {
                return fail(format!("must be at least {}", plural(m, "character")));
            }
            if let Some(m) = count("maxLength").filter(|m| n > *m) {
                return fail(format!("must be at most {}", plural(m, "character")));
            }
        }
        Value::Number(n) => {
            let x = n.as_f64().unwrap_or(f64::NAN);
            if num("minimum").is_some_and(|m| x < m) {
                return fail(format!("must be at least {}", s["minimum"]));
            }
            if num("maximum").is_some_and(|m| x > m) {
                return fail(format!("must be at most {}", s["maximum"]));
            }
            if num("exclusiveMinimum").is_some_and(|m| x <= m) {
                return fail(format!("must be more than {}", s["exclusiveMinimum"]));
            }
            if num("exclusiveMaximum").is_some_and(|m| x >= m) {
                return fail(format!("must be less than {}", s["exclusiveMaximum"]));
            }
        }
        Value::Array(items) => {
            let n = items.len() as u64;
            if let Some(m) = count("minItems").filter(|m| n < *m) {
                return fail(format!("must have at least {}", plural(m, "item")));
            }
            if let Some(m) = count("maxItems").filter(|m| n > *m) {
                return fail(format!("must have at most {}", plural(m, "item")));
            }
            if s.get("uniqueItems") == Some(&Value::Bool(true)) {
                if let Some(i) = first_repeat(items) {
                    return fail(format!("item {i} repeats an earlier item"));
                }
            }
            if let Some(item_schema) = s.get("items") {
                for (i, item) in items.iter().enumerate() {
                    validate_at(item_schema, item, &format!("{at}/{i}"), checked)?;
                }
            }
        }
        Value::Object(fields) => validate_object(s, fields, at, checked)?,
        _ => {}
    }
    Ok(())
}

/// The first item equal to an earlier one. Public callers reach this with
/// up to 256 KiB of input, so each item is keyed once by its canonical
/// JSON (a set lookup each) rather than compared with every earlier item.
fn first_repeat(items: &[Value]) -> Option<usize> {
    let mut seen = HashSet::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let mut key = String::new();
        unique_key(item, &mut key);
        if !seen.insert(key) {
            return Some(i);
        }
    }
    None
}

/// A key equal for two values exactly when they are equal as JSON values
/// (`Value`'s own equality): object keys in order, and a float zero written
/// one way, since `-0.0 == 0.0`. Recursion is bounded by the input's
/// nesting, which parsing already limits.
fn unique_key(v: &Value, out: &mut String) {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_unstable();
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String((*k).clone()).to_string());
                out.push(':');
                unique_key(&map[k.as_str()], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                unique_key(item, out);
            }
            out.push(']');
        }
        Value::Number(n) if n.is_f64() && n.as_f64() == Some(0.0) => out.push_str("0.0"),
        other => out.push_str(&other.to_string()),
    }
}

fn validate_object(s: &Map<String, Value>, fields: &Map<String, Value>, at: &str, checked: Checked) -> Result<(), String> {
    let n = fields.len() as u64;
    let count = |k: &str| s.get(k).and_then(Value::as_u64);
    if count("minProperties").is_some_and(|m| n < m) {
        return Err(format!("{}: must have at least {} properties", at_or_root(at, checked), count("minProperties").unwrap_or(0)));
    }
    if count("maxProperties").is_some_and(|m| n > m) {
        return Err(format!("{}: must have at most {} properties", at_or_root(at, checked), count("maxProperties").unwrap_or(0)));
    }
    for name in s.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        if !fields.contains_key(name) {
            return Err(format!("{at}/{name}: is required"));
        }
    }
    let props = s.get("properties").and_then(Value::as_object);
    for (name, value) in fields {
        match props.and_then(|p| p.get(name)) {
            Some(ps) => validate_at(ps, value, &format!("{at}/{name}"), checked)?,
            None => {
                if let Some(extra) = s.get("additionalProperties") {
                    let child = match checked {
                        Checked::Input => format!("{at}/{name}"),
                        Checked::Answer => format!("{at}/<key>"),
                    };
                    validate_at(extra, value, &child, checked).map_err(|e| if extra == &Value::Bool(false) { format!("{child}: is not an allowed property") } else { e })?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn todo() -> Value {
        json!({
            "type": "object",
            "required": ["text"],
            "additionalProperties": false,
            "properties": {
                "text": { "type": "string", "minLength": 1, "maxLength": 5, "description": "the todo" },
                "tags": { "type": "array", "items": { "enum": ["a", "b"] }, "maxItems": 2, "uniqueItems": true },
                "priority": { "type": "integer", "minimum": 1, "maximum": 3 },
                "done": { "type": ["boolean", "null"] }
            }
        })
    }

    #[test]
    fn the_subset() {
        check(&todo()).unwrap();
        check(&json!(true)).unwrap();
        for bad in [
            json!({ "pattern": "^a" }),
            json!({ "oneOf": [] }),
            json!({ "$ref": "#/x" }),
            json!({ "type": "text" }),
            json!({ "properties": { "x": { "format": "email" } } }),
            json!({ "maxLength": -1 }),
            json!({ "required": [1] }),
            json!("string"),
        ] {
            assert!(check(&bad).is_err(), "{bad}");
        }
        let mut deep = json!({});
        for _ in 0..20 {
            deep = json!({ "items": deep });
        }
        assert!(check(&deep).is_err());
    }

    #[test]
    fn validation() {
        let s = todo();
        validate(&s, &json!({ "text": "milk", "tags": ["a"], "priority": 2, "done": null }), Checked::Input).unwrap();
        validate(&s, &json!({ "text": "milk", "priority": 2.0 }), Checked::Input).unwrap();
        let err = |v: Value| validate(&s, &v, Checked::Input).unwrap_err();
        assert_eq!(err(json!({})), "/text: is required");
        assert_eq!(err(json!({ "text": "" })), "/text: must be at least 1 character");
        assert_eq!(err(json!({ "text": "toolong" })), "/text: must be at most 5 characters");
        assert_eq!(err(json!({ "text": "x", "extra": 1 })), "/extra: is not an allowed property");
        assert_eq!(err(json!({ "text": "x", "tags": ["c"] })), r#"/tags/0: must be one of ["a","b"]"#);
        assert_eq!(err(json!({ "text": "x", "tags": ["a", "a"] })), "/tags: item 1 repeats an earlier item");
        assert_eq!(err(json!({ "text": "x", "priority": 1.5 })), "/priority: must be integer, not number");
        assert_eq!(err(json!({ "text": "x", "priority": 9 })), "/priority: must be at most 3");
        assert_eq!(err(json!("x")), "the input: must be object, not string");
        assert_eq!(err(json!({ "text": 3 })), "/text: must be string, not integer");
    }

    /// The quadratic check `uniqueItems` used to run: the meaning kept.
    fn first_repeat_reference(items: &[Value]) -> Option<usize> {
        (0..items.len()).find(|&i| items[..i].contains(&items[i]))
    }

    #[test]
    fn unique_items_keeps_value_equality() {
        let cases = [
            json!([1, 2, 3]),
            json!([1, 2, 1]),
            json!([1, 1.0]),
            json!([0.0, -0.0]),
            json!([2.5, 2.5]),
            json!(["a", "b", "a"]),
            json!([{ "a": 1, "b": [1, 2] }, { "b": [1, 2], "a": 1 }]),
            json!([{ "a": 1 }, { "a": 2 }, [1], [1]]),
            json!([null, false, 0, "", [], {}]),
            json!([null, false, 0, "", [], {}, {}]),
            json!(["1", 1]),
            json!([[0.0], [-0.0]]),
        ];
        for c in &cases {
            let items = c.as_array().expect("an array");
            assert_eq!(first_repeat(items), first_repeat_reference(items), "{c}");
        }
        assert_eq!(first_repeat(&[json!(1), json!(2), json!(1)]), Some(2));
    }

    #[test]
    fn unique_items_is_linear_at_the_input_limit() {
        // About 43,000 small distinct items fill 256 KiB; the quadratic
        // check made about 10^9 comparisons for one call.
        let items: Vec<Value> = (0..43_000).map(|i| json!(i)).collect();
        let input = Value::Array(items);
        assert!(input.to_string().len() <= fragment_proto::limits::INPUT_MAX_BYTES);
        let schema = json!({ "type": "array", "uniqueItems": true });
        let t0 = std::time::Instant::now();
        validate(&schema, &input, Checked::Input).unwrap();
        let mut repeated = input.as_array().cloned().unwrap_or_default();
        repeated.push(json!(42_999));
        assert_eq!(validate(&schema, &Value::Array(repeated), Checked::Input).unwrap_err(), "the input: item 43000 repeats an earlier item");
        assert!(t0.elapsed() < std::time::Duration::from_secs(2), "{:?}", t0.elapsed());
    }

    /// Goal: one validator checks an operation's input and its answer, and
    /// names each as what it is where the fault is the value itself.
    #[test]
    fn the_root_is_named_as_what_it_is() {
        let s = json!({ "type": "object", "required": ["todos"], "properties": { "todos": { "type": "array" } } });
        assert_eq!(validate(&s, &json!([]), Checked::Answer).unwrap_err(), "the answer: must be object, not array");
        assert_eq!(validate(&s, &json!({}), Checked::Answer).unwrap_err(), "/todos: is required");
        assert_eq!(validate(&s, &json!({ "todos": 3 }), Checked::Answer).unwrap_err().split(':').next(), Some("/todos"));
        assert!(validate(&s, &json!("x"), Checked::Input).unwrap_err().starts_with("the input: "));
        validate(&s, &json!({ "todos": [], "more": 1 }), Checked::Answer).unwrap();
    }

    #[test]
    fn an_answers_undeclared_keys_are_never_named() {
        // A map keyed by its data: the keys are the answer's, not the
        // schema's, and the refusal is kept where every viewer reads it.
        let row = json!({ "type": "object", "properties": { "n": { "type": "integer" } }, "additionalProperties": false });
        let s = json!({ "type": "object", "properties": { "by": { "type": "object", "additionalProperties": row } }, "additionalProperties": false });
        let wrong = json!({ "by": { "someone@example.test": { "n": "three" } } });
        assert_eq!(validate(&s, &wrong, Checked::Answer).unwrap_err(), "/by/<key>/n: must be integer, not string");
        let extra = json!({ "by": { "someone@example.test": { "n": 3, "private-note": 1 } } });
        assert_eq!(validate(&s, &extra, Checked::Answer).unwrap_err(), "/by/<key>/<key>: is not an allowed property");
        assert_eq!(validate(&s, &json!({ "private-note": 1 }), Checked::Answer).unwrap_err(), "/<key>: is not an allowed property");
        // An input's refusal goes back only to the caller who sent it, and
        // names its keys as it always has.
        assert_eq!(validate(&s, &wrong, Checked::Input).unwrap_err(), "/by/someone@example.test/n: must be integer, not string");
        assert_eq!(validate(&s, &extra, Checked::Input).unwrap_err(), "/by/someone@example.test/private-note: is not an allowed property");
    }

    #[test]
    fn an_answer_too_deep_to_read_is_refused_as_not_matching() {
        let nested = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
        // The boundary is serde_json's own recursion limit.
        check_answer(&json!({ "type": "array" }), &nested(127)).unwrap();
        let err = check_answer(&json!({ "type": "array" }), &nested(128)).unwrap_err();
        assert!(err.starts_with("the answer: could not be read to check it (recursion limit exceeded"), "{err}");
        // No schema lets an unreadable answer through, not even `true`.
        assert!(check_answer(&json!(true), &nested(128)).is_err());
        assert_eq!(check_answer(&json!({ "type": "object" }), "[]").unwrap_err(), "the answer: must be object, not array");
    }
}
