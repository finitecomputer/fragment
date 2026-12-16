//! The fragment cell's pure logic. Everything here is deterministic given
//! its inputs (randomness and the clock come from the caller), so the cell
//! runs it as wasm and the host tests it.
//!
//! It decodes JSON text as `serde_json::from_slice(text.as_bytes())`, not
//! `from_str`: the same answer, through the bytes decoder each type has in
//! the cell's Wasm, not a second, `&str` copy of it (cell/clippy.toml).
//! Nor does it read a type again from a `serde_json::Value`
//! (crates/core/clippy.toml), but in its tests.

#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod across;
pub mod alarm;
pub mod address;
pub mod agent_mail;
pub mod backoff;
pub mod blob;
pub mod body;
pub mod call_grants;
pub mod card;
pub mod cli_code;
pub mod catalog;
pub mod codestorage;
pub mod computer;
pub mod connectors;
pub mod cron;
pub mod decide;
pub mod diagnose;
pub mod door;
pub mod effects;
pub mod email_chute;
pub mod embed;
pub mod ended;
pub mod egress;
pub mod export;
pub mod face;
pub mod searchable;
pub mod search_index;
pub mod facet;
pub mod form;
pub mod answer_headers;
pub mod frames;
pub mod gather;
pub mod grants;
pub mod heard;
pub mod host;
pub mod held_connections;
pub mod glance;
pub mod glob;
pub mod governance;
pub mod icon;
pub mod inbound_email;
pub mod inbox;
pub mod ledger;
pub mod levers;
pub mod listed;
pub mod live;
pub mod mail;
pub mod mandate;
pub mod manifest;
pub mod mcp;
pub mod migrate;
pub mod migrations;
pub mod media;
pub mod mime;
pub mod models;
pub mod multipart;
pub mod names;
pub mod notice;
pub mod npub;
pub mod oauth;
pub mod own_signin;
pub mod connection_accounts;
pub mod connection_signin;
pub mod org;
pub mod permit;
pub mod phone;
pub mod places;
pub mod price;
pub mod private_home;
pub mod public_error;
pub mod ratelimit;
pub mod retention;
pub mod run_retention;
pub mod registry;
pub mod relay;
pub mod release;
pub mod roundtrip;
pub mod schedule;
pub mod schema;
pub mod search;
pub mod seal;
pub mod seat_log;
pub mod seed;
pub mod secrets;
pub mod session;
pub mod session_search;
pub mod secrets_store;
pub mod webpush;
pub mod site;
pub mod site_signin;
pub mod steps;
pub mod stripe;
pub mod subscription;
pub mod wipe;
pub mod wipe_connections;
pub mod swap;
pub mod tools;
pub mod transcribe;
pub mod tree;
pub mod vault;
