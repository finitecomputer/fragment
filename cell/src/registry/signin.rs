//! Sign-in (docs/api.md, Sign-in): people come from WorkOS. A verified
//! `(issuer, subject)` signs a person in; their first sign-in makes them,
//! named by the npub of a key the registry makes and keeps sealed for them
//! (docs/cloudflare-v1.md, decisions 45 and 46). Each sign-in's email is
//! WorkOS-verified, and an email names at most one person: another
//! person's is refused, never merged. Browsers hold sessions.
//! A platform session lives on the platform origin; each fragment origin
//! gets its own site session through a single-use redemption the platform
//! mints (finite-sites ADR 0025), so one fragment's cookie means nothing on
//! another. Every session is looked up live on each request, and logging
//! out ends the platform session and every site session made from it.
//! A CLI key joins a person when the person types its code in a signed-in
//! browser (`fragment_core::cli_code`): the key asks for one by signing
//! `POST /cli/begin` (checked by the router), its person types it at `/cli`
//! and adds the key with a second press, and the CLI only waits until its
//! key works. A code is kept as its SHA-256 for ten minutes and spent once,
//! and a person's wrong codes are counted (`cli_misses`).
//!
//! Tokens and states are 32 random bytes; the cell keeps their SHA-256.
//!
//! A frame's session (docs/api.md, Frame sessions) is a site session bound to
//! the origin of the page that framed it (`embedder`): minted from the
//! platform session for a frame of the platform's own page (the shell's
//! tabs: `/auth/frame`, whose embedder is the platform's origin), redeemed
//! only in a frame, and looked up only as a frame's.
//!
//! A person's yes to a fragment that is not theirs or shared with them
//! ("Continue to X as you?") is remembered (`consents`) until they sign
//! out of it there.
//!
//! Site sessions, their redemptions and yeses are kept by the fragment's
//! name and the life they are its (its npub: `fragment_core::site_signin`),
//! which the fragment names: a member's mint names the life that knew
//! them, a yes the life it was given to (`mint`), and a redemption carries
//! its life to the session it makes (`redeem`). A row acts only for its
//! own life, so no one is signed in to, or said yes to, a name's new life
//! by an earlier one. A create forgets the rows of the name's earlier
//! lives, and a delete its own life's (`forget_site`). Rows from before
//! lives were kept are bound to the life holding their name once, on the
//! alarm (`bind_lives`).
//!
//! A person's approved key (an iPhone's) has no browser, so no platform
//! session: it signs `POST /api/f/{name}/session` for a top-level
//! redemption (`mint`), minted from a parent session of the key's own
//! (`key_parent`: `sessions.device_key`, one a key, made on its first mint
//! and again once it expires). That parent's token is never kept, so it is no bearer
//! session; it only lends its lifetime, and its key, to the site sessions
//! redeemed from it, each of which lives only while that key is still its
//! person's: revoking the key ends them, and its unspent redemptions.
//!
//! Every sign-in table is bounded: a pending sign-in, and a CLI's code, is
//! kept through the fleet's next `FRAGMENT_SIGNINS_PENDING_MAX` starts of
//! its kind (default
//! `limits::SIGNINS_PENDING_MAX_DEFAULT`), a platform session keeps its
//! newest `REDEMPTIONS_PER_SESSION_MAX` unspent redemptions and its newest
//! `SITE_SESSIONS_PER_FRAGMENT_MAX` top-level sessions and as many frame
//! sessions on each fragment, a person their newest `CONSENTS_MAX` yeses,
//! `cli_misses` one row a person, forgotten with its window, and a key its
//! newest `cli_code::CODES_PER_KEY_MAX` codes; the begins of each address,
//! and of the fleet, are counted a minute (`RegistryCell::cli_begins`).
//! Expired rows go in batches on the Registry's alarm, never on a request:
//! an anonymous `/auth/login` must not scan the tables every signed
//! request waits on.

use fragment_core::roundtrip;

use super::*;

pub(super) const LOGIN_TTL_MS: i64 = 10 * 60 * 1000;
const _: () = assert!(LOGIN_TTL_MS == roundtrip::TTL_S * 1000, "a sign-in lives as long as the cookie binding it");
pub const SESSION_TTL_MS: i64 = 30 * 24 * 3600 * 1000;

const _: () = assert!(limits::SIGNINS_PENDING_MAX_DEFAULT >= 1 && limits::SITE_SESSIONS_PER_FRAGMENT_MAX >= 1 && limits::REDEMPTIONS_PER_SESSION_MAX >= 1);
