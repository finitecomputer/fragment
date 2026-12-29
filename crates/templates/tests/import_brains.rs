//! The import's team-brain helper (`import-agent-home/profiles/
//! finite-computer.brains.py`, FIN-774), run as the profile runs it
//! (`python3 -I`), on brains made of files: a team's brain on finite.chat
//! comes together one teammate's copy at a time, by the old brain's own
//! versions (FIN-773), and never takes what a person must decide.
#![cfg(unix)]

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, SystemTime};

/// When a move staged each page (2026-03-03 12:00 UTC): a page put beside
/// another is named for it.
const STAGED_AT: u64 = 1_772_539_200;

/// The helper, from this package's folder, where cargo runs its tests.
const HELPER: &str = "../../templates/skills/skills/productivity/import-agent-home/profiles/finite-computer.brains.py";
const OLD: &str = "brain-1";
const RECORD: &str = "brain/imported-from-finite.json";

/// The old brain at one sequence, as a move stages it: its folders (path,
/// id, whether the old agent could read it) and its pages (path, id,
/// revision, that revision's text). A folder it couldn't read lists none.
struct Old<'a> {
    sequence: u64,
    folders: Vec<(&'a str, &'a str, bool)>,
    pages: Vec<(&'a str, &'a str, u64, &'a str)>,
}

