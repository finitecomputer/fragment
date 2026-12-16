//! A person's places (FIN-1266; docs/api.md, "Places"): this deployment,
//! and the private homes it lists as theirs (`private_home`), each a cell
//! of its own that the person's shell there reaches this one from. A
//! place acts here with a key of its own, paired to its person with no
//! page between: signed in here, the browser comes from the place's page
//! to `PAIR_PATH`, and a one-use ticket goes back to that place alone
//! (`paired_url`), which redeems it signed by the key the ticket names.
//! A ticket sent anywhere else, or redeemed by another key, pairs no one.
//! The same key opens what a browser cannot sign: its live list, through
//! a one-use ticket bound to its place's origin, and a fragment's page in
//! a frame of its place's page. These are the pure decisions under that:
//! what a ticket and a state are, where a pairing's ticket goes, which
//! origins the API answers across origins, and what it says to them.

use crate::frames;
use crate::private_home::Home;

/// The page here a place's page sends the browser to, signed in, to pair
/// its key: `?for=<its origin>&key=<npub>&state=<its own>`.
pub const PAIR_PATH: &str = "/places/pair";
/// Where at a place its pairing's ticket goes: its own page, which hands
/// it to the place to redeem.
pub const PAIRED_PATH: &str = "/auth/paired";
/// A pairing's ticket lives for one trip through the browser.
pub const PAIR_TICKET_TTL_MS: i64 = 2 * 60 * 1000;
/// A live list's ticket lives until its socket opens, at once.
pub const WATCH_TICKET_TTL_MS: i64 = 60 * 1000;
/// Tickets one person has waiting at most, of each kind: their newest.
pub const TICKETS_PER_IDENTITY_MAX: usize = 8;
/// A ticket: 32 random bytes, in lower-case hex.
pub const TICKET_HEX: usize = 64;
/// A place's `state`, given back with its ticket as it came: enough
/// randomness to be its own, and nothing a URL's fragment must escape.
pub const STATE_MIN: usize = 16;
pub const STATE_MAX: usize = 128;

/// What a ticket opens, as kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ticket {
    /// A key joins its person, as their place's (`POST /api/places/pair`).
    Pair,
    /// The person's live list, from their place's page
    /// (`GET /api/fragments/watch?ticket=`).
    Watch,
}

impl Ticket {
    pub fn as_str(self) -> &'static str {
        match self {
            Ticket::Pair => "pair",
            Ticket::Watch => "watch",
        }
    }

    pub fn ttl_ms(self) -> i64 {
        match self {
            Ticket::Pair => PAIR_TICKET_TTL_MS,
            Ticket::Watch => WATCH_TICKET_TTL_MS,
        }
    }
}

/// Whether `t` is a ticket as one is minted.
pub fn ticket_ok(t: &str) -> bool {
    t.len() == TICKET_HEX && t.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether `s` is a place's state: `STATE_MIN` to `STATE_MAX` letters,
/// digits, `-` and `_`.
pub fn state_ok(s: &str) -> bool {
    (STATE_MIN..=STATE_MAX).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The place whose origin is `origin`, among those listed: none when the
/// deployment lists no home there.
pub fn listed<'a>(homes: &'a [Home], origin: &str) -> Option<&'a Home> {
    homes.iter().find(|h| h.origin() == origin)
}

/// Where the browser goes with a pairing's ticket: the place's own page,
/// the ticket and its state in the URL's fragment, which no server is
/// sent and no `Referer` carries.
pub fn paired_url(origin: &str, ticket: &str, state: &str) -> String {
    assert!(frames::is_origin(origin), "a place is named by its origin");
    assert!(ticket_ok(ticket) && state_ok(state), "a ticket and a state are checked before they go");
    format!("{origin}{PAIRED_PATH}#ticket={ticket}&state={state}")
}

/// The methods a place's page may call the API with across origins.
pub const ALLOW_METHODS: &str = "GET, POST, PUT, DELETE";
/// The headers it may send: a signature, a body's type, a cache's tag.
pub const ALLOW_HEADERS: &str = "authorization, content-type, if-none-match";
/// The headers it may read: a cache's tag, and the release that answered.
pub const EXPOSE_HEADERS: &str = "etag, x-fragment-deploy";
/// How long a browser keeps a preflight's answer.
pub const PREFLIGHT_MAX_AGE_S: u32 = 600;

/// What the API answers across origins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cors {
    /// Nothing: the answer is this origin's alone.
    None,
    /// A preflight from a listed place's page: answered here, with what
    /// it may send, and nothing else done.
    Preflight(String),
    /// A signed call from a listed place's page: its answer, readable
    /// there.
    Answer(String),
}

