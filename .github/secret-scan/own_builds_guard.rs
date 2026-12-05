//! The guard on the Hermes image's own builds (own-builds.txt, beside this
//! file): the files it compiles from this repository in its own stages of
//! images/hermes/Dockerfile, whose matches the secret scan lets through
//! whatever their value (scan.sh). That is true only while each stage takes
//! no secret input, so this fails the moment one does, or the moment its file
//! can reach the image another way.
//!
//! One source, two uses: xtask's host test includes it (`cargo xtask check`,
//! on every pull request), and each Docker-lane leg compiles it with rustc
//! and runs it before its scan, so a failing guard stops the publish too
//! (Codex on #1708). std alone, so rustc builds it in a second.
//!
//!   own_builds_guard <Dockerfile> <own-builds.txt>   prints each problem, exits 1 on any
//!
//! It reads instructions, not shells: a RUN that later rewrites a file, or
//! the order of whole-tree copies (`COPY --from=ours / /`), it cannot see.
//! The image's Dockerfile copies each own build once, from its stage, into
//! the tree it carries last.

/// A file the image builds here: where it lands in the image, its stage, and
/// where the stage leaves it.
#[derive(Debug, Clone, PartialEq)]
pub struct Own {
    pub image: String,
    pub stage: String,
    pub built: String,
}

/// own-builds.txt: `<the file in the image> <its stage> <the file in the
/// stage>` a line, `#` comments and blank lines aside.
pub fn listed(text: &str) -> Result<Vec<Own>, String> {
    let mut own = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match line.split_whitespace().collect::<Vec<_>>()[..] {
            [image, stage, built] if image.starts_with('/') && built.starts_with('/') && !image.ends_with('/') && !built.ends_with('/') => {
                own.push(Own { image: image.into(), stage: stage.to_lowercase(), built: built.into() })
            }
            _ => return Err(format!("line {}: `<the file in the image> <its stage> <the file in the stage>`, absolute files", n + 1)),
        }
    }
    Ok(own)
}

/// One instruction: its stage (the name a FROM gives it, lowercased as
/// BuildKit does, or its index), its keyword in capitals, its text
/// (continuations joined), and the stage's WORKDIR where it stands.
#[derive(Debug)]
pub struct Step {
    pub stage: String,
    pub keyword: String,
    pub text: String,
    pub workdir: String,
}

impl Step {
    fn words(&self) -> Vec<&str> {
        self.text.split_whitespace().collect()
    }
}

/// `path` against `base`, normalized; "$" when either holds a variable,
/// which this cannot resolve (Codex's second round on #1708).
fn joined(base: &str, path: &str) -> String {
    if path.contains('$') || (base.contains('$') && !path.starts_with('/')) {
        return String::from("$");
    }
    let full = if path.starts_with('/') { path.to_string() } else { format!("{}/{path}", base.trim_end_matches('/')) };
    let mut parts: Vec<&str> = Vec::new();
    for p in full.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    let mut out = format!("/{}", parts.join("/"));
    if (path.ends_with('/') || path == "." || path.ends_with("/.")) && out != "/" {
        out.push('/');
    }
    out
}

pub fn steps(dockerfile: &str) -> Vec<Step> {
    let mut out = Vec::new();
    let mut stage = String::from("(before any FROM)");
    let mut stages = 0usize;
    let mut workdir = String::from("/");
    let mut lines = dockerfile.lines();
    // bounded: each line is read once
    while let Some(first) = lines.next() {
        let trimmed = first.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut text = trimmed.trim_end_matches('\\').to_string();
        let mut open = trimmed.ends_with('\\');
        while open {
            let Some(next) = lines.next() else { break };
            let next = next.trim();
            if next.starts_with('#') {
                continue;
            }
            text.push(' ');
            text.push_str(next.trim_end_matches('\\'));
            open = next.ends_with('\\');
        }
        // a heredoc's body runs to its delimiter's own line, and is no instruction
        for w in text.split_whitespace() {
            if let Some(rest) = w.strip_prefix("<<") {
                let delimiter = rest.trim_start_matches('-').trim_matches(|c| c == '\'' || c == '"');
                if !delimiter.is_empty() {
                    for body in lines.by_ref() {
                        if body.trim() == delimiter {
                            break;
                        }
                    }
                }
            }
        }
        let keyword = text.split_whitespace().next().unwrap_or("").to_uppercase();
        if keyword == "FROM" {
            stages += 1;
            let words: Vec<&str> = text.split_whitespace().collect();
            stage = match words.iter().position(|w| w.eq_ignore_ascii_case("AS")) {
                Some(i) if i + 1 < words.len() => words[i + 1].to_lowercase(),
                _ => format!("{}", stages - 1),
            };
            workdir = String::from("/");
        }
        if keyword == "WORKDIR" {
            let to = text.split_whitespace().nth(1).unwrap_or("/").trim_matches('"');
            workdir = joined(&workdir, to);
        }
        out.push(Step { stage: stage.clone(), keyword, text, workdir: workdir.clone() });
    }
    out
}

