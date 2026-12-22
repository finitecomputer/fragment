//! The Apps page race probe identifies its own requests by their stack
//! frames. Compile just those positions into the standalone e2e binary so
//! CI shards can run it without access to the private source map.

use std::{env, fs, path::PathBuf};

use anyhow::{Context, Result};
use serde_json::Value;

fn main() -> Result<()> {
    let ranges = bundle_ranges("cell/shell/apps-page.js")?;
    anyhow::ensure!(!ranges.is_empty(), "the shell's bundle holds apps-page.js");
    let out = PathBuf::from(env::var_os("OUT_DIR").context("OUT_DIR")?);
    fs::write(out.join("apps-page-ranges.json"), serde_json::to_vec(&ranges)?)?;
    Ok(())
}

/// Where `source` (a repo path) sits in the shell's bundle, by its source
/// map: each run of generated code it maps to that source, as its line,
/// first column and the column past it (0-based, as a map counts them).
fn bundle_ranges(source: &str) -> Result<Vec<(u32, u32, u32)>> {
    let path = fragment_templates::source_map("shell", fragment_templates::shell_bundle());
    println!("cargo:rerun-if-changed={}", path.display());
    let map: Value = serde_json::from_slice(&fs::read(&path).context("the shell's private source map")?)?;
    let wanted = map["sources"].as_array().and_then(|s| s.iter().position(|s| s == source)).with_context(|| format!("the map names {source}"))? as i64;
    let digit = |c: u8| b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".iter().position(|&d| d == c).map(|d| d as i64);
    let mut ranges: Vec<(u32, u32, u32)> = Vec::new();
    let mut source_at = 0i64;
    for (line, segments) in map["mappings"].as_str().context("its mappings")?.split(';').enumerate() {
        let mut column = 0i64;
        let mut open: Option<u32> = None;
        for segment in segments.split(',').filter(|g| !g.is_empty()) {
            // a segment's fields, each a base64 VLQ, relative to the last
            let (mut fields, mut value, mut shift) = (Vec::new(), 0i64, 0);
            for c in segment.bytes() {
                let d = digit(c).context("a mapping's digit")?;
                value += (d & 31) << shift;
                shift += 5;
                if d & 32 == 0 {
                    fields.push(if value & 1 == 1 { -(value >> 1) } else { value >> 1 });
                    (value, shift) = (0, 0);
                }
            }
            column += fields[0];
            if let Some(from) = open.take() {
                ranges.push((line as u32, from, column as u32));
            }
            if fields.len() > 1 {
                source_at += fields[1];
                if source_at == wanted {
                    open = Some(column as u32);
                }
            }
        }
        if let Some(from) = open {
            ranges.push((line as u32, from, u32::MAX));
        }
    }
    // runs next to each other, one
    ranges.dedup_by(|b, a| if a.0 == b.0 && a.2 == b.1 { a.2 = b.2; true } else { false });
    Ok(ranges)
}
