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
/// Where a place redeems its pairing's ticket, signed by the key it names.
pub const PAIR_API_PATH: &str = "/api/places/pair";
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

/// A home's config at most, as `FRAGMENT_HOME_OF` gives it.
pub const HOME_OF_BYTES_MAX: usize = 4 * 1024;
/// An owner's email at most (RFC 5321's path).
pub const EMAIL_BYTES_MAX: usize = 254;
/// What a fragments' origin names a fragment's name by.
pub const NAME_MARK: &str = "{name}";

/// The other place a private home is its owner's at (`FRAGMENT_HOME_OF`;
/// FIN-1266): the platform its key pairs with (`platform`, an origin),
/// where that platform's fragments are (`fragments`, an origin with
/// `{name}` for a fragment's name: `https://{name}.finite.chat`), and
/// whose the home is (`email`, its owner's, as that platform's account
/// names them). The home's shell shows that platform's things beside its
/// own, through a key the home keeps for its owner alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeOf {
    pub platform: String,
    pub fragments: String,
    pub email: String,
}

impl HomeOf {
    /// Where the platform's fragments' pages are, as a CSP source names
    /// them: every name under the host past the template's first label
    /// (`https://*.finite.chat`), its port kept.
    pub fn fragments_source(&self) -> String {
        let at = self.fragments.find(NAME_MARK).expect("a fragments' origin is checked as it is read");
        let (scheme, rest) = self.fragments.split_at(at);
        let parent = rest.split_once('.').expect("a fragments' origin has a host under its name's label").1;
        format!("{scheme}*.{parent}")
    }

    /// Where the platform's live list's socket is: its origin, by the
    /// socket's scheme.
    pub fn socket_origin(&self) -> String {
        match self.platform.strip_prefix("https://") {
            Some(host) => format!("wss://{host}"),
            None => format!("ws://{}", self.platform.strip_prefix("http://").expect("a platform is http or https")),
        }
    }
}

/// A URL a home signs a call to, at most.
pub const SIGNED_URL_BYTES_MAX: usize = 2048;