/// A COPY's or an ADD's flags, sources and destination (JSON form too), the
/// destination made absolute against its WORKDIR.
fn copy_parts(step: &Step) -> (Vec<String>, Vec<String>, String) {
    let words = step.words();
    let flags: Vec<String> = words[1..].iter().take_while(|w| w.starts_with("--")).map(|w| w.to_lowercase()).collect();
    let rest = words[1 + flags.len()..].join(" ");
    let args: Vec<String> = if rest.starts_with('[') && rest.ends_with(']') {
        rest[1..rest.len() - 1].split(',').map(|a| a.trim().trim_matches('"').to_string()).filter(|a| !a.is_empty()).collect()
    } else {
        rest.split_whitespace().map(str::to_string).collect()
    };
    let Some((dest, sources)) = args.split_last() else { return (flags, Vec::new(), String::new()) };
    let dir = dest.ends_with('/') || dest == "." || sources.len() > 1;
    let mut dest = joined(&step.workdir, dest);
    if dir && dest != "$" && !dest.ends_with('/') {
        dest.push('/');
    }
    (flags, sources.to_vec(), dest)
}

fn from_of(flags: &[String]) -> Option<String> {
    flags.iter().find_map(|f| f.strip_prefix("--from=").map(|v| v.trim_matches(|c| c == '"' || c == '\'').to_lowercase()))
}

/// Whether copying `source` to `dest` puts the stage's `built` at `image`.
fn lands(source: &str, dest: &str, built: &str, image: &str) -> bool {
    if source == built && (dest == image || (dest.ends_with('/') && format!("{dest}{}", name(source)) == image)) {
        return true;
    }
    // a directory's contents into a directory
    if let (Some(dir), true) = (source.strip_suffix('/'), dest.ends_with('/')) {
        return built.strip_prefix(dir).and_then(|r| r.strip_prefix('/')).is_some_and(|rel| format!("{dest}{rel}") == image);
    }
    false
}

fn name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

/// The problems a stage's mounts make: only an explicit cache mount, from
/// nowhere, is no input (a mount's type is bind when unnamed).
fn mount_problems(step: &Step) -> Vec<String> {
    // quotes off, and an option's continuation (`type=cache,\` then `id=…`) rejoined
    let mut flat = step.text.replace(['"', '\''], "");
    while flat.contains(", ") {
        flat = flat.replace(", ", ",");
    }
    let mut found = Vec::new();
    for w in flat.split_whitespace() {
        let lower = w.to_lowercase();
        if lower == "--mount" {
            found.push(format!("a mount in a form it does not read: {}", step.text));
        } else if let Some(spec) = lower.strip_prefix("--mount=") {
            let pairs: Vec<(&str, &str)> = spec.split(',').filter(|p| !p.is_empty()).map(|p| p.split_once('=').unwrap_or((p, ""))).collect();
            // BuildKit takes an option's last value: one given twice is refused
            // (Codex's second round on #1708)
            if let Some((k, _)) = pairs.iter().enumerate().find_map(|(i, (k, _))| pairs[..i].iter().any(|(j, _)| j == k).then_some((k, i))) {
                found.push(format!("a mount with its option `{k}` twice: {}", step.text));
                continue;
            }
            let kind = pairs.iter().find(|(k, _)| *k == "type").map(|(_, v)| *v).unwrap_or("bind");
            let from = pairs.iter().any(|(k, _)| matches!(*k, "from" | "source" | "src"));
            if kind != "cache" || from {
                found.push(format!("a mount not a cache of its own (type={kind}{}): {}", if from { ", from elsewhere" } else { "" }, step.text));
            }
        }
    }
    found
}

