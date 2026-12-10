//! The tools blessed skills declare (fragment_core::tools::declared): each
//! skill's `tools.json` is a list every declaration of which may be
//! offered, a name in one skill alone, and the release's index at the
//! skills template's root is exactly their join (build.rs), within what
//! the platform's agent reads of it.

use std::fs;
use std::path::Path;

use fragment_core::tools::declared::{self, Declared, Index, INDEX, INDEX_MAX_BYTES};
use sha2::{Digest, Sha256};

/// Each skill's `tools.json` under `dir`, by its path from the template's
/// root (`skills/<category>/<skill>/tools.json`), in path order.
fn declared_files(root: &Path) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut stack = vec![root.join("skills")];
    while let Some(dir) = stack.pop() {
        for e in fs::read_dir(&dir).unwrap().flatten() {
            let path = e.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.file_name().is_some_and(|n| n == declared::DECLARED) {
                let rel = path.strip_prefix(root).unwrap().to_string_lossy().to_string();
                out.push((rel, fs::read_to_string(&path).unwrap()));
            }
        }
    }
    out.sort();
    out
}

/// Goal: a blessed skill declares only what may be offered, and the
/// release serves those declarations, every one, in one index.
#[test]
fn the_release_indexes_each_skills_declared_tools_and_each_may_be_offered() {
    let root = Path::new("../../templates/skills");
    let files = declared_files(root);
    assert!(files.iter().any(|(rel, _)| rel == "skills/research/deep-web-research-finite/tools.json"), "the web's: {files:?}");
    let mut names: Vec<String> = vec![];
    for (rel, text) in &files {
        let tools: Vec<Declared> = serde_json::from_str(text).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert!(!tools.is_empty(), "{rel} declares none");
        for d in &tools {
            assert_eq!(declared::check(d), Ok(()), "{rel}");
            assert!(!names.contains(&d.name), "{rel}: {} is another skill's too", d.name);
            names.push(d.name.clone());
        }
    }
    let joined: Vec<String> = files.iter().map(|(rel, text)| format!("{{\"skill\":{:?},\"tools\":{}}}", rel.strip_suffix("/tools.json").unwrap(), text.trim())).collect();
    let expected = format!("{{\"skills\":[{}]}}\n", joined.join(","));
    let index: Index = serde_json::from_str(&expected).expect("the index reads as one");
    assert_eq!(index.skills.iter().map(|s| s.tools.len()).sum::<usize>(), names.len());
    let (offered, not) = declared::offered(&index);
    assert!(not.is_empty() && offered.len() == names.len(), "{not:?}");
    // the file the cell reads (finite_agent.rs `declared_tools`)
    let served = fragment_templates::blessed::template("skills").and_then(|t| t.file(INDEX)).expect("the skills template serves its index");
    assert_eq!((served.sha256, served.size), (hex::encode(Sha256::digest(expected.as_bytes())).as_str(), expected.len() as u64), "the release's index is their join");
    assert!(served.size <= INDEX_MAX_BYTES as u64, "an agent reads the index whole: {} bytes", served.size);
}
