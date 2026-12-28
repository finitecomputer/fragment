//! The local stack: one `wrangler dev` process serving the platform Worker
//! (`cell/`), its variables rendered into its `.dev.vars` and its secrets
//! seeded into wrangler's local Secrets Store, bound by name as a deploy
//! binds them (store.rs); or one `celld dev` process (celld.rs;
//! docs/self-host.md, seam 1), its secrets bound by name the same way and
//! read by celld from the node's secrets backend: a file of their values
//! (`Secrets::Vars`) or OpenBao (openbao.rs, `Secrets::OpenBao`). `xtask
//! dev` runs it in the foreground; the e2e starts, crashes, and restarts it;
//! a self-hosted box (crates/box) runs it from a release, outside any
//! checkout, its project and state in the box's own directory.

use std::fs;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

pub mod blood;
mod blood_release;
pub mod built;
pub mod celld;
pub mod codestore;
pub mod containers;
mod framing;
mod front;
pub mod models;
pub mod node;
mod node_release;
pub mod openbao;
mod openbao_release;
pub mod pnpm;
mod pnpm_release;
pub mod public_inbox;
pub mod rows;
pub mod scenario;
pub mod shm;
pub mod signals;
pub mod store;
mod tree;
pub mod watch;

/// A node must announce "ready" within this: wrangler builds the computer
/// images first (a cold build of the stub compiles its bridge in Docker).
pub const READY_TIMEOUT: Duration = Duration::from_secs(900);
/// A graceful stop must finish within this.
pub const STOP_TIMEOUT: Duration = Duration::from_secs(60);

/// The wrangler the repo pins (package.json; the pinned pnpm installs
/// it). Moving it re-checks what containers.rs leans on in it
/// and its workerd (docs/technical-debt-ledger.md).
pub const WRANGLER_VERSION: &str = "4.145.0";
/// The pinned Node and pnpm, unpacked (node.rs, pnpm.rs), under the repo
/// root.
pub const TOOLS_DIR: &str = "target/tools";
/// The caches every JavaScript process keeps, under the repo root:
/// `XDG_CACHE_HOME` (miniflare's Chrome for Testing, in `.wrangler/chrome`),
/// wrangler's own (`wrangler/`), npm's (`npm/`, for `npm audit`) and
/// pnpm audit's (`pnpm/`). Not pnpm's store, nor the metadata its install
/// checks the lockfile against: every checkout of the machine shares those
/// (pnpm.rs).
pub const CACHE_DIR: &str = "target/cache";

/// What a branch deployment's name may be (`cargo xtask deploy --branch`,
/// and the hosted e2e's): the wire contract's, which the cell checks its
/// mark (`--<branch>`) against as it starts, and whose length every
/// deployment's room for labels allows for
/// (`fragment_proto::limits::LABEL_ROOM_MIN_BYTES`).
pub use fragment_proto::valid_branch;

/// The repo this process works in, found as it runs. Cargo takes a crate
/// as built wherever its checkout sits, so a target directory kept from
/// another checkout (cloned into a new worktree, restored at another
/// mount, shared by two checkouts) holds this crate with that checkout's
/// path compiled in, and the xtask linked with it checked, built and
/// deployed that checkout from this one (xtask/src/built_paths.rs keeps
/// such paths out of the workspace). So, in order:
/// - the checkout cargo says it runs this process for: `cargo run` and
///   `cargo test` set `CARGO_MANIFEST_DIR` to the package's folder as it
///   is now, and what they start inherits it (the e2e, from xtask);
/// - the checkout whose `target/` holds this executable, for one run by
///   hand, which cargo tells nothing;
/// - the checkout this crate was built in, for a binary run from outside
///   any checkout, as before.
pub fn repo_root() -> PathBuf {
    let told = std::env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from);
    let executable = std::env::current_exe().ok();
    let built = Path::new(env!("CARGO_MANIFEST_DIR"));
    let found = [told.as_deref(), executable.as_deref(), Some(built)].into_iter().flatten().find_map(checkout_above);
    found.expect("a fragment checkout holds this process: run it through cargo, or from a checkout's target directory")
}

/// The checkout `path` is in: the nearest folder at or above it that
/// holds this crate where the repo does.
fn checkout_above(path: &Path) -> Option<PathBuf> {
    path.ancestors().find(|dir| dir.join("crates/devstack/Cargo.toml").is_file()).map(Path::to_path_buf)
}

pub fn cell_dir() -> PathBuf {
    repo_root().join("cell")
}

/// Our Hermes image as a node's config names a computer image, built from
/// the tree: from the repo's root, since it carries the fragment CLI
/// (docs/computers.md, "Skills and the CLI in our Hermes image"). The
/// hermes lane's, and `cargo xtask dev --real-agent`'s.
pub fn hermes_image() -> serde_json::Value {
    let root = repo_root();
    serde_json::json!({ "dockerfile": root.join("images/hermes/Dockerfile"), "build_context": root })
}

