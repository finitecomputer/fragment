//! The `Registry` cell: fragment's BANKS (docs/cloudflare-v1.md, decisions
//! 45 to 50). One cell for the fleet holds every identity (a person or an
//! agent, named by the npub of the key it was made with), the public keys
//! each has held, and the sign-in subjects that name a person, with their
//! verified emails. It never holds a grant: fragments keep their members.
//! The only private key it holds is each person's own, which it makes at
//! their first sign-in and keeps sealed for them (`person_keys`); every
//! other key stays with whoever signs.
//!
//! It is asked live about every signed request whose answer depends on who
//! is asking (`/resolve`, `/session`: the router on the control API, a
//! fragment on its site), and a request it cannot answer for is refused
//! (R15, rule 7). One cell keeps each key change in one transaction (an agent is
//! never left keyless, a revoked key never comes back) and costs one hop
//! per request that asks it (two to set a picture, whose bytes are stored
//! between).
//!
//! Its inner routes (only the router and fragments reach them) are the
//! types in `calls.rs`: each one's path, body, and answer, and dev fleets'
//! `/test` hooks (`calls::TestHook`). `identity` left out of a call is the
//! asker's own (a path's `me`). Rows are read into structs: a NOT NULL
//! column is never defaulted, and a row naming an identity that is not
//! there is a host fault, not a 404.
//!
//! People come from sign-in, and browsers hold sessions: `signin.rs`.
//! An operator's wipe of a person is recorded here, locks them while it
//! runs, and ends with their rows: `wipe.rs`.


use fragment_proto::{limits, ErrorCode};
use serde::Deserialize;
use serde_json::Value;

use crate::error::CellError;

/// The identities one `/profiles` answers.
pub(crate) const PROFILES_MAX: usize = 64;

pub(crate) mod admin;
pub(crate) mod allowlist;
pub(crate) mod announcements;
pub(crate) mod asks;
pub(crate) mod billing;
pub(crate) mod calls;
pub(crate) mod content;
pub(crate) mod invites;
pub(crate) mod moves;
pub(crate) mod offers;
pub(crate) mod orgs;
pub(crate) mod places;
pub(crate) mod seats;
pub(crate) mod trials;
mod signin;
pub(crate) mod wipe;
#[cfg(feature = "registry")]
mod object;
#[cfg(feature = "registry")]
pub use object::RegistryCell;
pub use signin::SESSION_TTL_MS;

/// The fleet's one registry cell.
pub const NAME: &str = "registry";
