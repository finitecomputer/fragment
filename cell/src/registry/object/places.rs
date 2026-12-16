//! The Registry's object (`registry/object.rs`): a person's places
//! (`cell/src/registry/places.rs`; `fragment_core::places`). A place's
//! key is a row of `keys` naming the place (`place`), and its one-use
//! tickets rows of `place_tickets` by their SHA-256, spent by a DELETE
//! that returns them, so a ticket opens what it is for once.

use crate::registry::places::*;
use fragment_core::places::{self, Ticket};
use fragment_proto::WatchTicket;
use serde::Deserialize;

use super::calls::Call;
use super::signin::{fresh_token, sha};
use super::*;

#[derive(Deserialize)]
struct TicketRow {
    identity: String,
    origin: String,
    key: Option<String>,
}

/// A private home's key for its other place, as kept.
#[derive(Deserialize)]
struct HomeKeyRow {
    pubkey: String,
    sealed: String,
    paired_at: Option<i64>,
}

/// What a home's key for `place` is sealed for: that place alone, so a
/// sealed key moved to another place's row does not open.
fn place_scope(place: &str) -> String {
    format!("place:{place}")
}

/// A key's row, as a place's pairing reads it.
#[derive(Deserialize)]
struct PlaceKeyRow {
    identity: String,
    revoked_at: Option<i64>,
    place: Option<String>,
}

impl RegistryCell {
    pub(super) async fn places_route(&self, path: &str, bytes: &[u8]) -> Option<CellResult<Response>> {
        Some(match path {
            PairBegin::PATH => match body(bytes) {
                Ok(b) => reply::<PairBegin>(self.pair_begin(b).await),
                Err(e) => Err(e),
            },
            PairPlace::PATH => reply::<PairPlace>(body(bytes).and_then(|b| self.pair_place(b))),
            WatchTicketMint::PATH => match body(bytes) {
                Ok(b) => reply::<WatchTicketMint>(self.watch_mint(b).await),
                Err(e) => Err(e),
            },
            WatchRedeem::PATH => reply::<WatchRedeem>(body(bytes).and_then(|b| self.watch_redeem(b))),
            PlaceKeyOf::PATH => match body(bytes) {
                Ok(b) => reply::<PlaceKeyOf>(self.place_key(b).await),
                Err(e) => Err(e),
            },
            PlaceKeyPaired::PATH => reply::<PlaceKeyPaired>(body(bytes).and_then(|b| self.place_key_paired(b))),
            _ => return None,
        })
    }

    /// A ticket of `kind` for `identity`'s place at `origin` (and the key
    /// it is for), kept by its SHA-256 until spent or swept: their newest
    /// `TICKETS_PER_IDENTITY_MAX` of a kind.
    async fn mint_ticket(&self, kind: Ticket, identity: &str, origin: &str, key: &str) -> CellResult<(String, i64)> {
        assert!(fragment_core::frames::is_origin(origin), "a ticket's place is an origin");
        let expires_at = js::now_ms() + kind.ttl_ms();
        // its one await, ahead of its writes: the sweep is armed for it
        self.sweep_by(expires_at).await?;
        let ticket = fresh_token();
        self.exec(
            "INSERT INTO place_tickets (hash, kind, identity, origin, key, expires_at) VALUES (?, ?, ?, ?, ?, ?)",
            vec![sha(&ticket).into(), kind.as_str().into(), identity.into(), origin.into(), key.into(), SqlStorageValue::Integer(expires_at)],
        )?;
        self.exec(
            "DELETE FROM place_tickets WHERE rowid IN (SELECT rowid FROM place_tickets WHERE identity = ? AND kind = ? ORDER BY rowid DESC LIMIT -1 OFFSET ?)",
            vec![identity.into(), kind.as_str().into(), SqlStorageValue::Integer(places::TICKETS_PER_IDENTITY_MAX as i64)],
        )?;
        assert!(places::ticket_ok(&ticket), "a ticket minted is one");
        Ok((ticket, expires_at))
    }

    /// A ticket of `kind` spent: its row, gone whatever its spender makes
    /// of it, or none (spent, expired, never minted).
    fn spend_ticket(&self, kind: Ticket, ticket: &str) -> CellResult<Option<TicketRow>> {
        if !places::ticket_ok(ticket) {
            return Ok(None);
        }
        self.row::<TicketRow>(
            "DELETE FROM place_tickets WHERE hash = ? AND kind = ? AND expires_at > ? RETURNING identity, origin, key",
            vec![sha(ticket).into(), kind.as_str().into(), SqlStorageValue::Integer(js::now_ms())],
        )
    }

