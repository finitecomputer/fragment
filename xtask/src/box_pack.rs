//! `cargo xtask box pack --celld <path> --computer-image <ref@sha256:…> --door-image <ref@sha256:…> [--cli <version>] [--out <dir>] [--version <id>]`: a
//! self-hosted box's release (crates/box, release.rs), made from this
//! checkout: the directory `<out>/<version>/` and its tarball,
//! `<out>/fragment-box-<version>-linux-<arch>.tar.gz`, with its SHA-256
//! beside it (`.sha256`, as `sha256sum -c` reads it). A box unpacks the
//! tarball and runs it with no cargo, Node or checkout of its own.
//!
//! It holds:
//! - `bin/fragment-box`, built here (`--release`);
//! - `bin/celld`, the one `--celld` names: a celld built from
//!   github.com/finitecomputer/celld's default branch (`selfhost`) for
//!   this machine's architecture, whose `--version` it records, and which
//!   must open a box's own services beside public-only egress
//!   (`CELLD_EGRESS_SERVICES`), keep its computers across restarts
//!   (`CELLD_KEEP_CONTAINERS`: `selfhost` 7effe7121 on), and hold each
//!   awake computer through a restart of the placer in front of its
//!   engines (finitecomputer/celld#58 on);
//! - `bin/esbuild`, the one devstack's celld bundles with here
//!   (`devstack::celld::esbuild`), and `bin/openbao`, the pinned one;
//! - `cell/`: the release's build of the cell (`cargo xtask build`, its
//!   Wasm held to the budget), staged as the e2e stages it
//!   (`devstack::stage_project`), with the npm packages its entry imports
//!   and its computers' images left to the box (it names its own);
//! - `deploy/providers/`: the connection rows a box's config may name
//!   (`connections`; devstack::rows), as this checkout tested them;
//! - `release.json`: its manifest (version, commit, architecture, schema,
//!   celld, the agents' computer image and the SimpleX doors' image and
//!   their ids, the CLI release its people install, and every file's
//!   SHA-256).
//!
//! That CLI release is `--cli`, else the one finite.chat names as it is
//! packed (`x-fragment-cli`: production's, which CI published and
//! verified): the box's platform names it in turn, so its own `/cli/`
//! install sends each machine to that exact release, and a box never asks
//! finite.chat.
//!
//! The agents' image is not built here, nor on the box: `--computer-image`
//! names it, as CI built and published it for every architecture, by its
//! registry reference pinned to the digest of its multi-architecture index.
//! `--door-image` names the SimpleX doors' image the same way (images.yml's
//! `publish (door)`, its `door-image.json`). The box's engine pulls each
//! once, at its first start, and builds its root disk on its own host when
//! the release names the image's id (`Manifest::trusted_images`, which
//! `fragment-box activate` writes for the engine). That id, the config digest of the image for this
//! architecture, is read from the registry here, each document by its
//! digest and checked against it (`registry`): never copied by hand, and
//! another whenever the pinned image is.
//!
//! The version is the commit's (12 hex digits), `-dirty` after it when
//! the tree has changes, then 8 hex digits of what the release holds (its
//! files' SHA-256s, and the images it names), unless `--version` names one:
//! two packs of one commit with another celld, or another image, are two
//! releases, never one directory unpacked over the other on a box.
//!
//! Pack on the box's own distribution (Debian 13 for a Mac's Lima box) or
//! one with an older glibc, on its architecture: the binaries it builds
//! and copies link the glibc of the machine they were built on, and a box
//! with an older one refuses to run them ("GLIBC_2.x not found").

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use fragment_box::release::{self, Manifest, MANIFEST};
use fragment_devstack as devstack;

/// What `box pack` is asked for.
struct Args {
    celld: PathBuf,
    computer_image: String,
    door_image: String,
    /// The CLI release its people install: `--cli`, else finite.chat's.
    cli: Option<String>,
    out: PathBuf,
    version: Option<String>,
}

fn args(args: &[String]) -> Result<Args> {
    let usage = "usage: cargo xtask box pack --celld <path> --computer-image <ref@sha256:…> --door-image <ref@sha256:…> [--cli <version>] [--out <dir>] [--version <id>]";
    let Some(("pack", rest)) = args.split_first().map(|(c, r)| (c.as_str(), r)) else { bail!("{usage}") };
    let (mut celld, mut image, mut door, mut cli, mut out, mut version) = (None, None, None, None, None, None);
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().cloned().context(usage);
        match a.as_str() {
            "--celld" => celld = Some(PathBuf::from(value()?)),
            "--computer-image" => image = Some(value()?),
            "--door-image" => door = Some(value()?),
            "--cli" => cli = Some(value()?),
            "--out" => out = Some(PathBuf::from(value()?)),
            "--version" => version = Some(value()?),
            _ => bail!("{usage}"),
        }
    }
    let computer_image = image.context(usage)?;
    anyhow::ensure!(
        fragment_box::config::pinned_reference(&computer_image),
        "--computer-image is a registry reference pinned by its digest (`<name>@sha256:<64 hex>`), or an image the box's engine holds (`celld-image:<64 hex>`), not {computer_image:?}: a box builds no image"
    );
    // every release runs SimpleX doors (FIN-1289): one packed without would
    // take that way in away from a box that upgraded to it
    let door_image = door.context(usage)?;
    anyhow::ensure!(
        fragment_box::config::pinned_reference(&door_image),
        "--door-image is a registry reference pinned by its digest (`<name>@sha256:<64 hex>`: images.yml's door-image.json), or an image the box's engine holds (`celld-image:<64 hex>`), not {door_image:?}: a box builds no image"
    );
    if let Some(v) = cli.as_deref() {
        anyhow::ensure!(fragment_core::release::cli_version(v).is_some(), "--cli is a published CLI release, major.minor.patch, not {v:?}");
    }
    Ok(Args { celld: celld.context(usage)?, computer_image, door_image, cli, out: out.unwrap_or_else(|| devstack::repo_root().join("target/box")), version })
}

