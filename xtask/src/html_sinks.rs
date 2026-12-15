//! `cargo xtask check`'s HTML-sink pass: no first-party JavaScript turns a
//! string into markup. A page's text (a file, a message, a model's
//! words) becomes DOM through the DOM's constructors and setters only
//! (cell/markdown.mjs renders markdown so; an icon is built of its shapes),
//! so no text can add an element, an attribute or a script to a fragment's
//! origin. The notes viewer once put `marked`'s output in `innerHTML`, and
//! every note's `<img onerror>` ran as its viewers (the 2026-10-16 audit's
//! H2); this pass makes the sink itself the error, wherever it is written.
//! A string run as code outright (`eval`, `Function`, a timer's string) is
//! eval_sinks.rs's, in runtime code.
//!
//! Which source: every file `js_syntax` checks (first-party `.js`, `.mjs`
//! and `.cjs`, less its `VENDORED`), and each inline `<script>` of a `.html`
//! git tracks or would add. A refused name (`REFUSED`) found anywhere in
//! one fails the check, its file and line named: in code, in a string (so
//! `el["innerHTML"]` is found too) and in a comment (so no exception hides
//! in one, and the words never appear). A name is found where it starts a
//! word, and ends one when it ends in a letter (`innerHTMLish` is no
//! `innerHTML`).
//!
//! Besides the names, a few shapes are sinks only by what follows them
//! (`SHAPED`): an `on…` attribute set by `setAttribute`, a `<script>` the
//! page makes, and a `style` attribute set from a string, which the
//! shell's CSP refuses (`style-src` has no 'unsafe-inline': the style
//! never applies, and each try is a violation in the console), where the
//! CSSOM (`el.style.setProperty`) is allowed. `srcdoc` is found in any case.
//!
//! An exception is a place that must turn a string into markup:
//! `ALLOWED`, each with why. Like `js_syntax`'s lists, an entry that no
//! longer matches fails the check, so a stale one never waves a new use
//! through.
//!
//! What a text scan cannot see, and review must: a name built at run time
//! (`el["inner" + "HTML"]`, `Reflect.set`, `document[name]`), a sink taken
//! into a variable first (`const write = document.write`), a URL of
//! `javascript:` set on a link or `location` (the renderer's links are held
//! to safe schemes, and a page's own must be), and the text of a `<script>`
//! the page did not make here.

use std::path::Path;

use anyhow::{ensure, Context, Result};

/// The names that turn a string into markup, each with what it does. One
/// in lower case (an attribute's) is found in any case.
pub const REFUSED: [(&str, &str); 10] = [
    ("innerHTML", "parses a string as markup"),
    ("outerHTML", "parses a string as markup"),
    ("insertAdjacentHTML", "parses a string as markup"),
    ("document.write", "parses a string into the document"),
    ("document.writeln", "parses a string into the document"),
    ("srcdoc", "makes a frame's document of a string"),
    ("DOMParser", "parses a string as markup (its event handlers run once inserted)"),
    ("createContextualFragment", "parses a string as markup"),
    ("setHTMLUnsafe", "parses a string as markup"),
    ("parseHTMLUnsafe", "parses a string as markup"),
];

/// A test of the text after a name's `(` and any space.
pub type Follows = fn(&str) -> bool;

/// The shapes that are sinks by what follows a name: `(name, after, what)`.
pub const SHAPED: [(&str, Follows, &str); 3] = [
    ("setAttribute", event_attribute, "sets an event handler (on…) from a string"),
    ("setAttribute", style_attribute, "sets an inline style from a string, which the shell's CSP refuses: set it by the CSSOM (el.style.setProperty)"),
    ("createElement", script_element, "makes a <script>, whose text runs"),
];

// `"on…` or `'on…`: an attribute that is an event handler.
fn event_attribute(after: &str) -> bool {
    let mut chars = after.chars();
    matches!(chars.next(), Some('"' | '\'' | '`')) && chars.as_str().get(..2).is_some_and(|on| on.eq_ignore_ascii_case("on"))
}

// `"style"`, in any case and quote
fn style_attribute(after: &str) -> bool {
    quoted_word(after, "style")
}

// `"script"`, in any case and quote
fn script_element(after: &str) -> bool {
    quoted_word(after, "script")
}

// `word` whole in quotes, in any case: `"style"`, `'STYLE'`, never `"styles"`
fn quoted_word(after: &str, word: &str) -> bool {
    let mut chars = after.chars();
    matches!(chars.next(), Some('"' | '\'' | '`')) && chars.as_str().get(..word.len()).is_some_and(|w| w.eq_ignore_ascii_case(word)) && chars.as_str()[word.len()..].starts_with(['"', '\'', '`'])
}