/// `text` (JSONC: JSON with `//` comments) as JSON.
pub fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut in_string, mut escaped) = (false, false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match (escaped, c) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => in_string = false,
                _ => {}
            }
        } else if c == '"' {
            in_string = true;
            out.push(c);
        } else if c == '/' && chars.peek() == Some(&'/') {
            // to the end of the line, which stays
            for c in chars.by_ref() {
                if c == '\n' {
                    out.push('\n');
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A project's wrangler config, parsed.
pub fn read_config(project: &Path) -> Result<serde_json::Value> {
    read_jsonc(&project.join("wrangler.jsonc"))
}

/// A JSONC file, parsed.
fn read_jsonc(path: &Path) -> Result<serde_json::Value> {
    let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    serde_json::from_str(&strip_comments(&text)).with_context(|| format!("parse {}", path.display()))
}

/// The admin Worker's config, beside the cell's in its project
/// (cell/src/admin.rs).
pub const ADMIN_CONFIG: &str = "wrangler.admin.jsonc";
/// The cell's binding to the admin Worker (cell/wrangler.jsonc `services`).
pub const ADMIN_BINDING: &str = "ADMIN";
/// The disks' cleaner Worker's config, beside the cell's (cell/src/cleaner.rs).
pub const CLEANER_CONFIG: &str = "wrangler.cleaner.jsonc";
/// The cell's binding to the cleaner Worker.
pub const CLEANER_BINDING: &str = "CLEANER";
/// The Workers beside the cell, by the cell's bindings to them, in its
/// config's order: its only services.
const SERVICES: [&str; 2] = [ADMIN_BINDING, CLEANER_BINDING];
/// The cell's bucket the cleaner binds: its blobs', where its disks are.
const CLEANER_BUCKET: &str = "BLOBS";

/// The project's admin Worker's config (`ADMIN_CONFIG`), parsed.
pub fn read_admin_config(project: &Path) -> Result<serde_json::Value> {
    read_jsonc(&project.join(ADMIN_CONFIG))
}

/// The project's cleaner Worker's config (`CLEANER_CONFIG`), parsed.
pub fn read_cleaner_config(project: &Path) -> Result<serde_json::Value> {
    read_jsonc(&project.join(CLEANER_CONFIG))
}

/// The cell's binding `binding` (one of `SERVICES`) names the Worker
/// `name`: the cell binds exactly those Workers, so a config out of that
/// shape is refused, never guessed at.
fn bind_service(cell: &mut serde_json::Value, binding: &str, name: &str) -> Result<()> {
    let services = cell["services"].as_array_mut().context("the cell's config binds the Workers beside it (`services`)")?;
    let bound: Vec<&str> = services.iter().map(|s| s["binding"].as_str().unwrap_or_default()).collect();
    anyhow::ensure!(bound == SERVICES, "the cell's config binds the Workers {SERVICES:?}, and no other service, not {bound:?}");
    let service = services.iter_mut().find(|s| s["binding"] == binding).context("a binding the cell's config holds")?;
    service["service"] = serde_json::json!(name);
    Ok(())
}

/// The cell's config and the cleaner Worker's, rendered for one deployment
/// whose cleaner is named `cleaner_name`: the cell's `CLEANER` binding names
/// it, and it takes the cell's compatibility date and its blobs' bucket
/// (`CLEANER_BUCKET`), and nothing else of the cell's.
pub fn pair_cleaner(cell: &mut serde_json::Value, cleaner: &mut serde_json::Value, cleaner_name: &str) -> Result<()> {
    bind_service(cell, CLEANER_BINDING, cleaner_name)?;
    let date = cell["compatibility_date"].clone();
    anyhow::ensure!(date.is_string(), "the cell's config names its compatibility date");
    let blobs: Vec<serde_json::Value> = cell["r2_buckets"].as_array().into_iter().flatten().filter(|b| b["binding"] == CLEANER_BUCKET).cloned().collect();
    anyhow::ensure!(blobs.len() == 1, "the cell's config binds its blobs' bucket ({CLEANER_BUCKET}) once");
    let c = cleaner.as_object_mut().context("the cleaner Worker's config is an object")?;
    for key in ["compatibility_date", "r2_buckets", "durable_objects"] {
        anyhow::ensure!(!c.contains_key(key), "the cleaner Worker's config names no {key}: it takes the cell's, or none");
    }
    c.insert("name".into(), serde_json::json!(cleaner_name));
    c.insert("compatibility_date".into(), date);
    c.insert("r2_buckets".into(), serde_json::json!(blobs));
    Ok(())
}

/// The cell's config and the admin Worker's, rendered for one deployment
/// (a local node's, a deploy's) whose admin Worker is named `admin_name`:
/// the cell's `ADMIN` binding names it; and it takes what it shares with
/// the cell from the cell's config, so the two cannot drift: the cell's
/// compatibility date; every one of the cell's object bindings, by its
/// name and class, bound to the cell's script (as `cell` names it now:
/// render the cell's name first); and the bindings its routes read as the
/// cell's did (`ADMIN_SHARES`), the move's stage bucket among them when
/// the cell binds it.
pub fn pair_admin(cell: &mut serde_json::Value, admin: &mut serde_json::Value, admin_name: &str) -> Result<()> {
    let cell_name = cell["name"].as_str().context("the cell's config names its Worker")?.to_string();
    bind_service(cell, ADMIN_BINDING, admin_name)?;
    let date = cell["compatibility_date"].clone();
    anyhow::ensure!(date.is_string(), "the cell's config names its compatibility date");
    let mut bindings = cell["durable_objects"]["bindings"].as_array().context("the cell's config binds its objects")?.clone();
    for b in &mut bindings {
        let b = b.as_object_mut().context("an object binding is an object")?;
        anyhow::ensure!(!b.contains_key("script_name"), "the cell binds its own classes, not another script's: {b:?}");
        b.insert("script_name".into(), serde_json::json!(cell_name));
    }
    let stage: Vec<serde_json::Value> = cell["r2_buckets"].as_array().into_iter().flatten().filter(|b| b["binding"] == ADMIN_BUCKET).cloned().collect();
    let shared: Vec<(&str, serde_json::Value)> = ADMIN_SHARES.iter().filter_map(|k| cell.get(*k).map(|v| (*k, v.clone()))).collect();
    let a = admin.as_object_mut().context("the admin Worker's config is an object")?;
    for key in ["compatibility_date", "durable_objects", "r2_buckets"].iter().chain(&ADMIN_SHARES) {
        anyhow::ensure!(!a.contains_key(*key), "the admin Worker's config names no {key}: it takes the cell's");
    }
    a.insert("name".into(), serde_json::json!(admin_name));
    a.insert("compatibility_date".into(), date);
    a.insert("durable_objects".into(), serde_json::json!({ "bindings": bindings }));
    for (key, value) in shared {
        a.insert(key.into(), value);
    }
    if !stage.is_empty() {
        a.insert("r2_buckets".into(), serde_json::json!(stage));
    }
    Ok(())
}

/// The cell's bindings the admin Worker's routes read as the cell's did,
/// taken whole: the platform's mail (a trial code's, a comp's) and the
/// release's files (its page, `admin.html`, read by the index both carry).
const ADMIN_SHARES: [&str; 2] = ["send_email", "assets"];
/// The cell's one bucket the admin reads: the move's stages, its staff's
/// view of a move (cell/src/migrations.rs `admin`).
const ADMIN_BUCKET: &str = "STAGE";

/// The cell's shim, as a staged copy needs it: `entry.mjs` and each module
/// it imports from beside it, and theirs (a deploy runs it from the source
/// tree, so only a staged copy can miss one:
/// `the_staged_shim_holds_what_it_imports`).
pub const SHIM_FILES: [&str; 8] = ["entry.mjs", "backups.mjs", "clock.mjs", "intercepts.mjs", "fpac.mjs", "relay.mjs", "door.mjs", "door-rules.mjs"];

/// A copy of the built cell project at `dir`: its config (without its
/// `build` step: a staged copy has no source to build), its shim, and its
/// `build/`, so a node run from it keeps its state and variables apart from
/// the source tree, where `xtask dev` runs. Only the release's finished
/// build is staged (built.rs): never one `xtask dev` rebuilt.
pub fn stage_project(dir: &Path) -> Result<PathBuf> {
    fn copy_dir(from: &Path, to: &Path) -> Result<()> {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            let target = to.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                copy_dir(&entry.path(), &target)?;
            } else {
                fs::copy(entry.path(), &target)?;
            }
        }
        Ok(())
    }
    let from = cell_dir();
    fs::create_dir_all(dir)?;
    let mut config = read_config(&from)?;
    config.as_object_mut().context("a wrangler config is an object")?.remove("build");
    absolute_images(&mut config, &from)?;
    fs::write(dir.join("wrangler.jsonc"), serde_json::to_string_pretty(&config)?)?;
    for config in [ADMIN_CONFIG, CLEANER_CONFIG] {
        fs::copy(from.join(config), dir.join(config)).with_context(|| format!("stage {config}"))?;
    }
    for shim in SHIM_FILES {
        fs::copy(from.join(shim), dir.join(shim)).with_context(|| format!("stage {shim}"))?;
    }
    let _ = fs::remove_dir_all(dir.join("build"));
    // no build writes among the files as they are copied
    let reading = built::reading(&from.join("build"))?;
    copy_dir(&from.join("build"), &dir.join("build")).with_context(|| format!("stage {}/build (run `cargo xtask build`)", from.display()))?;
    drop(reading);
    // the copy is the release's, finished, never `cargo xtask dev`'s
    built::release(&dir.join("build"))?;
    Ok(dir.to_path_buf())
}

/// A wrangler config's container images with their Dockerfiles and build
/// contexts as absolute paths (they name paths beside `from`, the config's
/// own directory), so the config works from anywhere.
pub fn absolute_images(config: &mut serde_json::Value, from: &Path) -> Result<()> {
    if let Some(containers) = config.get_mut("containers").and_then(|c| c.as_array_mut()) {
        for c in containers {
            let Some(images) = c.get_mut("images").and_then(|i| i.as_object_mut()) else { continue };
            for image in images.values_mut() {
                for key in ["dockerfile", "build_context"] {
                    if let Some(rel) = image[key].as_str().filter(|p| p.starts_with('.')) {
                        let abs = std::path::absolute(from.join(rel)).with_context(|| format!("resolve {rel}"))?;
                        image[key] = serde_json::Value::String(abs.display().to_string());
                    }
                }
            }
        }
    }
    Ok(())
}

/// The computers' container class (cell/src/computer.rs): in a local
/// node's config only when it runs computers (`Fleet::computers`).
/// `wrangler dev` builds every image its config names as it starts (the
/// stub's two, 7 to 20 s of every boot when all of it is cached), which a
/// node whose run makes no computer needs none of.
pub const COMPUTER_CLASS: &str = "Computer";

/// The SimpleX door's container class (cell/door.mjs): in a local node's
/// config only when it runs doors (`Fleet::doors`). Its image (SimpleX's
/// core and its runner, built from source, or a box's pinned one,
/// `Fleet::door_image`) would be every stack's cost; a node without it
/// still has the door's object, which says it runs none.
pub const DOOR_CLASS: &str = "SimplexDoor";

/// The image a node's door class runs (cell/door.mjs takes `images.door`).
const DOOR_IMAGE: &str = "door";

/// `config` less the container class `class`: a node's that runs none of
/// its containers (`COMPUTER_CLASS`, `DOOR_CLASS`) builds none of its images.
fn without_class(config: &mut serde_json::Value, class: &str) -> Result<()> {
    let Some(containers) = config.get_mut("containers").and_then(|c| c.as_array_mut()) else { return Ok(()) };
    let before = containers.len();
    containers.retain(|c| c["class_name"] != class);
    anyhow::ensure!(containers.len() + 1 >= before, "one {class} container class at most");
    Ok(())
}

/// Bindings `wrangler dev` always runs against Cloudflare itself: it starts
/// a remote session for them as it boots, which takes a login and an
/// account, so a local node runs without them. The model route's AI
/// binding is one; dev and the e2e point the route at the Workers AI fake
/// instead (`FRAGMENT_AI_URL`), and the cell never reads the binding then.
const REMOTE_ONLY_BINDINGS: [&str; 1] = ["ai"];

/// Where a project's config, as a local node runs it, is written
/// (`write_local_config`): beside its own, so its paths resolve the same.
pub fn local_config(project: &Path) -> PathBuf {
    project.join("wrangler.local.jsonc")
}

/// Where its admin Worker's is, beside it (and its `.dev.vars`, which a
/// node reads beside each Worker's config: every Worker gets the same).
pub fn admin_local_config(project: &Path) -> PathBuf {
    project.join("wrangler.admin.local.jsonc")
}

/// Where its cleaner Worker's is, beside it.
pub fn cleaner_local_config(project: &Path) -> PathBuf {
    project.join("wrangler.cleaner.local.jsonc")
}

/// The project's config as a local node runs it (`local_config`): less the
/// remote-only bindings, its secrets bound by name (`secrets`, each a
/// binding and its secret's name) in the local node's store (wrangler's,
/// or celld's backend), as a deploy binds them in the account's, `images`
/// beside its own computer images, `door_image` (a box's, pinned) in place
/// of the door class's own, and, for a wrangler node (`own_images`),
/// every one built from a Dockerfile of its own (`containers::scope_images`),
/// so that no other stack's teardown removes its computers. A celld node's
/// are the images' own: celld names its containers itself, and an image
/// labeled for a project would be a new image every run, which its krun
/// engine loads again and keeps (docs/self-host.md, seam 2).
#[allow(clippy::too_many_arguments)]
fn write_local_config(project: &Path, secrets: &[(String, &str)], admin_secrets: &[(String, &str)], images: &[(String, serde_json::Value)], computers: bool, doors: bool, door_image: Option<&serde_json::Value>, own_images: bool) -> Result<PathBuf> {
    let mut config = read_config(project)?;
    for (runs, class) in [(computers, COMPUTER_CLASS), (doors, DOOR_CLASS)] {
        if !runs {
            without_class(&mut config, class)?;
        }
    }
    anyhow::ensure!(computers || images.is_empty(), "computer images beside the config's own are for a node that runs computers");
    if !images.is_empty() {
        let named = config["containers"][0]["images"].as_object_mut().context("the config's computer container names its images")?;
        for (name, image) in images {
            anyhow::ensure!(named.insert(name.clone(), image.clone()).is_none(), "the image {name} is the config's own already");
        }
    }
    if let Some(image) = door_image {
        anyhow::ensure!(doors, "a door image is for a node that runs doors");
        let containers = config["containers"].as_array_mut().context("the config names its containers")?;
        let door = containers.iter_mut().find(|c| c["class_name"] == DOOR_CLASS).with_context(|| format!("{} has no {DOOR_CLASS} class to run doors in", project.join("wrangler.jsonc").display()))?;
        door["images"] = serde_json::json!({ DOOR_IMAGE: image });
    }
    absolute_images(&mut config, project)?;
    if own_images {
        containers::scope_images(&mut config, project)?;
    }
    let obj = config.as_object_mut().context("a wrangler config is an object")?;
    for b in REMOTE_ONLY_BINDINGS {
        obj.remove(b);
    }
    anyhow::ensure!(!obj.contains_key("secrets_store_secrets"), "{} binds no secrets of its own: the fleet's are bound here", project.join("wrangler.jsonc").display());
    obj.insert("secrets_store_secrets".into(), store::bindings_json(store::LOCAL_STORE_ID, secrets));
    // the admin Worker, under its checked-in name, as the cell is
    let mut admin = read_admin_config(project)?;
    let admin_name = admin["name"].as_str().context("the admin Worker's config names it")?.to_string();
    pair_admin(&mut config, &mut admin, &admin_name)?;
    if !admin_secrets.is_empty() {
        admin["secrets_store_secrets"] = store::bindings_json(store::LOCAL_STORE_ID, admin_secrets);
    }
    fs::write(admin_local_config(project), serde_json::to_string_pretty(&admin)?)?;
    // the cleaner Worker, under its checked-in name, as the cell is
    let mut cleaner = read_cleaner_config(project)?;
    let cleaner_name = cleaner["name"].as_str().context("the cleaner Worker's config names it")?.to_string();
    pair_cleaner(&mut config, &mut cleaner, &cleaner_name)?;
    fs::write(cleaner_local_config(project), serde_json::to_string_pretty(&cleaner)?)?;
    let path = local_config(project);
    fs::write(&path, serde_json::to_string_pretty(&config)?)?;
    Ok(path)
}

/// Discards a project's local state on either runtime (its Durable
/// Objects, R2, Workflows, queues, and the local store's secrets): before
/// its fleet is configured, which seeds the store again.
pub fn clear_state(project: &Path) -> Result<()> {
    for state in [state_dir(project), celld::state_dir(project)] {
        if state.exists() {
            fs::remove_dir_all(&state).with_context(|| format!("clear {}", state.display()))?;
        }
    }
    Ok(())
}

/// What the node runs on: the pinned Node and the wrangler it runs.
pub struct Tools {
    pub node: node::Node,
    /// wrangler's entry script, the pinned one pnpm installed
    /// (`node_modules/wrangler/bin/wrangler.js`).
    pub wrangler: PathBuf,
    /// `CACHE_DIR`, absolute.
    pub cache: PathBuf,
}

impl Tools {
    /// The pinned Node, fetched on first use; node_modules from the pinned
    /// pnpm when missing or stale; and the wrangler package.json pins,
    /// checked by version. Nothing from PATH.
    pub fn locate() -> Result<Tools> {
        let root = repo_root();
        let cache = root.join(CACHE_DIR);
        let node = node::locate(&root.join(TOOLS_DIR))?;
        pnpm::ensure_modules(&node, &root, &root.join(TOOLS_DIR), &cache)?;
        let wrangler = root.join("node_modules/wrangler/bin/wrangler.js");
        if !wrangler.is_file() {
            bail!("no wrangler at {} (pnpm installs it: remove node_modules, and the next run installs it again)", wrangler.display());
        }
        let tools = Tools { node, wrangler, cache };
        let out = tools
            .wrangler()?
            .arg("--version")
            .stdin(Stdio::null())
            .output()
            .with_context(|| format!("run {} {} --version", tools.node.node.display(), tools.wrangler.display()))?;
        let version = String::from_utf8_lossy(&out.stdout);
        if !version.contains(WRANGLER_VERSION) {
            bail!("wrangler {WRANGLER_VERSION} is required (package.json), found {:?} ({})", version.trim(), String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(tools)
    }

    /// `<node> <wrangler.js>` in the environment every JavaScript process
    /// here gets (`node::Node::script`), with wrangler's own cache in
    /// `CACHE_DIR` too (`WRANGLER_CACHE_DIR`) and no metrics sent.
    pub fn wrangler(&self) -> Result<Command> {
        let mut cmd = self.node.script(&self.wrangler, &self.cache)?;
        cmd.env("WRANGLER_CACHE_DIR", self.cache.join("wrangler")).env("WRANGLER_SEND_METRICS", "false");
        Ok(cmd)
    }
}

/// Whether a boot's log says wrangler's build of the Worker failed:
/// wrangler 4.145.0 (`logBuildFailure`) says "Build failed with N
/// error(s):" and each of esbuild's errors after it, in one write. A dev
/// server whose build failed stays up waiting for a file to change: it
/// neither gets ready nor exits, so without this a start waited out
/// READY_TIMEOUT (runs 41655792118 and 41655789661: an import of a file the
/// node's copy of cell/ did not have, 900 s on each shard).
fn build_failed(text: &str) -> bool {
    text.match_indices("Build failed with ").any(|(at, said)| {
        let count = &text[at + said.len()..];
        let digits = count.len() - count.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        digits > 0 && count[digits..].starts_with(" error")
    })
}

/// The port a boot's log says wrangler is ready on (`Ready on
/// http://127.0.0.1:<port>`): its own pick, a boot's log saying it once.
fn ready_port(text: &str) -> Option<u16> {
    let after = text.split("Ready on http://127.0.0.1:").nth(1)?;
    after[..after.find(|c: char| !c.is_ascii_digit())?].parse().ok().filter(|p| *p != 0)
}

/// Writes a project's `.dev.vars` (dotenv, one line per value, mode 600).
pub fn write_dev_vars(project: &Path, vars: &[(&str, &str)]) -> Result<()> {
    let path = project.join(".dev.vars");
    let mut f = fs::OpenOptions::new().create(true).truncate(true).write(true).mode(0o600).open(&path)?;
    for (k, v) in vars {
        assert!(!k.is_empty() && k.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'), "var name {k}");
        writeln!(f, "{k}={}", v.replace('\n', "\\n"))?;
    }
    Ok(())
}

/// Where a local node's secrets are. Either way the local config binds
/// each by name, as a deploy binds the account's, and the cell reads it as
/// it reads the store's (cell/src/keys.rs: `await env.<BINDING>.get()`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Secrets {
    /// wrangler's local Secrets Store in the node's state directory
    /// (`wrangler dev`).
    Store,
    /// celld's secrets backend `vars`: the values in the node's secrets
    /// file (`celld::secrets_file`), which only `celld dev` reads.
    Vars,
    /// celld's secrets backend `openbao` (openbao.rs): each secret seeded
    /// under its store name, and the node given the path of a token that
    /// reads them, and nothing else.
    OpenBao(openbao::Target),
}

/// What a local deployment is configured with. The cell reads its
/// settings as Worker variables, from `.dev.vars` (mode 600), and its keys
/// from Secrets Store bindings (cell/src/keys.rs), which `configure` binds
/// as a deploy does, under the names `store::Bound::conventional` gives
/// them: under `wrangler dev` from wrangler's local store in its state
/// directory, which `configure` seeds with these values; under `celld dev`
/// from the node's secrets backend (`Secrets::Vars`, `Secrets::OpenBao`).
/// A dev or test deployment points code.storage at the fake in
/// `crates/fakes`.
pub struct Fleet {
    pub host_secret: String,
    pub codestorage_org: String,
    pub codestorage_key_pem: String,
    pub codestorage_url: String,
    /// Fragments are served from `<name>.<suffix>`.
    pub host_suffix: String,
    /// A branch deployment's mark on its fragments' hosts (`--<branch>`:
    /// `<name>--<branch>.<suffix>`), which also scopes its
    /// test levers to the e2e's own things (the hosted lane's rehearsal).
    pub host_label_suffix: Option<String>,
    pub poll_interval_s: u32,
    /// Jobs may fetch loopback and private addresses (the local fakes).
    pub egress_local: bool,
    /// The first retry delay of a failed job step (it doubles each time).
    pub job_retry_delay_s: u32,
    /// One file a person may send, at most (`FRAGMENT_UPLOAD_MAX_BYTES`;
    /// `None`: the cell's default, a zone's).
    pub upload_max_bytes: Option<u64>,
    /// Where the model route sends its calls, text and images
    /// (`FRAGMENT_AI_URL`: the Workers AI fake in dev and the e2e; `None`:
    /// the AI binding, through `ai_gateway`).
    pub ai_url: Option<String>,
    pub ai_gateway: Option<String>,
    /// Where the model route's names run (`FRAGMENT_MODELS`:
    /// `fragment_core::models::Models`' JSON, each slot an upstream; `None`:
    /// every route on Workers AI, and no transcription), and the key of each that runs on an
    /// OpenAI-compatible API (`ModelKey`).
    pub models: Option<String>,
    pub model_keys: Vec<ModelKey>,
    /// Where the platform's mail goes (`FRAGMENT_MAIL_URL`: the mail fake in
    /// dev and the e2e; `None`: the Email Sending binding), and the address
    /// it comes from (`FRAGMENT_MAIL_FROM`).
    pub mail_url: Option<String>,
    pub mail_from: Option<String>,
    /// A new person's plan (`FRAGMENT_DEFAULT_PLAN`; `None`: the cell's, guest).
    pub default_plan: Option<String>,
    /// What it charges over list (`FRAGMENT_PRICES`,
    /// `fragment_core::price::Prices`): `Marked`, the hosted platform's fee
    /// and margin (dev's and the e2e's); `List`, neither (a self-hosted
    /// box's, whose client pays its providers directly).
    pub prices: fragment_core::price::Prices,
    /// How far its fragments are shared (`FRAGMENT_SHARING`,
    /// `fragment_core::permit::Shareable`): `AsSet`, as each owner sets it
    /// (dev's, the e2e's, a box's); `MembersOnly`, nothing beyond its
    /// members (a private home's).
    pub shareable: fragment_core::permit::Shareable,
    /// The wait before a delivery is retried, every time (`None`: the
    /// cell's, 10 s growing with the delivery's age to an hour).
    pub delivery_retry_s: Option<u32>,
    /// Sign-in: WorkOS AuthKit (the real one, or the fake in `crates/fakes`).
    pub workos: Option<WorkOsVars>,
    /// Seats sold: Stripe (the fake in `crates/fakes`; docs/billing.md).
    pub stripe: Option<StripeVars>,
    /// The account's Workers Logs, which the operators' glance reads (the
    /// fake in `crates/fakes`; `None`: the glance says they are not configured).
    pub observability: Option<ObservabilityVars>,
    /// Its people's private homes (`FRAGMENT_PRIVATE_HOMES`, and the key
    /// their doors trust, bound as a deploy binds `private_homes.key`'s;
    /// `None`: no one has one).
    pub private_homes: Option<PrivateHomesVars>,
    /// The platform's origin (sign-in, the platform session;
    /// `FRAGMENT_PLATFORM_URL`, which every fleet names).
    pub platform_url: String,
    /// Where outside senders reach apps' inboxes, when not the platform
    /// (`FRAGMENT_INBOX_URL`): a self-hosted box's public inbox
    /// (public_inbox.rs). `None`: the platform's.
    pub inbox_url: Option<String>,
    /// The other platform whose page may frame this one's
    /// (`FRAGMENT_EMBEDDED_BY`, an origin): a private home's, framed by
    /// finite.chat. `None`: no page frames the platform's.
    pub embedded_by: Option<String>,
    /// The platform this node is a person's private home at
    /// (`FRAGMENT_HOME_OF`, `{"platform", "fragments", "email"}`:
    /// `fragment_core::places::HomeOf`). `None`: no home.
    pub home_of: Option<String>,
    /// The release this deployment runs (`FRAGMENT_DEPLOY_ID`, a release id:
    /// `fragment_core::release::valid`): a self-hosted box's, its release's
    /// version; `None`, the cell's `dev`.
    pub deploy_id: Option<String>,
    /// The CLI release this deployment names (`FRAGMENT_CLI_VERSION`,
    /// major.minor.patch): its `x-fragment-cli`, and where its `/cli/`
    /// install sends each machine. `None`: it names none, and that 404s.
    pub cli_version: Option<String>,
    /// Who may grant credit and set plans (`FRAGMENT_OPERATORS`).
    pub operators: Option<String>,
    /// Optional comma-separated sign-in allowlist (`FRAGMENT_ALLOWED_EMAILS`).
    pub allowed_emails: Option<String>,
    /// The move (docs/migrations.md): the e2e's `move` lanes', and a box's
    /// when its config names one.
    pub migrations: Option<Migrations>,
    /// Pending sign-ins the Registry keeps (`None`: the cell's default,
    /// `limits::SIGNINS_PENDING_MAX_DEFAULT`).
    pub signins_pending_max: Option<u64>,
    /// CLI codes one address may ask for a minute
    /// (`FRAGMENT_CLI_BEGINS_PER_IP_MINUTE`; `None`: the cell's default,
    /// `limits::CLI_BEGINS_PER_IP_MINUTE_DEFAULT`).
    pub cli_begins_per_ip_minute: Option<u32>,
    /// The test levers' secret (`FRAGMENT_TEST_SECRET`: `/api/test/*`
    /// answers requests that carry it; the registry can be made to fail).
    /// The e2e's, made per run; never dev's.
    pub test_secret: Option<String>,
    /// The image new computers are pinned to (a name in cell/wrangler.jsonc's
    /// `containers` images, or in `images`), and whether they sleep with a
    /// snapshot.
    pub computer_image: Option<String>,
    /// Computer images beside the project's own (its stubs), by name, each
    /// as its config names one: dev's Hermes image (`hermes_image`), with
    /// `cargo xtask dev --real-agent`.
    pub images: Vec<(String, serde_json::Value)>,
    /// The SimpleX doors' image in place of the config's own (its
    /// Dockerfile, built as the node starts), as its config names one: a
    /// box's, pinned by its digest (its release's `door_image`), which its
    /// engine pulls. Only with `doors`.
    pub door_image: Option<serde_json::Value>,
    pub computer_snapshots: bool,
    /// Whether it runs computers (`COMPUTER_CLASS`'s container, and its
    /// images built as the node starts): dev's always, an e2e run's when a
    /// section it runs makes them.
    pub computers: bool,
    /// Whether it runs SimpleX doors (`DOOR_CLASS`'s container, and its
    /// image built as the node starts): the e2e's door lane's alone. Off,
    /// the cell is told so too (`FRAGMENT_DOORS=off`), and offers no SimpleX.
    pub doors: bool,
    /// Whether computers reach the internet (`FRAGMENT_COMPUTER_INTERNET`,
    /// `off` when not). Locally, workerd's networking sidecar answers a
    /// container's DNS: with internet on, it asks public DNS first for
    /// every name, the platform's intercepted hosts included
    /// (`backups.sandbox.internal`, `api.fragment.internal`), and answers
    /// them itself only once public DNS says there is no such name. Off,
    /// it answers them at once, asking no one. The e2e's are off: its
    /// computers reach only hosts the platform intercepts, and a run must not
    /// depend on public DNS (#1017: every save of a boot failed when it did
    /// not answer). `cargo xtask dev`'s are on, as a deployment's are.
    pub computer_internet: bool,
    /// Whether SimpleX doors reach the internet (`FRAGMENT_DOOR_INTERNET`,
    /// `off` when not), as `computer_internet` says of computers: the e2e's
    /// are off but for a run whose door links to SimpleX's servers for real
    /// (its `simplex-link`); `cargo xtask dev`'s are on.
    pub door_internet: bool,
    /// Where a computer's guest pins the platform's names
    /// (`FRAGMENT_COMPUTER_PIN`; docs/computers.md, "The platform's
    /// names"): workerd's sidecar's address for them
    /// (`containers::WORKERD_PIN`) on wrangler, none on celld, whose engine
    /// answers each name itself at an address of its own.
    pub computer_pin: Option<String>,
    /// How long a computer whose sleep's save keeps failing stays awake
    /// before it sleeps unsaved (`FRAGMENT_COMPUTER_UNSAVED_MAX_MS`; `None`:
    /// the cell's thirty minutes). The e2e's is short, so its lane sees the
    /// bound run out.
    pub computer_unsaved_max_ms: Option<u64>,
    /// The images whose new computers go on a disk
    /// (`FRAGMENT_COMPUTER_DISKS`, docs/computers.md "A disk"): an e2e
    /// run's disk lane's node, on a runtime that gives a container FUSE
    /// and loop devices (krun's).
    pub computer_disks: Option<String>,
    /// What a computer's swap offers: the provider catalog
    /// (`FRAGMENT_PROVIDERS`, `fragment_core::catalog`'s JSON: connections,
    /// operator keys and own keys, each with its hosts, placements,
    /// environment variables and a key's price), and the operator keys'
    /// values. `swap_upstream` (tests only) takes every swapped request in
    /// place of its host.
    pub providers: Option<String>,
    pub operator_key_values: Vec<(String, String)>,
    pub connection_secret_values: Vec<(String, String)>,
    /// Where its people's connection tokens are kept
    /// (`FRAGMENT_CONNECTION_TOKENS`, `held_connections::Custody`): `None`,
    /// WorkOS Pipes (hosted's, and the WorkOS fake's); `vault`, each
    /// person's Vault, refreshed by the platform (a self-hosted box's).
    pub connection_tokens: Option<String>,
    pub swap_upstream: Option<String>,
    /// The connectors its people may link (`FRAGMENT_CONNECTORS`, the
    /// policy's JSON; `None`: the cell's default). A self-hosted stack's
    /// are its messengers' alone (`celld::messengers`, `celld::connectors`):
    /// never Telegram, and Slack only with a public inbox.
    pub connectors: Option<String>,
    /// Where its secrets are (`Secrets`): the runtime's.
    pub secrets: Secrets,
}

/// A Stripe account as the cell reads it.
pub struct StripeVars {
    pub key: String,
    pub webhook_secret: String,
    /// `None`: Stripe itself.
    pub api_url: Option<String>,
    /// The deployment's portal configuration (`FRAGMENT_STRIPE_PORTAL`).
    pub portal: Option<String>,
    /// Automatic tax on a Checkout (`FRAGMENT_STRIPE_TAX`).
    pub tax: bool,
}

/// The account's Workers Observability as the cell reads it: its read-only
/// key (bound as a deploy binds `observability_read`'s), the account
/// (`FRAGMENT_ACCOUNT_ID`), this deployment's Worker (`FRAGMENT_WORKER_NAME`),
/// and where its API is (`CLOUDFLARE_API_URL`).
pub struct ObservabilityVars {
    pub key: String,
    pub account_id: String,
    pub script: String,
    pub api_url: String,
}

/// The store name devstack binds the glance's key under, as
/// deploy/example.jsonc names it.
pub const OBSERVABILITY_READ_NAME: &str = "fragment-observability-read";

/// Private homes as the admin asks them: whose home is where (the JSON
/// list `FRAGMENT_PRIVATE_HOMES` takes), and the nostr key (64 hex) the
/// admin signs with.
pub struct PrivateHomesVars {
    pub homes: String,
    pub key: String,
}

/// The store name devstack binds the private homes' key under.
pub const PRIVATE_HOME_KEY_NAME: &str = "fragment-private-home-key";

/// The key of a slot of the model route on an OpenAI-compatible API
/// (`fragment_core::models::SLOTS`): its secret's name in the store, bound
/// for the slot as a deploy binds the one its config names, and its value.
/// Two slots may name one secret (Finite's tiers name one key), at one value.
pub struct ModelKey {
    pub slot: String,
    pub name: String,
    pub value: String,
}

/// The move's settings as the cell reads them (`FRAGMENT_MIGRATIONS_*`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Migrations {
    /// The mover's npub: its NIP-98 signature is the mover's.
    pub mover: String,
    /// Phase 2's cutoff, ms since the epoch, if any.
    pub cutoff_ms: Option<i64>,
    /// Whether its roster names people by the email they sign in with (a
    /// box's), not their WorkOS user (`FRAGMENT_MIGRATIONS_BINDS_BY`).
    pub by_email: bool,
}

/// A WorkOS environment as the cell reads it.
pub struct WorkOsVars {
    pub client_id: String,
    pub api_key: String,
    /// `None`: WorkOS itself.
    pub api_url: Option<String>,
}

impl Fleet {
    /// The store secrets its Worker is bound to, by name.
    fn bound(&self) -> store::Bound {
        let providers: Vec<&str> = self.operator_key_values.iter().map(|(p, _)| p.as_str()).collect();
        let mut bound = store::Bound::conventional(self.workos.is_some(), self.stripe.is_some(), &providers, &[]);
        bound.model_keys = self.model_keys.iter().map(|k| (k.slot.clone(), k.name.clone())).collect();
        bound.connection_secrets = self.connection_secret_values.iter().map(|(p, _)| (p.clone(), format!("fragment-{p}-oauth-secret"))).collect();
        bound.observability_read = self.observability.as_ref().map(|_| OBSERVABILITY_READ_NAME.to_string());
        bound.private_home_key = self.private_homes.as_ref().map(|_| PRIVATE_HOME_KEY_NAME.to_string());
        bound
    }

    /// Each store secret's name, and its value, once each.
    fn values<'a>(&'a self, bound: &'a store::Bound) -> Result<Vec<(&'a str, &'a str)>> {
        let mut values: Vec<(&str, &str)> = vec![(bound.host_secret.as_str(), self.host_secret.as_str()), (bound.codestorage_key.as_str(), self.codestorage_key_pem.as_str())];
        if let (Some((client, key)), Some(w)) = (&bound.workos, &self.workos) {
            values.push((client.as_str(), w.client_id.as_str()));
            values.push((key.as_str(), w.api_key.as_str()));
        }
        if let (Some((key, webhook)), Some(s)) = (&bound.stripe, &self.stripe) {
            values.push((key.as_str(), s.key.as_str()));
            if let Some(w) = webhook {
                values.push((w.as_str(), s.webhook_secret.as_str()));
            }
        }
        // each secret once: two slots naming one name one value
        for key in &self.model_keys {
            match values.iter().find(|(name, _)| *name == key.name) {
                Some((_, value)) => anyhow::ensure!(*value == key.value, "the model key {} is one secret, at one value", key.name),
                None => values.push((key.name.as_str(), key.value.as_str())),
            }
        }
        for ((_, name), (_, value)) in bound.operator_keys.iter().zip(&self.operator_key_values) {
            values.push((name.as_str(), value.as_str()));
        }
        for ((_, name), (_, value)) in bound.connection_secrets.iter().zip(&self.connection_secret_values) {
            values.push((name.as_str(), value.as_str()));
        }
        if let (Some(name), Some(o)) = (&bound.observability_read, &self.observability) {
            values.push((name.as_str(), o.key.as_str()));
        }
        if let (Some(name), Some(h)) = (&bound.private_home_key, &self.private_homes) {
            values.push((name.as_str(), h.key.as_str()));
        }
        assert_eq!(values.len(), bound.secrets().len(), "every secret bound has its value, once");
        Ok(values)
    }

    /// Renders the deployment for a node on `project`: its settings into
    /// the project's `.dev.vars`, its secrets' bindings into its local
    /// config (`local_config`), and the secrets where `secrets` says: into
    /// wrangler's local store in the project's state directory
    /// (`store::seed_local`, which skips values it holds already); into the
    /// celld node's secrets file (`celld::secrets_file`, mode 600); or into
    /// OpenBao (`openbao::Target::seed`, which writes only what changed),
    /// the node's file naming it and the path of the token that reads them
    /// (renewed, or made when it has lapsed). Clear the state first
    /// (`clear_state`), not after.
    /// `tools` (the pinned Node and its wrangler) seed wrangler's store, and
    /// only it: a celld node's backend needs none (a box has no Node).
    pub fn configure(&self, tools: Option<&Tools>, project: &Path) -> Result<()> {
        let bound = self.bound();
        // wrangler's store is wrangler's alone: its node is wrangler's
        let on_wrangler = matches!(self.secrets, Secrets::Store);
        write_local_config(project, &bound.cell(), &bound.admin(), &self.images, self.computers, self.doors, self.door_image.as_ref(), on_wrangler)?;
        match &self.secrets {
            Secrets::Store => {
                let tools = tools.context("wrangler's local Secrets Store is seeded by its own wrangler: name the tools")?;
                store::seed_local(tools, &state_dir(project), &self.values(&bound)?).map_err(|e| anyhow::anyhow!("seed the local Secrets Store: {e}"))?;
                // a celld stack's file of values, left from a run before, goes
                let _ = fs::remove_file(celld::secrets_file(project));
            }
            Secrets::Vars => {
                let values: serde_json::Map<String, serde_json::Value> = self.values(&bound)?.into_iter().map(|(name, value)| (name.to_string(), value.into())).collect();
                celld::write_secrets_file(project, &serde_json::json!({ "backend": "vars", "values": values }))?;
            }
            Secrets::OpenBao(target) => {
                target.seed(&self.values(&bound)?).map_err(|e| anyhow::anyhow!("seed OpenBao: {e}"))?;
                target.cell_token().map_err(|e| anyhow::anyhow!("the node's OpenBao token: {e}"))?;
                celld::write_secrets_file(project, &target.node_config())?;
            }
        }
        let poll = self.poll_interval_s.to_string();
        let retry = self.job_retry_delay_s.to_string();
        // the node's one release (`dev`) deployed as it is configured, as a
        // deploy names its second: what the levers' older and newer
        // stand-ins are ordered against (fragment_core::release `restarts`)
        let deployed_at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs().to_string();
        let mut vars = vec![
            ("CODESTORAGE_ORG", self.codestorage_org.as_str()),
            ("CODESTORAGE_API_URL", self.codestorage_url.as_str()),
            ("FRAGMENT_PLATFORM_URL", self.platform_url.as_str()),
            ("FRAGMENT_POLL_INTERVAL_S", poll.as_str()),
            ("FRAGMENT_JOB_RETRY_DELAY_S", retry.as_str()),
            ("FRAGMENT_DEPLOYED_AT", deployed_at.as_str()),
        ];
        if let Some(id) = &self.deploy_id {
            anyhow::ensure!(fragment_core::release::valid(id), "a release id is 1 to {} of letters, digits, `.`, `_` and `-`, not {id:?}", fragment_core::release::ID_MAX_BYTES);
            vars.push(("FRAGMENT_DEPLOY_ID", id.as_str()));
        }
        if let Some(v) = &self.cli_version {
            anyhow::ensure!(fragment_core::release::cli_version(v).is_some(), "a CLI release is major.minor.patch, not {v:?}");
            vars.push(("FRAGMENT_CLI_VERSION", v.as_str()));
        }
        if self.egress_local {
            vars.push(("FRAGMENT_EGRESS_LOCAL", "allow"));
        }
        let uploads = self.upload_max_bytes.map(|n| n.to_string());
        if let Some(n) = &uploads {
            vars.push(("FRAGMENT_UPLOAD_MAX_BYTES", n.as_str()));
        }
        if let Some(u) = &self.mail_url {
            vars.push(("FRAGMENT_MAIL_URL", u.as_str()));
        }
        if let Some(f) = &self.mail_from {
            vars.push(("FRAGMENT_MAIL_FROM", f.as_str()));
        }
        if let Some(u) = &self.ai_url {
            vars.push(("FRAGMENT_AI_URL", u.as_str()));
        }
        if let Some(g) = &self.ai_gateway {
            vars.push(("AI_GATEWAY_ID", g.as_str()));
        }
        if let Some(m) = &self.models {
            vars.push(("FRAGMENT_MODELS", m.as_str()));
        }
        if let Some(p) = &self.default_plan {
            vars.push(("FRAGMENT_DEFAULT_PLAN", p.as_str()));
        }
        if let Some(p) = self.prices.var() {
            vars.push(("FRAGMENT_PRICES", p));
        }
        if let Some(s) = self.shareable.var() {
            vars.push(("FRAGMENT_SHARING", s));
        }
        let retry = self.delivery_retry_s.map(|r| r.to_string());
        if let Some(r) = &retry {
            vars.push(("FRAGMENT_DELIVERY_RETRY_S", r.as_str()));
        }
        vars.push(("FRAGMENT_HOST_SUFFIX", self.host_suffix.as_str()));
        if let Some(s) = &self.host_label_suffix {
            vars.push(("FRAGMENT_HOST_LABEL_SUFFIX", s.as_str()));
        }
        if let Some(u) = self.workos.as_ref().and_then(|w| w.api_url.as_ref()) {
            vars.push(("WORKOS_API_URL", u.as_str()));
        }
        if let Some(s) = &self.stripe {
            if let Some(u) = &s.api_url {
                vars.push(("STRIPE_API_URL", u.as_str()));
            }
            if let Some(p) = &s.portal {
                vars.push(("FRAGMENT_STRIPE_PORTAL", p.as_str()));
            }
            if !s.tax {
                vars.push(("FRAGMENT_STRIPE_TAX", "off"));
            }
        }
        if let Some(o) = &self.operators {
            vars.push(("FRAGMENT_OPERATORS", o.as_str()));
        }
        if let Some(a) = &self.allowed_emails {
            vars.push(("FRAGMENT_ALLOWED_EMAILS", a.as_str()));
        }
        // its operators may run an agent on the platform (cell/src/finite_agent.rs)
        vars.push(("FRAGMENT_PLATFORM_AGENTS", "on"));
        let cutoff_ms = self.migrations.as_ref().and_then(|m| m.cutoff_ms).map(|c| c.to_string());
        if let Some(m) = &self.migrations {
            vars.push(("FRAGMENT_MIGRATIONS_MOVER", m.mover.as_str()));
            if let Some(c) = &cutoff_ms {
                vars.push(("FRAGMENT_MIGRATIONS_CUTOFF_MS", c.as_str()));
            }
            if m.by_email {
                vars.push(("FRAGMENT_MIGRATIONS_BINDS_BY", "email"));
            }
        }
        if let Some(h) = &self.private_homes {
            vars.push(("FRAGMENT_PRIVATE_HOMES", h.homes.as_str()));
        }
        if let Some(o) = &self.observability {
            vars.push(("FRAGMENT_ACCOUNT_ID", o.account_id.as_str()));
            vars.push(("FRAGMENT_WORKER_NAME", o.script.as_str()));
            vars.push(("CLOUDFLARE_API_URL", o.api_url.as_str()));
        }
        let signins = self.signins_pending_max.map(|n| n.to_string());
        if let Some(n) = &signins {
            vars.push(("FRAGMENT_SIGNINS_PENDING_MAX", n.as_str()));
        }
        let begins = self.cli_begins_per_ip_minute.map(|n| n.to_string());
        if let Some(n) = &begins {
            vars.push(("FRAGMENT_CLI_BEGINS_PER_IP_MINUTE", n.as_str()));
        }
        if let Some(secret) = &self.test_secret {
            vars.push(("FRAGMENT_TEST_SECRET", secret.as_str()));
        }
        if let Some(image) = &self.computer_image {
            vars.push(("FRAGMENT_COMPUTER_IMAGE", image.as_str()));
        }
        if !self.computer_snapshots {
            vars.push(("FRAGMENT_COMPUTER_SNAPSHOTS", "off"));
        }
        if !self.computer_internet {
            vars.push(("FRAGMENT_COMPUTER_INTERNET", "off"));
        }
        // no door's container (`write_local_config` drops its class), so the
        // cell offers no SimpleX (cell/src/config.rs `doors`)
        if !self.doors {
            vars.push(("FRAGMENT_DOORS", "off"));
        }
        if !self.door_internet {
            vars.push(("FRAGMENT_DOOR_INTERNET", "off"));
        }
        if let Some(pin) = &self.computer_pin {
            vars.push(("FRAGMENT_COMPUTER_PIN", pin.as_str()));
        }
        if let Some(d) = &self.computer_disks {
            vars.push(("FRAGMENT_COMPUTER_DISKS", d.as_str()));
            // its disks' cleaner deletes what it plans: the disks lane checks
            // that a wake after it finds every file (docs/computers.md, "A disk")
            vars.push(("FRAGMENT_DISK_CLEANER", "delete"));
        }
        let unsaved = self.computer_unsaved_max_ms.map(|ms| ms.to_string());
        if let Some(ms) = &unsaved {
            vars.push(("FRAGMENT_COMPUTER_UNSAVED_MAX_MS", ms.as_str()));
        }
        if let Some(p) = &self.providers {
            vars.push(("FRAGMENT_PROVIDERS", p.as_str()));
        }
        if let Some(t) = &self.connection_tokens {
            vars.push(("FRAGMENT_CONNECTION_TOKENS", t.as_str()));
        }
        if let Some(u) = &self.swap_upstream {
            vars.push(("FRAGMENT_SWAP_UPSTREAM", u.as_str()));
        }
        if let Some(c) = &self.connectors {
            vars.push(("FRAGMENT_CONNECTORS", c.as_str()));
        }
        if let Some(u) = &self.embedded_by {
            vars.push(("FRAGMENT_EMBEDDED_BY", u.as_str()));
        }
        if let Some(h) = &self.home_of {
            vars.push(("FRAGMENT_HOME_OF", h.as_str()));
        }
        if let Some(u) = &self.inbox_url {
            vars.push(("FRAGMENT_INBOX_URL", u.as_str()));
        }
        write_dev_vars(project, &vars)
    }
}

/// `program`, started as a shell would start it: without what cargo told
/// this process about its own package. `cargo xtask` is a `cargo run`,
/// which sets `CARGO_MANIFEST_DIR`, `CARGO_MANIFEST_PATH` and
/// `CARGO_PKG_*` for xtask, and a cargo started with them takes them for
/// its own environment. A build script that reads one is rerun when it
/// changes (ring's reads `CARGO_MANIFEST_DIR` and `CARGO_PKG_NAME`), so
/// every build by hand after one of xtask's, and the other way round,
/// built ring again, and reqwest and every crate of ours above them; and
/// since `CARGO_MANIFEST_DIR` names the checkout, no build of them was
/// good in another checkout. For cargo, and for what runs cargo:
/// worker-build, and wrangler, whose build command for the cell is a
/// `cargo run` of xtask (cell/wrangler.jsonc; `node::Node::command`).
pub fn outside_cargo(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(program);
    for (name, _) in std::env::vars_os() {
        let own_package = name.to_str().is_some_and(|n| n.starts_with("CARGO_PKG_") || n.starts_with("CARGO_MANIFEST_"));
        if own_package {
            cmd.env_remove(name);
        }
    }
    cmd
}

/// Random hex from the OS.
pub fn random_hex(bytes: usize) -> String {
    use std::io::Read;
    let mut buf = vec![0u8; bytes];
    fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut buf)).expect("read /dev/urandom");
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// A dev-only secret kept in `target/devstack/<name>` (mode 600), made on
/// first use: restarts of `xtask dev` keep cells and repos readable.
pub fn dev_secret(name: &str, make: impl FnOnce() -> String) -> Result<String> {
    let dir = repo_root().join("target/devstack");
    fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    if let Ok(s) = fs::read_to_string(&path) {
        return Ok(s);
    }
    let value = make();
    let mut f = fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(&path)?;
    f.write_all(value.as_bytes())?;
    Ok(value)
}

