//! A release of the box: one directory, unpacked from its tarball
//! (`fragment-box-<version>-linux-<arch>.tar.gz`, made by `cargo xtask box
//! pack`), that holds everything the box runs and nothing it keeps:
//!
//! - `bin/`: `fragment-box`, `celld` (the runtime), `esbuild` (which
//!   celld bundles the cell's entry with) and `openbao` (the secrets
//!   backend), each this release's;
//! - `cell/`: the cell's release build, as `cargo xtask build` made it,
//!   with its configs and the Sandbox SDK's JavaScript its entry imports;
//! - `release.json`: its `Manifest`, which names the agents' computer image
//!   and the SimpleX doors' image, each by its registry reference, pinned
//!   by its digest: built for every architecture before the release is
//!   packed, and pulled by the box's engine at its first start. A box
//!   builds nothing.
//!
//! Releases sit side by side under a prefix (`/opt/fragment-box`), as
//! `releases/<version>`, and `current` names the one the box runs, with
//! `previous` the one before it: `activate` makes a release current,
//! `rollback` makes the previous one current again. Neither touches the
//! box's data, which lives in its state directory (config.rs), never in a
//! release. Each writes the engine's list of the current release's images
//! (`TrustList`) before it switches.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

/// The manifest's file name, at the release's root.
pub const MANIFEST: &str = "release.json";
/// The files a release holds at most (its manifest lists each).
pub const FILES_MAX: usize = 20_000;
/// The manifest at most.
pub const MANIFEST_BYTES_MAX: u64 = 8 << 20;
/// The images a release names its engine's trust in at most (the agents'
/// image and the doors' are two; sandcastle reads 256).
pub const TRUSTED_MAX: usize = 16;
/// Where the box's engine reads the current release's images
/// (sandcastle's `trusted_images`, its engine.json; install.md Step 4).
pub const TRUSTED_IMAGES: &str = "/etc/sandcastle/release-images.json";

/// Whether `id` is an image's id as the engine computes it: its config's
/// digest, `sha256:<64 hex>`.
pub fn valid_image_id(id: &str) -> bool {
    id.strip_prefix("sha256:").is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// Whether `version` names a release: a release id
/// (`fragment_core::release::valid`) that starts with a letter or digit, so
/// it is a directory's own name under `releases/`, never `.` or `..`.
pub fn valid_version(version: &str) -> bool {
    fragment_core::release::valid(version) && version.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
}

/// What a release is, written by `cargo xtask box pack`. Read by every
/// release's `fragment-box`, older and newer (`activate` reads the current
/// release's, `rollback` the previous one's), so a field is added with a
/// default and none is refused for being unknown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Its id: the cell's `FRAGMENT_DEPLOY_ID` (`fragment_core::release::valid`),
    /// and its directory's name under `releases/`.
    pub version: String,
    /// The commit of Fragment it was built from.
    pub commit: String,
    /// The architecture it runs on (`uname -m`: `x86_64`, `aarch64`).
    pub arch: String,
    /// Its Durable Objects' schema (the deploy's `FRAGMENT_SCHEMA`): a
    /// release is rolled back only to one of the same, since an object that
    /// ran a newer step refuses older code (docs/MODEL.md, Schemas).
    pub schema: String,
    /// What `bin/celld --version` says.
    pub celld: String,
    /// The image the agents' computers run: a registry reference pinned by
    /// its digest (`<name>@sha256:<64 hex>`), a multi-architecture index
    /// the engine takes its own architecture from. `None` in a release
    /// packed before releases named one: it can be activated over, or
    /// rolled back to, but runs only with a config's `computer_image`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computer_image: Option<String>,
    /// The image SimpleX doors run (images/simplex-door: SimpleX's core and
    /// its runner, one `lite` VM per linked account), pinned as
    /// `computer_image` is. The box runs doors only when its release names
    /// one: `None` in a release packed before releases named one, which
    /// runs none, so its people can't link SimpleX.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door_image: Option<String>,
    /// The images whose root disk the box's engine builds on its own host,
    /// not in a build VM (sandcastle's trusted images, its trust.rs): each
    /// an id (`valid_image_id`), the config digest of the agents' image, and
    /// of the doors', for this release's architecture, read from the image
    /// itself by `box pack`. A build VM is nested on a Mac's box: the agents' image took
    /// about 29 minutes there. Empty in a release packed before, and in one
    /// whose image the engine already holds (`celld-image:`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trusted_images: Vec<String>,
    /// The fragment CLI release its people install (major.minor.patch):
    /// the one finite.chat named when it was packed (`x-fragment-cli`),
    /// which the box's platform names in turn (`FRAGMENT_CLI_VERSION`), so
    /// its own `/cli/` install sends each machine to that exact release
    /// with no call to finite.chat. `None` in a release packed before
    /// releases named one: its `/cli/` says it names none (404).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli: Option<String>,
    /// Every file it holds, by its path under the release, and its SHA-256.
    pub files: BTreeMap<String, String>,
}

