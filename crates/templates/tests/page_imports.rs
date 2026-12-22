//! Goal: a page's modules all load where it is served. A template that
//! links another's site files (the Telegram connector's page is the chat's,
//! the Session Archive's renders as the chat does) serves every module those
//! import, so a module the chat gains (`control.js`) is never a page there
//! that does not start. Method: each relative import in each page file, a
//! script's or its page's, names a file the template holds; the platform's
//! own (`__*`) aside. A test, out of src/, as it reads import syntax from
//! strings (xtask/src/eval_sinks.rs reads src/ as runtime code).
#![cfg(feature = "platform")]

use std::path::PathBuf;

/// The relative module specifiers `source` imports.
fn imports(source: &str) -> Vec<&str> {
    let mut found = Vec::new();
    for open in ["from \"", "from '", "import(\"", "import('", "import \"", "import '"] {
        let close = open.chars().last().unwrap();
        for (at, _) in source.match_indices(open) {
            let rest = &source[at + open.len()..];
            let spec = &rest[..rest.find(close).unwrap_or(0)];
            if spec.starts_with("./") || spec.starts_with("../") {
                found.push(spec);
            }
        }
    }
    found
}

#[test]
fn every_module_a_page_imports_is_its_own() {
    let templates = PathBuf::from("../../templates");
    let mut checked = 0;
    for t in fragment_templates::ALL {
        for f in t.files.iter().filter(|f| f.path.starts_with("site/") && !fragment_templates::built(t.name, f.path) && [".js", ".mjs", ".html"].iter().any(|x| f.path.ends_with(x))) {
            let source = std::fs::read_to_string(templates.join(t.name).join(f.path)).unwrap_or_else(|e| panic!("{}/{}: {e}", t.name, f.path));
            for spec in imports(&source) {
                let mut path: Vec<&str> = f.path.split('/').collect();
                path.pop();
                for part in spec.split('/') {
                    match part {
                        "." => {}
                        ".." => assert!(path.pop().is_some(), "{}/{}: {spec} leaves its template", t.name, f.path),
                        part => path.push(part),
                    }
                }
                if path.last().is_some_and(|p| p.starts_with("__")) {
                    continue;
                }
                let path = path.join("/");
                assert!(t.file(&path).is_some(), "{}/{} imports {spec}, which {} does not serve: link it (as its other files are)", t.name, f.path, t.name);
                checked += 1;
            }
        }
    }
    assert!(checked > 20, "the pages' imports were read ({checked})");
}

/// A built name's own (`chat.3f9a2c1b4d5e.js` → `chat.js`): its hash out.
/// A hash is as bundle.rs's `hashed_name` makes it: SHA-256's lowercase
/// hex, 12 characters or more (longer until it holds a digit and a
/// letter), so `shell.0499724193773a.css`'s 14 are a hash too.
#[cfg(feature = "embed")]
fn unhashed(name: &str) -> String {
    let hash = |p: &str| {
        (12..=64).contains(&p.len())
            && p.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            && p.bytes().any(|b| b.is_ascii_digit())
            && p.bytes().any(|b| b.is_ascii_alphabetic())
    };
    name.split('.').filter(|p| !hash(p)).collect::<Vec<_>>().join(".")
}

/// Goal: `unhashed` takes out every hash bundle.rs names, as long as it
/// is. Valid: a 12-character hash, one made longer to hold a digit and a
/// letter, and a whole SHA-256. Invalid: a name with no hash keeps every
/// part, and a part too short, uppercase, or all digits is no hash.
#[cfg(feature = "embed")]
#[test]
fn unhashed_takes_out_a_hash_of_any_length_the_bundler_names() {
    assert_eq!(unhashed("chat.3f9a2c1b4d5e.js"), "chat.js");
    assert_eq!(unhashed("shell.0499724193773a.css"), "shell.css");
    assert_eq!(unhashed(&format!("shell.{}.css", "ab12".repeat(16))), "shell.css");
    assert_eq!(unhashed("shell.css"), "shell.css");
    assert_eq!(unhashed("a.3f9a2c1b4d5.js"), "a.3f9a2c1b4d5.js", "11 characters");
    assert_eq!(unhashed("a.3F9A2C1B4D5E.js"), "a.3F9A2C1B4D5E.js", "uppercase");
    assert_eq!(unhashed("a.049972419377.js"), "a.049972419377.js", "digits alone: the bundler goes on");
}