/// What breaks the exemption, each in a sentence; none when it holds.
pub fn problems(dockerfile: &str, own: &[Own]) -> Vec<String> {
    let all = steps(dockerfile);
    let stage_names: Vec<&str> = all.iter().filter(|s| s.keyword == "FROM").map(|s| s.stage.as_str()).collect();
    let mut found = Vec::new();
    for o in own {
        let stage: Vec<&Step> = all.iter().filter(|s| s.stage == o.stage).collect();
        let Some(from) = stage.first().filter(|s| s.keyword == "FROM") else {
            found.push(format!("{}: its stage `{}` is not in the Dockerfile", o.image, o.stage));
            continue;
        };
        let base = from.words()[1..].iter().find(|w| !w.starts_with("--")).map(|w| w.to_lowercase()).unwrap_or_default();
        if base.contains('$') || stage_names.contains(&base.as_str()) {
            found.push(format!("{}: stage `{}` FROM `{base}`, not a fixed public image", o.image, o.stage));
        }
        for s in &stage[1..] {
            match s.keyword.as_str() {
                "ARG" => found.push(format!("{}: stage `{}` takes a build argument: {}", o.image, o.stage, s.text)),
                "ENV" if s.text.contains('$') => found.push(format!("{}: stage `{}` sets an ENV from a variable: {}", o.image, o.stage, s.text)),
                "ADD" => found.push(format!("{}: stage `{}` ADDs (a URL, or from outside the repository): {}", o.image, o.stage, s.text)),
                "COPY" if from_of(&copy_parts(s).0).is_some() => {
                    found.push(format!("{}: stage `{}` COPYs --from another stage or image: {}", o.image, o.stage, s.text))
                }
                "ONBUILD" => found.push(format!("{}: stage `{}` has an ONBUILD: {}", o.image, o.stage, s.text)),
                _ => {}
            }
            for p in mount_problems(s) {
                found.push(format!("{}: stage `{}` mounts a secret, ssh, or another stage's files ({p})", o.image, o.stage));
            }
        }
        // copied into the image from its stage, and by nothing else
        let mut from_its_stage = false;
        for s in all.iter().filter(|s| s.keyword == "COPY" || s.keyword == "ADD") {
            let (flags, sources, dest) = copy_parts(s);
            if dest == "$" {
                found.push(format!("{}: a copy whose destination depends on a variable, which could be it: {}", o.image, s.text));
                continue;
            }
            if dest == "/" {
                continue; // a whole tree's carry (`COPY --from=ours / /`): what was copied into it is checked
            }
            let from = from_of(&flags);
            for source in &sources {
                if s.keyword == "COPY" && from.as_deref() == Some(o.stage.as_str()) && lands(source, &dest, &o.built, &o.image) {
                    from_its_stage = true;
                    continue;
                }
                let writes = dest == o.image
                    || (dest.ends_with('/') && o.image.strip_prefix(dest.as_str()).is_some_and(|rest| rest == name(source) || (source.ends_with('/') && !rest.is_empty())));
                if writes {
                    found.push(format!("{}: written by another copy too: {}", o.image, s.text));
                }
            }
        }
        if !from_its_stage {
            found.push(format!("{}: is not copied into the image from stage `{}` ({})", o.image, o.stage, o.built));
        }
    }
    found
}

#[cfg(not(test))]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(dockerfile), Some(list)) = (args.get(1), args.get(2)) else {
        eprintln!("usage: own_builds_guard <Dockerfile> <own-builds.txt>");
        std::process::exit(2);
    };
    let read = |p: &str| std::fs::read_to_string(p).unwrap_or_else(|e| {
        eprintln!("{p}: {e}");
        std::process::exit(2)
    });
    let own = listed(&read(list)).unwrap_or_else(|e| {
        eprintln!("{list}: {e}");
        std::process::exit(2)
    });
    let found = problems(&read(dockerfile), &own);
    for f in &found {
        println!("::error title=own builds::{f}");
    }
    if !found.is_empty() {
        std::process::exit(1);
    }
    println!("own builds: {} files, each from a stage with no secret input", own.len());
}