/// A release on disk: its directory and manifest.
#[derive(Debug, Clone)]
pub struct Release {
    pub dir: PathBuf,
    pub manifest: Manifest,
}

impl Release {
    /// The release at `dir`, its manifest read.
    pub fn at(dir: &Path) -> Result<Release> {
        let dir = fs::canonicalize(dir).with_context(|| format!("no release at {}", dir.display()))?;
        let path = dir.join(MANIFEST);
        let meta = fs::metadata(&path).with_context(|| format!("{} is no release: it has no {MANIFEST}", dir.display()))?;
        anyhow::ensure!(meta.len() <= MANIFEST_BYTES_MAX, "{} is past {MANIFEST_BYTES_MAX} bytes", path.display());
        let manifest: Manifest = serde_json::from_slice(&fs::read(&path)?).with_context(|| format!("read {}", path.display()))?;
        anyhow::ensure!(valid_version(&manifest.version), "{}: its version {:?} is no release id", path.display(), manifest.version);
        anyhow::ensure!(manifest.files.len() <= FILES_MAX, "{}: past {FILES_MAX} files", path.display());
        if let Some(image) = &manifest.computer_image {
            anyhow::ensure!(crate::config::pinned_reference(image), "{}: its computer_image {image:?} is no reference pinned by its digest", path.display());
        }
        if let Some(image) = &manifest.door_image {
            anyhow::ensure!(crate::config::pinned_reference(image), "{}: its door_image {image:?} is no reference pinned by its digest", path.display());
        }
        anyhow::ensure!(manifest.trusted_images.len() <= TRUSTED_MAX, "{}: past {TRUSTED_MAX} trusted images", path.display());
        if let Some(id) = manifest.trusted_images.iter().find(|id| !valid_image_id(id)) {
            bail!("{}: its trusted image {id:?} is no image id (`sha256:<64 hex>`)", path.display());
        }
        if let Some(cli) = manifest.cli.as_deref().filter(|v| fragment_core::release::cli_version(v).is_none()) {
            bail!("{}: its cli {cli:?} is no CLI release (major.minor.patch)", path.display());
        }
        Ok(Release { dir, manifest })
    }

    /// The release this binary is part of: `<release>/bin/fragment-box`.
    pub fn this() -> Result<Release> {
        let exe = std::env::current_exe().context("this binary's path")?;
        let exe = fs::canonicalize(&exe).with_context(|| format!("resolve {}", exe.display()))?;
        let dir = exe.parent().and_then(Path::parent).context("this binary is in a release's bin/")?;
        Release::at(dir).context("run the fragment-box of an unpacked release (`<prefix>/releases/<version>/bin/fragment-box`, or `<prefix>/current/bin/fragment-box`)")
    }

    pub fn bin(&self, name: &str) -> PathBuf {
        self.dir.join("bin").join(name)
    }

    pub fn cell(&self) -> PathBuf {
        self.dir.join("cell")
    }

