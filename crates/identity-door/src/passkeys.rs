//! The door's own sign-in: passkeys (WebAuthn), in place of an OpenID
//! Connect provider. The door still answers the platform as WorkOS's
//! endpoints do (serve.rs); only who vouches for the person changes: their
//! own passkey, checked here by webauthn-rs (Kanidm's, maintained; nothing
//! of WebAuthn is written here).
//!
//! **Who may come in:**
//!
//! - *A first passkey* comes only with an invite: a one-time link for one
//!   email, good for `INVITE_TTL_S`. It makes a new account and nothing
//!   else: an invite for an email that already has an account is refused,
//!   so no invite reaches into an existing one.
//! - *The home's owner* is its first account (`owner`). From the door's
//!   passkeys page the owner invites someone, sees the home's people, and
//!   removes one, each approved by one of the owner's own passkeys
//!   (`owner_begin`, `owner_finish`); no other account can. A removed
//!   account goes whole to those removed (store.rs `State::left`): it
//!   signs in no more, and a code issued to it before is refused at its
//!   exchange (`holds`). The owner's invite for its email brings that same
//!   account back, and its person in by their own passkey or backup words:
//!   no invite makes a new account under a removed email, so no one else
//!   becomes them (the platform holds an email for one person alone). The
//!   owner's own is never removed, so the first account stays the owner.
//!   The operator's `fragment-identity-door invite` needs a shell on the
//!   door's machine, which a home gives no one.
//! - *An invite asked for* by the door's inviter (`passkeys.inviter`: one
//!   key, a platform's, that starts a home for one of its signed-in
//!   people): its NIP-98 signed ask at `INVITES_PATH` names an email (and a
//!   nonce, so two asks in one second are two events). Before the home has
//!   an owner, a new email gets an invite good for `INVITE_ASKED_TTL_S`
//!   (`asked_invite`). The first account made withdraws every other open
//!   invite, so nothing the inviter asked for makes a second: once a home
//!   has its owner, only an invite made since opens (store.rs
//!   `Invite::owned`), so none an earlier door left, nor an enrollment it
//!   began on one, makes an account either. From then on
//!   the owner alone invites: an ask for the owner's email gets "sign in",
//!   and one for any other email is refused, account or not, so the ask
//!   tells the inviter nothing of who else is here (a sign-in's first
//!   step, anyone's, answers whether an email has an account here). So
//!   the inviter can start a home's owner and get into no account. An ask
//!   is answered once, within `ASK_WINDOW_S` of its signing: its id is
//!   kept on the state's disk (store.rs `asked`), so a replay is refused
//!   across restarts.
//! - *A sign-in* names the account's email, and only that account's
//!   passkeys can answer its challenge (user verification required).
//! - *Another passkey* (a person's next device) is approved by one of the
//!   account's own first, as a sign-in is, then made; an account holds at
//!   most `PASSKEYS_MAX`.
//!
//! - *A lost passkey* comes back by the account's backup key (backup.rs):
//!   twelve words the person saved when the account was made, from which
//!   their browser makes the key that signs the recovery. The new passkey
//!   replaces all of the account's, so a lost device signs no one in.
//!   New words come as another passkey does, approved by one of the
//!   account's own, and the old words stop working.
//!
//! There is no other way in, and no reset by an operator: lose both the
//! passkeys and the words, and no one can get in, the operator included.
//!
//! **What the browser and the door share:** nothing but the page's flow.
//! Each flow (a ceremony in progress: its challenge, and what it is for)
//! rides sealed in its token (state.rs, under a key of its own), so a
//! ceremony begun costs the door nothing, and a door restarted in the
//! middle finishes it. A token opens for `FLOW_TTL_S`, and answers once.
//! An enrollment's spends its invite. A sign-in's is spent into its account
//! (store.rs `Account::spent`) as its passkey's answer is checked, and kept
//! there until the token could no longer open, so a replay is refused
//! across restarts too. Only an account's own passkey spends into its
//! list, so a full one holds back that account's next sign-in, and no one
//! else's. The platform's own state rides sealed in the sign-in page and
//! back out to its callback, as with a provider. No cookie is set.
//!
//! **What WebAuthn checks for us:** the relying party id (the box's
//! domain) and the one origin allowed (the platform's own: an app's
//! subdomain is refused), the challenge, user verification, the
//! signature by the passkey's public key, and its counter.

pub mod backup;
pub mod pages;
pub mod store;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use url::Url;
use webauthn_rs::prelude::{
    CreationChallengeResponse, Credential, CredentialID, Passkey, PasskeyAuthentication, PasskeyRegistration, PublicKeyCredential, RegisterPublicKeyCredential, RequestChallengeResponse, Uuid, Webauthn, WebauthnBuilder,
};

use crate::codes::random_code;
use crate::person::{subject_of, Person};
use crate::state::{Begun, StateKey};
use backup::{Backup, Offered, Purpose};
use store::{Account, Invite, Spent, State, Store, StoreError, EMAIL_BYTES_MAX, PASSKEYS_MAX, SPENT_MAX};

/// A ceremony in progress, at most this long.
pub const FLOW_TTL_S: i64 = 300;
/// A flow's token at most, sealed: a sign-in's carries its account's
/// passkeys (public keys, at most `PASSKEYS_MAX`): some 12 KB at that, and
/// some 40 KB when each has the longest credential id WebAuthn allows.
pub const FLOW_BYTES_MAX: usize = 48 * 1024;
/// An invite is good this long, unless its maker says less.
pub const INVITE_TTL_S: i64 = 24 * 3600;
/// An invite's own life, at most.
pub const INVITE_TTL_MAX_S: i64 = 7 * 24 * 3600;
/// Where the inviter asks for an invite, under the door's public URL.
pub const INVITES_PATH: &str = "/passkeys/invites";
/// An asked invite's life: its person's browser goes to it at once.
pub const INVITE_ASKED_TTL_S: i64 = 3600;
/// How far an ask's signing (NIP-98's `created_at`) may be from the door's
/// clock, either way.
pub const ASK_WINDOW_S: i64 = 60;
/// Asks remembered at once, each for `2 * ASK_WINDOW_S` (as long as its
/// replay could pass the clock), at most.
pub const ASKS_MAX: usize = 256;
/// An ask's nonce at most: NIP-98 signs with no randomness and to the
/// second, so an inviter makes two asks in one second distinct by one.
pub const NONCE_CHARS_MAX: usize = 64;
/// The issuer a passkey account's subject is made under: the door's own
/// for its relying party (person.rs), never a provider's.
pub fn issuer_of(rp_id: &str) -> String {
    format!("passkeys:{rp_id}")
}

/// The passkey door's configuration, checked.
#[derive(Clone, Debug)]
pub struct PasskeysConfig {
    /// The relying party: the box's domain (`nitro.example.com`).
    pub rp_id: String,
    /// The one origin a passkey is used from: the platform's.
    pub origin: Url,
    pub rp_name: String,
    /// The state's directory (the box's encrypted disk).
    pub state_dir: PathBuf,
    /// The one key (64 hex) whose signed asks make invites, if any.
    pub inviter: Option<String>,
    /// The one other site's page that may show the sign-in page in a
    /// frame (finite.chat's, framing a private home: the cell's
    /// `FRAGMENT_EMBEDDED_BY`), as an origin, if any. Only signing in
    /// shows there: enrolling, adding a passkey and recovery stay pages
    /// of their own.
    pub embedded_by: Option<String>,
}

/// What an inviter's ask gets.
#[derive(Debug, PartialEq, Eq)]
pub enum Invited {
    /// A new account's invite: its link's token.
    New(String),
    /// The email has an account here: its person signs in.
    HasAccount,
}

#[derive(Debug, thiserror::Error)]
pub enum PasskeyError {
    /// What the person is told; nothing more is said to them.
    #[error("{0}")]
    Refused(&'static str),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("WebAuthn: {0}")]
    WebAuthn(String),
    /// An ask for an invite that is not the inviter's, fresh and first.
    #[error("{0}")]
    NotAsked(String),
}

impl PasskeyError {
    /// A refusal the person can act on (a 4xx), or the door's own failure.
    pub fn is_refusal(&self) -> bool {
        matches!(self, PasskeyError::Refused(_))
    }
}

fn webauthn_error(e: impl std::fmt::Display) -> PasskeyError {
    PasskeyError::WebAuthn(e.to_string())
}

/// What a flow is waiting for.
#[derive(Serialize, Deserialize)]
enum Flow {
    /// A sign-in for the platform: its sealed round trip, and the account.
    SignIn { begun: Begun, account: Uuid, auth: PasskeyAuthentication },
    /// An invite's new account, its first passkey being made.
    Enroll { invite_sha256: String, email: String, account: Uuid, reg: PasskeyRegistration },
    /// Another passkey for an account: first its own passkey's assertion…
    AddProve { account: Uuid, auth: PasskeyAuthentication },
    /// …then the new passkey, and which of the account's approved it: a
    /// passkey taken away since (a recovery) approves nothing.
    AddMake { account: Uuid, by: CredentialID, reg: PasskeyRegistration },
    /// A lost passkey's account: a new passkey, signed for by its backup
    /// key, to replace all of its passkeys.
    Recover { account: Uuid, reg: PasskeyRegistration },
    /// New backup words for an account, approved by its own passkey.
    Replace { account: Uuid, auth: PasskeyAuthentication },
    /// What the home's owner asked for, approved by the account's own
    /// passkey: done only if that account is the owner.
    Owner { account: Uuid, auth: PasskeyAuthentication, act: Act },
}

/// What the home's owner does, each approved by one of their passkeys.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// An invite for this email, good for `INVITE_TTL_S`; or, for someone
    /// removed, their own account back.
    Invite { invitee: String },
    /// The home's people, listed.
    People,
    /// The account taken away to those removed, by its id: one person's
    /// for good, since an account brought back is the same one.
    Remove { account: Uuid },
}

/// What an owner's act gave.
#[derive(Debug)]
pub enum Done {
    /// The invite's link's token.
    Invited(String),
    /// Someone removed, back: they sign in with their own passkey or
    /// backup words, as the person their sign-ins named before.
    Back(Person),
    /// Every account, in the order made: the owner first.
    People(Vec<Listed>),
    /// The person removed, as their sign-ins named them.
    Removed(Person),
}

/// One of the home's people, as its owner sees them.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Listed {
    pub id: Uuid,
    pub email: String,
    pub owner: bool,
}

/// A flow as its token holds it: its own id (what spending it keeps), and
/// when it began.
#[derive(Serialize, Deserialize)]
struct Sealed {
    id: String,
    at_s: i64,
    flow: Flow,
}

pub struct Passkeys {
    pub config: PasskeysConfig,
    webauthn: Webauthn,
    store: Store,
    /// What flows are sealed with (`StateKey::of_flows`).
    key: StateKey,
}

/// An email as an account takes it: trimmed and lower-cased, and one an
/// HTML `type=email` field takes (the WHATWG rule), with a dot in its
/// domain: so every form of the door's takes every account's email.
pub fn email_ok(email: &str) -> Option<String> {
    let e = email.trim().to_ascii_lowercase();
    let (local, domain) = e.split_once('@')?;
    let local_ok = !local.is_empty() && local.bytes().all(|b| b.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&b));
    let label_ok = |l: &str| (1..=63).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && !l.starts_with('-') && !l.ends_with('-');
    let domain_ok = domain.contains('.') && domain.split('.').all(label_ok);
    (local_ok && domain_ok && e.len() <= EMAIL_BYTES_MAX).then_some(e)
}

/// A verified NIP-98 header's event id (checked against its content by
/// the verifier, so the same ask always has it): 64 hex.
fn ask_id(authorization: Option<&str>) -> Option<String> {
    use base64::Engine;
    #[derive(serde::Deserialize)]
    struct Signed {
        id: String,
    }
    let b64 = authorization?.strip_prefix("Nostr ")?.trim();
    let raw = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let s: Signed = serde_json::from_slice(&raw).ok()?;
    (s.id.len() == 64 && s.id.bytes().all(|b| b.is_ascii_hexdigit())).then_some(s.id)
}

fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// A token for a link or a flow: 32 random bytes, hex.
fn token() -> String {
    hex::encode(random_code())
}

/// What an account at `PASSKEYS_MAX` is told.
const FULL: PasskeyError = PasskeyError::Refused("this account holds as many passkeys as it may");
/// What an account whose spent list is full is told (`SPENT_MAX`).
const BUSY: PasskeyError = PasskeyError::Refused("this account signed in many times just now: try again in a few minutes");

/// What a backup key that did not sign is told.
const UNSIGNED: PasskeyError = PasskeyError::Refused("those words are not this account's backup key");

/// The key a browser offers to keep, checked: its public key signed
/// `purpose` for `flow`.
fn offered_key(offered: &Offered, purpose: Purpose, flow: &str, now_s: i64) -> Result<Backup, PasskeyError> {
    let public_key = offered.public_key.as_deref().ok_or(PasskeyError::Refused("no backup key: save your words first"))?;
    let key = backup::public_key_of(public_key).ok_or(PasskeyError::Refused("that is not a backup key"))?;
    if !backup::verify(&key, purpose, flow, &offered.signature) {
        return Err(PasskeyError::Refused("the backup key did not sign this step: start again"));
    }
    Ok(Backup { public_key: public_key.to_ascii_lowercase(), made_at_s: now_s })
}

