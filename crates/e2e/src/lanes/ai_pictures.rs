//! A job's image step from pictures, or at a shape (docs/api.md, AI), and a
//! blob kept as a file, in the `ai` section, on the Workers AI fake
//! (crates/fakes/src/drawings.rs answers FLUX.2 [klein] as its catalog
//! does, and refuses what it refuses: a picture 512 pixels a side). Valid:
//! words at a shape; a file at `main` small enough, sent as it is; a blob
//! too large, fitted first and charged for; two pictures, in order. A blob
//! of any size written to `main`, and compared as any write. Invalid: each
//! of a step's bounds, a picture not there, a file that is none, all
//! refused before a call, charged nothing.

use std::time::Duration;

use anyhow::Result;
use base64::Engine;
use fragment_core::blob::{self, sha256_hex};
use fragment_core::media::jpeg_size;
use fragment_core::picture;
use fragment_core::price::{PriceBook, Usage};
use fragment_fakes::drawings;
use fragment_fakes::workers_ai::{AiCall, ICON_MODEL};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::jobs::{settle, started};
use crate::api::{Api, Call};
use crate::Suite;

fn drawn(s: &Suite) -> Vec<AiCall> {
    s.ai.calls().into_iter().filter(|c| c.model == ICON_MODEL).collect()
}

/// Uploads `bytes` as one of the fragment's blobs, as a page does; its hash.
pub(super) fn upload(api: &Api, keys: &Keys, name: &str, bytes: &[u8]) -> Result<String> {
    let sha = sha256_hex(bytes);
    let r = api.call(Call { method: "PUT", url: format!("{}/api/f/{name}/blobs/{sha}", api.base), body: Some(bytes.to_vec()), content_type: Some("image/jpeg"), keys: Some(keys), ..Call::default() })?;
    anyhow::ensure!(r.status == 200, "uploading a picture: {r}");
    Ok(sha)
}