pub fn run(argv: &[String]) -> Result<()> {
    let a = args(argv)?;
    let root = devstack::repo_root();
    anyhow::ensure!(cfg!(target_os = "linux"), "a box's release is Linux's: pack it on the Linux machine of its architecture");
    let arch = std::env::consts::ARCH;
    let commit = git(&root, &["rev-parse", "HEAD"])?;
    let dirty = !git(&root, &["status", "--porcelain", "--untracked-files=no"])?.is_empty();
    if let Some(v) = &a.version {
        anyhow::ensure!(release::valid_version(v), "--version is a release id that starts with a letter or digit: 1 to {} of letters, digits, `.`, `_` and `-`, not {v:?}", fragment_core::release::ID_MAX_BYTES);
    }
    let celld_version = celld_version(&a.celld)?;
    // before any build: a pack while finite.chat names none stops here
    let cli = match a.cli.clone() {
        Some(v) => v,
        None => crate::cli_release::shipped().context("the CLI release the box's people install: name one with --cli <version>")?,
    };
    // the box runs it with public-only egress and its own services opened
    // (fragment_box::stack::egress_settings), keeping its computers across
    // restarts (`KEEP_VAR`), in its share of the machine's memory
    // (`MEMORY_VAR`, FIN-1237): a celld from before any is refused here,
    // not at the box's first start
    let sample = [
        (fragment_box::stack::PUBLIC_ONLY_VAR.to_string(), "1".to_string()),
        (fragment_box::stack::SERVICES_VAR.to_string(), "127.0.0.1:8792".to_string()),
        (fragment_box::stack::KEEP_VAR.to_string(), "1".to_string()),
        (fragment_box::stack::MEMORY_VAR.to_string(), fragment_box::stack::NODE_MIN_MIB.to_string()),
    ];
    fragment_box::stack::takes_box_settings(&a.celld, &sample)?;
    // the release's cell, its Wasm held to the budget, and the box's binary
    crate::build::cell()?;
    crate::run(devstack::outside_cargo("cargo").args(["build", "--release", "--locked", "-p", "fragment-box", "--manifest-path"]).arg(root.join("Cargo.toml")))?;
    // staged under a name of this run's, then named for what it holds
    fs::create_dir_all(&a.out)?;
    let dir = a.out.join(format!(".staging-{}", devstack::random_hex(6)));
    fs::create_dir_all(dir.join("bin"))?;
    install(&root.join("target/release/fragment-box"), &dir.join("bin/fragment-box"))?;
    install(&a.celld, &dir.join("bin/celld"))?;
    install(&devstack::celld::esbuild()?, &dir.join("bin/esbuild"))?;
    let openbao = devstack::openbao::locate(&root.join(devstack::TOOLS_DIR)).map_err(|e| anyhow::anyhow!("OpenBao: {e}"))?;
    install(&openbao, &dir.join("bin/openbao"))?;
    stage_cell(&root, &dir.join("cell"))?;
    // the connection rows a box's config may name (FIN-883), as this
    // checkout tested them: a row ships with the release that reads it
    copy_rows(&root.join(devstack::rows::DIR), &dir.join(devstack::rows::DIR))?;
    let schema = crate::deploy::schema_id(&devstack::read_config(&root.join("cell"))?)?;
    let mut files = BTreeMap::new();
    release::walk(&dir, &dir, &mut files)?;
    let version = match a.version {
        Some(v) => v,
        None => format!("{}{}-{}", &commit[..12], if dirty { "-dirty" } else { "" }, &contents_key(&files, &[&a.computer_image, &a.door_image], &cli)[..8]),
    };
    let mut trusted = trusted_images(&a.computer_image, arch)?;
    trusted.extend(trusted_images(&a.door_image, arch)?);
    let manifest = Manifest { version: version.clone(), commit, arch: arch.into(), schema, celld: celld_version, computer_image: Some(a.computer_image), door_image: Some(a.door_image), trusted_images: trusted, cli: Some(cli), files };
    fs::write(dir.join(MANIFEST), serde_json::to_string_pretty(&manifest)?)?;
    // named for its version: a pack of the same contents again replaces
    // its own copy here, under --out, and nothing else
    let staged = dir;
    let dir = a.out.join(&version);
    if dir.exists() {
        fs::remove_dir_all(&dir).with_context(|| format!("clear {}", dir.display()))?;
    }
    fs::rename(&staged, &dir).with_context(|| format!("move {} to {}", staged.display(), dir.display()))?;
    // read back as a box reads it
    release::Release::at(&dir)?.verify()?;
    let tarball = a.out.join(format!("fragment-box-{version}-linux-{arch}.tar.gz"));
    let sum = write_tarball(&dir, &version, &tarball)?;
    let name = tarball.file_name().and_then(|n| n.to_str()).context("the tarball's name")?;
    fs::write(a.out.join(format!("{name}.sha256")), format!("{sum}  {name}\n"))?;
    println!("box release {version} ({arch}, schema {}, {}): {} files; computers on {}", manifest.schema, manifest.celld, manifest.files.len(), manifest.computer_image.as_deref().unwrap_or_default());
    println!("  doors:     {}", manifest.door_image.as_deref().unwrap_or_default());
    println!("  cli:       {}", manifest.cli.as_deref().unwrap_or_default());
    println!("  trusted:   {}", if manifest.trusted_images.is_empty() { "none (the engine holds the images)".to_string() } else { manifest.trusted_images.join(", ") });
    println!("  directory: {}", dir.display());
    println!("  cell:      {}", dir.join("cell").display());
    println!("  tarball:   {} (sha256 {sum})", tarball.display());
    Ok(())
}