    /// Every file of its manifest, read back as it lists it, and nothing
    /// else under it: a release cut short, changed after it was packed, or
    /// given a file it did not ship is refused, naming the first.
    pub fn verify(&self) -> Result<()> {
        let mut found = BTreeMap::new();
        walk(&self.dir, &self.dir, &mut found)?;
        found.remove(MANIFEST);
        for (path, sum) in &self.manifest.files {
            match found.remove(path) {
                Some(got) if &got == sum => {}
                Some(_) => bail!("{}: {path} is not the file the release shipped (its SHA-256 differs)", self.dir.display()),
                None => bail!("{}: {path} is missing", self.dir.display()),
            }
        }
        if let Some(extra) = found.keys().next() {
            bail!("{}: {extra} is no file of the release", self.dir.display());
        }
        Ok(())
    }
}

/// Every regular file under `dir`, by its path under `root`, and its
/// SHA-256; a link or anything but files and directories is refused.
pub fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) -> Result<()> {
    use sha2::Digest as _;
    let mut entries: Vec<_> = fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))?.collect::<std::io::Result<_>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            walk(root, &path, out)?;
        } else if kind.is_file() {
            anyhow::ensure!(out.len() < FILES_MAX, "{}: past {FILES_MAX} files", root.display());
            let rel = path.strip_prefix(root)?.to_str().with_context(|| format!("{} is no UTF-8 path", path.display()))?.to_string();
            let mut hasher = sha2::Sha256::new();
            std::io::copy(&mut fs::File::open(&path)?, &mut hasher)?;
            out.insert(rel, format!("{:x}", hasher.finalize()));
        } else {
            bail!("{} is neither a file nor a directory", path.display());
        }
    }
    Ok(())
}

/// The engine's list of the images of the releases a prefix keeps
/// (`TRUSTED_IMAGES`): `{"images": ["sha256:…"]}`, the current release's
/// and the previous one's, so a rollback either way, by either release's
/// binary, finds its image trusted. The engine reads it only when it, and
/// each directory above it, is root's and writable by root alone, as
/// `activate` and `rollback` write it, run as root; it reads it as each
/// build starts, so a new list needs no restart.
pub struct TrustList(pub PathBuf);

impl TrustList {
    /// Replaces the list with `ids` in one step (a file beside it, synced,
    /// renamed over it), mode 0644, so the engine reads one list or the
    /// other, never part of one.
    pub fn write(&self, ids: &[String]) -> Result<()> {
        use std::io::Write as _;
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        let path = &self.0;
        let dir = path.parent().context("the list has a directory")?;
        let name = path.file_name().and_then(|n| n.to_str()).context("the list has a file name")?;
        // a name of this write's own: another write never takes it over
        let tmp = dir.join(format!(".{name}.{}.new", fragment_devstack::random_hex(8)));
        let wrote = (|| -> std::io::Result<()> {
            let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o644).open(&tmp)?;
            // the mode as named, whatever the umask took from it
            f.set_permissions(fs::Permissions::from_mode(0o644))?;
            f.write_all(&serde_json::to_vec(&serde_json::json!({ "images": ids })).map_err(std::io::Error::other)?)?;
            f.sync_all()?;
            fs::rename(&tmp, path)?;
            fs::File::open(dir)?.sync_all()
        })();
        if let Err(e) = wrote {
            let _ = fs::remove_file(&tmp);
            return Err(e).with_context(|| format!("write {} (the engine's list of the release's images; activate and rollback run as root: sudo)", path.display()));
        }
        Ok(())
    }
}