/// What a flow's token says once it is spent, or past its life.
const GONE: PasskeyError = PasskeyError::Refused("this sign-in expired or was already answered: start again");

/// Spends `flow` for `a`, its proof checked: a flow answers once, kept in
/// its account until its token could no longer open (`FLOW_TTL_S` from its
/// beginning). Only the account's own passkey spends into its list, so a
/// full one holds back that account's next sign-in alone.
fn spend(a: &mut Account, flow: Spent, now_s: i64) -> Result<(), PasskeyError> {
    a.spent.retain(|s| now_s.saturating_sub(s.at_s) < FLOW_TTL_S);
    if a.spent.iter().any(|s| s.id == flow.id) {
        return Err(GONE);
    }
    if a.spent.len() >= SPENT_MAX {
        return Err(BUSY);
    }
    a.spent.push(flow);
    Ok(())
}

/// Whether `a` could keep another passkey now: under `PASSKEYS_MAX`, with
/// room in its spent list for the new passkey's own flow. `keep` decides
/// under the lock; this refuses first, so a device is never asked to make
/// a passkey the door would refuse.
fn add_room(a: &Account, now_s: i64) -> Result<(), PasskeyError> {
    if a.passkeys.len() >= PASSKEYS_MAX {
        return Err(FULL);
    }
    if a.spent.iter().filter(|s| now_s.saturating_sub(s.at_s) < FLOW_TTL_S).count() >= SPENT_MAX {
        return Err(BUSY);
    }
    Ok(())
}

impl Passkeys {
    /// The door's passkeys, on its state's directory; `secret` is the
    /// door's own (its flows are sealed with a key derived from it).
    pub fn new(config: PasskeysConfig, secret: &[u8]) -> Result<Passkeys, PasskeyError> {
        let webauthn = WebauthnBuilder::new(&config.rp_id, &config.origin).map_err(webauthn_error)?.rp_name(&config.rp_name).build().map_err(webauthn_error)?;
        let store = Store::open(&config.state_dir)?;
        Ok(Passkeys { config, webauthn, store, key: StateKey::of_flows(secret) })
    }

    /// `flow`, begun at `now_s`, sealed into its token: the door keeps
    /// nothing of it.
    fn seal(&self, flow: Flow, now_s: i64) -> Result<String, PasskeyError> {
        let sealed = Sealed { id: token(), at_s: now_s, flow };
        // PASSKEYS_MAX passkeys seal well inside it (a host test measures)
        self.key.seal_value(&sealed, FLOW_BYTES_MAX).ok_or(PasskeyError::Refused("this account's passkeys are too many to ask at once"))
    }

    /// The flow a token holds, if this door sealed it within `FLOW_TTL_S`
    /// of `now_s`: what spending it keeps (`spend`), and the flow.
    fn open(&self, token: &str, now_s: i64) -> Result<(Spent, Flow), PasskeyError> {
        let s: Sealed = self.key.open_value(token, FLOW_BYTES_MAX).map_err(|_| GONE)?;
        if !(0..FLOW_TTL_S).contains(&now_s.saturating_sub(s.at_s)) {
            return Err(GONE);
        }
        Ok((Spent { id: s.id, at_s: s.at_s }, s.flow))
    }

    fn account(&self, state: &State, email: &str) -> Result<Account, PasskeyError> {
        let email = email_ok(email).ok_or(PasskeyError::Refused("that is not an email"))?;
        state.by_email(&email).cloned().ok_or(PasskeyError::Refused("no account here has that email: ask for an invite"))
    }

    /// The page that may frame the sign-in page, if any (`PasskeysConfig`).
    pub fn embedded_by(&self) -> Option<&str> {
        self.config.embedded_by.as_deref()
    }

    /// Whether `person` (as a sign-in named them) still has an account
    /// here: a code issued before their removal signs no one in.
    pub fn holds(&self, person: &Person) -> Result<bool, PasskeyError> {
        Ok(self.store.read()?.accounts.iter().any(|a| self.person(a).subject == person.subject))
    }

    fn person(&self, a: &Account) -> Person {
        Person { subject: subject_of(&issuer_of(&self.config.rp_id), &a.id.to_string()), email: a.email.clone() }
    }

    // ---- invites

    /// Makes an invite for `email`, good for `ttl_s`: its link's token (the
    /// door keeps its SHA-256 alone). Refused when `email` has an account.
    /// The operator's (`fragment-identity-door invite`), on the door's own
    /// machine.
    pub fn invite(&self, email: &str, ttl_s: i64, now_s: i64) -> Result<String, PasskeyError> {
        self.store.change(|st| invited(st, email, ttl_s, now_s))
    }

    /// An invite the inviter asked for, at `url` (the door's own for
    /// `INVITES_PATH`) with `body` (`{"email": …}`) and its
    /// `authorization` (NIP-98): checked as the inviter's, fresh, and
    /// answered once (across restarts); then a new email's invite, or
    /// `HasAccount` for an email with one, nothing made.
    pub fn asked_invite(&self, authorization: Option<&str>, url: &str, body: &[u8], now_s: i64) -> Result<Invited, PasskeyError> {
        let not = |why: &str| PasskeyError::NotAsked(why.to_string());
        let inviter = self.config.inviter.as_deref().ok_or_else(|| not("this door takes no asks for invites"))?;
        let signer = fragment_nip98::verify(authorization, "POST", url, body, now_s, ASK_WINDOW_S).map_err(|e| PasskeyError::NotAsked(e.to_string()))?;
        if signer != inviter {
            return Err(not("not signed by this door's inviter"));
        }
        let id = ask_id(authorization).ok_or_else(|| not("not a NIP-98 event"))?;
        match self.store.asked(&id, now_s, 2 * ASK_WINDOW_S, ASKS_MAX) {
            Ok(store::Ask::First) => {}
            Ok(store::Ask::Again) => return Err(not("this ask was answered already")),
            Err(StoreError::Full(_)) => return Err(PasskeyError::Refused("too many invites asked at once: try again in a minute")),
            Err(e) => return Err(e.into()),
        }
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Ask {
            email: String,
            #[serde(default)]
            nonce: Option<String>,
        }
        let ask: Ask = serde_json::from_slice(body).map_err(|_| PasskeyError::Refused("an ask is {\"email\": …, \"nonce\"?: …}"))?;
        if ask.nonce.as_deref().is_some_and(|n| n.len() > NONCE_CHARS_MAX || !n.bytes().all(|b| b.is_ascii_alphanumeric())) {
            return Err(PasskeyError::Refused("a nonce is at most 64 letters and digits"));
        }
        let email = email_ok(&ask.email).ok_or(PasskeyError::Refused("that is not an email"))?;
        // once the home has its owner, the owner alone invites: the
        // owner's own email signs in, and every other gets one answer,
        // account or not. Checked in the change that makes the invite, so
        // none is made after the owner's account withdrew the others.
        self.store.change(|st| match owner(st) {
            Some(owner) if owner.email == email => Ok(Invited::HasAccount),
            Some(_) => Err(OWNERS),
            None => invited(st, &email, INVITE_ASKED_TTL_S, now_s).map(Invited::New),
        })
    }

    /// The email an open invite is for.
    pub fn invite_email(&self, invite: &str, now_s: i64) -> Result<String, PasskeyError> {
        let sha = sha256_hex(invite);
        let st = self.store.read()?;
        st.invites.iter().find(|i| bool::from(i.token_sha256.as_bytes().ct_eq(sha.as_bytes())) && i.expires_at_s > now_s).map(|i| i.email.clone()).ok_or(PasskeyError::Refused("this invite is used, expired, or not this home's"))
    }

    // ---- enrolling: an invite's new account and its first passkey

    pub fn enroll_begin(&self, invite: &str, now_s: i64) -> Result<(String, CreationChallengeResponse), PasskeyError> {
        let email = self.invite_email(invite, now_s)?;
        if self.store.read()?.by_email(&email).is_some() {
            return Err(PasskeyError::Refused("that email already has an account: sign in with its passkey"));
        }
        let account = Uuid::new_v4();
        let (ccr, reg) = self.webauthn.start_passkey_registration(account, &email, &email, None).map_err(webauthn_error)?;
        let flow = self.seal(Flow::Enroll { invite_sha256: sha256_hex(invite), email, account, reg }, now_s)?;
        Ok((flow, ccr))
    }

    /// The new account, made, its one passkey the one just made and its
    /// backup key the one `backup` offers, signed for this flow: both in one
    /// change, or nothing. Its flow is spent with its invite: the same
    /// answer again finds no invite. What it made: the home's owner (its
    /// first account), or one more of its people.
    pub fn enroll_finish(&self, flow: &str, credential: &RegisterPublicKeyCredential, backup: &Offered, now_s: i64) -> Result<Enrolled, PasskeyError> {
        let (_, Flow::Enroll { invite_sha256, email, account, reg }) = self.open(flow, now_s)? else {
            return Err(PasskeyError::Refused("this is not an enrollment: start again"));
        };
        let backup = offered_key(backup, Purpose::Enroll, flow, now_s)?;
        let passkey = self.webauthn.finish_passkey_registration(credential, &reg).map_err(|_| PasskeyError::Refused("that passkey was not made for this enrollment"))?;
        self.store.change(|st| {
            st.prune(now_s);
            // the invite is spent once, and only for an email still without
            // an account: two enrollments racing on one invite make one
            let at = st.invites.iter().position(|i| i.token_sha256 == invite_sha256 && i.email == email).ok_or(PasskeyError::Refused("this invite is used or expired"))?;
            if st.by_email(&email).is_some() {
                return Err(PasskeyError::Refused("that email already has an account"));
            }
            if st.credential_taken(&passkey) {
                return Err(PasskeyError::Refused("that passkey is another account's"));
            }
            if removed(st, &email) {
                return Err(REMOVED);
            }
            st.invites.remove(at);
            st.accounts.push(Account { id: account, email: email.clone(), created_at_s: now_s, passkeys: vec![passkey.clone()], spent: vec![], backup: Some(backup) });
            // the home's first account is its owner: every invite still
            // open was made before it had one, and goes
            let made = if owner(st).map(|o| o.id) == Some(account) { Enrolled::Owner } else { Enrolled::Member };
            Ok((made, st.withdraw_unowned()))
        })
        .map(|(made, withdrawn)| {
            // its id, never its email: the door's log names no one
            match made {
                Enrolled::Owner => eprintln!("identity-door: account {account} enrolled a passkey and a backup key (an invite spent): the home's owner, {withdrawn} other open invites withdrawn"),
                Enrolled::Member => eprintln!("identity-door: account {account} enrolled a passkey and a backup key (an invite spent)"),
            }
            made
        })
    }

    /// Where an enrolled person goes on to (the invite page's Continue).
    /// The owner's setup, at a door whose sign-in another site's page
    /// embeds (`embedded_by`), goes back to that page with the home's
    /// window open there (`#private`, which the platform's shell opens):
    /// the passkey had to be made top-level, here. Everyone else, and every
    /// door no page embeds, goes on to `platform`. The configured embedder
    /// alone, never a page a request names.
    pub fn onward(&self, enrolled: Enrolled, platform: String) -> String {
        match (enrolled, self.embedded_by()) {
            (Enrolled::Owner, Some(embedder)) => format!("{embedder}/{HOME_WINDOW}"),
            _ => platform,
        }
    }

    // ---- signing in for the platform

    pub fn signin_begin(&self, begun: Begun, email: &str, now_s: i64) -> Result<(String, RequestChallengeResponse), PasskeyError> {
        let a = self.account(&self.store.read()?, email)?;
        let (rcr, auth) = self.webauthn.start_passkey_authentication(&a.passkeys).map_err(webauthn_error)?;
        let flow = self.seal(Flow::SignIn { begun, account: a.id, auth }, now_s)?;
        Ok((flow, rcr))
    }

    /// The account's own passkey answered: the person, and the round trip
    /// back to the platform.
    pub fn signin_finish(&self, flow: &str, credential: &PublicKeyCredential, now_s: i64) -> Result<(Begun, Person), PasskeyError> {
        let (spent, Flow::SignIn { begun, account, auth }) = self.open(flow, now_s)? else {
            return Err(PasskeyError::Refused("this is not a sign-in: start again"));
        };
        let (a, _) = self.prove(spent, account, credential, &auth, now_s)?;
        Ok((begun, self.person(&a)))
    }

    /// Checks an assertion of one of `account`'s passkeys, spends its flow
    /// into the account (`spend`), and keeps the passkey's counter, all in
    /// one change of the state: the account as it is now. webauthn-rs
    /// checks the counter against the flow's snapshot of the passkeys; it
    /// is checked again here against the passkey as it is now, since two
    /// flows begun together share a snapshot. The account, and which of its
    /// passkeys answered.
    fn prove(&self, flow: Spent, account: Uuid, credential: &PublicKeyCredential, auth: &PasskeyAuthentication, now_s: i64) -> Result<(Account, CredentialID), PasskeyError> {
        self.prove_then(flow, account, credential, auth, now_s, |_| Ok(()))
    }