/// What the release names its engine's trust in (`Manifest::trusted_images`):
/// for a registry reference, the id of its image for this architecture,
/// read from the registry (`registry::image_id`); for an image the engine
/// holds already (`celld-image:`), none, its root disk built when it was
/// loaded.
fn trusted_images(image: &str, arch: &str) -> Result<Vec<String>> {
    if image.starts_with("celld-image:") {
        return Ok(vec![]);
    }
    let platform = match arch {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => bail!("no image platform for {other}"),
    };
    let pinned = registry::Pinned::parse(image)?;
    let id = registry::image_id(&pinned, &format!("https://{}", pinned.registry), platform).with_context(|| format!("the id of {image} for linux/{platform}"))?;
    Ok(vec![id])
}

/// Just enough of a registry's API (the OCI distribution spec) to read a
/// pinned image's id: each document fetched by its digest, its bytes
/// hashed and compared with it before anything is read from them, so a
/// registry, a proxy or a cache can't answer for another image.
mod registry {
    use anyhow::{bail, Context, Result};
    use sha2::Digest as _;

    /// A document at most: an index or a manifest is a few KB.
    const DOCUMENT_BYTES_MAX: u64 = 4 << 20;
    /// A token's answer at most.
    const TOKEN_BYTES_MAX: u64 = 64 << 10;
    /// What an index's entry may be to be taken, as sandcastle takes it
    /// (its rootfs manifest.rs `MANIFEST_TYPES`, `select`): the first
    /// image manifest of the platform, others (an attestation) passed by.
    const MANIFEST_TYPES: [&str; 2] = ["application/vnd.oci.image.manifest.v1+json", "application/vnd.docker.distribution.manifest.v2+json"];

