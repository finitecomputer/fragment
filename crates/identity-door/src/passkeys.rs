//! The door's own sign-in: passkeys (WebAuthn), in place of an OpenID
//! Connect provider. The door still answers the platform as WorkOS's
//! endpoints do (serve.rs); only who vouches for the person changes: their
//! own passkey, checked here by webauthn-rs (Kanidm's, maintained; nothing
//! of WebAuthn is written here).
//!
//! **Who may come in:**
//!
//! - *A first passkey* comes only with an invite: a one-time link for one
//!   email, good for `INVITE_TTL_S`, that the home's operator makes
//!   (`fragment-identity-door invite`). It makes a new account and nothing
//!   else: an invite for an email that already has an account is refused,
//!   so no invite reaches into an existing one.
//! - *An invite asked for* by the door's inviter (`passkeys.inviter`: one
//!   key, a platform's, that starts accounts here for its own signed-in
//!   people): its NIP-98 signed ask at `INVITES_PATH` names an email (and a
//!   nonce, so two asks in one second are two events); a new
//!   one gets an invite good for `INVITE_ASKED_TTL_S`, and one with an
//!   account gets "sign in" and nothing else (`asked_invite`). So the
//!   inviter can start accounts here and get into none. An ask is answered
//!   once, within `ASK_WINDOW_S` of its signing: its id is kept on the
//!   state's disk (store.rs `ask`), so a replay is refused across restarts.
//! - *Every later passkey* needs the account's own: a sign-in with one of
//!   its passkeys first, or, when they are all lost, one of its recovery
//!   codes (`RECOVERY_CODES`, kept as their SHA-256, each good once). A
//!   recovery's passkey replaces all of the account's others, so whoever
//!   holds a lost device is shut out with it. The codes are shown once, at
//!   enrollment; a person who proves one of their passkeys gets a new set,
//!   which replaces the old. There is no other way in, and no reset by an
//!   operator.
//! - *A sign-in* names the account's email, and only that account's
//!   passkeys can answer its challenge (user verification required).
//!
//! **What the browser and the door share:** nothing but the page's flow.
//! Each flow (a ceremony in progress: its challenge, and what it is for)
//! rides sealed in its token (state.rs, under a key of its own), so a
//! ceremony begun costs the door nothing, and a door restarted in the
//! middle finishes it. A token opens for `FLOW_TTL_S`, and answers once: a
//! step whose proof checks spends its flow, and the flows spent are kept on
//! the state's disk (store.rs `Once::Flows`) until their tokens could no
//! longer open, so a replay is refused across restarts too. Only a proof
//! that checks is kept, so no one fills that list without a passkey, an
//! invite or a recovery code of the home's. The platform's own state rides
//! sealed in the sign-in page and back out to its callback, as with a
//! provider. No cookie is set.
//!
//! **What WebAuthn checks for us:** the relying party id (the box's
//! domain) and the one origin allowed (the platform's own: an app's
//! subdomain is refused), the challenge, user verification, the
//! signature by the passkey's public key, and its counter.

pub mod pages;
pub mod store;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use url::Url;
use webauthn_rs::prelude::{
    CreationChallengeResponse, Passkey, PasskeyAuthentication, PasskeyRegistration, PublicKeyCredential, RegisterPublicKeyCredential, RequestChallengeResponse, Uuid, Webauthn, WebauthnBuilder,
};

use crate::codes::random_code;
use crate::person::{subject_of, Person};
use crate::state::{Begun, StateKey};
use store::{Account, Ask, Invite, Once, State, Store, StoreError, EMAIL_BYTES_MAX, PASSKEYS_MAX, RECOVERY_CODES};

/// A ceremony in progress, at most this long.
pub const FLOW_TTL_S: i64 = 300;
/// A flow's token at most, sealed: a sign-in's carries its account's
/// passkeys (public keys, at most `PASSKEYS_MAX`): some 12 KB at that, and
/// some 40 KB when each has the longest credential id WebAuthn allows.
pub const FLOW_BYTES_MAX: usize = 48 * 1024;
/// Flows answered, each remembered for `FLOW_TTL_S`, at most at once.
pub const SPENT_MAX: usize = 1024;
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
    /// …then the new passkey.
    AddMake { account: Uuid, reg: PasskeyRegistration },
    /// A new passkey for an account whose passkeys are lost, by one of its
    /// recovery codes (spent only once the passkey is made).
    Recover { account: Uuid, code_sha256: String, reg: PasskeyRegistration },
    /// New recovery codes for an account, once its own passkey answers.
    Codes { account: Uuid, auth: PasskeyAuthentication },
}

