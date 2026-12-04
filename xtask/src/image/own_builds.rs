//! The Hermes image's own builds (.github/secret-scan/own-builds.txt): the
//! files it compiles from this repository in its own stages, whose matches
//! the secret scan lets through whatever their value (scan.sh). That holds
//! only while each such stage takes no secret input, so a host test holds it
//! to that, and the exemption breaks the moment it stops being true.
//!
//! What it reads cannot see a RUN that later rewrites a file, or the order
//! of whole-tree copies (`COPY --from=ours / /`): the image's Dockerfile
//! copies each own build once, from its stage, into the tree it copies last.

#[cfg(test)]
mod tests {
    /// A file the image builds here: where it lands in the image, its stage,
    /// and where the stage leaves it.
    #[derive(Debug, Clone, PartialEq)]
    struct Own {
        image: String,
        stage: String,
        built: String,
    }

    /// own-builds.txt: `<the file in the image> <its stage> <the file in the
    /// stage>` a line, `#` comments and blank lines aside.
    fn listed(text: &str) -> Result<Vec<Own>, String> {
        let mut own = Vec::new();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            match line.split_whitespace().collect::<Vec<_>>()[..] {
                [image, stage, built] if image.starts_with('/') && built.starts_with('/') && !image.ends_with('/') && !built.ends_with('/') => {
                    own.push(Own { image: image.into(), stage: stage.into(), built: built.into() })
                }
                _ => return Err(format!("line {}: `<the file in the image> <its stage> <the file in the stage>`, absolute files", n + 1)),
            }
        }
        Ok(own)
    }

    /// One instruction: its stage (the name a FROM gives it, or its index),
    /// its keyword in capitals, and its words (continuations joined; a
    /// heredoc's body, being no instruction, left out).
    #[derive(Debug)]
    struct Step {
        stage: String,
        keyword: String,
        words: Vec<String>,
    }

    fn steps(dockerfile: &str) -> Vec<Step> {
        let mut out = Vec::new();
        let mut stage = String::from("(before any FROM)");
        let mut stages = 0usize;
        let mut lines = dockerfile.lines();
        // bounded: each line is read once
        while let Some(first) = lines.next() {
            let trimmed = first.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let mut logical = trimmed.trim_end_matches('\\').to_string();
            let mut open = trimmed.ends_with('\\');
            while open {
                let Some(next) = lines.next() else { break };
                let next = next.trim();
                if next.starts_with('#') {
                    continue;
                }
                logical.push(' ');
                logical.push_str(next.trim_end_matches('\\'));
                open = next.ends_with('\\');
            }
            let words: Vec<String> = logical.split_whitespace().map(str::to_string).collect();
            // a heredoc's body runs to its delimiter's own line
            for w in &words {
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
            let keyword = words[0].to_uppercase();
            if keyword == "FROM" {
                stages += 1;
                stage = match words.iter().position(|w| w.eq_ignore_ascii_case("AS")) {
                    Some(i) if i + 1 < words.len() => words[i + 1].clone(),
                    _ => format!("{}", stages - 1),
                };
            }
            out.push(Step { stage: stage.clone(), keyword, words });
        }
        out
    }

    /// A COPY's or an ADD's flags, sources and destination.
    fn copy_parts(step: &Step) -> (Vec<&str>, Vec<&str>, &str) {
        let args: Vec<&str> = step.words[1..].iter().map(String::as_str).collect();
        let flags: Vec<&str> = args.iter().copied().filter(|a| a.starts_with("--")).collect();
        let rest: Vec<&str> = args.iter().copied().filter(|a| !a.starts_with("--")).collect();
        let (dest, sources) = rest.split_last().map(|(d, s)| (*d, s.to_vec())).unwrap_or(("", Vec::new()));
        (flags, sources, dest)
    }

    fn from_of<'a>(flags: &[&'a str]) -> Option<&'a str> {
        flags.iter().find_map(|f| f.strip_prefix("--from="))
    }

    /// Whether copying `source` to `dest` puts the stage's `built` at `image`.
    fn lands(source: &str, dest: &str, built: &str, image: &str) -> bool {
        if source == built && dest == image {
            return true;
        }
        // a directory's contents into a directory
        if let (Some(dir), true) = (source.strip_suffix('/'), dest.ends_with('/')) {
            return built.strip_prefix(dir).and_then(|r| r.strip_prefix('/')).is_some_and(|rel| format!("{dest}{rel}") == image);
        }
        false
    }

    /// What breaks the exemption, each in a sentence; none when it holds.
    fn problems(dockerfile: &str, own: &[Own]) -> Vec<String> {
        let all = steps(dockerfile);
        let stage_names: Vec<&str> = all.iter().filter(|s| s.keyword == "FROM").map(|s| s.stage.as_str()).collect();
        let mut found = Vec::new();
        for o in own {
            let stage: Vec<&Step> = all.iter().filter(|s| s.stage == o.stage).collect();
            let Some(from) = stage.first().filter(|s| s.keyword == "FROM") else {
                found.push(format!("{}: its stage `{}` is not in the Dockerfile", o.image, o.stage));
                continue;
            };
            let base = from.words[1..].iter().find(|w| !w.starts_with("--")).map(String::as_str).unwrap_or("");
            if base.contains('$') || stage_names.contains(&base) {
                found.push(format!("{}: stage `{}` FROM `{base}`, not a fixed public image", o.image, o.stage));
            }
            for s in &stage[1..] {
                let line = s.words.join(" ");
                match s.keyword.as_str() {
                    "ARG" => found.push(format!("{}: stage `{}` takes a build argument: {line}", o.image, o.stage)),
                    "ENV" if line.contains('$') => found.push(format!("{}: stage `{}` sets an ENV from a variable: {line}", o.image, o.stage)),
                    "ADD" => found.push(format!("{}: stage `{}` ADDs (a URL, or from outside the repository): {line}", o.image, o.stage)),
                    "COPY" if from_of(&copy_parts(s).0).is_some() => {
                        found.push(format!("{}: stage `{}` COPYs --from another stage or image: {line}", o.image, o.stage))
                    }
                    _ => {}
                }
                for m in s.words.iter().filter_map(|w| w.to_lowercase().strip_prefix("--mount=").map(str::to_string)) {
                    let secret = m.split(',').any(|kv| kv == "type=secret" || kv == "type=ssh");
                    let elsewhere = m.split(',').any(|kv| kv == "type=bind") && m.split(',').any(|kv| kv.starts_with("from=") || kv.starts_with("source=/"));
                    if secret || elsewhere {
                        found.push(format!("{}: stage `{}` mounts a secret, ssh, or another stage's files: {line}", o.image, o.stage));
                    }
                }
            }
            // copied into the image from its stage, and by nothing else
            let mut from_its_stage = false;
            for s in all.iter().filter(|s| s.keyword == "COPY" || s.keyword == "ADD") {
                let (flags, sources, dest) = copy_parts(s);
                if dest == "/" {
                    continue; // a whole tree's carry (`COPY --from=ours / /`): what was copied into it is checked
                }
                let from = from_of(&flags);
                for source in &sources {
                    let ours = s.keyword == "COPY" && from == Some(o.stage.as_str()) && lands(source, dest, &o.built, &o.image);
                    if ours {
                        from_its_stage = true;
                        continue;
                    }
                    let name = source.trim_end_matches('/').rsplit('/').next().unwrap_or("");
                    let writes = dest == o.image
                        || (dest.ends_with('/') && o.image.strip_prefix(dest).is_some_and(|rest| rest == name || (source.ends_with('/') && !rest.is_empty())));
                    if writes {
                        found.push(format!("{}: written by another copy too: {}", o.image, s.words.join(" ")));
                    }
                }
            }
            if !from_its_stage {
                found.push(format!("{}: is not copied into the image from stage `{}` ({})", o.image, o.stage, o.built));
            }
        }
        found
    }

    /// Goal (SHIP IT, 2026-12-03): the secret scan's exemption for the
    /// image's own builds holds only while their stages take no secret
    /// input, so this fails the moment one does. Method: the image's
    /// Dockerfile against own-builds.txt. Valid: today's, none. Invalid: see
    /// `a_secret_input_breaks_the_exemption`.
    #[test]
    fn own_builds_take_no_secret_input() {
        let root = crate::devstack::repo_root();
        let own = listed(&std::fs::read_to_string(root.join(".github/secret-scan/own-builds.txt")).expect("own-builds.txt")).expect("its lines");
        assert!(own.iter().any(|o| o.image == "/usr/local/bin/fragment" && o.stage == "cli"), "the CLI is listed: {own:?}");
        let dockerfile = std::fs::read_to_string(root.join("images/hermes/Dockerfile")).expect("the Dockerfile");
        let found = problems(&dockerfile, &own);
        assert!(found.is_empty(), "the secret scan's own builds take a secret input, or arrive otherwise (own-builds.txt):\n{}", found.join("\n"));
    }

    const CLEAN: &str = "\
ARG HERMES=example/hermes:1@sha256:00
FROM rust:1.99-alpine AS cli
WORKDIR /src
# a comment
COPY Cargo.toml Cargo.lock ./
COPY cli cli
RUN --mount=type=cache,id=cli-registry,target=/usr/local/cargo/registry \\
    cargo build --release --locked -p fragment-cli \\
 && mkdir -p /out && cp target/release/fragment /out/
