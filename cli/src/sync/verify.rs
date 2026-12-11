//! The full-content audit: the folder against the repo, every file fetched.

use super::journal::load_state;
use super::listing::list_main;
use super::pass::full_name;
use super::scan::{scan_local, Reader, Scan};
use super::{Report, SyncError};
use crate::api::Client;
use crate::codestorage::{CodeStorage, Wants};
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PageState {
    Different,
    Saved,
    Indexed,
}

impl PageState {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Different => "local contents differ from main. Review before publishing",
            Self::Saved => "saved on main, search not confirmed for this version. Check index_status for pending or skipped pages",
            Self::Indexed => "main and the search source match. Search for the changed fact to confirm it was included",
        }
    }

    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Indexed => 0,
            Self::Different => 3,
            Self::Saved => 6,
        }
    }
}

/// A page's bytes on main and the actual search source, independent of
/// the checkout journal and of unrelated pages still being indexed.
pub fn verify_page(client: &Client, name: &str, path: &str, file: &Path) -> anyhow::Result<PageState> {
    use crate::api::encode_q;
    use anyhow::Context;
    let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    // Read main last. If another writer overtakes the index lookup, the
    // previous revision in search alone can never confirm the new main.
    let indexed = indexed_page(client, name, path, &bytes)?;
    let main = client.get(&format!("/api/f/{name}/file?path={}", encode_q(path)))?;
    if !main.ok() {
        return Err(main.refusal().into());
    }
    Ok(if main.body != bytes { PageState::Different } else if indexed { PageState::Indexed } else { PageState::Saved })
}

fn indexed_page(client: &Client, name: &str, path: &str, bytes: &[u8]) -> anyhow::Result<bool> {
    use crate::api::encode_q;
    #[derive(serde::Deserialize)]
    struct Page {
        sources: Vec<Source>,
        next: Option<String>,
    }
    #[derive(serde::Deserialize)]
    struct Source {
        source: String,
        revision: String,
        chunks: usize,
    }

    // The Brain template keys a revision by format and sha256 of the
    // original bytes. A new format needs explicit verification too.
    let revision = format!("brain-index-2:{}", fragment_core::blob::sha256_hex(bytes));
    // Sources are ordered. Seek to the prefix just before this path,
    // following the cursor only while another page can still contain it.
    let mut after = path.to_owned();
    after.pop();
    loop {
        let page: Page = client.call_as(client.get(&format!("/api/f/{name}/search/sources?after={}", encode_q(&after)))?)?;
        for row in page.sources {
            if row.source.as_str() >= path {
                return Ok(row.source == path && row.revision == revision && row.chunks > 0);
            }
        }
        let Some(next) = page.next else { return Ok(false) };
        anyhow::ensure!(next > after, "search returned a stalled cursor");
        if next.as_str() >= path {
            return Ok(false);
        }
        after = next;
    }
}

#[derive(Default, serde::Serialize)]
pub struct Checkouts {
    pub changed: Vec<PathBuf>,
    pub skipped: Vec<String>,
}

fn changed(dir: &Path) -> anyhow::Result<bool> {
    use super::{journal, refuse, scan};
    refuse::refuse_place(dir, dirs::home_dir().as_deref())?;
    let bytes = std::fs::read(journal::state_path(dir))?;
    let state = journal::decode(&bytes)?;
    let local = scan::scan_checkout(dir, state, Some(bytes), Reader::Recovery)?;
    Ok(!local.matches_journal())
}

/// One explicit recovery pass over a chosen workspace, including checkouts
/// from before this CLI. Journal drift is a lead, never proof about main.
pub fn changed_checkouts(root: &Path) -> Checkouts {
    let mut result = Checkouts::default();
    let mut walk = ignore::WalkBuilder::new(root);
    walk.standard_filters(false).follow_links(false);
    walk.filter_entry(|entry| entry.depth() == 0 || entry.file_name() != ".git");
    for entry in walk.build() {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                result.skipped.push(e.to_string());
                continue;
            }
        };
        if entry.file_name() != "state.json" || !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let Some(dir) = entry.path().ancestors().nth(2) else { continue };
        if entry.path() != super::journal::state_path(dir) {
            continue;
        }
        match changed(dir) {
            Ok(true) => result.changed.push(dir.to_path_buf()),
            Ok(false) => {}
            Err(e) => result.skipped.push(format!("{dir:?}: {e}")),
        }
    }
    result.changed.sort();
    result
}

