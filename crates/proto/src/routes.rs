//! The wire's routes, each once: what a client calls, what it sends and
//! what it is answered (docs/wire, which `cargo xtask wire` writes from
//! this table and the types it names). The host's alone (feature
//! `schema`): the cell's own routing is its `match`es, and the e2e holds
//! the two to each other.
//!
//! A route's `operation` is `group.method`: its stable name in the
//! OpenAPI document (`operationId`) and the reference. Renaming one is
//! a change every generated client sees, so it is never renamed.
//! docs/api.md keeps what each route means, who may call it and its
//! limits; the shapes are the types here.

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::live::{LiveIn, LiveOut};
use crate::manifest::LiveManifest;
use crate::migrations::{HandedOff, Handoff, Mailbox, MoveAt, OfferYes, Offers, Report, Reported, Roster, RosterTaken, StageComplete, StageCompleted, StageCopied, StageDone, StageOpened, StagePart, StageParts};
use crate::notice::{DismissNotice, MarkNoticesRead, NoticeList};
use crate::owner::{AppOwner, MoveAnswered, MoveTo, MovesWaiting, OrgApps};
use crate::vault::{AnswerAsk, AskSecret, LendSecret, OrgSecretList, PutSecret, Secret, SecretAsk, SecretList, SecretRemoved};
use crate::{
    AddSchedule, Archived, CallGrant, CallGrantList, CallGrantRemoved, ChannelList, ChannelNewest, ChannelPage, CliCode, CreateFragment, Created, Docked, ErrorCode, FileList, FireSchedule, FragmentList, FragmentStatus, IdentityView, Lend, MemberList, Microphone,
    Pinned, PostRecord, Posted, PostsHeld, PostsHeldAsk, PutCallGrant, PutDraft, ScheduleAdded, ScheduleFired, ScheduleList, ScheduleRemoved, SearchAnswer, Seen, SetArchived,
    SetDock, SetMicrophone, SetPinned, OpCall, OpResult, PairPlace, PlaceKey, PlacePaired, PlaceSign, PlaceSigned, WatchTicket,
};
use ErrorCode::{
    AlreadyExists, AppFailed, BudgetUsedUp, Conflict, ConflictingBody, Forbidden, InvalidRequest, NoCode, NodeFull, NotFound, RateLimited, RegistryUnavailable, StorageFull, TooLarge, Unauthenticated,
    UnknownOperation, UpstreamFailed,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Delete,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Delete => "DELETE",
        }
    }
}

/// A credential a route takes, as the OpenAPI document's security
/// schemes name them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Auth {
    /// A NIP-98 signature (`Authorization: Nostr <event>`): the CLI, the
    /// iOS app, an agent's computer.
    Nip98,
    /// The shell's session cookie, from the platform's own page
    /// (docs/api.md, Sign-in).
    Session,
    /// A fragment's own page's session cookie (its origin's sign-in).
    Site,
    /// The session cookie of a fragment's page framed by another page
    /// (docs/api.md, Frame sessions).
    Frame,
    /// Its share link's token (`?view=`).
    Link,
    /// A one-use ticket a person's place's key asked for (`?ticket=`,
    /// docs/api.md, Places), from that place's page alone.
    Ticket,
    /// None: whoever the fragment's visibility lets in (an anonymous
    /// visitor of a public fragment).
    Anyone,
}

/// A type's schema, as the generator of its direction makes it: a
/// request's as the cell reads it, an answer's as the cell writes it.
pub type Shape = fn(&mut SchemaGenerator) -> Schema;

/// `T`'s schema (a reference to its component, or a scalar's own).
pub fn shape<T: JsonSchema>(g: &mut SchemaGenerator) -> Schema {
    g.subschema_for::<T>()
}

/// A type a route takes or answers: its schema, and its round trip
/// through serde (read, then written again), to which `cargo xtask wire`
/// holds each default the schema states: what serde reads of a field left
/// out.
#[derive(Clone, Copy)]
pub struct Ty {
    pub schema: Shape,
    pub round_trip: RoundTrip,
}

/// What serde reads of a JSON value, as it writes it again and as its
/// `Debug` shows it (a value `skip_serializing_if` leaves out of the one
/// is in the other; every wire type's `Debug` is derived), or why it is
/// refused.
pub type RoundTrip = fn(Value) -> Result<(Value, String), String>;

/// `T` as a route's body, answer or frame.
pub const fn ty<T: JsonSchema + Serialize + DeserializeOwned + std::fmt::Debug>() -> Ty {
    Ty { schema: shape::<T>, round_trip: round_trip::<T> }
}

