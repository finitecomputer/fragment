//! `fragment.json`, as its author writes it: the one shape the platform
//! reads it by (`fragment_core::manifest::parse` reads these types, then
//! holds what a type can't say: bounds, names, what refers to what), so
//! the wire publishes the shape a deploy is held to. A key left out, or
//! `null`, is absent. A declaration's unknown key is refused; the file's
//! own and `meta`'s are not (an older release's keys refuse nothing).
//! `GET /api/f/{name}/manifest/live` answers in it too: what live runs
//! now, every default filled in.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{IdentityKind, OpKind, Role};

/// A fragment's `fragment.json`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FragmentJson {
    /// Its operations by name (`^[a-z][a-z0-9_]{0,63}$`, at most
    /// `limits::OPERATIONS_MAX`), each a method of its `app.mjs`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub operations: Option<BTreeMap<String, DeclaredOperation>>,
    /// Its own channels by name (`^[a-z][a-z0-9_-]{0,63}$`, not `events`,
    /// `ops` or `inbox`, at most `limits::CHANNELS_MAX`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub channels: Option<BTreeMap<String, DeclaredChannel>>,
    /// Its page's face, before its own (a default its face takes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub meta: Option<DeclaredMeta>,
    /// What starts its runs (at most `limits::TRIGGERS_MAX`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub triggers: Option<Vec<DeclaredTrigger>>,
    /// What it is: `app` (left out), `chat`, `agent`, `brain`, `skills` or
    /// `sessions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub kind: Option<String>,
    /// The blessed template whose code it runs (`^[a-z][a-z0-9-]{0,31}$`):
    /// the platform's release serves it, and this file names only its face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub template: Option<String>,
    /// How its inbox knows a delivery, by one of its secrets, and what it
    /// says back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub inbox: Option<DeclaredInbox>,
    /// Its page as the platform's files view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub files: Option<DeclaredFiles>,
    /// Its site's paths kept for good (at most `limits::IMMUTABLE_MAX`):
    /// patterns under `site/` as a file trigger's are, each naming its
    /// first folder or file (`assets/**`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub immutable: Option<Vec<String>>,
}

/// An operation, as `fragment.json` declares it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DeclaredOperation {
    /// What it is: a query reads, a mutation writes, a job runs long.
    pub kind: OpKind,
    /// The weakest role that may call it. Left out: `viewer` for a query,
    /// `editor` for a mutation or a job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub role: Option<Role>,
    /// Its input's JSON Schema, an object in the subset the platform
    /// checks every call by; also its tool's `inputSchema`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub input: Option<Value>,
    /// What it answers, a JSON Schema object in the subset `input` takes (a
    /// query's or a mutation's alone): an answer it does not admit is
    /// refused (`app_failed`, reason `output_mismatch`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub output: Option<Value>,
    /// A mutation's alone: its calls keep no ledger row (no replay, no
    /// effects).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub ephemeral: Option<bool>,
    /// What it does, in plain text (1 to `limits::OP_DESCRIPTION_MAX_CHARS`
    /// characters, no control characters but line breaks and tabs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub description: Option<String>,
}

/// One of its own channels, as `fragment.json` declares it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DeclaredChannel {
    /// The weakest role that may read it. Left out: `viewer`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub read: Option<Role>,
    /// The weakest role that may post to it, never looser than `read`.
    /// Left out: it takes no posts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub post: Option<Role>,
    /// Only a signed-in poster's post is taken (with `post`).
    #[serde(default, rename = "signedIn", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub signed_in: Option<bool>,
    /// Which kind of member posts (with `post`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub from: Option<IdentityKind>,
    /// Which of its records its members' lists show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub listed: Option<DeclaredListed>,
    /// The kinds of record it keeps each poster's newest of (1 to
    /// `limits::NEWEST_KINDS_MAX`, each named once).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub newest: Option<Vec<String>>,
}

/// A channel's `listed`: the kinds of record its members' lists show (1 to
/// `limits::LISTED_KINDS_MAX`), and the fields of each they carry (at most
/// `limits::LISTED_FIELDS_MAX`, never `kind`), each named once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DeclaredListed {
    /// The kinds of record (a body's `kind`) its lists show.
    pub kinds: Vec<String>,
    /// The fields of each such record the lists carry. Left out: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub fields: Option<Vec<String>>,
}