/// The places that must, each `(path, name, why)`.
pub const ALLOWED: [(&str, &str, &str); 2] = [(
    "templates/chat/site/visuals.js",
    "srcdoc",
    "the chat's opaque sandbox runs only its own nonce-bound renderer under a deny-all CSP. Validated JSON arrives over a private port, never in the document",
), (
    "templates/board/site/board.js",
    "srcdoc",
    "a board's frame: the agent's own page, shown in an iframe sandboxed without allow-same-origin, so an opaque origin and never this fragment's; how the board shows a page of any size with its scripts while the platform serves the file itself inert (FIN-428)",
)];

/// More inline scripts than this in one page means the scan is reading
/// something that is not one.
const SCRIPTS_PER_PAGE_MAX: usize = 64;

/// A refused name found: where, which, and what it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sink {
    pub path: String,
    pub line: usize,
    pub name: &'static str,
    pub why: &'static str,
}

/// A piece of first-party JavaScript: a file, or a page's inline script,
/// with the line of its file it starts on.
pub struct Source {
    pub path: String,
    pub text: String,
    pub first_line: usize,
}

/// The repo's first-party JavaScript: each file `js_syntax` checks, and
/// each inline script of its pages.
pub fn sources(root: &Path) -> Result<Vec<Source>> {
    let listed = crate::js_syntax::listed(root)?;
    let canonical_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut out = vec![];
    for (path, _) in crate::js_syntax::select(listed.iter().cloned())? {
        let text = std::fs::read_to_string(root.join(&path)).with_context(|| format!("read {path}"))?;
        // A connector serves the chat's very same module through a symlink.
        // Scan every file, attributing a link only to its listed source.
        let path = if root.join(&path).is_symlink() {
            let target = root.join(&path).canonicalize()?;
            target.strip_prefix(&canonical_root).ok().and_then(Path::to_str).and_then(|p| listed.get(p)).cloned().unwrap_or(path)
        } else {
            path
        };
        out.push(Source { path, text, first_line: 1 });
    }
    for path in listed.iter().filter(|p| p.ends_with(".html") && !crate::js_syntax::vendored(p)) {
        let text = std::fs::read_to_string(root.join(path)).with_context(|| format!("read {path}"))?;
        out.extend(inline_scripts(path, &text)?);
    }
    ensure!(out.iter().any(|s| s.path == "cell/markdown.mjs"), "the sources hold no cell/markdown.mjs: the walk is broken");
    Ok(out)
}

/// A page's inline scripts (a `<script>` with no `src`), each with the line
/// it starts on.
pub fn inline_scripts(path: &str, html: &str) -> Result<Vec<Source>> {
    // ASCII lowercase keeps byte offsets: they index `html` as they index `lower`
    let lower = html.to_ascii_lowercase();
    let mut out = vec![];
    let mut at = 0;
    // each pass moves `at` past a script's end, or stops
    while let Some(open) = lower[at..].find("<script").map(|i| at + i) {
        let tag_end = lower[open..].find('>').map(|i| open + i + 1).with_context(|| format!("{path}: a <script> tag that never closes"))?;
        let body_end = lower[tag_end..].find("</script").map(|i| tag_end + i).with_context(|| format!("{path}: a <script> with no </script>"))?;
        if !has_attribute(&lower[open..tag_end], "src") {
            let first_line = html[..tag_end].matches('\n').count() + 1;
            out.push(Source { path: path.to_string(), text: html[tag_end..body_end].to_string(), first_line });
        }
        ensure!(out.len() <= SCRIPTS_PER_PAGE_MAX, "{path}: more than {SCRIPTS_PER_PAGE_MAX} inline scripts");
        at = body_end;
    }
    Ok(out)
}

// Whether a tag (lower case) has the attribute `name`: preceded by space,
// followed by `=` or the tag's end (so `data-src` is no `src`).
fn has_attribute(tag: &str, name: &str) -> bool {
    tag.match_indices(name).any(|(i, _)| {
        let before = tag[..i].chars().next_back().is_some_and(|c| c.is_ascii_whitespace());
        let after = after_space(&tag[i + name.len()..]);
        before && (after.starts_with('=') || after.starts_with('>') || after.starts_with('/'))
    })
}

