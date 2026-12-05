//! The one writer of a log line that names a computer, an agent, a person
//! or what they reached (FIN-1108; Paul, 2026-12-05: "keeping track of who
//! did something when, even if there's no 'what' to it, feels like a
//! potential problem longterm"). A line's counted part (a kind, numbers,
//! codes: no ids) is written always; its named part only while its
//! computer's owner lets Finite diagnose it (`DiagnoseUntil` on their
//! Computer: `PUT /api/computers/{id}/diagnose`, for
//! `fragment_core::computer::DIAGNOSE_MS`, ending by itself). A line with
//! nothing counted is written only then (`fragment_core::diagnose`, where
//! its rules are tested). Never prompts, replies or keys:
//! a caller's named part holds ids, paths, statuses and times alone.
//! `xtask`'s guard (guards.rs, `only_diagnose_names_who`) holds every other
//! log line in the cell to naming no one.

use serde_json::Value;
use worker::console_log;

use fragment_core::diagnose::on;

/// Writes `counted`, and `named` while its owner lets Finite diagnose it
/// (`until`, at `now`; `fragment_core::diagnose::text`): the only log line
/// in the cell that may name anyone.
pub fn line(until: Option<i64>, now: i64, counted: Value, named: Value) {
    if let Some(text) = fragment_core::diagnose::text(on(until, now), counted, named) {
        console_log!("{text}");
    }
}

/// `line` for a counted part already written as an object's text
/// (`fragment_core::diagnose::joined`). The Computer's alone.
#[cfg(feature = "computer")]
pub fn line_joined(until: Option<i64>, now: i64, counted: &str, named: Value) {
    let text = fragment_core::diagnose::joined(on(until, now), counted, named);
    console_log!("{text}");
}
