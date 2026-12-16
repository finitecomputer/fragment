//! Frames (docs/api.md, Frame sessions): the platform's own page (the
//! shell) shows fragments, each on an origin of its own, and a
//! computer's ports in frames, signed in as the person looking at it.
//! These are the pure decisions under that: which
//! navigation may mint a frame's sign-in, which pages may show a frame's
//! answer, and what may be named there as an origin.

/// Whether `s` is an origin as a browser names one in `Origin`: `http` or
/// `https`, a host, a port only when it is not the scheme's default, and
/// nothing else (no user, no path, not even `/`, no query). Only such a
/// string goes into a `frame-ancestors` source or a `postMessage` target:
/// anything else could widen what it names (a path, a wildcard, a second
/// source after a space or a `;`).
pub fn is_origin(s: &str) -> bool {
    let Ok(url) = url::Url::parse(s) else { return false };
    let web = matches!(url.scheme(), "http" | "https");
    // A URL's host may hold what a CSP source reads as more than a name
    // (`*` is no forbidden host code point), so a domain is held to the
    // letters, digits, dots and dashes hostnames are made of.
    let host = match url.host() {
        Some(url::Host::Domain(d)) => d.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-'),
        Some(url::Host::Ipv4(_) | url::Host::Ipv6(_)) => true,
        None => false,
    };
    // the serialization is the browser's own form: a trailing slash, an
    // upper-case host, a default port, or a user each make it differ
    web && host && url.origin().ascii_serialization() == s
}

/// Whether a request is a frame of a page on its own origin, by the Fetch
/// Metadata it carries (which no page's script sets): a frame's navigation
/// (`Sec-Fetch-Dest: iframe` or `frame`, `Sec-Fetch-Mode: navigate`) that
/// a page on the same origin started (`Sec-Fetch-Site: same-origin`, which
/// a redirect keeps only when every hop to it was same-origin too). On the
/// platform's origin that page is the platform's own, and only such a
/// request mints a frame's sign-in (`/auth/frame`). A page on any other
/// origin, a fragment's (its author's code) included, sends `same-site` or
/// `cross-site`; a top-level visit, a fetch, an image, an `object` or an
/// `embed` another dest or mode; a browser from before 2023 none at all.
pub fn platform_frame(dest: &str, mode: &str, site: &str) -> bool {
    let framed = matches!(dest, "iframe" | "frame");
    framed && mode == "navigate" && site == "same-origin"
}

/// Where the platform's own pages show (the shell, and the pages it
/// frames): on the platform's origin and, on a platform one other site's
/// page embeds (`FRAGMENT_EMBEDDED_BY`: a private home's, which
/// finite.chat frames; docs/api.md, Embedded), in that page too. A
/// browser checks `frame-ancestors` against every ancestor of a frame,
/// not its parent alone, so each policy that lets the platform's pages
/// frame an answer names the embedder beside them, and only through this.
/// The embedder is trusted as the platform's own pages are: it can lay
/// what it frames under a click of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    platform: String,
    embedder: Option<String>,
}

/// Why `embedder` may not show `platform`'s pages, if it may not (both
/// origins, `is_origin`):
///
/// - Not over https: a CSP's `http:` source admits its `https:` twin
///   too, another origin. A dev stack's own machine (`localhost`, a
///   `*.localhost`, a loopback address) is the exception.
/// - The platform's own site: within one site a browser sends the
///   platform's top-level cookie into the frame beside the one it keeps
///   for the embedder, under one name, so the frame could act as another
///   session. Each host's site is taken as its last two labels (no Public
///   Suffix List here): that refuses more than a browser's sites would
///   (`a.co.uk` and `b.co.uk`), never less.
pub fn embedder_refused(embedder: &str, platform: &str) -> Option<&'static str> {
    let (Ok(e), Ok(p)) = (url::Url::parse(embedder), url::Url::parse(platform)) else { return Some("an embedder and its platform are origins") };
    let this_machine = |u: &url::Url| match u.host() {
        Some(url::Host::Domain(d)) => d == "localhost" || d.ends_with(".localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    let site = |u: &url::Url| {
        let host = u.host_str().unwrap_or("");
        let labels: Vec<&str> = host.rsplitn(3, '.').take(2).collect();
        let parent = match u.host() {
            Some(url::Host::Domain(_)) => labels.into_iter().rev().collect::<Vec<_>>().join("."),
            _ => host.to_string(),
        };
        (u.scheme().to_string(), parent)
    };
    if e.scheme() != "https" && !this_machine(&e) {
        return Some("an embedder is served over https (a dev stack's own machine aside)");
    }
    if site(&e) == site(&p) {
        return Some("an embedder is another site than the platform's");
    }
    None
}

