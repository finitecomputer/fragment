//! Blessed templates (docs/cloudflare-v1.md, decision 40): a chat, an agent
//! or a brain fragment names its template in `fragment.json` (`template`), and
//! the platform's release serves that template's manifest, its site, and
//! its app code (`app.mjs`, with `applib/`), so one deploy of the platform
//! updates every chat, with no copies to drift. The fragment's own repo
//! holds only its face (`meta`) and its data (an agent's `SOUL.md`). A
//! fragment that wants other code forks: its files become its own, and its
//! `fragment.json` names no template.
//!
//! The cell installs a blessed fragment's code from here (cell/src/plane.rs:
//! the release's code under the release's identity, `loader_id`, so a
//! platform deploy that changes it starts a fresh worker, as a new commit
//! would) and serves its site (cell/src/serve.rs), each file's bytes read
//! from its Static Assets by the hash this index names (cell/src/assets.rs).

use std::collections::BTreeMap;

use crate::{File, Template};
use fragment_core::manifest::{self, Manifest};
use fragment_proto::limits;

include!("blessed_names.rs");

/// The blessed templates that are hosted doors (docs/api.md, "An agent's
/// doors"): a fragment made from one is its owner's alone to edit, and may
/// be bound as their agent's door of its name while it runs no other code
/// (cell/src/doors.rs).
pub const CONNECTORS: &[&str] = &["simplex", "telegram", "slack"];

/// A blessed template, when `name` is one: named statics, never
/// `crate::ALL`, so a binary links only the index of the templates it
/// names (the cell carries the blessed ones and not `notes`).
pub fn template(name: &str) -> Option<&'static Template> {
    match name {
        "agent" => Some(&crate::AGENT),
        "chat" => Some(&crate::CHAT),
        "brain" => Some(&crate::BRAIN),
        "skills" => Some(&crate::SKILLS),
        "sessions" => Some(&crate::SESSIONS),
        "telegram" => Some(&crate::TELEGRAM),
        "simplex" => Some(&crate::SIMPLEX),
        "slack" => Some(&crate::SLACK),
        _ => None,
    }
}

/// A blessed template's data, all of its files at most this many and this
/// large, each file at most `DATA_FILE_MAX_BYTES`: a fragment lists it whole
/// in one answer, and a computer installs it file by file.
pub const DATA_FILES_MAX: usize = 1_000;
pub const DATA_MAX_BYTES: u64 = 4 * 1024 * 1024;
pub const DATA_FILE_MAX_BYTES: u64 = 256 * 1024;

/// A blessed template's icon, when it carries one (docs/api.md, Icons):
/// the icon of each fragment on it that has none of its own, served from
/// the release, so no fragment holds a copy (decision 40).
pub const ICON: &str = "icon.png";

/// Whether `path` of a blessed template is its data: what every fragment on
/// it lists and reads from the release (`GET …/files`, `…/file`, `__files`,
/// `__file`), beneath its own files at the same path. Everything but its
/// manifest, its README, its icon, its code and its site, which the release
/// serves otherwise (decision 40: no copies to drift).
pub fn is_data(path: &str) -> bool {
    path != "fragment.json" && path != "README.md" && path != ICON && !is_code(path) && !path.starts_with("site/")
}

/// A blessed template's icon (`ICON`), when it carries one.
pub fn icon(name: &str) -> Option<&'static File> {
    template(name)?.file(ICON)
}

/// A data file's version, `release:<24 hex>` from its bytes' hash: its
/// `lastCommitSha` in a listing, so a reader fetches again only what a
/// release changed.
pub fn data_version(f: &File) -> String {
    format!("release:{}", &f.sha256[..24])
}

/// A blessed template's data files, in path order (none for a template
/// that is not blessed).
pub fn data(name: &str) -> Vec<&'static File> {
    template(name).map(|t| t.files.iter().filter(|f| is_data(f.path)).collect()).unwrap_or_default()
}

/// The connection a skill is for, as its frontmatter names it (`metadata:
/// fragment: connection: <provider>`): the catalog row an agent must hold
/// to use it (FIN-509). None for a skill of no connection.
pub fn skill_connection(skill_md: &str) -> Option<&str> {
    let front = skill_md.strip_prefix("---\n")?.split_once("\n---")?.0;
    let mut metadata = front.lines().skip_while(|l| l.trim_end() != "metadata:").skip(1).take_while(|l| l.starts_with(' '));
    metadata.by_ref().find(|l| l.trim_end() == "  fragment:")?;
    metadata.take_while(|l| l.starts_with("    ")).find_map(|l| l.trim().strip_prefix("connection:")).map(str::trim).filter(|c| !c.is_empty())
}

/// One data file of a blessed template, when `path` is one.
pub fn data_file(name: &str, path: &str) -> Option<&'static File> {
    template(name)?.file(path).filter(|f| is_data(f.path))
}

/// A blessed template's manifest file, or why there is none.
pub fn manifest_file(name: &str) -> Result<&'static File, String> {
    let t = template(name).ok_or_else(|| format!("no blessed template {name:?} (the platform serves {})", BLESSED.join(", ")))?;
    t.file("fragment.json").ok_or_else(|| format!("the {name} template has no fragment.json"))
}

/// A blessed template's manifest, as it runs, from its file's bytes
/// (`manifest_file`'s).
pub fn manifest(name: &str, bytes: &[u8]) -> Result<Manifest, String> {
    manifest::parse(bytes).map_err(|e| format!("the {name} template's fragment.json: {e}"))
}

/// Which release of a blessed template a fragment runs: a hash of its
/// files, made by the build, so a platform deploy that changes any of them
/// is seen at the fragment's next request (cell/src/plane.rs installs it
/// again).
pub fn release(name: &str) -> Option<&'static str> {
    template(name).map(|t| t.release)
}

/// The file a blessed template serves for repo path `path` (`site/…`).
pub fn site_file(name: &str, path: &str) -> Option<&'static File> {
    if !path.starts_with("site/") {
        return None;
    }
    template(name)?.file(path)
}

/// A release page that asks for the member list and the newest records
/// of these channels in its HTML. The page's usual subscriptions take
/// over from there, or bring the same windows when the page came without.
pub struct FirstPage {
    pub id: &'static str,
    pub channels: &'static [(&'static str, usize)],
}

pub fn first_page(template: &str, path: &str) -> Option<FirstPage> {
    match (template, path) {
        ("chat", "site/index.html") => Some(FirstPage { id: "chat-bootstrap", channels: &[("chat", 100), ("work", 1000)] }),
        _ => None,
    }
}

/// Whether `path` is app code: what a fragment on a blessed template may
/// not carry of its own (it forks to), and what the release serves it.
pub fn is_code(path: &str) -> bool {
    path == "app.mjs" || (path.starts_with("applib/") && (path.ends_with(".mjs") || path.ends_with(".js")))
}