    /// `prove`, and `then` changes the account in the same change.
    fn prove_then(&self, flow: Spent, account: Uuid, credential: &PublicKeyCredential, auth: &PasskeyAuthentication, now_s: i64, then: impl FnOnce(&mut Account) -> Result<(), PasskeyError>) -> Result<(Account, CredentialID), PasskeyError> {
        let (a, by, ()) = self.proved(flow, account, credential, auth, now_s, |st| then(st.by_id_mut(account).expect("the account proved in this change")))?;
        Ok((a, by))
    }

    /// `prove`, and `then` changes the whole state in the same change
    /// (the account proved is in it): what it gives, too.
    fn proved<T>(&self, flow: Spent, account: Uuid, credential: &PublicKeyCredential, auth: &PasskeyAuthentication, now_s: i64, then: impl FnOnce(&mut State) -> Result<T, PasskeyError>) -> Result<(Account, CredentialID, T), PasskeyError> {
        let result = self.webauthn.finish_passkey_authentication(credential, auth).map_err(|_| PasskeyError::Refused("that passkey did not answer for this account"))?;
        self.store.change(|st| {
            let a = st.by_id_mut(account).ok_or(PasskeyError::Refused("that account is gone"))?;
            let kept = a.passkeys.iter().find(|p| p.cred_id() == result.cred_id()).ok_or(PasskeyError::Refused("that passkey is no longer this account's"))?;
            let kept = Credential::from(kept.clone()).counter;
            // as WebAuthn says: a counter at 0 on both sides is a passkey
            // that keeps none (a synced one); any other must go forward
            if (result.counter() > 0 || kept > 0) && result.counter() <= kept {
                return Err(PasskeyError::Refused("that passkey's counter went back: it may be a copy"));
            }
            spend(a, flow, now_s)?;
            for p in a.passkeys.iter_mut() {
                p.update_credential(&result);
            }
            let out = then(st)?;
            let a = st.by_id_mut(account).ok_or(PasskeyError::Refused("that account is gone"))?;
            Ok((a.clone(), result.cred_id().clone(), out))
        })
    }

    // ---- another passkey: approved by one of the account's own

    pub fn add_begin(&self, email: &str, now_s: i64) -> Result<(String, RequestChallengeResponse), PasskeyError> {
        let a = self.account(&self.store.read()?, email)?;
        add_room(&a, now_s)?;
        let (rcr, auth) = self.webauthn.start_passkey_authentication(&a.passkeys).map_err(webauthn_error)?;
        Ok((self.seal(Flow::AddProve { account: a.id, auth }, now_s)?, rcr))
    }

    /// The account's own passkey answered: the new passkey's ceremony, its
    /// existing ones excluded (a device makes one per account). Refused
    /// here, before the device makes one, when the door could not keep it
    /// (`add_room`).
    pub fn add_prove(&self, flow: &str, credential: &PublicKeyCredential, now_s: i64) -> Result<(String, CreationChallengeResponse), PasskeyError> {
        let (spent, Flow::AddProve { account, auth }) = self.open(flow, now_s)? else {
            return Err(PasskeyError::Refused("this is not a passkey's approval: start again"));
        };
        let (a, by) = self.prove(spent, account, credential, &auth, now_s)?;
        add_room(&a, now_s)?;
        let exclude = a.passkeys.iter().map(|p| p.cred_id().clone()).collect();
        let (ccr, reg) = self.webauthn.start_passkey_registration(a.id, &a.email, &a.email, Some(exclude)).map_err(webauthn_error)?;
        Ok((self.seal(Flow::AddMake { account: a.id, by, reg }, now_s)?, ccr))
    }

    /// The new passkey, kept: its flow spent into the account with it, so
    /// one approval makes one passkey, and only while the passkey that
    /// approved it is still the account's.
    pub fn add_finish(&self, flow: &str, credential: &RegisterPublicKeyCredential, now_s: i64) -> Result<(), PasskeyError> {
        let (spent, Flow::AddMake { account, by, reg }) = self.open(flow, now_s)? else {
            return Err(PasskeyError::Refused("this is not a new passkey: start again"));
        };
        let passkey = self.webauthn.finish_passkey_registration(credential, &reg).map_err(|_| PasskeyError::Refused("that passkey was not made for this account"))?;
        self.keep(spent, account, &by, passkey, now_s)?;
        eprintln!("identity-door: account {account} added a passkey (approved by its own)");
        Ok(())
    }

    fn keep(&self, flow: Spent, account: Uuid, by: &CredentialID, passkey: Passkey, now_s: i64) -> Result<(), PasskeyError> {
        self.store.change(|st| {
            if st.credential_taken(&passkey) {
                return Err(PasskeyError::Refused("that passkey is already an account's"));
            }
            let a = st.by_id_mut(account).ok_or(PasskeyError::Refused("that account is gone"))?;
            if !a.passkeys.iter().any(|p| p.cred_id() == by) {
                return Err(PasskeyError::Refused("the passkey that approved this is no longer this account's: start again"));
            }
            if a.passkeys.len() >= PASSKEYS_MAX {
                return Err(FULL);
            }
            spend(a, flow, now_s)?;
            a.passkeys.push(passkey);
            Ok(())
        })
    }

    // ---- a lost passkey: the backup key signs for a new one

    /// A new passkey's ceremony for `email`'s account, if it has a backup
    /// key and room in its spent list for the recovery's flow.
    pub fn recover_begin(&self, email: &str, now_s: i64) -> Result<(String, CreationChallengeResponse), PasskeyError> {
        let a = self.account(&self.store.read()?, email)?;
        if a.backup.is_none() {
            return Err(PasskeyError::Refused("this account has no backup key: sign in with a passkey, then save new words"));
        }
        if a.spent.iter().filter(|s| now_s.saturating_sub(s.at_s) < FLOW_TTL_S).count() >= SPENT_MAX {
            return Err(BUSY);
        }
        let (ccr, reg) = self.webauthn.start_passkey_registration(a.id, &a.email, &a.email, None).map_err(webauthn_error)?;
        Ok((self.seal(Flow::Recover { account: a.id, reg }, now_s)?, ccr))
    }

    /// Whether `signature` (hex) is the account's backup key's, signed for
    /// this recovery, before the browser makes its passkey: a device asked
    /// to make one for words the door then refuses could put it in place of
    /// a passkey of its own that worked. The flow is not spent;
    /// `recover_finish` decides, and checks again.
    pub fn recover_check(&self, flow: &str, signature: &str, now_s: i64) -> Result<(), PasskeyError> {
        let (_, Flow::Recover { account, .. }) = self.open(flow, now_s)? else {
            return Err(PasskeyError::Refused("this is not a recovery: start again"));
        };
        let st = self.store.read()?;
        let a = st.accounts.iter().find(|a| a.id == account).ok_or(PasskeyError::Refused("that account is gone"))?;
        let key = a.backup.as_ref().and_then(Backup::key).ok_or(UNSIGNED)?;
        if !backup::verify(&key, Purpose::Recover, flow, signature) {
            return Err(UNSIGNED);
        }
        Ok(())
    }

    /// The new passkey, kept in place of all of the account's, once its
    /// backup key signed for this flow (`signature`, hex): spent into the
    /// account as a sign-in's is, in one change. The backup key stays.
    pub fn recover_finish(&self, flow: &str, credential: &RegisterPublicKeyCredential, signature: &str, now_s: i64) -> Result<(), PasskeyError> {
        let (spent, Flow::Recover { account, reg }) = self.open(flow, now_s)? else {
            return Err(PasskeyError::Refused("this is not a recovery: start again"));
        };
        let passkey = self.webauthn.finish_passkey_registration(credential, &reg).map_err(|_| PasskeyError::Refused("that passkey was not made for this recovery"))?;
        let replaced = self.store.change(|st| {
            if st.accounts.iter().any(|a| a.id != account && a.passkeys.iter().any(|p| p.cred_id() == passkey.cred_id())) {
                return Err(PasskeyError::Refused("that passkey is another account's"));
            }
            let a = st.by_id_mut(account).ok_or(PasskeyError::Refused("that account is gone"))?;
            // checked by the account's backup key as it is in this change:
            // new words saved since the recovery began end it
            let key = a.backup.as_ref().and_then(Backup::key).ok_or(UNSIGNED)?;
            if !backup::verify(&key, Purpose::Recover, flow, signature) {
                return Err(UNSIGNED);
            }
            spend(a, spent, now_s)?;
            Ok(std::mem::replace(&mut a.passkeys, vec![passkey]).len())
        })?;
        eprintln!("identity-door: account {account} recovered by its backup key ({replaced} passkeys replaced by a new one)");
        Ok(())
    }

    // ---- new backup words: approved by one of the account's passkeys

    pub fn replace_begin(&self, email: &str, now_s: i64) -> Result<(String, RequestChallengeResponse), PasskeyError> {
        let a = self.account(&self.store.read()?, email)?;
        if a.spent.iter().filter(|s| now_s.saturating_sub(s.at_s) < FLOW_TTL_S).count() >= SPENT_MAX {
            return Err(BUSY);
        }
        let (rcr, auth) = self.webauthn.start_passkey_authentication(&a.passkeys).map_err(webauthn_error)?;
        Ok((self.seal(Flow::Replace { account: a.id, auth }, now_s)?, rcr))
    }

    /// The account's own passkey answered, and the new key `backup` offers
    /// signed for this flow: the new key kept in place of the old, in the
    /// same change as the passkey's (`prove_then`). The old words recover
    /// nothing from then on.
    pub fn replace_finish(&self, flow: &str, credential: &PublicKeyCredential, backup: &Offered, now_s: i64) -> Result<(), PasskeyError> {
        let (spent, Flow::Replace { account, auth }) = self.open(flow, now_s)? else {
            return Err(PasskeyError::Refused("this is not new backup words' approval: start again"));
        };
        let backup = offered_key(backup, Purpose::Replace, flow, now_s)?;
        self.prove_then(spent, account, credential, &auth, now_s, |a| {
            a.backup = Some(backup);
            Ok(())
        })?;
        eprintln!("identity-door: account {account} saved new backup words (approved by its own passkey)");
        Ok(())
    }

    // ---- the owner's acts: each approved by one of the owner's passkeys

    /// `act`, asked by `email`'s account: its passkey's challenge. Whether
    /// that account is the owner is checked once its passkey has answered,
    /// so the begin says nothing of who owns the home.
    pub fn owner_begin(&self, email: &str, act: Act, now_s: i64) -> Result<(String, RequestChallengeResponse), PasskeyError> {
        let act = match act {
            Act::Invite { invitee } => Act::Invite { invitee: email_ok(&invitee).ok_or(PasskeyError::Refused("whom to invite is not an email"))? },
            Act::People => Act::People,
            remove @ Act::Remove { .. } => remove,
        };
        let a = self.account(&self.store.read()?, email)?;
        if a.spent.iter().filter(|s| now_s.saturating_sub(s.at_s) < FLOW_TTL_S).count() >= SPENT_MAX {
            return Err(BUSY);
        }
        let (rcr, auth) = self.webauthn.start_passkey_authentication(&a.passkeys).map_err(webauthn_error)?;
        Ok((self.seal(Flow::Owner { account: a.id, auth, act }, now_s)?, rcr))
    }

    /// The account's own passkey answered: if it is the home's owner, its
    /// act done in the same change as the passkey's (`proved`). An invite
    /// for an email with an account is refused; the owner's own account is
    /// never removed.
    pub fn owner_finish(&self, flow: &str, credential: &PublicKeyCredential, now_s: i64) -> Result<Done, PasskeyError> {
        let (spent, Flow::Owner { account, auth, act }) = self.open(flow, now_s)? else {
            return Err(PasskeyError::Refused("this is not the home's owner's approval: start again"));
        };
        let (_, _, done) = self.proved(spent, account, credential, &auth, now_s, |st| {
            if owner(st).map(|o| o.id) != Some(account) {
                return Err(NOT_OWNER);
            }
            Ok(match act {
                // someone removed comes back as their own account, to their
                // own passkeys and backup key: an invite would let whoever
                // follows its link be them
                Act::Invite { invitee } if removed(st, &invitee) => {
                    let i = st.left.iter().position(|a| a.email.eq_ignore_ascii_case(&invitee)).expect("removed");
                    let back = st.left.remove(i);
                    let person = self.person(&back);
                    st.accounts.push(back);
                    Done::Back(person)
                }
                Act::Invite { invitee } => Done::Invited(invited(st, &invitee, INVITE_TTL_S, now_s)?),
                Act::People => Done::People(st.accounts.iter().map(|a| Listed { id: a.id, email: a.email.clone(), owner: a.id == account }).collect()),
                Act::Remove { account: gone } => {
                    if gone == account {
                        return Err(PasskeyError::Refused("the home's owner is never removed"));
                    }
                    let i = st.accounts.iter().position(|a| a.id == gone).ok_or(PasskeyError::Refused("they are no longer here: show the people again"))?;
                    let left = st.accounts.remove(i);
                    let person = self.person(&left);
                    st.left.push(left);
                    Done::Removed(person)
                }
            })
        })?;
        // ids, never emails: the door's log names no one
        match &done {
            Done::Invited(_) => eprintln!("identity-door: account {account}, the home's owner, made an invite (approved by its own passkey)"),
            Done::Back(p) => eprintln!("identity-door: account {account}, the home's owner, brought back {} (approved by its own passkey)", p.subject),
            Done::People(_) => {}
            Done::Removed(p) => eprintln!("identity-door: account {account}, the home's owner, removed {} (approved by its own passkey)", p.subject),
        }
        Ok(done)
    }
}