/// What the engine's list names for a prefix whose current release is
/// `current` and previous one `previous`: the current's images, then the
/// previous one's not among them.
fn trusted(current: Option<&Release>, previous: Option<&Release>) -> Vec<String> {
    let mut ids: Vec<String> = vec![];
    for id in current.into_iter().chain(previous).flat_map(|r| &r.manifest.trusted_images) {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    ids
}

/// Where releases are kept: `<prefix>/releases/<version>`, with
/// `<prefix>/current` and `<prefix>/previous` naming two of them.
pub struct Prefix(pub PathBuf);

impl Prefix {
    /// The prefix a release is kept under: two levels above it.
    pub fn of(release: &Release) -> Result<Prefix> {
        let releases = release.dir.parent().context("a release's directory has a parent")?;
        anyhow::ensure!(releases.file_name().is_some_and(|n| n == "releases"), "{} is not under a releases/ directory: unpack it into <prefix>/releases", release.dir.display());
        anyhow::ensure!(release.dir.file_name().is_some_and(|n| n.to_str() == Some(release.manifest.version.as_str())), "{} is not named for its version, {}", release.dir.display(), release.manifest.version);
        Ok(Prefix(releases.parent().context("releases/ has a parent")?.to_path_buf()))
    }

    fn link(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// The release a link names, if it names one.
    pub fn named(&self, name: &str) -> Result<Option<Release>> {
        match fs::read_link(self.link(name)) {
            Ok(_) => Release::at(&self.link(name)).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("read {}", self.link(name).display())),
        }
    }

    /// Points `name` at `releases/<version>`, replacing what it named in one
    /// step (a new link renamed over it), so a reader sees one or the other.
    fn point(&self, name: &str, version: &str) -> Result<()> {
        let link = self.link(name);
        let tmp = self.link(&format!(".{name}.new"));
        let _ = fs::remove_file(&tmp);
        std::os::unix::fs::symlink(Path::new("releases").join(version), &tmp).with_context(|| format!("link {}", tmp.display()))?;
        fs::rename(&tmp, &link).with_context(|| format!("move {} to {}", tmp.display(), link.display()))?;
        Ok(())
    }

    /// One `activate` or `rollback` at a time on a prefix: another is
    /// refused while this is held, never waited on. A process started while
    /// it is held holds it too, until its exec: so no test beside these
    /// starts one (crates/box/tests/egress.rs, FIN-1061).
    fn lock(&self) -> Result<fs::File> {
        let f = fs::File::open(&self.0).with_context(|| format!("open {}", self.0.display()))?;
        match f.try_lock() {
            Ok(()) => Ok(f),
            Err(fs::TryLockError::WouldBlock) => bail!("another activate or rollback is running on {}: run this again once it is done", self.0.display()),
            Err(fs::TryLockError::Error(e)) => Err(e).with_context(|| format!("lock {}", self.0.display())),
        }
    }

    /// Writes the engine's list as `ids`, then makes the switches; when
    /// either fails, the list it replaced goes back (`before`), so it
    /// names the releases that are current and previous whatever ends it.
    fn switch(&self, trust: &TrustList, before: &[String], ids: &[String], switches: impl FnOnce() -> Result<()>) -> Result<()> {
        let done = trust.write(ids).and_then(|()| switches());
        if done.is_err() {
            let _ = trust.write(before);
        }
        done
    }

    /// Makes `release` (verified) the current one, the one it replaces the
    /// previous, the engine's list (`trust`) their images first. What it
    /// says: the change, and whether going back to the one before will be
    /// possible.
    pub fn activate(&self, release: &Release, trust: &TrustList) -> Result<String> {
        release.verify()?;
        let _lock = self.lock()?;
        let current = self.named("current")?;
        // a previous release removed by hand (its link left dangling) names
        // nothing: this activation replaces the link with the current one
        let previous = self.named("previous").ok().flatten();
        let before = trusted(current.as_ref(), previous.as_ref());
        if let Some(c) = &current {
            if c.dir == release.dir {
                self.switch(trust, &before, &before, || Ok(()))?;
                return Ok(format!("{} is current already", release.manifest.version));
            }
        }
        self.switch(trust, &before, &trusted(Some(release), current.as_ref()), || {
            if let Some(c) = &current {
                self.point("previous", &c.manifest.version)?;
            }
            self.point("current", &release.manifest.version)
        })?;
        Ok(match current {
            None => format!("{} is current", release.manifest.version),
            Some(c) if c.manifest.schema == release.manifest.schema => format!("{} is current; {} is previous, and `fragment-box rollback` goes back to it", release.manifest.version, c.manifest.version),
            Some(c) => format!(
                "{} is current; {} is previous, but its schema ({}) is not this one's ({}): once the box starts on this release, going back is restoring the backup taken before it",
                release.manifest.version, c.manifest.version, c.manifest.schema, release.manifest.schema
            ),
        })
    }

    /// Makes the previous release current again, and the current one
    /// previous: refused when there is none, or when their schemas differ
    /// (an object that ran the newer steps refuses the older code; restore
    /// the backup taken before the upgrade instead).
    pub fn rollback(&self, trust: &TrustList) -> Result<String> {
        let _lock = self.lock()?;
        let current = self.named("current")?.context("no release is current: nothing to go back from")?;
        let previous = self.named("previous")?.context("no release is previous: nothing to go back to")?;
        anyhow::ensure!(
            previous.manifest.schema == current.manifest.schema,
            "{} is not rolled back to {}: their schemas differ ({} and {}), and the box's objects may have run {}'s newer steps, which {}'s code refuses. Restore the backup taken before the upgrade instead",
            current.manifest.version,
            previous.manifest.version,
            current.manifest.schema,
            previous.manifest.schema,
            current.manifest.version,
            previous.manifest.version
        );
        previous.verify()?;
        // the same two releases, swapped: the same list, written again in
        // case a release from before lists left it short
        let ids = trusted(Some(&previous), Some(&current));
        self.switch(trust, &ids, &ids, || {
            self.point("current", &previous.manifest.version)?;
            self.point("previous", &current.manifest.version)
        })?;
        Ok(format!("{} is current again; {} is previous", previous.manifest.version, current.manifest.version))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A release of `version` and `schema` unpacked under `prefix`.
    fn release(prefix: &Path, version: &str, schema: &str) -> Release {
        let dir = prefix.join("releases").join(version);
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::write(dir.join("bin/celld"), format!("celld of {version}")).unwrap();
        let mut files = BTreeMap::new();
        walk(&dir, &dir, &mut files).unwrap();
        let manifest = Manifest {
            version: version.into(),
            commit: "c".repeat(40),
            arch: "x86_64".into(),
            schema: schema.into(),
            celld: "celld 0.6.3".into(),
            computer_image: Some(format!("ghcr.io/finitecomputer/fragment-hermes@sha256:{}", "a".repeat(64))),
            door_image: Some(format!("ghcr.io/finitecomputer/fragment-door@sha256:{}", "d".repeat(64))),
            trusted_images: vec![image_id(version)],
            cli: Some("0.15.26".into()),
            files,
        };
        fs::write(dir.join(MANIFEST), serde_json::to_vec(&manifest).unwrap()).unwrap();
        Release::at(&dir).unwrap()
    }

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("box-releases-{}", fragment_devstack::random_hex(6)));
        fs::create_dir_all(&dir).unwrap();
        fs::canonicalize(dir).unwrap()
    }

    /// The image id a test release of `version` names.
    fn image_id(version: &str) -> String {
        use sha2::Digest as _;
        format!("sha256:{:x}", sha2::Sha256::digest(version.as_bytes()))
    }

    /// The engine's list in `root`'s own `etc/`.
    fn trust_list(root: &Path) -> TrustList {
        fs::create_dir_all(root.join("etc")).unwrap();
        TrustList(root.join("etc/release-images.json"))
    }

    /// What the list names, and its mode.
    fn listed(trust: &TrustList) -> (Vec<String>, u32) {
        use std::os::unix::fs::PermissionsExt as _;
        let v: serde_json::Value = serde_json::from_slice(&fs::read(&trust.0).unwrap()).unwrap();
        assert_eq!(v.as_object().unwrap().len(), 1, "the images, and nothing else: {v}");
        let ids = v["images"].as_array().unwrap().iter().map(|i| i.as_str().unwrap().to_string()).collect();
        (ids, fs::metadata(&trust.0).unwrap().permissions().mode() & 0o7777)
    }

    /// Goal: activating a release makes it current and the one before
    /// previous; rolling back swaps them; activating the current one again
    /// changes nothing. The engine's list names the current release's
    /// images and the previous one's at each step, mode 0644. Replay: a
    /// second rollback goes forward again.
    #[test]
    fn activate_then_roll_back() {
        let root = scratch();
        let prefix = Prefix(root.clone());
        let trust = trust_list(&root);
        let a = release(&root, "a1", "s1");
        let b = release(&root, "b2", "s1");
        assert_eq!(prefix.activate(&a, &trust).unwrap(), "a1 is current");
        assert_eq!(listed(&trust), (vec![image_id("a1")], 0o644));
        assert!(prefix.rollback(&trust).unwrap_err().to_string().contains("no release is previous"));
        assert!(prefix.activate(&b, &trust).unwrap().contains("`fragment-box rollback` goes back to it"));
        assert_eq!(prefix.named("current").unwrap().unwrap().manifest.version, "b2");
        assert_eq!(listed(&trust).0, vec![image_id("b2"), image_id("a1")]);
        assert_eq!(prefix.activate(&b, &trust).unwrap(), "b2 is current already");
        assert_eq!(prefix.named("previous").unwrap().unwrap().manifest.version, "a1", "unchanged by activating the current again");
        assert_eq!(prefix.rollback(&trust).unwrap(), "a1 is current again; b2 is previous");
        assert_eq!(listed(&trust), (vec![image_id("a1"), image_id("b2")], 0o644), "both releases still, so either way needs no new trust");
        assert_eq!(fs::read_link(root.join("current")).unwrap(), Path::new("releases/a1"), "relative: the prefix moves whole");
        assert_eq!(prefix.rollback(&trust).unwrap(), "b2 is current again; a1 is previous");
        assert_eq!(listed(&trust).0, vec![image_id("b2"), image_id("a1")]);
        assert_eq!(fs::read_dir(root.join("etc")).unwrap().count(), 1, "no file left beside it");
        // releases of other formats: one packed before releases named their
        // image, and one with a field this binary does not know
        let old = release(&root, "c3", "s1");
        let mut text: serde_json::Value = serde_json::from_slice(&fs::read(old.dir.join(MANIFEST)).unwrap()).unwrap();
        text.as_object_mut().unwrap().remove("computer_image");
        text.as_object_mut().unwrap().remove("door_image");
        text.as_object_mut().unwrap().remove("trusted_images");
        text.as_object_mut().unwrap().remove("cli");
        fs::write(old.dir.join(MANIFEST), text.to_string()).unwrap();
        assert_eq!(Release::at(&old.dir).unwrap().manifest.door_image, None, "a release from before doors: it runs none");
        assert!(prefix.activate(&Release::at(&old.dir).unwrap(), &trust).unwrap().contains("c3 is current"));
        assert_eq!(listed(&trust).0, vec![image_id("b2")], "a release that names none: only the previous one's");
        // that old release's own binary, rolling forward again, writes no
        // list: the one it finds names the release it goes back to already
        let new = release(&root, "d4", "s1");
        let mut text: serde_json::Value = serde_json::from_slice(&fs::read(new.dir.join(MANIFEST)).unwrap()).unwrap();
        text["a_later_field"] = serde_json::json!(1);
        fs::write(new.dir.join(MANIFEST), text.to_string()).unwrap();
        assert!(prefix.activate(&Release::at(&new.dir).unwrap(), &trust).unwrap().contains("d4 is current; c3 is previous"));
        assert_eq!(prefix.rollback(&trust).unwrap(), "c3 is current again; d4 is previous");
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal: a switch that fails after the list was written (here
    /// `previous` is a directory a link can't replace) puts the list back,
    /// so it names the releases that are current and previous still.
    #[test]
    fn a_failed_switch_puts_the_list_back() {
        let root = scratch();
        let prefix = Prefix(root.clone());
        let trust = trust_list(&root);
        prefix.activate(&release(&root, "a1", "s1"), &trust).unwrap();
        fs::create_dir_all(root.join("previous/held")).unwrap();
        assert!(prefix.activate(&release(&root, "b2", "s1"), &trust).is_err());
        assert_eq!(prefix.named("current").unwrap().unwrap().manifest.version, "a1");
        assert_eq!(listed(&trust).0, vec![image_id("a1")]);
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal: a previous release removed by hand, its link left dangling,
    /// doesn't stop the next activation, which replaces the link.
    #[test]
    fn a_removed_previous_release_is_passed_by() {
        let root = scratch();
        let prefix = Prefix(root.clone());
        let trust = trust_list(&root);
        let a = release(&root, "a1", "s1");
        prefix.activate(&a, &trust).unwrap();
        prefix.activate(&release(&root, "b2", "s1"), &trust).unwrap();
        fs::remove_dir_all(&a.dir).unwrap();
        prefix.activate(&release(&root, "c3", "s1"), &trust).unwrap();
        assert_eq!(prefix.named("previous").unwrap().unwrap().manifest.version, "b2");
        assert_eq!(listed(&trust).0, vec![image_id("c3"), image_id("b2")]);
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal: one activate or rollback at a time: another, while one holds
    /// the prefix, is refused and changes nothing.
    #[test]
    fn one_switch_at_a_time() {
        let root = scratch();
        let prefix = Prefix(root.clone());
        let trust = trust_list(&root);
        prefix.activate(&release(&root, "a1", "s1"), &trust).unwrap();
        let b = release(&root, "b2", "s1");
        let held = prefix.lock().unwrap();
        let e = prefix.activate(&b, &trust).unwrap_err().to_string();
        assert!(e.contains("another activate or rollback"), "{e}");
        assert!(prefix.rollback(&trust).unwrap_err().to_string().contains("another activate or rollback"));
        drop(held);
        assert_eq!(listed(&trust).0, vec![image_id("a1")]);
        prefix.activate(&b, &trust).unwrap();
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal: the list is written before the switch, so a list that can't
    /// be written (the engine's directory missing, or a box's activate run
    /// without root) leaves the current release, and the list, as they
    /// were.
    #[test]
    fn an_unwritten_list_switches_nothing() {
        let root = scratch();
        let prefix = Prefix(root.clone());
        let trust = trust_list(&root);
        prefix.activate(&release(&root, "a1", "s1"), &trust).unwrap();
        let nowhere = TrustList(root.join("no-such-dir/release-images.json"));
        let e = format!("{:#}", prefix.activate(&release(&root, "b2", "s1"), &nowhere).unwrap_err());
        assert!(e.contains("release-images.json") && e.contains("as root"), "{e}");
        assert_eq!(prefix.named("current").unwrap().unwrap().manifest.version, "a1");
        assert!(prefix.named("previous").unwrap().is_none());
        assert_eq!(listed(&trust).0, vec![image_id("a1")]);
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal: a rollback across a schema change is refused, saying to
    /// restore the backup, and changes nothing; activating such a release
    /// says so first.
    #[test]
    fn no_rollback_across_a_schema() {
        let root = scratch();
        let prefix = Prefix(root.clone());
        let trust = trust_list(&root);
        prefix.activate(&release(&root, "a1", "s1"), &trust).unwrap();
        let said = prefix.activate(&release(&root, "b2", "s2"), &trust).unwrap();
        assert!(said.contains("restoring the backup"), "{said}");
        let e = prefix.rollback(&trust).unwrap_err().to_string();
        assert!(e.contains("schemas differ") && e.contains("Restore the backup"), "{e}");
        assert_eq!(prefix.named("current").unwrap().unwrap().manifest.version, "b2", "nothing changed");
        assert_eq!(listed(&trust).0, vec![image_id("b2"), image_id("a1")], "the list neither");
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal: a release changed after it was packed, cut short, or given a
    /// file it did not ship is refused before it is made current.
    #[test]
    fn a_changed_release_is_refused() {
        let root = scratch();
        let prefix = Prefix(root.clone());
        let trust = trust_list(&root);
        let a = release(&root, "a1", "s1");
        fs::write(a.dir.join("bin/celld"), "changed").unwrap();
        assert!(prefix.activate(&a, &trust).unwrap_err().to_string().contains("SHA-256 differs"));
        assert!(!trust.0.exists(), "a release refused writes no list");
        fs::remove_file(a.dir.join("bin/celld")).unwrap();
        assert!(prefix.activate(&a, &trust).unwrap_err().to_string().contains("missing"));
        fs::write(a.dir.join("bin/celld"), "celld of a1").unwrap();
        fs::write(a.dir.join("bin/extra"), "x").unwrap();
        assert!(prefix.activate(&a, &trust).unwrap_err().to_string().contains("no file of the release"));
        fs::remove_file(a.dir.join("bin/extra")).unwrap();
        prefix.activate(&a, &trust).unwrap();
        assert!(prefix.named("current").unwrap().is_some());
        // a version that is no directory's own name
        for bad in [".", "..", "-x", ".hidden", "a/b", ""] {
            assert!(!valid_version(bad), "{bad:?}");
        }
        assert!(valid_version("0cfd85cc8a1b-1f2e3d4c") && valid_version("v1.2.3"));
        // a release whose agents' image is not pinned by its digest: a box
        // would have to build or trust a moving tag
        let mut m = a.manifest.clone();
        m.computer_image = Some("ghcr.io/finitecomputer/fragment-hermes:latest".into());
        fs::write(a.dir.join(MANIFEST), serde_json::to_vec(&m).unwrap()).unwrap();
        assert!(Release::at(&a.dir).unwrap_err().to_string().contains("pinned by its digest"));
        // nor its doors' image
        let mut m = a.manifest.clone();
        m.door_image = Some("ghcr.io/finitecomputer/fragment-door:latest".into());
        fs::write(a.dir.join(MANIFEST), serde_json::to_vec(&m).unwrap()).unwrap();
        assert!(Release::at(&a.dir).unwrap_err().to_string().contains("its door_image"));
        // a trusted image named by anything but its id: the engine would
        // read a name as trust in whatever it names
        let mut m = a.manifest.clone();
        m.trusted_images = vec!["ghcr.io/finitecomputer/fragment-hermes:latest".into()];
        fs::write(a.dir.join(MANIFEST), serde_json::to_vec(&m).unwrap()).unwrap();
        assert!(Release::at(&a.dir).unwrap_err().to_string().contains("no image id"));
        m.trusted_images = (0..=TRUSTED_MAX).map(|i| format!("sha256:{i:064x}")).collect();
        fs::write(a.dir.join(MANIFEST), serde_json::to_vec(&m).unwrap()).unwrap();
        assert!(Release::at(&a.dir).unwrap_err().to_string().contains("trusted images"));
        // a CLI release that is not one: the box's /cli/ would send no
        // machine anywhere real
        for bad in ["latest", "v0.15.26", "0.15", ""] {
            let mut m = a.manifest.clone();
            m.cli = Some(bad.into());
            fs::write(a.dir.join(MANIFEST), serde_json::to_vec(&m).unwrap()).unwrap();
            assert!(Release::at(&a.dir).unwrap_err().to_string().contains("no CLI release"), "{bad:?}");
        }
        fs::write(a.dir.join(MANIFEST), serde_json::to_vec(&a.manifest).unwrap()).unwrap();
        // a release outside releases/, or not named for its version
        let stray = release(&root.join("elsewhere"), "c3", "s1");
        fs::rename(&stray.dir, root.join("c3")).unwrap();
        assert!(Prefix::of(&Release::at(&root.join("c3")).unwrap()).is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