/// Only the build keeps source maps. An unlinked map in the release
/// would still be accessible by name on a blessed template's origin.
#[test]
fn the_release_keeps_source_maps_private() {
    for file in fragment_templates::release_files() {
        assert!(!file.path.ends_with(".map"), "source map in Static Assets: {}", file.path);
    }
}

/// Goal: a built page (crates/templates/bundle.rs) comes in one wave and
/// is kept for good, and is otherwise its page as written (the chat's
/// early socket, the shell's metas). Method: each page build.rs builds,
/// from its release. Valid: each script and stylesheet of its own it
/// names is named by its hash (`site::hashed`, kept for good) and held by
/// its release; it preloads its bundles and the platform's modules they
/// import, nothing else. Each private map names its sources by repo path.
/// Removing hashes and preloads restores the original page.
/// Invalid: a page naming a source module, or
/// a file its release lacks.
#[cfg(feature = "embed")]
#[test]
fn a_built_page_names_its_hashed_files() {
    let root = PathBuf::from("../..");
    let pages: Vec<(&str, &str)> = fragment_templates::BUILT.iter().copied().filter(|(_, p)| p.ends_with("index.html")).collect();
    assert_eq!(pages.len(), 6, "the shell's page and the chat's five: {pages:?}");
    for (at, _) in pages {
        // its release's files beside it, by name
        let (files, prefix, link, dir) = if at == "shell" {
            (fragment_templates::SHELL, "", "/__shell/", "cell/shell/".to_string())
        } else {
            (fragment_templates::blessed::template(at).expect("a built template is blessed").files, "site/", "./", format!("templates/{at}/site/"))
        };
        let file = |name: &str| files.iter().find(|f| f.path.strip_prefix(prefix) == Some(name));
        let page = std::str::from_utf8(file("index.html").expect("its page").bytes).unwrap();
        let open = format!("\"{link}");
        let named: Vec<&str> = page.match_indices(&open).map(|(i, _)| &page[i + open.len()..]).map(|r| &r[..r.find('"').unwrap()]).collect();
        let mut own: Vec<&str> = Vec::new();
        for n in named.iter().copied().filter(|n| !n.starts_with("__") && (n.ends_with(".js") || n.ends_with(".css") || (at != "shell" && n.ends_with(".png")))) {
            if !own.contains(&n) {
                own.push(n);
            }
        }
        assert!(own.iter().any(|n| n.ends_with(".js")), "{at}: its page runs a bundle");
        for name in &own {
            assert!(fragment_core::site::hashed(name) && file(name).is_some(), "{at}: names {name}, which is no hashed file of its release");
        }
        let preload = format!("  <link rel=\"modulepreload\" href=\"{link}");
        let preloads: Vec<&str> = page.lines().filter_map(|l| l.strip_prefix(&preload)).map(|r| &r[..r.find('"').unwrap()]).collect();
        let bundles: Vec<&str> = own.iter().copied().filter(|n| n.ends_with(".js")).collect();
        assert_eq!(preloads.iter().filter(|p| !p.starts_with("__")).copied().collect::<Vec<_>>(), bundles, "{at}: preloads its bundles");
        let mut scripts = String::new();
        for bundle in &bundles {
            let js = std::str::from_utf8(file(bundle).unwrap().bytes).unwrap();
            scripts.push_str(js);
            assert!(!js.contains("sourceMappingURL"), "{at}: {bundle} advertises a source map");
            let bytes = std::fs::read(fragment_templates::source_map(at, bundle)).expect("the bundle's private map");
            let map: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert!(map["mappings"].as_str().is_some_and(|m| !m.is_empty()), "{at}: {bundle} has mappings");
            let sources = map["sources"].as_array().unwrap();
            assert!(!sources.is_empty() && sources.iter().all(|s| s.as_str().is_some_and(|s| root.join(s).is_file())), "{at}: {bundle}'s sources: {sources:?}");
        }
        for platform in preloads.iter().filter(|p| p.starts_with("__")) {
            assert!(scripts.contains(&format!("\"./{platform}\"")), "{at}: preloads {platform}, which no bundle imports");
        }
        let mut written = page.lines().filter(|l| !l.starts_with(&preload)).map(|l| format!("{l}\n")).collect::<String>();
        for name in &own {
            written = written.replace(&format!("{open}{name}\""), &format!("{open}{}\"", unhashed(name)));
        }
        // Strip `?v=<20-hex>` added to `./__fonts/<font>` links for immutable caching.
        for font in named.iter().copied().filter(|n| n.starts_with("__fonts/") && n.contains("?v=")) {
            let (base, ver) = font.split_once("?v=").unwrap();
            let font_name = base.strip_prefix("__fonts/").unwrap();
            let expected = &fragment_templates::shell(font_name).unwrap_or_else(|| panic!("{at}: unknown font {font_name}")).sha256[..20];
            assert_eq!(ver, expected, "{at}: {font} version matches release");
            written = written.replace(&format!("{open}{font}\""), &format!("{open}{base}\""));
        }
        let source = std::fs::read_to_string(root.join(&dir).join("index.html")).unwrap();
        assert_eq!(written, source, "{at}: its built page is its page, but for its hashes and preloads");
    }
}