/// A blessed template's app code as the cell installs it: `app.mjs`, its
/// `applib/` modules by path, and its identity, `blessed:<name>@<release>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    pub id: String,
    pub source: String,
    pub modules: BTreeMap<String, String>,
}

/// Why a template's code is no code the cell installs (a build that
/// carries it fails its tests: `every_blessed_template_runs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeFault {
    NotUtf8(&'static str),
    TooManyModules(usize),
    TooLarge(u64),
    /// `applib/` without an `app.mjs` to import it.
    LibWithoutApp,
}

impl CodeFault {
    pub fn message(&self) -> String {
        match self {
            CodeFault::NotUtf8(p) => format!("{p} is not UTF-8"),
            CodeFault::TooManyModules(n) => format!("applib/ has {n} modules; the limit is {}", limits::APPLIB_FILES_MAX),
            CodeFault::TooLarge(n) => format!("app.mjs and applib/ are {n} bytes; the limit is {}", limits::APP_MODULES_MAX_BYTES),
            CodeFault::LibWithoutApp => "applib/ without an app.mjs".into(),
        }
    }
}

/// A blessed template's code files, `app.mjs` and its `applib/` modules in
/// path order, `None` when it carries none (its fragments are channels and
/// a site), held to an app's own limits by the sizes the index names.
pub fn code_files(name: &str) -> Result<Option<Vec<&'static File>>, CodeFault> {
    let Some(t) = template(name) else { return Ok(None) };
    let files: Vec<&'static File> = t.files.iter().filter(|f| is_code(f.path)).collect();
    let source = files.iter().find(|f| f.path == "app.mjs");
    let modules = files.len() - usize::from(source.is_some());
    let total: u64 = files.iter().map(|f| f.size).sum();
    if modules > limits::APPLIB_FILES_MAX {
        return Err(CodeFault::TooManyModules(modules));
    }
    if total > limits::APP_MODULES_MAX_BYTES as u64 || source.is_some_and(|s| s.size > limits::SOURCE_MAX_BYTES as u64) {
        return Err(CodeFault::TooLarge(total));
    }
    match source {
        None if modules == 0 => Ok(None),
        None => Err(CodeFault::LibWithoutApp),
        Some(_) => Ok(Some(files)),
    }
}