/// `v` read as a `T`, then written again, and its `Debug`.
pub fn round_trip<T: Serialize + DeserializeOwned + std::fmt::Debug>(v: Value) -> Result<(Value, String), String> {
    let t: T = serde_json::from_value(v).map_err(|e| e.to_string())?;
    let shown = format!("{t:?}");
    Ok((serde_json::to_value(t).map_err(|e| e.to_string())?, shown))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamAt {
    Path,
    Query,
}

/// A path or query parameter.
#[derive(Clone, Copy)]
pub struct Param {
    pub name: &'static str,
    pub at: ParamAt,
    pub required: bool,
    pub schema: Shape,
    pub doc: &'static str,
}

/// What a route takes as its body.
#[derive(Clone, Copy)]
pub enum Body {
    /// JSON of this type.
    Json(Ty),
    /// Bytes of this media type, streamed (`x-fragment-takes`): the signed
    /// URL names their SHA-256 (NIP-98's streamed payload).
    Bytes { media: &'static str },
}

/// What a route answers.
#[derive(Clone, Copy)]
pub enum Answer {
    /// 200, JSON of this type.
    Json(Ty),
    /// A WebSocket (101): the frames a client sends on it, if any, and the
    /// frames it receives.
    Socket { sends: Option<Ty>, receives: Ty },
    /// 200, bytes of this media type (`*/*`: any, as the route says);
    /// `ranges`: a request with a `Range` of them is answered 206, that
    /// range alone (`x-fragment-bytes`).
    Bytes { media: &'static str, ranges: bool },
}

#[derive(Clone, Copy)]
pub struct Route {
    /// `group.method`, never renamed (the module's doc).
    pub operation: &'static str,
    pub method: Method,
    /// OpenAPI's template: `{name}` is a fragment's name in full.
    pub path: &'static str,
    /// What it does, in a line.
    pub summary: &'static str,
    pub auth: &'static [Auth],
    pub params: &'static [Param],
    /// Its body, if it takes one.
    pub request: Option<Body>,
    pub answer: Answer,
    /// The refusals it answers with (`ErrorBody`), beside `ANY_ROUTE`'s.
    pub errors: &'static [ErrorCode],
}

/// What any route may answer (docs/api.md, the contract's preamble).
pub const ANY_ROUTE: [ErrorCode; 2] = [ErrorCode::Deploying, ErrorCode::SchemaRefused];

/// Each group's tag: its name and what its routes are about.
pub const TAGS: [(&str, &str); 15] = [
    ("cli", "A new key's sign-in: the code its person types on a page signed in to the platform, which adds the key to them."),
    ("identities", "Who signs: an identity, named by the npub of the key it was made with, and the keys that sign as it."),
    ("fragments", "A signer's list of the fragments they hold a role on, and their own view of each."),
    ("notices", "What the platform tells a person, each in its own words, with what they may do about it."),
    ("search", "A signer's search over their own list."),
    ("members", "Who is in a fragment."),
    ("owners", "Who owns an app, a person or an org, and its move from one to the other: offered by its owner, accepted by the new owner."),
    ("schedules", "A fragment's scheduled records, with optional pre-fire guards and manual triggers."),
    ("ops", "A fragment's operations, as its status declares them: called once per id, a query read alone."),
    ("files", "A fragment's files in git, at main: listed, and each one's bytes."),
    ("channels", "A fragment's channels: its records, read, posted and drafted."),
    ("live", "A fragment's live socket: records as they are appended, presence, drafts and queries."),
    ("migrations", "The move of finite.computer's agents (docs/migrations.md): the mover's roster, mailbox and reports, a person's answers to the offer to bring an old agent over, and a new agent's stage. Removable, with the move."),
    ("vault", "A person's secrets, which their agents use without holding: set and listed by the person alone, a value never answered."),
    ("places", "A person's other places (their private home): its key paired with them, signed by that key."),
];

// Each route's credentials are what its dispatch takes (cell/src/lib.rs):
// every `/api/…` route's `signer` or `signer_for` (a signature, or else
// the shell's session from the platform's own page: `caller`), and a
// fragment's page's routes (`/f/{name}/…`) `site_credential` (a
// signature, its origin's session or frame cookie) beside its share link
// and the anonymous visitor its visibility lets in (`serve`).
const SIGNED: &[Auth] = &[Auth::Nip98, Auth::Session];
// The move's (`/api/migrations/…`): a key's signature alone, the mover's
// (its npub the deployment's `migrations.mover`) or a new agent's; but a
// person's answers to its offer (`/api/migrations/offers/…`), signed.
const SIGNATURE: &[Auth] = &[Auth::Nip98];
// A private home's key for its owner's other place: their shell's session
// alone, never a signature (an agent's, which acts for its owner capped,
// never reads a key that acts as them whole).
const SESSION: &[Auth] = &[Auth::Session];
// The live list's: signed, or a place's ticket.
const WATCHER: &[Auth] = &[Auth::Nip98, Auth::Session, Auth::Ticket];
const VISITOR: &[Auth] = &[Auth::Nip98, Auth::Site, Auth::Frame, Auth::Link, Auth::Anyone];

const MOVE_ID: Param = Param { name: "id", at: ParamAt::Path, required: true, schema: shape::<String>, doc: "The offer id from GET /api/moves." };
const NAME: Param = Param { name: "name", at: ParamAt::Path, required: true, schema: shape::<String>, doc: "The fragment's name, in full." };
const OLD: Param = Param { name: "old", at: ParamAt::Path, required: true, schema: shape::<String>, doc: "The old agent's id (Core's project id)." };
const STAGE: Param = Param { name: "stage", at: ParamAt::Path, required: true, schema: shape::<String>, doc: "The stage's id, `<old>.<phase>.<attempt>`, as its command and its routine name it." };
const PART: Param = Param { name: "n", at: ParamAt::Path, required: true, schema: shape::<u32>, doc: "The part's number, 1 to `PARTS_MAX`." };
const SECRET: Param = Param { name: "secret", at: ParamAt::Path, required: true, schema: shape::<String>, doc: "The secret's name: 1 to 32 of a-z, 0-9 and -." };
const ASK: Param = Param { name: "ask", at: ParamAt::Path, required: true, schema: shape::<String>, doc: "The ask's id: 32 lower-case hex." };
const CHANNEL: Param = Param { name: "channel", at: ParamAt::Path, required: true, schema: shape::<String>, doc: "The channel's name." };
const OP: Param = Param { name: "op", at: ParamAt::Path, required: true, schema: shape::<String>, doc: "The operation's name, as the fragment's status declares it." };
const APP: Param = Param { name: "app", at: ParamAt::Path, required: true, schema: shape::<String>, doc: "The app's fragment name, in full." };
/// The org an admin's write to its Vault means (FIN-1299).
const ORG_MEANT: Param = Param {
    name: "org",
    at: ParamAt::Query,
    required: true,
    schema: shape::<String>,
    doc: "The org the admin means, by its id (`OrgSecretList::id`, as `GET /api/vault/org` gave it with its secrets): one who is in another org now is refused (409) and nothing is written, so a page drawn for one org never writes into the next.",
};

pub const ROUTES: &[Route] = &[
    Route {
        operation: "fragments.list",
        method: Method::Get,
        path: "/api/fragments",
        summary: "The signer's fragments, a row each.",
        auth: SIGNED,
        params: &[Param {
            name: "for",
            at: ParamAt::Query,
            required: false,
            schema: shape::<String>,
            doc: "An agent's: the identity it acts for. The rows are the fragments that identity holds a role on where the agent or its owner is a member, each with the role the agent acts with there, `owned` on that identity's own, and no `listed`.",
        }],
        request: None,
        answer: Answer::Json(ty::<FragmentList>()),
        errors: &[Unauthenticated, Forbidden, RegistryUnavailable],
    },
    Route {
        operation: "fragments.create",
        method: Method::Post,
        path: "/api/fragments",
        summary: "Make a fragment, owned by the signer (an agent's by its owner): named, or named by the platform from a label, and started from a template if one is named.",
        auth: SIGNED,
        params: &[],
        request: Some(Body::Json(ty::<CreateFragment>())),
        answer: Answer::Json(ty::<Created>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, AlreadyExists, TooLarge, BudgetUsedUp, UpstreamFailed, RegistryUnavailable],
    },
    Route {
        operation: "fragments.watch",
        method: Method::Get,
        path: "/api/fragments/watch",
        summary: "A socket that says when the signer's list, or what they are told, changes.",
        auth: WATCHER,
        params: &[Param {
            name: "ticket",
            at: ParamAt::Query,
            required: false,
            schema: shape::<String>,
            doc: "A person's place's: the one-use ticket its key asked for (`fragments.watchTicket`), in place of a signature, from that place's page alone (its `Origin`).",
        }],
        request: None,
        answer: Answer::Socket { sends: None, receives: ty::<ListWatchFrame>() },
        errors: &[Unauthenticated, InvalidRequest, RateLimited],
    },
    Route {
        operation: "fragments.watchTicket",
        method: Method::Post,
        path: "/api/fragments/watch/ticket",
        summary: "A one-use ticket, for a minute, that opens the signer's live list from their place's page: signed by that place's key.",
        auth: SIGNATURE,
        params: &[],
        request: None,
        answer: Answer::Json(ty::<WatchTicket>()),
        errors: &[Unauthenticated, Forbidden, RegistryUnavailable],
    },
    Route {
        operation: "places.pair",
        method: Method::Post,
        path: "/api/places/pair",
        summary: "A place's key joins its person, with the ticket this deployment sent the place's page: signed by that key.",
        auth: SIGNATURE,
        params: &[],
        request: Some(Body::Json(ty::<PairPlace>())),
        answer: Answer::Json(ty::<PlacePaired>()),
        errors: &[Unauthenticated, InvalidRequest, Conflict, RegistryUnavailable],
    },
    Route {
        operation: "places.key",
        method: Method::Get,
        path: "/api/places/key",
        summary: "At a private home, to its owner alone: the platform it is theirs at, and the key it keeps for them there (made the first time), sealed.",
        auth: SESSION,
        params: &[],
        request: None,
        answer: Answer::Json(ty::<PlaceKey>()),
        errors: &[Unauthenticated, Forbidden, NotFound, RegistryUnavailable],
    },
    Route {
        operation: "places.keyPair",
        method: Method::Post,
        path: "/api/places/key",
        summary: "At a private home, to its owner alone: the home redeems the ticket its platform sent its page, signed by its key, and keeps that the key is paired.",
        auth: SESSION,
        params: &[],
        request: Some(Body::Json(ty::<PairPlace>())),
        answer: Answer::Json(ty::<PlaceKey>()),
        errors: &[Unauthenticated, Forbidden, NotFound, InvalidRequest, Conflict, UpstreamFailed, RegistryUnavailable],
    },
    Route {
        operation: "places.sign",
        method: Method::Post,
        path: "/api/places/sign",
        summary: "At a private home, to its owner alone: one call of their shell's to the home's platform, signed by the home's paired key, which never leaves it.",
        auth: SESSION,
        params: &[],
        request: Some(Body::Json(ty::<PlaceSign>())),
        answer: Answer::Json(ty::<PlaceSigned>()),
        errors: &[Unauthenticated, Forbidden, NotFound, InvalidRequest, Conflict, RegistryUnavailable],
    },
    Route {
        operation: "places.keyForget",
        method: Method::Delete,
        path: "/api/places/key",
        summary: "At a private home, to its owner alone: forgets its key for its platform, as one the platform revoked, and answers the next, not yet paired.",
        auth: SESSION,
        params: &[],
        request: None,
        answer: Answer::Json(ty::<PlaceKey>()),
        errors: &[Unauthenticated, Forbidden, NotFound, RegistryUnavailable],
    },
    Route {
        operation: "notices.list",
        method: Method::Get,
        path: "/api/notices",
        summary: "What the signer is told now, the most pressing first: each owner's notices, in the server's words, with their actions.",
        auth: SIGNED,
        params: &[
            Param {
                name: "field",
                at: ParamAt::Query,
                required: false,
                schema: shape::<String>,
                doc: "`1`: the client draws a notice's `field`, and every word of a notice before its actions (the shell's band). Otherwise a Vault ask's card comes with Open (its own page) in place of its field and its Save or Allow.",
            },
        ],
        request: None,
        answer: Answer::Json(ty::<NoticeList>()),
        errors: &[Unauthenticated, Forbidden],
    },
    Route {
        operation: "notices.read",
        method: Method::Post,
        path: "/api/notices/read",
        summary: "Mark one or more notice IDs as read for the signed-in person.",
        auth: SIGNED,
        params: &[],
        request: Some(Body::Json(ty::<MarkNoticesRead>())),
        answer: Answer::Json(ty::<Done>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest],
    },
    Route {
        operation: "notices.dismiss",
        method: Method::Post,
        path: "/api/notices/dismiss",
        summary: "Dismiss a dismissible notice for the signed-in person.",
        auth: SIGNED,
        params: &[],
        request: Some(Body::Json(ty::<DismissNotice>())),
        answer: Answer::Json(ty::<Done>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest],
    },
    Route {
        operation: "fragments.archive",
        method: Method::Put,
        path: "/api/fragments/{name}/archived",
        summary: "Archive or unarchive a fragment in the signer's own list.",
        auth: SIGNED,
        params: &[NAME],
        request: Some(Body::Json(ty::<SetArchived>())),
        answer: Answer::Json(ty::<Archived>()),
        errors: &[Unauthenticated, InvalidRequest, NotFound],
    },
    Route {
        operation: "fragments.dock",
        method: Method::Put,
        path: "/api/fragments/{name}/dock",
        summary: "Put a fragment on the signer's dock, or take it off.",
        auth: SIGNED,
        params: &[NAME],
        request: Some(Body::Json(ty::<SetDock>())),
        answer: Answer::Json(ty::<Docked>()),
        errors: &[Unauthenticated, InvalidRequest, NotFound],
    },
    Route {
        operation: "fragments.pin",
        method: Method::Put,
        path: "/api/fragments/{name}/pinned",
        summary: "Pin or unpin a fragment in the signer's sidebar.",
        auth: SIGNED,
        params: &[NAME],
        request: Some(Body::Json(ty::<SetPinned>())),
        answer: Answer::Json(ty::<Pinned>()),
        errors: &[Unauthenticated, InvalidRequest, NotFound],
    },
    Route {
        operation: "fragments.microphone",
        method: Method::Put,
        path: "/api/fragments/{name}/microphone",
        summary: "Let a fragment's page use the signer's microphone, or take it back (on a release chat: every such chat).",
        auth: SIGNED,
        params: &[NAME],
        request: Some(Body::Json(ty::<SetMicrophone>())),
        answer: Answer::Json(ty::<Microphone>()),
        errors: &[Unauthenticated, InvalidRequest, NotFound],
    },
    Route {
        operation: "fragments.seen",
        method: Method::Put,
        path: "/api/fragments/{name}/seen",
        summary: "The signer has seen a fragment's messages: its row counts none unread.",
        auth: SIGNED,
        params: &[NAME],
        request: None,
        answer: Answer::Json(ty::<Seen>()),
        errors: &[Unauthenticated, InvalidRequest, NotFound],
    },
    Route {
        operation: "search.find",
        method: Method::Get,
        path: "/api/search",
        summary: "Search the signer's own list: titles and names, then messages.",
        auth: SIGNED,
        params: &[Param {
            name: "q",
            at: ParamAt::Query,
            required: true,
            schema: shape::<String>,
            doc: "What to look for, once: words, each in a match as a word or a word's start.",
        }],
        request: None,
        answer: Answer::Json(ty::<SearchAnswer>()),
        errors: &[Unauthenticated, InvalidRequest],
    },
    Route {
        operation: "fragments.status",
        method: Method::Get,
        path: "/api/f/{name}/status",
        summary: "A fragment's status, as the caller's role sees it.",
        auth: SIGNED,
        params: &[NAME],
        request: None,
        answer: Answer::Json(ty::<FragmentStatus>()),
        errors: &[Unauthenticated, Forbidden, NotFound],
    },
    Route {
        operation: "fragments.manifest",
        method: Method::Get,
        path: "/api/f/{name}/manifest",
        summary: "Main's `fragment.json` as written, `meta.title` its name, and to an editor a mark of the read in `meta.titleRead` (an older CLI writes it back to rename it). 404 when main has none. For what live runs, `fragments.manifestLive`.",
        auth: SIGNED,
        params: &[NAME],
        request: None,
        answer: Answer::Bytes { media: "application/json", ranges: false },
        errors: &[Unauthenticated, Forbidden, NotFound],
    },
    Route {
        operation: "fragments.manifestLive",
        method: Method::Get,
        path: "/api/f/{name}/manifest/live",
        summary: "The manifest live runs now, each default said: its last good install's, beside why a later deploy was refused (`error`). 404 when nothing is deployed.",
        auth: SIGNED,
        params: &[NAME],
        request: None,
        answer: Answer::Json(ty::<LiveManifest>()),
        errors: &[Unauthenticated, Forbidden, NotFound],
    },
    Route {
        operation: "fragments.grants",
        method: Method::Get,
        path: "/api/f/{name}/grants",
        summary: "The cross-fragment operation calls (`job.invoke`) granted to this fragment.",
        auth: SIGNED,
        params: &[NAME],
        request: None,
        answer: Answer::Json(ty::<CallGrantList>()),
        errors: &[Unauthenticated, Forbidden, NotFound],
    },
    Route {
        operation: "fragments.grant",
        method: Method::Put,
        path: "/api/f/{name}/grants",
        summary: "Grant this fragment permission to invoke one operation on another fragment as its owner; owner in person only, while this fragment is theirs alone.",
        auth: SIGNED,
        params: &[NAME],
        request: Some(Body::Json(ty::<PutCallGrant>())),
        answer: Answer::Json(ty::<CallGrant>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, NotFound, BudgetUsedUp],
    },
    Route {
        operation: "fragments.ungrant",
        method: Method::Delete,
        path: "/api/f/{name}/grants/{target}/{op}",
        summary: "Revoke a cross-fragment operation grant; owner in person only.",
        auth: SIGNED,
        params: &[
            NAME,
            Param { name: "target", at: ParamAt::Path, required: true, schema: shape::<String>, doc: "The target fragment's name, in full." },
            Param { name: "op", at: ParamAt::Path, required: true, schema: shape::<String>, doc: "The target operation's name." },
        ],
        request: None,
        answer: Answer::Json(ty::<CallGrantRemoved>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, NotFound],
    },
    Route {
        operation: "schedules.list",
        method: Method::Get,
        path: "/api/f/{name}/schedules",
        summary: "A fragment's scheduled records whose channels the caller may read, oldest first.",
        auth: SIGNED,
        params: &[NAME],
        request: None,
        answer: Answer::Json(ty::<ScheduleList>()),
        errors: &[Unauthenticated, Forbidden, NotFound],
    },
    Route {
        operation: "schedules.add",
        method: Method::Post,
        path: "/api/f/{name}/schedules",
        summary: "Add a scheduled record (with an optional generic pre-fire `when` query guard) on a postable channel.",
        auth: SIGNED,
        params: &[NAME],
        request: Some(Body::Json(ty::<AddSchedule>())),
        answer: Answer::Json(ty::<ScheduleAdded>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, NotFound, TooLarge, BudgetUsedUp],
    },
    Route {
        operation: "schedules.remove",
        method: Method::Delete,
        path: "/api/f/{name}/schedules/{id}",
        summary: "Remove a scheduled record.",
        auth: SIGNED,
        params: &[
            NAME,
            Param { name: "id", at: ParamAt::Path, required: true, schema: shape::<i64>, doc: "The schedule's numeric id." },
        ],
        request: None,
        answer: Answer::Json(ty::<ScheduleRemoved>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, NotFound],
    },
    Route {
        operation: "schedules.fire",
        method: Method::Post,
        path: "/api/f/{name}/schedules/{id}/fire",
        summary: "Trigger a scheduled record immediately, evaluating any `when` guard (or bypassing its field check when `force` is true while still enforcing target access).",
        auth: SIGNED,
        params: &[
            NAME,
            Param { name: "id", at: ParamAt::Path, required: true, schema: shape::<i64>, doc: "The schedule's numeric id." },
        ],
        request: Some(Body::Json(ty::<FireSchedule>())),
        answer: Answer::Json(ty::<ScheduleFired>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, NotFound, BudgetUsedUp],
    },
    Route {
        operation: "members.list",
        method: Method::Get,
        path: "/api/f/{name}/members",
        summary: "A fragment's members, the first added first.",
        auth: SIGNED,
        params: &[NAME],
        request: None,
        answer: Answer::Json(ty::<MemberList>()),
        errors: &[Unauthenticated, Forbidden, NotFound],
    },
    Route {
        operation: "members.lend",
        method: Method::Put,
        path: "/api/f/{name}/members/{agent}/lend",
        summary: "What of theirs an agent member's owner lends it here for someone else's ask (the share sheet's lend card); its owner's alone, in person.",
        auth: SIGNED,
        params: &[NAME, Param { name: "agent", at: ParamAt::Path, required: true, schema: shape::<String>, doc: "The agent member's npub." }],
        request: Some(Body::Json(ty::<Lend>())),
        answer: Answer::Json(ty::<Lend>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, NotFound],
    },
    Route {
        operation: "owners.get",
        method: Method::Get,
        path: "/api/f/{name}/owner",
        summary: "Who owns an app, to its members; to its owner (the person, or an admin of its org), the move waiting on it and the org it could move into.",
        auth: SIGNED,
        params: &[NAME],
        request: None,
        answer: Answer::Json(ty::<AppOwner>()),
        errors: &[Unauthenticated, Forbidden, NotFound, RegistryUnavailable],
    },
    Route {
        operation: "owners.offer",
        method: Method::Post,
        path: "/api/f/{name}/owner",
        summary: "Offers an app to a new owner (a person's to their org; an org's to a person, by email), moved at once when the offerer speaks for the new owner too: its owner's, in person.",
        auth: SIGNED,
        params: &[NAME],
        request: Some(Body::Json(ty::<MoveTo>())),
        answer: Answer::Json(ty::<AppOwner>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, NotFound, Conflict, RateLimited, BudgetUsedUp, RegistryUnavailable],
    },
    Route {
        operation: "owners.withdraw",
        method: Method::Delete,
        path: "/api/f/{name}/owner/move",
        summary: "Takes back the move waiting on an app: its owner's, in person.",
        auth: SIGNED,
        params: &[NAME],
        request: None,
        answer: Answer::Json(ty::<AppOwner>()),
        errors: &[Unauthenticated, Forbidden, NotFound, RegistryUnavailable],
    },
    Route {
        operation: "owners.moves",
        method: Method::Get,
        path: "/api/moves",
        summary: "The moves waiting on the signer's yes, or on the org whose apps they administer: a person's, in person.",
        auth: SIGNED,
        params: &[],
        request: None,
        answer: Answer::Json(ty::<MovesWaiting>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, RegistryUnavailable],
    },
    Route {
        operation: "owners.accept",
        method: Method::Post,
        path: "/api/moves/{id}/accept",
        summary: "The signer's yes to an app's move waiting on them or their org, which moves it: a person's, in person; no body (or {}).",
        auth: SIGNED,
        params: &[MOVE_ID],
        request: None,
        answer: Answer::Json(ty::<MoveAnswered>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, NotFound, BudgetUsedUp, RegistryUnavailable],
    },
    Route {
        operation: "owners.decline",
        method: Method::Post,
        path: "/api/moves/{id}/decline",
        summary: "The signer's no to an app's move waiting on them or their org: a person's, in person; no body (or {}).",
        auth: SIGNED,
        params: &[MOVE_ID],
        request: None,
        answer: Answer::Json(ty::<MoveAnswered>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, NotFound, RegistryUnavailable],
    },
    Route {
        operation: "owners.orgApps",
        method: Method::Get,
        path: "/api/org/apps",
        summary: "The apps the signer's org owns: its admins'.",
        auth: SIGNED,
        params: &[],
        request: None,
        answer: Answer::Json(ty::<OrgApps>()),
        errors: &[Unauthenticated, Forbidden, RegistryUnavailable],
    },
    Route {
        operation: "channels.list",
        method: Method::Get,
        path: "/api/f/{name}/channels",
        summary: "A fragment's channels: who may read and post each, and its newest seq.",
        auth: SIGNED,
        params: &[
            NAME,
            Param {
                name: "joined",
                at: ParamAt::Query,
                required: false,
                schema: shape::<String>,
                doc: "A channel of the app's that viewers read: the answer's `join` says where the signer's own membership starts reading it, when they are a person and a direct member and the platform knows where.",
            },
        ],
        request: None,
        answer: Answer::Json(ty::<ChannelList>()),
        errors: &[Unauthenticated, Forbidden, NotFound],
    },
    Route {
        operation: "channels.read",
        method: Method::Get,
        path: "/api/f/{name}/channels/{channel}",
        summary: "A page of a channel's records, always ascending.",
        auth: SIGNED,
        params: &[
            NAME,
            CHANNEL,
            Param { name: "after", at: ParamAt::Query, required: false, schema: shape::<i64>, doc: "Read forward from past this seq (0 when neither cursor is named)." },
            Param { name: "before", at: ParamAt::Query, required: false, schema: shape::<i64>, doc: "Read the records just below this seq." },
            Param { name: "limit", at: ParamAt::Query, required: false, schema: shape::<u64>, doc: "At most `CHANNEL_PAGE`." },
        ],
        request: None,
        answer: Answer::Json(ty::<ChannelPage>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, NotFound],
    },
    Route {
        operation: "channels.newest",
        method: Method::Get,
        path: "/api/f/{name}/channels/{channel}/newest",
        summary: "Each poster's newest record of each kind the channel keeps the newest of, the newest first.",
        auth: SIGNED,
        params: &[NAME, CHANNEL],
        request: None,
        answer: Answer::Json(ty::<ChannelNewest>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, NotFound],
    },
    Route {
        operation: "channels.post",
        method: Method::Post,
        path: "/api/f/{name}/channels/{channel}",
        summary: "Append a `message` record as the poster.",
        auth: SIGNED,
        params: &[NAME, CHANNEL],
        request: Some(Body::Json(ty::<PostRecord>())),
        answer: Answer::Json(ty::<Posted>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, NotFound, ConflictingBody, TooLarge, BudgetUsedUp],
    },
    Route {
        operation: "channels.held",
        method: Method::Post,
        path: "/api/f/{name}/channels/{channel}/held",
        summary: "Which of the asker's own post ids the channel holds, at most `HELD_IDS_MAX` an ask; never another poster's.",
        auth: SIGNED,
        params: &[NAME, CHANNEL],
        request: Some(Body::Json(ty::<PostsHeldAsk>())),
        answer: Answer::Json(ty::<PostsHeld>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, NotFound, TooLarge],
    },
    Route {
        operation: "channels.draft",
        method: Method::Put,
        path: "/api/f/{name}/channels/{channel}/draft",
        summary: "Show a record as it is written to the channel's live readers; never stored.",
        auth: SIGNED,
        params: &[NAME, CHANNEL],
        request: Some(Body::Json(ty::<PutDraft>())),
        answer: Answer::Json(ty::<Done>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, NotFound, TooLarge, RateLimited],
    },
    Route {
        operation: "ops.call",
        method: Method::Post,
        path: "/api/f/{name}/ops/{op}",
        summary: "Call one of a fragment's operations (a query, a mutation or a job) as the signer; a mutation or a job runs once per id.",
        auth: SIGNED,
        params: &[NAME, OP],
        request: Some(Body::Json(ty::<OpCall>())),
        answer: Answer::Json(ty::<OpResult>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, NotFound, UnknownOperation, NoCode, ConflictingBody, TooLarge, AppFailed, RateLimited, BudgetUsedUp, StorageFull, NodeFull],
    },
    Route {
        operation: "ops.read",
        method: Method::Post,
        path: "/api/f/{name}/reads/{op}",
        summary: "Run one of a fragment's queries as the signer; any other kind is refused (403) and nothing runs.",
        auth: SIGNED,
        params: &[NAME, OP],
        request: Some(Body::Json(ty::<OpCall>())),
        answer: Answer::Json(ty::<OpResult>()),
        errors: &[Unauthenticated, InvalidRequest, Forbidden, NotFound, UnknownOperation, NoCode, TooLarge, AppFailed, RateLimited, NodeFull],
    },
    Route {
        operation: "files.list",
        method: Method::Get,
        path: "/api/f/{name}/files",
        summary: "A fragment's files at main, in path order, and a blessed template's data from the release beneath them.",
        auth: SIGNED,
        params: &[NAME],
        request: None,
        answer: Answer::Json(ty::<FileList>()),
        errors: &[Unauthenticated, Forbidden, NotFound, UpstreamFailed],
    },
    Route {
        operation: "files.read",
        method: Method::Get,
        path: "/api/f/{name}/file",
        summary: "One of a fragment's files at main, its bytes whole (a blob's too), typed by its path's extension. A file read from git names the commit read in `x-fragment-ref`; a blob's bytes (`blob` in its listing) carry no ref, and its `sha256` as their `etag`. With no file of its own at the path, a blessed template's data file, `x-fragment-ref` its `release:` version.",
        auth: SIGNED,
        params: &[
            NAME,
            Param { name: "path", at: ParamAt::Query, required: true, schema: shape::<String>, doc: "The file's relative repo path, as `files.list` names it: no `.` or `..`." },
        ],
        request: None,
        answer: Answer::Bytes { media: "*/*", ranges: false },
        errors: &[Unauthenticated, Forbidden, InvalidRequest, NotFound, UpstreamFailed],
    },
    Route {
        operation: "live.open",
        method: Method::Get,
        path: "/f/{name}/__live",
        summary: "A fragment's live socket: subscribe to channels, share presence, run queries.",
        auth: VISITOR,
        params: &[NAME],
        request: None,
        answer: Answer::Socket { sends: Some(ty::<LiveIn>()), receives: ty::<LiveOut>() },
        errors: &[Unauthenticated, Forbidden, NotFound],
    },
    Route {
        operation: "migrations.roster",
        method: Method::Put,
        path: "/api/migrations/mover/roster",
        summary: "The mover's roster, whole: every live old agent and its owner. Rows not yet asked that it leaves out are withdrawn.",
        auth: SIGNATURE,
        params: &[],
        request: Some(Body::Json(ty::<Roster>())),
        answer: Answer::Json(ty::<RosterTaken>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest, TooLarge, RegistryUnavailable],
    },
    Route {
        operation: "migrations.mailbox",
        method: Method::Get,
        path: "/api/migrations/mover/mailbox",
        summary: "What the mover is told to do, oldest first: each command stays until a report on it is taken.",
        auth: SIGNATURE,
        params: &[],
        request: None,
        answer: Answer::Json(ty::<Mailbox>()),
        errors: &[Unauthenticated, Forbidden],
    },
    Route {
        operation: "migrations.report",
        method: Method::Post,
        path: "/api/migrations/mover/agents/{old}/report",
        summary: "What happened on an old agent's current command: a stale command's report is 409 and changes nothing.",
        auth: SIGNATURE,
        params: &[OLD],
        request: Some(Body::Json(ty::<Report>())),
        answer: Answer::Json(ty::<Reported>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest, NotFound, Conflict],
    },
    Route {
        operation: "migrations.secrets",
        method: Method::Post,
        path: "/api/migrations/mover/agents/{old}/secrets",
        summary: "The old agent's secrets, read once it is stopped, each into its person's Vault within the call: only for its current stop_and_stage's kinds. The same command again puts nothing.",
        auth: SIGNATURE,
        params: &[OLD],
        request: Some(Body::Json(ty::<Handoff>())),
        answer: Answer::Json(ty::<HandedOff>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest, NotFound, Conflict, TooLarge],
    },
    Route {
        operation: "migrations.part",
        method: Method::Put,
        path: "/api/migrations/mover/stages/{stage}/parts/{n}",
        summary: "One part of the stage's zip, streamed unread into the platform's bucket: only for the stage of the old agent's current stop_and_stage, while it stages.",
        auth: SIGNATURE,
        params: &[
            STAGE,
            PART,
            Param { name: "sha256", at: ParamAt::Query, required: true, schema: shape::<String>, doc: "The part's SHA-256 (hex), as the mover computed it: kept with the part for its resume." },
        ],
        request: Some(Body::Bytes { media: "application/octet-stream" }),
        answer: Answer::Json(ty::<StagePart>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest, Conflict, TooLarge],
    },
    Route {
        operation: "migrations.parts",
        method: Method::Get,
        path: "/api/migrations/mover/stages/{stage}/parts",
        summary: "The stage's parts taken so far, to resume an upload: their numbers, sizes, hashes and etags, never their bytes.",
        auth: SIGNATURE,
        params: &[STAGE],
        request: None,
        answer: Answer::Json(ty::<StageParts>()),
        errors: &[Unauthenticated, Forbidden, Conflict],
    },
    Route {
        operation: "migrations.complete",
        method: Method::Post,
        path: "/api/migrations/mover/stages/{stage}/complete",
        summary: "The stage's zip made whole from its parts, then its manifest written, last.",
        auth: SIGNATURE,
        params: &[STAGE],
        request: Some(Body::Json(ty::<StageComplete>())),
        answer: Answer::Json(ty::<StageCompleted>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest, Conflict],
    },
    Route {
        operation: "migrations.open",
        method: Method::Post,
        path: "/api/migrations/stages/{stage}/open",
        summary: "The new agent bound to the move opens its stage: its manifest.",
        auth: SIGNATURE,
        params: &[STAGE],
        request: None,
        answer: Answer::Json(ty::<StageOpened>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest, NotFound, Conflict],
    },
    Route {
        operation: "migrations.zip",
        method: Method::Get,
        path: "/api/migrations/stages/{stage}/zip",
        summary: "The stage's zip, for the new agent bound to the move while it imports, by ranges (`Range: bytes=…`).",
        auth: SIGNATURE,
        params: &[STAGE],
        request: None,
        answer: Answer::Bytes { media: "application/zip", ranges: true },
        errors: &[Unauthenticated, Forbidden, InvalidRequest, NotFound, Conflict],
    },
    Route {
        operation: "migrations.copy",
        method: Method::Post,
        path: "/api/migrations/stages/{stage}/copy",
        summary: "One range of the stage's zip (a file's bytes, or a part of them) copied into a fragment's blobs on the platform, never through the agent's computer, for the new agent bound to the move while it imports. The agent, or its owner (`for`), must edit the fragment.",
        auth: SIGNATURE,
        params: &[
            STAGE,
            Param { name: "into", at: ParamAt::Query, required: true, schema: shape::<String>, doc: "The fragment whose blobs it goes into." },
            Param { name: "offset", at: ParamAt::Query, required: true, schema: shape::<u64>, doc: "Where in the zip the range starts." },
            Param { name: "bytes", at: ParamAt::Query, required: true, schema: shape::<u64>, doc: "Its length: 1 to the caller's upload limit." },
        ],
        request: None,
        answer: Answer::Json(ty::<StageCopied>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest, NotFound, Conflict, TooLarge],
    },
    Route {
        operation: "migrations.done",
        method: Method::Post,
        path: "/api/migrations/stages/{stage}/done",
        summary: "The new agent says its import ended, well or not: its stage's reads end, and the old agent is retired once it went well. A phase 1 stage is deleted; a phase 2 stage is kept until it expires.",
        auth: SIGNATURE,
        params: &[STAGE],
        request: Some(Body::Json(ty::<StageDone>())),
        answer: Answer::Json(ty::<MoveAt>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest, NotFound, Conflict],
    },
    Route {
        operation: "migrations.offers",
        method: Method::Get,
        path: "/api/migrations/offers",
        summary: "The signer's old finite.computer agents, each where its move is, in the server's words.",
        auth: SIGNED,
        params: &[],
        request: None,
        answer: Answer::Json(ty::<Offers>()),
        errors: &[Unauthenticated, Forbidden, RegistryUnavailable],
    },
    Route {
        operation: "migrations.visit",
        method: Method::Post,
        path: "/api/migrations/offers",
        summary: "The signer opens the move: bound to their old agents by the WorkOS user they sign in as, and given its comp once (a month's seat and its credit). Then their old agents, as GET answers them.",
        auth: SIGNED,
        params: &[],
        request: None,
        answer: Answer::Json(ty::<Offers>()),
        errors: &[Unauthenticated, Forbidden, Conflict, RegistryUnavailable],
    },
    Route {
        operation: "migrations.later",
        method: Method::Post,
        path: "/api/migrations/offers/{old}/later",
        summary: "The person's Not now: their old agent's offer is asked again after a day.",
        auth: SIGNED,
        params: &[OLD],
        request: None,
        answer: Answer::Json(ty::<MoveAt>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest, NotFound, Conflict],
    },
    Route {
        operation: "migrations.never",
        method: Method::Post,
        path: "/api/migrations/offers/{old}/never",
        summary: "The person's Never: their old agent's offer is asked no more, until they ask again.",
        auth: SIGNED,
        params: &[OLD],
        request: None,
        answer: Answer::Json(ty::<MoveAt>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest, NotFound, Conflict],
    },
    Route {
        operation: "migrations.again",
        method: Method::Post,
        path: "/api/migrations/offers/{old}/ask-again",
        summary: "The person's Ask again, after a Never: their old agent's offer is asked again now.",
        auth: SIGNED,
        params: &[OLD],
        request: None,
        answer: Answer::Json(ty::<MoveAt>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest, NotFound, Conflict],
    },
    Route {
        operation: "migrations.yes",
        method: Method::Post,
        path: "/api/migrations/offers/{old}/yes",
        summary: "The person's Yes, bound to an agent of their own, a new one or one they have that no other move took: the old agent is stopped and its stage made, which that agent imports.",
        auth: SIGNED,
        params: &[OLD],
        request: Some(Body::Json(ty::<OfferYes>())),
        answer: Answer::Json(ty::<MoveAt>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest, NotFound, Conflict, RegistryUnavailable],
    },
    Route {
        operation: "vault.list",
        method: Method::Get,
        path: "/api/vault",
        summary: "The signer's secrets, by name, each with its hosts, place and agents: never a value.",
        auth: SIGNED,
        params: &[],
        request: None,
        answer: Answer::Json(ty::<SecretList>()),
        errors: &[Unauthenticated, Forbidden],
    },
    Route {
        operation: "vault.put",
        method: Method::Put,
        path: "/api/vault/{secret}",
        summary: "Sets a secret, whole: its value (sealed, never answered), the hosts it may go to, where it goes on a request, and the agents that may use it.",
        auth: SIGNED,
        params: &[SECRET],
        request: Some(Body::Json(ty::<PutSecret>())),
        answer: Answer::Json(ty::<Secret>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest, Conflict],
    },
    Route {
        operation: "vault.lend",
        method: Method::Put,
        path: "/api/vault/{secret}/apps/{app}",
        summary: "Lends a secret to an app of the signer's under the name its code fills, and changes nothing else of it: its value, hosts, place, agents and other apps stay as they are.",
        auth: SIGNED,
        params: &[SECRET, APP],
        request: Some(Body::Json(ty::<LendSecret>())),
        answer: Answer::Json(ty::<Secret>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest, NotFound, Conflict],
    },
    Route {
        operation: "vault.remove",
        method: Method::Delete,
        path: "/api/vault/{secret}",
        summary: "Removes a secret: its agents' next use of it is refused.",
        auth: SIGNED,
        params: &[
            SECRET,
            Param {
                name: "held",
                at: ParamAt::Query,
                required: false,
                schema: shape::<String>,
                doc: "The secret as its remover last read it (`Secret::revision`): one that changed since is refused (409) and nothing is removed. None, it is removed whatever is held.",
            },
        ],
        request: None,
        answer: Answer::Json(ty::<SecretRemoved>()),
        errors: &[Unauthenticated, Forbidden, Conflict],
    },
    Route {
        operation: "vault.org_list",
        method: Method::Get,
        path: "/api/vault/org",
        summary: "The signer's org's secrets (FIN-1299): every one, with the people it names, to its admins; to anyone else in it, those naming them. Never a value.",
        auth: SIGNED,
        params: &[],
        request: None,
        answer: Answer::Json(ty::<OrgSecretList>()),
        errors: &[Unauthenticated, Forbidden, RegistryUnavailable],
    },
    Route {
        operation: "vault.org_put",
        method: Method::Put,
        path: "/api/vault/org/{secret}",
        summary: "One of the signer's org's admins sets its secret, whole: its value (sealed, never answered), hosts, place, and the org's people whose agents may use it (`people`, npubs in the org; no agents or apps).",
        auth: SIGNED,
        params: &[SECRET, ORG_MEANT],
        request: Some(Body::Json(ty::<PutSecret>())),
        answer: Answer::Json(ty::<Secret>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest, Conflict, RegistryUnavailable],
    },
    Route {
        operation: "vault.org_remove",
        method: Method::Delete,
        path: "/api/vault/org/{secret}",
        summary: "One of the signer's org's admins removes its secret: every agent's next use of it is refused.",
        auth: SIGNED,
        params: &[
            SECRET,
            ORG_MEANT,
            Param {
                name: "held",
                at: ParamAt::Query,
                required: false,
                schema: shape::<String>,
                doc: "The secret as its remover last read it (`Secret::revision`): one that changed since is refused (409) and nothing is removed. None, it is removed whatever is held.",
            },
        ],
        request: None,
        answer: Answer::Json(ty::<SecretRemoved>()),
        errors: &[Unauthenticated, Forbidden, Conflict, RegistryUnavailable],
    },
    Route {
        operation: "vault.ask",
        method: Method::Post,
        path: "/api/vault/asks",
        summary: "An agent asks its person for a new secret: a card on their notices, with a masked field, that waits ten minutes. One their org's key gives it already is saved at once, with no card.",
        auth: SIGNED,
        params: &[],
        request: Some(Body::Json(ty::<AskSecret>())),
        answer: Answer::Json(ty::<SecretAsk>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest, Conflict, RateLimited],
    },
    Route {
        operation: "vault.asked",
        method: Method::Get,
        path: "/api/vault/asks/{ask}",
        summary: "How the signing agent's own ask stands: waiting, saved, declined or expired.",
        auth: SIGNED,
        params: &[ASK],
        request: None,
        answer: Answer::Json(ty::<SecretAsk>()),
        errors: &[Unauthenticated, Forbidden, NotFound],
    },
    Route {
        operation: "vault.answer",
        method: Method::Post,
        path: "/api/vault/asks/{ask}",
        summary: "The person's answer to an ask, from the platform's own page: what they pasted, sealed in their Vault as a new secret for the agent toward the hosts asked; never one that replaces a secret they keep.",
        auth: SIGNED,
        params: &[ASK],
        request: Some(Body::Json(ty::<AnswerAsk>())),
        answer: Answer::Json(ty::<SecretAsk>()),
        errors: &[Unauthenticated, Forbidden, InvalidRequest, NotFound, Conflict],
    },
    Route {
        operation: "vault.decline",
        method: Method::Post,
        path: "/api/vault/asks/{ask}/decline",
        summary: "The person's Decline of an ask; again, it answers as the ask stands.",
        auth: SIGNED,
        params: &[ASK],
        request: None,
        answer: Answer::Json(ty::<SecretAsk>()),
        errors: &[Unauthenticated, Forbidden, NotFound],
    },
    Route {
        operation: "cli.begin",
        method: Method::Post,
        path: "/cli/begin",
        summary: "A new key asks for the code its person types at `url`, on a page signed in to the platform, which adds the key to them; signed by that key, which no one holds yet.",
        auth: SIGNATURE,
        params: &[],
        request: None,
        answer: Answer::Json(ty::<CliCode>()),
        errors: &[Unauthenticated, InvalidRequest, Conflict, TooLarge, RateLimited],
    },
    Route {
        operation: "identities.me",
        method: Method::Get,
        path: "/api/identities/me",
        summary: "The signer's own identity, as they see it: the npub that names it, its keys, live and revoked, and a person's agents, sign-ins and places.",
        auth: SIGNED,
        params: &[],
        request: None,
        answer: Answer::Json(ty::<IdentityView>()),
        errors: &[Unauthenticated, InvalidRequest, NotFound, RegistryUnavailable],
    },
];

// Shapes the cell writes as text rather than through a type (a frame
// it sends as a constant, an ack built with `json!`), described here
// for the schema alone, so the cell's Wasm stays as it is. One moves
// beside the others in lib.rs once the cell writes it through the type
// (measure the Wasm then).

/// `{ok: true}`: the call did what it asked, and there is nothing more to
/// say (a draft shown, say).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Done {
    pub ok: bool,
}

/// A frame of `GET /api/fragments/watch`, the socket that follows a
/// signer's list. Frames name nothing: on `changed` the page reads its
/// list, and what it is told (`GET /api/notices`), again with its own
/// credential. The cell writes these as constant text
/// (cell/src/principal.rs).
///
/// Open (`x-fragment-open`, docs/wire): a reader ignores a frame it does
/// not know (the shell's list, the iOS app).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(extend("x-fragment-open" = true))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ListWatchFrame {
    /// First, as the socket opens.
    Hello,
    /// Their list changed: a row added, gone, or changed.
    Changed,
    /// The invites waiting on their emails changed. Sent no more since
    /// FIN-458 (an invite is a notice: `changed`); kept for the readers
    /// that know it.
    Invited,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: each route's credentials are what its dispatch takes. Method:
    /// an `/api/…` route is a signer's alone (`signer`, `signer_for`), the
    /// move's a signature alone (cell/src/migrations.rs), a new CLI key's
    /// a signature alone (cell/src/auth.rs, `cli/begin`), a place's a
    /// signature alone and the live list a place's ticket too
    /// (cell/src/places.rs, lib.rs `watch_list`), a home's key its
    /// owner's session alone (`places::key`), and a fragment's page's
    /// (`/f/{name}/…`) a visitor's (`site_credential`).
    #[test]
    fn credentials_are_the_dispatchs() {
        for r in ROUTES {
            match r.path {
                "/api/fragments/watch" => assert_eq!(r.auth, WATCHER, "{}", r.operation),
                "/api/fragments/watch/ticket" => assert_eq!(r.auth, SIGNATURE, "{}", r.operation),
                // the new key's own, which no one holds yet (auth.rs, `cli/begin`)
                "/cli/begin" => assert_eq!(r.auth, SIGNATURE, "{}", r.operation),
                "/api/places/key" | "/api/places/sign" => assert_eq!(r.auth, SESSION, "{}", r.operation),
                p if p.starts_with("/api/places/") => assert_eq!(r.auth, SIGNATURE, "{}", r.operation),
                p if p.starts_with("/api/migrations/offers") => assert_eq!(r.auth, SIGNED, "{}", r.operation),
                p if p.starts_with("/api/migrations/") => assert_eq!(r.auth, SIGNATURE, "{}", r.operation),
                p if p.starts_with("/api/") => assert_eq!(r.auth, SIGNED, "{}", r.operation),
                p if p.starts_with("/f/{name}/") => assert_eq!(r.auth, VISITOR, "{}", r.operation),
                p => panic!("{} at {p}: say whose dispatch it is", r.operation),
            }
        }
    }

    /// Goal: an operation names one route, and a route one operation, for
    /// good: OpenAPI's `operationId` is unique, and a generated client's
    /// method is its name. Method: every pair of rows differs in both.
    #[test]
    fn each_route_is_named_once() {
        for (i, a) in ROUTES.iter().enumerate() {
            let (group, method) = a.operation.split_once('.').expect("group.method");
            assert!(!group.is_empty() && !method.is_empty() && !method.contains('.'), "{}", a.operation);
            assert!(TAGS.iter().any(|(t, _)| *t == group), "{} is in no tag", a.operation);
            for b in &ROUTES[i + 1..] {
                assert_ne!(a.operation, b.operation);
                assert!((a.method, a.path) != (b.method, b.path), "{} {} twice", a.method.as_str(), a.path);
            }
        }
    }
}