pub struct NodeOptions {
    /// The platform Worker's project: `cell/` for `xtask dev`, a staged
    /// copy for the e2e. Its state (`.wrangler/state`) lives there, the
    /// local Secrets Store's among it. Its fleet is configured first
    /// (`Fleet::configure`; `clear_state` before that discards the state).
    pub project: PathBuf,
    /// The node's port, bound by its maker (`hold_port`) and held as long as
    /// it likes, the e2e's across the node's lives: each life's front door
    /// listens on a clone, so the port is never let go between a pick and a
    /// bind, nor while the node is down (a client dialing then waits for
    /// the next life, as one dialing during a boot does).
    pub listener: Arc<TcpListener>,
    /// Where each boot's log goes (`node-<port>-<boot>.log`): wrangler's
    /// own debug logs beside the Worker's output, always, as the front
    /// door reads the runtime's address there (front.rs).
    pub log_dir: PathBuf,
    /// A process group of its own, so the e2e crashes wrangler and workerd
    /// as one. `xtask dev` keeps it in the terminal's, so Ctrl-C reaches it
    /// as it reaches xtask: in a group of its own, it outlived a Ctrl-C,
    /// holding its port.
    pub own_group: bool,
}

impl NodeOptions {
    pub fn port(&self) -> u16 {
        self.listener.local_addr().expect("a bound listener's address").port()
    }
}