    /// The place whose key `key` is (its origin), while it is someone's.
    pub(super) fn key_place(&self, key: &str) -> CellResult<Option<String>> {
        let row = self.row::<PlaceKeyRow>("SELECT identity, revoked_at, place FROM keys WHERE key = ?", vec![key.into()])?;
        Ok(row.filter(|r| r.revoked_at.is_none()).and_then(|r| r.place))
    }

    /// Whether `key` may join `who` as their place at `origin`: no one's
    /// yet (false), or that place's key of theirs already (true: paired
    /// again, nothing to add). Anyone else's, one revoked, or another of
    /// theirs that is no place's or another place's is 409.
    fn pairable(&self, who: &str, key: &str, origin: &str) -> CellResult<bool> {
        match self.row::<PlaceKeyRow>("SELECT identity, revoked_at, place FROM keys WHERE key = ?", vec![key.into()])? {
            None => Ok(false),
            Some(r) if r.identity != who => Err(conflict("this key already belongs to someone")),
            Some(r) if r.revoked_at.is_some() => Err(conflict("a revoked key stays revoked: the place makes a new one to pair")),
            Some(r) if r.place.as_deref() == Some(origin) => Ok(true),
            Some(_) => Err(conflict("this key is yours already, as something else's: a place pairs a key of its own")),
        }
    }

    /// `GET /places/pair`: a pairing's ticket for the signed-in person.
    async fn pair_begin(&self, b: PairBegin) -> CellResult<PairBegun> {
        check_key(&b.key)?;
        if !fragment_core::frames::is_origin(&b.origin) {
            return Err(CellError::invalid("a place is named by its origin"));
        }
        let live = self.live_session(&b.token, None, false)?.session;
        if live.identity.kind != IdentityKind::Person {
            return Err(CellError::new(ErrorCode::Forbidden, "only a person pairs a place of theirs"));
        }
        let who = live.identity.id.as_str();
        // a key its ticket would add fits them (`key_room`, as `insert_key`
        // asks it): said on this page, and not only to the place
        if !self.pairable(who, &b.key, &b.origin)? {
            self.key_room(who)?;
        }
        let (ticket, expires_at) = self.mint_ticket(Ticket::Pair, who, &b.origin, &b.key).await?;
        Ok(PairBegun { ticket, expires_at })
    }

    /// `POST /api/places/pair`: the ticket spent, its key its person's as
    /// that place's, and the key that place held before, if another,
    /// revoked (a place acts here with one key).
    fn pair_place(&self, b: PairPlace) -> CellResult<PlacePairing> {
        check_key(&b.key)?;
        let refused = || unauthenticated("this pairing's ticket was used, has expired, or is another key's: open the place again to pair it");
        let ticket = self.spend_ticket(Ticket::Pair, &b.ticket)?.ok_or_else(refused)?;
        if ticket.key.as_deref() != Some(b.key.as_str()) {
            return Err(refused());
        }
        let (who, origin) = (ticket.identity.as_str(), ticket.origin.as_str());
        let added = !self.pairable(who, &b.key, origin)?;
        if added {
            self.insert_key(who, &b.key, who)?;
            self.exec("UPDATE keys SET place = ? WHERE key = ?", vec![origin.into(), b.key.as_str().into()])?;
        }
        self.exec(
            "UPDATE keys SET revoked_at = ? WHERE identity = ? AND place = ? AND key != ? AND revoked_at IS NULL",
            vec![SqlStorageValue::Integer(js::now_ms()), who.into(), origin.into(), b.key.as_str().into()],
        )?;
        assert_eq!(self.key_place(&b.key)?.as_deref(), Some(origin), "a paired key is its place's");
        let email = self.email_of(who)?;
        Ok(PlacePairing { identity: ticket.identity.clone(), origin: ticket.origin.clone(), added, email })
    }

