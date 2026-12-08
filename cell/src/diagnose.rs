//! A computer's log line: its health always, what it did only while its
//! owner lets Finite diagnose it (`fragment_core::diagnose`, FIN-1108).

use fragment_core::diagnose::{on, text};
use serde_json::Value;
use worker::{console_error, console_log};

/// Writes `health` (named by its computer's id, codes and numbers), and
/// `diagnosed` (an error's words, a path, a host, a job's words) while its
/// owner lets Finite diagnose it (`until`, at `now`).
pub fn line(until: Option<i64>, now: i64, health: Value, diagnosed: Value) {
    if let Some(text) = text(on(until, now), health, diagnosed) {
        console_log!("{text}");
    }
}

/// `line`, of a failure: written as an error.
pub fn failed(until: Option<i64>, now: i64, health: Value, diagnosed: Value) {
    if let Some(text) = text(on(until, now), health, diagnosed) {
        console_error!("{text}");
    }
}
