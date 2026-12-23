//! What the vectors of cli/commands/lines_tests.blood come from: the Rust
//! CLI's own clap, asked what it makes of each line. In a copy of cli/
//! (its path dependencies made absolute, `[workspace]` added): this file as
//! src/dump.rs, `mod dump;` in main.rs, and as `main`'s first line
//! `if std::env::var_os("DUMP").is_some() { dump::run(); return Default::default(); }`.
//! `DUMP=spec` writes the whole table (spec.json); any other DUMP reads
//! lines as JSON lists on stdin and writes each one's answer.
//! argv.py COUNT SEED OUT makes the lines from spec.json (in $S), canon.py
//! LINES ANSWERS OUT NAMESPACE CONST makes the Blood file of both.

use clap::{CommandFactory, Command, Arg, ArgMatches, FromArgMatches};
use serde_json::{json, Value};
use std::io::BufRead;

fn arg(c: &Command, a: &Arg) -> Value {
    let names = |v: Vec<&str>| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    json!({
        "id": a.get_id().as_str(),
        "short": a.get_short().map(|c| c.to_string()),
        "long": a.get_long(),
        "aliases": a.get_all_aliases().map(names),
        "visible": a.get_visible_aliases().map(names),
        "names": a.get_value_names().map(|v| v.iter().map(|s| s.to_string()).collect::<Vec<_>>()),
        "help": a.get_help().map(|s| s.to_string()),
        "long_help": a.get_long_help().map(|s| s.to_string()),
        "required": a.is_required_set(),
        "global": a.is_global_set(),
        "positional": a.is_positional(),
        "hide": a.is_hide_set(),
        "last": a.is_last_set(),
        "hyphen": a.is_allow_hyphen_values_set(),
        "trailing": a.is_trailing_var_arg_set(),
        "action": format!("{:?}", a.get_action()),
        "default": a.get_default_values().iter().map(|s| s.to_string_lossy().to_string()).collect::<Vec<_>>(),
        "possible": a.get_possible_values().iter().map(|p| json!([p.get_name(), p.get_help().map(|s| s.to_string())])).collect::<Vec<_>>(),
        "num": a.get_num_args().map(|n| format!("{n:?}")),
        "delimiter": a.get_value_delimiter().map(|c| c.to_string()),
        "conflicts": c.get_arg_conflicts_with(a).iter().map(|x| x.get_id().to_string()).collect::<Vec<_>>(),
        "debug": format!("{a:?}"),
    })
}

fn cmd(c: &Command) -> Value {
    json!({
        "name": c.get_name(),
        "about": c.get_about().map(|s| s.to_string()),
        "long_about": c.get_long_about().map(|s| s.to_string()),
        "after": c.get_after_help().map(|s| s.to_string()),
        "after_long": c.get_after_long_help().map(|s| s.to_string()),
        "before": c.get_before_help().map(|s| s.to_string()),
        "version": c.get_version(),
        "aliases": c.get_all_aliases().collect::<Vec<_>>(),
        "visible": c.get_visible_aliases().collect::<Vec<_>>(),
        "hide": c.is_hide_set(),
        "sub_required": c.is_subcommand_required_set(),
        "else_help": c.is_arg_required_else_help_set(),
        "ext": c.is_allow_external_subcommands_set(),
        "neg": c.is_args_conflicts_with_subcommands_set(),
        "groups": c.get_groups().map(|g| format!("{g:?}")).collect::<Vec<_>>(),
        "args": c.get_arguments().map(|a| arg(c, a)).collect::<Vec<_>>(),
        "subs": c.get_subcommands().map(cmd).collect::<Vec<_>>(),
    })
}

fn matched(c: &Command, m: &ArgMatches) -> Value {
    let mut got = serde_json::Map::new();
    for a in c.get_arguments() {
        let id = a.get_id().as_str();
        if m.try_contains_id(id).unwrap_or(false) {
            let source = format!("{:?}", m.value_source(id));
            let raw: Vec<String> = match m.try_get_raw(id) { Ok(Some(v)) => v.map(|s| s.to_string_lossy().to_string()).collect(), _ => vec![] };
            let flag = m.try_get_one::<bool>(id).ok().flatten().copied();
            got.insert(id.to_string(), json!([source, raw, flag]));
        }
    }
    let sub = m.subcommand().map(|(n, s)| json!([n, matched(c.find_subcommand(n).unwrap(), s)]));
    json!({"args": got, "sub": sub})
}

pub fn run() {
    let mut c = crate::Cli::command();
    if std::env::var("DUMP").unwrap() == "spec" {
        c.build();
        println!("{}", serde_json::to_string_pretty(&cmd(&c)).unwrap());
        return;
    }
    for l in std::io::stdin().lock().lines() {
        let argv: Vec<String> = serde_json::from_str(&l.unwrap()).unwrap();
        let out = match c.clone().try_get_matches_from(&argv) {
            Ok(m) => {
                let ok = crate::Cli::from_arg_matches(&m).map(|_| true).map_err(|e| e.to_string());
                let mut built = c.clone(); built.build();
                json!({"ok": matched(&built, &m), "typed": format!("{ok:?}")})
            }
            Err(e) => json!({"err": if std::env::var("ANSI").is_ok() { e.render().ansi().to_string() } else { e.to_string() }, "kind": format!("{:?}", e.kind()), "code": e.exit_code(), "stderr": e.use_stderr()}),
        };
        println!("{}", serde_json::to_string(&out).unwrap());
    }
}