/// Every refused name and shape in `source`, by line.
pub fn sinks(source: &Source) -> Vec<Sink> {
    let mut found = vec![];
    for (n, line) in source.text.lines().enumerate() {
        let lower = line.to_ascii_lowercase();
        for (name, why) in REFUSED {
            // a lower-case name is an attribute's, which HTML reads in any case
            let hay = if name.bytes().all(|b| !b.is_ascii_uppercase()) { lower.as_str() } else { line };
            if words(hay, name).next().is_some() {
                found.push(Sink { path: source.path.clone(), line: source.first_line + n, name, why });
            }
        }
        for (name, follows, why) in SHAPED {
            let shaped = words(line, name).any(|i| {
                let rest = after_space(&line[i + name.len()..]);
                rest.strip_prefix('(').is_some_and(|args| follows(after_space(args)))
            });
            if shaped {
                found.push(Sink { path: source.path.clone(), line: source.first_line + n, name, why });
            }
        }
    }
    found
}

// Where `word` stands as a word in `line`: no identifier character before
// it, nor after it when it ends in one. Bounded by the line: each match
// moves past the one before.
fn words<'a>(line: &'a str, word: &'a str) -> impl Iterator<Item = usize> + 'a {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$';
    line.match_indices(word).map(|(i, _)| i).filter(move |&i| {
        let starts = line[..i].chars().next_back().is_none_or(|c| !ident(c));
        let ends = !word.ends_with(ident) || line[i + word.len()..].chars().next().is_none_or(|c| !ident(c));
        starts && ends
    })
}

fn after_space(text: &str) -> &str {
    text.trim_start_matches([' ', '\t'])
}

