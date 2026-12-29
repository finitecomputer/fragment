//! A staged zip, as the box mover reads it: what its manifest says of it,
//! from its central directory alone. The zip is Finite's own (its stage,
//! its scan): the box mover reads its names and sizes and never unpacks
//! it; the importer does, on the agent's side. A zip's Brains travel as
//! its other files do: they arrive as its person's, shared with no one.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use fragment_proto::migrations::{LeftBehind, Manifest, MANIFEST_LEFT_MAX, MANIFEST_MAX_BYTES};
use serde::Deserialize;

/// An old agent's staged zip, in its folder of the staged files.
pub const ZIP: &str = "home.zip";
/// The stage's summary of what stayed behind, as Finite's stager writes it.
pub const SUMMARY_ENTRY: &str = ".finite-stage/summary.json";
/// The old agent's SimpleX chat, carried in the stage (cli/src/home/layout.rs).
pub const SIMPLEX_ENTRY: &str = ".finite-stage/simplex/owner.json";
/// The summary at most (its `left` lists 100,000 lines).
const SUMMARY_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// What a staged zip holds, from its central directory: what the
/// manifest says of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Survey {
    pub zip_bytes: u64,
    /// Its files, but the summary and folders, and their bytes,
    /// uncompressed.
    pub files: u64,
    pub bytes: u64,
    pub simplex: bool,
    pub left: Vec<LeftBehind>,
    pub left_files: Vec<u64>,
    pub left_more: u64,
    /// Where each file's bytes end in the zip, in order: how many files a
    /// part of it holds, for its progress.
    pub ends: Vec<u64>,
}

impl Survey {
    /// The files whose bytes are all in the zip's first `sent` bytes.
    pub fn files_in(&self, sent: u64) -> u64 {
        self.ends.partition_point(|end| *end <= sent) as u64
    }
}

fn open(zip: &Path) -> Result<zip::ZipArchive<File>, String> {
    let file = File::open(zip).map_err(|error| format!("{}: {error}", zip.display()))?;
    zip::ZipArchive::new(file).map_err(|error| format!("{} is not a zip it can read: {error}", zip.display()))
}

/// Its entries' names, from the central directory alone.
fn names(zip: &Path, archive: &zip::ZipArchive<File>) -> Result<Vec<String>, String> {
    archive.file_names().map(|name| name.map(|n| n.into_owned()).map_err(|error| format!("{}: a name it can't read: {error}", zip.display()))).collect()
}

/// Whether the zip at `zip` can be read: its central directory and
/// every name in it.
pub fn readable(zip: &Path) -> Result<(), String> {
    names(zip, &open(zip)?).map(|_| ())
}

/// What the zip at `zip` holds: each entry's size read from its header
/// (a streamed zip carries its sizes in data descriptors, which the
/// central directory's totals don't take), the summary read when it is
/// stored as it was written.
pub fn survey(zip: &Path) -> Result<Survey, String> {
    let mut archive = open(zip)?;
    let names = names(zip, &archive)?;
    let mut survey = Survey {
        zip_bytes: std::fs::metadata(zip).map_err(|error| error.to_string())?.len(),
        simplex: names.iter().any(|name| name == SIMPLEX_ENTRY),
        ..Survey::default()
    };
    for (i, name) in names.iter().enumerate() {
        let entry = archive.by_index_raw(i).map_err(|error| format!("{}: entry {i}: {error}", zip.display()))?;
        if entry.is_dir() || name == SUMMARY_ENTRY {
            continue;
        }
        survey.files += 1;
        survey.bytes += entry.size();
        // where its data starts is known once its local header is read,
        // as a raw read of it does
        survey.ends.push(entry.data_start().unwrap_or_default().saturating_add(entry.compressed_size()));
    }
    survey.ends.sort_unstable();
    // the stager's summary of what stayed behind: a zip without it (or one
    // a scan rewrote compressed) says nothing stayed
    let mut summary = Vec::new();
    let read = match archive.by_name(SUMMARY_ENTRY) {
        Ok(entry) if entry.size() <= SUMMARY_MAX_BYTES => entry.take(SUMMARY_MAX_BYTES).read_to_end(&mut summary).is_ok(),
        _ => false,
    };
    if let Some(left) = read.then(|| left_of(&summary)).flatten() {
        (survey.left, survey.left_files, survey.left_more) = (left.left, left.left_files, left.left_more);
    }
    Ok(survey)
}

/// What stayed behind, as the manifest carries it: at most
/// `MANIFEST_LEFT_MAX` lines, largest first, each line's file count beside
/// it, and the files past the list.
struct Left {
    left: Vec<LeftBehind>,
    left_files: Vec<u64>,
    left_more: u64,
}

