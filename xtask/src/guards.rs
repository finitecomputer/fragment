//! Guards over the cell's source that its types alone cannot state.

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    /// Every `.rs` file under `cell/src`, by its path there, with its text.
    fn cell_sources() -> BTreeMap<String, String> {
        let root = crate::devstack::repo_root().join("cell/src");
        let mut files = BTreeMap::new();
        let mut dirs = vec![root.clone()];
        // bounded: the cell's own tree
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).expect("cell/src reads") {
                let path = entry.expect("an entry").path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let rel = path.strip_prefix(&root).expect("under cell/src").to_string_lossy().into_owned();
                    files.insert(rel, std::fs::read_to_string(&path).expect("a source file"));
                }
            }
        }
        assert!(files.len() > 20 && files.contains_key("auth.rs"), "the cell's sources were found");
        files
    }

    /// Where `needle` occurs in the cell, by file, ignoring comments.
    fn uses(files: &BTreeMap<String, String>, needle: &str) -> BTreeMap<String, usize> {
        let mut found = BTreeMap::new();
        for (path, text) in files {
            let n = text.lines().filter(|l| !l.trim_start().starts_with("//")).filter(|l| l.contains(needle)).count();
            if n > 0 {
                found.insert(path.clone(), n);
            }
        }
        found
    }

    fn only(file: &str, n: usize) -> BTreeMap<String, usize> {
        BTreeMap::from([(file.to_string(), n)])
    }

    /// Goal: a browser round trip finishes only in the browser that began
    /// it (docs/api.md, Sign-in; audit H3), and the cell's types say so:
    /// `auth::Bound` has private fields, so no other module can make one,
    /// and what finishes a round trip takes one. This holds what the types
    /// cannot: that `auth.rs` makes a `Bound` in `trip_bound` alone, from
    /// the request's own cookie; that its fields stay private; that no
    /// other file reads a round trip's cookie or compares states; and that
    /// the finished round trips (`Exchange`, `computer::SignedIn`) are made
    /// only from a `Bound` and are never `Deserialize`. Method: the cell's
    /// source, read.
    #[test]
    fn a_round_trip_is_bound_only_by_its_request() {
        let files = cell_sources();
        let auth = &files["auth.rs"];
        assert!(
            auth.contains("pub(crate) struct Bound {\n    trip: Trip,\n    state: String,\n}"),
            "Bound's fields are private to auth.rs, and it derives nothing (no Clone, no Deserialize)"
        );
        assert!(!auth.contains("#[derive(Clone)]\npub(crate) struct Bound") && !auth.contains("Deserialize)]\npub(crate) struct Bound"), "Bound derives nothing");
        assert_eq!(uses(&files, "Bound { trip"), only("auth.rs", 1), "a Bound is made once, in trip_bound");
        let made_at = auth.find("Bound { trip").expect("made");
        let trip_bound = auth.find("pub(crate) fn trip_bound(req: &Request").expect("trip_bound reads the request");
        let next_fn = auth[trip_bound + 1..].find("\nfn ").or_else(|| auth[trip_bound + 1..].find("\npub")).map(|i| i + trip_bound + 1).unwrap_or(auth.len());
        assert!((trip_bound..next_fn).contains(&made_at), "inside trip_bound");
        assert_eq!(uses(&files, "same_state("), only("auth.rs", 1), "states are compared in trip_bound alone");
        assert_eq!(uses(&files, ".cookie()"), only("auth.rs", 3), "a round trip's cookie is set, spent and read in auth.rs alone");
        for cookie in ["\"fragment_login\"", "\"fragment_switch\"", "\"fragment_own_key\"", "\"fragment_connection\""] {
            assert!(uses(&files, cookie).is_empty(), "{cookie} is named by fragment_core::roundtrip alone");
        }
        // the finished round trips: made from a Bound, never decoded
        let calls = &files["registry/calls.rs"];
        assert!(calls.contains("#[derive(Serialize)]\n#[serde(rename_all = \"camelCase\")]\npub(crate) struct Exchange {\n    state: String,"), "Exchange is Serialize only, its fields private");
        assert_eq!(uses(&files, "Exchange { state"), only("registry/calls.rs", 1), "an Exchange is made in Exchange::of alone");
        assert!(calls.contains("pub(crate) fn of(bound: crate::auth::Bound,"), "from a Bound");
        assert!(calls.contains("#[derive(Serialize)]\npub(crate) struct FinishConnection {\n    state: String,"), "connection completion is Serialize only with private fields");
        assert_eq!(uses(&files, "FinishConnection::of("), only("connections.rs", 1));
        assert_eq!(uses(&files, "keys::connection_exchange("), only("registry/connection_signin.rs", 1));
        assert_eq!(uses(&files, "keys::pipes_import("), only("registry/connection_signin.rs", 1));
        assert!(uses(&files, "pipes_authorize(").is_empty(), "no legacy authorization bypass");
        // an own key's sign-in is its person's Vault's (M16): a SignedIn derives nothing
        let vault = &files["vault.rs"];
        assert!(vault.contains("makes one, from its `Bound`: its fields are private.\npub(crate) struct SignedIn {\n    person: String,"), "SignedIn derives nothing, its fields private");
        assert_eq!(uses(&files, "SignedIn { person"), only("vault.rs", 1), "a SignedIn is made in SignedIn::of alone");
        assert!(vault.contains("pub(crate) fn of(bound: crate::auth::Bound,"), "from a Bound");
        // one begun before the move is its computer's, asked through vault.rs `signed_in` alone
        // (its route defined once, with the computer's calls: computer/calls.rs)
        assert_eq!(uses(&files, "\"/computer/signed-in\""), only("computer/calls.rs", 1), "the computer's signed-in route is defined once");
        assert_eq!(uses(&files, "calls::SignedIn {"), only("computer.rs", 1), "the computer's signed-in is asked through signed_in alone (and answered by the computer)");
        assert_eq!(uses(&files, "computer::signed_in("), only("vault.rs", 1), "the computer's signed-in is asked for a sign-in its person's Vault holds none of");
        assert!(Path::new(&crate::devstack::repo_root().join("crates/core/src/roundtrip.rs")).exists());
    }

    /// Goal: the Computer's object, which builds into a Wasm module of its
    /// own (cell/src/lib.rs, "One Worker, several Wasm modules"), reads its
    /// deployment through `config::Computer` and its calls' release through
    /// `config::Release`: never the cell's whole `Config`, whose build parses
    /// every setting the router needs, and never the router. Method: the
    /// object's files, read.
    #[test]
    fn the_computer_reads_its_own_settings() {
        let files = cell_sources();
        let object: BTreeMap<String, String> = files.into_iter().filter(|(path, _)| path.starts_with("computer/object")).collect();
        assert!(object.contains_key("computer/object.rs"), "the Computer's object is computer/object.rs");
        for needle in ["Config::from_env", "config::Config", "crate::route(", "platform_answer("] {
            assert!(uses(&object, needle).is_empty(), "the Computer's object names no {needle}");
        }
        assert_eq!(uses(&object, "crate::config::Computer::from_env(&env)"), BTreeMap::from([("computer/object.rs".to_string(), 1)]), "it reads its settings once, as it starts");
    }

    /// Goal: a platform object's schema changes only through its class's
    /// steps (crates/core/migrations, run by fragment_core::migrate), which
    /// the schema lock holds: no statement of the cell's makes, alters or
    /// drops a table, an index or a trigger, but the test levers that plant
    /// the shapes the runner must tell apart (schema.rs, its
    /// `schema-unversion` dropping what later steps made, columns too, and
    /// putting back step 1's index a later step replaced, and a list's
    /// `before-searched`). A `CREATE TABLE IF NOT EXISTS` in a module, as
    /// every object's schema was until 2026-10-19, never reaches an object
    /// made before it. Method: the cell's source, read.
    #[test]
    fn the_cell_changes_no_schema_outside_its_steps() {
        let files = cell_sources();
        let mut found: BTreeMap<String, usize> = BTreeMap::new();
        for needle in ["CREATE TABLE", "CREATE INDEX", "CREATE UNIQUE INDEX", "CREATE VIRTUAL TABLE", "CREATE TRIGGER", "ALTER TABLE", "DROP TABLE", "DROP INDEX", "DROP TRIGGER"] {
            for (file, n) in uses(&files, needle) {
                *found.entry(file).or_default() += n;
            }
        }
        let levers = BTreeMap::from([("principal.rs".to_string(), 2), ("schema.rs".to_string(), 9)]);
        assert_eq!(found, levers, "a schema changes by a step of its class's (crates/core/src/migrate.rs says how), not in the cell");
    }

    /// Goal: a type is written as JSON once (FIN-453 M7): an answer as
    /// `Response::from_json`, a call's body as `routed::call`'s,
    /// JavaScript's as `js::to_js`, never made a `serde_json::Value` first
    /// only to be written out again. What may make one is what edits it or
    /// hands it on as one: a computer's saves and a job's trigger, fields
    /// added (computer/object/levers.rs, jobs.rs); a job step's results and a file's
    /// content, the facet's arguments and a step's answer (jobs.rs,
    /// files.rs); the queues' messages, whose JSON stays `to_value`'s, keys
    /// sorted, byte for byte across releases (meter.rs, pipe.rs,
    /// deliveries.rs). clippy cannot hold this:
    /// `json!` writes through `to_value`. A `from_value` is clippy's
    /// (cell/clippy.toml). Method: the cell's source, read.
    #[test]
    fn a_type_is_made_a_value_only_to_be_edited() {
        // the name alone: `to_value::<T>(…)` is one too
        let made = uses(&cell_sources(), "to_value");
        let edited = BTreeMap::from([("computer/object/levers.rs", 1), ("deliveries.rs", 1), ("files.rs", 1), ("jobs.rs", 2), ("meter.rs", 1), ("pipe.rs", 1)].map(|(f, n)| (f.to_string(), n)));
        assert_eq!(made, edited, "write the type as JSON once (Response::from_json, routed::ask_object, js::to_js), not as a Value written out again");
    }

    /// Goal: a change to a call's shape between the Worker and a platform
    /// object, or between two objects, ships safely across a deploy
    /// (fragment_core::release; docs/MODEL.md, "Calls between releases"):
    /// every call into an object goes out through routed.rs, which stamps
    /// it with its caller's release, and every object's `fetch` checks
    /// that first, so another release's call is refused before it acts
    /// (2026-10-20: an old Registry exchanged a sign-in's WorkOS code for a
    /// new Worker that could not read its answer). The JavaScript calls
    /// the supervisor only with requests `InternalRoute.request` makes from
    /// its env, which stamps them too. Method: the cell's source, read.
    #[test]
    fn every_call_into_an_object_carries_its_release() {
        let files = cell_sources();
        assert_eq!(uses(&files, "durable_object("), only("routed.rs", 1), "an object is reached through routed::send alone");
        assert_eq!(uses(&files, "fetch_with_request("), only("routed.rs", 1), "and called there alone, stamped");
        // each class with the build that exports it (cell/src/lib.rs, "Two
        // Workers, one crate"): the cell's, or a Wasm module of its own; the
        // admin Worker's exports none
        let objects = [
            ("fragment.rs", "FragmentCell", "cell"),
            ("registry.rs", "RegistryCell", "cell"),
            ("principal.rs", "PrincipalCell", "cell"),
            ("ledger.rs", "LedgerCell", "cell"),
            ("computer/object.rs", "ComputerCell", "computer"),
            ("search_index/object.rs", "SearchIndexCell", "search_index"),
            ("vault.rs", "VaultCell", "cell"),
            ("migrations.rs", "MigrationsCell", "cell"),
        ];
        assert!(uses(&files, "#[durable_object").is_empty(), "every class's macro is cfg'd to its build");
        for (file, class, build) in objects {
            let text = &files[file];
            assert!(text.contains(&format!("#[cfg_attr(feature = \"{build}\", durable_object)]\npub struct {class} {{")), "{class} is exported by its build ({build}) alone");
            assert!(text.contains(&format!("#[cfg(feature = \"{build}\")]\nimpl DurableObject for {class} {{")), "{class} is an object in its build ({build}) alone");
            let at = text.find(&format!("impl DurableObject for {class} {{")).unwrap_or_else(|| panic!("{class} is a Durable Object"));
            let fetch = text[at..].find("    async fn fetch(&self, req: Request) -> Result<Response> {\n").unwrap_or_else(|| panic!("{class} answers fetch")) + at;
            let first = text[fetch..].lines().nth(1).unwrap_or_default();
            assert!(first.trim_start().starts_with("if let Some(refused) = crate::routed::refused(&req, "), "{class}'s fetch checks its caller's release before anything else, not: {first}");
            // then a deploy's probe (`/healthz/objects`), before its own routes
            let body = &text[fetch..];
            let (probe, route) = (body.find("crate::routed::probed(&req, &self.schema)?"), body.find("self.route(req)"));
            assert!(matches!((probe, route), (Some(p), Some(r)) if p < r), "{class}'s fetch answers a deploy's probe after its release check and before its routes");
        }
        let checked: BTreeMap<String, usize> = objects.iter().map(|(file, _, _)| (file.to_string(), 1)).collect();
        assert_eq!(uses(&files, "routed::refused(&req, "), checked, "each object checks once, in its fetch");
        assert_eq!(uses(&files, "routed::probed(&req, "), checked, "and answers a probe once, there");
        let entry = std::fs::read_to_string(crate::devstack::repo_root().join("cell/entry.mjs")).expect("entry.mjs reads");
        let code: Vec<&str> = entry.lines().filter(|l| !l.trim_start().starts_with("//")).collect();
        assert_eq!(code.iter().filter(|l| l.contains(" extends DurableObject {")).count(), objects.len(), "the platform's objects are the seven checked above");
        let made: Vec<&&str> = code.iter().filter(|l| l.contains("InternalRoute.request(")).collect();
        assert!(made.len() >= 3 && made.iter().all(|l| l.contains("InternalRoute.request(this.env, ") || l.contains("InternalRoute.request(env, ")), "the JavaScript's internal calls are stamped from its env: {made:?}");
        let called: Vec<&&str> = code.iter().filter(|l| l.contains("getByName(")).collect();
        assert!(!called.is_empty() && called.iter().all(|l| l.contains(".fetch(rs.InternalRoute.request(this.env, ")), "the JavaScript calls an object with a stamped request alone: {called:?}");
    }

    /// The value of a constant whose expression is integer literals
    /// multiplied (`15 * 60_000`, `60 * 60 * 1000`): `name` declared once in
    /// `text`, as `<head> <name><sep>` up to its `;`.
    fn constant(text: &str, head: &str, name: &str, sep: &str) -> i64 {
        let at = format!("{head} {name}{sep}");
        let lines: Vec<&str> = text.lines().filter(|l| l.trim_start().starts_with(&at)).collect();
        assert_eq!(lines.len(), 1, "{name} is declared once");
        let expr = lines[0].trim_start()[at.len()..].trim_end().trim_end_matches(';');
        expr.split('*').map(|n| n.trim().replace('_', "").parse::<i64>().unwrap_or_else(|_| panic!("{name}'s `{expr}` is integer literals multiplied"))).product()
    }

    /// Goal: the limits the shell copies (it reads no config of the cell's
    /// that carries them) say what their sources say, so the sidebar never
    /// drifts from them silently: proto's `LISTED_FRESH_MS` and
    /// `LISTED_UNREAD_MAX`, and the bridge's `TURN_IDLE_MS_MAX` and
    /// `PROMPT_TTL_MS_DEFAULT` (images/bridge/src/limits.rs: images/ is a
    /// workspace of its own, so its file is read); Settings' proto's
    /// `ROLE_MAX_CHARS` and the cell's computer's `AGENTS_MAX`; and the
    /// launcher's knowledge question's proto `search::IN_MAX` and
    /// `QUERY_MAX_BYTES`. Method: each copy and each Rust source, read and
    /// evaluated.
    #[test]
    fn the_shell_copies_its_limits() {
        let root = crate::devstack::repo_root();
        let shell = std::fs::read_to_string(root.join("cell/shell/chat-list.js")).expect("the shell reads");
        let bridge = std::fs::read_to_string(root.join("images/bridge/src/limits.rs")).expect("the bridge's limits read");
        assert_eq!(constant(&shell, "const", "LISTED_FRESH_MS", " = "), fragment_proto::limits::LISTED_FRESH_MS);
        assert_eq!(constant(&shell, "const", "UNREAD_MAX", " = "), i64::from(fragment_proto::limits::LISTED_UNREAD_MAX));
        for name in ["TURN_IDLE_MS_MAX", "PROMPT_TTL_MS_DEFAULT"] {
            assert_eq!(constant(&shell, "const", name, " = "), constant(&bridge, "pub const", name, ": u64 = "), "the shell's {name} is the bridge's");
        }
        // and the cell's, whose inbox says whether a member is at work in it
        let jobs = std::fs::read_to_string(root.join("cell/src/jobs.rs")).expect("the cell's jobs read");
        assert_eq!(constant(&jobs, "const", "TURN_IDLE_MS_MAX", ": i64 = "), constant(&bridge, "pub const", "TURN_IDLE_MS_MAX", ": u64 = "), "the cell's TURN_IDLE_MS_MAX is the bridge's");
        let settings = std::fs::read_to_string(root.join("cell/shell/agent-settings.js")).expect("the shell's agent settings read");
        let computer = std::fs::read_to_string(root.join("cell/src/computer/object.rs")).expect("the cell's computer reads");
        assert_eq!(constant(&settings, "const", "ROLE_MAX_CHARS", " = "), fragment_proto::limits::ROLE_MAX_CHARS as i64);
        assert_eq!(constant(&settings, "const", "AGENTS_MAX", " = "), constant(&computer, "const", "AGENTS_MAX", ": u64 = "), "the shell's AGENTS_MAX is a computer's");
        let launcher = std::fs::read_to_string(root.join("cell/shell/launcher.js")).expect("the shell's launcher reads");
        assert_eq!(constant(&launcher, "const", "KNOWLEDGE_IN_MAX", " = "), fragment_proto::search::IN_MAX as i64);
        assert_eq!(constant(&launcher, "const", "KNOWLEDGE_Q_MAX_BYTES", " = "), fragment_proto::search::QUERY_MAX_BYTES as i64);
    }

    /// Goal: the bridge, which cannot depend on proto yet (images/ is a
    /// workspace of its own), takes a message's files as the platform
    /// bounds them: its `ATTACHMENT_MAX_BYTES` is proto's `BLOB_MAX_BYTES`
    /// (a computer's files never meet a zone's limit) and its
    /// `ATTACHMENTS_MAX` is `FILES_PER_MESSAGE`; it asks a chat of at most
    /// `HELD_IDS_MAX` post ids at once, as the platform answers. Its
    /// `HERMES_MEDIA_MAX_BYTES` is Hermes' own, and no platform limit.
    /// Method: its file, read and evaluated.
    #[test]
    fn the_bridge_takes_files_as_the_platform_bounds_them() {
        let bridge = std::fs::read_to_string(crate::devstack::repo_root().join("images/bridge/src/limits.rs")).expect("the bridge's limits read");
        assert_eq!(constant(&bridge, "pub const", "ATTACHMENT_MAX_BYTES", ": u64 = "), fragment_proto::limits::BLOB_MAX_BYTES as i64);
        assert_eq!(constant(&bridge, "pub const", "ATTACHMENTS_MAX", ": usize = "), i64::from(fragment_proto::limits::FILES_PER_MESSAGE));
        assert_eq!(constant(&bridge, "pub const", "HELD_IDS_MAX", ": usize = "), fragment_proto::limits::HELD_IDS_MAX as i64);
    }

    /// Goal: a SimpleX door carries a reply's files as the platform bounds a
    /// message's (cell/door-rules.mjs `REPLY_FILES_MAX`, templates/simplex
    /// `FILES_MAX`: `FILES_PER_MESSAGE`), and its runner opens as many XFTP
    /// relays at once as a computer may (images/simplex-door `RELAYS_MAX`:
    /// `fragment_core::relay::OPEN_MAX`; images/ is a workspace of its own).
    /// Method: each copy, read and evaluated.
    #[test]
    fn a_door_carries_files_as_the_platform_bounds_them() {
        let root = crate::devstack::repo_root();
        let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap_or_else(|e| panic!("{p}: {e}"));
        let files = i64::from(fragment_proto::limits::FILES_PER_MESSAGE);
        assert_eq!(constant(&read("cell/door-rules.mjs"), "export const", "REPLY_FILES_MAX", " = "), files);
        assert_eq!(constant(&read("templates/simplex/app.mjs"), "const", "FILES_MAX", " = "), files);
        assert_eq!(constant(&read("images/simplex-door/src/files.rs"), "pub const", "RELAYS_MAX", ": usize = "), fragment_core::relay::OPEN_MAX as i64);
    }

    /// The sizes a file bound has been written as: 25 MiB (the old bound,
    /// copied by hand into every client until 2026-11), 100 MB (a zone's)
    /// and 256 MiB (a blob's), as integer expressions with their spaces,
    /// parentheses and digit separators taken out. `100000000` is a common
    /// number besides (a hundred megapixels, a ledger's neurons), so it
    /// counts only where its own clause speaks of what a file bound bounds.
    const FILE_BOUNDS: [&str; 12] = ["25*1024*1024", "25<<20", "26214400", "100*1024*1024", "100<<20", "104857600", "100*1000*1000", "100e6", "1e8", "256*1024*1024", "256<<20", "268435456"];
    const ZONE_BOUND: &str = "100000000";
    const ZONE_WORDS: [&str; 6] = ["byte", "size", "upload", "file", "attach", "blob"];
    /// What ends a clause: an item of a list, an object or a statement.
    const CLAUSE_ENDS: [u8; 6] = *b",;{}[]";

    /// How many times `line` writes a file bound (`FILE_BOUNDS`): each
    /// whole, no digit, letter or point before it, and no digit after it
    /// (nor a letter, after an exponent's: `1e8` in a hash is none). A bare
    /// `100000000` counts when the clause that holds it (`const UPLOAD_MOST
    /// = …`, `"uploadMaxBytes": …`, `let size = …`) names a file's bound;
    /// not for another clause of the line (a ledger row's neurons beside a
    /// storage row's byte-hours, 2026-11-07).
    fn file_bounds(line: &str) -> usize {
        let squeezed: String = line.chars().filter(|c| !c.is_whitespace() && !['_', '(', ')'].contains(c)).collect();
        let bytes = squeezed.as_bytes();
        let at = |i: Option<usize>| i.and_then(|i| bytes.get(i)).copied();
        let found = |needle: &str| -> Vec<usize> {
            let after_ok = |c: Option<u8>| !c.is_some_and(|c| c.is_ascii_digit() || (needle.contains('e') && c.is_ascii_alphanumeric()));
            squeezed.match_indices(needle).filter(|(i, n)| !at(i.checked_sub(1)).is_some_and(|c| c.is_ascii_alphanumeric() || c == b'.') && after_ok(at(Some(i + n.len())))).map(|(i, _)| i).collect()
        };
        let clause = |i: usize| {
            let start = bytes[..i].iter().rposition(|b| CLAUSE_ENDS.contains(b)).map_or(0, |p| p + 1);
            let end = bytes[i..].iter().position(|b| CLAUSE_ENDS.contains(b)).map_or(bytes.len(), |p| i + p);
            squeezed[start..end].to_ascii_lowercase()
        };
        let zone = found(ZONE_BOUND).into_iter().filter(|&i| ZONE_WORDS.iter().any(|w| clause(i).contains(w))).count();
        FILE_BOUNDS.iter().map(|b| found(b).len()).sum::<usize>() + zone
    }

    /// Goal: a file bound is stated once (Paul, 2026-11-06: the chat's
    /// composer still refused 25 MB after the platform took 256 MiB, as
    /// the limit was copied into every client): proto's `limits`
    /// (`BLOB_MAX_BYTES`, `UPLOAD_MAX_BYTES_DEFAULT`), which the platform
    /// serves its clients (`UploadLimits`), and the app's fallback for a
    /// platform older than that, alone. images/ keeps its own bounds (the
    /// bridge's, held to proto above; Hermes' and SimpleX's own). Method:
    /// every Rust, JavaScript and Swift source of the platform, its
    /// clients and its tests, read.
    #[test]
    fn a_file_bound_is_written_once() {
        let root = crate::devstack::repo_root();
        let mut found: BTreeMap<String, usize> = BTreeMap::new();
        let mut dirs: Vec<std::path::PathBuf> = ["cell", "cli", "crates", "templates", "applib", "ios", "xtask"].iter().map(|d| root.join(d)).collect();
        let mut read = 0;
        // bounded: the repository's own sources
        while let Some(dir) = dirs.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries {
                let path = entry.expect("an entry").path();
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                if path.is_dir() {
                    // built output, third-party bundles and installs
                    if !["target", "build", "node_modules", "fixtures"].contains(&name) && !name.starts_with('.') {
                        dirs.push(path);
                    }
                } else if ["rs", "js", "mjs", "swift"].iter().any(|e| path.extension().is_some_and(|x| x == *e)) {
                    let rel = path.strip_prefix(&root).expect("under the root").to_string_lossy().into_owned();
                    if rel == "xtask/src/guards.rs" {
                        continue;
                    }
                    read += 1;
                    let n: usize = std::fs::read_to_string(&path).map(|t| t.lines().map(file_bounds).sum()).unwrap_or(0);
                    if n > 0 {
                        found.insert(rel, n);
                    }
                }
            }
        }
        assert!(read > 300, "the sources were found ({read})");
        let once = BTreeMap::from([("crates/proto/src/lib.rs".to_string(), 2), ("ios/Sources/ChatMedia.swift".to_string(), 1)]);
        assert_eq!(found, once, "a file bound is proto's `limits` (which clients read from the platform: `UploadLimits`), not a copy");
        assert_eq!(file_bounds("const FILE_MAX_BYTES = 25 * 1024 * 1024;"), 1);
        assert_eq!(file_bounds("static let bytesMax = 25 * 1_024 * 1_024"), 1);
        assert_eq!(file_bounds("pub const UPLOAD_MAX_BYTES_DEFAULT: u64 = 100_000_000;"), 1);
        assert_eq!(file_bounds("static let pixelsMax = 100_000_000"), 0, "not a byte count");
        assert_eq!(file_bounds("let size = 1_268_435_456; // bytes"), 0, "within a longer number");
        assert_eq!(file_bounds("const FILE_MAX = 100e6;"), 1);
        assert_eq!(file_bounds("let most = 25 * (1024 * 1024);"), 1);
        assert_eq!(file_bounds("const UPLOAD_MOST = 100000000;"), 1, "a bare count, named for what it bounds");
        assert_eq!(file_bounds("Usage::Neurons { milli: 100_000_000 }"), 0, "not a file's");
        assert_eq!(file_bounds(r#"{"rows":[{"usage":{"kind":"neurons","milli":100000000}},{"usage":{"byte_hours":9,"kind":"storage"}}]}"#), 0, "a ledger's neurons beside another row's bytes");
        assert_eq!(file_bounds(r#"{"limits":{"uploadMaxBytes":100000000,"filesPerMessage":8}}"#), 1, "a key that names it");
        assert_eq!(file_bounds("let size = 100_000_000; // bytes"), 1);
        assert_eq!(file_bounds("let sha = \"9f1e8a\"; let x = \"1e8ab\";"), 0, "an exponent's spelling inside a hash");
    }

    /// Goal: a run's Workflow is made with a fresh subrequest budget (the
    /// D2b depth spike on Cloudflare: a Workflow keeps the budget of the
    /// call that made it, and a call a busy object makes after it awaited
    /// may take another request's deeper one; runs started behind other
    /// calls lost 2 hops a generation, until a run's call into another
    /// object failed or `createBatch` made nothing). So queued runs start
    /// from the alarm alone, its first call out, all in one `createBatch`:
    /// `launch_queued` is called once, by the alarm, as its first await,
    /// and its own first await is that batch. Method: the cell's source,
    /// read; a line comment is not code.
    #[test]
    fn queued_runs_start_first_in_the_alarm() {
        let files = cell_sources();
        let code = |text: &str| text.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
        // a function's code, from its signature to its closing brace at its indent
        let body = |file: &str, sig: &str| -> String {
            let text = code(&files[file]);
            let at = text.find(sig).unwrap_or_else(|| panic!("{file} has {sig}"));
            let end = text[at..].find("\n    }\n").unwrap_or_else(|| panic!("{sig} ends"));
            text[at..at + end].to_string()
        };
        let before_first_await = |f: &str| f[..f.find(".await").expect("it awaits")].to_string();
        assert_eq!(
            uses(&files, "launch_queued("),
            BTreeMap::from([("fragment.rs".to_string(), 1), ("jobs.rs".to_string(), 1)]),
            "made in jobs.rs, called by the alarm alone: a request arms the alarm (`arm_launch`)"
        );
        let alarm = before_first_await(&body("fragment.rs", "async fn alarm(&self) -> Result<Response> {"));
        assert!(alarm.trim_end().ends_with("self.launch_queued()"), "the alarm's first await is the launch:\n{alarm}");
        let launch = before_first_await(&body("jobs.rs", "pub(crate) async fn launch_queued(&self) -> usize {"));
        let last = launch.lines().last().unwrap_or_default();
        assert!(last.contains("js::jobs_create_batch("), "the launch's first await is its one createBatch:\n{launch}");
        assert_eq!(uses(&files, "js::jobs_create_batch("), only("jobs.rs", 1), "and no other Workflow is made");
    }

    /// The lines that name someone today, per file (FIN-1108's cut 3 moves
    /// each through `crate::diagnose`, lowering its count here to none;
    /// docs/technical-debt-ledger.md, "Log lines that name someone").
    const NAMING_TODAY: &[(&str, usize)] = &[
        ("admin.rs", 1),
        ("ai.rs", 1),
        ("auth.rs", 4),
        ("billing.rs", 1),
        ("card.rs", 1),
        ("channels.rs", 1),
        ("computer/object.rs", 5),
        ("config.rs", 1),
        ("connections.rs", 3),
        ("cs.rs", 1),
        ("deliveries.rs", 4),
        ("ended.rs", 27),
        ("export.rs", 11),
        ("fragment.rs", 6),
        ("glance.rs", 2),
        ("icon.rs", 2),
        ("jobs.rs", 2),
        ("ledger.rs", 4),
        ("lib.rs", 1),
        ("members.rs", 13),
        ("meter.rs", 5),
        ("migrations.rs", 9),
        ("orgs.rs", 2),
        ("pipe.rs", 1),
        ("principal.rs", 1),
        ("registry.rs", 8),
        ("registry/asks.rs", 1),
        ("registry/billing.rs", 1),
        ("registry/invites.rs", 2),
        ("registry/orgs.rs", 2),
        ("registry/seats.rs", 2),
        ("routed.rs", 1),
        ("runs_on.rs", 1),
        ("search.rs", 2),
        ("search_index/object.rs", 1),
        ("searchable.rs", 7),
        ("share.rs", 2),
        ("vault.rs", 1),
        ("vault/held.rs", 2),
    ];

    /// `body` (what follows an opening paren) to its closing paren, bounded
    /// by the file.
    fn to_close(body: &str) -> &str {
        let mut depth = 1usize;
        for (i, c) in body.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return &body[..i];
                    }
                }
                _ => {}
            }
        }
        body
    }

    /// Each log call in `text` (a file of the cell's, Rust or JS), from its
    /// opener to its closing paren, comments skipped. A call that writes a
    /// line built before it (`console_log!("{line}")`) is read with that
    /// line's `json!` (`let line = json!(…)`, or `let mut line`).
    fn log_calls(text: &str) -> Vec<String> {
        const OPENERS: [&str; 10] = ["console_log!(", "console_error!(", "console_warn!(", "console_debug!(", "laps.log(", "this.#log(", "console.log(", "console.error(", "console.warn(", "console.info("];
        let code: String = text.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
        let mut calls = vec![];
        for opener in OPENERS {
            let mut from = 0;
            while let Some(at) = code[from..].find(opener).map(|i| from + i) {
                let mut call = to_close(&code[at + opener.len()..]).to_string();
                let named = call.trim().strip_prefix("\"{").and_then(|c| c.strip_suffix("}\"")).filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
                if let Some(name) = named {
                    for built in [format!("let {name} = json!("), format!("let mut {name} = json!(")] {
                        if let Some(b) = code[..at].rfind(&built) {
                            call.push(' ');
                            call.push_str(to_close(&code[b + built.len()..]));
                        }
                    }
                }
                calls.push(call);
                from = at + opener.len();
            }
        }
        calls
    }

    /// Whether a log call names someone, or may: a key of one (Rust's
    /// `json!`, quoted or escaped in a format string; JS's object, bare), a
    /// format string's inline argument (`"{person}"`), a JS object spread
    /// into it (`...of`: the door's helper's own `{ event, ...fields }` is
    /// read at its callers, `this.#log(`), or an error's words (`.message`,
    /// `to_string()`, `{e}`, `String(e`), which may hold an id. A word inside
    /// a double-quoted string (an event's name, a message's) is no one's.
    /// A simple text check (Paul: minimal complexity): a raw string's,
    /// a JS single-quoted string's or a template's dotted field are not
    /// read, none being in a log line today; the allowlist's review is.
    fn names_someone(call: &str) -> bool {
        const WHO: [&str; 11] = ["computer", "agent", "fragment", "identity", "owner", "principal", "person", "email", "npub", "path", "door"];
        const WORDS: [&str; 6] = [".message", "to_string()", "{e}", "{e:?}", "{error}", "String(e"];
        let spread = call.trim() != "JSON.stringify({ event, ...fields })" && call.contains("...");
        let (mut bare, mut quoted, mut escaped, mut inline) = (String::with_capacity(call.len()), false, false, false);
        let mut chars = call.chars().peekable();
        while let Some(c) = chars.next() {
            match (quoted, escaped, c) {
                (true, _, c) if inline => match c.is_ascii_alphanumeric() || c == '_' {
                    true => bare.push(c),
                    false => {
                        inline = false;
                        bare.push(' ');
                    }
                },
                (true, true, _) => escaped = false,
                (true, false, '\\') => escaped = true,
                (true, false, '{') if chars.peek().is_some_and(|n| n.is_ascii_alphabetic() || *n == '_') => inline = true,
                (_, false, '"') => quoted = !quoted,
                (true, false, _) => {}
                (false, _, c) => bare.push(c),
            }
        }
        spread
            || WORDS.iter().any(|w| call.contains(w))
            || WHO.iter().any(|w| call.contains(&format!("\"{w}\"")) || call.contains(&format!("\\\"{w}\\\"")) || bare.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|t| t == *w))
    }

    /// Goal (FIN-1108; Paul, 2026-12-05: "keeping track of who did something
    /// when, even if there's no 'what' to it, feels like a potential problem
    /// longterm"): `diagnose.rs` alone writes a log line that names a
    /// computer, an agent, a person or what they reached, and only while its
    /// owner lets Finite diagnose it. Every other log call in the cell names
    /// none, but those today's lines that still do (`NAMING_TODAY`), each
    /// file's count held as it is: it may only go down. Valid: a line of
    /// counts; invalid: a new line naming someone, or one more in a file.
    /// Method: the cell's Rust and its shims' JS, read.
    #[test]
    fn only_diagnose_names_who() {
        let mut files = cell_sources();
        let shims = crate::devstack::repo_root().join("cell");
        for entry in std::fs::read_dir(&shims).expect("cell/ reads") {
            let path = entry.expect("an entry").path();
            // client.mjs runs in people's browsers: its lines are theirs, not Finite's logs
            if path.extension().is_some_and(|e| e == "mjs") && path.file_name().is_some_and(|n| n != "client.mjs") {
                files.insert(format!("../{}", path.file_name().unwrap().to_string_lossy()), std::fs::read_to_string(&path).expect("a shim"));
            }
        }
        let mut naming: BTreeMap<String, usize> = BTreeMap::new();
        for (path, text) in &files {
            if path == "diagnose.rs" {
                continue;
            }
            let n = log_calls(text).iter().filter(|c| names_someone(c)).count();
            if n > 0 {
                naming.insert(path.clone(), n);
            }
        }
        let today: BTreeMap<String, usize> = NAMING_TODAY.iter().map(|(f, n)| (f.to_string(), *n)).collect();
        assert_eq!(naming, today, "a log line names someone outside crate::diagnose: route it through `diagnose::line`, its ids in its named part (FIN-1108); a file that names fewer lowers its count in NAMING_TODAY");
        // the guard bites: a line naming a computer is caught, one of counts is not
        assert!(log_calls(r#"console_log!("{}", json!({ "computer": id, "ms": 3 }));"#).iter().any(|c| names_someone(c)));
        assert!(log_calls(r#"console.log(JSON.stringify({ relay: "open", computer, port }));"#).iter().any(|c| names_someone(c)));
        assert!(!log_calls(r#"console_log!("{}", json!({ "guest": "reach", "failed": 2 }));"#).iter().any(|c| names_someone(c)));
        // a spread object is read as naming someone; a helper's fields at its callers
        assert!(log_calls("console.log(JSON.stringify({ relay: \"open\", ...of, port }));").iter().any(|c| names_someone(c)));
        assert!(!log_calls("console.log(JSON.stringify({ event, ...fields }));").iter().any(|c| names_someone(c)));
        // a word inside a string is no one's; a key or an argument is
        assert!(!log_calls("this.#log(\"door.ended\", { files });").iter().any(|c| names_someone(c)));
        assert!(log_calls("console_error!(\"{} left\", a.identity);").iter().any(|c| names_someone(c)));
        assert!(log_calls("console_log!(\"migrations.known: {person}: {}\", e.message);").iter().any(|c| names_someone(c)));
        // a helper's fields spread at its caller, and an error's words, may name someone
        assert!(log_calls("this.#log(\"door.started\", { ...fields });").iter().any(|c| names_someone(c)));
        assert!(log_calls("console_error!(\"{}\", json!({ \"stored\": \"failed\", \"error\": e.message }));").iter().any(|c| names_someone(c)));
        // a line built before its call is read with it
        assert!(log_calls("let mut line = json!({ \"computer\": id, \"event\": e });\nconsole_log!(\"{line}\");").iter().any(|c| names_someone(c)));
    }
}