    /// `POST /api/fragments/watch/ticket`: a place's key's ticket for its
    /// person's live list, bound to that place's origin.
    async fn watch_mint(&self, b: WatchTicketMint) -> CellResult<WatchTicket> {
        let identity = self.by(&By::Key(b.key.clone()))?;
        let Some(origin) = self.key_place(&b.key)? else {
            return Err(CellError::new(ErrorCode::Forbidden, "only a place's own key opens its live list by a ticket: sign the socket itself"));
        };
        let (ticket, expires_at) = self.mint_ticket(Ticket::Watch, &identity.id, &origin, &b.key).await?;
        Ok(WatchTicket { ticket, expires_at })
    }

    /// `GET /api/fragments/watch?ticket=`: whose list the ticket opens,
    /// from its place's page alone, while its key is that place's still.
    fn watch_redeem(&self, b: WatchRedeem) -> CellResult<WatchRedeemed> {
        let refused = || unauthenticated("this live list's ticket was used, has expired, or is another page's: ask for another");
        let ticket = self.spend_ticket(Ticket::Watch, &b.ticket)?.ok_or_else(refused)?;
        if ticket.origin != b.origin {
            return Err(refused());
        }
        let key = ticket.key.as_deref().ok_or_else(|| CellError::host("a live list's ticket names its key"))?;
        match self.row::<PlaceKeyRow>("SELECT identity, revoked_at, place FROM keys WHERE key = ?", vec![key.into()])? {
            Some(r) if r.identity == ticket.identity && r.revoked_at.is_none() && r.place.as_deref() == Some(ticket.origin.as_str()) => {}
            _ => return Err(refused()),
        }
        Ok(WatchRedeemed { identity: ticket.identity })
    }

    /// At a private home: its key for `place`, the one held (opened, and
    /// sealed again under the current host secret where it was under an
    /// earlier one), or one made and kept. Two asks that each find none
    /// keep the first one made, and both answer it.
    async fn place_key(&self, b: PlaceKeyOf) -> CellResult<HeldKey> {
        if !fragment_core::frames::is_origin(&b.place) {
            return Err(CellError::invalid("a place is named by its origin"));
        }
        if let Some(gone) = &b.forget {
            check_key(gone)?;
            self.exec("DELETE FROM place_keys WHERE place = ? AND pubkey = ?", vec![b.place.as_str().into(), gone.as_str().into()])?;
        }
        let scope = place_scope(&b.place);
        let held = || self.row::<HomeKeyRow>("SELECT pubkey, sealed, paired_at FROM place_keys WHERE place = ?", vec![b.place.as_str().into()]);
        let row = match held()? {
            Some(row) => row,
            None => {
                let (pubkey, sealed) = crate::keys::nostr_keypair(&self.env, &scope).await?;
                self.exec(
                    "INSERT INTO place_keys (place, pubkey, sealed, made_at) VALUES (?, ?, ?, ?) ON CONFLICT (place) DO NOTHING",
                    vec![b.place.as_str().into(), pubkey.into(), sealed.into(), SqlStorageValue::Integer(js::now_ms())],
                )?;
                held()?.ok_or_else(|| CellError::host("a place's key made is kept"))?
            }
        };
        let opened = crate::keys::open(&self.env, &scope, &row.sealed).await?;
        if let Some(resealed) = opened.resealed {
            self.exec("UPDATE place_keys SET sealed = ? WHERE place = ? AND pubkey = ?", vec![resealed.into(), b.place.as_str().into(), row.pubkey.as_str().into()])?;
        }
        let secret = String::from_utf8(opened.plaintext).map_err(|_| CellError::host("a place's sealed key is not text"))?;
        Ok(HeldKey { pubkey: row.pubkey, secret, paired: row.paired_at.is_some() })
    }

    /// At a private home: its key for `place` taken there, while it is
    /// the one held (a key forgotten since stays forgotten).
    fn place_key_paired(&self, b: PlaceKeyPaired) -> CellResult<KeptPaired> {
        check_key(&b.pubkey)?;
        self.exec(
            "UPDATE place_keys SET paired_at = COALESCE(paired_at, ?) WHERE place = ? AND pubkey = ?",
            vec![SqlStorageValue::Integer(js::now_ms()), b.place.as_str().into(), b.pubkey.as_str().into()],
        )?;
        let kept = self.row::<HomeKeyRow>("SELECT pubkey, sealed, paired_at FROM place_keys WHERE place = ? AND pubkey = ?", vec![b.place.as_str().into(), b.pubkey.as_str().into()])?;
        Ok(KeptPaired { kept: kept.is_some_and(|r| r.paired_at.is_some()) })
    }
}