/// Fails on every refused name `allowed` does not name, and on an
/// `allowed` entry that names nothing found.
pub fn check(sources: &[Source], allowed: &[(&str, &str, &str)]) -> Result<()> {
    let mut used = vec![false; allowed.len()];
    let mut refused = vec![];
    for sink in sources.iter().flat_map(sinks) {
        match allowed.iter().position(|(path, name, _)| *path == sink.path && *name == sink.name) {
            Some(i) => used[i] = true,
            None => refused.push(sink),
        }
    }
    let listed: Vec<String> = refused.iter().map(|s| format!("{}:{}: {} ({})", s.path, s.line, s.name, s.why)).collect();
    ensure!(
        listed.is_empty(),
        "first-party JavaScript turns a string into markup or an inline style (xtask/src/html_sinks.rs), {} place(s); build the DOM instead (cell/markdown.mjs for markdown, an icon's shapes for an icon, el.style for a style):\n{}",
        listed.len(),
        listed.join("\n")
    );
    for (i, (path, name, why)) in allowed.iter().enumerate() {
        ensure!(used[i], "html_sinks::ALLOWED names {name} in {path} ({why}), and it is not there: remove the entry");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fragment_devstack as devstack;

    fn source(path: &str, text: &str) -> Source {
        Source { path: path.to_string(), text: text.to_string(), first_line: 1 }
    }

    /// Where each sink found is, and its name.
    fn places(found: &[Sink]) -> Vec<(String, usize, &'static str)> {
        found.iter().map(|s| (s.path.clone(), s.line, s.name)).collect()
    }

    /// Goal: a planted sink fails the check, named by its file, line and
    /// name, and what it does. Method: each refused name and shape in code,
    /// in a string and in a comment, beside clean code and names that only
    /// contain one.
    #[test]
    fn a_planted_sink_fails_the_check_naming_its_line() {
        let clean = source(
            "site/clean.js",
            "const p = document.createElement(\"p\");\np.textContent = text;\nconst innerHTMLish = 1;\np.setAttribute(\"aria-label\", text);\ndocument.createElement(\"scripts-list\");\np.setAttribute(\"styles\", x);\np.style.setProperty(\"--x\", \"1px\");\nif (p.hasAttribute(\"style\")) p.getAttribute(\"style\");\n",
        );
        check(&[source("site/clean.js", &clean.text)], &[]).expect("clean code passes");
        assert!(sinks(&clean).is_empty(), "{:?}", sinks(&clean));
        let planted = [
            ("a.js", "ok();\nnode.innerHTML = text;\n", 2, "innerHTML"),
            ("b.mjs", "node[\"outerHTML\"] = text;\n", 1, "outerHTML"),
            ("c.js", "x.insertAdjacentHTML(\"beforeend\", text);\n", 1, "insertAdjacentHTML"),
            ("d.js", "\n\ndocument.write(text);\n", 3, "document.write"),
            ("e.js", "document.writeln(text);\n", 1, "document.writeln"),
            ("f.js", "frame.srcdoc = page;\n", 1, "srcdoc"),
            ("g.js", "new DOMParser().parseFromString(text, \"text/html\");\n", 1, "DOMParser"),
            ("h.js", "range.createContextualFragment(text);\n", 1, "createContextualFragment"),
            ("i.js", "el.setHTMLUnsafe(text);\n", 1, "setHTMLUnsafe"),
            ("l.js", "// one must never write el.innerHTML here\n", 1, "innerHTML"),
            ("n.js", "frame.setAttribute(\"srcDoc\", page);\n", 1, "srcdoc"),
            ("o.js", "Document.parseHTMLUnsafe(text);\n", 1, "parseHTMLUnsafe"),
            ("p.js", "el.setAttribute(\"onclick\", code);\n", 1, "setAttribute"),
            ("q.js", "el.setAttribute( 'OnLoad', code);\n", 1, "setAttribute"),
            ("t.js", "const s = document.createElement(\"SCRIPT\");\n", 1, "createElement"),
            ("u.js", "row.setAttribute(\"style\", was.getAttribute(\"style\"));\n", 1, "setAttribute"),
            ("v.js", "el.setAttribute( 'Style', css);\n", 1, "setAttribute"),
        ];
        for (path, text, line, name) in planted {
            let s = source(path, text);
            assert_eq!(places(&sinks(&s)), [(path.to_string(), line, name)], "{path}");
            let err = check(&[source("site/clean.js", &clean.text), s], &[]).expect_err(path).to_string();
            assert!(err.contains(&format!("{path}:{line}: {name}")), "{err}");
            assert!(!err.contains("site/clean.js"), "only the planted file is named: {err}");
        }
        // each shape of one name says its own why: a style is not an event handler
        let style = check(&[source("u.js", "row.setAttribute(\"style\", s);\n")], &[]).expect_err("a style attribute").to_string();
        assert!(style.contains("u.js:1: setAttribute (sets an inline style from a string, which the shell's CSP refuses: set it by the CSSOM (el.style.setProperty))"), "{style}");
        let handler = check(&[source("p.js", "el.setAttribute(\"onclick\", code);\n")], &[]).expect_err("a handler").to_string();
        assert!(handler.contains("p.js:1: setAttribute (sets an event handler (on…) from a string)"), "{handler}");
    }

    /// Goal: a page's inline scripts are scanned, at their own lines, and
    /// nothing else of the page is. Method: a page with an inline script, a
    /// script by `src`, and the words in its markup.
    #[test]
    fn a_pages_inline_script_is_scanned_at_its_line() {
        let page = "<!doctype html>\n<p>innerHTML is a word here</p>\n<script src=\"./app.js\"></script>\n<SCRIPT type=\"module\">\n  const a = 1;\n  b.innerHTML = a;\n</script>\n";
        let scripts = inline_scripts("site/index.html", page).expect("the page's scripts");
        assert_eq!(scripts.len(), 1, "the inline one alone");
        assert_eq!(scripts[0].first_line, 4);
        assert_eq!(places(&sinks(&scripts[0])), [("site/index.html".to_string(), 6, "innerHTML")]);
        assert!(inline_scripts("x.html", "<script>never closed").is_err(), "a script with no end is an error, not a pass");
        let data_src = inline_scripts("y.html", "<script data-src=\"x.js\">a.innerHTML = b;</script><script defer src=x.js></script>").expect("scripts");
        assert_eq!(data_src.len(), 1, "a data-src is no src: its body is scanned, and a real src's is not");
    }

    /// Goal: an exception exempts its file's name and nothing else, and a
    /// stale one fails. Method: the same sink allowed, allowed in another
    /// file, and an entry that matches nothing.
    #[test]
    fn an_exception_is_exact_and_never_stale() {
        let probe = source("fixtures/probe.mjs", "el.innerHTML = \"<b>1</b>\";\n");
        check(&[source("fixtures/probe.mjs", &probe.text)], &[("fixtures/probe.mjs", "innerHTML", "a probe")]).expect("allowed");
        assert!(check(&[probe], &[("fixtures/other.mjs", "innerHTML", "elsewhere")]).is_err(), "another file's entry exempts nothing");
        let err = check(&[source("a.js", "ok();\n")], &[("fixtures/probe.mjs", "innerHTML", "a probe")]).expect_err("stale").to_string();
        assert!(err.contains("ALLOWED names innerHTML in fixtures/probe.mjs"), "{err}");
    }

    /// Goal: the repo itself holds no sink but its listed exceptions, and
    /// the walk reaches the renderer, the shell, the templates and pages.
    #[test]
    fn the_repo_holds_no_html_sink() {
        let root = devstack::repo_root();
        let found = sources(&root).expect("the repo's sources");
        for path in ["cell/markdown.mjs", "cell/files.mjs", "cell/shell/shell.js", "templates/chat/site/chat.js", "templates/sessions/site/sessions.js", "templates/todo/site/index.html"] {
            assert!(found.iter().any(|s| s.path == path), "{path} is scanned");
        }
        check(&found, &ALLOWED).expect("no HTML sink in first-party JavaScript");
    }
}