/// One of `triggers`: exactly one of `cron`, `channel`, `files`,
/// `installed` and `woke`, and the operation it starts (`run`, a mutation
/// or a job an editor may run: a triggered run acts as the fragment).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DeclaredTrigger {
    /// A schedule, as cron's five fields write it (UTC).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub cron: Option<String>,
    /// Each record appended to `inbox` or a channel it declares.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub channel: Option<String>,
    /// Each change to a file at main matching this relative pattern
    /// (`*`, `**`, `?`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub files: Option<String>,
    /// `true`: each install of new code (a deploy that moves `live`, or a
    /// blessed template's changed release installed again).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub installed: Option<bool>,
    /// `true`: its object waking for someone, the first request of its
    /// activation a person or an agent made (at most once an activation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub woke: Option<bool>,
    /// The operation it starts, by name.
    pub run: String,
    /// A channel trigger's: only records a member of this kind posted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub from: Option<IdentityKind>,
    /// A channel trigger's: only records of these kinds (a body's `kind`;
    /// 1 to `limits::TRIGGER_KINDS_MAX`, each named once).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub kinds: Option<Vec<String>>,
}

/// `meta`: a page's face before its own. Its other keys refuse nothing.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DeclaredMeta {
    /// The title its face starts with, if a string of at most
    /// `limits::TITLE_MAX_CHARS` characters; any other value names none,
    /// and refuses nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub title: Option<Value>,
    /// At most 400 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub description: Option<String>,
    /// Its Open Graph image's address, at most 500 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub image: Option<String>,
}

/// `inbox`: `{header, secret}` (a header holds one of its secrets) or
/// `{hmac}` (a signature over its body by one), and `answer`, a query of
/// its own an editor may ask, whose result is each delivery's answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DeclaredInbox {
    /// A lower-case header name, not the platform's (`x-fragment-…`) or a
    /// browser's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub header: Option<String>,
    /// The name of one of its secrets (`^[A-Z][A-Z0-9_]*$`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub secret: Option<String>,
    /// A signature over each delivery's body, instead of `header` and
    /// `secret`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub hmac: Option<DeclaredHmac>,
    /// A query of its own whose result is each delivery's answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub answer: Option<String>,
}

/// `inbox.hmac`: the delivery's `header` holds `prefix` then the HMAC-SHA256
/// (hex) by the secret `secret` of what `signed` names (`<text>{body}`, or
/// with `fresh` `<text>{<fresh>}<text>{body}`), and with `fresh`, that
/// header's time is within `within_s` seconds (1 to 3600) of now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DeclaredHmac {
    /// The name of the secret it is signed by (`^[A-Z][A-Z0-9_]*$`).
    pub secret: String,
    /// The lower-case header that holds the signature.
    pub header: String,
    /// What comes before the signature in `header` (`sha256=`). Left out:
    /// nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub prefix: Option<String>,
    /// What is signed: text, `{body}`, and with `fresh` `{<fresh>}`.
    pub signed: String,
    /// The header that holds the delivery's time, in unix seconds (with
    /// `within_s`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub fresh: Option<String>,
    /// How far from now `fresh`'s time may be, in seconds (with `fresh`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub within_s: Option<u64>,
}

/// `files`: its page (`/`) as the platform's files view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DeclaredFiles {
    /// Its page is the files view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub page: Option<bool>,
    /// The file it opens first: a content path, not `fragment.json`,
    /// `app.mjs`, `applib/` or `site/`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub home: Option<String>,
    /// A query of its own the view asks for a status line (its answer's
    /// `line` and `busy`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub status: Option<String>,
    /// It opens on its graph of links when no file is named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub graph: Option<bool>,
}

/// `GET /api/f/{name}/manifest/live`: what live runs now, kept by its
/// install, every default filled in (a blessed template's the release's,
/// with its own face). After a refused deploy it is the last good code's,
/// but for `immutable`: those paths described that commit's tree, and live's
/// is the refused one's now; a first deploy refused answers an empty
/// manifest beside its `error`. A live commit with no `app.mjs` runs no
/// operations or triggers, so it names none, while its `files.status` and
/// `inbox.answer` still name the queries they would ask. 404 before the
/// first deploy. It describes what runs, so it is no file to deploy: each
/// default said, it may be longer than `limits::MANIFEST_MAX_BYTES`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LiveManifest {
    /// The live commit its code was installed from (status's `code.sha`;
    /// empty before a blessed fragment's first commit); none without app
    /// code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub sha: Option<String>,
    /// Why the latest live commit was not installed, if it was not
    /// (status's `code.error`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub error: Option<String>,
    pub manifest: FragmentJson,
}
