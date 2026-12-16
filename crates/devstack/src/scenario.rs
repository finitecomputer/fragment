//! The run directory and navigation contract shared by xtask and fragment-e2e.
use anyhow::{ensure, Result};
use std::path::{Path, PathBuf};

pub fn check_role(role: &str) -> Result<()> {
    ensure!(
        !role.is_empty() && role.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-')),
        "expected a role made of a-z, 0-9, _ or -"
    );
    Ok(())
}

/// Owner is always first, even if omitted from the supplied list.
pub fn roles(csv: &str) -> Result<Vec<String>> {
    role_names(csv.split(','))
}

pub fn role_names<'a>(names: impl Iterator<Item = &'a str>) -> Result<Vec<String>> {
    let mut roles = std::collections::BTreeSet::new();
    for role in names {
        check_role(role)?;
        ensure!(roles.insert(role), "duplicate role {role}");
        ensure!(roles.len() <= 16, "at most 16 roles including owner");
    }
    roles.remove("owner");
    ensure!(roles.len() < 16, "at most 16 roles including owner");
    Ok(std::iter::once("owner").chain(roles).map(String::from).collect())
}

pub fn role_dir(dir: &Path, role: &str) -> Result<PathBuf> {
    check_role(role)?;
    Ok(if role == "owner" { dir.to_owned() } else { dir.join("roles").join(role) })
}

pub fn check_path(path: &str) -> Result<()> {
    // Browsers treat backslashes as slashes and strip tabs and newlines.
    ensure!(
        path.starts_with('/') && !path.starts_with("//") && !path.contains('\\') && !path.chars().any(char::is_control),
        "expected a same-origin path starting with a single /"
    );
    Ok(())
}