/// A blessed template's code from its code files' bytes (`code_files`'s,
/// each with the bytes read for it).
pub fn code(name: &str, read: Vec<(&'static File, Vec<u8>)>) -> Result<Code, CodeFault> {
    let release = release(name).expect("code files are a blessed template's");
    let mut source = None;
    let mut modules = BTreeMap::new();
    for (f, bytes) in read {
        assert!(is_code(f.path), "{} is code", f.path);
        let text = String::from_utf8(bytes).map_err(|_| CodeFault::NotUtf8(f.path))?;
        match f.path {
            "app.mjs" => source = Some(text),
            lib => {
                modules.insert(lib.to_string(), text);
            }
        }
    }
    let source = source.ok_or(CodeFault::LibWithoutApp)?;
    Ok(Code { id: format!("blessed:{name}@{release}"), source, modules })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::bytes_of;

    /// Every blessed template parses, names its kind, has a page (its own,
    /// or the files view its manifest makes its page), and its
    /// code, when it carries some, is within an app's limits and runs the
    /// operations its manifest declares (a chat's push, from its trigger).
    #[test]
    fn every_blessed_template_runs() {
        for name in BLESSED {
            let Some(t) = template(name) else { panic!("{name} is blessed but not under templates/") };
            let m = manifest(name, &bytes_of(t, manifest_file(name).unwrap())).unwrap();
            assert!(m.kind.is_some(), "{name} names its kind");
            assert!(m.template.is_none(), "{name} names no template itself");
            assert!(site_file(name, "site/index.html").is_some() || m.files.as_ref().is_some_and(|f| f.page), "{name} has a page");
            assert_eq!(release(name), Some(t.release), "its release is the build's hash of its files");
            match code_files(name).unwrap_or_else(|e| panic!("{name}: {}", e.message())) {
                Some(files) => {
                    let c = code(name, files.into_iter().map(|f| (f, bytes_of(t, f))).collect()).unwrap_or_else(|e| panic!("{name}: {}", e.message()));
                    assert_eq!(c.id, format!("blessed:{name}@{}", t.release), "its code's identity is the release");
                    assert!(c.source.contains("export class App"), "{name}'s app.mjs exports App");
                    assert!(!m.operations.is_empty(), "{name} declares the operations its code runs");
                    for op in m.operations.keys() {
                        assert!(c.source.contains(&format!("{op}(")), "{name}'s app.mjs has a method for {op}");
                    }
                    for trigger in &m.triggers {
                        assert!(m.operations.contains_key(&trigger.run), "{name}'s trigger runs an operation it declares");
                    }
                }
                None => assert!(m.operations.is_empty() && m.triggers.is_empty(), "{name} declares no operations without code"),
            }
        }
        assert!(code_files("chat").unwrap().is_some(), "the chat carries its push (decision 9)");
        assert!(template("todo").is_none(), "a template not blessed is only ever copied");
        assert_eq!(code_files("todo"), Ok(None), "and its code is no release's");
        assert!(manifest_file("todo").unwrap_err().contains("agent, chat, brain, skills"), "a template not blessed is named so");
        let chat = template("chat").unwrap();
        let files = code_files("chat").unwrap().unwrap();
        let read = |f: &'static File| (f, if f.path == "app.mjs" { vec![0xff] } else { bytes_of(chat, f) });
        assert_eq!(code("chat", files.into_iter().map(read).collect()), Err(CodeFault::NotUtf8("app.mjs")), "bytes that are not UTF-8 are no code");
    }

    /// Goal: every agent's image is one file (cell/shell/CREDITS.md).
    /// Method: the chat's and the shell's are the agent's: one asset.
    #[test]
    fn the_agent_image_is_one_file() {
        let (chat, agent) = (site_file("chat", "site/agent.png").expect("the chat's"), site_file("agent", "site/agent.png").expect("the agent's"));
        assert_eq!(chat.sha256, agent.sha256, "one asset");
        assert_eq!(crate::shell("agent.png").map(|f| f.sha256), Some(agent.sha256), "the shell's too");
    }

    /// Goal: a brain (decision 30) is the platform's files view with the
    /// brain's own code, all of it the template's (FIN-372). Method: it
    /// carries no page of its own; its manifest makes the files view its
    /// page, with its status line, and its triggers keep the index as main
    /// moves, as a release installs, and as someone comes back; its data
    /// are its guide and front page; its code carries its sections and its
    /// guide, which is one template literal.
    #[test]
    fn a_brain_is_the_files_view_and_its_own_code() {
        let brain = template("brain").unwrap();
        assert!(brain.files.iter().all(|f| !f.path.starts_with("site/")), "no page of its own");
        assert_eq!(data("brain").iter().map(|f| f.path).collect::<Vec<_>>(), ["AGENTS.md", "index.md"], "its guide and its front page");
        let m = manifest("brain", &bytes_of(brain, manifest_file("brain").unwrap())).unwrap();
        assert_eq!(m.kind(), fragment_proto::FragmentKind::Brain);
        assert_eq!(m.files, Some(fragment_core::manifest::FilesDecl { page: true, home: None, status: Some("index_status".into()), graph: true }), "its page is the files view");
        let on: Vec<&str> = m.triggers.iter().filter(|t| t.run == "changed").map(|t| t.on.parts().0).collect();
        assert_eq!(on, ["files", "installed", "woke"], "its index kept as main moves, a release installs, and someone comes back");
        let files = code_files("brain").unwrap().expect("a brain carries code");
        let c = code("brain", files.into_iter().map(|f| (f, bytes_of(brain, f))).collect()).unwrap();
        assert!(c.modules.contains_key("applib/sections.mjs") && c.modules.contains_key("applib/guide.mjs"), "{:?}", c.modules.keys());
        let guide = &c.modules["applib/guide.mjs"];
        let text = guide.split_once("String.raw`").map(|(_, t)| t).expect("the guide is String.raw");
        let body = text.strip_suffix("`;\n").expect("one template literal, to the end");
        assert!(!body.contains('`') && !body.contains("${"), "the guide holds no backtick or substitution");
        assert!(body.contains("raw/") && body.contains("fragment call <brain> search"), "it says how to ingest and search");
    }

    /// Goal: a brain has an icon with no one making one (docs/api.md,
    /// Icons). Method: the brain's template carries one, an icon as a
    /// making keeps it (a `SIZE` PNG within `ICON_MAX_BYTES`, kept whole
    /// by a `PUT`), and it is no data; a template without one has none.
    #[test]
    fn a_brain_carries_an_icon() {
        use fragment_core::icon;
        let brain = template("brain").unwrap();
        let f = self::icon("brain").expect("the brain's icon");
        let bytes = bytes_of(brain, f);
        assert!(bytes.len() <= icon::ICON_MAX_BYTES, "{} bytes", bytes.len());
        let (w, h, _) = icon::alpha_of(&bytes).expect("a PNG with alpha");
        assert_eq!((w, h), (icon::SIZE, icon::SIZE));
        assert!(data("brain").iter().all(|d| d.path != ICON), "no data");
        assert!(self::icon("chat").is_none() && self::icon("todo").is_none());
    }

    /// Goal: what counts as code is what a fragment on a template may not
    /// carry of its own. Method: app.mjs and applib modules are code; data,
    /// a page's script, and a module outside applib/ are not.
    #[test]
    fn code_is_app_mjs_and_applib() {
        for p in ["app.mjs", "applib/x.mjs", "applib/a/b.js"] {
            assert!(is_code(p), "{p}");
        }
        for p in ["SOUL.md", "site/chat.js", "lib/x.mjs", "applib/notes.md", "app.js", "x/app.mjs"] {
            assert!(!is_code(p), "{p}");
        }
    }

    /// Every hosted door's template is a blessed one, named, and made
    /// members-only (it holds its owner's keys: FIN-352).
    #[test]
    fn every_connector_is_blessed() {
        assert!(CONNECTORS.iter().all(|c| BLESSED.contains(c) && template(c).is_some()), "{CONNECTORS:?}");
        assert!(CONNECTORS.iter().all(|c| fragment_proto::Visibility::made_from(Some(c)) == fragment_proto::Visibility::Members), "{CONNECTORS:?}");
    }

    /// Goal (FIN-747): every door shows its agent's questions one way, as
    /// the computer's own SimpleX shows one. Method: every connector
    /// carries the one question module (the same bytes: Telegram's is a
    /// link to SimpleX's), imports it, and runs its mirror on its agent's
    /// questions on `work` alone (`kinds`), not each step of its turns.
    #[test]
    fn every_connector_asks_one_way() {
        let question = |c: &str| {
            let t = template(c).unwrap();
            bytes_of(t, t.file("applib/question.mjs").unwrap_or_else(|| panic!("{c} carries the question module")))
        };
        for c in CONNECTORS {
            assert_eq!(question(c), question(CONNECTORS[0]), "{c}'s question module is the one");
            let t = template(c).unwrap();
            let app = String::from_utf8(bytes_of(t, t.file("app.mjs").unwrap())).unwrap();
            assert!(app.contains(r#"import { asked } from "./applib/question.mjs";"#), "{c} words its questions with it");
            let m = manifest(c, &bytes_of(t, manifest_file(c).unwrap())).unwrap();
            let asks: Vec<_> = m.triggers.iter().filter(|t| t.on == fragment_proto::TriggerOn::Channel("work".into())).collect();
            assert_eq!(asks.len(), 1, "{c} has one trigger on work");
            assert_eq!((asks[0].run.as_str(), asks[0].from, asks[0].kinds.as_slice()), ("mirror", Some(fragment_proto::IdentityKind::Agent), &["turn.prompt".to_string()][..]), "{c}'s mirror runs on its agent's questions alone");
        }
    }

    /// The named statics are the templates under templates/ of those names,
    /// and only the blessed ones are named.
    #[test]
    fn blessed_templates_are_the_named_ones() {
        for t in crate::ALL {
            match template(t.name) {
                Some(b) => assert!(std::ptr::eq(b, *t), "{} is its own template", t.name),
                None => assert!(!BLESSED.contains(&t.name), "{} is blessed but not named", t.name),
            }
        }
        assert!(BLESSED.iter().all(|n| template(n).is_some()));
        assert!(template("notes").is_none() && template("nope").is_none());
    }

    /// Goal: a blessed template's data is everything its fragments do not get
    /// some other way. Method: the manifest, the README, code and the site are
    /// not data; any other path is.
    #[test]
    fn data_is_everything_but_manifest_readme_code_and_site() {
        for p in ["skills/research/arxiv-finite/SKILL.md", "skills/x/scripts/a.py", "LICENSE", "docs/README.md", "x/app.mjs"] {
            assert!(is_data(p), "{p}");
        }
        for p in ["fragment.json", "README.md", "icon.png", "app.mjs", "applib/a.mjs", "site/index.html", "site/skills/x.md"] {
            assert!(!is_data(p), "{p}");
        }
        assert!(data("agent").is_empty() && data("chat").is_empty(), "the agent and chat templates carry no data");
        assert!(data("todo").is_empty() && data("nope").is_empty(), "a template that is not blessed has none to serve");
        let skills = data("skills");
        let (a, b) = (skills[0], skills[1]);
        assert_eq!(data_version(a), format!("release:{}", &a.sha256[..24]), "a hash of its bytes");
        assert_ne!(data_version(a), data_version(b));
        assert!(data_version(a).len() == "release:".len() + 24);
    }

    /// Goal: decision 17's managed set, as the skills template carries it.
    /// Method: every skill is `skills/<category>/<name>/SKILL.md` with a
    /// frontmatter naming it and saying what it is for; names are unique; the
    /// rewritten skills are there and what they replace is not; nothing
    /// Finite-only, generated, or ours not to redistribute rides along; and
    /// it fits a listing.
    #[test]
    fn the_skills_template_is_the_managed_set() {
        let skills = template("skills").unwrap();
        let files = data("skills");
        assert!(!files.is_empty());
        assert!(files.windows(2).all(|w| w[0].path < w[1].path), "in path order, as data_file searches it");
        let total: u64 = files.iter().map(|f| f.size).sum();
        assert!(files.len() <= DATA_FILES_MAX && total <= DATA_MAX_BYTES, "{} files, {total} bytes", files.len());
        let mut names = std::collections::BTreeSet::new();
        // each connection's skill: its folder, and the connection it names
        let mut connections: Vec<(String, String)> = vec![];
        for f in files.iter().copied() {
            assert!(f.path.starts_with("skills/"), "the managed set is under skills/: {}", f.path);
            assert!(f.size <= DATA_FILE_MAX_BYTES, "{} is {} bytes", f.path, f.size);
            assert!(!f.path.contains("__pycache__") && !f.path.ends_with(".pyc") && !f.path.ends_with(".DS_Store"), "generated: {}", f.path);
            assert_eq!(data_file("skills", f.path), Some(f));
            let bytes = bytes_of(skills, f);
            if let Ok(text) = std::str::from_utf8(&bytes) {
                // the repo is MIT, and the release hands this to every person
                assert!(!text.contains("All rights reserved"), "{} is not ours to redistribute", f.path);
                for finite_only in ["/profile-assets/", "~/.finite/", "FINITECHAT_HOME", "/home/node/", ".hermes/.env", ".hermes/venv", "git.finite.chat"] {
                    assert!(!text.contains(finite_only), "{} names {finite_only}", f.path);
                }
            }
            // a skill is skills/<category>/<name>/ or, uncategorized, skills/<name>/
            let parts: Vec<&str> = f.path.split('/').collect();
            if parts.last() == Some(&"SKILL.md") {
                assert!(matches!(parts.len(), 3 | 4), "{}: a skill sits at skills/<category>/<name>/ or skills/<name>/", f.path);
                let text = std::str::from_utf8(&bytes).expect("a SKILL.md is UTF-8");
                let front = text.strip_prefix("---\n").and_then(|t| t.split_once("\n---")).map(|(f, _)| f).unwrap_or_else(|| panic!("{} has a frontmatter", f.path));
                let name = front.lines().find_map(|l| l.strip_prefix("name:")).map(str::trim).unwrap_or_else(|| panic!("{} names itself", f.path));
                assert_eq!(name, parts[parts.len() - 2], "{}: a skill's name is its directory's", f.path);
                assert!(front.lines().any(|l| l.starts_with("description:")), "{} says what it is for", f.path);
                assert!(names.insert(name.to_string()), "{name} twice");
                if let Some(connection) = skill_connection(text) {
                    assert!(text.contains(&format!("fragment connection call {connection}")), "{}: a connection's skill calls it with `fragment connection call {connection}`", f.path);
                    connections.push((f.path.trim_end_matches("SKILL.md").to_string(), connection.to_string()));
                }
            }
        }
        for rewritten in ["apps-finite", "git-finite", "brain-finite", "calendar-finite", "google-workspace-finite", "image-generation-finite", "model-council-finite", "chat-attachments-finite", "cocod-finite", "nostr-agent-interface-cli-finite", "x-api-finite", "official-records-finite", "people-and-companies-finite", "deep-web-research-finite", "pdf-ocr-finite", "music-generation-finite", "trading-agent-finite", "polymarket-finite", "design-finite", "slides-finite"] {
            assert!(names.contains(rewritten), "{rewritten}");
        }
        // Hermes clips indexed skill descriptions at 60 chars (skill_utils.py SKILL_PROMPT_DESC_LIMIT);
        // keep the Firecrawl research and local OCR skills unclipped and their canonical Alexandria helper in lockstep.
        for short_desc_path in [
            "skills/research/official-records-finite/SKILL.md",
            "skills/research/people-and-companies-finite/SKILL.md",
            "skills/research/deep-web-research-finite/SKILL.md",
            "skills/productivity/pdf-ocr-finite/SKILL.md",
        ] {
            let f = data_file("skills", short_desc_path).expect(short_desc_path);
            let text = String::from_utf8(bytes_of(skills, f)).expect("UTF-8");
            let desc = text
                .strip_prefix("---\n")
                .and_then(|t| t.split_once("\n---"))
                .and_then(|(fm, _)| fm.lines().find_map(|l| l.strip_prefix("description:")))
                .map(|s| s.trim().trim_matches('"').trim_matches('\''))
                .expect("description line");
            assert!(desc.chars().count() <= 60, "{short_desc_path} description exceeds 60 chars ({}): {desc}", desc.chars().count());
        }
        let records_helper = bytes_of(skills, data_file("skills", "skills/research/official-records-finite/alexandria_tools.py").unwrap());
        let people_helper = bytes_of(skills, data_file("skills", "skills/research/people-and-companies-finite/alexandria_tools.py").unwrap());
        assert_eq!(records_helper, people_helper, "official-records-finite and people-and-companies-finite must carry byte-identical alexandria_tools.py");
        for gone in ["shared-skills-finite", "finite-sites-publishing-finite", "publish-web-apps-finite", "website-building-finite", "finitebrain", "llm-wiki-finite", "fal-image-editing-finite", "ml-paper-writing-finite", "powerpoint-finite"] {
            assert!(!names.contains(gone), "{gone} is replaced");
        }
        assert!(names.contains("gws-docs"), "the upstream Docs guide complements connected Google");
        assert!(names.contains("gws-slides"), "the connected Google Slides service skill");
        assert!(names.contains("import-agent-home"), "an agent's home brought over (FIN-463)");
        assert!(names.contains("disk-space-finite"), "room made on a filling disk, files moved to storage");
        assert!(names.contains("team-rooms"), "what a turn in a door's room is told cites it (FIN-508: images/bridge note.rs `place`)");
        // a connection's skill is its docs and its quirks, and no code: the
        // one caller is `fragment connection call` (FIN-509)
        assert!(connections.iter().any(|(_, c)| c == "google"), "Google's skill names its connection");
        for (dir, connection) in &connections {
            let code: Vec<&str> = files.iter().map(|f| f.path).filter(|p| p.starts_with(dir.as_str()) && (p.contains("/scripts/") || [".py", ".sh", ".js"].iter().any(|e| p.ends_with(e)))).collect();
            assert!(code.is_empty(), "{connection}'s skill carries code of its own: {code:?}");
        }
        assert_eq!(skill_connection("---\nname: a\nmetadata:\n  hermes:\n    tags: [A]\n  fragment:\n    connection: linear\n---\n"), Some("linear"));
        for none in ["---\nname: a\n---\n", "---\nname: a\nmetadata:\n  hermes:\n    connection: x\n---\n", "---\nname: a\nconnection: x\n---\n", "no frontmatter"] {
            assert_eq!(skill_connection(none), None, "{none:?}");
        }
        assert!(data_file("skills", "fragment.json").is_none() && data_file("skills", "skills/nope/SKILL.md").is_none());
    }

    /// Goal: `calendar-finite` and the provider skills (`google-workspace-finite`,
    /// `microsoft-finite`) point to each other without contradicting direct
    /// connections or Calendar Source v1 contracts.
    #[test]
    fn calendar_skill_and_provider_pointers_are_aligned() {
        let skills = template("skills").expect("skills");
        let read = |path: &str| {
            let f = data_file("skills", path).unwrap_or_else(|| panic!("missing {path}"));
            String::from_utf8(bytes_of(skills, f)).expect("UTF-8")
        };
        let cal = read("skills/productivity/calendar-finite/SKILL.md");
        let gws = read("skills/productivity/google-workspace-finite/SKILL.md");
        let ms = read("skills/productivity/microsoft-finite/SKILL.md");

        assert!(cal.contains("google-workspace-finite") && cal.contains("microsoft-finite"), "calendar-finite points to both provider skills");
        assert!(cal.contains("fragment runs") && cal.contains("`job`"), "calendar-finite teaches job polling for live connectors");
        assert!(cal.contains("get(\"data\""), "calendar-finite unwraps the fragment --json {{ok, data}} envelope");
        assert!(cal.contains("UTC midnight") && cal.contains("ZoneInfo"), "calendar-finite teaches timezone and all-day UTC midnight rules");
        assert!(cal.contains("fragment schedule"), "calendar-finite distinguishes events from agent routines");
        assert!(gws.contains("calendar-finite"), "google-workspace-finite points back to calendar-finite");
        assert!(ms.contains("calendar-finite"), "microsoft-finite points back to calendar-finite");
        assert_eq!(skill_connection(&cal), None, "calendar-finite is a multi-source router, not a single-provider connection skill");
    }

    /// Goal (2026-11-20, docs/computers.md "Room to restore"): the disk
    /// skill's numbers are the platform's own, never a copy that drifts:
    /// what a computer's files may take at their full size (`du`) for its
    /// save to restore beside the largest image, and where it and its owner
    /// are told (`ROOM_TOLD_MAX` of room left), each in whole GB, rounded
    /// down. A budget or a line that moves fails here until the skill says it.
    #[test]
    fn the_disk_skill_says_the_platforms_room() {
        use fragment_core::computer::{restore_floor, ROOM_TOLD_MAX, IMAGE_DISK_MAX, RESTORE_SLACK_PCT};
        let skill = data_file("skills", "skills/productivity/disk-space-finite/SKILL.md").expect("the disk skill");
        let text = String::from_utf8(bytes_of(template("skills").expect("skills"), skill)).expect("UTF-8");
        // a computer's disk as its `df` reads it, and what a restore may write on it
        let total = (u64::from(fragment_core::price::DISK_MB) * 1_000_000).div_ceil(4096) * 4096;
        let fits = total - IMAGE_DISK_MAX - restore_floor(total);
        let gb = |writes: u64| writes * 100 / (100 + RESTORE_SLACK_PCT) / 1_000_000_000;
        let (most, told) = (gb(fits), gb(fits - ROOM_TOLD_MAX));
        assert_eq!((most, told), (16, 13), "as the skill says them now");
        assert!(text.contains(&format!("Your files may take about {most} GB in all. Past about {told} GB, make room")), "{text}");
        assert!(text.contains("du -sxh /data") && text.contains("du -sxh --apparent-size /data") && !text.contains("Past about 80% used"), "du, allocated and apparent (the larger, as the platform's read: Codex on #1425), never df's percentage");
    }

    /// A command of the import skill's (FIN-401): the agent's terminal starts
    /// each command in its work folder, so a `cd` never carries over, and a
    /// `--dir .` or a `cp … .` after one pushed the work folder itself (its
    /// browser profile, the export) into a brain. Every folder a command
    /// names is named whole (`"$…`, `$…`, `~/…`, `/…`), and none runs `cd`.
    fn the_folders_it_names_are_whole(file: &str, text: &str) -> Vec<String> {
        let whole = |arg: &str| ["\"$", "\"${", "$", "~/", "/", "\"/", "\"~"].iter().any(|p| arg.starts_with(p));
        let mut bad = Vec::new();
        let mut code = false;
        for (n, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("```") {
                code = !code;
                continue;
            }
            if !code {
                continue;
            }
            // each command of the line, `&&`, `||`, `;` and `|` apart
            for cmd in line.split("&&").flat_map(|c| c.split("||")).flat_map(|c| c.split(';')).flat_map(|c| c.split('|')) {
                let words: Vec<&str> = cmd.split_whitespace().collect();
                let args = |from: usize| words[from..].iter().copied().filter(|w| !w.starts_with('-') || *w == "-").collect::<Vec<_>>();
                let say = |why: &str| format!("{file}:{}: {why}: {}", n + 1, line.trim());
                match words.first().copied() {
                    Some("cd") => bad.push(say("a `cd` carries over to no later command")),
                    Some("rm") | Some("mkdir") => {
                        if let Some(a) = args(1).into_iter().find(|a| !whole(a)) {
                            bad.push(say(&format!("{a} is no whole path")));
                        }
                    }
                    Some("cp") => {
                        if let Some(a) = args(1).last().filter(|a| !whole(a)) {
                            bad.push(say(&format!("its target {a} is no whole path")));
                        }
                    }
                    _ => {}
                }
                if let Some(at) = words.iter().position(|w| *w == "--dir") {
                    if words.get(at + 1).is_none_or(|a| !whole(a)) {
                        bad.push(say("its --dir is no whole path"));
                    }
                }
            }
        }
        bad
    }

    /// Goal: the import skill, and its profiles, name every folder whole in
    /// every command, and run no `cd` (FIN-401). Invalid: what led a
    /// move's brain to hold its computer's work folder.
    #[test]
    fn the_import_skill_names_every_folder_whole() {
        let files: Vec<_> = data("skills").into_iter().filter(|f| f.path.starts_with("skills/productivity/import-agent-home/") && f.path.ends_with(".md")).collect();
        assert!(!files.is_empty());
        let skills = template("skills").unwrap();
        let bad: Vec<String> = files.iter().flat_map(|f| the_folders_it_names_are_whole(f.path, std::str::from_utf8(&bytes_of(skills, f)).unwrap())).collect();
        assert!(bad.is_empty(), "{}", bad.join("\n"));
        // what FIN-401's guide ran is refused
        let guide = "```sh\nmkdir -p ~/w && cd ~/w\nfragment sync b --dir .\ncp -R ~/x/. .\nrm -rf site && mkdir site\nfragment deploy b --dir \"$W\"\n```\n";
        assert_eq!(the_folders_it_names_are_whole("guide.md", guide).len(), 5, "{:?}", the_folders_it_names_are_whole("guide.md", guide));
    }

    /// The import skill's one `sh` block that holds `token`, as its agent
    /// runs it.
    fn import_block(token: &str) -> String {
        let skills = template("skills").unwrap();
        let f = skills.file("skills/productivity/import-agent-home/SKILL.md").unwrap();
        let text = String::from_utf8(bytes_of(skills, f)).unwrap();
        let blocks: Vec<String> = text.split("```sh\n").skip(1).filter_map(|b| b.split("\n```").next()).filter(|b| b.contains(token)).map(str::to_string).collect();
        assert_eq!(blocks.len(), 1, "one block of the skill's runs {token}");
        blocks[0].clone()
    }

    /// `script` in bash, as the agent's terminal runs it: its `$HOME` and
    /// `$HERMES_HOME` (`.hermes`) under `home`, starting there. Whether it
    /// succeeded.
    fn run_in(home: &std::path::Path, script: &str) -> bool {
        let ran = std::process::Command::new("bash").arg("-c").arg(script).env("HOME", home).env("HERMES_HOME", home.join(".hermes")).current_dir(home).output().unwrap();
        ran.status.success()
    }

    /// Goal: an import into an agent that was someone already loses nothing
    /// of it, nor anything an earlier import kept (Paul 11-19). Method: the
    /// skill's own commands, each run again as a second import would: each
    /// keeps what was there and puts its own beside it. Invalid: the skill
    /// before, whose second import's copy of an old agent's memories went
    /// over the first's. Replay: run again with nothing new, nothing moves.
    #[test]
    fn the_import_skill_keeps_what_was_there() {
        let home = std::env::temp_dir().join(format!("import-skill-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let put = |path: &str, text: &str| {
            let p = home.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        let read = |path: &str| std::fs::read_to_string(home.join(path)).ok();

        // an old agent's memories, kept whole: a second import's beside the first's
        let memories = import_block("old-agent/memories").replace("<its path>", "agent/hermes-home/memories");
        put("home-import/home/agent/hermes-home/memories/MEMORY.md", "the first old agent's");
        assert!(run_in(&home, &memories));
        put("home-import/home/agent/hermes-home/memories/MEMORY.md", "the second's");
        assert!(run_in(&home, &memories));
        assert_eq!(read("old-agent/memories/memories/MEMORY.md").as_deref(), Some("the first old agent's"), "the first copy is never written over");
        assert_eq!(read("old-agent/memories-2/memories/MEMORY.md").as_deref(), Some("the second's"));

        // an earlier import's folder, set aside whole, each beside the last
        let aside = import_block("home-import-$n");
        put("home-import/progress.md", "an earlier import");
        assert!(run_in(&home, &aside));
        put("home-import/progress.md", "another");
        assert!(run_in(&home, &aside));
        assert!(!run_in(&home, &aside), "replay: nothing to set aside, so its move fails");
        assert_eq!((read("home-import-1/progress.md").as_deref(), read("home-import-2/progress.md").as_deref()), (Some("an earlier import"), Some("another")));
        assert!(!home.join("home-import").exists() && !home.join("home-import-3").exists(), "replay: nothing to set aside, nothing moved");

        // a copy of the agent as it was, before anything of it changes
        put(".hermes/SOUL.md", "who I am");
        put(".hermes/memories/MEMORY.md", "what I remember");
        put(".hermes/skills/mine/SKILL.md", "what I made");
        assert!(run_in(&home, &import_block("self-before-import")));
        let copies: Vec<_> = std::fs::read_dir(home.join("self-before-import")).unwrap().map(|e| e.unwrap().path()).collect();
        assert_eq!(copies.len(), 1);
        let copy = |p: &str| std::fs::read_to_string(copies[0].join(p)).ok();
        assert_eq!((copy("SOUL.md"), copy("memories/MEMORY.md"), copy("skills/mine/SKILL.md")), (Some("who I am".into()), Some("what I remember".into()), Some("what I made".into())));
        assert_eq!(read(".hermes/SOUL.md").as_deref(), Some("who I am"), "the agent itself as it was");
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// Goal (FIN-789): staff's second stage of a finished upgrade is told
    /// apart from a new one, and its done is ok only when every chat file
    /// the stage held was kept. Method: the skill's own blocks, as its agent
    /// runs them. Valid: an earlier import of the same old agent that reached
    /// its report is found; an import that said nothing new since and kept
    /// every file it read is a repair, done ok. Invalid: another old
    /// agent's (one whose id holds this one's), or one that never reached
    /// its report, is not found; an old agent that said things since (given
    /// back, then moved again) is a new upgrade; an import that kept fewer
    /// than the stage held, left some unread, set a copy aside, or a CLI
    /// that counts no files, is not ok. Replay: the same check again
    /// answers the same.
    #[test]
    fn the_import_skill_tells_a_finished_upgrade_asked_again() {
        let home = std::env::temp_dir().join(format!("import-skill-again-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let put = |path: &str, text: &str| {
            let p = home.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        let earlier = import_block("${old}\\.p").replace("<the stage>", "u_ab12.p1.2");
        assert!(!run_in(&home, &earlier), "no earlier import: a new upgrade");
        put("home-import-1/progress.md", "stage u_ab1.p1.1; sent done\nstage xu_ab12.p1.1");
        put("home-import-1/report.md", "a report");
        assert!(!run_in(&home, &earlier), "another old agent's, whose id holds this one's");
        put("home-import-2/progress.md", "stage u_ab12.p1.1\n- sent done");
        assert!(!run_in(&home, &earlier), "this old agent's, but it never reached its report");
        put("home-import-2/report.md", "your old agent is here");
        assert!(run_in(&home, &earlier), "this old agent's, finished");
        assert!(run_in(&home, &earlier), "replay");

        let since = import_block("'.said_since == 0' ");
        let check = import_block(".kept == .store");
        for (answer, repair, ok) in [
            (r#"{"said_since":0,"set_aside":0,"files":{"store":3,"unread":0,"kept":3,"beside_chats":2,"in_folder":1}}"#, true, true),
            (r#"{"said_since":0,"set_aside":0,"files":{"store":0,"unread":0,"kept":0}}"#, true, true),
            (r#"{"said_since":0,"set_aside":0,"files":{"store":3,"unread":0,"kept":2,"left":1}}"#, true, false),
            (r#"{"said_since":0,"set_aside":0,"files":{"store":0,"unread":2,"kept":0}}"#, true, false),
            (r#"{"said_since":0,"set_aside":1,"files":{"store":1,"unread":0,"kept":1}}"#, true, false),
            (r#"{"said_since":4,"set_aside":0,"files":{"store":3,"unread":0,"kept":3}}"#, false, false),
            (r#"{"added":4}"#, false, false),
        ] {
            put("home-import/chats.json", answer);
            assert_eq!((run_in(&home, &since), run_in(&home, &check)), (repair, ok), "{answer}");
        }
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// Goal: a big move never tells the agent to reply to its owner mid-turn
    /// before `fragment home files --store` runs (FIN-701). A reply ends the
    /// agent's turn in Hermes, so steps 3 to 8 never run and nothing wakes it.
    #[test]
    fn the_import_skill_does_not_reply_before_step_3_finishes() {
        let skills = template("skills").unwrap();
        let f = skills.file("skills/productivity/import-agent-home/SKILL.md").unwrap();
        let text = String::from_utf8(bytes_of(skills, f)).unwrap();
        let step3: String = text
            .split_once("## 3. Files, into an app")
            .and_then(|(_, rest)| rest.split_once("## 4. Personality"))
            .expect("step 3..4 section in import-agent-home/SKILL.md")
            .0
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            !step3.contains("first tell your owner"),
            "step 3 must not ask the agent to send a mid-turn message before running home files"
        );
        assert!(
            step3.contains("Don't reply to your owner until step 8"),
            "step 3 must warn against replying mid-turn"
        );
    }

    /// Goal: a finished move tells people truthfully that their old agent is
    /// stopped and kept until Finite's team retires it, never that it is being
    /// switched off for good (FIN-891).
    #[test]
    fn the_import_skill_does_not_say_the_old_agent_is_off_for_good() {
        let skills = template("skills").unwrap();
        let text = String::from_utf8(bytes_of(skills, skills.file("skills/productivity/import-agent-home/SKILL.md").unwrap())).unwrap();
        let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(!flat.contains("switches the old agent off for good"), "SKILL.md must not say finite.computer switches the old agent off for good");
        assert!(flat.contains("stays stopped and kept on finite.computer until Finite's team retires it"));
        assert!(flat.contains("it is stopped and kept on finite.computer until Finite's team retires it"));
    }

    /// Goal: a retried move replaces an earlier attempt's Brain reference copy
    /// and `<id>.json` with what the new stage holds before sending `done`, so
    /// `finite-computer.brains.py` has versions and catch-up runs (FIN-889).
    /// Invalid: a failed extract leaves the earlier reference copy intact, and
    /// a new stage without `<id>.json` never leaves a stale `.json` paired with
    /// new files. Replay: running the block twice is idempotent.
    #[cfg(unix)]
    #[test]
    fn the_import_skill_refreshes_brain_reference_copies_on_retry() {
        use sha2::Digest;
        use std::os::unix::fs::PermissionsExt;

        let skills = template("skills").unwrap();
        let skill_text = String::from_utf8(bytes_of(skills, skills.file("skills/productivity/import-agent-home/SKILL.md").unwrap())).unwrap();
        let skill_flat: String = skill_text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(skill_flat.contains("never copy into a brain an earlier import made by hand"));
        assert!(skill_flat.contains("replacing any older copy in `~/old-finite-brains/`"));
        assert!(skill_flat.contains("every brain in the survey has been made or has a fresh reference copy and version record from this stage"));

        let profile_text = String::from_utf8(bytes_of(skills, skills.file("skills/productivity/import-agent-home/profiles/finite-computer.md").unwrap())).unwrap();
        let blocks: Vec<String> = profile_text
            .split("```sh\n")
            .skip(1)
            .filter_map(|b| b.split("\n```").next())
            .filter(|b| b.contains("old-finite-brains/<id>") && b.contains("brains.py\" copied"))
            .map(str::to_string)
            .collect();
        assert_eq!(blocks.len(), 1, "one block of finite-computer.md writes a Brain reference copy");
        let block = &blocks[0];

        let root = std::env::temp_dir().join(format!("import-skill-fin889-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        let bin = root.join("bin");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&bin).unwrap();

        // Fake `fragment home extract <stage_dir> <rel> --to <dest> --layout <L>`
        // Matches real CLI stderr when absent, and simulates a transient read
        // failure on `<id>.json` when `FAKE_FAIL_JSON=1`.
        let fake_fragment = bin.join("fragment");
        std::fs::write(
            &fake_fragment,
            "#!/bin/sh\nset -eu\n[ \"$1\" = home ] && [ \"$2\" = extract ]\nsrc=\"$3\"\nrel=\"$4\"\ndest=\"$6\"\nif [ \"${FAKE_FAIL_JSON:-0}\" = 1 ] && [ \"${rel%.json}\" != \"$rel\" ]; then echo \"stage read failed: 502 Bad Gateway\" >&2; exit 1; fi\nif [ ! -e \"$src/$rel\" ]; then echo \"\\\"$rel\\\" is no file or folder of this home\" >&2; exit 2; fi\nmkdir -p \"$(dirname \"$dest/$rel\")\"\ncp -R -- \"$src/$rel\" \"$dest/$rel\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake_fragment, std::fs::Permissions::from_mode(0o755)).unwrap();

        let profiles = root.join("profiles");
        std::fs::create_dir_all(&profiles).unwrap();
        let helper_bytes = bytes_of(skills, skills.file("skills/productivity/import-agent-home/profiles/finite-computer.brains.py").unwrap());
        std::fs::write(profiles.join("finite-computer.brains.py"), helper_bytes).unwrap();
        let path_env = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        let run_copy_env = |stage: &std::path::Path, fail_json: bool| -> bool {
            let script = block
                .replace("<id>", "team-brain")
                .replace("<source>", &stage.display().to_string())
                .replace("<L>", "finite-computer")
                .replace("<profiles>", &profiles.display().to_string());
            let out = std::process::Command::new("bash")
                .arg("-c")
                .arg(&script)
                .env("HOME", &home)
                .env("PATH", &path_env)
                .env("FAKE_FAIL_JSON", if fail_json { "1" } else { "0" })
                .current_dir(&home)
                .output()
                .unwrap();
            out.status.success()
        };
        let run_copy = |stage: &std::path::Path| run_copy_env(stage, false);

        let put = |base: &std::path::Path, rel: &str, text: &str| {
            let p = base.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };

        // Pre-FIN-773 attempt 1 leftovers: old page, deleted page, 82-byte json with no versions, stale home extract
        put(&home, "old-finite-brains/team-brain/Field Notes/a.md", "v1");
        put(&home, "old-finite-brains/team-brain/Field Notes/deleted.md", "gone");
        put(&home, "old-finite-brains/team-brain.json", r#"{"name":"Team","kind":"organization","owner_npub":null,"owner":"other"}"#);
        put(&home, "home-import/home/workspace/finitebrain/team-brain/stale.md", "leftover");
        // The move's survey, which `copied --restricted-file` reads (FIN-902): no restricted folders yet.
        put(&home, "home-import/survey.json", r#"{"restricted_folders": []}"#);

        // Attempt 2 stage: updated page, deleted page absent, AGENTS.md excluded, json WITH versions
        let stage_v2 = root.join("stage-v2");
        let v2_sha = hex::encode(sha2::Sha256::digest(b"v2"));
        put(&stage_v2, "workspace/finitebrain/team-brain/Field Notes/a.md", "v2");
        put(&stage_v2, "workspace/finitebrain/team-brain/AGENTS.md", "skip me");
        put(
            &stage_v2,
            "workspace/finitebrain/team-brain.json",
            &serde_json::json!({
                "name": "Team",
                "kind": "organization",
                "owner_npub": null,
                "owner": "other",
                "versions": {
                    "sequence": 2,
                    "folders": [{"path": "Field Notes", "brain": null, "id": "fld_1", "read": true}],
                    "pages": [{"path": "Field Notes/a.md", "brain": null, "object": "obj_1", "revision": 2, "sha256": v2_sha}]
                }
            })
            .to_string(),
        );

        // Valid: retry refreshes copy and version record, drops deleted/stale/excluded files
        assert!(run_copy(&stage_v2));
        assert_eq!(std::fs::read_to_string(home.join("old-finite-brains/team-brain/Field Notes/a.md")).unwrap(), "v2");
        assert!(!home.join("old-finite-brains/team-brain/Field Notes/deleted.md").exists(), "deleted page removed");
        assert!(!home.join("old-finite-brains/team-brain/stale.md").exists(), "stale extract removed");
        assert!(!home.join("old-finite-brains/team-brain/AGENTS.md").exists(), "AGENTS.md excluded");
        assert!(!home.join("home-import/work/brains/team-brain.copy").exists(), "staging folder moved into place");
        let json_v2: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(home.join("old-finite-brains/team-brain.json")).unwrap()).unwrap();
        assert_eq!(json_v2["versions"]["sequence"], 2);
        assert_eq!(json_v2["exact"], serde_json::json!(["Field Notes/a.md"]));

        // Replay: running the block again in the same attempt is idempotent
        assert!(run_copy(&stage_v2));
        assert_eq!(std::fs::read_to_string(home.join("old-finite-brains/team-brain/Field Notes/a.md")).unwrap(), "v2");
        assert!(!home.join("home-import/work/brains/team-brain.copy").exists());

        // Invalid: failed extract leaves the existing reference copy and version record untouched
        let stage_broken = root.join("stage-broken");
        std::fs::create_dir_all(&stage_broken).unwrap();
        assert!(!run_copy(&stage_broken));
        assert_eq!(std::fs::read_to_string(home.join("old-finite-brains/team-brain/Field Notes/a.md")).unwrap(), "v2");
        let still_v2: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(home.join("old-finite-brains/team-brain.json")).unwrap()).unwrap();
        assert_eq!(still_v2["versions"]["sequence"], 2);

        // Invalid: transient read failure fetching `<id>.json` fails the block
        // and leaves BOTH the existing pages and prior version record intact
        let stage_v2b = root.join("stage-v2b");
        put(&stage_v2b, "workspace/finitebrain/team-brain/Field Notes/a.md", "v2b-uncommitted");
        put(&stage_v2b, "workspace/finitebrain/team-brain.json", "{}");
        assert!(!run_copy_env(&stage_v2b, true), "failed read of <id>.json must fail the block");
        assert_eq!(std::fs::read_to_string(home.join("old-finite-brains/team-brain/Field Notes/a.md")).unwrap(), "v2", "prior pages intact after json read error");
        let still_v2_after_json_err: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(home.join("old-finite-brains/team-brain.json")).unwrap()).unwrap();
        assert_eq!(still_v2_after_json_err["versions"]["sequence"], 2, "prior version record intact after json read error");

        // Valid: new stage without `<id>.json` removes any stale `<id>.json` instead of pairing old versions with new files
        let stage_no_json = root.join("stage-no-json");
        put(&stage_no_json, "workspace/finitebrain/team-brain/Field Notes/a.md", "v3");
        assert!(run_copy(&stage_no_json));
        assert_eq!(std::fs::read_to_string(home.join("old-finite-brains/team-brain/Field Notes/a.md")).unwrap(), "v3");
        assert!(!home.join("old-finite-brains/team-brain.json").exists(), "stale .json removed when new stage has none");

        // Valid (FIN-902 kept): restricted folders the survey names for this brain land in the
        // refreshed `<id>.json`, even when the new stage has none of its own.
        put(&home, "home-import/survey.json", r#"{"restricted_folders": [{"brain": "team-brain", "members": 3, "folders": [{"path": "Leadership", "access": "restricted", "readers": ["npub1lead"]}]}]}"#);
        assert!(run_copy(&stage_no_json));
        let restricted: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(home.join("old-finite-brains/team-brain.json")).unwrap()).unwrap();
        assert_eq!(restricted["restricted_folders"][0]["folders"][0]["path"], "Leadership");

        // Invalid (FIN-902 kept): an unreadable survey fails the block and leaves the copy as it was.
        std::fs::remove_file(home.join("home-import/survey.json")).unwrap();
        assert!(!run_copy(&stage_v2), "a missing survey.json must fail the block");
        assert_eq!(std::fs::read_to_string(home.join("old-finite-brains/team-brain/Field Notes/a.md")).unwrap(), "v3");
        assert!(home.join("old-finite-brains/team-brain.json").exists(), "the copy's restrictions kept");

        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Goal: movers who used Telegram on finite.computer are told in both the
    /// import report and the Vault Telegram setup offer to resend anything
    /// sent during the move, and what didn't carry over (FIN-484).
    #[test]
    fn the_import_skill_and_telegram_setup_warn_movers_about_telegram_gaps() {
        let skills = template("skills").unwrap();
        let profile = String::from_utf8(bytes_of(skills, skills.file("skills/productivity/import-agent-home/profiles/finite-computer.md").unwrap())).unwrap();
        let flat: String = profile.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flat.contains("no token to paste"), "must tell movers they don't need to paste a token after Yes");
        assert!(flat.contains("Resend anything sent during the move"), "must tell movers to resend pre-pairing messages");
        for item in ["other Telegram users", "groups", "photos, voice and files", "routines that delivered to Telegram"] {
            assert!(flat.contains(item), "profile missing Telegram caveat: {item}");
        }

        let tg = template("telegram").unwrap();
        let setup = String::from_utf8(bytes_of(tg, tg.file("site/setup.js").unwrap())).unwrap();
        assert!(setup.contains("Your bot is ready to connect."), "Vault offer line kept for e2e and UI");
        assert!(setup.contains("resend anything sent during the move"), "Vault offer must warn to resend messages sent during the move");
        assert!(setup.contains("Other approved users, groups, photos, voice, files and Telegram routines don't carry over."), "Vault offer must list what doesn't carry over");
    }

    #[test]
    fn faults_say_why() {
        assert!(CodeFault::TooManyModules(65).message().contains("64"));
        assert!(CodeFault::NotUtf8("app.mjs").message().contains("app.mjs"));
    }
}