/// A port free on 127.0.0.1 now, for a process that binds it itself
/// (OpenBao, celld's own listener): picked and let go just before it binds.
pub fn free_port() -> Result<u16> {
    Ok(TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

/// 127.0.0.1:`port` (0: one the kernel picks), bound for a node's
/// `NodeOptions::listener`.
pub fn hold_port(port: u16) -> Result<Arc<TcpListener>> {
    Ok(Arc::new(TcpListener::bind(("127.0.0.1", port)).with_context(|| format!("the node's port :{port} is taken"))?))
}

/// Boots of one port whose logs one directory keeps; a start past this
/// asks for the directory to be cleared rather than scanning without end.
pub const BOOT_LOGS_MAX: u32 = 10_000;

/// A new log for a boot on `port`: `node-<port>-<boot>.log`, the first
/// boot number `dir` has no log for. A node started again on its port (the
/// e2e's restarts) never truncates the log of the one before, which a
/// crash leaves there, and its own `Ready on` is the only one in its file.
fn boot_log(dir: &Path, port: u16) -> Result<(PathBuf, fs::File)> {
    fs::create_dir_all(dir)?;
    for boot in 1..=BOOT_LOGS_MAX {
        let path = dir.join(format!("node-{port}-{boot}.log"));
        match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("create {}", path.display())),
        }
    }
    bail!("{} holds {BOOT_LOGS_MAX} logs of nodes on :{port} already; clear it", dir.display())
}

