//! `fragment-box`: a self-hosted box, run from one release and one config
//! file (docs/self-host.md, "The box"; the operator's steps:
//! docs/self-host/install.md and operate.md).
//!
//!   fragment-box run --config <file>
//!                    the box's stack in the foreground, for the unit that
//!                    runs it (stack.rs); it exits non-zero when its node
//!                    stops unasked, so the unit restarts it. A stop
//!                    (the unit's SIGINT) leaves the agents' computers
//!                    running, each taken back by its own agent at the
//!                    next start (stack.rs `KEEP_VAR`)
//!   fragment-box check --config <file>
//!                    reads the config, every file it names and this
//!                    release's files, asks the engine, and says what would
//!                    run, changing nothing
//!   fragment-box activate [--trusted-images <file>]
//!                    makes this release (the one this binary is part of)
//!                    current under its prefix, the one it replaces previous
//!                    (release.rs), having checked every file of it, and
//!                    first writes the engine's list of its images
//!                    (/etc/sandcastle/release-images.json, or the file
//!                    named); run it as root, then restart the box
//!   fragment-box rollback [--trusted-images <file>]
//!                    makes the previous release current again, and its
//!                    list the engine's, unless the two differ in schema;
//!                    then restart the box
//!   fragment-box version
//!                    this release's version, commit, schema, celld and
//!                    agents' image
//!   fragment-box mover key|check|run --config <file>
//!                    the box mover (mover.rs; docs/self-host/move-agents.md),
//!                    run by IT where Finite delivers their people's old
//!                    agents: `key` makes its key once and prints its npub,
//!                    `check` reads its settings, IT's list and the staged
//!                    files and asks the box whether it knows the key,
//!                    pushing nothing, and `run` offers what the list says
//!                    and uploads each agent its person says Yes to

use fragment_box::{config, mover, release, stack};

use std::path::PathBuf;

use anyhow::{bail, Context, Result};

const USAGE: &str = "usage: fragment-box run --config <file> | check --config <file> | activate [--trusted-images <file>] | rollback [--trusted-images <file>] | version | mover key|check|run --config <file>";

fn config_arg(args: &[String]) -> Result<PathBuf> {
    match args {
        [flag, path] if flag == "--config" => Ok(PathBuf::from(path)),
        _ => bail!("{USAGE}"),
    }
}

/// The engine's list of the release's images: sandcastle's own path, or
/// the one `--trusted-images` names.
fn trust_arg(args: &[String]) -> Result<release::TrustList> {
    match args {
        [] => Ok(release::TrustList(PathBuf::from(release::TRUSTED_IMAGES))),
        [flag, path] if flag == "--trusted-images" && std::path::Path::new(path).is_absolute() => Ok(release::TrustList(PathBuf::from(path))),
        _ => bail!("{USAGE}"),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = cli(&args) {
        eprintln!("fragment-box: {e:#}");
        std::process::exit(1);
    }
}

fn cli(args: &[String]) -> Result<()> {
    let Some((command, rest)) = args.split_first() else { bail!("{USAGE}") };
    match command.as_str() {
        "run" => {
            let config = config::Config::read(&config_arg(rest)?)?;
            let release = release::Release::this()?;
            stack::run(&config, &release)
        }
        "check" => {
            let config = config::Config::read(&config_arg(rest)?)?;
            let release = release::Release::this()?;
            for line in stack::check(&config, &release)? {
                println!("{line}");
            }
            println!("ok");
            Ok(())
        }
        "activate" => {
            let trust = trust_arg(rest)?;
            let release = release::Release::this()?;
            let prefix = release::Prefix::of(&release)?;
            println!("{}", prefix.activate(&release, &trust).context("activate")?);
            println!("restart the box to run it: sudo systemctl restart fragment-box");
            Ok(())
        }
        "rollback" => {
            let trust = trust_arg(rest)?;
            let release = release::Release::this()?;
            let prefix = release::Prefix::of(&release)?;
            println!("{}", prefix.rollback(&trust).context("rollback")?);
            println!("restart the box to run it: sudo systemctl restart fragment-box");
            Ok(())
        }
        "version" if rest.is_empty() => {
            let r = release::Release::this()?;
            println!(
                "fragment-box {} ({}, {}, schema {}, {}; agents' image {})",
                r.manifest.version,
                r.manifest.commit,
                r.manifest.arch,
                r.manifest.schema,
                r.manifest.celld,
                r.manifest.computer_image.as_deref().unwrap_or("none named")
            );
            Ok(())
        }
        "mover" => {
            let Some((sub, rest)) = rest.split_first() else { bail!("{USAGE}") };
            let config = mover::MoverConfig::read(&config_arg(rest)?)?;
            match sub.as_str() {
                "key" => {
                    let keys = mover::key(&config.key_file, true)?;
                    println!("{}", mover::npub(&keys));
                    Ok(())
                }
                "check" => {
                    for line in mover::check(&config)? {
                        println!("{line}");
                    }
                    println!("ok");
                    Ok(())
                }
                "run" => mover::run(&config),
                _ => bail!("{USAGE}"),
            }
        }
        _ => bail!("{USAGE}"),
    }
}
