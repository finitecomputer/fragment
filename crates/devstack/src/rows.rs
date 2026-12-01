//! The connection rows a release carries (FIN-509, FIN-857).
//!
//! A connection's catalog row is a file of the checkout,
//! `deploy/providers/<name>.jsonc`: its hosts, its OAuth endpoints and
//! scopes, and what people call it and them. The release carries every one
//! (`release`): the cell compiles them in (cell/build.rs), and a deploy
//! checks a deployment's picks against them. A deployment's `providers`
//! picks a row by name (`{"row": "<name>", …}`) beside what is the
//! deployment's alone, and its Worker variable carries the pick, never the
//! row (`fragment_core::catalog::Catalog::picked`). So a row ships with the
//! release that reads it, a fix to one reaches every deployment, and no
//! deployment keeps a copy to drift.

use std::path::Path;

use anyhow::{bail, Context, Result};
use serde_json::Value;

/// Where the rows are, under the checkout.
pub const DIR: &str = "deploy/providers";

/// The rows the release in `root` carries, as `Catalog::picked` takes
/// them: every `.jsonc` file of `DIR`, each one object named as its file,
/// its comments dropped, in its name's order, as one JSON list.
pub fn release(root: &Path) -> Result<String> {
    let dir = root.join(DIR);
    let mut files: Vec<_> = std::fs::read_dir(&dir).with_context(|| format!("read {}", dir.display()))?.map(|e| e.map(|e| e.path())).collect::<Result<_, _>>()?;
    files.retain(|p| p.extension().is_some_and(|e| e == "jsonc"));
    files.sort();
    let mut rows = Vec::with_capacity(files.len());
    for path in files {
        let name = path.file_stem().and_then(|s| s.to_str()).filter(|n| name_ok(n)).with_context(|| format!("{}: a row's file is named for it (^[a-z0-9-]{{1,64}}$)", path.display()))?;
        let text = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        let row: Value = serde_json::from_str(&crate::strip_comments(&text)).with_context(|| format!("parse {}", path.display()))?;
        if !row.is_object() || row.get("name").and_then(Value::as_str) != Some(name) {
            bail!("{}: a row is an object, named as its file", path.display());
        }
        rows.push(row);
    }
    Ok(Value::Array(rows).to_string())
}

/// A row's name, as a file's: nothing a path would read as more.
fn name_ok(name: &str) -> bool {
    (1..=64).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A checkout of this test's own, with `files` in its rows' folder.
    fn checkout(what: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("devstack-rows-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(DIR)).unwrap();
        for (name, text) in files {
            std::fs::write(root.join(DIR).join(name), text).unwrap();
        }
        root
    }

    /// Valid: every row, by its file's name's order, its comments (and the
    /// folder's other files) left out, a URL's `//` kept.
    #[test]
    fn the_release_carries_every_row_in_order() {
        let linear = "// a comment, as a row's file has\n{ \"name\": \"linear\", \"kind\": \"connection\", \"hosts\": [\"api.linear.app\"], \"authorize\": \"https://linear.app/oauth\" }";
        let root = checkout("valid", &[("linear.jsonc", linear), ("box.jsonc", "{ \"name\": \"box\" }"), ("README.md", "# rows")]);
        let rows: Value = serde_json::from_str(&release(&root).unwrap()).unwrap();
        assert_eq!(rows, serde_json::json!([{ "name": "box" }, { "name": "linear", "kind": "connection", "hosts": ["api.linear.app"], "authorize": "https://linear.app/oauth" }]));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Invalid, each naming its file: a row named for another, one that is
    /// no object, a file no row's name, and one that is no JSON.
    #[test]
    fn a_row_not_named_as_its_file_is_refused() {
        for (i, (file, text, why)) in [
            ("misnamed.jsonc", "{ \"name\": \"other\" }", "named as its file"),
            ("list.jsonc", "[]", "named as its file"),
            ("Upper.jsonc", "{ \"name\": \"Upper\" }", "named for it"),
            ("broken.jsonc", "{ \"name\": ", "parse"),
        ]
        .into_iter()
        .enumerate()
        {
            let root = checkout(&format!("invalid-{i}"), &[(file, text)]);
            let refused = format!("{:#}", release(&root).unwrap_err());
            assert!(refused.contains(file) && refused.contains(why), "{file}: {refused}");
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}