/// The parts of the stager's summary the manifest carries.
#[derive(Deserialize)]
struct Summary {
    left: Vec<SummaryLeft>,
    left_more: SummaryTally,
}

#[derive(Deserialize)]
struct SummaryLeft {
    path: String,
    class: String,
    files: u64,
    bytes: u64,
}

#[derive(Deserialize)]
struct SummaryTally {
    files: u64,
}

/// What stayed behind, from the summary entry; `None`: no summary.
fn left_of(summary: &[u8]) -> Option<Left> {
    let summary: Summary = serde_json::from_slice(summary).ok()?;
    let listed = summary.left.len().min(MANIFEST_LEFT_MAX);
    let left_more = summary.left_more.files + summary.left[listed..].iter().map(|line| line.files).sum::<u64>();
    let (left, left_files) = summary.left.into_iter().take(listed).map(|line| (LeftBehind { path: line.path, bytes: line.bytes, why: line.class }, line.files)).unzip();
    Some(Left { left, left_files, left_more })
}

/// Keep the manifest's JSON within `MANIFEST_MAX_BYTES`: the smallest
/// `left` lines move into `left_more` until it fits. `left_files` is each
/// line's file count.
pub fn fit_manifest(manifest: &mut Manifest, mut left_files: Vec<u64>) {
    while serde_json::to_vec(manifest).expect("a manifest serializes").len() > MANIFEST_MAX_BYTES {
        if manifest.left.pop().is_none() {
            return;
        }
        let more = left_files.pop().unwrap_or(1);
        manifest.left_more = Some(manifest.left_more.unwrap_or(0) + more);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    /// A zip of `files` at `to`, each stored or deflated as `deflate`.
    pub(crate) fn write_zip(to: &Path, files: &[(&str, &[u8])], deflate: bool) {
        let mut w = zip::ZipWriter::new(File::create(to).unwrap());
        let method = if deflate { zip::CompressionMethod::Deflated } else { zip::CompressionMethod::Stored };
        for (name, bytes) in files {
            w.start_file(*name, zip::write::SimpleFileOptions::default().compression_method(method)).unwrap();
            w.write_all(bytes).unwrap();
        }
        w.finish().unwrap();
    }

    fn summary(left: &[(&str, &str, u64, u64)], more: u64) -> Vec<u8> {
        let left: Vec<_> = left.iter().map(|(path, class, files, bytes)| serde_json::json!({ "path": path, "class": class, "files": files, "bytes": bytes })).collect();
        serde_json::to_vec(&serde_json::json!({ "left": left, "left_more": { "files": more, "bytes": 0 } })).unwrap()
    }

    /// Goal: a staged zip is read from its names and headers alone: its
    /// files and their bytes (not the summary), its SimpleX chat, what
    /// stayed behind as the summary says, and how many files a prefix of
    /// it holds. Valid: a zip without a summary says nothing stayed, and a
    /// zip with Brains is read as any other. Invalid: a file that is no
    /// zip, refused by `survey` and `readable` alike.
    #[test]
    fn a_zip_is_read_from_its_names() {
        let dir = std::env::temp_dir().join(format!("box-mover-survey-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let zip = dir.join(ZIP);
        let sum = summary(&[("agent/.env", "secret", 1, 120), ("cache", "cache", 40, 9000)], 3);
        write_zip(
            &zip,
            &[
                ("workspace/notes.md", b"hello"),
                ("workspace/finitebrain/team/Field Notes/a.md", b"a"),
                ("workspace/finitebrain/team.json", b"{}"),
                (SIMPLEX_ENTRY, b"{}"),
                (SUMMARY_ENTRY, &sum),
            ],
            true,
        );
        let s = survey(&zip).unwrap();
        assert_eq!((s.files, s.bytes, s.simplex), (4, 5 + 1 + 2 + 2, true), "the summary is no file of its");
        assert_eq!((s.left.len(), s.left_files.clone(), s.left_more), (2, vec![1, 40], 3));
        assert_eq!(s.left[0], LeftBehind { path: "agent/.env".into(), bytes: 120, why: "secret".into() });
        assert_eq!(s.zip_bytes, std::fs::metadata(&zip).unwrap().len());
        assert_eq!((s.files_in(0), s.files_in(s.zip_bytes)), (0, 4));
        assert_eq!(readable(&zip), Ok(()));
        write_zip(&zip, &[("workspace/notes.md", b"hello")], false);
        let plain = survey(&zip).unwrap();
        assert_eq!((plain.files, plain.left.len(), plain.left_more, plain.simplex), (1, 0, 0, false));
        std::fs::write(&zip, b"not a zip").unwrap();
        assert!(survey(&zip).unwrap_err().contains("is not a zip"));
        assert!(readable(&zip).unwrap_err().contains("is not a zip"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