/// Whether a home signs its owner's shell's call `method url` with its key
/// (`payload`, the body's SHA-256 when it sends one): a call to its own
/// platform's API alone (`platform`, an origin; the URL under `/api/`,
/// written as a URL writes itself, no fragment), by a method that API
/// takes. Its key acts as its owner there, so it signs nothing for
/// anywhere else.
pub fn sign_ok(platform: &str, method: &str, url: &str, payload: Option<&str>) -> bool {
    let Ok(u) = url::Url::parse(url) else { return false };
    let method_ok = matches!(method, "GET" | "POST" | "PUT" | "DELETE");
    let payload_ok = payload.is_none_or(|p| p.len() == 64 && p.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    let there = u.origin().ascii_serialization() == platform && u.path().starts_with("/api/") && u.fragment().is_none() && u.as_str() == url;
    method_ok && payload_ok && there && url.len() <= SIGNED_URL_BYTES_MAX
}

/// Whether `origin` is one a home may name its platform by: an origin
/// (`frames::is_origin`), over https, or http on loopback alone (dev and
/// the e2e), as a home's own door is held (`private_home::door_ok`).
fn platform_ok(origin: &str) -> bool {
    let Ok(u) = url::Url::parse(origin) else { return false };
    let loopback = matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    frames::is_origin(origin) && (u.scheme() == "https" || (u.scheme() == "http" && loopback))
}

/// `FRAGMENT_HOME_OF`: `{"platform", "fragments", "email"}`. The platform
/// an origin (`platform_ok`); its fragments an origin of the platform's
/// scheme whose host's first label starts with `{name}` under at least
/// one more, which a name (`x`) makes an origin; the email one address.
pub fn parse_home_of(json: &str) -> Result<HomeOf, String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Given {
        platform: String,
        fragments: String,
        email: String,
    }
    if json.len() > HOME_OF_BYTES_MAX {
        return Err(format!("at most {HOME_OF_BYTES_MAX} bytes"));
    }
    let g: Given = serde_json::from_str(json).map_err(|e| format!("a JSON object of {{\"platform\", \"fragments\", \"email\"}}: {e}"))?;
    if !platform_ok(&g.platform) {
        return Err(format!("{:?} is not a platform's origin: https://<host>[:port], as a URL writes it", g.platform));
    }
    let scheme = g.platform.split_once("://").map_or("", |(s, _)| s);
    let template = g.fragments.strip_prefix(&format!("{scheme}://{NAME_MARK}"));
    let named = g.fragments.replace(NAME_MARK, "x");
    let fragments_ok = g.fragments.matches(NAME_MARK).count() == 1
        && template.is_some_and(|rest| rest.split(':').next().is_some_and(|host| host.contains('.') && !host.ends_with('.')))
        && frames::is_origin(&named);
    if !fragments_ok {
        return Err(format!("{:?} is not the platform's fragments' origin: {scheme}://{NAME_MARK}.<host>[:port]", g.fragments));
    }
    let (local, domain) = g.email.rsplit_once('@').unwrap_or(("", ""));
    if g.email.len() > EMAIL_BYTES_MAX || local.is_empty() || domain.is_empty() || g.email.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("{:?} is not an owner's email", g.email));
    }
    Ok(HomeOf { platform: g.platform, fragments: g.fragments, email: g.email })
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

    /// Goal: a home names its platform, that platform's fragments and its
    /// owner exactly, so its pages' policies name nothing wider. Method:
    /// each shape read, what it derives, and each near miss refused.
    #[test]
    fn a_home_names_its_platform() {
        let of = |platform: &str, fragments: &str, email: &str| parse_home_of(&serde_json::json!({ "platform": platform, "fragments": fragments, "email": email }).to_string());
        let h = of("https://finite.chat", "https://{name}.finite.chat", "a@example.com").unwrap();
        assert_eq!((h.fragments_source(), h.socket_origin()), ("https://*.finite.chat".into(), "wss://finite.chat".into()));
        let branch = of("https://www--b.preview.example", "https://{name}--b.preview.example", "a@example.com").unwrap();
        assert_eq!(branch.fragments_source(), "https://*.preview.example");
        let local = of("http://127.0.0.1:8790", "http://{name}.fragment.localhost:8790", "a@e2e.test").unwrap();
        assert_eq!((local.fragments_source(), local.socket_origin()), ("http://*.fragment.localhost:8790".into(), "ws://127.0.0.1:8790".into()));
        for (platform, fragments) in [
            ("http://finite.chat", "http://{name}.finite.chat"),
            ("https://finite.chat/", "https://{name}.finite.chat"),
            ("https://finite.chat/x", "https://{name}.finite.chat"),
            ("https://*.finite.chat", "https://{name}.finite.chat"),
            ("https://finite.chat", "http://{name}.finite.chat"),
            ("https://finite.chat", "https://{name}"),
            ("https://finite.chat", "https://x.{name}.finite.chat"),
            ("https://finite.chat", "https://{name}.{name}.finite.chat"),
            ("https://finite.chat", "https://{name}.finite.chat/"),
            ("https://finite.chat", "https://{name}.finite.chat."),
            ("https://finite.chat", "https://{name}.FINITE.chat"),
            ("https://finite.chat", "https://{name}.finite.chat:443"),
        ] {
            assert!(of(platform, fragments, "a@example.com").is_err(), "{platform} {fragments}");
        }
        for email in ["", "a", "@example.com", "a@", "a @example.com", "a@example.com\n", &format!("{}@example.com", "a".repeat(250))] {
            assert!(of("https://finite.chat", "https://{name}.finite.chat", email).is_err(), "{email:?}");
        }
        assert!(parse_home_of(r#"{"platform":"https://finite.chat","fragments":"https://{name}.finite.chat","email":"a@b.c","more":1}"#).is_err());
        assert!(parse_home_of(&"x".repeat(HOME_OF_BYTES_MAX + 1)).is_err());
    }

    /// Goal: a home's key signs its owner's calls to its own platform's
    /// API alone, since it acts as its owner there. Method: calls there
    /// signed, and each near miss (another origin, a page, another
    /// method, a URL not as a URL writes itself, a bad hash) refused.
    #[test]
    fn a_home_signs_for_its_platform_alone() {
        let p = "https://finite.chat";
        let sha = "ab".repeat(32);
        assert!(sign_ok(p, "GET", "https://finite.chat/api/fragments", None));
        assert!(sign_ok(p, "POST", "https://finite.chat/api/f/notes--abcd/session", Some(&sha)));
        assert!(sign_ok(p, "DELETE", "https://finite.chat/api/fragments/notes--abcd?x=1", None));
        for (method, url, payload) in [
            ("GET", "https://evil.example/api/fragments", None),
            ("GET", "https://finite.chat.evil.example/api/fragments", None),
            ("GET", "https://x.finite.chat/api/fragments", None),
            ("GET", "http://finite.chat/api/fragments", None),
            ("GET", "https://finite.chat/places/pair", None),
            ("GET", "https://finite.chat/apix", None),
            ("GET", "https://finite.chat/api/fragments#x", None),
            ("GET", "https://FINITE.chat/api/fragments", None),
            ("GET", "https://finite.chat:443/api/fragments", None),
            ("PATCH", "https://finite.chat/api/fragments", None),
            ("get", "https://finite.chat/api/fragments", None),
            ("POST", "https://finite.chat/api/fragments", Some("AB".repeat(32))),
            ("POST", "https://finite.chat/api/fragments", Some("ab".repeat(31))),
        ] {
            assert!(!sign_ok(p, method, url, payload.as_deref()), "{method} {url} {payload:?}");
        }
        assert!(!sign_ok(p, "GET", &format!("https://finite.chat/api/{}", "x".repeat(SIGNED_URL_BYTES_MAX)), None));
    }
}
