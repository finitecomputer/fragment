use fragment_fakes::codestorage::{CodeStorage, Options};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, Write};

fn main() -> anyhow::Result<()> {
    let mut all: BTreeMap<String, CodeStorage> = BTreeMap::new();
    let out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let v: Value = serde_json::from_str(&line?)?;
        let id = v["id"].as_str().unwrap_or("").to_string();
        let answer = match v["do"].as_str().unwrap_or("") {
            "new" => {
                let c = CodeStorage::start(Options { page_size: v["page"].as_u64().unwrap_or(2) as usize, host_routes: true, ..Options::default() })?;
                for (name, files) in v["repos"].as_object().into_iter().flatten() {
                    let files: Vec<(String, Vec<u8>)> = files.as_object().unwrap().iter().map(|(p, t)| (p.clone(), t.as_str().unwrap().as_bytes().to_vec())).collect();
                    let refs: Vec<(&str, &[u8])> = files.iter().map(|(p, b)| (p.as_str(), b.as_slice())).collect();
                    c.seed_repo(name, &refs);
                }
                for (name, d) in v["describe"].as_object().into_iter().flatten() {
                    c.describe(name, d[0].as_str().unwrap(), d[1].as_str().unwrap());
                }
                for n in v["search"].as_array().into_iter().flatten() {
                    c.enable_search(n.as_str().unwrap());
                }
                for n in v["viewing"].as_array().into_iter().flatten() {
                    c.view_only(n.as_str().unwrap(), true);
                }
                c.advertise_upload_max(v["upload_max"].as_u64());
                c.omit_store_part_bytes(v["omit"].as_bool().unwrap_or(false));
                c.keep_blobs();
                for (s, p) in v["stages"].as_object().into_iter().flatten() {
                    c.seed_stage(s, std::fs::read(p.as_str().unwrap())?);
                }
                let url = c.url.clone();
                all.insert(id, c);
                json!({ "url": url })
            }
            "lever" => {
                let c = &all[&id];
                let n = v["n"].as_u64().unwrap_or(1) as u32;
                match v["lever"].as_str().unwrap() {
                    "sabotage" => c.sabotage_commit_packs(n),
                    "fail_commits" => c.fail_commit_packs(n > 0),
                    "fail_reads" => c.fail_file_reads(n > 0),
                    "fail_blobs" => c.fail_blob_puts(n),
                    "drop_answers" => c.drop_commit_answers(v["repo"].as_str().unwrap(), n),
                    "fail_copies" => c.fail_stage_copies(v["worked"].as_u64().unwrap_or(0) as u32, n),
                    "revoke" => c.revoke_tokens(),
                    x => anyhow::bail!("no lever {x}"),
                }
                json!({})
            }
            "dump" => {
                let c = &all[&id];
                let mut repos = serde_json::Map::new();
                for n in v["repos"].as_array().unwrap() {
                    let n = n.as_str().unwrap();
                    let mut files = serde_json::Map::new();
                    if c.branch(n, "main").is_some() {
                        for p in c.paths(n, "main") {
                            let b = c.file_at(n, "main", &p).unwrap_or_default();
                            files.insert(p, json!(if b.len() < 200_000 { String::from_utf8_lossy(&b).to_string() } else { format!("{} bytes", b.len()) }));
                        }
                    }
                    repos.insert(n.into(), json!({ "files": files, "url": c.repo_url(n), "read": c.token(n, &["git:read"]) }));
                }
                json!({ "repos": repos, "refreshes": c.refresh_count(), "asked": c.take_requests(""), "stage_reads": c.stage_reads(), "copies": c.stage_copies(), "packs": c.commit_pack_count() })
            }
            "end" => {
                all.remove(&id);
                json!({})
            }
            x => anyhow::bail!("no {x}"),
        };
        let mut o = out.lock();
        writeln!(o, "{answer}")?;
        o.flush()?;
    }
    Ok(())
}