/// What anyone but the home's owner gets for an owner's act, once their
/// passkey has answered.
const NOT_OWNER: PasskeyError = PasskeyError::Refused("only this home's owner invites, lists or removes its people: ask them");

/// What the inviter's ask gets once the home has its owner, for any email
/// but the owner's.
const OWNERS: PasskeyError = PasskeyError::Refused("this home's owner invites its people");

/// What an enrollment made (`Passkeys::enroll_finish`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enrolled {
    /// The home's owner: its first account.
    Owner,
    /// One more of its people.
    Member,
}

/// The embedder's address for its page with the home's window open
/// (the platform's shell, cell/shell/shell.js `PRIVATE_WINDOW`).
const HOME_WINDOW: &str = "#private";

/// The home's owner: its first account (the owner removes others, never
/// their own).
fn owner(st: &State) -> Option<&Account> {
    st.accounts.first()
}

/// What an invite for someone removed gets: the owner brings them back.
const REMOVED: PasskeyError = PasskeyError::Refused("they were removed from this home: its owner brings them back from the door's passkeys page");

/// Whether `email`'s account is among those removed.
fn removed(st: &State, email: &str) -> bool {
    st.left.iter().any(|a| a.email.eq_ignore_ascii_case(email))
}

/// An invite for `email`, good for `ttl_s`, made in `st`: its link's token
/// (the door keeps its SHA-256 alone). Refused when `email` has an account.
fn invited(st: &mut State, email: &str, ttl_s: i64, now_s: i64) -> Result<String, PasskeyError> {
    let email = email_ok(email).ok_or(PasskeyError::Refused("that is not an email"))?;
    if !(60..=INVITE_TTL_MAX_S).contains(&ttl_s) {
        return Err(PasskeyError::Refused("an invite is good for a minute to a week"));
    }
    st.prune(now_s);
    if st.by_email(&email).is_some() {
        return Err(PasskeyError::Refused("that email already has an account: sign in with its passkey"));
    }
    if removed(st, &email) {
        return Err(REMOVED);
    }
    let t = token();
    st.invites.retain(|i| i.email != email);
    let owned = owner(st).is_some();
    st.invites.push(Invite { token_sha256: sha256_hex(&t), email, expires_at_s: now_s + ttl_s, owned });
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use store::Ask;

    /// The door's inviter, and a key that is not it.
    fn inviter() -> fragment_nip98::Keys {
        fragment_nip98::Keys::from_secret_hex(&"11".repeat(32)).unwrap()
    }
    fn stranger() -> fragment_nip98::Keys {
        fragment_nip98::Keys::from_secret_hex(&"22".repeat(32)).unwrap()
    }
    const ASK_URL: &str = "https://home.example.com/__door/passkeys/invites";

    fn clock() -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
    }

    /// An ask for `email`, signed by `by` at `at`, and its body.
    fn ask(by: &fragment_nip98::Keys, email: &str, at: i64) -> (String, Vec<u8>) {
        let body = serde_json::to_vec(&serde_json::json!({ "email": email })).unwrap();
        (by.header("POST", ASK_URL, &body, at), body)
    }

    /// The door's secret, in tests.
    const SECRET: &[u8] = b"a door secret of at least thirty-two bytes, for tests";

    fn door(name: &str) -> (Passkeys, PathBuf) {
        let d = std::env::temp_dir().join(format!("door-passkeys-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = Passkeys::new(PasskeysConfig { rp_id: "home.example.com".into(), origin: Url::parse("https://home.example.com").unwrap(), rp_name: "Fragment".into(), state_dir: d.clone(), inviter: Some(inviter().pubkey_hex().to_string()), embedded_by: None }, SECRET).unwrap();
        (p, d)
    }

    /// The same door, restarted: a new process on the same state and secret.
    fn restarted(p: &Passkeys) -> Passkeys {
        Passkeys::new(p.config.clone(), SECRET).unwrap()
    }

    // Goal: emails are mailboxes, trimmed and lower-cased, each one an
    // HTML `type=email` field takes, so every form of the door's can be
    // sent with it; anything else is refused.
    #[test]
    fn emails_are_mailboxes() {
        assert_eq!(email_ok(" Ada@Example.COM ").as_deref(), Some("ada@example.com"));
        for good in ["a.b+c@example.co.uk", "o'neil@example.com", "x_y@sub-1.example.com", "1@2.io"] {
            assert_eq!(email_ok(good).as_deref(), Some(good), "{good:?}");
        }
        let long_label = format!("a@{}.com", "b".repeat(64));
        let too_long = format!("{}@example.com", "a".repeat(250));
        for bad in ["", "ada", "ada@", "@example.com", "ada@localhost", "ada@example.", "a b@example.com", "a@b@example.com", "\"a,b\"@example.com", "a(b)@example.com", "a,b@example.com", "a@-example.com", "a@example-.com", "a@exa_mple.com", "a@[127.0.0.1]", "a@example..com", "a@.example.com", "a\\b@example.com", &long_label, &too_long] {
            assert_eq!(email_ok(bad), None, "{bad:?}");
        }
    }

    // Goal: an invite opens once for its email, within its life; an
    // invite's link is never kept (only its hash); an email with an account
    // gets none. Replay: a second invite for the same email replaces the
    // first. Restart: a door opened again on the state reads it.
    #[test]
    fn invites_are_one_email_one_life() {
        let (p, d) = door("invites");
        let t = p.invite("bo@example.com", 3600, 1_000).unwrap();
        assert_eq!(p.invite_email(&t, 1_000).unwrap(), "bo@example.com");
        assert!(p.invite_email(&t, 1_000 + 3600).is_err(), "expired at its end");
        assert!(p.invite_email(&"0".repeat(64), 1_000).is_err());
        let state = std::fs::read_to_string(d.join("accounts.json")).unwrap();
        assert!(!state.contains(&t) && state.contains(&sha256_hex(&t)), "the token's hash alone is kept");
        let t2 = p.invite("BO@example.com", 3600, 1_001).unwrap();
        assert!(p.invite_email(&t, 1_001).is_err(), "the newer invite replaces the older");
        let again = restarted(&p);
        assert_eq!(again.invite_email(&t2, 1_002).unwrap(), "bo@example.com");
        assert!(p.invite("x@example.com", 30, 1_000).is_err() && p.invite("x@example.com", INVITE_TTL_MAX_S + 1, 1_000).is_err());
        p.store
            .change(|st| -> Result<(), PasskeyError> {
                st.accounts.push(Account { id: Uuid::new_v4(), email: "cy@example.com".into(), created_at_s: 0, passkeys: vec![], spent: vec![], backup: None });
                Ok(())
            })
            .unwrap();
        assert!(matches!(p.invite("cy@example.com", 3600, 1_000), Err(PasskeyError::Refused(_))), "no invite into an existing account");
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: the inviter's ask makes a new email's invite, good for an hour,
    // and gets an email with an account "sign in", nothing made; no ask
    // that is not the inviter's, fresh and first makes anything. Replay:
    // the same ask twice is answered once. Restart: a door opened again on
    // the same state, its inviter the same, refuses that ask too.
    #[test]
    fn the_home_is_its_first_accounts() {
        let (p, d) = door("owner");
        let now = clock() + 1;
        // invites made before the home has its owner: the inviter's and the operator's
        let (h, body) = ask(&inviter(), "own@example.com", now);
        let Ok(Invited::New(first)) = p.asked_invite(Some(&h), ASK_URL, &body, now) else { panic!("the owner's invite") };
        let (h, body) = ask(&inviter(), "late@example.com", now);
        let Ok(Invited::New(late)) = p.asked_invite(Some(&h), ASK_URL, &body, now) else { panic!("an invite asked for") };
        let operators = p.invite("op@example.com", 3600, now).unwrap();
        let owner = Device::new();
        joined(&p, &owner, &first, "own@example.com", now).unwrap();
        for (t, what) in [(&late, "the inviter's"), (&operators, "the operator's")] {
            assert!(p.enroll_begin(t, now).is_err(), "{what} invite made before the home had its owner is withdrawn");
        }
        assert!(p.store.read().unwrap().invites.is_empty());

        // the owner invites, each approved by its own passkey
        let bo = owner_invite(&p, &owner, "own@example.com", "Bo@Example.com", now).unwrap();
        assert_eq!(p.invite_email(&bo, now).unwrap(), "bo@example.com");
        assert!(p.invite_email(&bo, now + INVITE_TTL_S).is_err(), "good for its time, no more");
        let bos = Device::new();
        joined(&p, &bos, &bo, "bo@example.com", now).unwrap();
        assert_eq!(p.store.read().unwrap().accounts.len(), 2, "the second account: the owner's invite, nothing withdrawn by it");
        assert!(owner_invite(&p, &owner, "own@example.com", "bo@example.com", now).is_err(), "no invite into an account");

        // no one else invites: another account, by its own passkey or the owner's email
        let (flow, options) = p.owner_begin("bo@example.com", Act::Invite { invitee: "cy@example.com".into() }, now).expect("the begin says nothing of who owns the home: any account is asked for its passkey");
        let refused = p.owner_finish(&flow, &bos.get(&options), now).unwrap_err();
        assert_eq!(refused.to_string(), NOT_OWNER.to_string(), "an account not the owner's, refused once its passkey answered");
        assert!(owner_invite(&p, &bos, "own@example.com", "cy@example.com", now).is_err(), "the owner's email, another's passkey");
        assert!(owner_invite(&p, &owner, "nobody@example.com", "cy@example.com", now).is_err(), "no account");
        assert!(!p.store.read().unwrap().invites.iter().any(|i| i.email == "cy@example.com"), "none of those made one");

        // an approval answers once, and only for an invite
        let (flow, options) = p.owner_begin("own@example.com", Act::Invite { invitee: "cy@example.com".into() }, now).unwrap();
        let answer = owner.get(&options);
        p.owner_finish(&flow, &answer, now).unwrap();
        assert!(p.owner_finish(&flow, &answer, now).is_err(), "a replay");
        let (other, options) = p.replace_begin("own@example.com", now).unwrap();
        assert!(matches!(p.owner_finish(&other, &owner.get(&options), now), Err(PasskeyError::Refused(_))), "another flow's approval");
        assert!(p.owner_begin("own@example.com", Act::Invite { invitee: "not an email".into() }, now).is_err());

        // a restart: the owner is the state's
        let again = restarted(&p);
        assert!(owner_invite(&again, &owner, "own@example.com", "dee@example.com", now).is_ok());
        assert!(owner_invite(&again, &bos, "bo@example.com", "eve@example.com", now).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: the owner, and no one else, sees the home's people and
    // removes anyone but themselves; someone removed signs in no more, and
    // comes back only as themselves. Valid: a removal ends the account's
    // passkeys, a sign-in of theirs under way, and a code issued to them
    // before; the owner's invite brings back the same account, which its
    // person signs in to with their own passkey or backup words. Invalid:
    // a non-owner's acts; the owner's own removal; no invite (the owner's
    // link, the operator's) makes a new account under a removed email, so
    // neither the owner nor anyone else gets in as them. Replay: an older
    // list's Remove takes the same person, never another. Restart: those
    // removed are kept.
    #[test]
    fn the_owner_removes_anyone_but_themselves() {
        let (p, d) = door("removes");
        let now = clock() + 1;
        let (owner, bo, cy) = (Device::new(), Device::new(), Device::new());
        enroll(&p, &owner, "own@example.com", now);
        for (device, email) in [(&bo, "bo@example.com"), (&cy, "cy@example.com")] {
            let t = owner_invite(&p, &owner, "own@example.com", email, now).unwrap();
            joined(&p, device, &t, email, now).unwrap();
        }
        // the owner sees the home's people, themselves first; no one else does
        let Done::People(listed) = owner_act(&p, &owner, "own@example.com", Act::People, now).unwrap() else { panic!("the home's people") };
        assert_eq!(listed.iter().map(|l| (l.email.as_str(), l.owner)).collect::<Vec<_>>(), [("own@example.com", true), ("bo@example.com", false), ("cy@example.com", false)]);
        assert_eq!(owner_act(&p, &bo, "bo@example.com", Act::People, now).unwrap_err().to_string(), NOT_OWNER.to_string());
        let seen = |email: &str| listed.iter().find(|l| l.email == email).map(|l| Act::Remove { account: l.id }).unwrap();

        // someone else removes no one, and the owner is never removed
        assert_eq!(owner_act(&p, &bo, "bo@example.com", seen("cy@example.com"), now).unwrap_err().to_string(), NOT_OWNER.to_string());
        assert!(matches!(owner_act(&p, &owner, "own@example.com", seen("own@example.com"), now), Err(PasskeyError::Refused(_))), "the owner's own account");
        let nobody = Act::Remove { account: Uuid::new_v4() };
        assert!(matches!(owner_act(&p, &owner, "own@example.com", nobody, now), Err(PasskeyError::Refused(_))), "no one here");
        assert_eq!(p.store.read().unwrap().accounts.len(), 3, "none of those removed anyone");

        // the owner removes bo: their passkeys sign in no more; a flow of
        // theirs begun before answers nothing, and a code issued to them
        // before is no longer theirs to exchange (`holds`)
        let signed = sign_in(&p, &bo, "bo@example.com", now).unwrap();
        assert!(p.holds(&signed).unwrap());
        let (theirs, options) = p.signin_begin(begun(), "bo@example.com", now).unwrap();
        let Done::Removed(gone) = owner_act(&p, &owner, "own@example.com", seen("bo@example.com"), now).unwrap() else { panic!("removed") };
        assert_eq!(gone, signed, "the person their sign-ins named");
        assert!(!p.holds(&signed).unwrap(), "their code, issued before, signs no one in");
        assert!(p.signin_finish(&theirs, &bo.get(&options), now).is_err(), "a sign-in begun before");
        assert!(sign_in(&p, &bo, "bo@example.com", now).is_err(), "they sign in no more");
        assert!(recover(&p, &Device::new(), "bo@example.com", &words_for("bo@example.com"), now).is_err(), "nor by their backup words");
        let Done::People(after) = owner_act(&p, &owner, "own@example.com", Act::People, now).unwrap() else { panic!("the home's people") };
        assert_eq!(after.iter().map(|l| l.email.as_str()).collect::<Vec<_>>(), ["own@example.com", "cy@example.com"], "the others as they were, the owner first");
        assert!(sign_in(&p, &cy, "cy@example.com", now).is_ok() && sign_in(&p, &owner, "own@example.com", now).is_ok());

        // no invite makes a new account under their email: not the
        // operator's, and the owner's brings back theirs, no link given
        assert_eq!(p.invite("bo@example.com", 3600, now).unwrap_err().to_string(), REMOVED.to_string(), "the operator's");
        let Done::Back(back) = owner_act(&p, &owner, "own@example.com", Act::Invite { invitee: "BO@example.com".into() }, now + 1).unwrap() else { panic!("brought back") };
        assert_eq!(back, signed, "the same person, not a second under their email");
        assert!(p.store.read().unwrap().left.is_empty() && p.store.read().unwrap().invites.is_empty(), "back, and no invite made");
        // so only they get in as them: by their own passkey, or their own
        // words; not by the owner's passkey, nor others' words
        let (flow, options) = p.signin_begin(begun(), "bo@example.com", now + 1).unwrap();
        assert!(p.signin_finish(&flow, &owner.get(&options), now + 1).is_err(), "the owner's passkey is not theirs");
        assert!(recover(&p, &Device::new(), "bo@example.com", &words_for("own@example.com"), now + 1).is_err(), "nor the owner's words");
        assert_eq!(sign_in(&p, &bo, "bo@example.com", now + 1).unwrap(), signed, "their own passkey: the same person");
        let phone = Device::new();
        recover(&p, &phone, "bo@example.com", &words_for("bo@example.com"), now + 1).unwrap();
        assert_eq!(sign_in(&p, &phone, "bo@example.com", now + 1).unwrap(), signed, "their own words: the same person");
        // an older list's Remove takes the same person again, never another
        let Done::Removed(again) = owner_act(&p, &owner, "own@example.com", seen("bo@example.com"), now + 1).unwrap() else { panic!("removed") };
        assert_eq!(again, signed);

        // those removed are kept across a restart, and come back after one
        let again = restarted(&p);
        let st = again.store.read().unwrap();
        assert_eq!(st.accounts.iter().map(|a| a.email.as_str()).collect::<Vec<_>>(), ["own@example.com", "cy@example.com"]);
        assert_eq!(st.left.iter().map(|a| a.email.as_str()).collect::<Vec<_>>(), ["bo@example.com"], "kept across a restart");
        assert!(matches!(owner_act(&again, &owner, "own@example.com", Act::Invite { invitee: "bo@example.com".into() }, now + 2), Ok(Done::Back(_))));
        assert_eq!(sign_in(&again, &phone, "bo@example.com", now + 2).unwrap(), signed);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn asked_invites_are_the_inviters_alone() {
        let (p, d) = door("asked");
        let now = clock() + 1;
        let (h, body) = ask(&inviter(), "Fay@Example.com", now);
        let Ok(Invited::New(t)) = p.asked_invite(Some(&h), ASK_URL, &body, now) else { panic!("a new email's invite") };
        assert_eq!(p.invite_email(&t, now).unwrap(), "fay@example.com");
        assert!(p.invite_email(&t, now + INVITE_ASKED_TTL_S).is_err(), "an hour, no more");
        assert!(matches!(p.asked_invite(Some(&h), ASK_URL, &body, now), Err(PasskeyError::NotAsked(_))), "a replay");
        let nonced = br#"{"email":"fay@example.com","nonce":"0a1b2c"}"#;
        let h = inviter().header("POST", ASK_URL, nonced, now);
        assert!(matches!(p.asked_invite(Some(&h), ASK_URL, nonced, now), Ok(Invited::New(_))), "the same second, another nonce: another ask");
        let long = format!(r#"{{"email":"fay@example.com","nonce":"{}"}}"#, "a".repeat(NONCE_CHARS_MAX + 1));
        let h = inviter().header("POST", ASK_URL, long.as_bytes(), now);
        assert!(matches!(p.asked_invite(Some(&h), ASK_URL, long.as_bytes(), now), Err(PasskeyError::Refused(_))), "a nonce too long");

        // a restart: the asks answered are the state's, not the process's
        let (h, body) = ask(&inviter(), "kai@example.com", now);
        assert!(matches!(p.asked_invite(Some(&h), ASK_URL, &body, now), Ok(Invited::New(_))));
        let again = restarted(&p);
        assert!(matches!(again.asked_invite(Some(&h), ASK_URL, &body, now + 5), Err(PasskeyError::NotAsked(_))), "a replay after a restart");

        // the home has its owner (its first account): the owner alone invites
        for email in ["gil@example.com", "lee@example.com"] {
            p.store
                .change(|st| -> Result<(), PasskeyError> {
                    st.accounts.push(Account { id: Uuid::new_v4(), email: email.into(), created_at_s: 0, passkeys: vec![], spent: vec![], backup: None });
                    Ok(())
                })
                .unwrap();
        }
        let (h, body) = ask(&inviter(), "gil@example.com", now);
        assert_eq!(p.asked_invite(Some(&h), ASK_URL, &body, now).unwrap(), Invited::HasAccount, "the owner's own email: sign in");
        let (h, body) = ask(&inviter(), "lee@example.com", now);
        let theirs = p.asked_invite(Some(&h), ASK_URL, &body, now).unwrap_err();
        let (h, body) = ask(&inviter(), "mo@example.com", now);
        let new = p.asked_invite(Some(&h), ASK_URL, &body, now).unwrap_err();
        assert!(matches!(new, PasskeyError::Refused(_)), "a new email is the owner's to invite");
        assert_eq!(theirs.to_string(), new.to_string(), "another's account and no account: one answer");
        let st = p.store.read().unwrap();
        assert!(!st.invites.iter().any(|i| ["gil@example.com", "mo@example.com"].contains(&i.email.as_str())), "no invite into an account, and none past the owner");

        let refused = |h: Option<&str>, url: &str, body: &[u8]| matches!(p.asked_invite(h, url, body, now), Err(PasskeyError::NotAsked(_)));
        let (h, body) = ask(&stranger(), "hal@example.com", now);
        assert!(refused(Some(&h), ASK_URL, &body), "another key");
        let (h, body) = ask(&inviter(), "hal@example.com", now - ASK_WINDOW_S - 1);
        assert!(refused(Some(&h), ASK_URL, &body), "stale");
        let (h, body) = ask(&inviter(), "hal@example.com", now);
        assert!(refused(Some(&h), "https://home.example.com/__door/passkeys/other", &body), "another URL");
        assert!(refused(Some(&h), ASK_URL, br#"{"email":"ivy@example.com"}"#), "another body");
        assert!(refused(None, ASK_URL, &body), "unsigned");
        let bad = br#"{"email":"hal@example.com","more":1}"#;
        let h2 = inviter().header("POST", ASK_URL, bad, now);
        assert!(matches!(p.asked_invite(Some(&h2), ASK_URL, bad, now), Err(PasskeyError::Refused(_))), "an ask is its email alone");
        assert!(!p.store.read().unwrap().invites.iter().any(|i| i.email.starts_with("hal") || i.email.starts_with("ivy")), "none of those made one");

        let mut no_inviter = p.config.clone();
        no_inviter.inviter = None;
        let q = Passkeys::new(no_inviter, SECRET).unwrap();
        let (h, body) = ask(&inviter(), "jo@example.com", clock() + 1);
        assert!(matches!(q.asked_invite(Some(&h), ASK_URL, &body, clock() + 1), Err(PasskeyError::NotAsked(_))), "a door with no inviter takes no asks");
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: the asks remembered are bounded, and forgotten once their
    // replay could no longer pass the clock.
    #[test]
    fn asks_remembered_are_bounded() {
        let (p, d) = door("asks-bounded");
        let now = clock() + 1;
        for i in 0..ASKS_MAX {
            assert_eq!(p.store.asked(&format!("{i:064x}"), now, 2 * ASK_WINDOW_S, ASKS_MAX).unwrap(), Ask::First);
        }
        assert_eq!(p.store.asked(&format!("{:064x}", 7), now, 2 * ASK_WINDOW_S, ASKS_MAX).unwrap(), Ask::Again);
        assert!(matches!(p.store.asked(&"f".repeat(64), now, 2 * ASK_WINDOW_S, ASKS_MAX), Err(StoreError::Full(_))), "full");
        assert_eq!(p.store.asked(&"f".repeat(64), now + 2 * ASK_WINDOW_S + 1, 2 * ASK_WINDOW_S, ASKS_MAX).unwrap(), Ask::First, "the old ones forgotten");
        let mode = std::os::unix::fs::MetadataExt::mode(&std::fs::metadata(d.join("asks.json")).unwrap());
        assert_eq!(mode & 0o777, 0o600, "owner-only, as the accounts");
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: a flow of one kind does not answer another's step; a
    // credential the flow never asked for makes nothing, and spends
    // nothing; a token opens only as this door sealed it, within its life.
    #[test]
    fn flows_open_only_as_sealed() {
        let (p, d) = door("flows");
        enroll(&p, &Device::new(), "cal@example.com", 1_000);
        let (signing_in, _) = p.signin_begin(begun(), "cal@example.com", 1_000).unwrap();
        let t = p.invite("dee@example.com", 3600, 1_000).unwrap();
        let (flow, ccr) = p.enroll_begin(&t, 1_000).unwrap();
        assert_eq!(ccr.public_key.rp.id, "home.example.com");
        assert!(matches!(p.enroll_finish(&signing_in, &dummy_registration(), &offer(&words_for("dee@example.com"), Purpose::Enroll, &signing_in), 1_000), Err(PasskeyError::Refused(_))), "a sign-in's flow is no enrollment's");
        assert!(matches!(p.add_finish(&flow, &dummy_registration(), 1_000), Err(PasskeyError::Refused(_))), "an enrollment's flow is no new passkey's");
        assert!(matches!(p.enroll_finish(&flow, &dummy_registration(), &offer(&words_for("dee@example.com"), Purpose::Enroll, &flow), 1_000), Err(PasskeyError::Refused(_))), "a credential this enrollment never asked for");
        assert_eq!(p.store.read().unwrap().accounts.len(), 1, "nothing made");
        assert!(p.invite_email(&t, 1_000).is_ok(), "and the invite is not spent");
        assert!(p.open(&flow, 1_000 + FLOW_TTL_S - 1).is_ok());
        assert!(p.open(&flow, 1_000 + FLOW_TTL_S).is_err(), "past its life");
        assert!(p.open(&flow, 999).is_err(), "from the future");
        let other = Passkeys::new(p.config.clone(), b"another door's secret, thirty-two bytes or more").unwrap();
        assert!(other.open(&flow, 1_000).is_err(), "another door's secret");
        let (body, tag) = flow.split_once('.').unwrap();
        let t2 = p.invite("eve@example.com", 3600, 1_000).unwrap();
        let (flow2, _) = p.enroll_begin(&t2, 1_000).unwrap();
        assert!(p.open(&format!("{}.{tag}", flow2.split_once('.').unwrap().0), 1_000).is_err(), "another flow under this one's tag");
        assert!(p.open(&format!("{body}x.{tag}"), 1_000).is_err());
        assert!(p.open(&"a".repeat(FLOW_BYTES_MAX + 1), 1_000).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: a ceremony begun costs the door nothing: anyone may begin as
    // many sign-ins and approvals as they like, and no one's is refused
    // for it.
    #[test]
    fn flows_begun_are_never_kept() {
        let (p, d) = door("begun");
        let phone = Device::new();
        enroll(&p, &phone, "fox@example.com", 1_000);
        let before = std::fs::read(d.join("accounts.json")).unwrap();
        for _ in 0..1_000 {
            p.signin_begin(begun(), "fox@example.com", 1_000).unwrap();
            p.add_begin("fox@example.com", 1_000).unwrap();
        }
        assert_eq!(std::fs::read(d.join("accounts.json")).unwrap(), before, "nothing written for them");
        assert!(sign_in(&p, &phone, "fox@example.com", 1_001).is_ok(), "and the person signs in");
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: a sign-in, or another passkey, is refused for an email with no
    // account.
    #[test]
    fn strangers_get_no_challenge() {
        let (p, d) = door("strangers");
        assert!(matches!(p.signin_begin(begun(), "nobody@example.com", 0), Err(PasskeyError::Refused(_))));
        assert!(matches!(p.add_begin("nobody@example.com", 0), Err(PasskeyError::Refused(_))));
        assert!(matches!(p.signin_begin(begun(), "not an email", 0), Err(PasskeyError::Refused(_))));
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: an invite makes one account. Valid: its passkey signs the
    // person in. Replay: the same answer again makes nothing, nor does a
    // second enrollment begun on the same invite. Restart: the account is
    // there for a door opened again.
    #[test]
    fn an_invite_makes_one_account() {
        let (p, d) = door("one-account");
        let phone = Device::new();
        let t = p.invite("gia@example.com", 3600, 1_000).unwrap();
        let (flow, options) = p.enroll_begin(&t, 1_000).unwrap();
        let (other, other_options) = p.enroll_begin(&t, 1_000).unwrap();
        let made = phone.create(&options);
        let words = words_for("gia@example.com");
        p.enroll_finish(&flow, &made, &offer(&words, Purpose::Enroll, &flow), 1_000).unwrap();
        assert!(matches!(p.enroll_finish(&flow, &made, &offer(&words, Purpose::Enroll, &flow), 1_001), Err(PasskeyError::Refused(_))), "a replay");
        assert!(matches!(p.enroll_finish(&other, &Device::new().create(&other_options), &offer(&words, Purpose::Enroll, &other), 1_001), Err(PasskeyError::Refused(_))), "the invite is spent");
        assert!(p.invite_email(&t, 1_001).is_err());
        let again = restarted(&p);
        let st = again.store.read().unwrap();
        assert_eq!((st.accounts.len(), st.accounts[0].passkeys.len()), (1, 1));
        assert_eq!(sign_in(&again, &phone, "gia@example.com", 1_002).unwrap().email, "gia@example.com");
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: the flows an account answered are its own to fill. Past
    // `SPENT_MAX` sign-ins within `FLOW_TTL_S`, that account's next one
    // waits, and another account's is not held back; once the oldest
    // could no longer open, it signs in again; the list stays bounded.
    #[test]
    fn spent_flows_are_each_accounts_own() {
        let (p, d) = door("spent");
        let (mine, theirs) = (Device::new(), Device::new());
        enroll(&p, &mine, "hal@example.com", 1_000);
        enroll(&p, &theirs, "ida@example.com", 1_000);
        for i in 0..SPENT_MAX as i64 {
            sign_in(&p, &mine, "hal@example.com", 1_000 + i).unwrap();
        }
        let full = sign_in(&p, &mine, "hal@example.com", 1_100);
        assert!(matches!(full, Err(PasskeyError::Refused(why)) if why.contains("try again")), "{full:?}");
        assert!(sign_in(&p, &theirs, "ida@example.com", 1_100).is_ok(), "another account's sign-in is not held back");
        assert!(sign_in(&p, &mine, "hal@example.com", 1_000 + FLOW_TTL_S).is_ok(), "the oldest gone, the next one signs in");
        assert!(p.store.read().unwrap().by_email("hal@example.com").unwrap().spent.len() <= SPENT_MAX);
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: each ceremony's flow answers once. Valid: the person's own
    // passkey signs them in. Invalid: another device's answer is refused,
    // and spends nothing. Replay: the same flow and answer again is
    // refused. Restart: a flow begun before the door restarts finishes
    // after it, and one answered before it is refused after it too.
    #[test]
    fn a_flow_answers_once_across_restarts() {
        let (p, d) = door("once");
        let (phone, stranger) = (Device::new(), Device::new());
        enroll(&p, &phone, "gus@example.com", 1_000);
        assert_eq!(sign_in(&p, &phone, "gus@example.com", 1_001).unwrap().email, "gus@example.com");

        let (flow, options) = p.signin_begin(begun(), "gus@example.com", 1_002).unwrap();
        assert!(matches!(p.signin_finish(&flow, &stranger.get(&options), 1_002), Err(PasskeyError::Refused(_))), "a device not the account's");
        let answer = phone.get(&options);
        assert!(p.signin_finish(&flow, &answer, 1_002).is_ok(), "the refusal spent nothing");
        assert!(matches!(p.signin_finish(&flow, &answer, 1_003), Err(PasskeyError::Refused(_))), "a replay");

        let (before, options) = p.signin_begin(begun(), "gus@example.com", 1_004).unwrap();
        let again = restarted(&p);
        assert!(matches!(again.signin_finish(&flow, &answer, 1_005), Err(PasskeyError::Refused(_))), "a replay after a restart");
        assert!(again.signin_finish(&before, &phone.get(&options), 1_005).is_ok(), "a flow begun before the restart finishes after it");
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: another passkey comes only by the account's own. Valid: one of
    // its passkeys approves the next device's, which then signs the same
    // person in. Invalid: a device not the account's approves nothing.
    // Replay: an approval answers once, and makes one passkey. An account
    // at `PASSKEYS_MAX` adds no more, and its sign-in's flow seals well
    // within `FLOW_BYTES_MAX` even when each has the longest credential id
    // WebAuthn allows. Restart: the passkeys added sign in after it.
    #[test]
    fn another_passkey_comes_by_the_accounts_own() {
        let (p, d) = door("add");
        let phone = Device::new();
        enroll(&p, &phone, "hu@example.com", 1_000);

        let (flow, options) = p.add_begin("hu@example.com", 1_001).unwrap();
        assert!(matches!(p.add_prove(&flow, &Device::new().get(&options), 1_001), Err(PasskeyError::Refused(_))), "a device not the account's");
        let proof = phone.get(&options);
        let (made, options) = p.add_prove(&flow, &proof, 1_001).unwrap();
        assert!(matches!(p.add_prove(&flow, &proof, 1_001), Err(PasskeyError::Refused(_))), "an approval answers once");
        let laptop = Device::new();
        p.add_finish(&made, &laptop.create(&options), 1_001).unwrap();
        assert!(matches!(p.add_finish(&made, &Device::new().create(&options), 1_001), Err(PasskeyError::Refused(_))), "and makes one passkey");
        assert_eq!(sign_in(&p, &laptop, "hu@example.com", 1_002).unwrap().email, "hu@example.com");

        // one add every 100 s, as a person's devices come: no flow
        // spent here holds back the next, so the limit is what refuses;
        // the last two race, and the door keeps only the one it has room
        // for
        let mut devices = vec![phone, laptop];
        let mut now = 1_100;
        while devices.len() < PASSKEYS_MAX - 1 {
            let next = Device::long();
            let (flow, options) = p.add_begin("hu@example.com", now).unwrap();
            let (made, options) = p.add_prove(&flow, &devices[0].get(&options), now).unwrap();
            p.add_finish(&made, &next.create(&options), now).unwrap();
            devices.push(next);
            now += 100;
        }
        let (one, options) = p.add_begin("hu@example.com", now).unwrap();
        let (one, one_options) = p.add_prove(&one, &devices[0].get(&options), now).unwrap();
        let (other, options) = p.add_begin("hu@example.com", now).unwrap();
        let (other, other_options) = p.add_prove(&other, &devices[0].get(&options), now).unwrap();
        let next = Device::long();
        p.add_finish(&one, &next.create(&one_options), now).unwrap();
        devices.push(next);
        let raced = p.add_finish(&other, &Device::new().create(&other_options), now);
        assert!(matches!(raced, Err(PasskeyError::Refused(why)) if why.contains("as many passkeys")), "the race's loser, at PASSKEYS_MAX: {raced:?}");
        now += 100;
        let past = p.add_begin("hu@example.com", now);
        assert!(matches!(past, Err(PasskeyError::Refused(why)) if why.contains("as many passkeys")), "past PASSKEYS_MAX, before any passkey is asked: {past:?}");

        let (flow, _) = p.signin_begin(begun(), "hu@example.com", now).unwrap();
        assert!(flow.len() < FLOW_BYTES_MAX * 9 / 10, "a sign-in's flow for PASSKEYS_MAX passkeys: {} bytes", flow.len());
        eprintln!("a sign-in's flow for {PASSKEYS_MAX} passkeys, {} of them with 1023-byte ids: {} bytes", PASSKEYS_MAX - 2, flow.len());
        let again = restarted(&p);
        assert_eq!(again.store.read().unwrap().by_email("hu@example.com").unwrap().passkeys.len(), PASSKEYS_MAX);
        assert!(sign_in(&again, devices.last().unwrap(), "hu@example.com", now + 1).is_ok(), "a passkey added signs in after a restart");
        eprintln!("accounts.json, one such account: {} bytes", std::fs::metadata(d.join("accounts.json")).unwrap().len());
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: an account is made with its backup key, in one change. Valid:
    // the key the browser offers, signed for this enrollment, is kept, its
    // public key alone. Invalid: no key, another key's signature, one for
    // another purpose or another flow: nothing is made and the invite
    // still works. Restart: the key is there after it.
    #[test]
    fn an_account_is_made_with_its_backup_key() {
        let (p, d) = door("enroll-backup");
        let phone = Device::new();
        let words = words_for("kai@example.com");
        let t = p.invite("kai@example.com", 3600, 1_000).unwrap();
        let (flow, options) = p.enroll_begin(&t, 1_000).unwrap();
        let made = phone.create(&options);
        let (other, _) = p.enroll_begin(&t, 1_000).unwrap();
        let mut stranger = offer(&words, Purpose::Enroll, &flow);
        stranger.signature = offer(&words_for("x@example.com"), Purpose::Enroll, &flow).signature;
        for (bad, why) in [
            (Offered { public_key: None, ..offer(&words, Purpose::Enroll, &flow) }, "no key"),
            (stranger, "another key's signature"),
            (offer(&words, Purpose::Recover, &flow), "another purpose"),
            (offer(&words, Purpose::Enroll, &other), "another flow"),
            (Offered { public_key: Some("ab".into()), ..offer(&words, Purpose::Enroll, &flow) }, "not a key"),
        ] {
            assert!(matches!(p.enroll_finish(&flow, &made, &bad, 1_000), Err(PasskeyError::Refused(_))), "{why}");
        }
        assert!(p.store.read().unwrap().accounts.is_empty(), "nothing made");
        assert_eq!(p.invite_email(&t, 1_000).unwrap(), "kai@example.com", "and the invite still works");
        p.enroll_finish(&flow, &made, &offer(&words, Purpose::Enroll, &flow), 1_000).unwrap();
        let kept = restarted(&p).store.read().unwrap().by_email("kai@example.com").unwrap().backup.clone().unwrap();
        assert_eq!(kept, Backup { public_key: backup::public_hex(&backup::key_of(&words).unwrap()), made_at_s: 1_000 });
        let file = std::fs::read_to_string(d.join("accounts.json")).unwrap();
        assert!(!file.contains(words.split(' ').next().unwrap()), "no word is kept");
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: a lost passkey comes back by the backup key alone. Valid: the
    // words sign for a new passkey, which replaces all of the account's, so
    // the lost devices sign no one in and the new one does; the backup
    // key stays. Invalid: other words, or a signature for another flow,
    // change nothing; an account with no backup key has no recovery.
    // Replay: the same recovery again is refused. Restart: one begun
    // before it finishes after it.
    #[test]
    fn the_backup_key_recovers_a_lost_passkey() {
        let (p, d) = door("recover");
        let (phone, laptop, spare) = (Device::new(), Device::new(), Device::new());
        let email = "lea@example.com";
        let words = words_for(email);
        enroll(&p, &phone, email, 1_000);
        let (flow, options) = p.add_begin(email, 1_001).unwrap();
        let (made, options) = p.add_prove(&flow, &phone.get(&options), 1_001).unwrap();
        p.add_finish(&made, &laptop.create(&options), 1_001).unwrap();

        let (flow, options) = p.recover_begin(email, 1_002).unwrap();
        let answer = spare.create(&options);
        let wrong = offer(&words_for("not-lea@example.com"), Purpose::Recover, &flow).signature;
        assert!(matches!(p.recover_finish(&flow, &answer, &wrong, 1_002), Err(PasskeyError::Refused(why)) if why.contains("backup key")), "other words");
        let (elsewhere, _) = p.recover_begin(email, 1_002).unwrap();
        let misplaced = offer(&words, Purpose::Recover, &elsewhere).signature;
        assert!(matches!(p.recover_finish(&flow, &answer, &misplaced, 1_002), Err(PasskeyError::Refused(_))), "signed for another flow");
        let purpose = offer(&words, Purpose::Replace, &flow).signature;
        assert!(matches!(p.recover_finish(&flow, &answer, &purpose, 1_002), Err(PasskeyError::Refused(_))), "signed for another purpose");
        // the check before the device makes a passkey refuses the same, and
        // takes the right words without spending the flow
        for (bad, why) in [(&wrong, "other words"), (&misplaced, "another flow"), (&purpose, "another purpose")] {
            assert!(matches!(p.recover_check(&flow, bad, 1_002), Err(PasskeyError::Refused(_))), "checked: {why}");
        }
        let right = offer(&words, Purpose::Recover, &elsewhere).signature;
        p.recover_check(&elsewhere, &right, 1_002).unwrap();
        p.recover_check(&elsewhere, &right, 1_002).unwrap();
        assert!(matches!(p.recover_check(&elsewhere, &right, 1_002 + FLOW_TTL_S), Err(PasskeyError::Refused(_))), "checked: a flow past its life");
        assert!(sign_in(&p, &phone, email, 1_003).is_ok(), "a refused recovery changes nothing");

        // approvals the lost phone gave before the recovery, finished after it
        let (flow, options) = p.add_begin(email, 1_004).unwrap();
        let (approved, approved_options) = p.add_prove(&flow, &phone.get(&options), 1_004).unwrap();
        let (renewal, options) = p.replace_begin(email, 1_004).unwrap();
        let renewal_proof = phone.get(&options);
        let (before, before_options) = p.recover_begin(email, 1_004).unwrap();
        let again = restarted(&p);
        let signed = offer(&words, Purpose::Recover, &before).signature;
        again.recover_check(&before, &signed, 1_005).unwrap();
        let answer = spare.create(&before_options);
        again.recover_finish(&before, &answer, &signed, 1_005).unwrap();
        assert!(matches!(again.recover_finish(&before, &answer, &signed, 1_005), Err(PasskeyError::Refused(_))), "a replay");
        assert!(sign_in(&again, &phone, email, 1_006).is_err(), "the lost phone signs no one in");
        assert!(sign_in(&again, &laptop, email, 1_006).is_err(), "nor the lost laptop");
        let late = again.add_finish(&approved, &Device::new().create(&approved_options), 1_006);
        assert!(matches!(late, Err(PasskeyError::Refused(why)) if why.contains("no longer")), "nor adds a passkey by an approval it gave before: {late:?}");
        let late = again.replace_finish(&renewal, &renewal_proof, &offer(&words_for("thief"), Purpose::Replace, &renewal), 1_006);
        assert!(matches!(late, Err(PasskeyError::Refused(why)) if why.contains("no longer")), "nor saves new words by one: {late:?}");
        assert_eq!(sign_in(&again, &spare, email, 1_006).unwrap().email, email, "the new passkey signs the person in");
        let a = again.store.read().unwrap().by_email(email).unwrap().clone();
        assert_eq!((a.passkeys.len(), a.backup.map(|b| b.made_at_s)), (1, Some(1_000)), "one passkey, the same backup key");
        assert!(recover(&again, &Device::new(), email, &words, 1_007).is_ok(), "the words recover again");

        again
            .store
            .change(|st| -> Result<(), PasskeyError> {
                st.by_email_mut(email).unwrap().backup = None;
                Ok(())
            })
            .unwrap();
        assert!(matches!(again.recover_begin(email, 1_008), Err(PasskeyError::Refused(why)) if why.contains("no backup key")), "an account with none");
        assert!(matches!(again.recover_begin("nobody@example.com", 1_008), Err(PasskeyError::Refused(_))));
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: new backup words come only by the account's own passkey, and
    // the old ones stop working. Valid: the account's passkey approves the
    // new key, which then recovers; an account made with none gets one so.
    // Invalid: a device not the account's, or a new key that did not sign
    // this approval, changes nothing. Replay: the same approval again is
    // refused. A recovery begun with the old words, finished after the
    // new ones were saved, is refused. Restart: the new key is kept.
    #[test]
    fn new_words_come_by_the_accounts_own_passkey() {
        let (p, d) = door("replace");
        let phone = Device::new();
        let email = "max@example.com";
        let (old, new) = (words_for(email), words_for("new words"));
        enroll(&p, &phone, email, 1_000);

        let (flow, options) = p.replace_begin(email, 1_001).unwrap();
        assert!(matches!(p.replace_finish(&flow, &Device::new().get(&options), &offer(&new, Purpose::Replace, &flow), 1_001), Err(PasskeyError::Refused(_))), "a device not the account's");
        let (elsewhere, _) = p.replace_begin(email, 1_001).unwrap();
        let proof = phone.get(&options);
        assert!(matches!(p.replace_finish(&flow, &proof, &offer(&new, Purpose::Replace, &elsewhere), 1_001), Err(PasskeyError::Refused(_))), "the new key signed another flow");
        assert!(matches!(p.replace_finish(&flow, &proof, &offer(&new, Purpose::Enroll, &flow), 1_001), Err(PasskeyError::Refused(_))), "or another purpose");
        assert_eq!(p.store.read().unwrap().by_email(email).unwrap().backup.as_ref().unwrap().made_at_s, 1_000, "nothing changed");

        let (stale, stale_options) = p.recover_begin(email, 1_002).unwrap();
        p.replace_finish(&flow, &proof, &offer(&new, Purpose::Replace, &flow), 1_002).unwrap();
        assert!(matches!(p.replace_finish(&flow, &proof, &offer(&new, Purpose::Replace, &flow), 1_002), Err(PasskeyError::Refused(_))), "a replay");
        assert!(matches!(p.recover_check(&stale, &offer(&old, Purpose::Recover, &stale).signature, 1_003), Err(PasskeyError::Refused(_))), "the old words, checked");
        let late = p.recover_finish(&stale, &Device::new().create(&stale_options), &offer(&old, Purpose::Recover, &stale).signature, 1_003);
        assert!(matches!(late, Err(PasskeyError::Refused(_))), "a recovery begun with the old words: {late:?}");
        assert!(recover(&p, &Device::new(), email, &old, 1_003).is_err(), "the old words recover nothing");
        assert!(sign_in(&p, &phone, email, 1_004).is_ok(), "and the refusals changed nothing");
        let again = restarted(&p);
        let spare = Device::new();
        assert!(recover(&again, &spare, email, &new, 1_005).is_ok(), "the new words recover, after a restart");
        assert!(sign_in(&again, &spare, email, 1_006).is_ok());

        // an account made before backup keys gets one by its passkey
        let older = Device::new();
        enroll(&again, &older, "ned@example.com", 1_010);
        again
            .store
            .change(|st| -> Result<(), PasskeyError> {
                st.by_email_mut("ned@example.com").unwrap().backup = None;
                Ok(())
            })
            .unwrap();
        assert!(again.recover_begin("ned@example.com", 1_011).is_err());
        replace(&again, &older, "ned@example.com", &new, 1_011).unwrap();
        assert!(recover(&again, &Device::new(), "ned@example.com", &new, 1_012).is_ok());
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: an approval leaves room for what it approves: with one slot
    // left in the account's spent list, the approval takes it, and the new
    // passkey is refused before the device is asked to make one.
    #[test]
    fn an_approval_with_no_room_asks_for_no_passkey() {
        let (p, d) = door("room");
        let phone = Device::new();
        enroll(&p, &phone, "jo@example.com", 1_000);
        for _ in 0..SPENT_MAX - 1 {
            sign_in(&p, &phone, "jo@example.com", 1_001).unwrap();
        }
        let (flow, options) = p.add_begin("jo@example.com", 1_002).unwrap();
        let refused = p.add_prove(&flow, &phone.get(&options), 1_002);
        assert!(matches!(&refused, Err(PasskeyError::Refused(why)) if why.contains("try again")), "{:?}", refused.err());
        assert!(p.add_begin("jo@example.com", 1_001 + FLOW_TTL_S).is_ok(), "once the list empties");
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: the state file's bound holds every account the door may keep,
    // each at its worst (`PASSKEYS_MAX` passkeys with the longest
    // credential id WebAuthn allows, `SPENT_MAX` flows, the longest
    // email), and every open invite. So no account, nor any number of
    // them, fills the file for another's sign-in.
    #[test]
    fn the_file_holds_every_account_at_its_worst() {
        let (p, d) = door("worst");
        let passkeys = (0..PASSKEYS_MAX)
            .map(|_| {
                let (options, reg) = p.webauthn.start_passkey_registration(Uuid::new_v4(), "x", "x", None).unwrap();
                p.webauthn.finish_passkey_registration(&Device::long().create(&options), &reg).unwrap()
            })
            .collect();
        let email = format!("{}@{}.com", "a".repeat(64), "b".repeat(EMAIL_BYTES_MAX - 69));
        assert_eq!(email.len(), EMAIL_BYTES_MAX);
        let spent = (0..SPENT_MAX).map(|_| Spent { id: token(), at_s: i64::MIN }).collect();
        // a backup key's public key and its time, its key at twice its size
        let backup = Some(Backup { public_key: "ab".repeat(64), made_at_s: i64::MIN });
        let worst = Account { id: Uuid::new_v4(), email: email.clone(), created_at_s: i64::MIN, passkeys, spent, backup };
        let invite = Invite { token_sha256: sha256_hex("t"), email, expires_at_s: i64::MIN, owned: true };
        let (account, invite) = (serde_json::to_vec(&worst).unwrap().len() as u64, serde_json::to_vec(&invite).unwrap().len() as u64);
        // the accounts' file; the removed ones' (store.rs `LEFT`) holds
        // fewer, those here and removed being `ACCOUNTS_MAX` together
        let file = store::ACCOUNTS_MAX as u64 * (account + 1) + store::INVITES_MAX as u64 * (invite + 1) + 64;
        eprintln!("the worst account: {account} bytes; the worst file: {file} bytes, of {}", store::FILE_BYTES_MAX);
        assert!(file <= store::FILE_BYTES_MAX, "{file} bytes past FILE_BYTES_MAX");
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: a passkey that counts must count forward. Valid: an answer
    // past the kept counter signs in. Invalid: of two sign-ins begun
    // together, the later count answered first, the earlier is refused
    // (both flows' snapshots saw the old counter). Replay: the same count
    // again is refused. Restart: the counter is kept.
    #[test]
    fn a_counter_that_went_back_is_refused() {
        let (p, d) = door("counter");
        let key = Device::new();
        enroll(&p, &key, "ivy@example.com", 1_000);
        let (first, first_options) = p.signin_begin(begun(), "ivy@example.com", 1_001).unwrap();
        let (second, second_options) = p.signin_begin(begun(), "ivy@example.com", 1_001).unwrap();
        assert!(p.signin_finish(&second, &key.counted(&second_options, 12), 1_002).is_ok());
        let stale = p.signin_finish(&first, &key.counted(&first_options, 11), 1_002);
        assert!(matches!(stale, Err(PasskeyError::Refused(why)) if why.contains("counter")), "{stale:?}");
        let again = restarted(&p);
        let (flow, options) = again.signin_begin(begun(), "ivy@example.com", 1_003).unwrap();
        assert!(matches!(again.signin_finish(&flow, &key.counted(&options, 12), 1_003), Err(PasskeyError::Refused(_))), "the same count again, after a restart");
        let (flow, options) = again.signin_begin(begun(), "ivy@example.com", 1_004).unwrap();
        assert!(again.signin_finish(&flow, &key.counted(&options, 13), 1_004).is_ok());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A passkey on a device the tests hold: a P-256 key (ring's) that
    /// answers as a browser's authenticator does for `home.example.com`,
    /// user verified, its counter 0 (as a synced passkey keeps it) unless
    /// it is `counted`,
    /// so nothing but the door's own spent flows refuses a replay.
    struct Device {
        id: Vec<u8>,
        key: ring::signature::EcdsaKeyPair,
    }

    fn b64(bytes: &[u8]) -> String {
        use base64::Engine;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
    }

    /// The challenge an options' JSON carries, its bytes.
    fn challenge_of(options: &impl Serialize) -> Vec<u8> {
        use base64::Engine;
        let v = serde_json::to_value(options).unwrap();
        let c = v["publicKey"]["challenge"].as_str().unwrap().replace('+', "-").replace('/', "_");
        base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(c.trim_end_matches('=')).unwrap()
    }

    impl Device {
        fn new() -> Device {
            use ring::signature::{EcdsaKeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
            let rng = ring::rand::SystemRandom::new();
            let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
            let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap();
            Device { id: random_code()[..16].to_vec(), key }
        }

        /// One whose credential id is as long as WebAuthn allows (1023
        /// bytes), as a security key's may be.
        fn long() -> Device {
            Device { id: (0..1023).map(|_| random_code()[0]).collect(), ..Device::new() }
        }

        /// Its authenticator data: the relying party's hash, its flags
        /// (user present and verified; `made` adds the credential), and
        /// `counter`.
        fn data(&self, made: bool, counter: u32) -> Vec<u8> {
            use ring::signature::KeyPair;
            let mut d = Sha256::digest(b"home.example.com").to_vec();
            d.push(if made { 0x45 } else { 0x05 });
            d.extend_from_slice(&counter.to_be_bytes());
            if made {
                d.extend_from_slice(&[0; 16]);
                d.extend_from_slice(&(self.id.len() as u16).to_be_bytes());
                d.extend_from_slice(&self.id);
                // 0x04, x, y
                let point = self.key.public_key().as_ref();
                // its COSE key in CBOR: {1: 2 (EC2), 3: -7 (ES256), -1: 1 (P-256), -2: x, -3: y}
                d.extend_from_slice(&[0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20]);
                d.extend_from_slice(&point[1..33]);
                d.extend_from_slice(&[0x22, 0x58, 0x20]);
                d.extend_from_slice(&point[33..65]);
            }
            d
        }

        fn client_data(kind: &str, challenge: &[u8]) -> Vec<u8> {
            serde_json::to_vec(&serde_json::json!({ "type": kind, "challenge": b64(challenge), "origin": "https://home.example.com", "crossOrigin": false })).unwrap()
        }

        /// A new passkey for `options`' challenge, attested "none".
        fn create(&self, options: &CreationChallengeResponse) -> RegisterPublicKeyCredential {
            let data = self.data(true, 0);
            // {"fmt": "none", "attStmt": {}, "authData": data}, in CBOR
            let mut att = vec![0xa3, 0x63];
            att.extend_from_slice(b"fmt");
            att.push(0x64);
            att.extend_from_slice(b"none");
            att.push(0x67);
            att.extend_from_slice(b"attStmt");
            att.extend_from_slice(&[0xa0, 0x68]);
            att.extend_from_slice(b"authData");
            att.push(0x59);
            att.extend_from_slice(&u16::try_from(data.len()).unwrap().to_be_bytes());
            att.extend_from_slice(&data);
            let client = Device::client_data("webauthn.create", &challenge_of(options));
            serde_json::from_value(serde_json::json!({
                "id": b64(&self.id), "rawId": b64(&self.id), "type": "public-key",
                "response": { "attestationObject": b64(&att), "clientDataJSON": b64(&client) }
            }))
            .unwrap()
        }

        /// Its assertion for `options`' challenge.
        fn get(&self, options: &RequestChallengeResponse) -> PublicKeyCredential {
            self.counted(options, 0)
        }

        /// An answer whose authenticator counts `counter` (a security
        /// key's, not a synced passkey's).
        fn counted(&self, options: &RequestChallengeResponse, counter: u32) -> PublicKeyCredential {
            let data = self.data(false, counter);
            let client = Device::client_data("webauthn.get", &challenge_of(options));
            let mut signed = data.clone();
            signed.extend_from_slice(&Sha256::digest(&client));
            let sig = self.key.sign(&ring::rand::SystemRandom::new(), &signed).unwrap();
            serde_json::from_value(serde_json::json!({
                "id": b64(&self.id), "rawId": b64(&self.id), "type": "public-key",
                "response": { "authenticatorData": b64(&data), "clientDataJSON": b64(&client), "signature": b64(sig.as_ref()) }
            }))
            .unwrap()
        }
    }

    /// An open invite for `email`, as a door from before owners left it in
    /// a home's accounts' file (no word of who made it): its link's token.
    fn left_by_an_earlier_door(d: &std::path::Path, email: &str, now: i64) -> String {
        let t = token();
        let path = d.join("accounts.json");
        let mut file: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        file["invites"].as_array_mut().unwrap().push(serde_json::json!({ "token_sha256": sha256_hex(&t), "email": email, "expires_at_s": now + 3600 }));
        std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
        t
    }

    // Goal: a home that had its owner before this door keeps no invite an
    // earlier door made (the inviter's asks then made invites into a home
    // with an owner): once it runs, an unused one opens nothing, and the
    // file loses it at the next change. The owner's own invite, made by
    // this door, is kept across a restart and opens.
    #[test]
    fn an_earlier_doors_invite_opens_nothing_in_a_home_with_an_owner() {
        let (p, d) = door("earlier-unused");
        let now = clock();
        let owner = Device::new();
        enroll(&p, &owner, "own@example.com", now);
        let bo = owner_invite(&p, &owner, "own@example.com", "bo@example.com", now).unwrap();
        let earlier = left_by_an_earlier_door(&d, "cy@example.com", now);
        // the door before owners, as it parses the accounts' file: it still
        // starts (a rollback), and the owner's invite is not there for it
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        #[allow(dead_code)]
        struct Before {
            accounts: Vec<serde_json::Value>,
            invites: Vec<BeforeInvite>,
        }
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        #[allow(dead_code)]
        struct BeforeInvite {
            token_sha256: String,
            email: String,
            expires_at_s: i64,
        }
        let before: Before = serde_json::from_slice(&std::fs::read(d.join("accounts.json")).unwrap()).expect("the door before owners reads the accounts' file");
        assert!(!before.invites.iter().any(|i| i.token_sha256 == sha256_hex(&bo)), "the owner's invite is in a file of its own");
        let again = restarted(&p);
        assert!(again.invite_email(&earlier, now).is_err(), "an earlier door's invite opens nothing");
        assert!(again.enroll_begin(&earlier, now).is_err());
        assert_eq!(again.invite_email(&bo, now).unwrap(), "bo@example.com", "the owner's kept across a restart");
        let owned_file = std::fs::read(d.join("invites-owned.json")).unwrap();
        joined(&again, &Device::new(), &bo, "bo@example.com", now).unwrap();
        // cut short between the two files: bo's account made, the owner's
        // invites' file not yet written, so it still holds bo's invite
        std::fs::write(d.join("invites-owned.json"), &owned_file).unwrap();
        assert!(restarted(&again).invite_email(&bo, now).is_err(), "an invite for an email with an account opens nothing");
        assert!(!restarted(&again).store.read().unwrap().invites.iter().any(|i| i.email == "bo@example.com"), "nor holds a place among the invites");
        let file = std::fs::read_to_string(d.join("accounts.json")).unwrap();
        assert!(!file.contains(&sha256_hex(&earlier)), "gone from the file at the next change");
        assert_eq!(again.store.read().unwrap().accounts.len(), 2);
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: an enrollment an earlier door began on such an invite, in a
    // home with its owner, and finished on this door makes no account:
    // its flow is good (the same secret sealed it), its invite is not.
    #[test]
    fn an_enrollment_an_earlier_door_began_makes_no_account() {
        let (p, d) = door("earlier-begun");
        let now = clock();
        enroll(&p, &Device::new(), "own@example.com", now);
        let earlier = left_by_an_earlier_door(&d, "cy@example.com", now);
        // the begin as the earlier door made it: its invite open there
        let account = Uuid::new_v4();
        let (options, reg) = p.webauthn.start_passkey_registration(account, "cy@example.com", "cy@example.com", None).unwrap();
        let flow = p.seal(Flow::Enroll { invite_sha256: sha256_hex(&earlier), email: "cy@example.com".into(), account, reg }, now).unwrap();
        let again = restarted(&p);
        let finished = again.enroll_finish(&flow, &Device::new().create(&options), &offer(&words_for("cy@example.com"), Purpose::Enroll, &flow), now);
        assert!(matches!(finished, Err(PasskeyError::Refused(_))), "{finished:?}");
        assert_eq!(again.store.read().unwrap().accounts.len(), 1, "no account made");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// `email`'s account, enrolled by an invite with `device`, its backup
    /// words `words_for(email)`.
    fn enroll(p: &Passkeys, device: &Device, email: &str, now: i64) {
        let t = p.invite(email, 3600, now).unwrap();
        joined(p, device, &t, email, now).unwrap();
    }

    #[test]
    fn the_owners_setup_goes_back_to_the_embedder_with_the_home_open_and_everyone_else_on_to_the_platform() {
        let now = 1_000;
        let platform = "https://home.example.com/".to_string();
        let (plain, d) = door("onward-plain");
        let embedded = Passkeys::new(PasskeysConfig { embedded_by: Some("https://chat.example.com".into()), state_dir: d.join("embedded"), ..plain.config.clone() }, SECRET).unwrap();
        // embedded: the owner, back to the embedder's page, the home's window open
        let own = Device::new();
        let first = embedded.invite("own@example.com", 3600, now).unwrap();
        let made = joined(&embedded, &own, &first, "own@example.com", now).unwrap();
        assert_eq!(made, Enrolled::Owner);
        assert_eq!(embedded.onward(made, platform.clone()), "https://chat.example.com/#private");
        // the owner's invitee, on to the home itself: no listing at the embedder names them
        let bo = owner_invite(&embedded, &own, "own@example.com", "bo@example.com", now).unwrap();
        let made = joined(&embedded, &Device::new(), &bo, "bo@example.com", now).unwrap();
        assert_eq!(made, Enrolled::Member);
        assert_eq!(embedded.onward(made, platform.clone()), platform);
        // a door no page embeds: its owner on to the platform, as before
        let t = plain.invite("own@example.com", 3600, now).unwrap();
        let made = joined(&plain, &Device::new(), &t, "own@example.com", now).unwrap();
        assert_eq!(made, Enrolled::Owner);
        assert_eq!(plain.onward(made, platform.clone()), platform);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// `email`'s account, enrolled by `invite` with `device`.
    fn joined(p: &Passkeys, device: &Device, invite: &str, email: &str, now: i64) -> Result<Enrolled, PasskeyError> {
        let (flow, options) = p.enroll_begin(invite, now)?;
        p.enroll_finish(&flow, &device.create(&options), &offer(&words_for(email), Purpose::Enroll, &flow), now)
    }

    /// An invite for `invitee`, asked by `email`'s account, approved by
    /// `device`: its link's token.
    fn owner_invite(p: &Passkeys, device: &Device, email: &str, invitee: &str, now: i64) -> Result<String, PasskeyError> {
        match owner_act(p, device, email, Act::Invite { invitee: invitee.into() }, now)? {
            Done::Invited(t) => Ok(t),
            other => panic!("an invite gives its token, not {other:?}"),
        }
    }

    /// `act`, asked by `email`'s account, approved by `device`.
    fn owner_act(p: &Passkeys, device: &Device, email: &str, act: Act, now: i64) -> Result<Done, PasskeyError> {
        let (flow, options) = p.owner_begin(email, act, now)?;
        p.owner_finish(&flow, &device.get(&options), now)
    }

    /// Backup words of the tests' own, one set an email.
    fn words_for(email: &str) -> String {
        backup::words_of(Sha256::digest(email.as_bytes())[..16].try_into().unwrap())
    }

    /// What a browser sends for `words`' key, signed for `purpose` in `flow`.
    fn offer(words: &str, purpose: Purpose, flow: &str) -> Offered {
        let key = backup::key_of(words).unwrap();
        Offered { public_key: Some(backup::public_hex(&key)), signature: backup::sign(&key, purpose, flow) }
    }

    /// `email`'s account recovered by `words` onto `device`, as the door's
    /// page does it: the words checked before the device makes a passkey.
    fn recover(p: &Passkeys, device: &Device, email: &str, words: &str, now: i64) -> Result<(), PasskeyError> {
        let (flow, options) = p.recover_begin(email, now)?;
        let signature = offer(words, Purpose::Recover, &flow).signature;
        p.recover_check(&flow, &signature, now)?;
        p.recover_finish(&flow, &device.create(&options), &signature, now)
    }

    /// New `words` for `email`'s account, approved by `device`.
    fn replace(p: &Passkeys, device: &Device, email: &str, words: &str, now: i64) -> Result<(), PasskeyError> {
        let (flow, options) = p.replace_begin(email, now)?;
        p.replace_finish(&flow, &device.get(&options), &offer(words, Purpose::Replace, &flow), now)
    }

    fn begun() -> Begun {
        Begun { client_id: "c".into(), callback: 0, client_state: None, at_s: 0, salt: "s".into() }
    }

    /// `email` signed in by `device`.
    fn sign_in(p: &Passkeys, device: &Device, email: &str, now: i64) -> Result<Person, PasskeyError> {
        let (flow, options) = p.signin_begin(begun(), email, now)?;
        p.signin_finish(&flow, &device.get(&options), now).map(|(_, person)| person)
    }

    fn dummy_registration() -> RegisterPublicKeyCredential {
        serde_json::from_value(serde_json::json!({
            "id": "AAAA", "rawId": "AAAA", "type": "public-key",
            "response": { "attestationObject": "AAAA", "clientDataJSON": "AAAA" }
        }))
        .unwrap()
    }
}
