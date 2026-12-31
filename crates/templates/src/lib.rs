//! The files the release serves from the cell's Static Assets: the
//! templates under `templates/` (`fragment new` scaffolds them, and the
//! cell makes a fragment from one: docs/api.md, Control API), the shell's
//! files (`cell/shell/`), the shared browser files (`cell/`), and the agent
//! docs (`cli/SKILL.md`, `cli/GUIDE.md`, the platform's `/llms.txt` and `/llms-full.txt`, their
//! blanks filled as they are shown: `agent_doc`).
//!
//! The cell holds only their index: each file's path, SHA-256 and size,
//! and each template's release (build.rs), and reads a file's bytes from
//! its Static Assets by its hash (cell/src/assets.rs), so an isolate pays
//! for a file only when it reads one. The `embed` feature adds each file's
//! bytes (the CLI scaffolds them, xtask writes them into the assets
//! directory a cell build uploads: `write_assets`). The `platform` feature
//! (on by default) adds the platform's own files: the blessed templates
//! (`blessed`), the shell's and shared browser files. The CLI builds without
//! it, so its inputs are the templates it scaffolds and the agent docs alone.

/// One file, as the build found it.
#[derive(Debug, PartialEq, Eq)]
pub struct File {
    /// Its path within its template (relative to a fragment's root), or
    /// its name in the shell.
    pub path: &'static str,
    /// Its bytes' SHA-256, hex: its name among the cell's Static Assets.
    pub sha256: &'static str,
    pub size: u64,
    /// Its bytes, in a binary built with `embed`.
    #[cfg(feature = "embed")]
    pub bytes: &'static [u8],
}

/// A template: its files in path order, and its release.
#[derive(Debug, PartialEq, Eq)]
pub struct Template {
    pub name: &'static str,
    /// A hash of its files' paths and bytes, made by the build (blessed.rs
    /// `release`): a deploy that changes any file changes it.
    pub release: &'static str,
    pub files: &'static [File],
}

impl Template {
    /// Its file at `path`, if it holds one.
    pub fn file(&self, path: &str) -> Option<&'static File> {
        let files: &'static [File] = self.files;
        files.binary_search_by(|f| f.path.cmp(path)).ok().map(|i| &files[i])
    }
}

include!(concat!(env!("OUT_DIR"), "/templates.rs"));

/// The agent docs' blanks. cli/SKILL.md and cli/GUIDE.md name no host:
/// whoever shows them fills these with the platform it speaks for, the
/// cell with its own deployment's (`/llms.txt`, `/llms-full.txt`) and the
/// CLI with its host's (`fragment skill`, `fragment guide`). The
/// platform's origin (`https://finite.chat`), and a fragment's on it,
/// `<name>` standing for the fragment's name.
pub const PLATFORM_BLANK: &str = "{{platform}}";
pub const FRAGMENT_BLANK: &str = "{{fragment}}";
/// A fragment's origin as the CLI's docs name it: the host knows its
/// fragments' domain and the CLI does not (the host's own `/llms.txt`
/// names it).
pub const ANY_FRAGMENT: &str = "https://<name>.<the platform's domain for fragments>";

/// An agent doc's text with its blanks filled.
pub fn agent_doc(text: &str, platform: &str, fragment: &str) -> String {
    text.replace(PLATFORM_BLANK, platform).replace(FRAGMENT_BLANK, fragment)
}

/// The templates a fragment can start from, the simplest first (a create
/// that names none of them lists them in this order), each copied into
/// the fragment's repo (cell/src/publish.rs). `notes` stays with the CLI
/// (`fragment new --template notes`).
pub static CATALOG: [&Template; 6] = [&BLANK, &TODO, &INBOX, &CALORIES, &DOC, &STUDIO];

/// A file of cell/shell/ by its path there: a published one, or a page
/// (`index.html`, `admin.html`, `about.html`, `privacy.html`, `terms.html`).
#[cfg(feature = "platform")]
pub fn shell(name: &str) -> Option<&'static File> {
    SHELL.binary_search_by(|f| f.path.cmp(name)).ok().map(|i| &SHELL[i])
}

/// The shell's page's release blank (cell/shell/index.html, its
/// `<meta name="fragment-release">`): the release that answers it, which
/// its script compares with the release every later answer names, to
/// reload once the platform under it changed (docs/api.md, The shell),
/// and Settings shows.
#[cfg(feature = "platform")]
pub const RELEASE_BLANK: &str = "{{release}}";

/// Its other blank (`<meta name="fragment-release-deployed">`): when that
/// release was deployed (`FRAGMENT_DEPLOYED_AT`, seconds), which Settings
/// shows beside it; empty where a fleet names none.
#[cfg(feature = "platform")]
pub const DEPLOYED_BLANK: &str = "{{deployed}}";

/// Its third blank (`<meta name="fragment-origin">`): a fragment's own
/// origin with `ORIGIN_NAME` where its name goes (the cell's
/// `Config::origin`), so the shell knows a chat's origin with no request:
/// its frame's policy names it before the frame navigates (shell.js).
#[cfg(feature = "platform")]
pub const ORIGIN_BLANK: &str = "{{fragment-origin}}";

/// Its fourth blank (`<meta name="fragment-home-platform">`): at a private
/// home, its platform's origin (`fragment_core::places::HomeOf`), so the
/// shell asks for the home's key only where there is one; empty at any
/// other cell, whose page then waits on no such request (home-place.ts).
#[cfg(feature = "platform")]
pub const HOME_BLANK: &str = "{{home-platform}}";

/// Where a fragment's name goes in the origin `ORIGIN_BLANK` is filled with.
#[cfg(feature = "platform")]
pub const ORIGIN_NAME: &str = "{name}";

/// Whether `origin` is one `ORIGIN_BLANK` may hold: a scheme, a host and a
/// port at most, the name's place once, and nothing an attribute ends at.
#[cfg(feature = "platform")]
fn origin_fits(origin: &str) -> bool {
    origin.matches(ORIGIN_NAME).count() == 1
        && (origin.starts_with("https://") || origin.starts_with("http://"))
        && origin.bytes().all(|b| b.is_ascii_alphanumeric() || b"{}:/.-".contains(&b))
}

