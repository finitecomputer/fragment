//! A computer's log line (FIN-1108; Paul, 2026-12-07: "we need to still be
//! able to fix people's bots. the key is to not have really precise logs
//! about what they're doing with their bots"). Its health (it woke, a wake
//! was refused, a start failed, the model was unreachable, a save failed,
//! its owner was told), named by its id, with codes and numbers, is written
//! always. What it did (a file's path, a host and path it reached, a
//! credential's name, a door message's id, an error's words) is written
//! only while its owner lets Finite diagnose it: `DiagnoseUntil` on their
//! Computer, set by `PUT /api/computers/{id}/diagnose` for
//! `computer::DIAGNOSE_MS`, ending by itself. Never prompts, replies or
//! keys, even then.

use serde_json::{Map, Value};

/// Whether its owner lets Finite diagnose it at `now`: `until` (ms) is
/// theirs to set, and passes by itself.
pub fn on(until: Option<i64>, now: i64) -> bool {
    until.is_some_and(|u| now < u)
}

/// The line written: `health`, with `diagnosed`'s fields while `on`; none
/// when there is nothing to write.
pub fn text(on: bool, health: Value, diagnosed: Value) -> Option<String> {
    let mut out = match health {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if on {
        if let Value::Object(m) = diagnosed {
            out.extend(m);
        }
    }
    (!out.is_empty()).then(|| Value::Object(out).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_it_did_only_while_its_owner_lets_finite_diagnose() {
        assert!(on(Some(10), 9) && !on(Some(10), 10) && !on(None, 0), "until is theirs, and passes by itself");
        let (health, did) = (json!({ "egress": "api", "computer": "computer:aa", "status": 502 }), json!({ "path": "/x", "message": "words" }));
        assert_eq!(
            text(false, health.clone(), did.clone()).as_deref(),
            Some(r#"{"egress":"api","computer":"computer:aa","status":502}"#),
            "its health, by its id, always"
        );
        let both: Value = serde_json::from_str(&text(true, health, did).unwrap()).unwrap();
        assert_eq!(both, json!({ "egress": "api", "computer": "computer:aa", "status": 502, "path": "/x", "message": "words" }));
        // a line with no health in it is written only while on
        assert_eq!(text(false, Value::Null, json!({ "path": "/x" })), None);
        assert!(text(true, Value::Null, json!({ "path": "/x" })).is_some());
    }
}