    /// Whether `url` may be asked: https, or plain http on loopback alone
    /// (a test's registry). A token, a document or a redirect never goes
    /// out in the clear.
    fn safe(url: &reqwest::Url) -> bool {
        url.scheme() == "https" || (url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")))
    }
    const ACCEPT: &str = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";

    /// `<registry>/<repository>@sha256:<64 hex>`.
    pub struct Pinned {
        pub registry: String,
        pub repository: String,
        pub digest: String,
    }

    impl Pinned {
        pub fn parse(reference: &str) -> Result<Pinned> {
            let (name, hex) = reference.rsplit_once("@sha256:").with_context(|| format!("{reference} is not pinned by its digest"))?;
            let digest = format!("sha256:{hex}");
            anyhow::ensure!(fragment_box::release::valid_image_id(&digest), "{reference}: its digest is no sha256 of 64 hex digits");
            let (registry, repository) = name.split_once('/').with_context(|| format!("{reference} names no registry"))?;
            // as Docker reads a name: its first part is a registry's when it has a dot or a port
            anyhow::ensure!(registry.contains('.') || registry.contains(':'), "{reference} names no registry host (`<host>/<repository>@sha256:…`)");
            anyhow::ensure!(!repository.is_empty() && repository.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-/".contains(&b)), "{reference}: {repository:?} is no repository name");
            Ok(Pinned { registry: registry.into(), repository: repository.into(), digest })
        }
    }

    /// The id (its config's digest) of `pinned`'s image for
    /// `linux/<arch>`, read from the registry at `base`: the index its
    /// digest names, that platform's manifest in it, and the manifest's
    /// config. A single image's manifest is taken when its config says
    /// that platform.
    pub fn image_id(pinned: &Pinned, base: &str, arch: &str) -> Result<String> {
        let redirects = reqwest::redirect::Policy::custom(|a| if a.previous().len() >= 5 || !safe(a.url()) { a.stop() } else { a.follow() });
        let http = reqwest::blocking::Client::builder().timeout(std::time::Duration::from_secs(60)).redirect(redirects).build()?;
        let mut client = Client { http, base: base.trim_end_matches('/').into(), repository: pinned.repository.clone(), token: None };
        anyhow::ensure!(reqwest::Url::parse(&client.base).is_ok_and(|u| safe(&u)), "{base}: a registry is asked over https");
        let top = client.document("manifests", &pinned.digest)?;
        let manifest = match top.get("manifests").and_then(|m| m.as_array()) {
            Some(listed) => {
                let entry = listed.iter().find(|m| m["mediaType"].as_str().is_some_and(|t| MANIFEST_TYPES.contains(&t)) && m["platform"]["os"] == "linux" && m["platform"]["architecture"] == arch);
                let Some(entry) = entry else { bail!("its index lists no linux/{arch} image") };
                let digest = entry["digest"].as_str().with_context(|| format!("its index's linux/{arch} entry names no digest"))?;
                client.document("manifests", digest)?
            }
            None => {
                let config = top["config"]["digest"].as_str().context("its manifest names no config")?;
                let c = client.document("blobs", config)?;
                anyhow::ensure!(c["os"] == "linux" && c["architecture"] == arch, "it is one image, for {}/{}, not linux/{arch}", c["os"], c["architecture"]);
                top
            }
        };
        let id = manifest["config"]["digest"].as_str().context("its manifest names no config")?;
        anyhow::ensure!(fragment_box::release::valid_image_id(id), "its config's digest {id:?} is no sha256 of 64 hex digits");
        Ok(id.to_string())
    }

    struct Client {
        http: reqwest::blocking::Client,
        base: String,
        repository: String,
        token: Option<String>,
    }

    impl Client {
        /// The JSON document `kind` (`manifests`, `blobs`) at `digest`,
        /// its bytes that digest's; an anonymous token fetched when the
        /// registry asks for one (its `WWW-Authenticate`).
        fn document(&mut self, kind: &str, digest: &str) -> Result<serde_json::Value> {
            anyhow::ensure!(fragment_box::release::valid_image_id(digest), "{digest:?} is no sha256 digest");
            let url = format!("{}/v2/{}/{kind}/{digest}", self.base, self.repository);
            let mut res = self.get(&url)?;
            if res.status() == reqwest::StatusCode::UNAUTHORIZED && self.token.is_none() {
                let challenge = res.headers().get(reqwest::header::WWW_AUTHENTICATE).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
                self.token = Some(self.anonymous_token(&challenge)?);
                res = self.get(&url)?;
            }
            anyhow::ensure!(res.status().is_success(), "GET {url}: {}", res.status());
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut std::io::Read::take(res, DOCUMENT_BYTES_MAX + 1), &mut bytes)?;
            anyhow::ensure!(bytes.len() as u64 <= DOCUMENT_BYTES_MAX, "{url}: past {DOCUMENT_BYTES_MAX} bytes");
            let got = format!("sha256:{:x}", sha2::Sha256::digest(&bytes));
            anyhow::ensure!(got == digest, "{url} answered bytes whose digest is {got}, not {digest}");
            serde_json::from_slice(&bytes).with_context(|| format!("{url} is no JSON"))
        }

        fn get(&self, url: &str) -> Result<reqwest::blocking::Response> {
            let mut req = self.http.get(url).header(reqwest::header::ACCEPT, ACCEPT);
            if let Some(t) = &self.token {
                req = req.bearer_auth(t);
            }
            req.send().with_context(|| format!("GET {url}"))
        }

        /// `Bearer realm="…",service="…",scope="…"`: the realm asked, with
        /// its service and scope, for a token no credentials need.
        fn anonymous_token(&self, challenge: &str) -> Result<String> {
            let params = challenge.strip_prefix("Bearer ").with_context(|| format!("the registry asks for {challenge:?}, not a bearer token: is the image public?"))?;
            let field = |name: &str| params.split(',').find_map(|p| p.trim().strip_prefix(&format!("{name}=\"")).and_then(|v| v.strip_suffix('"')).map(str::to_string));
            let realm = field("realm").context("its challenge names no realm")?;
            anyhow::ensure!(reqwest::Url::parse(&realm).is_ok_and(|u| safe(&u)), "the registry's token is asked of {realm}, not over https");
            let mut req = self.http.get(&realm);
            for name in ["service", "scope"] {
                if let Some(v) = field(name) {
                    req = req.query(&[(name, v)]);
                }
            }
            let res = req.send().with_context(|| format!("GET {realm}"))?;
            anyhow::ensure!(res.status().is_success(), "the registry's token ({realm}): {}: is the image public?", res.status());
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut std::io::Read::take(res, TOKEN_BYTES_MAX + 1), &mut bytes)?;
            anyhow::ensure!(bytes.len() as u64 <= TOKEN_BYTES_MAX, "the registry's token: past {TOKEN_BYTES_MAX} bytes");
            let v: serde_json::Value = serde_json::from_slice(&bytes).context("the registry's token")?;
            v["token"].as_str().or_else(|| v["access_token"].as_str()).map(str::to_string).context("the registry answered no token")
        }
    }
}

/// The SHA-256 of a release's files as its manifest lists them (each path
/// and its SHA-256, in order): what it holds, in hex.
fn contents_key(files: &BTreeMap<String, String>, images: &[&str], cli: &str) -> String {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    // the images (the agents', the doors') and CLI release it names, which
    // no file holds: one commit packed again with another is another
    // release, never one unpacked over it
    for image in images {
        hasher.update(image.as_bytes());
        hasher.update(b"\n");
    }
    hasher.update(cli.as_bytes());
    hasher.update(b"\n");
    for (path, sum) in files {
        hasher.update(path.as_bytes());
        hasher.update(b"\0");
        hasher.update(sum.as_bytes());
        hasher.update(b"\n");
    }
    format!("{:x}", hasher.finalize())
}