/// wrangler's output, each line as it comes: into the boot's log `out`, and
/// heard by the front door (front.rs), which learns that wrangler is gone
/// once both streams end.
fn hear(child: &mut Child, out: Arc<Mutex<fs::File>>, heard: Arc<front::Heard>) -> Result<()> {
    use std::io::{BufRead, BufReader, Read};
    let open = Arc::new(std::sync::atomic::AtomicUsize::new(2));
    let streams: [Box<dyn Read + Send>; 2] = [Box::new(child.stdout.take().context("wrangler's stdout")?), Box::new(child.stderr.take().context("wrangler's stderr")?)];
    for stream in streams {
        let (out, heard, open) = (out.clone(), heard.clone(), open.clone());
        std::thread::Builder::new().name("node-log".into()).spawn(move || {
            let mut stream = BufReader::new(stream);
            let mut line = Vec::new();
            while stream.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                let _ = out.lock().unwrap_or_else(PoisonError::into_inner).write_all(&line);
                heard.line(&line);
                line.clear();
            }
            if open.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 1 {
                heard.ended();
            }
        })?;
    }
    Ok(())
}

/// Where a project's local state lives: its Durable Objects' SQLite, R2,
/// Workflows and queues, as workerd persists them.
pub fn state_dir(project: &Path) -> PathBuf {
    project.join(".wrangler/state")
}

/// Each subject of `issuer` a project's node signs a person in by, and its
/// email, as its Registry keeps them (`subjects`), read-only while no node
/// runs: what a WorkOS fake made new must hand out exactly as they are
/// (crates/fakes/src/workos.rs `adopt`). None for a node with no state.
pub fn signed_in_subjects(project: &Path, issuer: &str) -> Result<Vec<(String, String)>> {
    let dir = state_dir(project).join("v3/do/fragment-Registry");
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(&dir) else { return Ok(found) };
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_none_or(|e| e != "sqlite") || path.file_stem().is_some_and(|s| s == "metadata") {
            continue;
        }
        let db = rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX)
            .with_context(|| format!("open {} read-only", path.display()))?;
        let tables: i64 = db.query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'subjects'", [], |r| r.get(0))?;
        if tables == 0 {
            continue;
        }
        let mut q = db.prepare("SELECT subject, email FROM subjects WHERE issuer = ?1 ORDER BY subject")?;
        let rows = q.query_map([issuer], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        found.extend(rows.collect::<rusqlite::Result<Vec<_>>>().with_context(|| format!("read {}'s subjects", path.display()))?);
    }
    Ok(found)
}

/// The nodes this process started in process groups of their own and has
/// not dropped, which a terminal's Ctrl-C does not reach (it signals the
/// terminal's group), and whether the process is ending (`kill_started`).
struct Live {
    ending: bool,
    groups: Vec<u32>,
}

/// Nodes one process runs at once (the e2e runs one; `xtask dev` none in
/// a group of its own).
const LIVE_NODES_MAX: usize = 8;

static LIVE: Mutex<Live> = Mutex::new(Live { ending: false, groups: Vec::new() });

/// SIGKILLs every process this process started and every one those
/// started (tree.rs): its nodes, the Chromes they started detached, a
/// lane's own Chrome, which no `Drop` closes on the way out; and refuses
/// to start another node: the process is ending (a signal, which
/// `signals::on_termination` handles with this first), and a node started
/// now would make containers after they were removed. The killed nodes'
/// `Node`s are dropped with the process.
pub(crate) fn kill_started() {
    let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
    live.ending = true;
    if let Err(e) = tree::kill(std::process::id()) {
        eprintln!("could not kill the processes this run started: {e}");
    }
    // each still unreaped: a node strikes its group under this lock before
    // it reaps its leader (`Node::reap`); its group's process that outlived
    // a leader already exited (workerd may) is no longer below this one
    for group in live.groups.drain(..) {
        let _ = kill_group(group);
    }
}

