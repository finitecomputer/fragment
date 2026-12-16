//! Serving a fragment's `site/` from its live pin: file lookup, types,
//! caching, cookies, and the Open Graph tags `meta` asks for; and where a
//! browser returns to after signing in.

use url::Url;

use crate::manifest::Meta;

/// A `return=` path the platform keeps for a browser's way back.
pub const RETURN_PATH_MAX_BYTES: usize = 2048;

pub fn mime_for_path(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" | "cjs" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "webp" => "image/webp",
        "txt" => "text/plain; charset=utf-8",
        "md" => "text/markdown; charset=utf-8",
        "wasm" => "application/wasm",
        "pdf" => "application/pdf",
        "xml" => "application/xml",
        "csv" => "text/csv; charset=utf-8",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "webmanifest" => "application/manifest+json",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        _ => "application/octet-stream",
    }
}

/// What a browser makes of a response it opens as a document (a top-level
/// navigation, a frame), by its `Content-Type`: whether the router sandboxes
/// it (`ScriptableMedia`, on every answer of a fragment's origin) or the
/// content plane does (`Page`, on `__file`, where a file is data).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    /// HTML: a page, whose script runs on the origin that served it.
    Page,
    /// SVG and the XML types (`application/xml`, `text/xml`, `text/xsl`,
    /// any `+xml`, `application/xhtml+xml` among them): a picture or data
    /// to the site that uses it, yet, opened directly, a document whose
    /// script runs on the origin as a page's does.
    ScriptableMedia,
    /// Anything else: shown, played, read as text, or downloaded, never a
    /// document of the origin's that runs script (`nosniff`, on every
    /// answer, keeps a browser to the type it names).
    Inert,
}

/// `Opened` for a `Content-Type` header's value, by each type's essence:
/// its `type/subtype`, without parameters, in any case (WHATWG MIME
/// Sniffing, 2.1). A value that names more than one type (`a, b`: an app
/// may append a second, and headers join them) is scriptable media when
/// any of them is: a browser takes the last it can parse, and a reading
/// that disagrees about which must err toward the sandbox. Commas inside a
/// quoted parameter split here too, which only ever adds a part: a type a
/// browser parses begins after a comma and holds none in its essence, so
/// this reads its essence too.
pub fn opened_as(content_type: &str) -> Opened {
    let mut opened = Opened::Inert;
    // bounded by the header's length: one turn per comma
    for named in content_type.split(',') {
        match opened_as_one(named) {
            Opened::ScriptableMedia => return Opened::ScriptableMedia,
            Opened::Page => opened = Opened::Page,
            Opened::Inert => {}
        }
    }
    opened
}

/// `Opened` for one media type (`type/subtype; parameters`).
fn opened_as_one(media_type: &str) -> Opened {
    let essence = media_type.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    let Some((kind, subtype)) = essence.split_once('/') else {
        // no type at all: with nosniff, a browser sniffs no document from it
        return Opened::Inert;
    };
    match (kind, subtype) {
        ("text", "html") => Opened::Page,
        // Blink renders text/xsl as XML too; any +xml covers SVG and XHTML
        ("application", "xml") | ("text", "xml") | ("text", "xsl") => Opened::ScriptableMedia,
        // a type with no name of its own (`image/+xml`, `/svg+xml`) too:
        // whether a browser renders it, the sandbox costs nothing there
        (_, subtype) if subtype.ends_with("+xml") => Opened::ScriptableMedia,
        _ => Opened::Inert,
    }
}

/// The fragment's own organs, hidden from `__files` and `__file`.
pub fn is_machinery(path: &str) -> bool {
    matches!(path, "fragment.json" | "app.mjs" | "rooms.mjs" | "_index.md")
        || ["workflows/", "applib/", "lib/", "node_modules/"].iter().any(|p| path.starts_with(p))
        || path.split('/').any(|seg| seg.starts_with('.'))
}

/// The repo paths a site path may name, in order: `a/` → `site/a/index.html`;
/// `a` → `site/a`, then `site/a/index.html`.
pub fn site_candidates(rest: &str) -> Vec<String> {
    if rest.is_empty() {
        return vec!["site/index.html".into()];
    }
    if let Some(dir) = rest.strip_suffix('/') {
        return vec![format!("site/{dir}/index.html")];
    }
    vec![format!("site/{rest}"), format!("site/{rest}/index.html")]
}