impl Shown {
    pub fn new(platform: &str, embedder: Option<&str>) -> Shown {
        assert!(is_origin(platform), "the platform is named by its origin: {platform:?}");
        assert!(embedder.is_none_or(is_origin), "an embedder is named by its origin: {embedder:?}");
        if let Some(why) = embedder.and_then(|e| embedder_refused(e, platform)) {
            panic!("{why}: {embedder:?} for {platform:?}");
        }
        Shown { platform: platform.to_string(), embedder: embedder.map(str::to_string) }
    }

    /// The sources naming the platform's pages in another origin's
    /// policy (a fragment's, a computer's).
    pub fn elsewhere(&self) -> String {
        self.and(&self.platform)
    }

    /// The sources naming the platform's pages in its own origin's policy
    /// (a page the shell frames: `/auth/frame`, a notice).
    pub fn at_home(&self) -> String {
        self.and("'self'")
    }

    /// The sources that may frame the shell's page itself: the embedder's
    /// page alone, or none.
    pub fn shell(&self) -> String {
        self.embedder.clone().unwrap_or_else(|| "'none'".to_string())
    }

    /// Whether another site's page shows the platform's, which
    /// `X-Frame-Options` cannot name: a page that sends it to a browser
    /// without CSP sends it only when not.
    pub fn embedded(&self) -> bool {
        self.embedder.is_some()
    }

    fn and(&self, first: &str) -> String {
        let named = match &self.embedder {
            Some(embedder) => format!("{first} {embedder}"),
            None => first.to_string(),
        };
        assert!(!named.contains([';', ',']), "one directive's sources");
        named
    }
}

/// Whom a fragment's answer to a frame's navigation was made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Framed {
    /// A live frame session the platform's mint made: the person, in a
    /// frame of the platform's page (or of their page's own there).
    Session,
    /// The fragment's own page framing it (`same-origin`), as whoever its
    /// cookies there name.
    OwnPage,
    /// Any other page's frame: no cookie of the person's counts there, so
    /// the answer is the one a stranger opening the URL gets.
    Stranger,
}

/// The `frame-ancestors` of a fragment's answer to a frame's navigation:
/// the pages that may show it.
///
/// - A frame session's answer shows only in the platform's page, the one
///   its mint was for, and in this origin's own frames there (a chat's
///   PDF in a frame of the chat's page: Paul, 2026-10-23, whose PDF showed
///   the browser's refused frame): before the Public Suffix List lists
///   the fragments' domain, every fragment shares the frame cookie's
///   partition, so another fragment framing this one (in the shell, or
///   anywhere) sends it too, and only this header keeps the answer out of
///   that frame. Every ancestor must be named, so `'self'` lets no other
///   page in (another fragment's frame is an ancestor of anything inside
///   it), and a page of this origin, which acts as the person in its frame
///   already (its fetches carry the cookie), gains nothing by framing its
///   own.
/// - The fragment's own page framing itself keeps to this origin's pages.
/// - A stranger's answer may show in this origin's pages and the
///   platform's (the shell shows a public fragment to someone signed out).
///   It acts for no one, and no other page may lay it under a click.
///
/// The platform's pages are wherever they show (`Shown`).
pub fn ancestors(framed: Framed, shown: &Shown) -> String {
    match framed {
        Framed::Session | Framed::Stranger => format!("'self' {}", shown.elsewhere()),
        Framed::OwnPage => "'self'".to_string(),
    }
}

