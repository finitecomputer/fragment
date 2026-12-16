//! A person's places (FIN-1266; docs/api.md, "Places";
//! `fragment_core::places`): the registry's calls that pair a place's key
//! with its person, and spend the one-use tickets a place's page is
//! sent. Which places are a person's is the deployment's list
//! (`orgs::private_home`), which the router reads; the registry keeps
//! the tickets and the keys, each once.

use fragment_core::places;
use fragment_proto::WatchTicket;
use serde::{Deserialize, Serialize};

use super::calls::Call;
use crate::error::{CellError, CellResult};

/// `GET /places/pair`: a ticket that pairs `key` with the signed-in
/// person (`token`, their platform session's) as their place at `origin`,
/// which the router found among theirs. A key someone else holds, or one
/// revoked, is 409; another of theirs that is no place's (a CLI's) too.
#[derive(Serialize, Deserialize)]
pub(crate) struct PairBegin {
    pub token: String,
    pub origin: String,
    pub key: String,
}

/// The ticket, as minted (`places::ticket_ok`), and when it goes.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PairBegun {
    pub ticket: String,
    pub expires_at: i64,
}

impl Call for PairBegin {
    const PATH: &'static str = "/places/pair/begin";
    type Answer = PairBegun;
    fn checked(answer: PairBegun) -> CellResult<PairBegun> {
        match places::ticket_ok(&answer.ticket) {
            true => Ok(answer),
            false => Err(CellError::host("the registry minted a ticket that is none")),
        }
    }
}

/// `POST /api/places/pair`: a pairing's ticket spent by the key it names
/// (`key`, whose signature the router checked): the key joins the ticket's
/// person as its place's, and any other key that place held here is
/// revoked. A ticket spent, gone, or another key's is 401.
#[derive(Serialize, Deserialize)]
pub(crate) struct PairPlace {
    pub key: String,
    pub ticket: String,
}

/// Whose the key is now, as which place's (the route's `PlacePaired`), and
/// whether it was added now (`added`: a place paired again with the key it
/// holds adds nothing), with its person's email: every key added to a
/// person is mailed to them (`auth::mail_key_added`).
#[derive(Serialize, Deserialize)]
pub(crate) struct PlacePairing {
    pub identity: String,
    pub origin: String,
    pub added: bool,
    pub email: Option<String>,
}

impl Call for PairPlace {
    const PATH: &'static str = "/places/pair";
    type Answer = PlacePairing;
}

/// `POST /api/fragments/watch/ticket`: a place's key (`key`, whose
/// signature the router checked) asks for a ticket that opens its
/// person's live list from that place's page. A key that is no place's
/// is 403.
#[derive(Serialize, Deserialize)]
pub(crate) struct WatchTicketMint {
    pub key: String,
}

impl Call for WatchTicketMint {
    const PATH: &'static str = "/places/watch/mint";
    type Answer = WatchTicket;
    fn checked(answer: WatchTicket) -> CellResult<WatchTicket> {
        match places::ticket_ok(&answer.ticket) {
            true => Ok(answer),
            false => Err(CellError::host("the registry minted a ticket that is none")),
        }
    }
}

/// `GET /api/fragments/watch?ticket=`: a live list's ticket spent, from a
/// page at `origin` (the socket's `Origin`). Spent whatever the answer: a
/// ticket from another origin, gone, or whose key was revoked since is
/// 401, and opens nothing.
#[derive(Serialize, Deserialize)]
pub(crate) struct WatchRedeem {
    pub ticket: String,
    pub origin: String,
}

/// Whose live list the ticket opens.
#[derive(Serialize, Deserialize)]
pub(crate) struct WatchRedeemed {
    pub identity: String,
}

impl Call for WatchRedeem {
    const PATH: &'static str = "/places/watch/redeem";
    type Answer = WatchRedeemed;
}

/// At a private home (`fragment_core::places::HomeOf`): the key it keeps
/// for its owner at their other place, `place` (that place's origin):
/// the one held, opened, or one made now and kept. `forget` names a key
/// (64 hex) that place revoked: when it is the one held, it goes first,
/// and the next is made; a name of any other leaves the held one as it
/// is (another tab made the next already).
#[derive(Serialize, Deserialize)]
pub(crate) struct PlaceKeyOf {
    pub place: String,
    pub forget: Option<String>,
}

/// The key held: its public key (64 hex), its secret (64 hex), and
/// whether its place took it.
#[derive(Serialize, Deserialize)]
pub(crate) struct HeldKey {
    pub pubkey: String,
    pub secret: String,
    pub paired: bool,
}

impl Call for PlaceKeyOf {
    const PATH: &'static str = "/places/key";
    type Answer = HeldKey;
    fn checked(answer: HeldKey) -> CellResult<HeldKey> {
        match fragment_nip98::Keys::from_secret_hex(&answer.secret) {
            Some(k) if k.pubkey_hex() == answer.pubkey => Ok(answer),
            _ => Err(CellError::host("the registry held a place's key that is not its own")),
        }
    }
}

/// The key `pubkey` taken by its place at `place`: kept as paired, while
/// it is the one held.
#[derive(Serialize, Deserialize)]
pub(crate) struct PlaceKeyPaired {
    pub place: String,
    pub pubkey: String,
}

/// Whether it was the one held, and so is kept as paired now.
#[derive(Serialize, Deserialize)]
pub(crate) struct KeptPaired {
    pub kept: bool,
}

impl Call for PlaceKeyPaired {
    const PATH: &'static str = "/places/key/paired";
    type Answer = KeptPaired;
}