/// Whether `path` is a name the platform's own build gave a file of its
/// release, its bytes' hash in it (`shell.f7db3bbd91f7.js`: 12 hex digits
/// or more, a digit and a letter among them; crates/templates/bundle.rs):
/// the shell's and a blessed template's (cell/src/shell.rs `asset`,
/// cell/src/serve.rs `blessed_page`), kept for good by their name.
///
/// Never a person's own file. A name is no promise that its bytes never
/// change: a file pinned by a wrong guess keeps its old bytes in a browser
/// for a year, and the person's change never shows, while a miss costs a
/// 304. Their site's files are kept for good only where its fragment.json
/// says (`immutable`, `declared_immutable`). Deliberately not pinned by
/// their name alone (FIN-391):
///
/// - a bundler's: Vite's and Rollup's `index-Ikq0sZO3.js`, esbuild's
///   `index-S4M26L7U.js`, webpack's and Parcel's `app.3f9a1c2e.js`,
///   Next.js's `main-3f9a2c1b4d5e6f70.js` (each a site declares instead);
/// - a hand-made, dated or versioned one: `menu-Summer24.css`,
///   `hero-V2final.png`, `report-Nov2024a.pdf`, `styles-col2Grid.css`,
///   `backup.20241105.tar`, `jquery-3.7.1.min.js`;
/// - a UUID or a git SHA in a name: `data-550e8400-e29b-41d4-a716-44665544abcd.json`,
///   `build-3f9a1c2e.js`;
/// - a page, even where a site declares it.
pub fn hashed(path: &str) -> bool {
    let base = path.rsplit('/').next().unwrap_or(path);
    base.split('.').rev().skip(1).any(|part| {
        let b = part.as_bytes();
        b.len() >= 12 && b.iter().all(u8::is_ascii_hexdigit) && b.iter().any(u8::is_ascii_digit) && b.iter().any(u8::is_ascii_alphabetic)
    })
}

/// A site's `immutable` paths as its install stored them, with the live
/// commit they were read from (cell/src/plane.rs `install_code`): they
/// describe that commit's tree alone.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct Declared {
    pub commit: String,
    pub paths: Vec<String>,
}

/// Whether a fragment's own site file (`site_path`, under `site/`), served
/// from the live commit `live`, is kept for good: one the paths stored for
/// that very commit match (`Declared`; file trigger patterns, under
/// `site/`), never a page. Stored for another commit (live moved and its
/// install was refused, or is still to come), stored in another shape, or
/// none: revalidated. Nothing else is kept for good, what its name looks
/// like aside: a dated, versioned or hand-made name (`report-Nov2024a.pdf`,
/// `menu-Summer24.css`) is revalidated.
pub fn declared_immutable(stored: Option<&str>, live: &str, site_path: &str) -> bool {
    let Some(declared) = stored.and_then(|text| serde_json::from_slice::<Declared>(text.as_bytes()).ok()) else { return false };
    declared.commit == live && !live.is_empty() && !mime_for_path(site_path).starts_with("text/html") && declared.paths.iter().any(|p| crate::glob::matches_path(p, site_path))
}

/// Cache policy for a served file, kept for good when `pinned` (its name
/// the platform's hash, `hashed`, or its fragment's declared,
/// `declared_immutable`). Anything behind a share link or membership is
/// `private`: a shared cache must never hand it to someone else.
pub fn cache_control(pinned: bool, public_fragment: bool) -> &'static str {
    match (pinned, public_fragment) {
        (true, _) => pinned_cache(public_fragment),
        (false, true) => "public, max-age=60",
        (false, false) => "private, no-cache",
    }
}

/// Cache policy for bytes whose URL never names other bytes (a hashed
/// file name, a versioned `__file`): kept for good, `private` unless the
/// fragment is public.
pub fn pinned_cache(public_fragment: bool) -> &'static str {
    if public_fragment {
        "public, max-age=31536000, immutable"
    } else {
        "private, max-age=31536000, immutable"
    }
}

/// Whether `v` can be a file's version in `__file?path=&v=` (FIN-340): the
/// commit that last changed it, as its tree row and `files.stat` name it,
/// 40 (SHA-1) or 64 (SHA-256) lowercase hex characters.
pub fn valid_version(v: &str) -> bool {
    matches!(v.len(), 40 | 64) && v.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A site file's entity tag: its tree row's last commit, which with its
/// path names its bytes. A strong validator: the file's bytes change only
/// with a commit that touches it.
pub fn file_etag(last_commit: &str) -> String {
    format!("\"{last_commit}\"")
}

/// A page served with Open Graph tags: its body also follows the live
/// commit's `fragment.json` (its `meta`) and the fragment's name (`og`,
/// `og_tag`), which moves with no commit, so the tag names both too, and
/// is weak (the page is made, not stored).
pub fn page_etag(last_commit: &str, live: &str, og: &str) -> String {
    format!("W/\"{last_commit}.{live}.{og}\"")
}

/// A word naming the Open Graph tags a page carries (`inject_og`) beyond
/// its live commit: its title, which its face sets with no commit.
pub fn og_tag(title: Option<&str>) -> String {
    format!("{:016x}", content_hash(title.unwrap_or("").as_bytes()))
}

/// A hash of bytes compiled into the cell (the browser library, the
/// service worker), taken at build time for their entity tags: 64-bit
/// FNV-1a, which needs no dependency and runs in a `const`. Not for
/// anything an adversary chooses: these bytes are the platform's own.
pub const fn content_hash(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    // bounded: one turn per byte of a constant
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    hash
}

/// The entity tag for a `content_hash`.
pub fn hash_etag(hash: u64) -> String {
    format!("\"{hash:016x}\"")
}

/// Whether an `If-None-Match` header names `etag`, so the answer is 304:
/// `*`, or any of its tags by the weak comparison `If-None-Match` uses
/// (RFC 9110 13.1.2: a `W/` prefix on either side is ignored).
pub fn not_modified(if_none_match: &str, etag: &str) -> bool {
    let opaque = |tag: &str| {
        let tag = tag.trim();
        tag.strip_prefix("W/").unwrap_or(tag).to_string()
    };
    let wanted = opaque(etag);
    // bounded by the header's length: one turn per comma
    if_none_match.trim() == "*" || if_none_match.split(',').any(|tag| opaque(tag) == wanted)
}

/// The share link's cookie on a fragment's origin: HttpOnly, so it is the
/// one place a page's token is (`?view=` sets it and goes on without it).
pub const VIEW_COOKIE: &str = "fragview";

/// An unsigned visitor's cookie on a fragment's origin: a random value
/// whose hash names its anonymous principal.
pub const ANON_COOKIE: &str = "fragment_anon";

/// A query without its `view` pairs, each other pair as it came (not
/// encoded again), or `None` when nothing is left: where a navigation that
/// brought the share link goes on to, and what an app's `fetch` is handed,
/// so no page's code reads the token from its address.
pub fn query_without_view(query: &str) -> Option<String> {
    // bounded by the query's length: one turn per `&`
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| !pair.is_empty() && url::form_urlencoded::parse(pair.as_bytes()).next().is_none_or(|(k, _)| k != "view"))
        .collect();
    let out = kept.join("&");
    assert!(out.len() <= query.len(), "a query loses pairs, never gains them");
    (!out.is_empty()).then_some(out)
}