/// One node's process: `wrangler dev`, which runs workerd as its child, or
/// `celld dev` (celld.rs), which supervises its own: in a process group of
/// its own (`NodeOptions::own_group`), so a crash kills the whole node, or
/// in the terminal's. Its port is its front door's (front.rs), which passes
/// each connection to the runtime, past wrangler's own proxy (on a port of
/// wrangler's, which no client is given), or to celld's port.
pub struct Node {
    child: Child,
    own_group: bool,
    /// What runs it, as errors name it (`wrangler dev`, `celld dev`).
    what: &'static str,
    pub base: String,
    pub port: u16,
    /// This boot's log.
    pub log: PathBuf,
    reaped: bool,
    /// Dropped after the node is killed (`Drop`): its port let go last.
    _front: front::Front,
}

/// How long after wrangler says it is ready it may take to name its
/// runtime's address (front.rs): it does so at once, in the next lines.
const RUNTIME_NAMED_WAIT: Duration = Duration::from_secs(30);

/// Set in VS Code's JavaScript Debug Terminal, it turns wrangler's
/// inspector off (wrangler 4.145.0's `inspectorEnabled`), and with it the
/// only lines that name the runtime's address (front.rs). Nothing here
/// attaches to that debugger anyway: its loader comes through
/// `NODE_OPTIONS`, which no JavaScript process here inherits
/// (`node::VARS_CLEARED`). So wrangler never gets it.
const WRANGLER_VARS_CLEARED: [&str; 1] = ["VSCODE_INSPECTOR_OPTIONS"];

/// wrangler's switch for miniflare's local trace store (`Node::start`).
const LOCAL_TRACES: &str = "X_LOCAL_OBSERVABILITY";

/// A process this one started and stops itself (OpenBao): a termination
/// signal's `kill_started` reaches it as it reaches every process below
/// this one (tree.rs), so it needs no list of its own.
pub struct Started(Child);

impl std::ops::Deref for Started {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}

impl std::ops::DerefMut for Started {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

/// Makes the process `cmd` starts die with this one (Linux's parent-death
/// signal, SIGKILL), however this one ends: a run killed outright leaves
/// no node or OpenBao running, holding its ports and the run's state in RAM
/// (`shm`) after the next run's start has swept it. It fires when the
/// thread that spawns exits, so it is for processes started, as the node
/// and OpenBao are, on a thread that lives as long as the process.
pub fn dies_with_this_process(cmd: &mut Command) {
    #[cfg(target_os = "linux")]
    {
        let parent = std::process::id() as libc::pid_t;
        // SAFETY: prctl and getppid are async-signal-safe, and the closure
        // allocates nothing.
        unsafe {
            cmd.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                // this process ended between the fork and the prctl
                if libc::getppid() != parent {
                    return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
                }
                Ok(())
            });
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = cmd;
}

/// Spawns `cmd` (`Started`); refused once the process is ending, when
/// nothing would stop it.
pub fn spawn(cmd: &mut Command) -> std::io::Result<Started> {
    // held across the spawn: `kill_started` either finds the child below
    // this process or has already refused it
    let live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
    if live.ending {
        return Err(std::io::Error::other("this process is ending (a signal): nothing more starts"));
    }
    Ok(Started(cmd.spawn()?))
}

/// Spawns a node's process (`cmd`: wrangler's or celld's), in a group of
/// its own when `opts` says, its output heard line by line into the boot's
/// log `out` and by the front door (`hear`).
fn spawn_node(mut cmd: Command, opts: &NodeOptions, out: Arc<Mutex<fs::File>>, heard: Arc<front::Heard>) -> Result<Child> {
    if opts.own_group {
        cmd.process_group(0);
    }
    // held across the spawn: `kill_started` either finds this node's
    // group or has already refused it
    let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
    anyhow::ensure!(!live.ending, "this process is ending (a signal): no node starts");
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null()).spawn().with_context(|| format!("start {}", cmd.get_program().to_string_lossy()))?;
    hear(&mut child, out, heard)?;
    if opts.own_group {
        assert!(live.groups.len() < LIVE_NODES_MAX, "a process runs at most {LIVE_NODES_MAX} nodes at once");
        live.groups.push(child.id());
    }
    Ok(child)
}

