//! What a log line that may name someone says (FIN-1108): its counted part
//! (a kind, numbers, codes: no ids) always; its named part only while its
//! computer's owner lets Finite diagnose it (`DiagnoseUntil` on their
//! Computer, for `computer::DIAGNOSE_MS`, ending by itself). Pure: the
//! cell's `crate::diagnose` writes it, the one writer of such a line.

use serde_json::{Map, Value};

/// Whether its owner lets Finite diagnose it at `now`: `until` (ms) is
/// theirs to set, and passes by itself.
pub fn on(until: Option<i64>, now: i64) -> bool {
    until.is_some_and(|u| now < u)
}

/// The line: `counted`, with `named`'s fields while `on`; none when there
/// is nothing to write.
pub fn text(on: bool, counted: Value, named: Value) -> Option<String> {
    let mut out = match counted {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if on {
        if let Value::Object(m) = named {
            out.extend(m);
        }
    }
    (!out.is_empty()).then(|| Value::Object(out).to_string())
}

/// `text` for a counted part already written as a JSON object's text (a
/// start's or a sleep's line, `computer::start_line`): `named`'s fields
/// joined after its own while `on`.
pub fn joined(on: bool, counted: &str, named: Value) -> String {
    match named {
        Value::Object(m) if on && !m.is_empty() && counted.len() > 2 && counted.ends_with('}') => {
            let named = Value::Object(m).to_string();
            format!("{},{}", &counted[..counted.len() - 1], &named[1..])
        }
        _ => counted.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Goal: a line names someone only while its owner lets Finite diagnose
    /// it, its counted part always. Valid (on, off, its end passed),
    /// invalid (nothing counted), each shape of line.
    #[test]
    fn names_only_while_its_owner_lets_finite_diagnose() {
        assert!(on(Some(10), 9) && !on(Some(10), 10) && !on(None, 0), "until is theirs, and passes by itself");
        let (counted, named) = (json!({ "egress": "api", "status": 502 }), json!({ "computer": "computer:aa", "path": "/x" }));
        assert_eq!(text(false, counted.clone(), named.clone()).as_deref(), Some(r#"{"egress":"api","status":502}"#));
        let both: Value = serde_json::from_str(&text(true, counted, named).unwrap()).unwrap();
        assert_eq!(both, json!({ "egress": "api", "status": 502, "computer": "computer:aa", "path": "/x" }));
        // a line of nothing counted is written only while on
        assert_eq!(text(false, Value::Null, json!({ "computer": "computer:aa" })), None);
        assert!(text(true, Value::Null, json!({ "computer": "computer:aa" })).is_some());
        // a line written already: named joined while on, and valid JSON
        let start = r#"{"start":{"generation":7}}"#;
        assert_eq!(joined(false, start, json!({ "computer": "computer:aa" })), start);
        let both: Value = serde_json::from_str(&joined(true, start, json!({ "computer": "computer:aa" }))).unwrap();
        assert_eq!(both, json!({ "start": { "generation": 7 }, "computer": "computer:aa" }));
        assert_eq!(joined(true, "{}", json!({ "computer": "computer:aa" })), "{}", "nothing to join to");
    }
}