/// `git <args>` in the repo, its output trimmed.
fn git(root: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git").args(args).current_dir(root).output().context("run git")?;
    anyhow::ensure!(out.status.success(), "git {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    Ok(String::from_utf8(out.stdout)?.trim().to_string())
}

/// What a celld says of itself: `celld <version> (V8 <version>)`.
fn celld_version(celld: &Path) -> Result<String> {
    let out = Command::new(celld).arg("--version").output().with_context(|| format!("run {} --version", celld.display()))?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    anyhow::ensure!(out.status.success() && said.starts_with("celld "), "{} is no celld: --version said {said:?}", celld.display());
    Ok(said)
}

/// `from`, copied to `to`, executable.
fn install(from: &Path, to: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::copy(from, to).with_context(|| format!("copy {} to {}", from.display(), to.display()))?;
    fs::set_permissions(to, fs::Permissions::from_mode(0o755))?;
    Ok(())
}

/// The cell, staged at `to` as the e2e stages it (its release build, its
/// configs less `build`, its shim), less what the box names itself: the
/// computers' images and the SimpleX doors' (the release's pinned ones,
/// `Manifest::computer_image` and `door_image`), each container class kept
/// with none, which the box fills (fragment_box::stack::plan), or drops. Beside it, the npm
/// packages its entry imports (`npm_closure`), which celld's esbuild finds
/// above the entry.
fn stage_cell(root: &Path, to: &Path) -> Result<PathBuf> {
    let cell = devstack::stage_project(to)?;
    let path = cell.join("wrangler.jsonc");
    let mut config: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path)?)?;
    let containers = config["containers"].as_array_mut().context("the cell's config names its containers")?;
    for class in [devstack::COMPUTER_CLASS, devstack::DOOR_CLASS] {
        let container = containers.iter_mut().find(|c| c["class_name"] == class).with_context(|| format!("the cell's config has the {class} class"))?;
        container["images"] = serde_json::json!({});
    }
    fs::write(&path, serde_json::to_string_pretty(&config)?)?;
    for (package, dir) in npm_closure(root)? {
        copy_dir(&dir, &cell.join("node_modules").join(&package))?;
    }
    Ok(cell)
}

/// The npm packages the cell's entry imports, and theirs, each by its name
/// and the directory it is installed in: package.json's `dependencies`
/// (its devDependencies build, and stay out), and each of theirs, found as
/// Node finds them (`resolve`). The release holds them flat, under their
/// names, so one name in two places is refused.
fn npm_closure(root: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let deps = |dir: &Path| -> Result<Vec<String>> {
        let path = dir.join("package.json");
        let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?)?;
        Ok(v["dependencies"].as_object().map(|d| d.keys().cloned().collect()).unwrap_or_default())
    };
    let root = fs::canonicalize(root).with_context(|| format!("resolve {}", root.display()))?;
    let mut found: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut next: Vec<(String, PathBuf)> = deps(&root)?.into_iter().map(|p| (p, root.clone())).collect();
    // bounded: each package is taken once, and node_modules is finite
    while let Some((p, from)) = next.pop() {
        anyhow::ensure!(!p.contains("..") && !p.starts_with('/'), "an npm package's name: {p:?}");
        let dir = resolve(&root, &from, &p)?;
        match found.get(&p) {
            Some(had) if *had == dir => continue,
            Some(had) => bail!("{p} is installed twice, at {} and {}, and a release holds one", had.display(), dir.display()),
            None => {}
        }
        next.extend(deps(&dir)?.into_iter().map(|d| (d, dir.clone())));
        found.insert(p, dir);
    }
    Ok(found)
}

/// Where `package` is installed for the package in `from`, as Node finds
/// it: the nearest `node_modules/<package>` in `from` or above it, by its
/// real path, within `root`. npm's flat node_modules has it at the top;
/// pnpm's has a package's dependencies beside it, in node_modules/.pnpm,
/// and only package.json's own at the top.
fn resolve(root: &Path, from: &Path, package: &str) -> Result<PathBuf> {
    // bounded: `from`'s ancestors, up to the root
    for at in from.ancestors().take_while(|at| at.starts_with(root)) {
        let candidate = at.join("node_modules").join(package);
        if candidate.join("package.json").is_file() {
            let dir = fs::canonicalize(&candidate).with_context(|| format!("resolve {}", candidate.display()))?;
            anyhow::ensure!(dir.starts_with(root), "{} leads out of {}, to {}", candidate.display(), root.display(), dir.display());
            return Ok(dir);
        }
    }
    bail!("no {package} for {} in node_modules (the pinned pnpm installs it: cargo xtask check)", from.display())
}

/// A directory copied whole; a link in it is refused (a release holds
/// files and directories alone: release.rs `walk`).
fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from).with_context(|| format!("read {}", from.display()))? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &target)?;
        } else {
            bail!("{} is neither a file nor a directory", entry.path().display());
        }
    }
    Ok(())
}

/// The connection rows (`<name>.jsonc`) of `from`, copied to `to`: the
/// rows alone, never the directory's notes.
fn copy_rows(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from).with_context(|| format!("read {}", from.display()))? {
        let entry = entry?;
        if entry.file_type()?.is_file() && entry.file_name().to_string_lossy().ends_with(".jsonc") {
            fs::copy(entry.path(), to.join(entry.file_name()))?;
        }
    }
    Ok(())
}