impl Node {
    pub fn start(tools: &Tools, opts: &NodeOptions) -> Result<(Node, Duration)> {
        let config = local_config(&opts.project);
        if !config.is_file() {
            bail!("{} is not there: configure the fleet first (Fleet::configure)", config.display());
        }
        let port = opts.port();
        let (log, out) = boot_log(&opts.log_dir, port)?;
        // wrangler's lines and the front door's requests, one file
        let out = Arc::new(Mutex::new(out));
        // the node's port, held before wrangler starts (front.rs)
        let heard = Arc::new(front::Heard::default());
        let front = front::Front::serve(opts.listener.try_clone()?, heard.clone(), out.clone())?;
        let mut cmd = tools.wrangler()?;
        // the cell first, the Worker its port serves; the admin and the
        // cleaner Workers beside it, in the same runtime, reached by the
        // cell's bindings
        cmd.arg("dev").arg("-c").arg(&config).arg("-c").arg(admin_local_config(&opts.project)).arg("-c").arg(cleaner_local_config(&opts.project));
        // its own port (its proxy's, which nothing here dials: the front
        // door goes to the runtime) and its inspector's, each of its own
        // picking (`0`): one picked for it and let go before it bound could
        // be another's by then (`bind(): Address already in use` at a node's
        // boot, CI runs 40148072254 and 40937119767)
        cmd.args(["--ip", "127.0.0.1", "--port", "0", "--inspector-port", "0"]);
        cmd.arg("--persist-to").arg(state_dir(&opts.project));
        // debug: the runtime's address is named there alone (front.rs)
        cmd.args(["--show-interactive-dev-session=false", "--log-level", "debug"]);
        // its own dev registry: a crashed node's entries (or another
        // stack's Workers of the same names) never stand in for its own
        cmd.current_dir(&opts.project)
            .env("WRANGLER_LOG_PATH", &opts.log_dir)
            .env("WRANGLER_REGISTRY_PATH", opts.project.join(".wrangler/registry"));
        // miniflare's local trace store: every invocation's trace in a
        // SQLite of the node's state, for wrangler's local explorer, which
        // nothing here reads. On this box's SSD it was most of what a node
        // wrote (2026-11-19: a `computers` e2e run's workerd, 9.8 GB with
        // it, 1.2 GB without). Off unless the caller's environment says
        // otherwise (`X_LOCAL_OBSERVABILITY=true cargo xtask dev`).
        if std::env::var_os(LOCAL_TRACES).is_none() {
            cmd.env(LOCAL_TRACES, "false");
        }
        for var in WRANGLER_VARS_CLEARED {
            cmd.env_remove(var);
        }
        let t0 = Instant::now();
        let child = spawn_node(cmd, opts, out, heard.clone())?;
        let mut node = Node { child, own_group: opts.own_group, what: "wrangler dev", base: format!("http://127.0.0.1:{port}"), port, log: log.clone(), reaped: false, _front: front };
        let proxied = loop {
            let text = fs::read(&log).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            if let Some(proxied) = ready_port(&text) {
                break proxied;
            }
            if exited_unreaped(node.child.id(), false)? {
                let status = node.reap()?;
                bail!("wrangler dev exited ({status}) before it was ready:\n{text}");
            }
            // neither ready nor gone: it waits for a file to change, and
            // no file of a started node's changes under it (`build_failed`)
            if build_failed(&text) {
                bail!("wrangler dev's build failed, so it never gets ready:\n{text}");
            }
            if t0.elapsed() > READY_TIMEOUT {
                bail!("wrangler dev on :{port} was not ready after {READY_TIMEOUT:?}:\n{text}");
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        // fails loudly: never the proxy's path instead
        let Some(runtime) = heard.named(RUNTIME_NAMED_WAIT) else {
            let text = fs::read(&log).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            bail!("wrangler dev said it was ready on :{proxied} but did not name its runtime's address in {RUNTIME_NAMED_WAIT:?} (its debug output's reloadComplete, front.rs reads it; a wrangler that no longer says so needs front.rs changed):\n{text}");
        };
        assert!(TcpStream::connect(("127.0.0.1", runtime)).is_ok(), "the runtime wrangler named listens");
        Ok((node, t0.elapsed()))
    }

    /// Signals its group when it has one of its own, else its process
    /// alone (wrangler stops workerd; celld its node).
    fn signal_group(&self, signal: &str) -> Result<()> {
        let target = if self.own_group { format!("-{}", self.child.id()) } else { self.child.id().to_string() };
        let status = Command::new("kill").args([signal, "--", &target]).status()?;
        anyhow::ensure!(status.success(), "kill {signal} delivered to the node");
        Ok(())
    }

    /// SIGINT, as Ctrl-C stops it (celld dev, too, stops on it): wrangler
    /// shuts workerd down, and every write already answered is on disk.
    pub fn stop(mut self) -> Result<()> {
        self.signal_group("-INT")?;
        let t0 = Instant::now();
        while !exited_unreaped(self.child.id(), false)? {
            if t0.elapsed() > STOP_TIMEOUT {
                self.kill();
                bail!("{} did not stop within {STOP_TIMEOUT:?}", self.what);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        // workerd may outlive wrangler by a moment; the port must be free for the next node
        self.reap()?;
        Ok(())
    }

    /// SIGKILL the node and workerd: a crash, with no graceful shutdown.
    pub fn crash(mut self) -> Result<()> {
        self.kill();
        Ok(())
    }

    /// Whether the node's process has exited, left for `wait` to reap.
    pub fn exited(&self) -> Result<bool> {
        Ok(exited_unreaped(self.child.id(), false)?)
    }

    /// What runs it, as errors name it (`wrangler dev`, `celld dev`).
    pub fn what(&self) -> &'static str {
        self.what
    }

    /// Waits for the node's process to exit (the foreground `xtask dev`).
    pub fn wait(mut self) -> Result<std::process::ExitStatus> {
        exited_unreaped(self.child.id(), true)?;
        self.reap()
    }

    /// Reaps wrangler, which has exited and is not yet reaped (a zombie,
    /// whose process group id stays this node's while it is one): first
    /// its group's other processes SIGKILLed (workerd may outlive it), and
    /// the group struck from `LIVE`, under its lock, so `kill_started` never
    /// signals a group id the kernel is free to give another (#768).
    fn reap(&mut self) -> Result<std::process::ExitStatus> {
        assert!(!self.reaped, "a node is reaped once");
        let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
        if self.own_group {
            kill_group(self.child.id())?;
            live.groups.retain(|g| *g != self.child.id());
        }
        // a zombie's: at once
        let status = self.child.wait()?;
        self.reaped = true;
        Ok(status)
    }

    /// SIGKILL to wrangler, all it started (tree.rs: Chrome among them,
    /// in no group of wrangler's) and its group, a crash's, then reaped as
    /// `reap`.
    fn kill(&mut self) {
        if !self.reaped {
            if self.own_group {
                let _ = kill_group(self.child.id());
            } else if exited_unreaped(self.child.id(), false).is_ok() {
                let _ = tree::kill(self.child.id());
            }
            let _ = self.child.kill();
            if exited_unreaped(self.child.id(), true).is_ok() {
                let _ = self.reap();
            }
        }
    }
}

/// SIGKILL to `leader`, every process below it (tree.rs: a Chrome
/// miniflare started detached is in no group of its) and the process group
/// it leads, only while `leader` is a child of this process not yet reaped
/// (alive, or a zombie), so its pid and group id are still its own: a
/// reaped one's may be another's by now, and is refused, unsignalled
/// (`ECHILD`).
fn kill_group(leader: u32) -> std::io::Result<()> {
    exited_unreaped(leader, false)?;
    // below it first: the group's SIGKILL would hand what it started to init
    let below = tree::kill(leader);
    let _ = Command::new("kill").args(["-KILL", "--", &format!("-{leader}")]).stderr(Stdio::null()).status();
    below.map(|_| ())
}

/// Whether the child `pid` has exited, leaving it unreaped (`WNOWAIT`: a
/// zombie, whose group id stays reserved); `block` waits for it.
fn exited_unreaped(pid: u32, block: bool) -> std::io::Result<bool> {
    let pid = libc::id_t::from(pid);
    let flags = libc::WEXITED | libc::WNOWAIT | if block { 0 } else { libc::WNOHANG };
    // bounded: a signal's interruption is tried again, and a child exits once
    loop {
        // SAFETY: waitid writes only `info`; WNOWAIT leaves the child for its `wait`
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        if unsafe { libc::waitid(libc::P_PID, pid, &mut info, flags) } == 0 {
            // with WNOHANG and the child running, waitid leaves its pid 0
            #[cfg(target_os = "linux")]
            let exited = unsafe { info.si_pid() } != 0;
            #[cfg(not(target_os = "linux"))]
            let exited = info.si_pid != 0;
            return Ok(exited);
        }
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

impl Drop for Node {
    /// An early error must not leave a node holding the port. A group id is
    /// signalled only while its leader is unreaped (`reap`, `kill`).
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(test)]
mod tests {
    /// Goal: the cargo xtask starts is told nothing of xtask's own package,
    /// so it builds as cargo run by hand does. Before, it inherited what
    /// `cargo xtask` (a `cargo run`) sets for xtask, and ring's build
    /// script, which reads `CARGO_MANIFEST_DIR` and `CARGO_PKG_NAME`, was
    /// rerun whenever a build by hand followed one of xtask's or the other
    /// way round: ring, reqwest and every crate of ours above them, built
    /// again. Method: `env` started as xtask starts cargo, from this test,
    /// for which `cargo test` sets the same variables. Valid: every other
    /// variable is passed on, cargo's own settings among them.
    #[test]
    fn what_is_started_outside_cargo_is_told_nothing_of_this_package() {
        for set in ["CARGO_MANIFEST_DIR", "CARGO_PKG_NAME", "CARGO_PKG_VERSION_MAJOR"] {
            assert!(std::env::var_os(set).is_some(), "cargo sets {set} for this test, as it does for xtask");
        }
        let out = super::outside_cargo("env").env("CARGO_TERM_COLOR", "never").output().expect("env runs");
        let text = String::from_utf8_lossy(&out.stdout);
        let names: Vec<&str> = text.lines().filter_map(|l| l.split_once('=')).map(|(name, _)| name).collect();
        let own: Vec<&&str> = names.iter().filter(|n| n.starts_with("CARGO_PKG_") || n.starts_with("CARGO_MANIFEST_")).collect();
        assert!(own.is_empty(), "passed on: {own:?}");
        for kept in ["PATH", "HOME", "CARGO_TERM_COLOR"] {
            assert!(names.contains(&kept), "{kept} is passed on: {names:?}");
        }
    }

    /// Goal: a local node's config holds the container classes it runs,
    /// and no other: wrangler builds every image its config names as it
    /// boots. Valid: computers and doors, either, or neither (no image at
    /// all). Invalid: computer images beside the config's own (dev's
    /// Hermes) for a node that runs no computers. Method: the checked-in
    /// config, written as a staged copy is.
    #[test]
    fn a_node_config_holds_only_the_containers_it_runs() {
        let dir = std::env::temp_dir().join(format!("devstack-classes-{}", super::random_hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        let mut config = super::read_config(&super::cell_dir()).unwrap();
        super::absolute_images(&mut config, &super::cell_dir()).unwrap();
        std::fs::write(dir.join("wrangler.jsonc"), config.to_string()).unwrap();
        for c in [super::ADMIN_CONFIG, super::CLEANER_CONFIG] {
            std::fs::copy(super::cell_dir().join(c), dir.join(c)).unwrap();
        }
        let classes = |computers, doors| {
            let path = super::write_local_config(&dir, &[], &[], &[], computers, doors, None, true).unwrap();
            let config: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            config["containers"].as_array().unwrap().iter().map(|c| c["class_name"].as_str().unwrap().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(classes(true, true), [super::COMPUTER_CLASS, super::DOOR_CLASS]);
        assert_eq!(classes(true, false), [super::COMPUTER_CLASS]);
        assert_eq!(classes(false, true), [super::DOOR_CLASS]);
        assert!(classes(false, false).is_empty(), "no container, so no image built at boot");
        let hermes = [("hermes".to_string(), serde_json::json!({ "dockerfile": "/x/Dockerfile", "build_context": "/x" }))];
        assert!(super::write_local_config(&dir, &[], &[], &hermes, false, false, None, true).is_err(), "a computer image for a node with no computers");
        // a box's doors: its pinned image in place of the Dockerfile, which
        // no node then builds; refused for a node that runs no doors
        let pinned = serde_json::json!({ "image": format!("ghcr.io/finitecomputer/fragment-door@sha256:{}", "d".repeat(64)) });
        for _ in 0..2 {
            let path = super::write_local_config(&dir, &[], &[], &[], true, true, Some(&pinned), false).unwrap();
            let config: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            let door = config["containers"].as_array().unwrap().iter().find(|c| c["class_name"] == super::DOOR_CLASS).unwrap();
            assert_eq!(door["images"], serde_json::json!({ "door": pinned }), "the pinned image alone");
        }
        assert!(super::write_local_config(&dir, &[], &[], &[], true, false, Some(&pinned), false).unwrap_err().to_string().contains("runs doors"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Goal: a wrangler node builds each image from a Dockerfile of the
    /// project's own (labeled for it), and a celld node from the image's
    /// own, so its krun engine is given the same image by every run.
    /// Method: the checked-in config, written for each.
    #[test]
    fn only_a_wrangler_node_labels_its_images() {
        let dir = std::env::temp_dir().join(format!("devstack-labels-{}", super::random_hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        let mut config = super::read_config(&super::cell_dir()).unwrap();
        super::absolute_images(&mut config, &super::cell_dir()).unwrap();
        let source = config["containers"][0]["images"]["stub"]["dockerfile"].as_str().unwrap().to_string();
        std::fs::write(dir.join("wrangler.jsonc"), config.to_string()).unwrap();
        for c in [super::ADMIN_CONFIG, super::CLEANER_CONFIG] {
            std::fs::copy(super::cell_dir().join(c), dir.join(c)).unwrap();
        }
        let stub = |own_images| {
            let path = super::write_local_config(&dir, &[], &[], &[], true, false, None, own_images).unwrap();
            let config: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            config["containers"][0]["images"]["stub"]["dockerfile"].as_str().unwrap().to_string()
        };
        let wrangler = stub(true);
        assert!(wrangler.starts_with(&super::containers::images_dir(&dir).display().to_string()), "{wrangler}");
        assert!(std::fs::read_to_string(&wrangler).unwrap().contains(super::containers::PROJECT_LABEL));
        assert_eq!(stub(false), source, "celld's: the image's own Dockerfile");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Goal: a staged cell (dev's, the e2e's) holds every module its shim
    /// imports from beside it, as the source tree a deploy runs from does
    /// (a module left out failed the e2e's build: "Could not resolve
    /// ./backup-reads.mjs"), and nothing it does not. Method: entry.mjs's
    /// relative imports, read, against `SHIM_FILES`.
    #[test]
    fn the_staged_shim_holds_what_it_imports() {
        let imports = |file: &str| -> Vec<String> {
            let text = std::fs::read_to_string(super::cell_dir().join(file)).unwrap_or_else(|e| panic!("{file} reads: {e}"));
            text.lines()
                .filter(|l| l.trim_start().starts_with("import ") || l.trim_start().starts_with("export ") && l.contains(" from "))
                .filter_map(|l| l.split(" from \"./").nth(1))
                .filter_map(|rest| rest.split('"').next())
                .filter(|path| !path.starts_with("build/"))
                .map(str::to_string)
                .collect()
        };
        // entry.mjs, then what each staged module imports from beside it,
        // in the order first met (a module's own imports included: door.mjs's)
        let mut beside = vec!["entry.mjs".to_string()];
        let mut at = 0;
        // bounded: each file enters once, and the cell has a handful
        while at < beside.len() {
            for i in imports(&beside[at]) {
                if !beside.contains(&i) {
                    beside.push(i);
                }
            }
            at += 1;
            assert!(at < 32, "the shim's modules are few");
        }
        assert_eq!(beside, super::SHIM_FILES, "SHIM_FILES is entry.mjs and what it imports from beside it, and theirs");
    }

    /// Goal: the admin Worker reaches every one of the cell's objects, by
    /// the cell's own bindings' names and classes in the cell's script,
    /// under the cell's compatibility date, and the cell's binding names
    /// the admin, for whatever names a deployment gives the two; a config
    /// out of that shape is refused, never guessed at. Method: the
    /// checked-in configs, paired under a branch's names, then broken.
    #[test]
    fn the_admin_takes_the_cells_objects_from_the_cells_config() {
        let cell_dir = super::cell_dir();
        let mut cell = super::read_config(&cell_dir).unwrap();
        cell["name"] = serde_json::json!("fragment-b");
        let mut admin = super::read_admin_config(&cell_dir).unwrap();
        assert!(admin.get("durable_objects").is_none() && admin.get("compatibility_date").is_none(), "the checked-in admin config names neither: the cell's are written in");
        super::pair_admin(&mut cell, &mut admin, "fragment-b--admin").unwrap();
        assert_eq!(cell["services"][0], serde_json::json!({ "binding": super::ADMIN_BINDING, "service": "fragment-b--admin" }));
        assert_eq!(admin["name"], "fragment-b--admin");
        assert_eq!(admin["compatibility_date"], cell["compatibility_date"]);
        let ours = cell["durable_objects"]["bindings"].as_array().unwrap();
        let theirs = admin["durable_objects"]["bindings"].as_array().unwrap();
        assert!(ours.len() >= 8 && ours.len() == theirs.len(), "every class");
        for (o, t) in ours.iter().zip(theirs) {
            assert_eq!((&t["name"], &t["class_name"], &t["script_name"]), (&o["name"], &o["class_name"], &serde_json::json!("fragment-b")), "{t}");
        }
        assert!(admin.get("migrations").is_none(), "the admin defines no class");
        assert_eq!((&admin["send_email"], &admin["assets"]), (&cell["send_email"], &cell["assets"]), "the mail and the release's files, as the cell's");
        assert_eq!(admin["r2_buckets"], serde_json::json!([{ "binding": "STAGE", "bucket_name": "fragment-migrations-stage" }]), "the move's stages alone, not the blobs");
        // refused: paired twice (the admin's config already names the cell's),
        // a cell with no binding to it, or one with another service too, or
        // with its services out of their order
        let mut again = admin.clone();
        assert!(super::pair_admin(&mut cell, &mut again, "fragment-b--admin").unwrap_err().to_string().contains("names no compatibility_date"));
        let mut lone = cell.clone();
        lone.as_object_mut().unwrap().remove("services");
        assert!(super::pair_admin(&mut lone, &mut super::read_admin_config(&cell_dir).unwrap(), "a").is_err());
        let mut two = cell.clone();
        two["services"].as_array_mut().unwrap().push(serde_json::json!({ "binding": "OTHER", "service": "x" }));
        assert!(super::pair_admin(&mut two, &mut super::read_admin_config(&cell_dir).unwrap(), "a").unwrap_err().to_string().contains("no other service"));
        let mut turned = cell.clone();
        turned["services"].as_array_mut().unwrap().reverse();
        assert!(super::pair_admin(&mut turned, &mut super::read_admin_config(&cell_dir).unwrap(), "a").unwrap_err().to_string().contains("no other service"));
        let mut foreign = super::read_config(&cell_dir).unwrap();
        foreign["durable_objects"]["bindings"][0]["script_name"] = serde_json::json!("elsewhere");
        assert!(super::pair_admin(&mut foreign, &mut super::read_admin_config(&cell_dir).unwrap(), "a").unwrap_err().to_string().contains("its own classes"));
    }


    /// Goal (FIN-783): the cleaner Worker binds the cell's blobs' bucket and
    /// nothing else of the cell's (no object, no secret, no other bucket),
    /// under the cell's compatibility date, and the cell's `CLEANER` binding
    /// names it, for whatever names a deployment gives the two; a config
    /// out of that shape is refused. Method: the checked-in configs, paired
    /// under a branch's names, then broken.
    #[test]
    fn the_cleaner_takes_the_cells_blobs_alone() {
        let cell_dir = super::cell_dir();
        let mut cell = super::read_config(&cell_dir).unwrap();
        let mut cleaner = super::read_cleaner_config(&cell_dir).unwrap();
        super::pair_cleaner(&mut cell, &mut cleaner, "fragment-b--cleaner").unwrap();
        assert_eq!(cell["services"][1], serde_json::json!({ "binding": super::CLEANER_BINDING, "service": "fragment-b--cleaner" }));
        assert_eq!((&cleaner["name"], &cleaner["compatibility_date"]), (&serde_json::json!("fragment-b--cleaner"), &cell["compatibility_date"]));
        assert_eq!(cleaner["r2_buckets"], serde_json::json!([{ "binding": "BLOBS", "bucket_name": "fragment-blobs" }]), "the blobs' bucket alone");
        let keys: std::collections::BTreeSet<&str> = cleaner.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["compatibility_date", "main", "name", "r2_buckets"].into_iter().collect(), "nothing else of the cell's");
        let mut again = cleaner.clone();
        assert!(super::pair_cleaner(&mut cell, &mut again, "a").unwrap_err().to_string().contains("names no compatibility_date"));
        let mut no_blobs = super::read_config(&cell_dir).unwrap();
        no_blobs["r2_buckets"].as_array_mut().unwrap().retain(|b| b["binding"] != "BLOBS");
        assert!(super::pair_cleaner(&mut no_blobs, &mut super::read_cleaner_config(&cell_dir).unwrap(), "a").unwrap_err().to_string().contains("once"));
        let mut lone = super::read_config(&cell_dir).unwrap();
        lone["services"].as_array_mut().unwrap().truncate(1);
        assert!(super::pair_cleaner(&mut lone, &mut super::read_cleaner_config(&cell_dir).unwrap(), "a").unwrap_err().to_string().contains("no other service"));
    }

    /// A node's subjects, as its Registry keeps them: one issuer's alone,
    /// its other SQLite (metadata) passed over; a node with no state has none.
    #[test]
    fn a_nodes_subjects_are_read_from_its_registry() {
        let project = std::env::temp_dir().join(format!("devstack-subjects-{}", std::process::id()));
        let _ = fs::remove_dir_all(&project);
        assert!(signed_in_subjects(&project, "workos:client").unwrap().is_empty(), "no state: no one");
        let dir = state_dir(&project).join("v3/do/fragment-Registry");
        fs::create_dir_all(&dir).unwrap();
        let db = rusqlite::Connection::open(dir.join("0123abcd.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TABLE subjects (issuer TEXT NOT NULL, subject TEXT NOT NULL, identity TEXT NOT NULL, linked_at INTEGER NOT NULL, email TEXT NOT NULL, signed_in_at INTEGER NOT NULL, PRIMARY KEY (issuer, subject));
             INSERT INTO subjects VALUES ('workos:client', 'user_00000000000000000000000004', 'npub1b', 0, 'second@example.test', 0);
             INSERT INTO subjects VALUES ('workos:client', 'user_00000000000000000000000002', 'npub1a', 0, 'first@example.test', 0);
             INSERT INTO subjects VALUES ('e2e', 'e2e:x', 'npub1c', 0, 'x@e2e.test', 0);",
        )
        .unwrap();
        drop(db);
        rusqlite::Connection::open(dir.join("metadata.sqlite")).unwrap().execute_batch("CREATE TABLE other (x);").unwrap();
        let found = signed_in_subjects(&project, "workos:client").unwrap();
        assert_eq!(found, [("user_00000000000000000000000002".to_string(), "first@example.test".to_string()), ("user_00000000000000000000000004".to_string(), "second@example.test".to_string())]);
        fs::remove_dir_all(&project).unwrap();
    }
    use super::*;

    /// A node of `script` (`sh -c`) in a process group of its own, as
    /// `start` makes wrangler's, listed live, its front on a free port; and
    /// the pid the script prints first (a process of its group).
    fn scripted_node(script: &str) -> (Node, u32) {
        let mut child = Command::new("sh").args(["-c", script]).process_group(0).stdout(Stdio::piped()).stdin(Stdio::null()).spawn().unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(child.stdout.take().unwrap()), &mut line).unwrap();
        let member: u32 = line.trim().parse().unwrap();
        LIVE.lock().unwrap().groups.push(child.id());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let log = std::env::temp_dir().join(format!("devstack-node-{}.log", child.id()));
        let file = Arc::new(Mutex::new(fs::File::create(&log).unwrap()));
        let front = front::Front::serve(listener, Arc::new(front::Heard::default()), file).unwrap();
        (Node { child, own_group: true, what: "a test node", base: format!("http://127.0.0.1:{port}"), port, log, reaped: false, _front: front }, member)
    }

    /// Whether `pid` runs (a zombie does not).
    fn runs(pid: u32) -> bool {
        let out = Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]).output().unwrap();
        let stat = String::from_utf8_lossy(&out.stdout);
        !stat.trim().is_empty() && !stat.trim().starts_with('Z')
    }

    fn gone(pid: u32) {
        let t0 = Instant::now();
        // bounded: five seconds for a SIGKILL to land
        while runs(pid) {
            assert!(t0.elapsed() < Duration::from_secs(5), "{pid} still runs");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Goal (FIN-457): what a node started in a session of its own, as
    /// miniflare starts Chrome, and that one's children die with the node
    /// when it is killed (crashed, or dropped on an error): its group's
    /// SIGKILL alone left them running, handed to init. Linux's setsid(1)
    /// does the detaching here, as @puppeteer/browsers does it there.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_nodes_detached_descendants_die_with_it() {
        let detaching = "setsid sh -c 'sleep 60 & echo $!; wait' & wait";
        let (node, chrome) = scripted_node(detaching);
        node.crash().unwrap();
        gone(chrome);
        let (node, chrome) = scripted_node(detaching);
        drop(node);
        gone(chrome);
    }

    /// Goal (#768): a node's process group is signalled only while its
    /// leader is a child not yet reaped, so its group id is still the
    /// node's: `stop` and `wait` wait for wrangler without reaping it,
    /// SIGKILL its group (a process that outlives it, as workerd may),
    /// strike the group from the live ones, and only then reap it. A
    /// reaped leader's group is refused, unsignalled.
    #[test]
    fn a_nodes_group_is_signalled_only_while_its_leader_is_unreaped() {
        // stop: its member ignores the SIGINT that ends its leader
        let (node, member) = scripted_node("(trap '' INT; exec sleep 60) & echo $!; exec sleep 60");
        let leader = node.child.id();
        node.stop().unwrap();
        gone(member);
        assert!(!LIVE.lock().unwrap().groups.contains(&leader), "struck from the live groups");
        // wait: its leader exits at once, its member still running
        let (node, member) = scripted_node("sleep 60 & echo $!");
        let leader = node.child.id();
        assert!(node.wait().unwrap().success());
        gone(member);
        assert!(!LIVE.lock().unwrap().groups.contains(&leader));

        // waiting without reaping: it stays a child to reap, its exit kept
        let mut child = Command::new("sh").args(["-c", "exit 3"]).process_group(0).spawn().unwrap();
        assert!(exited_unreaped(child.id(), true).unwrap());
        assert!(exited_unreaped(child.id(), false).unwrap(), "asked again: still unreaped");
        assert_eq!(child.wait().unwrap().code(), Some(3));
        // reaped, its group id is no longer its: refused, unsignalled
        assert!(exited_unreaped(child.id(), false).is_err());
        assert!(kill_group(child.id()).is_err(), "a reaped leader's group is never signalled");
        // running: not yet exited
        let mut running = Command::new("sleep").arg("60").process_group(0).spawn().unwrap();
        assert!(!exited_unreaped(running.id(), false).unwrap());
        kill_group(running.id()).unwrap();
        assert!(exited_unreaped(running.id(), true).unwrap());
        running.wait().unwrap();
    }

    /// A node started again on its port gets a log of its own, numbered
    /// after the last, and the earlier boot's log keeps what it holds.
    #[test]
    fn each_boot_on_a_port_gets_its_own_log() {
        let dir = std::env::temp_dir().join(format!("devstack-boot-log-{}", random_hex(6)));
        let (first, mut file) = boot_log(&dir, 4321).expect("a first log");
        writeln!(file, "the first boot's last words").expect("write the first log");
        let (second, _) = boot_log(&dir, 4321).expect("a second log");
        let (other, _) = boot_log(&dir, 4322).expect("another port's log");
        assert_eq!(first, dir.join("node-4321-1.log"));
        assert_eq!(second, dir.join("node-4321-2.log"));
        assert_eq!(other, dir.join("node-4322-1.log"));
        assert_eq!(fs::read_to_string(&first).expect("read the first log"), "the first boot's last words\n");
        fs::remove_dir_all(&dir).expect("remove the test's directory");
    }

    /// wrangler runs as `<node> <wrangler.js>`, never through its
    /// `#!/usr/bin/env node`, with the pinned Node first on its PATH and
    /// every cache it and miniflare keep under the repo's target/cache.
    #[test]
    fn wrangler_runs_on_the_pinned_node_with_repo_caches() {
        let root = repo_root();
        let bin = root.join(TOOLS_DIR).join("node-test/bin");
        let node = node::Node { node: bin.join("node"), bin: bin.clone(), npm_cli: root.join("npm-cli.js") };
        let tools = Tools { node, wrangler: root.join("node_modules/wrangler/bin/wrangler.js"), cache: root.join(CACHE_DIR) };
        let cmd = tools.wrangler().expect("a wrangler command");
        assert_eq!(cmd.get_program(), bin.join("node").as_os_str());
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), [root.join("node_modules/wrangler/bin/wrangler.js").as_os_str()]);
        let env = |key: &str| cmd.get_envs().find(|(k, _)| *k == key).and_then(|(_, v)| v).map(PathBuf::from);
        assert_eq!(env("PATH").map(|p| std::env::split_paths(&p).next()), Some(Some(bin)));
        assert_eq!(env("XDG_CACHE_HOME"), Some(root.join("target/cache")));
        assert_eq!(env("WRANGLER_CACHE_DIR"), Some(root.join("target/cache/wrangler")));
        assert_eq!(env("WRANGLER_SEND_METRICS"), Some(PathBuf::from("false")));
    }

    /// The port wrangler says it is ready on, once its line is whole; none
    /// before it, from a line cut short, or for a port 0.
    #[test]
    fn wrangler_is_ready_on_the_port_it_says() {
        assert_eq!(ready_port("x\n[wrangler:info] Ready on http://127.0.0.1:35523\n[wrangler:info] GET / 200"), Some(35523));
        for unready in ["", "Starting local server...", "Ready on http://127.0.0.1:355", "Ready on http://127.0.0.1:0\n", "Ready on http://localhost:35523\n"] {
            assert_eq!(ready_port(unready), None, "{unready:?}");
        }
    }

    /// A build that failed, as wrangler says it (run 41655792118's words,
    /// its colors kept), for one error or several; not a start's lines, nor
    /// the words without a count.
    #[test]
    fn a_failed_build_is_heard_from_wranglers_own_words() {
        let ci = "\x1b[31m\u{2718} \x1b[41;31m[\x1b[41;97mERROR\x1b[41;31m]\x1b[0m \x1b[1mBuild failed with 1 error:\x1b[0m\n\n  \x1b[31m\u{2718} \x1b[41;31m[\x1b[41;97mERROR\x1b[41;31m]\x1b[0m \x1b[1mCould not resolve \"./backup-reads.mjs\"\x1b[0m\n";
        assert!(build_failed(ci));
        assert!(build_failed("x\nBuild failed with 2 errors:\n"));
        for fine in ["", "[wrangler:info] Ready on http://127.0.0.1:35523\n", "Build failed with", "Build failed with errors", "Build failed with 1"] {
            assert!(!build_failed(fine), "{fine:?}");
        }
    }

    /// Comments go, strings keep what looks like one, and the result is JSON.
    #[test]
    fn jsonc_comments_are_stripped_outside_strings() {
        let text = "{\n  // a comment\n  \"url\": \"http://a//b\", // trailing\n  \"q\": \"say \\\"//\\\"\"\n}";
        let v: serde_json::Value = serde_json::from_str(&strip_comments(text)).expect("JSON");
        assert_eq!(v["url"], "http://a//b");
        assert_eq!(v["q"], "say \"//\"");
        assert!(read_config(&cell_dir()).expect("cell/wrangler.jsonc parses")["durable_objects"].is_object());
    }
}