/// What the API (`/api/…`) says across origins to a request from
/// `origin`: only a place the deployment lists (`homes`), and only a
/// signed call's answer (`Authorization`), never a cookie's: no answer
/// here allows credentials, so a person's session never acts from
/// another page. A preflight (`OPTIONS` asking for a method) is the
/// browser's, before a signed call.
pub fn cors(path: &str, method: &str, origin: Option<&str>, signed: bool, preflight: bool, homes: &[Home]) -> Cors {
    let Some(origin) = origin.filter(|o| path.starts_with("/api/") && listed(homes, o).is_some()) else {
        return Cors::None;
    };
    match (method, preflight, signed) {
        ("OPTIONS", true, _) => Cors::Preflight(origin.to_string()),
        ("OPTIONS", ..) => Cors::None,
        (_, _, true) => Cors::Answer(origin.to_string()),
        _ => Cors::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(door: &str) -> Home {
        Home { key: "a".repeat(64), door: door.to_string() }
    }

    /// Goal: a ticket and a state are only what is minted and given, since
    /// both go into a URL's fragment and a ticket into a query. Method:
    /// each shape that passes, then each near miss.
    #[test]
    fn tickets_and_states() {
        assert!(ticket_ok(&"0123456789abcdef".repeat(4)));
        for bad in ["", &"a".repeat(63), &"a".repeat(65), &"A".repeat(64), &"g".repeat(64), &format!("{}&", "a".repeat(63))] {
            assert!(!ticket_ok(bad), "{bad:?}");
        }
        assert!(state_ok("abcDEF0123456789"));
        assert!(state_ok(&"x_-".repeat(42)));
        for bad in ["", "short", &"a".repeat(STATE_MAX + 1), "abcdefghijklmno&", "abcdefghijklmno#", "abcdefghijklmn o", "abcdefghijklmnoé"] {
            assert!(!state_ok(bad), "{bad:?}");
        }
    }

    /// Goal: a pairing's ticket goes to the place's own page alone, in the
    /// URL's fragment. Method: the URL built, and what it refuses to build.
    #[test]
    fn a_ticket_goes_to_the_place_alone() {
        let (t, s) = ("ab".repeat(32), "s".repeat(16));
        assert_eq!(paired_url("https://home.example", &t, &s), format!("https://home.example/auth/paired#ticket={t}&state={s}"));
        for origin in ["https://home.example/", "https://home.example/x", "https://*.example"] {
            assert!(std::panic::catch_unwind(|| paired_url(origin, &t, &s)).is_err(), "{origin:?}");
        }
        assert!(std::panic::catch_unwind(|| paired_url("https://home.example", "nope", &s)).is_err());
    }

    /// Goal: the API answers across origins only a listed place's page,
    /// only on `/api/`, and only a signed call or its preflight. Method:
    /// each request shape from a listed home, an unlisted one, and none.
    #[test]
    fn only_a_listed_place_reads_a_signed_answer() {
        let homes = [home("https://alice.homes.example"), home("http://localhost:9000/door")];
        let at = |path: &str, method: &str, origin: Option<&str>, signed: bool, preflight: bool| cors(path, method, origin, signed, preflight, &homes);
        let home = Some("https://alice.homes.example");
        assert_eq!(at("/api/identities/me", "GET", home, true, false), Cors::Answer("https://alice.homes.example".into()));
        assert_eq!(at("/api/f/x--abcd/session", "POST", Some("http://localhost:9000"), true, false), Cors::Answer("http://localhost:9000".into()));
        assert_eq!(at("/api/fragments", "OPTIONS", home, false, true), Cors::Preflight("https://alice.homes.example".into()));
        // a cookie's call, an OPTIONS that is no preflight, another path
        assert_eq!(at("/api/identities/me", "GET", home, false, false), Cors::None);
        assert_eq!(at("/api/fragments", "OPTIONS", home, false, false), Cors::None);
        for path in ["/", "/settings", "/auth/login", "/places/pair", "/apix", "/cli/begin"] {
            assert_eq!(at(path, "GET", home, true, false), Cors::None, "{path}");
        }
        // another origin, near misses of a listed one, and none
        for origin in ["https://bob.homes.example", "https://alice.homes.example/", "https://ALICE.homes.example", "http://alice.homes.example", "https://alice.homes.example:443", "null", ""] {
            assert_eq!(at("/api/identities/me", "GET", Some(origin), true, false), Cors::None, "{origin:?}");
            assert_eq!(at("/api/identities/me", "OPTIONS", Some(origin), false, true), Cors::None, "{origin:?}");
        }
        assert_eq!(at("/api/identities/me", "GET", None, true, false), Cors::None);
        assert_eq!(cors("/api/identities/me", "GET", home, true, false, &[]), Cors::None, "no home listed, no origin answered");
    }
}