/// Chat's fonts and avatar should only load when the stylesheet uses them.
/// Check every page sharing chat.css, including the archive, against the
/// release's bytes and the original CSS so no URL can escape rewriting.
#[cfg(feature = "embed")]
#[test]
fn chat_stylesheets_name_immutable_assets_without_preloading_them() {
    for at in ["chat", "telegram", "simplex", "slack", "sessions"] {
        let template = fragment_templates::blessed::template(at).unwrap();
        let page = std::str::from_utf8(template.file("site/index.html").unwrap().bytes).unwrap();
        assert!(!page.contains(r#"rel="preload""#), "{at}: only preload modules");

        let built = |source: &str| {
            let f = template.files.iter()
                .find(|f| fragment_core::site::hashed(f.path) && unhashed(f.path) == source)
                .unwrap_or_else(|| panic!("{at}: missing hashed {source}"));
            let name = f.path.strip_prefix("site/").unwrap();
            assert!(f.sha256.starts_with(name.split('.').nth(1).unwrap()), "{at}: {name} names its bytes");
            (name, f.bytes)
        };
        let (sheet, css) = built("site/chat.css");
        assert!(page.contains(&format!(r#"href="./{sheet}""#)), "{at}: links {sheet}");
        let (image, bytes) = built("site/agent.png");
        assert!(bytes == template.file("site/agent.png").unwrap().bytes, "{at}: the hashed avatar is the original");
        let source = std::str::from_utf8(template.file("site/chat.css").unwrap().bytes).unwrap();
        let mut expected = source.replace(r#"url("agent.png")"#, &format!(r#"url("{image}")"#));
        assert!(expected != source, "{at}: the avatar is used");
        for url in source.split(r#"url("./__fonts/"#).skip(1) {
            let (font, _) = url.split_once('"').unwrap();
            let ver = &fragment_templates::shell(font).unwrap_or_else(|| panic!("{at}: unknown font {font}")).sha256[..20];
            expected = expected.replace(&format!("./__fonts/{font}"), &format!("./__fonts/{font}?v={ver}"));
        }
        assert!(expected.contains("?v="), "{at}: the stylesheet uses versioned fonts");
        assert!(css == expected.as_bytes(), "{at}: only image and font URLs change");
    }
}

/// The document and a subscription without it start with the same windows.
#[test]
fn chat_initial_pages_match_its_subscriptions() {
    let first = fragment_templates::blessed::first_page("chat", "site/index.html").unwrap();
    let source = std::fs::read_to_string("../../templates/chat/site/chat.js").unwrap();
    assert!(source.contains(&format!(r#"getElementById("{}")"#, first.id)));
    for (channel, count) in first.channels {
        assert!(source.contains(&format!("const {}_LAST = {count};", channel.to_uppercase())));
    }
}

/// Goal: the chat page's early socket, unclaimed, gives up when the
/// client's own first dial would (`OPEN_WAIT_MS` and its first backoff,
/// cell/client.mjs), never sooner. Method: the inline script's `WAIT`, and
/// the client's two, read from their files. Valid: equal.
#[test]
fn the_early_socket_waits_as_the_client_does() {
    let root = PathBuf::from("../..");
    let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap_or_else(|e| panic!("{p}: {e}"));
    let number = |text: &str, after: &str| -> u64 {
        let at = text.find(after).unwrap_or_else(|| panic!("{after:?} is there")) + after.len();
        text[at..].chars().take_while(|c| c.is_ascii_digit() || *c == '_').filter(char::is_ascii_digit).collect::<String>().parse().expect("a number")
    };
    let page = read("templates/chat/site/index.html");
    let client = read("cell/client.mjs");
    let wait = number(&page, "const WAIT=");
    let (open, backoff) = (number(&client, "const OPEN_WAIT_MS = "), number(&client, "let backoff = "));
    assert_eq!(wait, open + backoff, "the early socket's deadline is the client's opening wait and its first backoff");
}
