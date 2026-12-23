//! The Rust's fake of code.storage (`fragment_fakes::codestorage`) with the
//! host's routes, driven by lines of JSON on stdin: what run.py beside this
//! runs both programs against. One line in, one line out. Bytes are hex.
use fragment_fakes::codestorage::{CodeStorage, Options};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn changes(v: &Value) -> Vec<(String, Option<Vec<u8>>)> {
    v.as_array().unwrap().iter().map(|c| (c[0].as_str().unwrap().to_string(), c[1].as_str().map(unhex))).collect()
}

fn main() {
    let mut fakes: HashMap<u64, CodeStorage> = HashMap::new();
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let q: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let id = q["id"].as_u64().unwrap();
        let (name, n) = (q["name"].as_str().unwrap_or("r"), q["n"].as_u64().unwrap_or(1) as u32);
        let on = q["on"].as_bool().unwrap_or(true);
        let op = q["op"].as_str().unwrap();
        if op == "new" {
            fakes.insert(id, CodeStorage::start(Options { page_size: q["page"].as_u64().unwrap() as usize, host_routes: true, ..Options::default() }).unwrap());
        }
        let f = &fakes[&id];
        let answer = match op {
            "new" => json!(f.url),
            "seed" => {
                let c = changes(&q["files"]);
                let c: Vec<(&str, &[u8])> = c.iter().map(|(p, b)| (p.as_str(), b.as_deref().unwrap())).collect();
                f.seed_repo(name, &c);
                json!(f.branch(name, "main"))
            }
            "commit" => {
                let c = changes(&q["files"]);
                let c: Vec<(&str, Option<&[u8]>)> = c.iter().map(|(p, b)| (p.as_str(), b.as_deref())).collect();
                json!(f.external_commit(name, q["branch"].as_str().unwrap_or("main"), &c, "theirs"))
            }
            "set_branch" => json!(f.set_branch(name, q["branch"].as_str().unwrap(), q["sha"].as_str().unwrap())),
            "delete_branch" => json!(f.delete_branch(name, q["branch"].as_str().unwrap())),
            "dump" => {
                let b = q["branch"].as_str().unwrap_or("main");
                let files: Vec<Value> = f.paths(name, b).iter().map(|p| json!([p, f.file_at(name, b, p).map(|x| hex(&x))])).collect();
                json!({ "tip": f.branch(name, b), "files": files })
            }
            "blob" => json!(f.blob(name, q["sha"].as_str().unwrap()).map(|b| b.len())),
            "keep_blobs" => json!(f.keep_blobs()),
            "fail_blob_puts" => json!(f.fail_blob_puts(n)),
            "corrupt_blob" => json!(f.corrupt_blob(q["sha"].as_str().unwrap(), on)),
            "advertise" => json!(f.advertise_upload_max(q["bytes"].as_u64())),
            "view_only" => json!(f.view_only(name, on)),
            "fail_all" => json!(f.fail_all(on)),
            "fail_reads" => json!(f.fail_file_reads(on)),
            "fail_read" => json!(f.fail_file_read(q["path"].as_str())),
            "fail_packs" => json!(f.fail_commit_packs(on)),
            "sabotage" => json!(f.sabotage_commit_packs(n)),
            "sabotage_with" => json!(f.sabotage_commit_packs_with(n, changes(&q["files"]))),
            "land" => json!(f.land_before_next_commit(changes(&q["files"]))),
            "drop" => json!(f.drop_commit_answers(name, n)),
            "drop_and_fail" => json!({ "a": f.drop_commit_answers(name, 1), "b": f.fail_read_after_lost_answer(q["path"].as_str().unwrap()) }),
            "describe" => json!(f.describe(name, q["visibility"].as_str().unwrap(), q["kind"].as_str().unwrap())),
            "lags" => json!(f.listing_lags(name, on)),
            "search" => json!(f.enable_search(name)),
            "counts" => json!({ "packs": f.commit_pack_count(), "refreshes": f.refresh_count(), "asked": f.repo_requests(name) }),
            "close" => {
                fakes.remove(&id);
                Value::Null
            }
            _ => panic!("no op {op}"),
        };
        writeln!(out, "{answer}").unwrap();
        out.flush().unwrap();
    }
}