/// The `frame-ancestors` of a frame session's answer, for the page its
/// mint named (`embedder`): the platform's (`ancestors`), or one of its
/// person's places (FIN-1266, `places`), whose own page shows this
/// deployment's fragments in its frames. Every ancestor is named, so it
/// shows in that place's page and this origin's own frames there alone:
/// not the platform's, nor another place's.
pub fn session_ancestors(embedder: &str, shown: &Shown) -> String {
    if embedder == shown.platform {
        return ancestors(Framed::Session, shown);
    }
    assert!(is_origin(embedder), "an embedder is named by its origin: {embedder:?}");
    format!("'self' {embedder}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: only a browser's own form of an origin is one, since it goes
    /// into a header that decides who may frame a signed-in page. Method:
    /// the platform's forms on fragment.club and on the e2e's nodes, then
    /// every near miss that would widen or bend the source.
    #[test]
    fn origins() {
        for valid in ["https://fragment.club", "http://127.0.0.1:8790", "http://fragment.localhost:8790", "https://a--b.fragment.boats", "http://[::1]:8790"] {
            assert!(is_origin(valid), "{valid}");
        }
        for invalid in [
            "",
            "'self'",
            "*",
            "https://fragment.club/",
            "https://fragment.club/chat",
            "https://fragment.club?x=1",
            "https://fragment.club#x",
            "https://FRAGMENT.club",
            "https://fragment.club:443",
            "http://127.0.0.1:80",
            "https://user@fragment.club",
            "https://fragment.club https://evil.example",
            "https://fragment.club; script-src *",
            "https://*.fragment.boats",
            "fragment.club",
            "//fragment.club",
            "ws://fragment.club",
            "javascript:alert(1)",
            "data:text/html,x",
            "file:///etc/passwd",
        ] {
            assert!(!is_origin(invalid), "{invalid:?}");
        }
    }

    /// Goal: a frame of a page on the platform's own origin, and nothing
    /// else, may mint. Method: the one shape that passes, then each header
    /// changed to every value a browser sends instead (and none).
    #[test]
    fn only_a_frame_of_the_platforms_own_page_mints() {
        assert!(platform_frame("iframe", "navigate", "same-origin"));
        assert!(platform_frame("frame", "navigate", "same-origin"));
        for dest in ["document", "object", "embed", "empty", "image", "script", "style", "worker", "fencedframe", ""] {
            assert!(!platform_frame(dest, "navigate", "same-origin"), "dest {dest:?}");
        }
        for mode in ["cors", "no-cors", "same-origin", "websocket", ""] {
            assert!(!platform_frame("iframe", mode, "same-origin"), "mode {mode:?}");
        }
        for site in ["same-site", "cross-site", "none", ""] {
            assert!(!platform_frame("iframe", "navigate", site), "site {site:?}");
        }
        assert!(!platform_frame("IFRAME", "navigate", "same-origin"), "browsers send these in lower case");
    }

    /// Goal: a frame's answer names the platform's exact origin or this
    /// origin's own pages, never another's, and one framed by this origin's
    /// own page those alone. Method: each case for the platform on
    /// fragment.club and on a dev node.
    #[test]
    fn frame_ancestors() {
        for platform in ["https://fragment.club", "http://127.0.0.1:8790"] {
            let shown = Shown::new(platform, None);
            assert_eq!(ancestors(Framed::Session, &shown), format!("'self' {platform}"));
            assert_eq!(ancestors(Framed::OwnPage, &shown), "'self'");
            assert_eq!(ancestors(Framed::Stranger, &shown), format!("'self' {platform}"));
        }
    }

    /// Goal: a frame session minted for a person's place shows in that
    /// place's page alone, and one minted for the platform's as before.
    /// Method: each embedder, with and without a platform embedder of its
    /// own, and one that is no origin.
    #[test]
    fn a_places_frame_session_shows_in_that_place_alone() {
        for shown in [Shown::new("https://finite.chat", None), Shown::new("https://finite.chat", Some("https://home.finite.house"))] {
            assert_eq!(session_ancestors("https://finite.chat", &shown), ancestors(Framed::Session, &shown));
            assert_eq!(session_ancestors("https://alice.homes.finite.house", &shown), "'self' https://alice.homes.finite.house");
        }
        let shown = Shown::new("https://finite.chat", None);
        assert!(std::panic::catch_unwind(|| session_ancestors("https://a.example https://b.example", &shown)).is_err());
    }

    /// Goal: on a platform another site's page embeds, every policy that
    /// lets the platform's pages frame an answer names that page too (a
    /// browser checks each ancestor), and the shell's own page shows in
    /// that page alone; without one, nothing changes. Method: each
    /// source list, embedded and not.
    #[test]
    fn an_embedder_is_named_wherever_the_platform_is() {
        let alone = Shown::new("https://h1.example", None);
        assert_eq!((alone.elsewhere(), alone.at_home(), alone.shell(), alone.embedded()), ("https://h1.example".into(), "'self'".into(), "'none'".into(), false));
        let embedded = Shown::new("https://h1.example", Some("https://finite.chat"));
        assert_eq!(embedded.elsewhere(), "https://h1.example https://finite.chat");
        assert_eq!(embedded.at_home(), "'self' https://finite.chat");
        assert_eq!(embedded.shell(), "https://finite.chat");
        assert!(embedded.embedded());
        assert_eq!(ancestors(Framed::Session, &embedded), "'self' https://h1.example https://finite.chat");
        assert_eq!(ancestors(Framed::Stranger, &embedded), "'self' https://h1.example https://finite.chat");
        assert_eq!(ancestors(Framed::OwnPage, &embedded), "'self'");
    }

    #[test]
    #[should_panic(expected = "the platform is named by its origin")]
    fn a_platform_that_is_no_origin_is_never_named() {
        Shown::new("https://fragment.club https://evil.example", None);
    }

    // Goal: an embedder is https (a dev stack's own machine aside) and
    // another site than the platform's; its last two labels stand for its
    // site, so a doubt refuses.
    #[test]
    fn an_embedder_is_another_site_over_https() {
        for (embedder, platform) in [
            ("https://finite.chat", "https://ada.homes.finite.house"),
            ("http://embedder.localhost:8791", "http://127.0.0.1:8790"),
            ("https://finite.chat", "http://h.fragment.localhost:8790"),
        ] {
            assert_eq!(embedder_refused(embedder, platform), None, "{embedder} for {platform}");
        }
        for (embedder, platform, why) in [
            ("http://portal.example.com", "https://home.example.com", "https"),
            ("https://portal.example.com", "https://home.example.com", "another site"),
            ("https://example.com", "https://home.example.com", "another site"),
            ("https://a.b.example.com", "https://c.example.com:8443", "another site"),
            ("https://a.co.uk", "https://b.co.uk", "another site"),
            ("http://127.0.0.1:9000", "http://127.0.0.1:8790", "another site"),
            ("https://home.example.com", "https://home.example.com", "another site"),
        ] {
            let refused = embedder_refused(embedder, platform);
            assert!(refused.is_some_and(|r| r.contains(why)), "{embedder} for {platform}: {refused:?}");
        }
        assert!(std::panic::catch_unwind(|| Shown::new("https://home.example.com", Some("https://portal.example.com"))).is_err());
    }

    #[test]
    #[should_panic(expected = "an embedder is named by its origin")]
    fn an_embedder_that_is_no_origin_is_never_named() {
        Shown::new("https://h1.example", Some("https://finite.chat 'unsafe-inline'"));
    }
}