/// Where a navigation that brought the share link goes on to (its
/// `Location`): its path with one leading `/`, however many it came with
/// (`//evil.example/` or `/\evil.example/` names another host to a
/// browser), and its query without `view`.
pub fn way_on(path: &str, query: Option<&str>) -> String {
    let query = query.and_then(query_without_view).map(|q| format!("?{q}")).unwrap_or_default();
    let location = format!("/{}{query}", path.trim_start_matches(['/', '\\']));
    assert!(!location.starts_with("//") && !location.starts_with("/\\"), "the way on is a path on this origin, never another host");
    assert!(location.split_once('?').is_none_or(|(_, q)| query_without_view(q).as_deref() == Some(q)), "the way on names no `view`");
    location
}

/// One cookie's value from a `Cookie` header.
pub fn cookie<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header.split(';').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k.trim() == name).then(|| v.trim())
    })
}

/// A platform cookie's name: `__Host-` first wherever it can be (https,
/// `Path=/`). Every fragment's page shares its domain with the others,
/// and may set a cookie for all of it; a browser takes a `__Host-` cookie
/// only host-only and Secure, so none such can stand in for the
/// platform's own or another fragment's. Plain http (the dev stack's
/// `*.fragment.localhost`) can hold no such cookie, so there it is the
/// plain name.
pub fn cookie_name(base: &str, secure: bool, path: &str) -> String {
    if secure && path == "/" {
        format!("__Host-{base}")
    } else {
        base.to_string()
    }
}

/// A platform cookie's value on an origin, read under the name it is set
/// by there (`cookie_name`, at `Path=/`) and no other.
pub fn origin_cookie<'a>(header: &'a str, base: &str, secure: bool) -> Option<&'a str> {
    cookie(header, &cookie_name(base, secure, "/"))
}

/// The path a browser returns to after signing in, from the `return=` it
/// brought (a query value, so already percent-decoded once): the path when
/// it is one on this origin, and `/` otherwise.
///
/// Kept: a path that begins with exactly one `/` and holds no byte at or
/// below 0x20, no DEL, and no backslash, and that, percent-decoded once
/// more, still does not begin with `//`, `/\`, or `/` and a control byte.
/// The URL parser trims and drops control bytes and spaces, and a browser
/// reads `\` as `/`: `/ //evil.example` once became the scheme-relative
/// `//evil.example` and left the platform.
pub fn return_path(raw: Option<&str>) -> String {
    match raw {
        Some(path) if returnable(path) => path.to_string(),
        _ => "/".to_string(),
    }
}

/// Where a browser returns to on `base` (an origin, or a fragment's base
/// under one, ending in `/`), from the `return=` it brought: `return_path`
/// joined under `base`, and `base` itself should the join name another
/// origin.
pub fn return_url(base: &Url, raw: Option<&str>) -> Url {
    joined(base, &return_path(raw))
}

fn returnable(path: &str) -> bool {
    let bytes = path.as_bytes();
    if bytes.is_empty() || bytes.len() > RETURN_PATH_MAX_BYTES {
        return false;
    }
    if bytes.iter().any(|&b| b <= 0x20 || b == 0x7f || b == b'\\') {
        return false;
    }
    plain_start(bytes) && plain_start(&percent_decoded(bytes))
}

/// A path that begins with one `/`, not followed by another, a backslash,
/// or a control byte or space (which a parser would drop, leaving `//`).
fn plain_start(path: &[u8]) -> bool {
    match path {
        [b'/'] => true,
        [b'/', next, ..] => !(*next == b'/' || *next == b'\\' || *next <= 0x20 || *next == 0x7f),
        _ => false,
    }
}