/// `dir`, as `<version>/…`, into a gzipped tarball at `to`: its SHA-256.
fn write_tarball(dir: &Path, version: &str, to: &Path) -> Result<String> {
    use sha2::Digest as _;
    {
        let file = fs::File::create(to).with_context(|| format!("create {}", to.display()))?;
        let gz = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut tar = tar::Builder::new(gz);
        tar.follow_symlinks(false);
        tar.append_dir_all(version, dir)?;
        tar.into_inner()?.finish()?.sync_all()?;
    }
    let mut hasher = sha2::Sha256::new();
    std::io::copy(&mut fs::File::open(to)?, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: a release names its agents' image and its doors' image, each
    /// pinned by its digest, or is not packed: a box builds nothing and
    /// trusts no moving tag.
    #[test]
    fn a_release_names_a_pinned_image() {
        let argv = |image: &str| -> Vec<String> {
            let door = format!("ghcr.io/finitecomputer/fragment-door@sha256:{}", "b".repeat(64));
            ["pack", "--celld", "/x/celld", "--computer-image", image, "--door-image", &door].iter().map(|s| s.to_string()).collect()
        };
        let pinned = format!("ghcr.io/finitecomputer/fragment-hermes@sha256:{}", "a".repeat(64));
        assert_eq!(args(&argv(&pinned)).unwrap().computer_image, pinned);
        for bad in ["ghcr.io/finitecomputer/fragment-hermes:latest", "ghcr.io/finitecomputer/fragment-hermes@sha256:abc", ""] {
            assert!(args(&argv(bad)).is_err(), "taken: {bad:?}");
        }
        let without: Vec<String> = ["pack", "--celld", "/x/celld"].iter().map(|s| s.to_string()).collect();
        assert!(args(&without).err().expect("refused").to_string().contains("--computer-image"));
        // and the doors' image, as pinned, or none is packed
        let door = format!("ghcr.io/finitecomputer/fragment-door@sha256:{}", "b".repeat(64));
        assert_eq!(args(&argv(&pinned)).unwrap().door_image, door);
        let doorless: Vec<String> = argv(&pinned).into_iter().take(5).collect();
        assert!(args(&doorless).err().expect("refused").to_string().contains("--door-image"));
        for bad in ["ghcr.io/finitecomputer/fragment-door:latest", "images/simplex-door/Dockerfile", ""] {
            let a: Vec<String> = [doorless.clone(), vec!["--door-image".into(), bad.into()]].concat();
            assert!(args(&a).err().unwrap_or_else(|| panic!("taken: {bad:?}")).to_string().contains("--door-image"), "{bad:?}");
        }
        // the CLI release: finite.chat's unless named, and named only exactly
        assert_eq!(args(&argv(&pinned)).unwrap().cli, None);
        let with_cli = |v: &str| args(&[argv(&pinned), vec!["--cli".into(), v.into()]].concat());
        assert_eq!(with_cli("0.15.26").unwrap().cli.as_deref(), Some("0.15.26"));
        for bad in ["latest", "v0.15.26", "0.15", ""] {
            assert!(with_cli(bad).is_err(), "taken: {bad:?}");
        }
    }

    /// Goal: a release's name follows what it holds: a file changed (a
    /// celld swapped) is another release; the same files, the same name.
    #[test]
    fn a_release_is_named_for_what_it_holds() {
        let files: BTreeMap<String, String> = [("bin/celld".to_string(), "a".repeat(64)), ("cell/entry.mjs".to_string(), "b".repeat(64))].into();
        let mut other = files.clone();
        other.insert("bin/celld".into(), "c".repeat(64));
        let image = format!("ghcr.io/o/hermes@sha256:{}", "d".repeat(64));
        let door = format!("ghcr.io/o/door@sha256:{}", "f".repeat(64));
        let key = |files: &BTreeMap<String, String>, image: &str| contents_key(files, &[image, &door], "0.15.26");
        assert_eq!(key(&files, &image), key(&files.clone(), &image));
        assert_ne!(key(&files, &image), key(&other, &image));
        // the same files naming another image, another doors' image, or
        // another CLI release: another release
        assert_ne!(key(&files, &image), key(&files, &image.replace('d', "e")));
        assert_ne!(key(&files, &image), contents_key(&files, &[&image, &door.replace('f', "e")], "0.15.26"));
        assert_ne!(key(&files, &image), contents_key(&files, &[&image, &door], "0.15.27"));
        assert_eq!(key(&files, &image).len(), 64);
    }

    /// Goal: the npm packages a release carries are the cell's
    /// dependencies and theirs, never its devDependencies (wrangler,
    /// esbuild), each from where the repo's node_modules has it. Method:
    /// the repo's own node_modules, as the pinned pnpm installed it; the
    /// Sandbox SDK's own dependencies are below it, not at the top.
    #[test]
    fn the_cell_carries_its_dependencies_alone() {
        let root = devstack::repo_root();
        assert!(root.join("node_modules/@cloudflare/sandbox").is_dir(), "no node_modules: the pinned pnpm installs it (cargo xtask check)");
        let found = npm_closure(&root).unwrap();
        let sandbox = found.get("@cloudflare/sandbox").unwrap_or_else(|| panic!("{found:?}"));
        let manifest: serde_json::Value = serde_json::from_str(&fs::read_to_string(sandbox.join("package.json")).unwrap()).unwrap();
        let theirs = manifest["dependencies"].as_object().expect("the Sandbox SDK has dependencies");
        assert!(!theirs.is_empty() && theirs.keys().all(|d| found.contains_key(d)), "its dependencies {theirs:?} in {found:?}");
        assert!(!found.contains_key("wrangler") && !found.contains_key("esbuild"), "{found:?}");
        for (name, dir) in &found {
            let manifest: serde_json::Value = serde_json::from_str(&fs::read_to_string(dir.join("package.json")).unwrap()).unwrap();
            assert_eq!(manifest["name"], serde_json::json!(name), "{}", dir.display());
            // what stage_cell copies of it: files and directories alone,
            // as copy_dir takes them (pnpm's links are beside a package)
            let to = std::env::temp_dir().join(format!("xtask-box-pack-copy-{}", devstack::random_hex(6)));
            copy_dir(dir, &to).unwrap_or_else(|e| panic!("{name} copies: {e:#}"));
            fs::remove_dir_all(&to).unwrap();
        }
    }

    /// A node_modules of `layout`'s shape under a fresh directory: the
    /// root's package.json depends on `a`, `a` on `b`; `c` is a
    /// devDependency. `pnpm`: each package's directory in .pnpm, `a` linked
    /// at the top and `b` beside `a` alone. `npm`: every package at the top.
    fn modules(layout: &str) -> PathBuf {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("xtask-box-pack-{layout}-{}", devstack::random_hex(6)));
        let package = |dir: &Path, name: &str, deps: &[&str]| {
            fs::create_dir_all(dir).unwrap();
            let deps: serde_json::Map<String, serde_json::Value> = deps.iter().map(|d| (d.to_string(), "1.0.0".into())).collect();
            fs::write(dir.join("package.json"), serde_json::json!({ "name": name, "dependencies": deps }).to_string()).unwrap();
        };
        package(&root, "repo", &["a"]);
        fs::write(root.join("package.json"), r#"{"dependencies":{"a":"1.0.0"},"devDependencies":{"c":"1.0.0"}}"#).unwrap();
        let top = root.join("node_modules");
        match layout {
            "pnpm" => {
                let store = top.join(".pnpm");
                package(&store.join("a@1.0.0/node_modules/a"), "a", &["b"]);
                package(&store.join("b@1.0.0/node_modules/b"), "b", &[]);
                package(&store.join("c@1.0.0/node_modules/c"), "c", &[]);
                symlink("../../b@1.0.0/node_modules/b", store.join("a@1.0.0/node_modules/b")).unwrap();
                symlink(".pnpm/a@1.0.0/node_modules/a", top.join("a")).unwrap();
                symlink(".pnpm/c@1.0.0/node_modules/c", top.join("c")).unwrap();
            }
            _ => {
                package(&top.join("a"), "a", &["b"]);
                package(&top.join("b"), "b", &[]);
                package(&top.join("c"), "c", &[]);
            }
        }
        root
    }

    /// Valid: in pnpm's node_modules and in npm's, the closure is the
    /// dependencies and theirs, each from its own directory; the
    /// devDependency stays out. Invalid: a dependency nowhere installed,
    /// one name installed in two places, a link out of the root.
    #[test]
    fn the_closure_finds_each_dependency_where_node_would() {
        for layout in ["pnpm", "npm"] {
            let root = modules(layout);
            let real = fs::canonicalize(&root).unwrap();
            let found = npm_closure(&root).unwrap();
            let want = |a: &str, b: &str| BTreeMap::from([("a".to_string(), real.join(a)), ("b".to_string(), real.join(b))]);
            match layout {
                "pnpm" => assert_eq!(found, want("node_modules/.pnpm/a@1.0.0/node_modules/a", "node_modules/.pnpm/b@1.0.0/node_modules/b")),
                _ => assert_eq!(found, want("node_modules/a", "node_modules/b")),
            }
            fs::remove_dir_all(&root).unwrap();
        }

        let root = modules("npm");
        fs::remove_dir_all(root.join("node_modules/b")).unwrap();
        assert!(format!("{:#}", npm_closure(&root).unwrap_err()).contains("no b for"));
        fs::remove_dir_all(&root).unwrap();

        let root = modules("npm");
        let nested = root.join("node_modules/a/node_modules/b");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("package.json"), r#"{"name":"b"}"#).unwrap();
        fs::write(root.join("package.json"), r#"{"dependencies":{"a":"1.0.0","b":"1.0.0"}}"#).unwrap();
        assert!(format!("{:#}", npm_closure(&root).unwrap_err()).contains("installed twice"));
        fs::remove_dir_all(&root).unwrap();

        let root = modules("npm");
        let outside = std::env::temp_dir().join(format!("xtask-box-pack-outside-{}", devstack::random_hex(6)));
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("package.json"), r#"{"name":"b"}"#).unwrap();
        fs::remove_dir_all(root.join("node_modules/b")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("node_modules/b")).unwrap();
        assert!(format!("{:#}", npm_closure(&root).unwrap_err()).contains("leads out of"));
        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&outside).unwrap();
    }

    /// A registry over plain HTTP on loopback serving `docs` (its path,
    /// its bytes), which asks for the token `token` first, as ghcr.io asks
    /// for an anonymous one.
    fn fake_registry(docs: Vec<(String, Vec<u8>)>, token: &'static str) -> String {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let realm = format!("{base}/token");
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { break };
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
                    head.push(b[0]);
                }
                let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
                let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                let authed = head.lines().any(|l| l.trim() == format!("authorization: bearer {token}"));
                let (status, extra, body) = if path.starts_with("/token?") && path.contains("service=fake") {
                    ("200 OK", String::new(), format!(r#"{{"token":"{token}"}}"#).into_bytes())
                } else if !authed {
                    ("401 Unauthorized", format!("WWW-Authenticate: Bearer realm=\"{realm}\",service=\"fake\",scope=\"repository:o/hermes:pull\"\r\n"), vec![])
                } else if let Some((_, b)) = docs.iter().find(|(p, _)| *p == path) {
                    ("200 OK", String::new(), b.clone())
                } else {
                    ("404 Not Found", String::new(), vec![])
                };
                let _ = write!(s, "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(&body);
            }
        });
        base
    }

    fn digest(bytes: &[u8]) -> String {
        use sha2::Digest as _;
        format!("sha256:{:x}", sha2::Sha256::digest(bytes))
    }

    /// Goal: a release's trusted image is its image's id for its own
    /// architecture, read from the registry by digest: the index the
    /// reference pins, that platform's manifest, its config. Valid: each
    /// architecture's id, through the registry's token. Invalid: an index
    /// without the architecture; bytes that are not the digest asked (a
    /// registry or cache answering for another image); a single image of
    /// another platform; a reference not pinned to a registry. An image
    /// the engine holds names none.
    #[test]
    fn a_releases_trusted_image_is_read_from_its_pinned_index() {
        let config = |arch: &str| format!(r#"{{"os":"linux","architecture":"{arch}","rootfs":{{"type":"layers","diff_ids":[]}}}}"#).into_bytes();
        let (c_amd, c_arm) = (config("amd64"), config("arm64"));
        let manifest = |c: &[u8]| format!(r#"{{"schemaVersion":2,"mediaType":"application/vnd.docker.distribution.manifest.v2+json","config":{{"mediaType":"application/vnd.docker.container.image.v1+json","size":{},"digest":"{}"}},"layers":[]}}"#, c.len(), digest(c)).into_bytes();
        let (m_amd, m_arm) = (manifest(&c_amd), manifest(&c_arm));
        // as sandcastle takes an entry: the first image manifest of the
        // platform; an attestation's (another type) and a later one passed by
        let entry = |t: &str, d: &str, arch: &str| format!(r#"{{"mediaType":"{t}","digest":"{d}","platform":{{"os":"linux","architecture":"{arch}"}}}}"#);
        let (m2, oci, att) = ("application/vnd.docker.distribution.manifest.v2+json", "application/vnd.oci.image.manifest.v1+json", "application/vnd.in-toto+json");
        let index = format!(
            r#"{{"schemaVersion":2,"mediaType":"application/vnd.docker.distribution.manifest.list.v2+json","manifests":[{},{},{},{}]}}"#,
            entry(att, &digest(b"an attestation"), "arm64"),
            entry(m2, &digest(&m_amd), "amd64"),
            entry(oci, &digest(&m_arm), "arm64"),
            entry(m2, &digest(b"a later amd64"), "amd64"),
        )
        .into_bytes();
        let at = |kind: &str, b: &[u8]| (format!("/v2/o/hermes/{kind}/{}", digest(b)), b.to_vec());
        let forged = digest(b"another image's index");
        let docs = vec![at("manifests", &index), at("manifests", &m_amd), at("manifests", &m_arm), at("blobs", &c_amd), (format!("/v2/o/hermes/manifests/{forged}"), index.clone())];
        let base = fake_registry(docs, "t0k");
        let pinned = |d: &str| registry::Pinned::parse(&format!("registry.example:5000/o/hermes@{d}")).unwrap();
        assert_eq!(registry::image_id(&pinned(&digest(&index)), &base, "arm64").unwrap(), digest(&c_arm));
        assert_eq!(registry::image_id(&pinned(&digest(&index)), &base, "amd64").unwrap(), digest(&c_amd));
        let e = format!("{:#}", registry::image_id(&pinned(&digest(&index)), &base, "riscv64").unwrap_err());
        assert!(e.contains("lists no linux/riscv64"), "{e}");
        let e = format!("{:#}", registry::image_id(&pinned(&forged), &base, "arm64").unwrap_err());
        assert!(e.contains("not ") && e.contains(&forged), "a document is its digest's or nothing: {e}");
        // one image, pinned by its manifest: its config says its platform
        assert_eq!(registry::image_id(&pinned(&digest(&m_amd)), &base, "amd64").unwrap(), digest(&c_amd));
        let e = format!("{:#}", registry::image_id(&pinned(&digest(&m_amd)), &base, "arm64").unwrap_err());
        assert!(e.contains("not linux/arm64"), "{e}");
        // names a box can't read an id from
        let hex = "a".repeat(64);
        for bad in [format!("fragment-hermes@sha256:{hex}"), "ghcr.io/o/hermes:latest".to_string(), format!("ghcr.io/o/hermes@sha256:{}", &hex[..63]), format!("ghcr.io/O/Hermes@sha256:{hex}")] {
            assert!(registry::Pinned::parse(&bad).is_err(), "{bad}");
        }
        assert_eq!(trusted_images(&format!("celld-image:{hex}"), "aarch64").unwrap(), Vec::<String>::new());
    }
}