/// A flow as its token holds it: its own id (what spending it keeps), and
/// when it began.
#[derive(Serialize, Deserialize)]
struct Sealed {
    id: String,
    at_s: i64,
    flow: Flow,
}

/// What a new passkey does to its account.
enum Kept {
    /// One more, approved by one of its own.
    Added,
    /// The only one: a recovery code's, spent with it.
    Recovered { code_sha256: String },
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

/// A recovery code: 20 characters of Crockford's base 32 (100 bits), shown
/// in groups of four.
fn recovery_code() -> String {
    const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let bytes = random_code();
    let chars: Vec<u8> = bytes.iter().take(20).map(|b| ALPHABET[(b & 31) as usize]).collect();
    chars.chunks(4).map(|c| std::str::from_utf8(c).expect("ASCII")).collect::<Vec<_>>().join("-")
}

/// A recovery code as given (case, spaces and dashes aside), hashed.
fn code_sha256(given: &str) -> String {
    let norm: String = given.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect();
    sha256_hex(&norm)
}

/// A new set of recovery codes: the codes, to be shown once, and their
/// hashes, kept.
fn new_codes() -> (Vec<String>, Vec<String>) {
    let codes: Vec<String> = (0..RECOVERY_CODES).map(|_| recovery_code()).collect();
    let hashes = codes.iter().map(|c| code_sha256(c)).collect();
    (codes, hashes)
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
    /// of `now_s`: its id, to spend once its proof checks, and the flow.
    fn open(&self, token: &str, now_s: i64) -> Result<(String, Flow), PasskeyError> {
        const GONE: PasskeyError = PasskeyError::Refused("this sign-in expired or was already answered: start again");
        let s: Sealed = self.key.open_value(token, FLOW_BYTES_MAX).map_err(|_| GONE)?;
        if !(0..FLOW_TTL_S).contains(&now_s.saturating_sub(s.at_s)) {
            return Err(GONE);
        }
        Ok((s.id, s.flow))
    }

    /// Spends the flow `id`, once its proof checked: a flow is answered
    /// once, across restarts too (store.rs `Once::Flows`).
    fn spend(&self, id: &str, now_s: i64) -> Result<(), PasskeyError> {
        match self.store.once(Once::Flows, id, now_s, FLOW_TTL_S, SPENT_MAX) {
            Ok(Ask::First) => Ok(()),
            Ok(Ask::Again) => Err(PasskeyError::Refused("this sign-in expired or was already answered: start again")),
            Err(StoreError::Full(_)) => Err(PasskeyError::Refused("too many sign-ins at once: try again in a minute")),
            Err(e) => Err(e.into()),
        }
    }

    fn account(&self, state: &State, email: &str) -> Result<Account, PasskeyError> {
        let email = email_ok(email).ok_or(PasskeyError::Refused("that is not an email"))?;
        state.by_email(&email).cloned().ok_or(PasskeyError::Refused("no account here has that email: ask for an invite"))
    }

    /// The page that may frame the sign-in page, if any (`PasskeysConfig`).
    pub fn embedded_by(&self) -> Option<&str> {
        self.config.embedded_by.as_deref()
    }

    fn person(&self, a: &Account) -> Person {
        Person { subject: subject_of(&issuer_of(&self.config.rp_id), &a.id.to_string()), email: a.email.clone() }
    }

    // ---- invites

    /// Makes an invite for `email`, good for `ttl_s`: its link's token (the
    /// door keeps its SHA-256 alone). Refused when `email` has an account.
    pub fn invite(&self, email: &str, ttl_s: i64, now_s: i64) -> Result<String, PasskeyError> {
        let email = email_ok(email).ok_or(PasskeyError::Refused("that is not an email"))?;
        if !(60..=INVITE_TTL_MAX_S).contains(&ttl_s) {
            return Err(PasskeyError::Refused("an invite is good for a minute to a week"));
        }
        let t = token();
        let sha = sha256_hex(&t);
        self.store.change(|st| {
            st.prune(now_s);
            if st.by_email(&email).is_some() {
                return Err(PasskeyError::Refused("that email already has an account: its own passkeys add more"));
            }
            st.invites.retain(|i| i.email != email);
            st.invites.push(Invite { token_sha256: sha.clone(), email: email.clone(), expires_at_s: now_s + ttl_s });
            Ok(())
        })?;
        Ok(t)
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
        match self.store.once(Once::Asks, &id, now_s, 2 * ASK_WINDOW_S, ASKS_MAX) {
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
        if self.store.read()?.by_email(&email).is_some() {
            return Ok(Invited::HasAccount);
        }
        Ok(Invited::New(self.invite(&email, INVITE_ASKED_TTL_S, now_s)?))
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
            return Err(PasskeyError::Refused("that email already has an account: its own passkeys add more"));
        }
        let account = Uuid::new_v4();
        let (ccr, reg) = self.webauthn.start_passkey_registration(account, &email, &email, None).map_err(webauthn_error)?;
        let flow = self.seal(Flow::Enroll { invite_sha256: sha256_hex(invite), email, account, reg }, now_s)?;
        Ok((flow, ccr))
    }

    /// The new account, made: its recovery codes, to be shown once.
    pub fn enroll_finish(&self, flow: &str, credential: &RegisterPublicKeyCredential, now_s: i64) -> Result<Vec<String>, PasskeyError> {
        let (id, Flow::Enroll { invite_sha256, email, account, reg }) = self.open(flow, now_s)? else {
            return Err(PasskeyError::Refused("this is not an enrollment: start again"));
        };
        let passkey = self.webauthn.finish_passkey_registration(credential, &reg).map_err(|_| PasskeyError::Refused("that passkey was not made for this enrollment"))?;
        self.spend(&id, now_s)?;
        let (codes, hashes) = new_codes();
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
            st.invites.remove(at);
            st.accounts.push(Account { id: account, email: email.clone(), created_at_s: now_s, passkeys: vec![passkey.clone()], recovery: hashes.clone() });
            Ok(())
        })?;
        // its id, never its email: the door's log names no one
        eprintln!("identity-door: account {account} enrolled a passkey (an invite spent)");
        Ok(codes)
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
        let (id, Flow::SignIn { begun, account, auth }) = self.open(flow, now_s)? else {
            return Err(PasskeyError::Refused("this is not a sign-in: start again"));
        };
        let a = self.prove(&id, account, credential, &auth, now_s)?;
        Ok((begun, self.person(&a)))
    }

    /// Checks an assertion of one of `account`'s passkeys, spends the flow
    /// `id`, and keeps the passkey's counter: the account as it is now. A
    /// passkey the account no longer holds (a recovery replaced it since
    /// the flow began) proves nothing.
    fn prove(&self, id: &str, account: Uuid, credential: &PublicKeyCredential, auth: &PasskeyAuthentication, now_s: i64) -> Result<Account, PasskeyError> {
        let result = self.webauthn.finish_passkey_authentication(credential, auth).map_err(|_| PasskeyError::Refused("that passkey did not answer for this account"))?;
        self.spend(id, now_s)?;
        self.store.change(|st| {
            let a = st.by_id_mut(account).ok_or(PasskeyError::Refused("that account is gone"))?;
            if !a.passkeys.iter().any(|p| p.cred_id() == result.cred_id()) {
                return Err(PasskeyError::Refused("that passkey is no longer this account's"));
            }
            for p in a.passkeys.iter_mut() {
                p.update_credential(&result);
            }
            Ok(a.clone())
        })
    }

    // ---- another passkey: proven by one of the account's own

    pub fn add_begin(&self, email: &str, now_s: i64) -> Result<(String, RequestChallengeResponse), PasskeyError> {
        let a = self.account(&self.store.read()?, email)?;
        let (rcr, auth) = self.webauthn.start_passkey_authentication(&a.passkeys).map_err(webauthn_error)?;
        Ok((self.seal(Flow::AddProve { account: a.id, auth }, now_s)?, rcr))
    }

    pub fn add_prove(&self, flow: &str, credential: &PublicKeyCredential, now_s: i64) -> Result<(String, CreationChallengeResponse), PasskeyError> {
        let (id, Flow::AddProve { account, auth }) = self.open(flow, now_s)? else {
            return Err(PasskeyError::Refused("this is not a passkey's approval: start again"));
        };
        let a = self.prove(&id, account, credential, &auth, now_s)?;
        let exclude = a.passkeys.iter().map(|p| p.cred_id().clone()).collect();
        let (ccr, reg) = self.webauthn.start_passkey_registration(a.id, &a.email, &a.email, Some(exclude)).map_err(webauthn_error)?;
        Ok((self.seal(Flow::AddMake { account: a.id, reg }, now_s)?, ccr))
    }

    pub fn add_finish(&self, flow: &str, credential: &RegisterPublicKeyCredential, now_s: i64) -> Result<(), PasskeyError> {
        let (id, Flow::AddMake { account, reg }) = self.open(flow, now_s)? else {
            return Err(PasskeyError::Refused("this is not a new passkey: start again"));
        };
        let passkey = self.webauthn.finish_passkey_registration(credential, &reg).map_err(|_| PasskeyError::Refused("that passkey was not made for this account"))?;
        self.spend(&id, now_s)?;
        self.keep(account, passkey, Kept::Added)
    }

    // ---- new recovery codes: proven by one of the account's own passkeys

    pub fn codes_begin(&self, email: &str, now_s: i64) -> Result<(String, RequestChallengeResponse), PasskeyError> {
        let a = self.account(&self.store.read()?, email)?;
        let (rcr, auth) = self.webauthn.start_passkey_authentication(&a.passkeys).map_err(webauthn_error)?;
        Ok((self.seal(Flow::Codes { account: a.id, auth }, now_s)?, rcr))
    }

    /// The account's new recovery codes, to be shown once: they replace
    /// its old ones, used or not.
    pub fn codes_finish(&self, flow: &str, credential: &PublicKeyCredential, now_s: i64) -> Result<Vec<String>, PasskeyError> {
        let (id, Flow::Codes { account, auth }) = self.open(flow, now_s)? else {
            return Err(PasskeyError::Refused("this is not an ask for new codes: start again"));
        };
        self.prove(&id, account, credential, &auth, now_s)?;
        let (codes, hashes) = new_codes();
        self.store.change(|st| {
            st.by_id_mut(account).ok_or(PasskeyError::Refused("that account is gone"))?.recovery = hashes;
            Ok::<_, PasskeyError>(())
        })?;
        eprintln!("identity-door: account {account} has new recovery codes (approved by its own passkey)");
        Ok(codes)
    }

    // ---- a lost account: a recovery code makes a new passkey

    pub fn recover_begin(&self, email: &str, code: &str, now_s: i64) -> Result<(String, CreationChallengeResponse), PasskeyError> {
        let a = self.account(&self.store.read()?, email)?;
        let sha = code_sha256(code);
        if !a.recovery.iter().any(|h| bool::from(h.as_bytes().ct_eq(sha.as_bytes()))) {
            return Err(PasskeyError::Refused("that recovery code is not this account's, or was used"));
        }
        let exclude = a.passkeys.iter().map(|p| p.cred_id().clone()).collect();
        let (ccr, reg) = self.webauthn.start_passkey_registration(a.id, &a.email, &a.email, Some(exclude)).map_err(webauthn_error)?;
        Ok((self.seal(Flow::Recover { account: a.id, code_sha256: sha, reg }, now_s)?, ccr))
    }

    /// The new passkey, the account's only one from now: the lost devices'
    /// passkeys go with it.
    pub fn recover_finish(&self, flow: &str, credential: &RegisterPublicKeyCredential, now_s: i64) -> Result<(), PasskeyError> {
        let (id, Flow::Recover { account, code_sha256, reg }) = self.open(flow, now_s)? else {
            return Err(PasskeyError::Refused("this is not a recovery: start again"));
        };
        let passkey = self.webauthn.finish_passkey_registration(credential, &reg).map_err(|_| PasskeyError::Refused("that passkey was not made for this recovery"))?;
        self.spend(&id, now_s)?;
        self.keep(account, passkey, Kept::Recovered { code_sha256 })
    }

    /// Gives `account` `passkey`: one more, or, by a recovery code (spent
    /// with it), its only one.
    fn keep(&self, account: Uuid, passkey: Passkey, how: Kept) -> Result<(), PasskeyError> {
        let replaced = self.store.change(|st| {
            if st.credential_taken(&passkey) {
                return Err(PasskeyError::Refused("that passkey is already an account's"));
            }
            let a = st.by_id_mut(account).ok_or(PasskeyError::Refused("that account is gone"))?;
            let replaced = match &how {
                Kept::Recovered { code_sha256 } => {
                    let at = a.recovery.iter().position(|h| h == code_sha256).ok_or(PasskeyError::Refused("that recovery code was used meanwhile"))?;
                    a.recovery.remove(at);
                    std::mem::take(&mut a.passkeys).len()
                }
                Kept::Added if a.passkeys.len() >= PASSKEYS_MAX => return Err(PasskeyError::Refused("this account holds as many passkeys as it may")),
                Kept::Added => 0,
            };
            a.passkeys.push(passkey.clone());
            Ok(replaced)
        })?;
        match how {
            Kept::Added => eprintln!("identity-door: account {account} added a passkey (approved by its own)"),
            Kept::Recovered { .. } => eprintln!("identity-door: account {account} replaced its {replaced} passkeys by a recovery code"),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                st.accounts.push(Account { id: Uuid::new_v4(), email: "cy@example.com".into(), created_at_s: 0, passkeys: vec![], recovery: vec![] });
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

        p.store
            .change(|st| -> Result<(), PasskeyError> {
                st.accounts.push(Account { id: Uuid::new_v4(), email: "gil@example.com".into(), created_at_s: 0, passkeys: vec![], recovery: vec![] });
                Ok(())
            })
            .unwrap();
        let (h, body) = ask(&inviter(), "gil@example.com", now);
        assert_eq!(p.asked_invite(Some(&h), ASK_URL, &body, now).unwrap(), Invited::HasAccount);
        assert!(!p.store.read().unwrap().invites.iter().any(|i| i.email == "gil@example.com"), "no invite into an existing account");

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

        // a restart: the asks answered are the state's, not the process's
        let (h, body) = ask(&inviter(), "kai@example.com", now);
        assert!(matches!(p.asked_invite(Some(&h), ASK_URL, &body, now), Ok(Invited::New(_))));
        let again = restarted(&p);
        assert!(matches!(again.asked_invite(Some(&h), ASK_URL, &body, now + 5), Err(PasskeyError::NotAsked(_))), "a replay after a restart");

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
            assert_eq!(p.store.once(Once::Asks, &format!("{i:064x}"), now, 2 * ASK_WINDOW_S, ASKS_MAX).unwrap(), Ask::First);
        }
        assert_eq!(p.store.once(Once::Asks, &format!("{:064x}", 7), now, 2 * ASK_WINDOW_S, ASKS_MAX).unwrap(), Ask::Again);
        assert_eq!(p.store.once(Once::Flows, &format!("{:064x}", 7), now, FLOW_TTL_S, SPENT_MAX).unwrap(), Ask::First, "an ask's id is no flow's");
        assert!(matches!(p.store.once(Once::Asks, &"f".repeat(64), now, 2 * ASK_WINDOW_S, ASKS_MAX), Err(StoreError::Full(_))), "full");
        assert_eq!(p.store.once(Once::Asks, &"f".repeat(64), now + 2 * ASK_WINDOW_S + 1, 2 * ASK_WINDOW_S, ASKS_MAX).unwrap(), Ask::First, "the old ones forgotten");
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
        let t = p.invite("dee@example.com", 3600, 1_000).unwrap();
        let (flow, ccr) = p.enroll_begin(&t, 1_000).unwrap();
        assert_eq!(ccr.public_key.rp.id, "home.example.com");
        assert!(matches!(p.add_finish(&flow, &dummy_registration(), 1_000), Err(PasskeyError::Refused(_))), "an enrollment's flow is no other step's");
        assert!(matches!(p.enroll_finish(&flow, &dummy_registration(), 1_000), Err(PasskeyError::Refused(_))), "a credential this enrollment never asked for");
        assert!(p.store.read().unwrap().accounts.is_empty(), "nothing made");
        assert!(p.invite_email(&t, 1_000).is_ok(), "and the invite is not spent");
        assert!(!d.join("flows.json").exists(), "nor any flow: only a proof that checks spends one");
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

    // Goal: a ceremony begun costs the door nothing: past the old cap of
    // 256 at once, anyone may begin as many as they like, and no one else's
    // is refused for it.
    #[test]
    fn flows_begun_are_never_kept() {
        let (p, d) = door("begun");
        let phone = Device::new();
        let codes = enroll(&p, &phone, "fox@example.com", 1_000);
        assert_eq!(codes.len(), RECOVERY_CODES);
        let before = std::fs::read_dir(&d).unwrap().count();
        for _ in 0..2_000 {
            p.add_begin("fox@example.com", 1_000).unwrap();
        }
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), before, "nothing written for them");
        assert!(sign_in(&p, &phone, "fox@example.com", 1_001).is_ok(), "and the person signs in");
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: sign-in, another passkey and recovery are refused for an email
    // with no account, and recovery for a code not the account's.
    #[test]
    fn strangers_get_no_challenge() {
        let (p, d) = door("strangers");
        assert!(matches!(p.signin_begin(begun(), "nobody@example.com", 0), Err(PasskeyError::Refused(_))));
        assert!(matches!(p.add_begin("nobody@example.com", 0), Err(PasskeyError::Refused(_))));
        assert!(matches!(p.codes_begin("nobody@example.com", 0), Err(PasskeyError::Refused(_))));
        p.store
            .change(|st| -> Result<(), PasskeyError> {
                st.accounts.push(Account { id: Uuid::new_v4(), email: "ed@example.com".into(), created_at_s: 0, passkeys: vec![], recovery: vec![code_sha256("AAAA-BBBB-CCCC-DDDD-EEEE")] });
                Ok(())
            })
            .unwrap();
        assert!(matches!(p.recover_begin("ed@example.com", "AAAA-BBBB-CCCC-DDDD-EEEF", 0), Err(PasskeyError::Refused(_))));
        assert!(p.recover_begin("ed@example.com", "aaaa bbbb cccc dddd eeee", 0).is_ok(), "a code as typed, case and spaces aside");
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: recovery codes are 100 bits each, distinct, in groups of four.
    #[test]
    fn recovery_codes_are_strong_and_distinct() {
        let codes: Vec<String> = (0..RECOVERY_CODES).map(|_| recovery_code()).collect();
        for c in &codes {
            assert_eq!(c.len(), 24);
            assert_eq!(c.split('-').count(), 5);
        }
        let mut sorted = codes.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), codes.len());
        assert_eq!(code_sha256(&codes[0]), code_sha256(&codes[0].to_lowercase().replace('-', " ")));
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

    // Goal: a recovery code's passkey becomes the account's only one: the
    // lost devices sign no one in after it, nor finish a flow begun before
    // it, and the code is spent. An account at `PASSKEYS_MAX` (no more may
    // be added) recovers too, and its sign-in's flow seals well within
    // `FLOW_BYTES_MAX` even when each has the longest credential id
    // WebAuthn allows. An approval answers once.
    #[test]
    fn recovery_replaces_the_lost_devices() {
        let (p, d) = door("recover");
        let codes = enroll(&p, &Device::new(), "hu@example.com", 1_000);
        let first = Device::new();
        let codes = {
            // the enrolled device is lost at once; `first` comes by a code
            let (flow, options) = p.recover_begin("hu@example.com", &codes[0], 1_000).unwrap();
            p.recover_finish(&flow, &first.create(&options), 1_000).unwrap();
            codes
        };
        let mut devices = vec![first];
        while devices.len() < PASSKEYS_MAX {
            let next = Device::long();
            let (flow, options) = p.add_begin("hu@example.com", 1_001).unwrap();
            let proof = devices[0].get(&options);
            let (made, options) = p.add_prove(&flow, &proof, 1_001).unwrap();
            assert!(matches!(p.add_prove(&flow, &proof, 1_001), Err(PasskeyError::Refused(_))), "an approval answers once");
            p.add_finish(&made, &next.create(&options), 1_001).unwrap();
            devices.push(next);
        }
        let (flow, options) = p.add_begin("hu@example.com", 1_002).unwrap();
        let (made, options) = p.add_prove(&flow, &devices[1].get(&options), 1_002).unwrap();
        assert!(matches!(p.add_finish(&made, &Device::new().create(&options), 1_002), Err(PasskeyError::Refused(_))), "past PASSKEYS_MAX");

        let (stale, options) = p.signin_begin(begun(), "hu@example.com", 1_003).unwrap();
        assert!(stale.len() < FLOW_BYTES_MAX * 9 / 10, "a sign-in's flow for PASSKEYS_MAX passkeys: {} bytes", stale.len());
        eprintln!("a sign-in's flow for {PASSKEYS_MAX} passkeys, {} of them with 1023-byte ids: {} bytes", PASSKEYS_MAX - 1, stale.len());
        let stale_answer = devices[2].get(&options);

        let phone = Device::new();
        let (flow, options) = p.recover_begin("hu@example.com", &codes[1], 1_004).unwrap();
        let made = phone.create(&options);
        p.recover_finish(&flow, &made, 1_004).unwrap();
        assert!(matches!(p.recover_finish(&flow, &made, 1_004), Err(PasskeyError::Refused(_))), "a replay");
        assert_eq!(p.store.read().unwrap().by_email("hu@example.com").unwrap().passkeys.len(), 1, "the new device's alone");
        for lost in &devices {
            assert!(sign_in(&p, lost, "hu@example.com", 1_005).is_err(), "a lost device signs no one in");
        }
        assert!(matches!(p.signin_finish(&stale, &stale_answer, 1_005), Err(PasskeyError::Refused(_))), "nor finishes a flow begun before the recovery");
        assert!(sign_in(&p, &phone, "hu@example.com", 1_006).is_ok());
        assert!(p.recover_begin("hu@example.com", &codes[1], 1_006).is_err(), "the code is spent");
        assert!(p.recover_begin("hu@example.com", &codes[2], 1_006).is_ok(), "the others are not");
        std::fs::remove_dir_all(&d).unwrap();
    }

    // Goal: a person who proves one of their passkeys gets new recovery
    // codes, which replace the old; another device's answer gets none, and
    // the same answer twice gets one set.
    #[test]
    fn new_codes_replace_the_old() {
        let (p, d) = door("codes");
        let phone = Device::new();
        let old = enroll(&p, &phone, "ivo@example.com", 1_000);
        let (flow, options) = p.codes_begin("ivo@example.com", 1_001).unwrap();
        assert!(matches!(p.codes_finish(&flow, &Device::new().get(&options), 1_001), Err(PasskeyError::Refused(_))), "another device's");
        let answer = phone.get(&options);
        let new = p.codes_finish(&flow, &answer, 1_001).unwrap();
        assert!(matches!(p.codes_finish(&flow, &answer, 1_002), Err(PasskeyError::Refused(_))), "a replay");
        assert_eq!(new.len(), RECOVERY_CODES);
        assert!(new.iter().all(|c| !old.contains(c)));
        assert!(p.recover_begin("ivo@example.com", &old[0], 1_002).is_err(), "an old code is spent");
        assert!(p.recover_begin("ivo@example.com", &new[0], 1_002).is_ok(), "a new one works");
        let kept = std::fs::read_to_string(d.join("accounts.json")).unwrap();
        assert!(!kept.contains(&new[0]) && kept.contains(&code_sha256(&new[0])), "a code's hash alone is kept");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A passkey on a device the tests hold: a P-256 key (ring's) that
    /// answers as a browser's authenticator does for `home.example.com`,
    /// user verified, its counter always 0 (as a synced passkey keeps it),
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
        /// (user present and verified; `made` adds the credential), and a
        /// counter of 0.
        fn data(&self, made: bool) -> Vec<u8> {
            use ring::signature::KeyPair;
            let mut d = Sha256::digest(b"home.example.com").to_vec();
            d.push(if made { 0x45 } else { 0x05 });
            d.extend_from_slice(&[0; 4]);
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
            let data = self.data(true);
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
            let data = self.data(false);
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

    /// `email`'s account, enrolled by an invite with `device`: its
    /// recovery codes.
    fn enroll(p: &Passkeys, device: &Device, email: &str, now: i64) -> Vec<String> {
        let t = p.invite(email, 3600, now).unwrap();
        let (flow, options) = p.enroll_begin(&t, now).unwrap();
        p.enroll_finish(&flow, &device.create(&options), now).unwrap()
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