/// Full-content audit: local truth vs the repo listing + fetched bytes
/// (no shortcuts — every remote file is fetched and hashed).
pub fn verify(client: &Client, name: &str, dir: &Path) -> Result<Report, SyncError> {
    let name = &full_name(client, name)?;
    let state = load_state(dir, name).map_err(|e| SyncError::Io(e.to_string()))?;
    let Scan { files: local, stats, refused, .. } = scan_local(dir, Some(&state), Reader::Audit).map_err(|e| SyncError::Io(e.to_string()))?;
    let storage = CodeStorage::connect(client, name, Wants::Read)?;
    let mut drift = Report { scan: stats, mode: "verify".into(), ..Default::default() };
    let listing = list_main(&storage)?;
    drift.refused = refused.iter().chain(&listing.refused).map(|not| not.to_string()).collect();
    for p in listing.files.keys() {
        match local.get(p) {
            None => drift.conflicts.push(format!("{p}: in the repo, missing locally")),
            Some(lf) => {
                let bytes = storage.read_file(p.as_str(), listing.rev())?;
                if crate::blobs::content_sha(&bytes) != lf.sha256 {
                    drift.conflicts.push(format!("{p}: content differs from the repo"));
                }
            }
        }
    }
    for p in local.keys() {
        if !listing.files.contains_key(p) {
            drift.conflicts.push(format!("{p}: not in the repo"));
        }
    }
    Ok(drift)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::tests::{client_for, opts, tmpdir};
    use crate::sync::{sync_once, Mode};
    use std::fs;

    #[test]
    fn recovery_finds_an_old_checkout_before_and_after_syncing_another() {
        let host = crate::mockcs::start();
        let root = tmpdir("recover");
        let first = root.join("old brain");
        let other = root.join("nested/other");
        let c = client_for(&host);
        let sync = |name, dir: &Path| {
            fs::create_dir_all(dir).unwrap();
            let report = sync_once(&c, name, dir, &opts(Mode::Mirror)).unwrap();
            assert_eq!(report.exit_code(), 0);
        };
        host.seed_repo("old--k3x9", &[("wiki/page.md", b"15%")]);
        host.seed_repo("other--k3x9", &[("other.md", b"other")]);
        sync("old--k3x9", &first);
        assert!(changed_checkouts(&root).changed.is_empty());
        let modified = first.join("wiki/page.md").metadata().unwrap().modified().unwrap();
        fs::write(first.join("wiki/page.md"), "22%").unwrap();
        fs::File::open(first.join("wiki/page.md")).unwrap().set_modified(modified).unwrap();
        let broken = root.join("broken/.fragment");
        fs::create_dir_all(&broken).unwrap();
        fs::write(broken.join("state.json"), "{").unwrap();
        let report = changed_checkouts(&root);
        assert_eq!(report.changed, std::slice::from_ref(&first));
        assert_eq!(report.skipped.len(), 1);
        assert!(report.skipped[0].contains("broken"));
        fs::remove_dir_all(&broken).unwrap();
        sync("other--k3x9", &other);
        assert_eq!(changed_checkouts(&root).changed, std::slice::from_ref(&first));
        assert_eq!(verify(&c, "old--k3x9", &first).unwrap().exit_code(), 3, "recovery never publishes");
        fs::write(first.join("wiki/page.md"), "22% approved").unwrap();
        sync("old--k3x9", &first);
        assert!(changed_checkouts(&root).changed.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn proof_needs_the_same_page_on_main_and_in_search() {
        use fragment_fakes::http::{Request, Response, Server};
        use serde_json::json;
        use std::sync::Arc;
        let dir = tmpdir("proof");
        let file = dir.join("page.md");
        fs::write(&file, "22%").unwrap();
        let check = |main: &'static str, indexed: &'static str, chunks: usize| {
            let host = Server::start(0, Arc::new(move |r: &Request| {
                assert_eq!(r.method, "GET");
                if r.path.ends_with("/file") {
                    assert_eq!(r.query["path"], "wiki/a b.md");
                    return Response::bytes(200, "text/plain", main.as_bytes().to_vec());
                }
                assert!(r.path.ends_with("/search/sources"));
                let revision = format!("brain-index-2:{}", fragment_core::blob::sha256_hex(indexed.as_bytes()));
                if r.query["after"] == "wiki/a b.m" {
                    return Response::json(200, &json!({"sources": [], "next": "wiki/a b.ma"}));
                }
                assert_eq!(r.query["after"], "wiki/a b.ma");
                Response::json(200, &json!({"sources": [
                    {"source": "wiki/a b.md", "revision": revision, "chunks": chunks},
                    {"source": "wiki/other.md", "revision": revision, "chunks": 1}
                ], "next": null}))
            })).unwrap();
            let c = Client::new(&host.url, crate::auth::fixed(7));
            verify_page(&c, "book--k3x9", "wiki/a b.md", &file).unwrap()
        };
        assert_eq!(check("15%", "22%", 1), PageState::Different);
        assert_eq!(check("22%", "15%", 1), PageState::Saved);
        assert_eq!(check("22%", "22%", 0), PageState::Saved);
        assert_eq!(check("22%", "22%", 1), PageState::Indexed);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn verify_catches_drift() {
        let mock = crate::mockcs::start();
        mock.seed_repo("t--k3x9", &[("a.txt", b"same"), ("b.txt", b"will-drift")]);
        let c = client_for(&mock);
        let dir = tmpdir("verify");
        sync_once(&c, "t--k3x9", &dir, &opts(Mode::Pull)).unwrap();
        let clean = verify(&c, "t--k3x9", &dir).unwrap();
        assert!(clean.conflicts.is_empty(), "{:?}", clean.conflicts);
        assert_eq!(clean.exit_code(), 0, "a folder in sync exits 0");
        // same size, different content — the exact lie the audit exists for
        fs::write(dir.join("b.txt"), b"went-drft").unwrap();
        let report = verify(&c, "t--k3x9", &dir).unwrap();
        assert!(report.conflicts.iter().any(|c| c.starts_with("b.txt")), "{:?}", report.conflicts);
        assert!(report.conflicts.iter().all(|c| !c.starts_with("a.txt")));
        assert_eq!(report.exit_code(), 3, "drift exits as a conflict does");
        // the audit reads a folder sync refuses (Codex on #1445): a browser
        // profile made in it is drift to report, not a reason to stop
        fs::create_dir_all(dir.join("chrome/Default")).unwrap();
        fs::write(dir.join("chrome/Default/Cookies"), b"x").unwrap();
        let report = verify(&c, "t--k3x9", &dir).unwrap();
        assert!(report.conflicts.iter().any(|c| c == "chrome/Default/Cookies: not in the repo"), "{:?}", report.conflicts);
        fs::remove_dir_all(&dir).ok();
    }
}