/// The shell's page (`index.html`'s text) as `release` answers it, deployed
/// at `deployed`, its fragments at `origin` (`ORIGIN_NAME` in it), a home
/// of `home`'s (its platform's origin) or none: each blank filled once.
/// `release` is a release's id (`fragment_core::release::valid`), which an
/// attribute holds as it is, as it does digits and an origin.
#[cfg(feature = "platform")]
pub fn shell_page(text: &str, release: &str, deployed: Option<u64>, origin: &str, home: Option<&str>) -> String {
    assert!(
        fragment_core::release::valid(release)
            && [RELEASE_BLANK, DEPLOYED_BLANK, ORIGIN_BLANK, HOME_BLANK].iter().all(|b| text.matches(b).count() == 1),
        "the shell's page has each of its blanks once, for a release's id"
    );
    assert!(origin_fits(origin), "a fragment's origin, its name's place once: {origin:?}");
    assert!(home.is_none_or(fragment_core::frames::is_origin), "a home's platform is an origin: {home:?}");
    let deployed = deployed.map(|d| d.to_string()).unwrap_or_default();
    text.replacen(RELEASE_BLANK, release, 1)
        .replacen(DEPLOYED_BLANK, &deployed, 1)
        .replacen(ORIGIN_BLANK, origin, 1)
        .replacen(HOME_BLANK, home.unwrap_or_default(), 1)
}

/// The shell's files it publishes at `/__shell/<name>` (cell/src/shell.rs),
/// each with its content type: of the rest of cell/shell/, its pages are
/// served at their own paths, and its credits and licenses not at all.
#[cfg(feature = "platform")]
const SHELL_PUBLISHED: &[(&str, &str)] = &[
    // the operators' admin page (`/admin`)
    ("admin-allowlist.js", "text/javascript; charset=utf-8"),
    ("admin-glance.js", "text/javascript; charset=utf-8"),
    ("admin.css", "text/css; charset=utf-8"),
    ("admin.js", "text/javascript; charset=utf-8"),
    // every agent's image, tinted to its colour (shell.css; CREDITS.md)
    ("agent.png", "image/png"),
    // a chat's alerts: the service worker the shell registers for each
    // chat whose alerts are on (shell.js, "a chat's alerts")
    ("alerts-sw.js", "text/javascript; charset=utf-8"),
    // the app's icon (the manifest's; iOS's home screen takes only a PNG of it): the mark,
    // white, on a dark square, inside a maskable icon's safe zone
    ("app-icon.svg", "image/svg+xml"),
    ("apple-touch-icon.png", "image/png"),
    // Finite's logo, above the splash's and the welcome's card (CREDITS.md)
    ("finite-logo.svg", "image/svg+xml"),
    // the platform's type: its @font-face rules, for the fonts beside it,
    // which every fragment's origin serves too, as __fonts/ (cell/src/shell.rs
    // `fragment_font`): no page of ours loads a font from another domain
    ("fonts.css", "text/css; charset=utf-8"),
    // Funnel Sans (vendor/funnel-sans-OFL.txt): the platform's pages' type,
    // which the shell loads too
    ("funnel-sans-400.ttf", "font/ttf"),
    ("funnel-sans-500.ttf", "font/ttf"),
    ("funnel-sans-600.ttf", "font/ttf"),
    ("funnel-sans-700.ttf", "font/ttf"),
    // the shell's favicon (a tab's, and the sign-in page's logo, which WorkOS takes from
    // it): Finite's mark full-bleed, black, or white in a dark scheme
    ("icon.svg", "image/svg+xml"),
    // JetBrains Mono (vendor/jetbrains-mono-OFL.txt): the platform's code type
    ("jetbrains-mono-400.woff2", "font/woff2"),
    ("jetbrains-mono-500.woff2", "font/woff2"),
    ("jetbrains-mono-600.woff2", "font/woff2"),
    // the look of Finite's about page, privacy policy and terms (`/about`,
    // `/privacy`, `/terms`): a sheet of paper, its edges bowed by paper-edge.svg
    ("legal.css", "text/css; charset=utf-8"),
    ("manifest.webmanifest", "application/manifest+json"),
    // the Skills page's library: Hermes' optional skills, as the pinned
    // image holds them (`cargo xtask skills-catalog`), the release's own so
    // every skills fragment, on its template or not, has it
    ("optional-skills-hermes.json", "application/json"),
    ("paper-edge.svg", "image/svg+xml"),
    // the platform's pages' look: their first run's card, and its
    // pointer-following rim
    ("platform-landscape-dark.jpg", "image/jpeg"),
    ("platform-landscape.jpg", "image/jpeg"),
    ("platform-pages.css", "text/css; charset=utf-8"),
    ("platform-pages.js", "text/javascript; charset=utf-8"),
    // the share sheet's people as its owner types (share.rs `render`)
    ("share-people.js", "text/javascript; charset=utf-8"),
    // the cell's server-rendered pages' base look (share.rs `sheet_html`),
    // on the platform's origin and, as /__sheet.css, on a fragment's
    ("sheet.css", "text/css; charset=utf-8"),
    // the desktop's and the launcher's light and dark landscapes (cell/shell/CREDITS.md)
    ("wallpaper-dark.jpg", "image/jpeg"),
    ("wallpaper.jpg", "image/jpeg"),
];

/// A file the shell publishes, by its name, and its content type: one it
/// holds as written (`SHELL_PUBLISHED`), or one it holds at a hashed name
/// (fragment_core::site::hashed), which only its page's build makes
/// (bundle.rs; a test): its scripts and stylesheets.
#[cfg(feature = "platform")]
pub fn shell_published(name: &str) -> Option<(&'static File, &'static str)> {
    if fragment_core::site::hashed(name) {
        let content_type = match name.rsplit('.').next()? {
            "js" => "text/javascript; charset=utf-8",
            "css" => "text/css; charset=utf-8",
            _ => return None,
        };
        return Some((shell(name)?, content_type));
    }
    let (_, content_type) = SHELL_PUBLISHED.iter().find(|(n, _)| *n == name)?;
    Some((shell(name).expect("every file the shell publishes is indexed (a test)"), content_type))
}

/// The shell's bundle's name (`shell.<hash>.js`): its page's one script,
/// which holds every module of its own (crates/templates/bundle.rs).
#[cfg(feature = "platform")]
pub fn shell_bundle() -> &'static str {
    BUILT.iter().find(|(at, p)| *at == "shell" && p.starts_with("shell.") && p.ends_with(".js")).map(|(_, p)| *p).expect("the shell's page is built")
}