FROM alpine:3.20 AS downloads
ADD --checksum=sha256:00 https://example.invalid/tool /tool
FROM ${HERMES} AS hermes
RUN <<'EOF'
ARG not-an-instruction
COPY --from=elsewhere /usr/local/bin/fragment /usr/local/bin/fragment
EOF
FROM scratch AS ours
COPY --from=cli /out/fragment /usr/local/bin/fragment
COPY --chmod=755 <<'EOF' /opt/fragment/bin/helper
#!/bin/sh
EOF
FROM scratch
COPY --from=hermes / /
COPY --from=ours / /
";

    fn cli() -> Vec<Own> {
        vec![Own { image: "/usr/local/bin/fragment".into(), stage: "cli".into(), built: "/out/fragment".into() }]
    }

    /// Goal: each way a stage could take a secret input, or its file arrive
    /// otherwise, breaks the exemption, named. Valid: a stage of the repo's
    /// files, crates.io and cache mounts, its file copied in once (and a
    /// heredoc's body, which is no instruction). Invalid, each alone: a
    /// secret mount, an ssh mount, a bind mount from another stage, an ARG,
    /// an ENV from a variable, an ADD, a COPY --from, a FROM through a
    /// variable or another stage, a second writer of the file, and none.
    #[test]
    fn a_secret_input_breaks_the_exemption() {
        assert_eq!(problems(CLEAN, &cli()), Vec::<String>::new(), "the clean stage passes");
        let after_workdir = |line: &str| CLEAN.replacen("WORKDIR /src\n", &format!("WORKDIR /src\n{line}\n"), 1);
        for (what, dockerfile, says) in [
            ("a secret mount", CLEAN.replacen("RUN --mount=type=cache,", "RUN --mount=type=secret,id=token --mount=type=cache,", 1), "mounts a secret"),
            ("an ssh mount", after_workdir("RUN --mount=type=ssh git fetch"), "mounts a secret"),
            ("a bind from another stage", after_workdir("RUN --mount=type=bind,from=downloads,target=/t true"), "mounts a secret"),
            ("a build argument", after_workdir("ARG TOKEN"), "build argument"),
            ("an ENV from a variable", after_workdir("ENV KEY=${TOKEN}"), "ENV from a variable"),
            ("an ADD", after_workdir("ADD https://example.invalid/key /key"), "ADDs"),
            ("a COPY --from", after_workdir("COPY --from=downloads /tool /tool"), "COPYs --from"),
            ("a FROM through a variable", CLEAN.replacen("FROM rust:1.99-alpine AS cli", "FROM ${BASE} AS cli", 1), "not a fixed public image"),
            ("a FROM another stage", CLEAN.replacen("FROM rust:1.99-alpine AS cli", "FROM downloads AS cli", 1), "not a fixed public image"),
            ("a second writer", CLEAN.replacen("COPY --from=ours / /", "COPY --from=downloads /tool /usr/local/bin/fragment\nCOPY --from=ours / /", 1), "another copy"),
            ("no copy in", CLEAN.replacen("COPY --from=cli /out/fragment /usr/local/bin/fragment\n", "", 1), "is not copied"),
        ] {
            let found = problems(&dockerfile, &cli());
            assert!(found.iter().any(|p| p.contains(says)), "{what}: expected a problem saying {says:?}, found {found:?}");
        }
        // a directory's contents land each file: the bridge from `build`'s /out/
        let dir = "FROM rust:1.99-alpine AS build\nCOPY images images\nFROM scratch AS ours\nCOPY --from=build /out/ /opt/fragment/bin/\n";
        let bridge = vec![Own { image: "/opt/fragment/bin/fragment-bridge".into(), stage: "build".into(), built: "/out/fragment-bridge".into() }];
        assert_eq!(problems(dir, &bridge), Vec::<String>::new());
        assert!(listed("/a cli /b\n").is_ok() && listed("/a cli\n").is_err() && listed("a cli /b\n").is_err() && listed("/a/ cli /b\n").is_err());
    }
}