fn hex(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// A folder of the test's own: the team's brain (`brain`, as its agents
/// sync it) and each teammate's copy beside it.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("import-brains-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn put(&self, rel: &str, text: &str) {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn link(&self, rel: &str, to: &str) {
        let p = self.0.join(rel);
        let _ = std::fs::remove_file(&p);
        std::os::unix::fs::symlink(self.0.join(to), p).unwrap();
    }

    fn read(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.0.join(rel)).ok()
    }

    fn rm(&self, rel: &str) {
        let p = self.0.join(rel);
        let _ = std::fs::remove_file(&p).or_else(|_| std::fs::remove_dir_all(&p));
    }

    /// Every file under `rel` with its text, a link as `-> <target>`.
    fn files(&self, rel: &str) -> BTreeMap<String, String> {
        fn walk(root: &std::path::Path, at: &std::path::Path, out: &mut BTreeMap<String, String>) {
            for e in std::fs::read_dir(at).unwrap() {
                let p = e.unwrap().path();
                let name = p.strip_prefix(root).unwrap().to_str().unwrap().to_string();
                match std::fs::symlink_metadata(&p).unwrap() {
                    m if m.is_symlink() => drop(out.insert(name, format!("-> {}", std::fs::read_link(&p).unwrap().display()))),
                    m if m.is_dir() => walk(root, &p, out),
                    _ => drop(out.insert(name, std::fs::read_to_string(&p).unwrap())),
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.0.join(rel), &self.0.join(rel), &mut out);
        out
    }

    /// The helper, as the profile runs it: its answer, or what it said
    /// when it refused. Never a traceback.
    fn run(&self, args: &[&str]) -> Result<Value, String> {
        self.run_capped("unlimited", args)
    }

    /// The helper with each file it writes capped at `kb` KiB (`ulimit
    /// -f`), as a full disk stops a write partway.
    fn run_capped(&self, kb: &str, args: &[&str]) -> Result<Value, String> {
        let helper = std::fs::canonicalize(HELPER).expect("the helper, from crates/templates");
        let script = format!("ulimit -f {kb} && exec python3 -I \"$@\"");
        let out = Command::new("bash").arg("-c").arg(script).arg("bash").arg(helper).args(args).current_dir(&self.0).output().expect("bash runs");
        let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
        assert!(!said.contains("Traceback"), "{args:?}: {said}");
        match out.status.success() {
            true => Ok(serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{args:?}: {e}"))),
            false => Err(said),
        }
    }

    /// `old` staged at `at` with its name file beside it, as a move stages
    /// it: each page its revision's text, but those the old agent `edited`
    /// and never synced.
    fn stage(&self, at: &str, old: &Old, edited: &[(&str, &str)]) {
        for (path, _, _, text) in &old.pages {
            self.put(&format!("{at}/{path}"), edited.iter().find(|(p, _)| p == path).map_or(text, |(_, t)| t));
            let staged = std::fs::File::options().write(true).open(self.0.join(format!("{at}/{path}"))).unwrap();
            staged.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(STAGED_AT)).unwrap();
        }
        let folders: Vec<Value> = old.folders.iter().map(|(path, id, read)| json!({"path": path, "brain": null, "id": id, "read": read})).collect();
        let pages: Vec<Value> = old.pages.iter().map(|(path, id, rev, text)| json!({"path": path, "brain": null, "object": id, "revision": rev, "sha256": hex(text)})).collect();
        let versions = json!({"sequence": old.sequence, "folders": folders, "pages": pages});
        self.put(&format!("{at}.json"), &json!({"name": "Team", "kind": "organization", "owner": "other", "versions": versions}).to_string());
    }

    /// A teammate's reference copy, kept as the profile keeps one.
    fn copy(&self, at: &str, old: &Old, edited: &[(&str, &str)]) {
        self.stage(at, old, edited);
        self.run(&["copied", OLD, &format!("{at}.json"), at]).unwrap();
    }

    /// The team's brain, made from its founder's copy as the profile makes
    /// it: the copy's files, less the folders left out, then `start`.
    fn found(&self, old: &Old, edited: &[(&str, &str)], left_out: &[&str]) -> Value {
        self.copy("founder", old, edited);
        self.make(left_out)
    }

    /// The brain made from the founder's copy as it stands (`found`).
    fn make(&self, left_out: &[&str]) -> Value {
        self.lay();
        self.start(left_out).unwrap()
    }

    /// The brain's work folder made from the founder's copy, before `start`.
    fn lay(&self) {
        for (path, text) in self.files("founder") {
            self.put(&format!("brain/{path}"), &text);
        }
    }

    /// `start`, naming the folders left out, as the profile runs it.
    fn start(&self, left_out: &[&str]) -> Result<Value, String> {
        self.run(&[&["start", OLD, "founder.json", "brain", "founder"], left_out].concat())
    }

    fn catch_up(&self, at: &str) -> Value {
        self.run(&["catch-up", OLD, &format!("{at}.json"), "brain", at]).unwrap()
    }

    fn record(&self) -> Value {
        serde_json::from_str(&self.read(RECORD).unwrap()).unwrap()
    }
}

/// A catch-up's answer: nothing taken and nothing listed, but `said`.
fn answer(said: Value) -> Value {
    let mut all = json!({"added": 0, "updated": 0, "assets": 0, "both": [], "beside": [], "changed": [], "gone": [], "unsynced": [], "missing": [], "older": [], "withheld": [], "extra": [], "refused": [], "unshared": [], "unread": [], "settled": false});
    for (k, v) in said.as_object().unwrap() {
        assert!(all.get(k).is_some(), "{k}");
        all[k] = v.clone();
    }
    all
}

/// Goal (FIN-774): each teammate's catch-up takes what changed only in the
/// old brain, keeps what changed only here, puts the copy's page beside
/// one changed on both, lists what was deleted there or
/// was deleted there, and the last to move leaves the brain whole. Two
/// copies at different sequences: the older takes nothing a newer one
/// took, but may catch up a folder only it could read. Replay: the same
/// copy again moves nothing and lists the same.
#[test]
fn a_team_brain_comes_together_one_move_at_a_time() {
    let d = Dir::new("together");
    let at10 = Old {
        sequence: 10,
        folders: vec![("Notes", "n", true), ("Board", "b", true), ("Leadership", "l", true)],
        pages: vec![("Notes/a.md", "a", 1, "a1"), ("Notes/b.md", "b", 1, "b1"), ("Notes/g.md", "g", 1, "g1"), ("Board/m.md", "m", 1, "m1"), ("Leadership/x.md", "x", 1, "x1")],
    };
    // the founder leaves the restricted folder out: never shared, nor named
    assert_eq!(d.found(&at10, &[], &["Leadership"]), json!({"versions": true, "recorded": 4, "shared": ["Board", "Notes"], "not shared": ["Leadership"], "removed": ["Leadership/x.md"], "withheld": [], "refused": []}));
    assert!(!d.read(RECORD).unwrap().contains("Leadership"));
    d.put("brain/Notes/b.md", "b1, edited here");

    // a newer copy, of a teammate who never could read Board; its note's
    // asset is brought in and the note rewritten after `copied`
    let (note, rewritten) = ("---\nresource: /data/c.png\n---\nc1", "---\nresource: raw/assets/c.png\n---\nc1");
    let at30 = Old {
        sequence: 30,
        folders: vec![("Notes", "n", true), ("Board", "b", false), ("Leadership", "l", true)],
        pages: vec![("Notes/a.md", "a", 2, "a2"), ("Notes/b.md", "b", 2, "b2"), ("Notes/c.md", "c", 1, note), ("Leadership/x.md", "x", 2, "x2")],
    };
    d.copy("t30", &at30, &[]);
    d.put("t30/Notes/c.md", rewritten);
    d.put("t30/Notes/raw/assets/c.png", "c-png");
    let listed = json!({"gone": ["Notes/g.md"], "unshared": ["Leadership"], "unread": ["Board"]});
    let mut first = listed.clone();
    first.as_object_mut().unwrap().extend([
        ("updated".into(), json!(1)),
        ("added".into(), json!(1)),
        ("assets".into(), json!(1)),
        ("beside".into(), json!(["Notes/b (from an old copy, 2026-03-03).md"])),
        ("changed".into(), json!(["Notes"])),
    ]);
    assert_eq!(d.catch_up("t30"), answer(first));
    let brain = d.files("brain");
    assert_eq!(brain["Notes/a.md"], "a2", "changed only there: taken");
    assert_eq!(brain["Notes/b.md"], "b1, edited here", "changed on both: kept");
    assert_eq!(brain["Notes/b (from an old copy, 2026-03-03).md"], "b2", "and the copy's beside it");
    assert_eq!((brain["Notes/c.md"].as_str(), brain["Notes/raw/assets/c.png"].as_str()), (rewritten, "c-png"), "new there: added, with its asset");
    assert_eq!(brain["Notes/g.md"], "g1", "deleted there: listed, never deleted");
    assert_eq!(brain["Board/m.md"], "m1", "a folder this copy couldn't read: untouched");
    assert!(!brain.keys().any(|p| p.starts_with("Leadership/")), "a folder left out never comes in");
    assert_eq!(d.catch_up("t30"), answer(listed), "replay");
    assert_eq!(d.files("brain"), brain, "replay: nothing moves");

    // an older copy, of a teammate who could read Board: Notes takes
    // nothing, not even a page the old brain made and deleted since; Board
    // was taken last from an older copy still, so it catches up
    let at20 = Old {
        sequence: 20,
        folders: vec![("Notes", "n", true), ("Board", "b", true), ("Leadership", "l", false)],
        pages: vec![("Notes/a.md", "a", 1, "a1"), ("Notes/b.md", "b", 1, "b1"), ("Notes/g.md", "g", 1, "g1"), ("Notes/o.md", "o", 1, "o1"), ("Board/m.md", "m", 2, "m2")],
    };
    d.copy("t20", &at20, &[]);
    assert_eq!(d.catch_up("t20"), answer(json!({"updated": 1, "changed": ["Board"], "older": ["Notes/o.md"], "unread": ["Leadership"]})));
    assert_eq!((d.read("brain/Board/m.md").as_deref(), d.read("brain/Notes/a.md").as_deref()), (Some("m2"), Some("a2")));
    assert!(d.read("brain/Notes/o.md").is_none());

    // a person settles what was listed; the last to move finds it whole
    d.put("brain/Notes/b.md", "b2");
    d.rm("brain/Notes/g.md");
    let at40 = Old {
        sequence: 40,
        folders: vec![("Notes", "n", true), ("Board", "b", true), ("Leadership", "l", false)],
        pages: vec![("Notes/a.md", "a", 2, "a2"), ("Notes/b.md", "b", 2, "b2"), ("Notes/c.md", "c", 1, note), ("Board/m.md", "m", 2, "m2")],
    };
    d.copy("t40", &at40, &[]);
    d.put("t40/Notes/c.md", rewritten);
    d.put("t40/Notes/raw/assets/c.png", "c-png");
    assert_eq!(d.catch_up("t40"), answer(json!({"unread": ["Leadership"], "settled": true})));
    assert_eq!(d.record()["pages"]["Notes/b.md"]["revision"], 2, "the same text here: recorded as the newer version");
}

/// Goal: a catch-up brings nothing into a folder the brain doesn't share
/// (left out when it was made, a child left out, one made since, another
/// folder at a shared path), nor an asset into a folder this copy couldn't
/// read; a folder it couldn't read is untouched. Nor does the founder's
/// push carry a folder left out: not its assets, which sit in its parent's
/// wiki, nor a folder's files the old agent could no longer read. Invalid:
/// what would open a restricted folder to the whole team.
#[test]
fn what_the_brain_doesnt_share_never_comes_in() {
    let d = Dir::new("folders");
    // a YAML comment after its asset's name, as a note may have
    let (private, shared) = ("---\nresource: raw/assets/private.pdf\n---\np1", "---\nresource: raw/assets/shared.png # the diagram\n---\na1");
    let at10 = Old {
        sequence: 10,
        folders: vec![("Notes", "n", true), ("Notes/Private", "np", true), ("Board", "b", true), ("Team", "t", true), ("Team/Public", "tp", true), ("Archive", "ar", false), ("Drafts", "dr", true), ("Notes/Old", "no", false)],
        pages: vec![
            ("Notes/a.md", "a", 1, shared),
            ("Notes/Private/p.md", "p", 1, private),
            ("Board/k.md", "k", 1, "k1"),
            ("Team/t.md", "t", 1, "t1"),
            ("Team/Public/u.md", "u", 1, "u1"),
            ("Archive/listed.md", "al", 1, "al1"),
            ("Drafts/y.conflict-1.md", "y", 1, "y1"),
        ],
    };
    d.copy("founder", &at10, &[]);
    d.put("founder/Notes/raw/assets/private.pdf", "the private folder's");
    d.put("founder/Notes/raw/assets/shared.png", "a shared note's");
    // a sync conflict copy names the private asset too: sync never carries it
    d.put("founder/Notes/a.conflict-1.md", "---\nresource: raw/assets/private.pdf\n---\nan old conflict");
    d.put("founder/Notes/raw/assets/old.png", "a folder the old agent lost's");
    d.put("founder/Archive/old.md", "from before the old agent lost it");
    d.put("founder/Drafts/draft.md", "a draft never synced");
    d.put("founder/Notes/Old/n.md", "---\nresource: raw/assets/old.png\n---\nfrom before");
    d.lay();
    // the stale note only in the work folder (laid from an older copy)
    d.rm("founder/Notes/Old");
    let started = json!({
        "versions": true,
        "recorded": 4,
        "shared": ["Board", "Drafts", "Notes", "Team", "Team/Public"],
        "not shared": ["Archive", "Notes/Old", "Notes/Private"],
        "removed": ["Archive/listed.md", "Archive/old.md", "Notes/Old/n.md", "Notes/Private/p.md", "Notes/raw/assets/old.png", "Notes/raw/assets/private.pdf"],
        "withheld": ["Notes/raw/assets/old.png", "Notes/raw/assets/private.pdf"],
        "refused": ["Drafts/y.conflict-1.md"],
    });
    assert_eq!(d.start(&["Notes/Private"]), Ok(started.clone()), "a folder's assets go with it, wherever its note is");
    let made = d.files("brain");
    assert!(made.contains_key("Notes/raw/assets/shared.png") && made.contains_key("Drafts/draft.md"), "{made:?}");
    assert!(!made.keys().any(|p| p.contains("private") || p.contains("Old") || p.contains("old.png") || p.starts_with("Archive")), "{made:?}");
    let mut again = started;
    again["removed"] = json!([]);
    assert_eq!(d.start(&["Notes/Private"]), Ok(again), "replay: the same record, nothing more to take out");
    let note = "---\nresource: raw/assets/v.png\n---\nv1";
    let at20 = Old {
        sequence: 20,
        folders: vec![("Notes", "n", true), ("Notes/Private", "np", true), ("Finance", "f", true), ("Board", "b2", true), ("Team", "t", false), ("Team/Public", "tp", true)],
        pages: vec![
            ("Notes/a.md", "a", 2, "a2"),
            ("Notes/Private/p.md", "p", 2, "p2"),
            ("Finance/f.md", "f", 1, "f1"),
            ("Board/z.md", "z", 1, "z1"),
            ("Team/Public/u.md", "u", 1, "u1"),
            ("Team/Public/v.md", "v", 1, note),
        ],
    };
    d.copy("t20", &at20, &[]);
    d.put("t20/Team/raw/assets/v.png", "v-png");
    let before = d.files("brain");
    assert_eq!(
        d.catch_up("t20"),
        answer(json!({"updated": 1, "added": 1, "changed": ["Notes", "Team/Public"], "withheld": ["Team/raw/assets/v.png"], "unshared": ["Board", "Finance", "Notes/Private"], "unread": ["Team"]}))
    );
    let after = d.files("brain");
    let changed: Vec<_> = after.keys().filter(|p| before.get(*p) != after.get(*p)).collect();
    assert_eq!(changed, ["Notes/a.md", "Team/Public/v.md", "imported-from-finite.json"], "only the shared folders it could read, and the record");
    assert!(d.record()["withheld"].as_array().unwrap().contains(&json!("Team/raw/assets/v.png")), "what it withheld, recorded");

    // a quoted name it can't read exactly names nothing, never another
    // file: here a stale attachment no note names, while a folder is out
    let q = Dir::new("quoted");
    let at10 = Old {
        sequence: 10,
        folders: vec![("Notes", "n", true), ("Notes/Private", "np", true)],
        pages: vec![
            ("Notes/a.md", "a", 1, "---\nresource: 'raw/assets/report.pdf''s notes.pdf'\n---\na1"),
            ("Notes/b.md", "b", 1, "---\nresource: raw/assets/report.pdf's notes.pdf\n---\nb1"),
            ("Notes/Private/p.md", "p", 1, "p1"),
        ],
    };
    q.copy("founder", &at10, &[]);
    q.put("founder/Notes/raw/assets/report.pdf", "the private folder's");
    q.put("founder/Notes/raw/assets/report.pdf's notes.pdf", "a shared note's");
    assert_eq!(
        q.make(&["Notes/Private"]),
        json!({"versions": true, "recorded": 2, "shared": ["Notes"], "not shared": ["Notes/Private"], "removed": ["Notes/Private/p.md", "Notes/raw/assets/report.pdf"], "withheld": ["Notes/raw/assets/report.pdf"], "refused": []})
    );
}

/// Goal: "changed" is by the old brain's revisions, never by bytes. An
/// edit an old agent never synced is never taken, nor written over; a page
/// deleted here never comes back; another page moved onto a path is for a
/// person; a record that lost a page's entry has it again.
#[test]
fn versions_decide_never_bytes() {
    let d = Dir::new("versions");
    let pages = ["a", "u", "v", "w", "d", "e", "p", "h"].map(|x| (format!("Notes/{x}.md"), x, format!("{x}1")));
    let mut at10 = Old { sequence: 10, folders: vec![("Notes", "n", true)], pages: pages.iter().map(|(p, id, t)| (p.as_str(), *id, 1, t.as_str())).collect() };
    at10.pages.push(("Notes/r.md", "r", 3, "r3"));
    // the founder's old agent edited u, v and w, and put r back as its
    // revision 1 was, and never synced them
    d.found(&at10, &[("Notes/u.md", "u, never synced"), ("Notes/v.md", "v, never synced"), ("Notes/w.md", "w, never synced"), ("Notes/r.md", "r1")], &[]);
    assert_eq!(d.record()["pages"]["Notes/u.md"]["written"], Value::Null);
    for deleted in ["w", "d", "e"] {
        d.rm(&format!("brain/Notes/{deleted}.md"));
    }
    let mut record = d.record();
    record["pages"].as_object_mut().unwrap().remove("Notes/h.md");
    d.put(RECORD, &record.to_string());

    let at20 = Old {
        sequence: 20,
        folders: vec![("Notes", "n", true)],
        pages: vec![("Notes/a.md", "a", 1, "a1"), ("Notes/u.md", "u", 2, "u2"), ("Notes/v.md", "v", 1, "v1"), ("Notes/w.md", "w", 2, "w2"), ("Notes/d.md", "d", 1, "d1"), ("Notes/e.md", "e", 2, "e2"), ("Notes/p.md", "q", 1, "q1"), ("Notes/h.md", "h", 1, "h1"), ("Notes/r.md", "r", 1, "r1")],
    };
    // this teammate's old agent edited a, and never synced it
    d.copy("t20", &at20, &[("Notes/a.md", "a, never synced")]);
    // u, w and e changed there since, and were edited or deleted here;
    // another page took p's path there: each kept, the copy's beside it.
    // v: the brain took the founder's edit of revision 1, which this copy
    // holds unedited: nothing newer, so nothing beside it
    let side = |x: &str| format!("Notes/{x} (from an old copy, 2026-03-03).md");
    assert_eq!(
        d.catch_up("t20"),
        answer(json!({"beside": (["e", "p", "u", "w"].map(side)), "changed": ["Notes"], "unsynced": ["Notes/a.md"]}))
    );
    let brain = d.files("brain");
    assert_eq!((brain["Notes/a.md"].as_str(), brain["Notes/u.md"].as_str(), brain["Notes/p.md"].as_str()), ("a1", "u, never synced", "p1"));
    assert_eq!((brain[&side("u")].as_str(), brain[&side("e")].as_str(), brain[&side("p")].as_str()), ("u2", "e2", "q1"));
    assert!(!brain.contains_key(&side("v")));
    assert!(["w", "d", "e"].iter().all(|x| !brain.contains_key(&format!("Notes/{x}.md"))), "deleted here: never back");
    assert_eq!(d.record()["pages"]["Notes/h.md"], json!({"id": [null, "h"], "revision": 1, "written": hex("h1")}), "healed");
    assert_eq!(d.record()["pages"]["Notes/r.md"], json!({"id": [null, "r"], "revision": 3, "written": null}), "never healed to an older revision");
}

/// Goal: a catch-up reads and writes only inside the brain and its copy:
/// a path that climbs out or goes through a link is refused, an asset is
/// one its note's frontmatter names, never written over, never through a
/// link, and something in the way is listed, never a crash.
#[test]
fn paths_and_assets_stay_in_the_brain() {
    let d = Dir::new("paths");
    let with = |name: &str| format!("---\ntitle: {name}\nresource: raw/assets/{name}.png\n---\n{name}");
    let (s, q, diff, link) = (with("s"), with("q"), with("diff"), with("link"));
    // over the 300 bytes a repo path may be, which sync never carries
    let long = format!("Notes/{}/long.md", vec!["d".repeat(100); 3].join("/"));
    let at10 = Old { sequence: 10, folders: vec![("Notes", "n", true)], pages: vec![("Notes/s.md", "s", 1, s.as_str()), ("Notes/q.md", "q", 1, "q1"), ("Notes/k.md", "k", 1, "k1")] };
    d.found(&at10, &[], &[]);
    d.put("brain/Notes/raw/assets/q.png", "q-png");
    d.put("brain/Notes/raw/assets/diff.png", "diff here");
    d.rm("brain/Notes/k.md");
    d.put("brain/Notes/k.md/inside", "a folder at a recorded page's path");
    d.put("brain/Notes/dir.md/inside", "a folder where a page goes");
    d.put("brain/Notes/file", "a file where a folder goes");
    d.put("outside/secret", "never in the brain");

    let at20 = Old {
        sequence: 20,
        folders: vec![("Notes", "n", true)],
        pages: vec![
            ("Notes/s.md", "s", 1, s.as_str()),
            ("Notes/q.md", "q", 2, q.as_str()),
            ("Notes/k.md", "k", 1, "k1"),
            ("Notes/diff.md", "diff", 1, diff.as_str()),
            ("Notes/link.md", "link", 1, link.as_str()),
            ("Notes/body.md", "body", 1, "---\ntitle: body\n---\nresource: raw/assets/none.png"),
            // a file the old home never held: the import leaves its old place
            ("Notes/gone.md", "gone", 1, "---\nresource: /data/never-held.png\n---\ngone"),
            ("Notes/dir.md", "dir", 1, "dir1"),
            ("Notes/file/x.md", "x", 1, "x1"),
            ("Notes/../../escape.md", "esc", 1, "esc1"),
            ("Notes/sym.md", "sym", 1, "sym1"),
            ("Notes/x.conflict-1.md", "conflict", 1, "c1"),
            ("Notes/scan.md", "scan", 1, "---\nresource: raw/assets/scan.conflict-1.png\n---\nscan"),
            (long.as_str(), "long", 1, "l1"),
        ],
    };
    d.copy("t20", &at20, &[]);
    for (asset, text) in [("s", "s-png"), ("q", "q-png"), ("diff", "diff there"), ("scan.conflict-1", "never synced")] {
        d.put(&format!("t20/Notes/raw/assets/{asset}.png"), text);
    }
    d.link("t20/Notes/raw/assets/link.png", "outside/secret");
    d.link("t20/Notes/sym.md", "outside/secret");
    assert_eq!(
        d.catch_up("t20"),
        answer(json!({
            "added": 2, "updated": 1, "assets": 1, "changed": ["Notes"],
            "both": ["Notes/diff.md", "Notes/dir.md", "Notes/file/x.md", "Notes/link.md", "Notes/scan.md"],
            "refused": ["Notes/../../escape.md", long, "Notes/sym.md", "Notes/x.conflict-1.md"],
            "extra": ["Notes/raw/assets/diff.png", "Notes/raw/assets/link.png", "Notes/raw/assets/scan.conflict-1.png"],
        }))
    );
    let brain = d.files("brain");
    assert_eq!(brain["Notes/raw/assets/s.png"], "s-png", "the same note, with an asset only the copy holds: the asset comes");
    assert_eq!((brain["Notes/q.md"].as_str(), brain["Notes/raw/assets/q.png"].as_str()), (q.as_str(), "q-png"), "its asset here already, the same");
    assert_eq!(brain["Notes/raw/assets/diff.png"], "diff here", "never written over");
    assert_eq!(brain["Notes/body.md"], "---\ntitle: body\n---\nresource: raw/assets/none.png", "a resource after the frontmatter is no asset");
    assert_eq!(brain["Notes/k.md/inside"], "a folder at a recorded page's path");
    assert_eq!(brain["Notes/file"], "a file where a folder goes");
    assert!(!brain.values().any(|text| text.contains("never in the brain")) && !brain.keys().any(|p| p.contains("link") || p.contains("sym")));
    assert!(d.read("escape.md").as_deref() == Some("esc1") && !d.files("brain").contains_key("escape.md"));
    assert!(!brain.keys().any(|p| p.contains(".conflict-") || p.contains("long.md")), "what sync never carries never looks taken");
}

/// Goal: a write that fails partway (a full disk) leaves the brain's page
/// as it was, never part of the newer one that its push would carry.
/// Replay: with room again, the same catch-up takes it.
#[test]
fn a_write_that_fails_leaves_the_page_as_it_was() {
    let d = Dir::new("full");
    // a name as long as a file's may be, less its `.md`
    let long = format!("Notes/{}.md", "n".repeat(252));
    let at10 = Old { sequence: 10, folders: vec![("Notes", "n", true)], pages: vec![("Notes/big.md", "big", 1, "small"), (long.as_str(), "long", 1, "l1")] };
    d.found(&at10, &[], &[]);
    d.put("brain/Notes/.big.md.partial", "someone else's, never synced");
    let big = "b".repeat(8192);
    d.copy("t20", &Old { sequence: 20, folders: vec![("Notes", "n", true)], pages: vec![("Notes/big.md", "big", 2, &big), (long.as_str(), "long", 2, "l2")] }, &[]);
    let args = ["catch-up", OLD, "t20.json", "brain", "t20"];
    assert_eq!(d.run_capped("4", &args).unwrap(), answer(json!({"updated": 1, "changed": ["Notes"], "both": ["Notes/big.md"]})));
    let brain = d.files("brain");
    assert!(!brain.keys().any(|p| p.contains("fragment-partial")), "nothing partial left beside it: {brain:?}");
    assert_eq!((brain["Notes/big.md"].as_str(), brain[&long].as_str()), ("small", "l2"));
    assert_eq!(d.run(&args).unwrap(), answer(json!({"updated": 1, "changed": ["Notes"], "settled": true})));
    assert_eq!(d.read("brain/Notes/big.md"), Some(big));
    assert_eq!(d.read("brain/Notes/.big.md.partial").as_deref(), Some("someone else's, never synced"), "another file is never touched");
}

/// Goal: an import that can't tell versions compares by hand, as before
/// (an export, a stage from before FIN-773, a copy kept without them, a
/// brain made without a record), and one that finds a record it didn't
/// write changes nothing. Replay: `start` again before the push is safe;
/// over a brain that changed since, it stops.
#[test]
fn without_versions_or_a_record_it_compares_by_hand() {
    let d = Dir::new("invalid");
    d.put("old.json", r#"{"name": "Team", "owner": "other", "versions": null}"#);
    d.put("old/Notes/a.md", "a1");
    d.put("junk.json", "not JSON");
    for args in [["copied", OLD, "old.json", "old"], ["copied", OLD, "none.json", "old"]] {
        assert!(d.run(&args).unwrap_err().starts_with("NO VERSIONS"), "{args:?}");
    }
    assert!(d.run(&["copied", OLD, "junk.json", "old"]).unwrap_err().starts_with("STOP"));

    let at10 = Old { sequence: 10, folders: vec![("Notes", "n", true)], pages: vec![("Notes/a.md", "a", 1, "a1")] };
    let started = d.found(&at10, &[], &[]);
    assert_eq!(d.start(&[]), Ok(started), "start again before the push");
    let at20 = Old { sequence: 20, folders: vec![("Notes", "n", true)], pages: vec![("Notes/a.md", "a", 2, "a2")] };
    d.stage("bare", &at20, &[]);
    assert!(d.run(&["catch-up", OLD, "bare.json", "brain", "bare"]).unwrap_err().starts_with("NO VERSIONS"), "a copy kept without `copied`");

    d.copy("t20", &at20, &[]);
    let record = d.read(RECORD).unwrap();
    let mut string_id = d.record();
    string_id["folders"]["Notes"]["id"] = json!("n");
    for bad in [record.replace(OLD, "brain-2"), "null".into(), r#"{"from": "finite.computer"}"#.into(), string_id.to_string()] {
        d.put(RECORD, &bad);
        assert!(d.run(&["catch-up", OLD, "t20.json", "brain", "t20"]).unwrap_err().starts_with("STOP"), "{bad}");
        assert_eq!(d.read("brain/Notes/a.md").as_deref(), Some("a1"), "nothing changes");
    }
    d.put("elsewhere.json", &record);
    d.link(RECORD, "elsewhere.json");
    assert!(d.run(&["catch-up", OLD, "t20.json", "brain", "t20"]).unwrap_err().starts_with("STOP"), "a record through a link");
    d.rm(RECORD);
    assert!(d.run(&["catch-up", OLD, "t20.json", "brain", "t20"]).unwrap_err().starts_with("NO RECORD"));

    d.put(RECORD, &record);
    d.put("brain/Notes/a.md", "a1, edited here");
    assert!(d.start(&[]).unwrap_err().starts_with("STOP"), "start over a brain that changed");
    assert_eq!(d.read(RECORD).unwrap(), record);

    // a folder left out that the copy doesn't have stops it; with nothing
    // out, an asset no note names is no one else's
    let o = Dir::new("stray");
    o.copy("founder", &Old { sequence: 10, folders: vec![("Notes", "n", true), ("Notes/Private", "np", true)], pages: vec![("Notes/a.md", "a", 1, "a1"), ("Notes/Private/p.md", "p", 1, "p1")] }, &[]);
    o.put("founder/Notes/raw/assets/stray.png", "no note names it");
    o.lay();
    assert!(o.start(&["Notes/Privte"]).unwrap_err().starts_with("STOP: Notes/Privte is no folder"), "a folder left out is one the copy has");
    assert!(o.read(RECORD).is_none() && o.read("brain/Notes/Private/p.md").is_some(), "nothing recorded, nothing taken out");
    let whole = o.start(&[]).unwrap();
    assert_eq!((&whole["removed"], &whole["withheld"]), (&json!([]), &json!([])), "with nothing out, it's no one else's: it stays");

    // what it must take out of the push, and can't: it stops, recording nothing
    let e = Dir::new("stuck");
    e.copy("founder", &Old { sequence: 10, folders: vec![("Notes", "n", true), ("Archive", "ar", false)], pages: vec![("Notes/a.md", "a", 1, "a1")] }, &[]);
    e.put("founder/Archive/old.md", "from before the old agent lost it");
    e.lay();
    let archive = e.0.join("brain/Archive");
    let mode = |m: u32| std::fs::set_permissions(&archive, std::os::unix::fs::PermissionsExt::from_mode(m)).unwrap();
    mode(0o555);
    if std::fs::write(archive.join("probe"), "").is_err() {
        assert!(e.start(&[]).unwrap_err().starts_with("STOP"));
        assert!(e.read(RECORD).is_none());
    }
    mode(0o755);
}

/// Goal (FIN-774): a folder left out never reaches the team, with versions
/// or without (an export, or a stage from before FIN-773): `start` takes it
/// out of the founder's push, with the attachments its notes name, and one
/// a kept page names too stays out for a person. Invalid: without versions
/// it once stopped first, and a left-out folder's payroll went to everyone
/// invited. Replay: again, nothing more comes out and nothing is recorded.
#[test]
fn without_versions_a_folder_left_out_stays_out() {
    let d = Dir::new("unversioned");
    for (path, text) in [
        ("Notes/a.md", "---\nresource: raw/assets/shared.png\n---\nkept"),
        ("Notes/both.md", "---\nresource: raw/assets/both.png\n---\nkept"),
        ("Notes/Private/payroll.md", "---\nresource: raw/assets/payroll.pdf\n---\nleft out"),
        ("Notes/Private/both.md", "---\nresource: raw/assets/both.png\n---\nleft out"),
        ("Notes/raw/assets/shared.png", "shared"),
        ("Notes/raw/assets/both.png", "both"),
        ("Notes/raw/assets/payroll.pdf", "payroll"),
    ] {
        d.put(&format!("founder/{path}"), text);
    }
    d.put("founder.json", r#"{"name": "Team", "kind": "organization", "owner": "other", "versions": null}"#);
    assert!(d.run(&["copied", OLD, "founder.json", "founder"]).unwrap_err().starts_with("NO VERSIONS"), "kept without versions");
    d.lay();
    let started = json!({
        "versions": false, "recorded": 0, "shared": [], "not shared": ["Notes/Private"],
        "removed": ["Notes/Private/both.md", "Notes/Private/payroll.md", "Notes/raw/assets/both.png", "Notes/raw/assets/payroll.pdf"],
        "withheld": ["Notes/raw/assets/both.png", "Notes/raw/assets/payroll.pdf"], "refused": [],
    });
    assert_eq!(d.start(&["Notes/Private"]), Ok(started.clone()));
    let pushed = || d.files("brain").into_keys().collect::<Vec<_>>();
    assert_eq!(pushed(), ["Notes/a.md", "Notes/both.md", "Notes/raw/assets/shared.png"], "the push holds what is kept, and no record");
    let again = d.start(&["Notes/Private"]).unwrap();
    assert_eq!((&again["removed"], &again["withheld"]), (&json!([]), &started["withheld"]), "replay: the same withheld, nothing more to take out");
    assert_eq!(pushed(), ["Notes/a.md", "Notes/both.md", "Notes/raw/assets/shared.png"]);
}

/// Goal (FIN-774): an attachment goes up only when no note of a folder the
/// brain doesn't bring in names it, and, while a folder is out, some note
/// does. One withheld is recorded, so no later catch-up brings it in, even
/// beside its unchanged note; its note still comes, and a person lets it in
/// by adding it. Invalid: what re-added a kept-out attachment at the next
/// teammate's import, and published a stale attachment of a folder the
/// founder's agent couldn't read, with no note of it staged.
#[test]
fn a_withheld_attachment_stays_out() {
    let d = Dir::new("withheld");
    let kept = "---\nresource: raw/assets/both.png\n---\nkept";
    let at10 = Old {
        sequence: 10,
        folders: vec![("Notes", "n", true), ("Notes/Private", "np", true), ("Notes/Board", "nb", false)],
        pages: vec![("Notes/both.md", "both", 1, kept), ("Notes/Private/p.md", "p", 1, "---\nresource: raw/assets/both.png\n---\nleft out")],
    };
    d.copy("founder", &at10, &[]);
    d.put("founder/Notes/raw/assets/both.png", "both");
    // a stale attachment of the folder the founder's agent can't read, no note of it staged
    d.put("founder/Notes/raw/assets/payroll.pdf", "payroll");
    let started = d.make(&["Notes/Private"]);
    let withheld = json!(["Notes/raw/assets/both.png", "Notes/raw/assets/payroll.pdf"]);
    assert_eq!((&started["withheld"], &d.record()["withheld"]), (&withheld, &withheld), "withheld, and recorded");
    assert!(d.read("brain/Notes/raw/assets/both.png").is_none() && d.read("brain/Notes/raw/assets/payroll.pdf").is_none());

    // the next teammate: the same note, a new one naming a withheld
    // attachment, and one an unread folder's stale note names too
    let (new, c) = ("---\nresource: raw/assets/payroll.pdf\n---\nnew", "---\nresource: raw/assets/c.png\n---\nc");
    let at20 = Old {
        sequence: 20,
        folders: vec![("Notes", "n", true), ("Notes/Private", "np", false), ("Notes/Board", "nb", false)],
        pages: vec![("Notes/both.md", "both", 1, kept), ("Notes/new.md", "new", 1, new), ("Notes/c.md", "c", 1, c)],
    };
    d.copy("t20", &at20, &[]);
    for asset in ["both.png", "payroll.pdf", "c.png"] {
        d.put(&format!("t20/Notes/raw/assets/{asset}"), asset);
    }
    d.put("t20/Notes/Private/stale.md", "---\nresource: raw/assets/c.png\n---\nfrom before");
    let listed = json!({
        "withheld": ["Notes/raw/assets/both.png", "Notes/raw/assets/c.png", "Notes/raw/assets/payroll.pdf"],
        "extra": ["Notes/Private/stale.md"], "unread": ["Notes/Board", "Notes/Private"],
    });
    let mut first = listed.clone();
    first["added"] = json!(2);
    first["changed"] = json!(["Notes"]);
    assert_eq!(d.catch_up("t20"), answer(first), "the notes come, their attachments don't");
    let brain = d.files("brain");
    assert!(brain.contains_key("Notes/new.md") && brain.contains_key("Notes/c.md") && !brain.keys().any(|p| p.contains("raw/assets")), "{brain:?}");
    assert_eq!(d.record()["withheld"], listed["withheld"], "recorded, for every later catch-up");
    assert_eq!(d.catch_up("t20"), answer(listed), "replay");

    // a person lets one in by adding it: nothing more to keep out of it
    d.put("brain/Notes/raw/assets/both.png", "both");
    assert_eq!(d.catch_up("t20")["withheld"], json!(["Notes/raw/assets/c.png", "Notes/raw/assets/payroll.pdf"]));
    assert_eq!(d.read("brain/Notes/raw/assets/both.png").as_deref(), Some("both"));

    // and with nothing left out, only a folder the founder's agent couldn't read
    let e = Dir::new("withheld-unread");
    e.copy("founder", &Old { sequence: 10, folders: vec![("Notes", "n", true), ("Notes/Private", "np", false)], pages: vec![("Notes/a.md", "a", 1, "a1")] }, &[]);
    e.put("founder/Notes/raw/assets/payroll.pdf", "payroll");
    assert_eq!(e.make(&[])["withheld"], json!(["Notes/raw/assets/payroll.pdf"]), "no note names it, and a folder is out");
    assert!(e.read("brain/Notes/raw/assets/payroll.pdf").is_none());

    // a stale note of a folder the old agent lost, only in the work folder
    // (laid from an older copy), names what a shared note names too
    let g = Dir::new("withheld-stale");
    let x = "---\nresource: raw/assets/x.png\n---\nx";
    g.copy("founder", &Old { sequence: 10, folders: vec![("Notes", "n", true), ("Notes/Old", "no", false)], pages: vec![("Notes/x.md", "x", 1, x)] }, &[]);
    g.put("founder/Notes/raw/assets/x.png", "x");
    g.lay();
    g.put("brain/Notes/Old/n.md", "---\nresource: raw/assets/x.png\n---\nfrom before");
    assert_eq!(g.start(&[]).unwrap()["withheld"], json!(["Notes/raw/assets/x.png"]), "named by a note it doesn't bring in, wherever that note is");

    // a brain made from its stage, as its own is: the stage's note names its
    // old place, the work folder's names its asset, and that goes up
    let f = Dir::new("withheld-own");
    let stage = "---\nresource: /data/x.png\n---\nx";
    f.stage("stage", &Old { sequence: 10, folders: vec![("Notes", "n", true), ("Notes/Private", "np", false)], pages: vec![("Notes/x.md", "x", 1, stage)] }, &[]);
    f.put("brain/Notes/x.md", "---\nresource: raw/assets/x.png\n---\nx");
    f.put("brain/Notes/raw/assets/x.png", "x");
    let made = f.run(&["start", OLD, "stage.json", "brain", "stage"]).unwrap();
    assert_eq!((&made["withheld"], &made["recorded"]), (&json!([]), &json!(1)));
    assert_eq!(f.read("brain/Notes/raw/assets/x.png").as_deref(), Some("x"));
}

/// Goal (FIN-774): an attachment is withheld for good the moment any copy
/// shows a note of a folder the brain doesn't bring in naming it, whether
/// or not the file is there and whether or not that note comes. Method:
/// the founder's left-out note names a file it doesn't hold, by its old
/// place (`/data/…`, as the import leaves one it can't bring); teammate A,
/// who reads that folder, shows another; teammate B, who can't read it,
/// brings shared notes naming both. Invalid: what published both at B's
/// import, as neither had been recorded.
#[test]
fn an_attachment_is_withheld_on_sight() {
    let d = Dir::new("on-sight");
    let private = |asset: &str| format!("---\nresource: raw/assets/{asset}\n---\nprivate");
    // the founder's home never held it, so its note keeps the old place
    let (missing, secret) = ("---\nresource: /data/missing.pdf\n---\nprivate".to_string(), private("secret.pdf"));
    let at10 = Old { sequence: 10, folders: vec![("Notes", "n", true), ("Notes/Private", "np", true)], pages: vec![("Notes/a.md", "a", 1, "a1"), ("Notes/Private/p.md", "p", 1, &missing)] };
    assert_eq!(d.found(&at10, &[], &["Notes/Private"])["withheld"], json!(["Notes/raw/assets/missing.pdf"]), "the founder's, though the file isn't there");

    // A reads the left-out folder: its note there names another attachment
    let at20 = Old { sequence: 20, folders: vec![("Notes", "n", true), ("Notes/Private", "np", true)], pages: vec![("Notes/a.md", "a", 1, "a1"), ("Notes/Private/q.md", "q", 1, &secret)] };
    d.copy("a20", &at20, &[]);
    d.put("a20/Notes/raw/assets/secret.pdf", "secret");
    let a = d.catch_up("a20");
    assert_eq!((&a["withheld"], &a["unshared"], &a["extra"]), (&json!(["Notes/raw/assets/secret.pdf"]), &json!(["Notes/Private"]), &json!([])));
    assert_eq!(d.record()["withheld"], json!(["Notes/raw/assets/missing.pdf", "Notes/raw/assets/secret.pdf"]), "A's, though its note never comes");

    // B can't read it: shared notes naming both, both files in B's copy
    let (b, m) = ("---\nresource: raw/assets/secret.pdf\n---\nb", "---\nresource: raw/assets/missing.pdf\n---\nm");
    let at30 = Old { sequence: 30, folders: vec![("Notes", "n", true), ("Notes/Private", "np", false)], pages: vec![("Notes/a.md", "a", 1, "a1"), ("Notes/b.md", "b", 1, b), ("Notes/m.md", "m", 1, m)] };
    d.copy("b30", &at30, &[]);
    d.put("b30/Notes/raw/assets/secret.pdf", "secret");
    d.put("b30/Notes/raw/assets/missing.pdf", "missing");
    let caught = d.catch_up("b30");
    assert_eq!((&caught["added"], &caught["withheld"]), (&json!(2), &json!(["Notes/raw/assets/missing.pdf", "Notes/raw/assets/secret.pdf"])));
    let brain = d.files("brain");
    assert!(brain.contains_key("Notes/b.md") && brain.contains_key("Notes/m.md") && !brain.keys().any(|p| p.contains(".pdf")), "{brain:?}");
}

/// Goal (FIN-902): when `survey.json` or `stage.json` carries
/// `restricted_folders` for the old organization Brain, `start` leaves those
/// folders (and their assets) out by default unless `--include-restricted`
/// explicitly opts in, `copied` persists those facts into `<id>.json` so a
/// later manual setup without `survey.json` still honors them, and a missing
/// `--restricted-file` fails closed.
#[test]
fn restricted_folders_default_out_and_survive_copied() {
    let d = Dir::new("restricted-default-out");
    let secret_note = "---\nresource: raw/assets/board.pdf\n---\nboard minutes";
    let at10 = Old {
        sequence: 10,
        folders: vec![("General", "g", true), ("Leadership", "l", true), ("Notes", "n", true)],
        pages: vec![("General/a.md", "a", 1, "a1"), ("Leadership/m.md", "m", 1, secret_note), ("Notes/n.md", "n", 1, "n1")],
    };
    let survey = json!({
        "restricted_folders": [{
            "brain": OLD,
            "members": 8,
            "folders": [{
                "path": "Leadership",
                "access": "restricted",
                "readers": ["alice@org.test", "bob@org.test"]
            }]
        }]
    });
    d.put("survey.json", &survey.to_string());
    d.stage("founder", &at10, &[]);
    d.put("founder/Leadership/raw/assets/board.pdf", "board-pdf");
    // `copied --restricted-file` persists restricted_folders into founder.json
    d.run(&["copied", "--restricted-file", "survey.json", OLD, "founder.json", "founder"]).unwrap();
    let founder_json: Value = serde_json::from_str(&d.read("founder.json").unwrap()).unwrap();
    assert_eq!(founder_json["restricted_folders"][0]["folders"][0]["path"], "Leadership");

    // 1. Default `start` (without `--restricted-file`, reading founder.json) leaves Leadership out
    d.lay();
    let started = d.run(&["start", OLD, "founder.json", "brain", "founder"]).unwrap();
    assert_eq!(started["shared"], json!(["General", "Notes"]));
    assert_eq!(started["not shared"], json!(["Leadership"]));
    assert_eq!(started["restricted_left_out"], json!(["Leadership"]));
    assert_eq!(started["withheld"], json!(["Leadership/raw/assets/board.pdf"]));
    assert!(!d.files("brain").keys().any(|p| p.starts_with("Leadership/")), "restricted folder removed from push");

    // Teammate catch-up never brings the restricted folder back in
    let at20 = Old {
        sequence: 20,
        folders: vec![("General", "g", true), ("Leadership", "l", true), ("Notes", "n", true)],
        pages: vec![("General/a.md", "a", 2, "a2"), ("Leadership/m.md", "m", 2, "m2"), ("Notes/n.md", "n", 1, "n1")],
    };
    d.copy("t20", &at20, &[]);
    let caught = d.catch_up("t20");
    assert_eq!(caught["updated"], 1);
    assert_eq!(caught["unshared"], json!(["Leadership"]));
    assert!(!d.files("brain").keys().any(|p| p.starts_with("Leadership/")));

    // 2. Explicit `--include-restricted` allows creating a separate private brain for that folder
    let p = Dir::new("restricted-opt-in");
    p.put("stage.json", &json!({"stage": "old.p1.1", "manifest": survey}).to_string());
    p.copy("founder", &at10, &[]);
    p.put("founder/Leadership/raw/assets/board.pdf", "board-pdf");
    p.lay();
    let private_started = p
        .run(&[
            "start",
            "--restricted-file",
            "stage.json",
            "--include-restricted",
            "Leadership",
            OLD,
            "founder.json",
            "brain",
            "founder",
            "General",
            "Notes",
        ])
        .unwrap();
    assert_eq!(private_started["shared"], json!(["Leadership"]));
    assert!(private_started.get("restricted_left_out").is_none(), "opted-in folder not in restricted_left_out: {private_started}");
    assert_eq!(p.read("brain/Leadership/m.md").as_deref(), Some(secret_note));
    assert!(p.read("brain/General/a.md").is_none());

    // 3. Missing --restricted-file fails closed
    let err = p.run(&["start", "--restricted-file", "does-not-exist.json", OLD, "founder.json", "brain", "founder"]).unwrap_err();
    assert!(err.starts_with("STOP:"), "{err}");
}

/// Goal (FIN-902, review regressions):
/// 1. Delayed setup from a versionless reference copy (or one with no original
///    `<id>.json`) still persists `restricted_folders` during `copied` (exit 1
///    `NO VERSIONS`), so a later `start` without `survey.json` still removes
///    restricted folders and their assets; a failed restrictions read exits 2
///    (`STOP:`) and is never swallowed as "no versions" by the profile command.
/// 2. `catch-up` honors incoming `restricted_folders` when a folder becomes
///    restricted between two teammates' moves, skipping private page updates
///    and withholding attachments unless explicitly opted in with
///    `--include-restricted`.
#[test]
fn restricted_folders_survive_versionless_copy_and_block_newly_restricted_catch_up() {
    let survey = json!({
        "restricted_folders": [{
            "brain": OLD,
            "members": 8,
            "folders": [{
                "path": "Leadership",
                "access": "restricted",
                "readers": ["alice@org.test", "bob@org.test"]
            }]
        }]
    });

    // 1a. Versionless `<id>.json` (`versions: null`): `copied --restricted-file`
    // persists `restricted_folders` before exiting 1 (`NO VERSIONS`), so a
    // delayed `start` without `--restricted-file` still removes Leadership.
    let v = Dir::new("restricted-versionless");
    v.put("survey.json", &survey.to_string());
    v.put("founder/General/a.md", "team-wide");
    v.put("founder/Leadership/m.md", "---\nresource: raw/assets/board.pdf\n---\nprivate");
    v.put("founder/Leadership/raw/assets/board.pdf", "board-pdf");
    v.put("founder.json", r#"{"name": "Team", "kind": "organization", "owner": "other", "versions": null}"#);
    let helper = std::fs::canonicalize(HELPER).expect("the helper");
    let copied_out = Command::new("python3")
        .args(["-I", helper.to_str().unwrap(), "copied", "--restricted-file", "survey.json", OLD, "founder.json", "founder"])
        .current_dir(&v.0)
        .output()
        .unwrap();
    assert_eq!(copied_out.status.code(), Some(1), "versionless copied exits 1 (NO VERSIONS)");
    assert!(String::from_utf8_lossy(&copied_out.stderr).starts_with("NO VERSIONS:"));
    let saved: Value = serde_json::from_str(&v.read("founder.json").unwrap()).unwrap();
    assert_eq!(saved["restricted_folders"][0]["folders"][0]["path"], "Leadership");

    // Delayed setup after `survey.json` is gone still leaves Leadership out.
    v.rm("survey.json");
    v.lay();
    let started = v.run(&["start", OLD, "founder.json", "brain", "founder"]).unwrap();
    assert_eq!(started["versions"], json!(false));
    assert_eq!(started["restricted_left_out"], json!(["Leadership"]));
    assert_eq!(started["removed"], json!(["Leadership/m.md", "Leadership/raw/assets/board.pdf"]));
    assert_eq!(v.files("brain").into_keys().collect::<Vec<_>>(), vec!["General/a.md"]);

    // 1b. Absent `<id>.json` + `survey.json`: `copied` creates `<id>.json` with
    // `restricted_folders` and exits 1 (`NO VERSIONS`), and delayed `start` honors it.
    let a = Dir::new("restricted-absent-json");
    a.put("survey.json", &survey.to_string());
    a.put("founder/General/a.md", "team-wide");
    a.put("founder/Leadership/m.md", "private");
    let absent_out = Command::new("python3")
        .args(["-I", helper.to_str().unwrap(), "copied", "--restricted-file", "survey.json", OLD, "founder.json", "founder"])
        .current_dir(&a.0)
        .output()
        .unwrap();
    assert_eq!(absent_out.status.code(), Some(1));
    a.rm("survey.json");
    a.lay();
    let started_a = a.run(&["start", OLD, "founder.json", "brain", "founder"]).unwrap();
    assert_eq!(started_a["restricted_left_out"], json!(["Leadership"]));
    assert_eq!(a.files("brain").into_keys().collect::<Vec<_>>(), vec!["General/a.md"]);

    // 1c. Failed restrictions read (missing or corrupt `survey.json`) exits 2
    // (`STOP:`), and the profile's exit-code check does NOT treat it as "no versions".
    let bad = Dir::new("restricted-bad-read");
    bad.put("founder/General/a.md", "team-wide");
    bad.put("founder.json", r#"{"name": "Team", "versions": null}"#);
    bad.put("corrupt.json", "{not valid json");
    for rf in ["missing.json", "corrupt.json"] {
        let out = Command::new("python3")
            .args(["-I", helper.to_str().unwrap(), "copied", "--restricted-file", rf, OLD, "founder.json", "founder"])
            .current_dir(&bad.0)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{rf} must exit 2 (STOP)");
        assert!(String::from_utf8_lossy(&out.stderr).starts_with("STOP:"), "{rf}");
        // Mirror the exact shell guard in finite-computer.md: exit 2 fails the command.
        let shell_out = Command::new("bash")
            .args([
                "-c",
                r#"python3 -I "$1" copied --restricted-file "$2" "$3" founder.json founder; rc=$?; [ "$rc" -eq 0 ] || { [ "$rc" -eq 1 ] && echo "no versions: this copy is compared by hand"; }"#,
                "bash",
                helper.to_str().unwrap(),
                rf,
                OLD,
            ])
            .current_dir(&bad.0)
            .output()
            .unwrap();
        assert!(!shell_out.status.success(), "{rf}: shell command must fail closed");
        assert!(!String::from_utf8_lossy(&shell_out.stdout).contains("no versions"), "{rf}: must not swallow STOP as no versions");
    }

    // 2. Folder becomes restricted between Teammate A's `start` (when Leadership
    // was team-wide) and Teammate B's `catch-up` (when Leadership is restricted).
    let c = Dir::new("restricted-mid-catchup");
    let at10 = Old {
        sequence: 10,
        folders: vec![("General", "g", true), ("Leadership", "l", true)],
        pages: vec![("General/a.md", "a", 1, "a1"), ("Leadership/m.md", "m", 1, "old team-wide")],
    };
    c.found(&at10, &[], &[]);
    assert_eq!(c.read("brain/Leadership/m.md").as_deref(), Some("old team-wide"));

    let private_rev = "---\nresource: raw/assets/board.pdf\n---\nprivate board revision";
    let at20 = Old {
        sequence: 20,
        folders: vec![("General", "g", true), ("Leadership", "l", true)],
        pages: vec![
            ("General/a.md", "a", 2, "a2"),
            ("Leadership/m.md", "m", 2, private_rev),
        ],
    };
    c.put("survey2.json", &survey.to_string());
    c.stage("t20", &at20, &[]);
    c.put("t20/Leadership/raw/assets/board.pdf", "board-pdf");
    c.run(&["copied", "--restricted-file", "survey2.json", OLD, "t20.json", "t20"]).unwrap();

    // Default `catch-up` updates General/a.md, skips Leadership/m.md, withholds board.pdf.
    let caught = c.catch_up("t20");
    assert_eq!(caught["updated"], json!(1), "only General/a.md updates: {caught}");
    assert_eq!(caught["unshared"], json!(["Leadership"]));
    assert_eq!(caught["restricted_left_out"], json!(["Leadership"]));
    assert_eq!(caught["withheld"], json!(["Leadership/raw/assets/board.pdf"]));
    assert_eq!(caught["settled"], json!(false));
    assert_eq!(c.read("brain/General/a.md").as_deref(), Some("a2"));
    assert_eq!(c.read("brain/Leadership/m.md").as_deref(), Some("old team-wide"), "private revision must not reach team brain");
    assert!(c.read("brain/Leadership/raw/assets/board.pdf").is_none(), "restricted attachment must stay out");

    // Explicit `--include-restricted Leadership` authorizes catch-up into a matching destination brain.
    let authorized = c.run(&["catch-up", "--include-restricted", "Leadership", OLD, "t20.json", "brain", "t20"]).unwrap();
    assert_eq!(authorized["updated"], json!(1), "authorized catch-up updates Leadership/m.md: {authorized}");
    assert!(authorized.get("restricted_left_out").is_none());
    assert_eq!(c.read("brain/Leadership/m.md").as_deref(), Some(private_rev));
}

/// Goal (Paul, 2026-12-28: "newer file wins, the clashing older copy kept
/// beside it"): a page changed on both sides loses nothing. The team's
/// Brain keeps its page, the one people work in now (no edit time is kept
/// for it here), and the copy's goes beside it, named for the agent it
/// came with and when it was staged. Replay: nothing more is put beside.
/// Invalid: another file at that name stays, and the page is listed.
#[test]
fn a_page_changed_on_both_sides_keeps_both() {
    let d = Dir::new("beside");
    let at10 = Old { sequence: 10, folders: vec![("Notes", "n", true)], pages: vec![("Notes/a.md", "a", 1, "a1"), ("Notes/b.md", "b", 1, "b1")] };
    d.found(&at10, &[], &[]);
    d.put("brain/Notes/a.md", "a1, edited by the team");
    d.put("brain/Notes/b.md", "b1, edited by the team");
    let at20 = Old { sequence: 20, folders: vec![("Notes", "n", true)], pages: vec![("Notes/a.md", "a", 2, "a2"), ("Notes/b.md", "b", 2, "b2")] };
    d.copy("t20", &at20, &[]);
    // the name an agent goes by may hold a slash: never a folder of its own
    let side = "Notes/a (from Kite Ops, 2026-03-03).md";
    d.put("brain/Notes/b (from Kite Ops, 2026-03-03).md", "someone else's");
    let args = ["catch-up", "--from", "Kite/ Ops", OLD, "t20.json", "brain", "t20"];
    let first = d.run(&args).unwrap();
    assert_eq!(first, answer(json!({"beside": [side], "changed": ["Notes"], "both": ["Notes/b.md"]})), "{first}");
    let brain = d.files("brain");
    assert_eq!((brain["Notes/a.md"].as_str(), brain[side].as_str()), ("a1, edited by the team", "a2"));
    assert_eq!(brain["Notes/b (from Kite Ops, 2026-03-03).md"], "someone else's", "never written over");
    assert_eq!(d.record()["pages"]["Notes/a.md"], json!({"id": [null, "a"], "revision": 2, "written": null}), "its revision taken, as no text here");
    assert_eq!(d.run(&args).unwrap(), answer(json!({"both": ["Notes/b.md"]})), "replay: nothing more beside it");
    assert_eq!(d.files("brain"), brain, "replay: nothing moves");
    // a later teammate's newer revision, the team's page as it was: beside
    // it too, never over it; and without --from, named for no one in particular
    let at30 = Old { sequence: 30, folders: vec![("Notes", "n", true)], pages: vec![("Notes/a.md", "a", 3, "a3"), ("Notes/b.md", "b", 2, "b2")] };
    d.copy("t30", &at30, &[]);
    d.rm("brain/Notes/b (from Kite Ops, 2026-03-03).md");
    let third = d.catch_up("t30");
    assert_eq!(third["beside"], json!(["Notes/a (from an old copy, 2026-03-03).md", "Notes/b (from an old copy, 2026-03-03).md"]), "{third}");
    assert_eq!(third["updated"], json!(0), "{third}");
    assert_eq!(d.read("brain/Notes/a.md").as_deref(), Some("a1, edited by the team"), "the team's page, never written over");
    assert_eq!(d.read("brain/Notes/a (from an old copy, 2026-03-03).md").as_deref(), Some("a3"));
}

/// Goal: the box path carries no restriction facts (Paul, 2026-12-28: no
/// brains.json), so a folder narrowed on the old service after the team's
/// Brain came over isn't known here: a later copy's newer pages in it come
/// in. The catch-up names each folder it changed, for the person, and on
/// their word `leave-out` takes one back out, files and record, so no later
/// catch-up brings it in again. Invalid: a folder that isn't the brain's, or
/// a brain with no record, changes nothing.
#[test]
fn a_folder_can_be_taken_back_out() {
    let d = Dir::new("leave-out");
    let at10 = Old {
        sequence: 10,
        folders: vec![("General", "g", true), ("Leadership", "l", true)],
        pages: vec![("General/a.md", "a", 1, "a1"), ("Leadership/m.md", "m", 1, "team-wide then")],
    };
    d.found(&at10, &[], &[]);
    let at20 = Old {
        sequence: 20,
        folders: vec![("General", "g", true), ("Leadership", "l", true)],
        pages: vec![("General/a.md", "a", 2, "a2"), ("Leadership/m.md", "m", 2, "only some may read this now")],
    };
    d.copy("t20", &at20, &[]);
    let caught = d.catch_up("t20");
    assert_eq!(caught, answer(json!({"updated": 2, "changed": ["General", "Leadership"], "settled": true})), "{caught}");

    assert!(d.run(&["leave-out", OLD, "brain", "Nope/../x"]).unwrap_err().starts_with("STOP:"));
    let none = Dir::new("leave-out-no-record");
    none.put("brain/Leadership/m.md", "m");
    assert!(none.run(&["leave-out", OLD, "brain", "Leadership"]).unwrap_err().starts_with("NO RECORD:"));
    assert_eq!(none.read("brain/Leadership/m.md").as_deref(), Some("m"), "nothing taken out by hand's work");

    let out = d.run(&["leave-out", OLD, "brain", "Leadership"]).unwrap();
    assert_eq!(out, json!({"left_out": ["Leadership"], "removed": ["Leadership/m.md"], "withheld": []}));
    assert!(d.read("brain/Leadership/m.md").is_none());
    assert_eq!(d.read("brain/General/a.md").as_deref(), Some("a2"), "the rest stays");
    let record = d.record();
    assert!(record["folders"].get("Leadership").is_none() && record["pages"].get("Leadership/m.md").is_none(), "{record}");
    let again = d.catch_up("t20");
    assert_eq!(again, answer(json!({"unshared": ["Leadership"]})), "never brought in again: {again}");
    assert!(d.read("brain/Leadership/m.md").is_none());

    // A folder inside a wiki: what its notes name sits in the wiki's
    // `raw/assets/`, and goes with it, withheld, so no catch-up brings it
    // back. A part of a folder the old brain never had as one is refused:
    // a catch-up decides by the old brain's folders alone.
    let n = Dir::new("leave-out-nested");
    let note = "---\nresource: raw/assets/payroll.pdf\n---\np1";
    let at10 = Old {
        sequence: 10,
        folders: vec![("Notes", "n", true), ("Notes/Private", "np", true)],
        pages: vec![("Notes/a.md", "a", 1, "a1"), ("Notes/Sub/s.md", "s", 1, "s1"), ("Notes/Private/p.md", "p", 1, note)],
    };
    n.copy("founder", &at10, &[]);
    n.put("founder/Notes/raw/assets/payroll.pdf", "payroll");
    n.make(&[]);
    let refused = n.run(&["leave-out", OLD, "brain", "Notes/Sub"]).unwrap_err();
    assert!(refused.starts_with("STOP:") && refused.contains("Notes, Notes/Private"), "{refused}");
    assert_eq!(n.read("brain/Notes/Sub/s.md").as_deref(), Some("s1"), "refused: nothing taken out");
    let out = n.run(&["leave-out", OLD, "brain", "Notes/Private"]).unwrap();
    assert_eq!(out, json!({"left_out": ["Notes/Private"], "removed": ["Notes/Private/p.md", "Notes/raw/assets/payroll.pdf"], "withheld": ["Notes/raw/assets/payroll.pdf"]}));
    let at20 = Old {
        sequence: 20,
        folders: vec![("Notes", "n", true), ("Notes/Private", "np", true)],
        pages: vec![("Notes/a.md", "a", 1, "a1"), ("Notes/Sub/s.md", "s", 1, "s1"), ("Notes/Private/p.md", "p", 2, note)],
    };
    n.copy("t20", &at20, &[]);
    n.put("t20/Notes/raw/assets/payroll.pdf", "payroll, newer");
    let again = n.catch_up("t20");
    assert_eq!(again["unshared"], json!(["Notes/Private"]), "{again}");
    assert_eq!(again["changed"], json!([]), "{again}");
    assert!(n.read("brain/Notes/Private/p.md").is_none() && n.read("brain/Notes/raw/assets/payroll.pdf").is_none(), "never back");
}

/// Goal: a brain made with a folder left out never gets it back by a
/// catch-up. With versions, `start` leaves out only a folder the old brain
/// had: a catch-up decides by those alone, so a part of one left out would
/// come back by it. Invalid: such a part stops it, before anything is taken
/// out of the push or recorded.
#[test]
fn a_folder_left_out_at_the_start_stays_out() {
    let d = Dir::new("left-out-start");
    let at10 = Old { sequence: 10, folders: vec![("Notes", "n", true)], pages: vec![("Notes/a.md", "a", 1, "a1"), ("Notes/Sub/p.md", "p", 1, "p1")] };
    d.copy("founder", &at10, &[]);
    d.lay();
    let refused = d.start(&["Notes/Sub"]).unwrap_err();
    assert!(refused.starts_with("STOP:") && refused.contains("those are: Notes"), "{refused}");
    assert!(d.read(RECORD).is_none(), "nothing recorded");
    assert_eq!(d.read("brain/Notes/Sub/p.md").as_deref(), Some("p1"), "nothing taken out of the push");
    // the folder the old brain had, left out: no catch-up brings any of it in
    let at10b = Old { sequence: 10, folders: vec![("Notes", "n", true), ("Notes/Sub", "ns", true)], pages: vec![("Notes/a.md", "a", 1, "a1"), ("Notes/Sub/p.md", "p", 1, "p1")] };
    let e = Dir::new("left-out-start-folder");
    e.found(&at10b, &[], &["Notes/Sub"]);
    assert!(e.read("brain/Notes/Sub/p.md").is_none());
    e.copy("t10", &at10b, &[]);
    let caught = e.catch_up("t10");
    assert_eq!(caught, answer(json!({"unshared": ["Notes/Sub"]})), "{caught}");
    assert!(e.read("brain/Notes/Sub/p.md").is_none(), "never back");
}

/// Goal: `changed` names the folder of every file a catch-up writes: a
/// note's own, and its wiki's when the note brings an attachment there.
#[test]
fn changed_names_every_folder_written() {
    let d = Dir::new("changed");
    let at10 = Old { sequence: 10, folders: vec![("Notes", "n", true), ("Notes/Sub", "ns", true)], pages: vec![("Notes/Sub/s.md", "s", 1, "s1")] };
    d.found(&at10, &[], &[]);
    let note = "---\nresource: raw/assets/t.png\n---\nt1";
    let at20 = Old { sequence: 20, folders: vec![("Notes", "n", true), ("Notes/Sub", "ns", true)], pages: vec![("Notes/Sub/s.md", "s", 1, "s1"), ("Notes/Sub/t.md", "t", 1, note)] };
    d.copy("t20", &at20, &[]);
    d.put("t20/Notes/raw/assets/t.png", "t-png");
    let caught = d.catch_up("t20");
    assert_eq!(caught, answer(json!({"added": 1, "assets": 1, "changed": ["Notes", "Notes/Sub"], "settled": true})), "{caught}");
}