/// A private build output for local debugging and the e2e build.
/// Only the bundle itself is in the release index.
#[cfg(all(feature = "platform", feature = "embed"))]
pub fn source_map(page: &str, bundle: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("OUT_DIR")).join("web").join(page).join(format!("{bundle}.map"))
}

/// Whether a fragment's origin serves the shell's file `name` too, under
/// `__fonts/` (cell/src/shell.rs `fragment_font`): the platform's type,
/// fonts.css and the fonts it names beside it, so a page there loads its
/// fonts from its own origin, never another domain's. Nothing else.
#[cfg(feature = "platform")]
pub fn fragment_font(name: &str) -> bool {
    shell_published(name).is_some_and(|(_, content_type)| name == "fonts.css" || content_type.starts_with("font/"))
}

/// Whether `path` of `at` (`shell`, or a template) is a file a page's build
/// made or named anew, not as the repo holds it.
pub fn built(at: &str, path: &str) -> bool {
    BUILT.iter().any(|&(a, p)| a == at && p == path)
}

#[cfg(feature = "platform")]
pub mod blessed;

/// Every file the cell may read from its Static Assets, each once: the
/// blessed and catalog templates', the shell's, browser files, agent docs
/// and the skills' declared tools.
#[cfg(feature = "platform")]
pub fn release_files() -> Vec<&'static File> {
    let templates = blessed::BLESSED.iter().filter_map(|n| blessed::template(n)).chain(CATALOG);
    let all = templates.flat_map(|t| t.files.iter()).chain(SHELL).chain(BROWSER.iter().copied()).chain([&SKILL_MD, &GUIDE_MD, &EXPORT_README, &TOOLS_INDEX]);
    let mut seen = std::collections::BTreeSet::new();
    all.filter(|f| seen.insert(f.sha256)).collect()
}

/// Writes every file of `release_files` into `dir`, each named by its
/// SHA-256 (as cell/src/assets.rs reads it), and removes anything else
/// there: the directory a cell build uploads as its Static Assets
/// (cell/wrangler.jsonc, `assets`). Each file's bytes are checked against
/// its hash first. Answers how many files, and their bytes.
#[cfg(all(feature = "embed", feature = "platform"))]
pub fn write_assets(dir: &std::path::Path) -> std::io::Result<(usize, u64)> {
    use sha2::{Digest, Sha256};
    use std::fs;
    let files = release_files();
    let tmp = dir.with_extension("tmp");
    fs::create_dir_all(dir)?;
    fs::create_dir_all(&tmp)?;
    let mut total = 0u64;
    for f in &files {
        assert_eq!(hex::encode(Sha256::digest(f.bytes)), f.sha256, "{}: its bytes are its hash's", f.path);
        assert_eq!(f.bytes.len() as u64, f.size, "{}: its bytes are its size", f.path);
        total += f.size;
        let at = dir.join(f.sha256);
        // named by its hash: a file there of its size is its bytes
        if fs::metadata(&at).is_ok_and(|m| m.len() == f.size) {
            continue;
        }
        // whole or not at all: a node watching the directory never reads half a file
        let part = tmp.join(f.sha256);
        fs::write(&part, f.bytes)?;
        fs::rename(&part, &at)?;
    }
    fs::remove_dir_all(&tmp)?;
    let names: std::collections::BTreeSet<&str> = files.iter().map(|f| f.sha256).collect();
    // bounded: what the directory holds
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_name().to_str().is_some_and(|n| names.contains(n)) {
            match entry.file_type()?.is_dir() {
                true => fs::remove_dir_all(entry.path())?,
                false => fs::remove_file(entry.path())?,
            }
        }
    }
    Ok((files.len(), total))
}

#[cfg(all(test, feature = "platform"))]
#[path = "../../../images/hermes/boot/src/skill_references.rs"]
mod skill_references;