pub(super) fn from_pictures(s: &mut Suite, api: &Api, owner: &Keys, name: &str, repo: &str, wait: Duration) -> Result<()> {
    let run = |id: &str, op: &str, input: Value| -> Result<Value> {
        let r = api.op(owner, name, op, id, input)?;
        Ok(settle(api, owner, name, started(&r), &["succeeded", "held"], wait))
    };
    let cost = |r: &Value| r["costMicros"].as_i64().unwrap_or(0);
    let held = |r: &Value, why: &str| r["status"] == "held" && r["error"].as_str().is_some_and(|e| e.contains(why));
    let sent = |c: &AiCall, n: usize| base64::engine::general_purpose::STANDARD.decode(c.body[picture::field(n)].as_str().unwrap_or_default()).unwrap_or_default();

    let r = run("p-shape", "draw", json!({ "prompt": "a red kite over hills", "path": "p/kite.jpg", "aspect_ratio": "16:9" }))?;
    let size = picture::size(16, 9);
    let kite = drawings::drawn("a red kite over hills", size.width, size.height, None).expect("the fake draws words");
    let call = drawn(s).pop();
    s.ok(
        "an image step at a shape is drawn by FLUX.2 [klein], about a megapixel, and answers its size",
        r["output"]["width"] == size.width && r["output"]["height"] == size.height && r["output"]["mediaType"] == "image/jpeg"
            && s.file_at(repo, "main", "p/kite.jpg") == Some(kite.clone())
            && call.as_ref().is_some_and(|c| c.body == json!({ "prompt": "a red kite over hills", "width": size.width, "height": size.height })),
        json!({ "run": r, "call": format!("{call:?}") }),
    );
    let shaped = cost(&r);

    // a picture the model takes as it is
    let small = drawings::drawn("a green valley", 480, 360, None).expect("a small picture");
    let sha = upload(api, owner, name, &small)?;
    let r = run("p-keep", "keep", json!({ "path": "p/valley.jpg", "sha256": sha }))?;
    s.ok(
        "job.files.write(path, {sha256}) writes a file its page uploaded to main, its bytes never the app's",
        r["output"]["commit"].is_string() && s.file_at(repo, "main", "p/valley.jpg") == Some(small.clone()),
        &r,
    );
    let r = run("p-edit", "draw", json!({ "prompt": "a red barn in it", "path": "p/barn.jpg", "images": ["p/valley.jpg"] }))?;
    let size = picture::size(480, 360);
    let call = drawn(s).pop();
    s.ok(
        "one from a file at main is drawn from its own bytes, at its shape",
        r["output"]["width"] == size.width && r["output"]["height"] == size.height && call.as_ref().is_some_and(|c| sent(c, 0) == small)
            && s.file_at(repo, "main", "p/barn.jpg") == drawings::drawn("a red barn in it", size.width, size.height, Some(&small)).ok(),
        &r,
    );
    s.ok("and costs its drawing, as one from words at a shape does", cost(&r) == shaped && shaped > 0, json!({ "edit": cost(&r), "shape": shaped }));

    // past what an app itself may write, and under a blob's size
    let middling = drawings::photograph(1200, 900);
    let sha = upload(api, owner, name, &middling)?;
    let r = run("p-middling", "keep", json!({ "path": "p/middling.jpg", "sha256": sha }))?;
    let limits = fragment_proto::limits::FILE_WRITE_MAX_BYTES..blob::BLOB_MIN_BYTES;
    s.ok(
        "one past an app's own writes and under a blob's size is kept in git, whole",
        limits.contains(&middling.len()) && r["status"] == "succeeded" && s.file_at(repo, "main", "p/middling.jpg") == Some(middling.clone()),
        json!({ "run": r, "bytes": middling.len() }),
    );

    // a photograph: past a git file's size, and past the model's
    let photo = drawings::photograph(2400, 1800);
    let sha = upload(api, owner, name, &photo)?;
    let r = run("p-photo", "keep", json!({ "path": "p/photo.jpg", "sha256": sha, "expect": null }))?;
    let pointer = blob::parse(&s.file_at(repo, "main", "p/photo.jpg").unwrap_or_default());
    let served = api.signed(owner, "GET", &format!("/api/f/{name}/file?path=p/photo.jpg"), None)?;
    s.ok(
        "a large one is kept as its pointer, and served whole",
        photo.len() > 1024 * 1024 && r["status"] == "succeeded" && pointer == Some(blob::Pointer { sha256: sha.clone(), size: photo.len() as u64 }) && served.bytes == photo,
        json!({ "run": r, "bytes": photo.len(), "served": served.bytes.len() }),
    );
    let r = run("p-photo-again", "keep", json!({ "path": "p/photo.jpg", "sha256": sha, "expect": null }))?;
    // what it expects is any text, cut short in the refusal: inside a character, once
    let odd = run("p-odd", "keep", json!({ "path": "p/photo.jpg", "sha256": sha, "expect": "aaaaaaaaaaa\u{e9}" }))?;
    let none = run("p-none", "keep", json!({ "path": "p/none.jpg", "sha256": "0".repeat(64) }))?;
    s.ok(
        "it compares as any write does, and a blob the fragment has not is refused, saying so",
        held(&r, "conflict") && held(&odd, "conflict") && none["status"] == "held" && s.file_at(repo, "main", "p/none.jpg").is_none(),
        json!([r, odd, none]),
    );
    let fit = PriceBook::defaults().price(&Usage::Images { count: 1 }).map_err(|e| anyhow::anyhow!("a picture's price: {e:?}"))?.charge;
    for (id, from) in [("p-large", json!({ "sha256": sha, "type": "image/jpeg", "size": photo.len(), "name": "photo.jpg" })), ("p-large-file", json!("p/photo.jpg"))] {
        let r = run(id, "draw", json!({ "prompt": "at dusk", "path": "p/dusk.jpg", "images": [from, "p/valley.jpg"], "aspect_ratio": "1:1" }))?;
        let call = drawn(s).pop();
        let first = call.as_ref().map(|c| sent(c, 0)).unwrap_or_default();
        s.ok(
            "a large picture (a blob, or a file kept as one) is fitted for the model, at its own shape, the next sent as it is, in the order named; the shape named wins",
            jpeg_size(&first) == Some((511, 383)) && call.as_ref().is_some_and(|c| sent(c, 1) == small && c.body.get(picture::field(2)).is_none()) && r["output"]["width"] == 1024 && r["output"]["height"] == 1024,
            json!({ "run": r, "first": jpeg_size(&first) }),
        );
        s.ok("and its fitting is charged beside its drawing", cost(&r) == shaped + fit, json!({ "cost": cost(&r), "drawing": shaped, "fit": fit }));
    }

    // refused before any call
    let calls = drawn(s).len();
    let bad = [
        ("no picture", json!({ "images": [] }), "a list of 1 to 4 pictures"),
        ("five", json!({ "images": ["p/valley.jpg", "p/valley.jpg", "p/valley.jpg", "p/valley.jpg", "p/valley.jpg"] }), "a list of 1 to 4 pictures"),
        ("a web address", json!({ "images": [{ "url": "https://example.com/a.jpg" }] }), "a file's path at main"),
        ("a shape it has none of", json!({ "aspect_ratio": "2:1" }), "aspect_ratio is one of"),
        ("steps", json!({ "images": ["p/valley.jpg"], "steps": 8 }), "takes steps only of words alone"),
        ("a file not there", json!({ "images": ["p/gone.jpg"] }), "is not in this fragment"),
        ("a blob not there", json!({ "images": [{ "sha256": "0".repeat(64) }] }), "is not in this fragment"),
        ("a file that is no picture", json!({ "images": ["fragment.json"] }), "is a PNG, JPEG, WebP or GIF"),
    ];
    let mut wrong = vec![];
    for (i, (what, asked, why)) in bad.iter().enumerate() {
        let mut input = json!({ "prompt": "at dusk", "path": "p/bad.jpg" });
        input.as_object_mut().expect("an object").extend(asked.as_object().expect("an object").clone());
        let r = run(&format!("p-bad-{i}"), "draw", input)?;
        if !held(&r, why) || cost(&r) != 0 {
            wrong.push(json!({ "what": what, "run": r }));
        }
    }
    s.ok("each picture step the model has no answer to is refused, saying why, before any call, charged nothing", wrong.is_empty() && drawn(s).len() == calls && s.file_at(repo, "main", "p/bad.jpg").is_none(), json!(wrong));

    // a blob no branch names is collected in a week: a file under a blob's
    // size leaves its upload so, and a lever ages it past that
    let brief = drawings::drawn("a brief one", 64, 48, None).expect("a small picture");
    let sha = upload(api, owner, name, &brief)?;
    let first = run("p-lost", "keep", json!({ "path": "p/brief.jpg", "sha256": sha, "lose": true }))?;
    let aged = || api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "age-blobs" }))).is_ok_and(|r| r.status == 200);
    let gone = s.eventually(wait, || aged() && api.signed(owner, "HEAD", &format!("/api/f/{name}/blobs/{sha}"), None).is_ok_and(|r| r.status == 404));
    api.signed(owner, "POST", &format!("/api/f/{name}/replay"), Some(&json!({ "run": first["id"] })))?;
    let again = settle(api, owner, name, first["id"].as_i64().unwrap_or(0), &["held"], wait);
    s.ok(
        "a run that kept a file, replayed once its upload is collected, has its file and goes on",
        gone && held(&first, "kept, then lost") && held(&again, "kept, then lost") && s.file_at(repo, "main", "p/brief.jpg") == Some(brief),
        json!([gone, first, again]),
    );
    Ok(())
}