/// `bytes` with each `%XX` decoded; a malformed escape stays as it is.
pub(crate) fn percent_decoded(bytes: &[u8]) -> Vec<u8> {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    // bounded: `i` grows by one or three each turn
    while i < bytes.len() {
        let escape = match (bytes[i], bytes.get(i + 1).copied().and_then(hex), bytes.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(high), Some(low)) => Some(high * 16 + low),
            _ => None,
        };
        match escape {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    out
}

/// `path` under `base`, as a path relative to it (`./…`: a colon in its
/// first segment is never read as a scheme, nor a leading `//` as a host),
/// or `base` itself when the result would name another origin. Neither the
/// filter in `return_path` nor the `./` lets that happen; the origin check
/// is the tripwire should both miss a form.
fn joined(base: &Url, path: &str) -> Url {
    assert!(path.starts_with('/'), "a return path begins with /");
    match base.join(&format!(".{path}")) {
        Ok(url) if url.origin() == base.origin() => url,
        _ => base.clone(),
    }
}

pub fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Adds Open Graph tags to a page that has none.
pub fn inject_og(html: &str, name: &str, meta: &Meta, image_url: &str) -> String {
    if html.contains("og:title") {
        return html.to_string();
    }
    // its title as every reader shows it (trimmed; none, or only spaces, its
    // label), so a page reads its name here unambiguously: a title that is
    // the fragment's name in full is said as such, never mistaken for none
    let title = html_escape(crate::face::agent_name(meta.title.as_deref(), name));
    let page_title = if html.contains("<title") { String::new() } else { format!("<title>{title}</title>") };
    let tags = format!(
        r#"<meta property="og:title" content="{title}"><meta property="og:description" content="{}"><meta property="og:image" content="{}"><meta name="twitter:card" content="summary_large_image">{page_title}"#,
        html_escape(meta.description.as_deref().unwrap_or("")),
        html_escape(meta.image.as_deref().unwrap_or(image_url)),
    );
    match html.find("<head>") {
        Some(i) => format!("{}{tags}{}", &html[..i + 6], &html[i + 6..]),
        None => format!("{tags}{html}"),
    }
}

/// Where a page finds the comment picker: its own origin's, whichever
/// address it came by (a claimed one too), so a page is the same bytes at
/// each.
pub const COMMENTS_SRC: &str = "/__comments.js";

/// The comment picker's tag (docs/api.md, Comments; cell/comments.mjs):
/// a script from the fragment's own origin (`src`), asleep until the
/// platform's shell, at `platform`, wakes it over the frame messages. Each
/// page of an app gets it once, after all of its own: nothing in the page is
/// searched for a place (a `</body>` may be words in its script), and a
/// browser puts what follows a document's end in its body.
pub fn inject_comments(html: &str, src: &str, platform: &str) -> String {
    if html.contains("data-fragment-comments") {
        return html.to_string();
    }
    format!(r#"{html}<script type="module" src="{}" data-fragment-comments data-platform="{}"></script>"#, html_escape(src), html_escape(platform))
}

/// A word naming what `inject_comments` adds to a page, for its entity tag:
/// a page the picker joined is another answer than the one before it.
pub const COMMENTS_TAG: &str = "c1";

/// The generated preview image a page without `meta.image` points at.
pub fn preview_svg(name: &str) -> String {
    let h = name.bytes().fold(0u32, |h, c| h.wrapping_mul(31).wrapping_add(c as u32));
    let hue = h % 360;
    let letter = name.chars().next().unwrap_or('f').to_ascii_uppercase();
    let name = html_escape(name);
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="630"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="hsl({hue},65%,22%)"/><stop offset="1" stop-color="hsl({},70%,38%)"/></linearGradient></defs><rect width="1200" height="630" fill="url(#g)"/><circle cx="1050" cy="90" r="220" fill="hsl({},60%,45%)" opacity="0.25"/><text x="80" y="330" font-family="Georgia,serif" font-size="260" fill="hsl({hue},30%,92%)">{letter}</text><text x="84" y="520" font-family="ui-monospace,Menlo,monospace" font-size="44" fill="hsl({hue},25%,80%)">{name}</text></svg>"#,
        (hue + 60) % 360,
        (hue + 120) % 360,
    )
}

#[cfg(test)]
mod tests {
    /// Goal: the comment picker's tag joins a page once, after all of the
    /// page's own, its values escaped. Method: a page whose script holds
    /// `</body>` as words, and which ends without one, keeps them whole.
    #[test]
    fn the_comment_picker_joins_a_page_once_after_its_own() {
        let page = inject_comments("<html><body><p>hi</p></body></html>", "/__comments.js", "https://p.example");
        assert_eq!(page, r#"<html><body><p>hi</p></body></html><script type="module" src="/__comments.js" data-fragment-comments data-platform="https://p.example"></script>"#);
        assert_eq!(inject_comments(&page, "x", "y"), page, "once");
        let words = r#"<body><script>const end = "</body>";</script>"#;
        assert!(inject_comments(words, "s", "p").starts_with(words), "a script's words are never cut");
        assert!(inject_comments("<body></body>", "a\"b", "p").contains("src=\"a&quot;b\""), "escaped");
    }

    /// Goal: a query keeps every pair but the share link's, as it came.
    /// Method: `view` alone, among others, encoded, repeated, and names
    /// that only look like it.
    #[test]
    fn the_share_links_token_leaves_a_query() {
        assert_eq!(query_without_view("view=t0k3n"), None);
        assert_eq!(query_without_view("view"), None);
        assert_eq!(query_without_view("a=1&view=t0k3n&b=x%20y+z"), Some("a=1&b=x%20y+z".into()));
        assert_eq!(query_without_view("vi%65w=t0k3n&q=1"), Some("q=1".into()), "a key is read decoded");
        assert_eq!(query_without_view("view=a&view=b&x="), Some("x=".into()));
        assert_eq!(query_without_view("views=1&preview=2&view_=3"), Some("views=1&preview=2&view_=3".into()));
        assert_eq!(query_without_view("&&a=1&"), Some("a=1".into()));
        assert_eq!(query_without_view(""), None);
    }

    /// Goal: the way on from a share link is a path on this origin, never
    /// another host (an open redirect). Method: paths that a browser reads
    /// as another host, kept as paths here.
    #[test]
    fn the_way_on_stays_on_its_origin() {
        assert_eq!(way_on("/docs/", Some("q=1&view=t&b=2")), "/docs/?q=1&b=2");
        assert_eq!(way_on("/", Some("view=t")), "/");
        assert_eq!(way_on("//evil.example/", Some("view=t")), "/evil.example/");
        assert_eq!(way_on("/\\evil.example/x", Some("view=t&a=1")), "/evil.example/x?a=1");
        assert_eq!(way_on("///\\//x", None), "/x");
        assert_eq!(way_on("", None), "/");
    }

    use super::*;

    #[test]
    fn lookup_and_types() {
        assert_eq!(site_candidates(""), vec!["site/index.html"]);
        assert_eq!(site_candidates("docs/"), vec!["site/docs/index.html"]);
        assert_eq!(site_candidates("a.css"), vec!["site/a.css", "site/a.css/index.html"]);
        assert_eq!(mime_for_path("x/Y.PNG"), "image/png");
        assert_eq!(mime_for_path("noext"), "application/octet-stream");
        assert!(is_machinery("workflows/a.mjs") && is_machinery(".git/x") && is_machinery("a/.env"));
        assert!(!is_machinery("notes/a.md"));
    }

    /// Goal: what opens as a document that runs script is told apart from
    /// a page and from inert bytes by the type's essence alone (audit: an
    /// SVG or XML file on a fragment's origin, opened directly, ran script
    /// there). Method: the scriptable types in the cases and parameters a
    /// header carries them; near misses that must stay inert; joined
    /// values, a quoted comma included, erring toward the sandbox; and each
    /// type `mime_for_path` serves, by its extension.
    #[test]
    fn scriptable_media_by_essence() {
        for scriptable in [
            "image/svg+xml",
            "IMAGE/SVG+XML",
            "image/svg+xml; charset=utf-8",
            " image/svg+xml ;charset=utf-8",
            "\timage/Svg+Xml\t",
            "application/xml",
            "text/xml; charset=utf-8",
            "Text/XSL",
            "application/xhtml+xml",
            "application/rss+xml",
            "application/atom+xml; type=feed",
            "application/vnd.example.thing+xml",
            // joined: any scriptable one counts, wherever it is in the list
            "text/plain, image/svg+xml",
            "image/svg+xml, text/html",
            "image/svg+xml; x=\"a, text/html\"",
            "image/+xml",
            "/svg+xml",
        ] {
            assert_eq!(opened_as(scriptable), Opened::ScriptableMedia, "{scriptable:?}");
        }
        // a quoted comma: a browser reads one HTML value, and so does this
        // (the part after the comma names no type: `image/svg+xml"`)
        for page in ["text/html", "text/html; charset=utf-8", "TEXT/HTML;charset=UTF-8", " text/html ", "text/plain, text/html", "text/html; x=\"a, image/svg+xml\""] {
            assert_eq!(opened_as(page), Opened::Page, "{page:?}");
        }
        for inert in [
            "",
            "image/png",
            "image/svg",
            "image/svg+xmlx",
            "svg+xml",
            "text/markdown; charset=utf-8",
            "text/plain; charset=image/svg+xml",
            "text/javascript; charset=utf-8",
            "application/json",
            "application/pdf",
            "application/octet-stream",
            "text/htmlx",
            "texthtml",
        ] {
            assert_eq!(opened_as(inert), Opened::Inert, "{inert:?}");
        }
        for (path, opened) in [
            ("a.html", Opened::Page),
            ("a.HTM", Opened::Page),
            ("a.svg", Opened::ScriptableMedia),
            ("a.xml", Opened::ScriptableMedia),
            ("a.md", Opened::Inert),
            ("a.png", Opened::Inert),
            ("a.pdf", Opened::Inert),
            ("a.js", Opened::Inert),
            ("a.css", Opened::Inert),
            ("a.json", Opened::Inert),
            ("a.webmanifest", Opened::Inert),
            ("a.mp4", Opened::Inert),
            ("noext", Opened::Inert),
        ] {
            assert_eq!(opened_as(mime_for_path(path)), opened, "{path}");
        }
    }

    /// Goal (FIN-391): a file is kept for good only when nothing can change
    /// under its name: the platform's own built names, and a fragment's
    /// files its fragment.json declares, never a page. A wrong yes hides a
    /// person's change for a year; a miss costs a 304. Valid: the
    /// platform's names; declared paths. Invalid: every bundler's name and
    /// look-alike undeclared, a UUID, a git SHA, a page, a name outside the
    /// declared folder.
    #[test]
    fn only_a_platform_hash_or_a_declared_path_is_immutable() {
        // the platform's own (crates/templates/bundle.rs)
        for path in ["shell.f7db3bbd91f7.js", "chat.dca8eba10ae4.js.map", "site/chat.44e1677f9924.css", "shell.0123456789abcdef.js"] {
            assert!(hashed(path), "{path}");
        }
        // anything else, a bundler's name, a look-alike, or hand-made
        let undeclared = [
            "app.3f9a1c2e.js",              // 8 hex: Parcel's, or a git SHA
            "build-3f9a1c2e.js",            // a git SHA in a name
            "app.3f9a1c2ab.js",             // 9 hex
            "shell.123456789012.js",        // digits alone: a number
            "shell.abcdefabcdef.js",        // letters alone: a word
            "assets/index-Ikq0sZO3.js",     // Vite's
            "index-S4M26L7U.js",            // esbuild's
            "main-3f9a2c1b4d5e6f70.js",     // Next.js's
            "report-Nov2024a.pdf",
            "styles-col2Grid.css",
            "data-550e8400-e29b-41d4-a716-44665544abcd.json",
            "menu-Summer24.css",
            "hero-V2final.png",
            "logo-dark.svg",
            "2024-report.pdf",
            "my-component.js",
            "backup.20241105.tar",
            "jquery-3.7.1.min.js",
            "3f9a1c2e0123.d/app.js",        // a hashed folder names no file's bytes
            "deadbeef0123",                 // the last part is the extension
        ];
        for path in undeclared {
            assert!(!hashed(path), "{path}");
            assert!(!declared_immutable(None, "c0ffee", path), "{path}");
            assert_eq!(cache_control(hashed(path), true), "public, max-age=60", "{path}");
        }
        // declared: what its fragment.json names, and nothing else, for the
        // commit it was read from alone
        let live = "3f9a1c2e0123456789abcdef0123456789abcdef";
        let stored = serde_json::to_string(&Declared { commit: live.into(), paths: vec!["assets/**".into(), "fonts/inter.woff2".into()] }).unwrap();
        let declared = Some(stored.as_str());
        for (path, pinned) in [
            ("assets/index-Ikq0sZO3.js", true),
            ("assets/menu-Summer24.css", true), // declared: the person's word
            ("assets/deep/chunk-S4M26L7U.js", true),
            ("fonts/inter.woff2", true),
            ("fonts/other.woff2", false),
            ("assets/index.html", false), // a page, never
            ("assets/about.htm", false),
            ("assetsx/a.js", false),
            ("index-Ikq0sZO3.js", false),
            ("app.3f9a1c2e.js", false),
        ] {
            assert_eq!(declared_immutable(declared, live, path), pinned, "{path}");
        }
        // another commit's paths (live moved, its install refused or to
        // come), none, another shape, or no live: revalidated
        let other = "0123456789abcdef0123456789abcdef3f9a1c2e";
        for (stored, at) in [(declared, other), (declared, ""), (None, live), (Some(r#"["assets/**"]"#), live), (Some("{"), live), (Some(r#"{"commit":"x"}"#), live)] {
            assert!(!declared_immutable(stored, at, "assets/index-Ikq0sZO3.js"), "{stored:?} at {at:?}");
        }
        assert_eq!(cache_control(true, true), "public, max-age=31536000, immutable");
        assert_eq!(cache_control(true, false), "private, max-age=31536000, immutable");
        assert_eq!(cache_control(false, false), "private, no-cache");
    }

    /// Goal (FIN-340): a versioned `__file` names a commit as its tree row
    /// and `files.stat` do, and is kept for good, `private` unless the
    /// fragment is public. Invalid: a version cut short, too long, in
    /// capitals, or not hex.
    #[test]
    fn a_files_version_is_a_commit_and_pins_its_bytes() {
        let sha1 = "3f9a1c2e0123456789abcdef0123456789abcdef";
        let sha256 = "3f9a1c2e0123456789abcdef0123456789abcdef0123456789abcdef01234567";
        assert!(valid_version(sha1) && valid_version(sha256));
        for bad in ["", &sha1[..39], &format!("{sha1}0"), &sha1.to_uppercase(), &sha1.replace('3', "g"), "../../etc/passwd"] {
            assert!(!valid_version(bad), "{bad}");
        }
        assert_eq!((pinned_cache(true), pinned_cache(false)), ("public, max-age=31536000, immutable", "private, max-age=31536000, immutable"));
        assert_eq!(cache_control(true, false), pinned_cache(false), "a pinned file is pinned the same way");
    }

    /// Goal: a conditional GET is answered 304 exactly when it names the
    /// file's current tag. Method: tags as browsers and caches send them
    /// (weak, strong, lists, `*`) against strong and weak tags, and the
    /// ones that must miss (another commit, a tag cut short, no tag).
    #[test]
    fn entity_tags() {
        let file = file_etag("3f9a1c2e3f9a1c2e3f9a1c2e3f9a1c2e3f9a1c2e");
        assert_eq!(file, "\"3f9a1c2e3f9a1c2e3f9a1c2e3f9a1c2e3f9a1c2e\"");
        let page = page_etag("aaaa", "bbbb", "t");
        assert_eq!(page, "W/\"aaaa.bbbb.t\"");
        for header in [file.as_str(), &format!("W/{file}"), &format!("\"x\", {file}"), &format!(" {file} ,\"y\""), "*"] {
            assert!(not_modified(header, &file), "{header}");
        }
        for header in ["W/\"aaaa.bbbb.t\"", "\"aaaa.bbbb.t\"", "\"zz\", W/\"aaaa.bbbb.t\""] {
            assert!(not_modified(header, &page), "{header}");
        }
        for header in ["", "\"3f9a1c2e\"", "\"aaaa.cccc\"", "W/\"aaaa\"", "3f9a1c2e3f9a1c2e3f9a1c2e3f9a1c2e3f9a1c2e", "**"] {
            assert!(!not_modified(header, &file) && !not_modified(header, &page), "{header}");
        }
        // a tag names a live pin: another deploy is another tag; and its
        // name: a rename, with no deploy, is another tag too
        assert!(!not_modified(&page_etag("aaaa", "bbbb", "t"), &page_etag("aaaa", "cccc", "t")));
        assert!(!not_modified(&page_etag("aaaa", "bbbb", &og_tag(Some("Garden"))), &page_etag("aaaa", "bbbb", &og_tag(Some("Meals")))));
        assert_ne!(og_tag(None), og_tag(Some("x")));
    }

    /// Goal: the build-time hash is FNV-1a 64 (so its tags are stable
    /// across builds of the same bytes). Method: the algorithm's published
    /// test vectors, and a `const` use.
    #[test]
    fn content_hashes() {
        const EMPTY: u64 = content_hash(b"");
        assert_eq!(EMPTY, 0xcbf2_9ce4_8422_2325);
        assert_eq!(content_hash(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(content_hash(b"foobar"), 0x8594_4171_f739_67e8);
        assert_eq!(hash_etag(0xaf63_dc4c_8601_ec8c), "\"af63dc4c8601ec8c\"");
    }

    /// Goal: over https a fragment's origin reads its platform cookies
    /// (the share link's, an anonymous visitor's, a site session's) only
    /// under their `__Host-` names, which a browser holds host-only and
    /// Secure, so a cookie set for the whole domain never stands in for
    /// one; over plain http, where no such name can be held, the plain
    /// one. Method: a header carrying both names, read each way.
    #[test]
    fn origin_cookies_are_host_only_over_https() {
        for base in [VIEW_COOKIE, ANON_COOKIE, "fragment_site"] {
            let host = format!("__Host-{base}");
            assert_eq!(cookie_name(base, true, "/"), host);
            assert_eq!(cookie_name(base, false, "/"), base);
            let both = format!("{base}=domain-wide; {host}=own");
            assert_eq!(origin_cookie(&both, base, true), Some("own"), "{base}");
            assert_eq!(origin_cookie(&format!("{base}=domain-wide"), base, true), None, "{base}: the plain name is nobody's over https");
            assert_eq!(origin_cookie(&both, base, false), Some("domain-wide"), "{base}: plain http reads the plain name");
        }
        // a cookie under a narrower path cannot be `__Host-`
        assert_eq!(cookie_name("fragment_x", true, "/__op"), "fragment_x");
    }

    #[test]
    fn cookies_and_og() {
        assert_eq!(cookie("a=1; fragview=tok; b=2", "fragview"), Some("tok"));
        assert_eq!(cookie("a=1", "fragview"), None);
        let meta = Meta { title: Some("T<x>".into()), description: None, image: None };
        let out = inject_og("<html><head></head></html>", "n", &meta, "https://n/__preview.svg");
        assert!(out.contains(r#"og:title" content="T&lt;x&gt;""#) && out.contains("__preview.svg"));
        assert_eq!(inject_og(&out, "n", &meta, "x"), out);
        assert!(out.contains("<title>T&lt;x&gt;</title>"));
        let titled = inject_og("<head><title>Own</title></head>", "n", &meta, "x");
        assert_eq!(titled.matches("<title>").count(), 1, "a page's own title stays the only one");
        // its title as every reader shows it: trimmed; none, or only spaces,
        // its label; its name in full, when that is its title, as such
        let og = |title: Option<&str>| {
            let meta = Meta { title: title.map(str::to_string), description: None, image: None };
            let out = inject_og("<head></head>", "juniper--k3x9", &meta, "x");
            out.split(r#"og:title" content=""#).nth(1).and_then(|r| r.split('"').next()).unwrap_or("").to_string()
        };
        assert_eq!([og(Some("  Fred ")), og(Some("   ")), og(None), og(Some("juniper--k3x9"))], ["Fred", "juniper", "juniper", "juniper--k3x9"]);
        assert!(preview_svg("todo").starts_with("<svg"));
    }

    /// Goal: no `return=` a browser can bring leaves the platform's origin
    /// (audit R1). Method: every form that once did (a space, tab, or CR/LF
    /// before `//`, an encoded slash or backslash, a scheme in the first
    /// segment), and the legitimate paths that must survive, against a host
    /// base and a dev fleet's path base, with the expected URL written out.
    #[test]
    fn return_paths_stay_on_the_origin() {
        let club = Url::parse("https://fragment.club/").unwrap();
        let dev = Url::parse("http://127.0.0.1:8790/f/todo/").unwrap();
        let hostile = [
            "/ //evil.example",
            "/\t//evil.example",
            "/\r\n//evil.example",
            "/\n//evil.example",
            "/\u{7f}//evil.example",
            "//evil.example",
            "///evil.example",
            "/\\evil.example",
            "/\\/evil.example",
            "/%2F/evil.example",
            "/%2f%2fevil.example",
            "/%5Cevil.example",
            "/%09//evil.example",
            "/%20//evil.example",
            "/%0D%0A//evil.example",
            "/ok\\..\\evil",
            "/a b",
            "https://evil.example/",
            "evil.example",
            "",
        ];
        for raw in hostile {
            assert_eq!(return_path(Some(raw)), "/", "{raw:?}");
            assert_eq!(return_url(&club, Some(raw)).as_str(), "https://fragment.club/", "{raw:?}");
            assert_eq!(return_url(&dev, Some(raw)).as_str(), "http://127.0.0.1:8790/f/todo/", "{raw:?}");
        }
        assert_eq!(return_path(None), "/");
        assert_eq!(return_path(Some(&format!("/{}", "a".repeat(RETURN_PATH_MAX_BYTES)))), "/", "too long");
        let longest = format!("/{}", "a".repeat(RETURN_PATH_MAX_BYTES - 1));
        assert_eq!(return_path(Some(&longest)), longest);

        // a scheme in the first segment is a path here, never a scheme
        // (joined bare, `http:evil.example` under an https base was http://evil.example/)
        assert_eq!(return_url(&club, Some("/http:evil.example")).as_str(), "https://fragment.club/http:evil.example");
        assert_eq!(return_url(&club, Some("/javascript:alert(1)")).as_str(), "https://fragment.club/javascript:alert(1)");
        assert_eq!(return_url(&dev, Some("/https:evil.example")).as_str(), "http://127.0.0.1:8790/f/todo/https:evil.example");

        let kept = [
            ("/", "https://fragment.club/", "http://127.0.0.1:8790/f/todo/"),
            ("/x", "https://fragment.club/x", "http://127.0.0.1:8790/f/todo/x"),
            ("/a%20b", "https://fragment.club/a%20b", "http://127.0.0.1:8790/f/todo/a%20b"),
            ("/c++/notes%2Fold", "https://fragment.club/c++/notes%2Fold", "http://127.0.0.1:8790/f/todo/c++/notes%2Fold"),
            ("/__join?invite=abc", "https://fragment.club/__join?invite=abc", "http://127.0.0.1:8790/f/todo/__join?invite=abc"),
            ("/auth/fragment?name=f&return=%2Fx", "https://fragment.club/auth/fragment?name=f&return=%2Fx", "http://127.0.0.1:8790/f/todo/auth/fragment?name=f&return=%2Fx"),
            ("/doc#part", "https://fragment.club/doc#part", "http://127.0.0.1:8790/f/todo/doc#part"),
        ];
        for (raw, on_club, on_dev) in kept {
            assert_eq!(return_path(Some(raw)), raw);
            assert_eq!(return_url(&club, Some(raw)).as_str(), on_club);
            assert_eq!(return_url(&dev, Some(raw)).as_str(), on_dev);
        }
    }

    /// Goal: the join alone keeps a path on the origin, should the filter in
    /// `return_path` ever miss a form. Method: paths the filter refuses,
    /// handed to the join directly: each stays a path under the base.
    #[test]
    fn the_join_alone_stays_on_the_origin() {
        let club = Url::parse("https://fragment.club/").unwrap();
        for (path, expected) in [
            ("//evil.example", "https://fragment.club//evil.example"),
            ("/\\evil.example", "https://fragment.club//evil.example"),
            ("/\t//evil.example", "https://fragment.club///evil.example"),
            ("/http://evil.example/", "https://fragment.club/http://evil.example/"),
        ] {
            assert_eq!(joined(&club, path).as_str(), expected, "{path:?}");
        }
    }
}
