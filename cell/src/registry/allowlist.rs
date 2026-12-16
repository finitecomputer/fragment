//! Operator-managed sign-in email allowlist (`/api/admin/allowlist`), enforced
//! in the Registry during WorkOS code exchange (`object/signin.rs`).

use fragment_proto::org::{AllowlistEntry, AllowlistRemoved, AllowlistView};
use serde::{Deserialize, Serialize};

use super::calls::Call;

/// `POST /allowlist/list`: read whether sign-in is restricted, the read-only
/// emails from `FRAGMENT_ALLOWED_EMAILS`, and operator-added guest emails.
#[derive(Serialize, Deserialize)]
pub(crate) struct AllowlistListCall {}

impl Call for AllowlistListCall {
    const PATH: &'static str = "/allowlist/list";
    type Answer = AllowlistView;
}

/// `POST /allowlist/add`: add (or update the note on) a guest email.
#[derive(Serialize, Deserialize)]
pub(crate) struct AllowlistAddCall {
    pub by: String,
    pub email: String,
    #[serde(default)]
    pub note: Option<String>,
}

impl Call for AllowlistAddCall {
    const PATH: &'static str = "/allowlist/add";
    type Answer = AllowlistEntry;
}

/// `POST /allowlist/remove`: remove an operator-added guest email and revoke
/// active sessions for that email when it is not on the deploy-config list.
#[derive(Serialize, Deserialize)]
pub(crate) struct AllowlistRemoveCall {
    pub by: String,
    pub email: String,
}

impl Call for AllowlistRemoveCall {
    const PATH: &'static str = "/allowlist/remove";
    type Answer = AllowlistRemoved;
}
