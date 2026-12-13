//! Content identity shared by the preview image and CLI releases. Git's
//! path/mode/blob records survive unrelated commits and cache eviction.
use std::{path::Path, process::Command};
use anyhow::{Context, Result};

pub(crate) fn key(root: &Path, paths: &[&str]) -> Result<String> {
    let status = Command::new("git").args(["status", "--porcelain", "--untracked-files=normal", "--"]).args(paths).current_dir(root).output()?;
    anyhow::ensure!(status.status.success() && status.stdout.is_empty(), "build inputs must be committed and clean");
    let tree = Command::new("git").args(["ls-tree", "-rz", "HEAD", "--"]).args(paths).current_dir(root).output()?;
    anyhow::ensure!(tree.status.success() && !tree.stdout.is_empty(), "git did not name the build inputs");
    Ok(fragment_core::blob::sha256_hex(&tree.stdout))
}

pub(crate) fn working_key(root: &Path, base: &str, paths: &[u8]) -> Result<String> {
    use std::fs::{self, File};
    use std::os::unix::fs::PermissionsExt;
    use anyhow::ensure;
    // Hash actual working bytes, including untracked inputs, mode changes,
    // symlink targets and deletions. Never stage the user's working tree.
    use sha2::{Digest, Sha256};
    let root = root.canonicalize()?;
    let mut checked = std::collections::HashSet::new();
    let mut digest = Sha256::new();
    digest.update(base);
    digest.update(b"\n");
    for path in paths.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        let file = root.join(std::str::from_utf8(path)?);
        digest.update((path.len() as u64).to_le_bytes());
        digest.update(path);
        let meta = match fs::symlink_metadata(&file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                digest.update([0]);
                continue;
            }
            other => other?,
        };
        digest.update(meta.permissions().mode().to_le_bytes());
        // Git may still list tracked children of a replaced directory.
        // Do not follow a parent link out of the checkout either.
        let parent = file.parent().context("missing build input parent")?;
        if checked.insert(parent.to_owned()) {
            ensure!(parent.canonicalize()?.starts_with(&root), "build input outside checkout");
        }
        let file = if meta.is_symlink() {
            digest.update(fragment_core::blob::sha256_hex(fs::read_link(&file)?.as_os_str().as_encoded_bytes()));
            let target = file.canonicalize()?;
            ensure!(target.starts_with(&root), "symlink outside checkout: {}", file.display());
            digest.update(target.metadata()?.permissions().mode().to_le_bytes());
            target
        } else {
            file
        };
        ensure!(file.is_file(), "cannot fingerprint {}", file.display());
        let mut sha = Sha256::new();
        std::io::copy(&mut File::open(file)?, &mut sha)?;
        digest.update(sha.finalize());
    }
    Ok(format!("{:x}", digest.finalize()))
}
