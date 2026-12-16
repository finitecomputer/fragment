//! The Hermes image's own builds (.github/secret-scan/own-builds.txt): the
//! files it compiles from this repository in its own stages, whose matches
//! the secret scan lets through whatever their value (scan.sh). Their guard
//! (.github/secret-scan/own_builds_guard.rs, std alone) runs here, on every
//! `cargo xtask check`, and in each Docker-lane leg before its scan: the
//! exemption breaks the moment a stage takes a secret input.

#[cfg(test)]
#[path = "../../../.github/secret-scan/own_builds_guard.rs"]
mod guard;

#[cfg(test)]
mod tests {
    use super::guard::{listed, problems, Own};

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
    --mount=type=cache,id=cli-target,target=/src/target \\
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
WORKDIR /opt
";

    fn cli() -> Vec<Own> {
        vec![Own { image: "/usr/local/bin/fragment".into(), stage: "cli".into(), built: "/out/fragment".into() }]
    }

    /// Goal: each way a stage could take a secret input, or its file arrive
    /// otherwise, breaks the exemption, named. Valid: a stage of the repo's
    /// files, crates.io and its own cache mounts, its file copied in once
    /// (and a heredoc's body, which is no instruction). Invalid, each alone:
    /// a secret mount (plain, quoted, its options split across lines, its
    /// type not first), an ssh mount, a bind (named, or by default) from
    /// another stage, an ARG, an ENV from a variable, an ADD, a COPY --from,
    /// an ONBUILD, a FROM through a variable or another stage (its alias in
    /// any case), a second writer of the file (plain, JSON form, or relative
    /// to a WORKDIR), and none (Codex on #1708).
    #[test]
    fn a_secret_input_breaks_the_exemption() {
        assert_eq!(problems(CLEAN, &cli()), Vec::<String>::new(), "the clean stage passes");
        let after_workdir = |line: &str| CLEAN.replacen("WORKDIR /src\n", &format!("WORKDIR /src\n{line}\n"), 1);
        let at_end = |line: &str| format!("{CLEAN}{line}\n");
        for (what, dockerfile, says) in [
            ("a secret mount", CLEAN.replacen("RUN --mount=type=cache,", "RUN --mount=type=secret,id=token --mount=type=cache,", 1), "mounts a secret"),
            ("a quoted secret mount", after_workdir("RUN \"--mount=type=secret,id=token\" true"), "mounts a secret"),
            ("a secret mount split across lines", after_workdir("RUN --mount=id=token,\\\n    type=secret true"), "mounts a secret"),
            ("a secret mount, its type not first", after_workdir("RUN --mount=id=token,TYPE=SECRET true"), "mounts a secret"),
            ("a mount in another form", after_workdir("RUN --mount type=secret,id=token true"), "mounts a secret"),
            ("an ssh mount", after_workdir("RUN --mount=type=ssh git fetch"), "mounts a secret"),
            ("a bind from another stage", after_workdir("RUN --mount=type=bind,from=downloads,target=/t true"), "mounts a secret"),
            ("a default bind from another stage", after_workdir("RUN --mount=from=downloads,target=/t true"), "mounts a secret"),
            ("a build argument", after_workdir("ARG TOKEN"), "build argument"),
            ("an ENV from a variable", after_workdir("ENV KEY=${TOKEN}"), "ENV from a variable"),
            ("an ADD", after_workdir("ADD https://example.invalid/key /key"), "ADDs"),
            ("a COPY --from", after_workdir("COPY --from=downloads /tool /tool"), "COPYs --from"),
            ("an ONBUILD", after_workdir("ONBUILD RUN true"), "ONBUILD"),
            ("a FROM through a variable", CLEAN.replacen("FROM rust:1.99-alpine AS cli", "FROM ${BASE} AS cli", 1), "not a fixed public image"),
            ("a FROM another stage", CLEAN.replacen("FROM rust:1.99-alpine AS cli", "FROM downloads AS cli", 1), "not a fixed public image"),
            (
                "a FROM another stage, its alias in another case",
                CLEAN.replacen("FROM alpine:3.20 AS downloads", "FROM alpine:3.20 AS Downloads", 1).replacen("FROM rust:1.99-alpine AS cli", "FROM downloads AS cli", 1),
                "not a fixed public image",
            ),
            ("a second writer", at_end("COPY --from=downloads /tool /usr/local/bin/fragment"), "another copy"),
            ("a second writer, JSON form", at_end("COPY --from=downloads [\"/tool\", \"/usr/local/bin/fragment\"]"), "another copy"),
            ("a second writer, relative to its WORKDIR", at_end("WORKDIR /usr/local/bin\nCOPY --from=downloads /tool fragment"), "another copy"),
            ("a second writer into its directory", at_end("COPY --from=downloads /fragment /usr/local/bin/"), "another copy"),
            ("no copy in", CLEAN.replacen("COPY --from=cli /out/fragment /usr/local/bin/fragment\n", "", 1), "is not copied"),
            ("a mount's type given twice, secret last", after_workdir("RUN --mount=type=cache,id=c,type=secret true"), "twice"),
            ("a WORKDIR from a variable, then a relative copy", at_end("WORKDIR $BIN\nCOPY --from=downloads /tool fragment"), "depends on a variable"),
            ("a destination from a variable", at_end("COPY --from=downloads /tool ${DEST}"), "depends on a variable"),
        ] {
            let found = problems(&dockerfile, &cli());
            assert!(found.iter().any(|p| p.contains(says)), "{what}: expected a problem saying {says:?}, found {found:?}");
        }
        // a directory's contents land each file: the bridge from `build`'s /out/
        let dir = "FROM rust:1.99-alpine AS build\nCOPY images images\nFROM scratch AS ours\nCOPY --from=build /out/ /opt/fragment/bin/\n";
        let bridge = vec![Own { image: "/opt/fragment/bin/fragment-bridge".into(), stage: "build".into(), built: "/out/fragment-bridge".into() }];
        assert_eq!(problems(dir, &bridge), Vec::<String>::new());
        // a stage named in another case is the same stage
        let mixed = CLEAN.replacen("FROM rust:1.99-alpine AS cli", "FROM rust:1.99-alpine AS CLI", 1);
        assert_eq!(problems(&mixed, &cli()), Vec::<String>::new());
        assert!(listed("/a cli /b\n").is_ok() && listed("/a cli\n").is_err() && listed("a cli /b\n").is_err() && listed("/a/ cli /b\n").is_err());
    }
}
