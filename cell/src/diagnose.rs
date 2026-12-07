//! The one writer of a log line that names a computer, an agent, a person
//! or what they reached (FIN-1108; Paul, 2026-12-05: "keeping track of who
//! did something when, even if there's no 'what' to it, feels like a
//! potential problem longterm"). A line's counted part (a kind, numbers,
//! codes: no ids) is written always; its named part only while its
//! computer's owner lets Finite diagnose it (`DiagnoseUntil` on their
//! Computer: `PUT /api/computers/{id}/diagnose`, for
//! `fragment_core::computer::DIAGNOSE_MS`, ending by itself). A line with
//! nothing counted is written only then. Never prompts, replies or keys:
//! a caller's named part holds ids, paths, statuses and times alone.
//! `xtask`'s guard (guards.rs, `only_diagnose_names_who`) holds every other
//! log line in the cell to naming no one.

use serde_json::{Map, Value};
use worker::console_log;

/// Whether its owner lets Finite diagnose it at `now`: `until` (ms) is
/// theirs to set, and passes by itself.
pub fn on(until: Option<i64>, now: i64) -> bool {
    until.is_some_and(|u| now < u)
}

/// The line `line` writes: `counted`, with `named`'s fields while `on`;
/// none when there is nothing to write.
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

/// Writes `counted`, and `named` while its owner lets Finite diagnose it
/// (`until`, at `now`): the only log line in the cell that may name anyone.
pub fn line(until: Option<i64>, now: i64, counted: Value, named: Value) {
    if let Some(text) = text(on(until, now), counted, named) {
        console_log!("{text}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
    }
}