#[cfg(all(test, feature = "platform"))]
pub(crate) mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::path::PathBuf;

    fn repo() -> PathBuf {
        PathBuf::from("../..")
    }

    /// Read the build's output independently of the embedded bytes. Images
    /// are named anew in the index but still point at their source files.
    fn built_bytes(t: &Template, f: &File) -> Vec<u8> {
        let name = f.path.strip_prefix("site/").unwrap();
        let path = if name.ends_with(".png") {
            let (stem, rest) = name.split_once('.').unwrap();
            let (hash, ext) = rest.split_once('.').unwrap();
            assert!(fragment_core::site::hashed(name) && f.sha256.starts_with(hash), "{name}: its content hash");
            repo().join("templates").join(t.name).join("site").join(format!("{stem}.{ext}"))
        } else {
            PathBuf::from(env!("OUT_DIR")).join("web").join(t.name).join(name)
        };
        std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    /// A template's file's bytes, as the repo holds them.
    pub(crate) fn bytes_of(t: &Template, f: &File) -> Vec<u8> {
        std::fs::read(repo().join("templates").join(t.name).join(f.path)).unwrap_or_else(|e| panic!("templates/{}/{}: {e}", t.name, f.path))
    }

    /// Goal: the index is the files: what the cell names by hash is what
    /// the build uploads and the repo holds, and a template's release is
    /// the hash of its paths and bytes it always was (a fragment's
    /// installed release, and its code's identity, do not change with
    /// where the bytes live). Method: every file of every template, the
    /// shell and the docs read from the repo, hashed and measured; each
    /// release made again as it was made at run time; every file under
    /// each directory listed, in path order.
    #[test]
    fn the_index_is_the_files() {
        let check = |what: &str, f: &File, bytes: &[u8]| {
            assert_eq!(hex::encode(Sha256::digest(bytes)), f.sha256, "{what}: its hash");
            assert_eq!(bytes.len() as u64, f.size, "{what}: its size");
            #[cfg(feature = "embed")]
            assert_eq!(f.bytes, bytes, "{what}: its embedded bytes");
        };
        for t in ALL {
            let mut release = Sha256::new();
            for f in t.files {
                let bytes = if built(t.name, f.path) { built_bytes(t, f) } else { bytes_of(t, f) };
                check(&format!("templates/{}/{}", t.name, f.path), f, &bytes);
                release.update(f.path.as_bytes());
                release.update([0]);
                release.update(&bytes);
                release.update([0]);
            }
            assert_eq!(t.release, hex::encode(&release.finalize()[..12]), "{}'s release", t.name);
            assert!(t.files.windows(2).all(|w| w[0].path < w[1].path), "{}'s files are in path order", t.name);
            assert!(t.files.iter().all(|f| t.file(f.path) == Some(f)), "{}'s files are found by path", t.name);
            assert!(!t.files.iter().any(|f| f.path.starts_with("src/") || f.path.ends_with(".DS_Store")), "{} carries no sources", t.name);
            // the cell commits each at its path (publish.rs `stamped`)
            assert!(t.files.iter().all(|f| fragment_proto::RepoPath::parse(f.path).is_ok()), "{}'s files are at repo paths", t.name);
        }
        for f in SHELL.iter().filter(|f| !built("shell", f.path)) {
            check(&format!("cell/shell/{}", f.path), f, &std::fs::read(repo().join("cell/shell").join(f.path)).unwrap());
            assert_eq!(shell(f.path), Some(f));
        }
        assert!(SHELL.windows(2).all(|w| w[0].path < w[1].path), "the shell's files are in path order");
        check("cli/SKILL.md", &SKILL_MD, &std::fs::read(repo().join("cli/SKILL.md")).unwrap());
        check("cli/GUIDE.md", &GUIDE_MD, &std::fs::read(repo().join("cli/GUIDE.md")).unwrap());
        check("crates/core/src/export_readme.md", &EXPORT_README, &std::fs::read(repo().join("crates/core/src/export_readme.md")).unwrap());
        assert!(shell("index.html").is_some() && shell("sheet.css").is_some() && shell("nope.js").is_none());
        let count = |dir: &str| walkdir(&repo().join(dir));
        // its built files are named anew, its page in place of its own,
        // and the sources its bundle holds are not
        let made = BUILT.iter().filter(|(at, p)| *at == "shell" && *p != "index.html").count();
        assert!(SHELL_BUNDLED.contains(&"shell.js") && SHELL_BUNDLED.iter().all(|f| shell(f).is_none()), "{SHELL_BUNDLED:?}");
        assert_eq!(SHELL.len(), count("cell/shell") + made - SHELL_BUNDLED.len(), "every file of the shell is indexed");
    }

    /// Goal: the agent docs name no host of their own: a deployment's
    /// fills its own in, and none says fragment.club or invite-only. Valid:
    /// each, filled, names that platform and its fragments, with no blank
    /// left; the secrets' `{{NAME}}` a job's fetch fills is no blank.
    /// Invalid: a doc that writes a host in.
    #[test]
    fn the_agent_docs_name_the_platform_that_shows_them() {
        let read = |path: &str| std::fs::read_to_string(repo().join(path)).unwrap();
        let (skill, guide) = (read("cli/SKILL.md"), read("cli/GUIDE.md"));
        for (path, text) in [("cli/SKILL.md", &skill), ("cli/GUIDE.md", &guide)] {
            for gone in ["fragment.club", "fragment.boats", "invite-only", "finite.chat", "finite.place"] {
                assert!(!text.contains(gone), "{path} names {gone}: it fills in its host");
            }
            assert!(text.contains(PLATFORM_BLANK) && text.contains(FRAGMENT_BLANK), "{path} has both blanks");
            let filled = agent_doc(text, "https://finite.chat", "https://<name>.finite.place");
            assert!(!filled.contains(PLATFORM_BLANK) && !filled.contains(FRAGMENT_BLANK), "{path}: a blank left");
            assert!(filled.contains("fragment login --host https://finite.chat") && filled.contains("https://<name>.finite.place"), "{path}");
        }
        let filled = agent_doc(&skill, "http://127.0.0.1:8790", "http://<name>.fragment.localhost:8790");
        assert!(filled.contains("http://127.0.0.1:8790/llms-full.txt"), "the short doc points to the long one, on its own platform");
        assert!(agent_doc(&guide, "https://p", "https://f").contains("{{NAME}}"), "a secret's placeholder stays");
        assert_eq!(agent_doc("sign in at {{platform}}; see {{fragment}}/", "https://a", "https://<name>.b"), "sign in at https://a; see https://<name>.b/");
    }

    /// Goal: the shell publishes its own files and nothing else of
    /// cell/shell/. Method: every file it names is indexed, with its type;
    /// its pages, credits and licenses are indexed but not published.
    #[test]
    fn the_shell_publishes_its_files_alone() {
        for &(name, content_type) in SHELL_PUBLISHED {
            assert_eq!(shell_published(name), Some((shell(name).unwrap(), content_type)), "{name}");
        }
        // sorted by name, each once, so two changes conflict only where they
        // add beside each other (no count to bump)
        assert!(SHELL_PUBLISHED.windows(2).all(|w| w[0].0 < w[1].0), "SHELL_PUBLISHED is sorted by name, each once");
        for name in ["index.html", "admin.html", "about.html", "privacy.html", "terms.html", "CREDITS.md", "vendor/lucide-LICENSE", "vendor/split-grid.LICENSE.txt", "vendor/funnel-sans-OFL.txt", "vendor/jetbrains-mono-OFL.txt"] {
            assert!(shell(name).is_some() && shell_published(name).is_none(), "{name}");
        }
        assert!(shell_published("nope.js").is_none() && shell_published("../templates/chat/app.mjs").is_none());
        // kept for good by the one rule, by name (fragment_core::site::hashed):
        // each file its page's build named, and none it holds as written
        // (its name names other bytes once a release changes it)
        let made: Vec<&str> = BUILT.iter().filter(|(at, p)| *at == "shell" && *p != "index.html").map(|(_, p)| *p).collect();
        assert!(made.len() >= 4 && made.iter().all(|n| fragment_core::site::hashed(n) && shell_published(n).is_some()), "{made:?}");
        let hashed: Vec<&str> = SHELL.iter().map(|f| f.path).filter(|p| fragment_core::site::hashed(p)).collect();
        assert_eq!(hashed, made, "a hashed name in the shell is its build's alone");
        assert!(shell_published("index.html").is_none() && shell_published("shell.js").is_none());
    }

    /// Goal: a fragment's origin serves the platform's type and nothing
    /// else of the shell's. Valid: fonts.css, and each font it names
    /// beside it. Invalid: the shell's other files (a stylesheet, a page,
    /// a license, a hashed bundle), a path, and a name it never publishes.
    #[test]
    fn a_fragments_origin_serves_the_platforms_type_alone() {
        assert!(shell("fonts.css").is_some(), "the shell holds fonts.css");
        let css = std::fs::read_to_string(repo().join("cell/shell/fonts.css")).unwrap();
        let named: Vec<&str> = css.split("url(\"").skip(1).filter_map(|rest| rest.split_once('"')).map(|(n, _)| n).collect();
        assert_eq!(named.len(), 7, "Funnel Sans' four weights and JetBrains Mono's three: {named:?}");
        assert!(fragment_font("fonts.css") && named.iter().all(|n| fragment_font(n)), "{named:?}");
        assert!(!css.contains("://"), "it names no font of another domain");
        let fonts = SHELL_PUBLISHED.iter().filter(|(_, t)| t.starts_with("font/")).count();
        assert_eq!(fonts, named.len(), "it names every font the shell publishes");
        let bundle = BUILT.iter().find(|(at, p)| *at == "shell" && p.ends_with(".css")).map(|(_, p)| *p).expect("a hashed stylesheet");
        for other in ["shell.css", "platform-pages.css", "sheet.css", "legal.css", "index.html", "CREDITS.md", "vendor/jetbrains-mono-OFL.txt", "agent.png", bundle, "fonts.css/x", "../shell/fonts.css", "nope.woff2", ""] {
            assert!(!fragment_font(other), "{other}");
        }
    }

    /// Goal: the shell's page names the release that answered it, and when
    /// it was deployed, in the one place its script reads each (shell.js
    /// `RELEASE`, `DEPLOYED`). Valid: index.html has each blank once, in
    /// its meta; filled, the metas name the id and the time (or none) and
    /// no blank is left. Invalid: an id that is none (an attribute's quote,
    /// a space), or a page without a blank or with two.
    #[test]
    fn the_shell_page_names_its_release() {
        let page = std::fs::read_to_string(repo().join("cell/shell/index.html")).unwrap();
        assert!(page.contains(&format!(r#"<meta name="fragment-release" content="{RELEASE_BLANK}">"#)), "its meta holds the blank");
        assert!(page.contains(&format!(r#"<meta name="fragment-release-deployed" content="{DEPLOYED_BLANK}">"#)), "and its time's");
        assert!(page.contains(&format!(r#"<meta name="fragment-origin" content="{ORIGIN_BLANK}">"#)), "and its fragments' origin's");
        assert!(page.contains(&format!(r#"<meta name="fragment-home-platform" content="{HOME_BLANK}">"#)), "and a home's platform's");
        let origin = "https://{name}--preview.finite.build";
        let filled = shell_page(&page, "bc8b87e7a1b2-dirty-1760918400", Some(1_792_615_843), origin, None);
        assert!(filled.contains(r#"<meta name="fragment-release" content="bc8b87e7a1b2-dirty-1760918400">"#) && !filled.contains(RELEASE_BLANK));
        assert!(filled.contains(r#"<meta name="fragment-release-deployed" content="1792615843">"#) && !filled.contains(DEPLOYED_BLANK));
        assert!(filled.contains(r#"<meta name="fragment-origin" content="https://{name}--preview.finite.build">"#) && !filled.contains(ORIGIN_BLANK));
        assert!(filled.contains(r#"<meta name="fragment-home-platform" content="">"#) && !filled.contains(HOME_BLANK), "no home: empty");
        let blanks = RELEASE_BLANK.len() + DEPLOYED_BLANK.len() + ORIGIN_BLANK.len() + HOME_BLANK.len();
        assert_eq!(filled.len(), page.len() - blanks + "bc8b87e7a1b2-dirty-1760918400".len() + "1792615843".len() + origin.len(), "nothing else changes");
        assert!(shell_page(&page, "dev", None, origin, None).contains(r#"<meta name="fragment-release-deployed" content="">"#), "no time: empty");
        assert!(shell_page(&page, "dev", None, "http://{name}.localhost:8790", None).contains(r#"content="http://{name}.localhost:8790""#), "a dev node's, its port");
        for bad in [r#"x" onload="y"#, "a b", ""] {
            assert!(std::panic::catch_unwind(|| shell_page(&page, bad, None, origin, None)).is_err(), "{bad:?}");
        }
        for bad in ["https://preview.finite.build", r#"https://{name}" onload="y"#, "javascript:{name}", "https://{name}.{name}.x"] {
            assert!(std::panic::catch_unwind(|| shell_page(&page, "dev", None, bad, None)).is_err(), "{bad:?}");
        }
        assert!(std::panic::catch_unwind(|| shell_page("<html>", "dev", None, origin, None)).is_err(), "no blank");
        assert!(std::panic::catch_unwind(|| shell_page(RELEASE_BLANK, "dev", None, origin, None)).is_err(), "no time's blank");
        assert!(std::panic::catch_unwind(|| shell_page(&format!("{RELEASE_BLANK}{RELEASE_BLANK}{DEPLOYED_BLANK}{ORIGIN_BLANK}{HOME_BLANK}"), "dev", None, origin, None)).is_err(), "two");
        assert!(std::panic::catch_unwind(|| shell_page(&format!("{RELEASE_BLANK}{DEPLOYED_BLANK}{DEPLOYED_BLANK}{ORIGIN_BLANK}{HOME_BLANK}"), "dev", None, origin, None)).is_err(), "two times");
        assert!(std::panic::catch_unwind(|| shell_page(&format!("{RELEASE_BLANK}{DEPLOYED_BLANK}{HOME_BLANK}"), "dev", None, origin, None)).is_err(), "no origin's blank");
        assert!(std::panic::catch_unwind(|| shell_page(&format!("{RELEASE_BLANK}{DEPLOYED_BLANK}{ORIGIN_BLANK}"), "dev", None, origin, None)).is_err(), "no home's blank");
        let home = shell_page(&page, "dev", None, origin, Some("https://finite.chat"));
        assert!(home.contains(r#"<meta name="fragment-home-platform" content="https://finite.chat">"#), "a home's: its platform");
        for bad in [r#"https://finite.chat" onload="y"#, "https://finite.chat/", "javascript:x", ""] {
            assert!(std::panic::catch_unwind(|| shell_page(&page, "dev", None, origin, Some(bad))).is_err(), "{bad:?}");
        }
    }

    fn walkdir(dir: &std::path::Path) -> usize {
        let files = std::fs::read_dir(dir).unwrap().flatten().filter(|e| e.file_name() != ".DS_Store");
        files.map(|e| if e.path().is_dir() { walkdir(&e.path()) } else { 1 }).sum()
    }

    /// Goal: what a cell build uploads is what the cell may read, once
    /// each, and nothing else. Method: the blessed and catalog templates',
    /// the shell's and the docs' files are all there; a file two hold (the
    /// agent's image) is one; a template the cell does not serve adds only
    /// none of it (notes, the CLI's: a manifest and its notes).
    #[test]
    fn the_release_files_are_what_the_cell_reads() {
        let files = release_files();
        let hashes: std::collections::BTreeSet<&str> = files.iter().map(|f| f.sha256).collect();
        assert_eq!(hashes.len(), files.len(), "each once");
        for t in blessed::BLESSED.iter().filter_map(|n| blessed::template(n)).chain(CATALOG) {
            assert!(t.files.iter().all(|f| hashes.contains(f.sha256)), "{}", t.name);
        }
        assert!(SHELL.iter().chain([&SKILL_MD, &GUIDE_MD]).all(|f| hashes.contains(f.sha256)));
        assert!(NOTES.files.iter().all(|f| !hashes.contains(f.sha256)), "notes is the CLI's alone");
        assert_eq!(CATALOG.map(|t| t.name), ["blank", "todo", "inbox", "calories", "doc", "studio"]);
        // the platform's tools make only from the catalog (`fragment-create`)
        let made = fragment_core::tools::agent::TEMPLATES.map(|(t, _)| t);
        assert!(made.iter().all(|t| CATALOG.iter().any(|c| c.name == *t)), "{made:?}");
    }

    /// A doc's text with each run of whitespace one space, so a list it
    /// wraps reads as one line.
    fn flat(path: &str) -> String {
        std::fs::read_to_string(repo().join(path)).unwrap().split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Goal: the docs name the templates `fragment create` takes as the
    /// cell takes them: the catalog, copied in, and the blessed ones, not
    /// the CLI's own set (`fragment new --list`, with `notes`). Method:
    /// each doc's list, as it writes it, made from `CATALOG` and
    /// `BLESSED`. Invalid: a template added to either and to no doc.
    #[test]
    fn the_docs_name_the_templates_create_takes() {
        let ticked = |names: &[&str]| names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
        let catalog = CATALOG.map(|t| t.name);
        let (guide, skill, api) = (flat("cli/GUIDE.md"), flat("cli/SKILL.md"), flat("docs/api.md"));
        assert!(guide.contains(&format!("one of {} is copied in", ticked(&catalog))), "cli/GUIDE.md names the catalog");
        assert!(guide.contains(&format!("a blessed one, {}, runs", ticked(&blessed::BLESSED))), "cli/GUIDE.md names the blessed templates");
        assert!(skill.contains(&format!("# no folder: {}", catalog.join("|"))), "cli/SKILL.md names the catalog");
        assert!(api.contains(&format!("With `template` ({}; any other is 400", ticked(&catalog))), "docs/api.md names the catalog");
        assert!(api.contains(&format!("{} are blessed", ticked(&blessed::BLESSED))), "docs/api.md names the blessed templates");
        assert!(!catalog.contains(&"notes") && NOTES.name == "notes", "notes is the CLI's alone");
    }

    /// Goal: an agent asked for one of the templates `fragment new`
    /// scaffolds finds it by name in the docs it reads, and learns whether
    /// `fragment create` takes it. Method: every template that is not
    /// blessed (the CLI's `ALL`) has its own line in cli/GUIDE.md's list,
    /// is in cli/SKILL.md's, and those outside `CATALOG` are named as the
    /// CLI's alone in the guide and in docs/api.md. Invalid: a template
    /// added under templates/ and to no doc (board and slides were).
    #[test]
    fn the_docs_name_every_template_new_scaffolds() {
        let ticked = |names: &[&str]| names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
        let scaffolded: Vec<&str> = ALL.iter().map(|t| t.name).filter(|n| !blessed::BLESSED.contains(n)).collect();
        let cli_only: Vec<&str> = scaffolded.iter().copied().filter(|n| !CATALOG.iter().any(|t| t.name == *n)).collect();
        let (guide, skill, api) = (flat("cli/GUIDE.md"), flat("cli/SKILL.md"), flat("docs/api.md"));
        for name in &scaffolded {
            assert!(guide.contains(&format!("- `{name}`: ")), "cli/GUIDE.md's list after `fragment new --list` has no line for {name}");
        }
        assert!(skill.contains(&format!("templates: {}", scaffolded.join("|"))), "cli/SKILL.md names the templates {scaffolded:?}");
        assert!(guide.contains(&format!("({} are `new`'s and `init`'s alone)", ticked(&cli_only))), "cli/GUIDE.md names {cli_only:?} as the CLI's alone");
        assert!(api.contains(&format!("{} are the CLI's only", ticked(&cli_only))), "docs/api.md names {cli_only:?} as the CLI's only");
    }

    /// Goal: the chat template's README names every file of its page.
    /// Method: each file under `site/` is in it, in backticks.
    #[test]
    fn the_chat_readme_names_its_pages_files() {
        let readme = flat("templates/chat/README.md");
        let chat = blessed::template("chat").expect("chat is blessed");
        for f in chat.files.iter().filter(|f| !built("chat", f.path)).filter_map(|f| f.path.strip_prefix("site/")) {
            assert!(readme.contains(&format!("`{f}`")), "templates/chat/README.md does not name site/{f}");
        }
    }

    /// Goal: the assets directory a build writes is the release's files by
    /// hash, alone, and writing it again is safe. Method: a stale file and a
    /// directory in it are removed; every file is there under its hash with
    /// its bytes; a second write changes nothing.
    #[cfg(feature = "embed")]
    #[test]
    fn the_assets_directory_is_the_release_files() {
        let dir = std::env::temp_dir().join(format!("fragment-assets-{}", std::process::id())).join("assets");
        std::fs::create_dir_all(dir.join("old")).unwrap();
        std::fs::write(dir.join("stale"), b"x").unwrap();
        let (n, bytes) = write_assets(&dir).unwrap();
        let files = release_files();
        assert_eq!(n, files.len());
        assert_eq!(bytes, files.iter().map(|f| f.size).sum::<u64>());
        assert!(!dir.join("stale").exists() && !dir.join("old").exists(), "nothing else stays");
        for f in &files {
            assert_eq!(std::fs::read(dir.join(f.sha256)).unwrap(), f.bytes, "{}", f.path);
        }
        assert_eq!(write_assets(&dir).unwrap(), (n, bytes));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), n);
        std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }

    /// Every text file beneath a managed skill resolves its references
    /// through the release's files, just as Hermes' skill_view does.
    #[test]
    fn every_managed_skill_reference_exists() {
        let mut missing = std::collections::BTreeSet::new();
        for skill in SKILLS.files.iter().filter(|f| f.path.ends_with("/SKILL.md")) {
            let root = skill.path.strip_suffix("SKILL.md").unwrap();
            for f in SKILLS.files.iter().filter(|f| f.path.starts_with(root)) {
                if let Ok(text) = String::from_utf8(bytes_of(&SKILLS, f)) {
                    for reference in super::skill_references::paths(&text) {
                        let target = format!("{root}{reference}");
                        if !SKILLS.files.iter().any(|f| f.path == target || f.path.starts_with(&format!("{}/", target.trim_end_matches('/')))) {
                            missing.insert(format!("{} mentions missing {reference}", f.path));
                        }
                    }
                }
            }
        }
        assert!(missing.is_empty(), "{}", missing.into_iter().collect::<Vec<_>>().join("\n"));
    }

    /// The optional skills' catalog (`cargo xtask skills-catalog`) is the
    /// pinned Hermes image's: a move of images/hermes/Dockerfile's pin
    /// without it fails here, its digest's too (one moved under the same
    /// tag, whose skills may differ). It is the skills template's data, each entry
    /// an id the boot can switch on with a name and a description.
    #[test]
    fn the_optional_skills_catalog_is_the_pinned_hermes() {
        let (f, content_type) = shell_published("optional-skills-hermes.json").expect("the shell publishes the catalog");
        assert_eq!(content_type, "application/json");
        assert!(SKILLS.file("catalog/hermes.json").is_none(), "the release's alone, no skills fragment's file");
        let catalog: serde_json::Value = serde_json::from_slice(&std::fs::read(repo().join("cell/shell").join(f.path)).unwrap()).unwrap();
        let pin = std::fs::read_to_string(repo().join("images/hermes/Dockerfile")).unwrap();
        let pin = pin.lines().find_map(|l| l.strip_prefix("ARG HERMES=")).expect("the Dockerfile pins Hermes");
        assert_eq!(catalog["image"].as_str(), Some(pin.trim()), "the catalog was read from another image than the pin: run `cargo xtask skills-catalog`");
        let version = catalog["hermes"].as_str().unwrap();
        assert!(pin.contains(&format!("-{version}-")), "the catalog is Hermes {version}'s, the pin {pin}: run `cargo xtask skills-catalog`");
        assert_eq!(catalog["runtime"], "hermes");
        let skills = catalog["skills"].as_array().unwrap();
        let ids: std::collections::BTreeSet<&str> = skills.iter().map(|s| s["id"].as_str().unwrap()).collect();
        assert_eq!(ids.len(), skills.len(), "ids are unique");
        for s in skills {
            let id = s["id"].as_str().unwrap();
            assert!(id.split('/').count() >= 2 && id.split('/').all(|p| !p.is_empty() && !p.starts_with('.')), "{id}");
            assert!(s["name"].as_str().is_some_and(|n| !n.is_empty()) && s["description"].as_str().is_some_and(|d| !d.is_empty()), "{id}");
        }
    }

    #[test]
    fn every_template_has_a_manifest() {
        for t in ALL {
            assert!(t.file("fragment.json").is_some(), "{} has no fragment.json", t.name);
        }
    }

    /// A template an author starts from (`fragment new`) has a manifest the
    /// platform takes, and says what each of its operations does, as the
    /// guide asks of every author's.
    #[cfg(feature = "embed")]
    #[test]
    fn a_scaffolds_operations_say_what_they_do() {
        mod names {
            include!("blessed_names.rs");
        }
        for t in ALL.iter().filter(|t| !names::BLESSED.contains(&t.name)) {
            let bytes = t.file("fragment.json").expect("every template has one").bytes;
            let m = fragment_core::manifest::parse(bytes).unwrap_or_else(|e| panic!("{}'s fragment.json: {e}", t.name));
            let undescribed: Vec<&String> = m.operations.iter().filter(|(_, d)| d.description.is_none()).map(|(op, _)| op).collect();
            assert!(undescribed.is_empty(), "{} leaves {undescribed:?} undescribed", t.name);
        }
    }

    /// Goal: the doc template's notes hold together, so a fragment that
    /// copies them gets what the README says. Valid: its manifest's
    /// operations are exactly the verbs `applib/notes.mjs` defines and
    /// guards, each public and described, beside the `notes` channel it
    /// publishes to, which takes no posts; `app.mjs` takes the mixin; the
    /// page marks its column and blocks and loads the notes, cursors off;
    /// the README names every verb. Invalid: a verb renamed in one place
    /// and not the others.
    #[cfg(feature = "embed")]
    #[test]
    fn the_doc_templates_notes_hold_together() {
        use fragment_proto::Role;
        let text = |path: &str| std::str::from_utf8(DOC.file(path).unwrap_or_else(|| panic!("doc has {path}")).bytes).expect("utf-8");
        let m = fragment_core::manifest::parse(text("fragment.json").as_bytes()).expect("doc's fragment.json");
        let verbs = ["notes", "annotate", "resolve", "remove_note"];
        let declared: Vec<&str> = m.operations.keys().map(String::as_str).collect();
        let mut sorted = verbs.to_vec();
        sorted.sort_unstable();
        assert_eq!(declared, sorted, "doc declares the notes' verbs, and only them");
        for (name, op) in &m.operations {
            assert_eq!(op.role, Role::Public, "{name}: whoever opens the page; the app decides who writes");
            assert!(op.description.as_deref().is_some_and(|d| !d.is_empty()), "{name} is described");
        }
        let notes = m.channels.get("notes").expect("the notes channel");
        assert!(notes.read == Role::Public && notes.post.is_none(), "the app alone writes the notes channel, which its readers read");
        let mixin = text("applib/notes.mjs");
        assert!(mixin.contains(&format!("const VERBS = {verbs:?};")), "the mixin guards the same verbs");
        for verb in verbs {
            assert!(mixin.contains(&format!("\n    {verb}(")), "the mixin defines {verb}");
            assert!(text("README.md").contains(&format!("`{verb}`")), "the README names {verb}");
        }
        assert!(mixin.contains("call.publish(\"notes\""), "its changes go to the notes channel");
        assert!(text("app.mjs").contains("extends withNotes(DurableObject)"), "app.mjs takes the mixin");
        let page = text("site/index.html");
        for wanted in ["<main data-notes>", "class=\"notes-page\"", "./notes.js", "./notes.css", "./__fragment.css", "data-a=\"lede\""] {
            assert!(page.contains(wanted), "the page has {wanted}");
        }
        assert!(page.contains("<html lang=\"en\">"), "cursors are off by default (the e2e turns them on by this tag)");
    }

    /// Goal: the slides template holds its sources and no build, so the
    /// CLI and every image that carries it pay for no deck's toolchain or
    /// output (the e2e's prebuilt deck is crates/e2e/fixtures/slides-site,
    /// checked beside it); its pins are exact and its lockfile is theirs;
    /// one deck; its notes are the doc's. Invalid: a built file in the
    /// template, a range pin, a lockfile for other pins.
    #[cfg(feature = "embed")]
    #[test]
    fn the_slides_template_is_its_sources() {
        use fragment_proto::Role;
        let file = |path: &str| SLIDES.file(path).unwrap_or_else(|| panic!("slides has {path}")).bytes;
        let text = |path: &str| std::str::from_utf8(file(path)).expect("utf-8");
        let site: Vec<&str> = SLIDES.files.iter().filter_map(|f| f.path.strip_prefix("site/")).collect();
        assert_eq!(site, ["index.html"], "no build in the template: only the page that says to build it");
        assert!(text("site/index.html").contains("node scripts/build.mjs") && !text("site/index.html").contains("<script"), "a page with no code, saying how to build");
        let total: u64 = SLIDES.files.iter().map(|f| f.size).sum();
        assert!(total < 256 * 1024, "the template's sources are small: {total} bytes");
        let pkg: serde_json::Value = serde_json::from_str(text("package.json")).expect("package.json");
        for (dep, pin) in pkg["dependencies"].as_object().expect("its dependencies") {
            assert!(pin.as_str().is_some_and(|v| v.bytes().all(|b| b.is_ascii_digit() || b == b'.')), "{dep} is pinned to one version, not {pin}");
        }
        let lock: serde_json::Value = serde_json::from_str(text("package-lock.json")).expect("package-lock.json");
        assert_eq!(lock["packages"][""]["dependencies"], pkg["dependencies"], "the lockfile is package.json's");
        let decks: std::collections::BTreeSet<&str> = SLIDES.files.iter().filter_map(|f| f.path.strip_prefix("slides/")?.split_once('/').map(|(d, _)| d)).collect();
        assert_eq!(decks.into_iter().collect::<Vec<_>>(), ["deck"], "one deck");
        assert_eq!(file("applib/notes.mjs"), DOC.file("applib/notes.mjs").expect("doc's notes").bytes, "the notes are the doc's, copied whole");
        assert!(text("app.mjs").contains("extends withNotes(DurableObject)"), "app.mjs takes the mixin");
        let m = fragment_core::manifest::parse(file("fragment.json")).expect("slides' fragment.json");
        assert_eq!(m.operations.keys().map(String::as_str).collect::<Vec<_>>(), ["annotate", "notes", "remove_note", "resolve"]);
        let present = m.channels.get("present").expect("the present channel");
        assert!(present.read == Role::Public && present.post == Some(Role::Editor), "editors and up present, whoever sees the deck follows");
        let raw: serde_json::Value = serde_json::from_slice(file("fragment.json")).expect("json");
        assert_eq!(raw["immutable"], serde_json::json!(["assets/**"]), "its hashed assets are kept for good, and nothing else");
    }

    /// Goal: the board template is plain files, no package and no build;
    /// its three operations are described (each a tool of `fragment mcp`),
    /// the manifest readable by whoever opens the board and changed by
    /// editors; it holds no frame of its own (an agent writes them at
    /// main), and a frame's page runs only in the board's sandboxed iframe.
    /// Invalid: a dependency, a build output, a frame shipped, a sandbox
    /// that lets a frame be this origin, a frame served as this origin's page.
    #[cfg(feature = "embed")]
    #[test]
    fn the_board_template_is_plain_files() {
        use fragment_proto::Role;
        let file = |path: &str| BOARD.file(path).unwrap_or_else(|| panic!("board has {path}")).bytes;
        let text = |path: &str| std::str::from_utf8(file(path)).expect("utf-8");
        let paths: Vec<&str> = BOARD.files.iter().map(|f| f.path).collect();
        assert_eq!(paths, ["README.md", "app.mjs", "fragment.json", "site/board.css", "site/board.js", "site/index.html"], "plain files: no package, no build, no frame");
        let m = fragment_core::manifest::parse(file("fragment.json")).expect("board's fragment.json");
        assert_eq!(m.operations.keys().map(String::as_str).collect::<Vec<_>>(), ["frames", "put_frame", "remove_frame"]);
        for (name, op) in &m.operations {
            let want = if name == "frames" { Role::Public } else { Role::Editor };
            assert_eq!(op.role, want, "{name}: the board's visibility decides who reads; editors change it");
            assert!(op.description.as_deref().is_some_and(|d| d.len() > 40), "{name} is described");
            assert!(text("README.md").contains(&format!("`{name}`")), "the README names {name}");
        }
        assert!(m.triggers.is_empty(), "put_frame is the one signal: a trigger pauses itself past its hourly runs");
        let page = text("site/board.js");
        assert!(page.contains("const SANDBOX = \"allow-scripts allow-forms\";"), "the board's iframes run scripts and forms");
        assert!(page.contains("frame.srcdoc = body;") && !text("app.mjs").contains("text/html"), "a page is shown from its bytes, and no frame is served as a page of this origin");
        assert_eq!(page.matches("setAttribute(\"sandbox\"").count(), 1, "every frame's iframe is made in one place, with SANDBOX (never allow-same-origin)");
    }
}
