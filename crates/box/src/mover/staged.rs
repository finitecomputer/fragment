//! A staged zip, as the box mover reads it: what its manifest says of it,
//! from its central directory alone, and the restricted Brain folders the
//! `brains.json` beside it names. The zip is Finite's own (its stage, its
//! scan): the box mover reads its names and sizes and never unpacks it;
//! the importer does, on the agent's side.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;

use fragment_proto::migrations::{LeftBehind, Manifest, RestrictedBrain, MANIFEST_LEFT_MAX, MANIFEST_MAX_BYTES};
use serde::{Deserialize, Serialize};

/// An old agent's staged zip, in its folder of the staged files.
pub const ZIP: &str = "home.zip";
/// Beside a zip holding Brains: their restricted folders.
pub const BRAINS: &str = "brains.json";
/// The stage's summary of what stayed behind, as Finite's stager writes it.
pub const SUMMARY_ENTRY: &str = ".finite-stage/summary.json";
/// The old agent's SimpleX chat, carried in the stage (cli/src/home/layout.rs).
pub const SIMPLEX_ENTRY: &str = ".finite-stage/simplex/owner.json";
/// Where a zip holds its Brains: `<prefix><id>/…` or `<prefix><id>.json`.
const BRAIN_PREFIX: &str = "workspace/finitebrain/";
/// The summary at most (its `left` lists 100,000 lines).
const SUMMARY_MAX_BYTES: u64 = 64 * 1024 * 1024;
/// Brains a stage carries at most, folders a Brain, readers a folder.
pub const BRAINS_MAX: usize = 64;
pub const FOLDERS_MAX: usize = 500;
pub const READERS_MAX: usize = 100;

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
    pub brains: Vec<String>,
    pub brain_folders: BTreeMap<String, BTreeSet<String>>,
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

/// Whether `id` is a Brain's folder name: no slashes, spaces or controls.
fn valid_brain(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && !id.starts_with('-') && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// The Brains `names` hold, at most `max` of them.
fn brain_ids<'a>(names: impl Iterator<Item = &'a str>, max: usize) -> Vec<String> {
    let mut ids = BTreeSet::new();
    for name in names {
        let Some(rest) = name.strip_prefix(BRAIN_PREFIX) else { continue };
        let candidate = match rest.split_once('/') {
            Some((folder, _)) => folder,
            None => match rest.strip_suffix(".json") {
                Some(stem) => stem,
                None => continue,
            },
        };
        if valid_brain(candidate) {
            ids.insert(candidate.to_string());
            if ids.len() >= max {
                break;
            }
        }
    }
    ids.into_iter().collect()
}

/// Each Brain's folders that `names` hold, without slashes at either end.
fn brain_folders<'a>(names: impl Iterator<Item = &'a str>) -> BTreeMap<String, BTreeSet<String>> {
    let mut folders: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for name in names {
        let Some((brain, inside)) = name.strip_prefix(BRAIN_PREFIX).and_then(|rest| rest.split_once('/')) else { continue };
        if !valid_brain(brain) {
            continue;
        }
        let dirs = folders.entry(brain.to_string()).or_default();
        for (i, _) in inside.match_indices('/') {
            let dir = inside[..i].trim_matches('/');
            if !dir.is_empty() {
                dirs.insert(dir.to_string());
            }
        }
    }
    folders
}

/// Whether the zip at `zip` holds a Brain (its names alone).
pub fn holds_brains(zip: &Path) -> Result<bool, String> {
    let names = names(zip, &open(zip)?)?;
    Ok(!brain_ids(names.iter().map(String::as_str), 1).is_empty())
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
        // one past the most, so `restricted` refuses a zip of more
        brains: brain_ids(names.iter().map(String::as_str), BRAINS_MAX + 1),
        brain_folders: brain_folders(names.iter().map(String::as_str)),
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

/// `brains.json`, beside a zip holding Brains (Finite writes it as it
/// stages the zip): the Brains it was read for, and their restricted
/// folders. A Brain it was read for and lists no folder of is restricted
/// nowhere.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Brains {
    pub read_for: Vec<String>,
    pub restricted: Vec<RestrictedBrain>,
}

/// The restricted folders of the Brains `survey` holds, from `brains.json`
/// in `folder`, kept to the folders the zip holds. A zip with Brains and
/// no such file, or one read for other Brains (another agent's), is
/// refused: without it, the importer would open every folder to the whole
/// team.
pub fn restricted(folder: &Path, survey: &Survey) -> Result<Vec<RestrictedBrain>, String> {
    if survey.brains.is_empty() {
        return Ok(Vec::new());
    }
    if survey.brains.len() > BRAINS_MAX {
        return Err(format!("its zip holds more than {BRAINS_MAX} Brains"));
    }
    let path = folder.join(BRAINS);
    let missing = || format!("its zip holds Brains, and no {BRAINS} beside it says which of their folders were restricted");
    let metadata = std::fs::metadata(&path).map_err(|_| missing())?;
    if metadata.len() > MANIFEST_MAX_BYTES as u64 {
        return Err(format!("{BRAINS} is past {MANIFEST_MAX_BYTES} bytes"));
    }
    let bytes = std::fs::read(&path).map_err(|error| format!("{BRAINS}: {error}"))?;
    let Brains { read_for, restricted: mut brains } = serde_json::from_slice(&bytes).map_err(|_| format!("{BRAINS} is not the file Finite writes beside a zip with Brains"))?;
    let unread: Vec<&str> = survey.brains.iter().filter(|brain| !read_for.contains(brain)).map(String::as_str).collect();
    if !unread.is_empty() || brains.iter().any(|brain| !read_for.contains(&brain.brain)) {
        let which = if unread.is_empty() { "it names others".to_string() } else { unread.join(", ") };
        return Err(format!("{BRAINS} was not written for this zip's Brains ({which}): ask Finite for this agent's"));
    }
    // each Brain's folders the zip holds, no others
    brains.retain_mut(|brain| {
        let Some(present) = survey.brain_folders.get(&brain.brain) else { return false };
        brain.folders.retain(|folder| present.contains(folder.path.trim_matches('/')));
        !brain.folders.is_empty()
    });
    let bounded = read_for.len() <= BRAINS_MAX && brains.len() <= BRAINS_MAX && brains.iter().all(|brain| brain.folders.len() <= FOLDERS_MAX && brain.folders.iter().all(|folder| folder.readers.len() <= READERS_MAX));
    if !bounded {
        return Err(format!("{BRAINS} names more than {BRAINS_MAX} Brains, {FOLDERS_MAX} folders a Brain or {READERS_MAX} readers a folder"));
    }
    Ok(brains)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use fragment_proto::migrations::RestrictedFolder;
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
    /// files and their bytes (not the summary), its SimpleX chat, its
    /// Brains and their folders, what stayed behind as the summary says,
    /// and how many files a prefix of it holds. Valid: a zip without a
    /// summary says nothing stayed. Invalid: a file that is no zip.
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
        assert_eq!(s.brains, ["team"]);
        assert_eq!(s.brain_folders["team"], BTreeSet::from(["Field Notes".to_string()]));
        assert_eq!((s.left.len(), s.left_files.clone(), s.left_more), (2, vec![1, 40], 3));
        assert_eq!(s.left[0], LeftBehind { path: "agent/.env".into(), bytes: 120, why: "secret".into() });
        assert_eq!(s.zip_bytes, std::fs::metadata(&zip).unwrap().len());
        assert_eq!((s.files_in(0), s.files_in(s.zip_bytes)), (0, 4));
        assert!(holds_brains(&zip).unwrap());
        write_zip(&zip, &[("workspace/notes.md", b"hello")], false);
        let plain = survey(&zip).unwrap();
        assert_eq!((plain.files, plain.left.len(), plain.left_more, plain.simplex), (1, 0, 0, false));
        assert!(!holds_brains(&zip).unwrap());
        std::fs::write(&zip, b"not a zip").unwrap();
        assert!(survey(&zip).unwrap_err().contains("is not a zip"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Goal: a zip with Brains carries the restricted folders Finite
    /// wrote beside it, kept to the folders it holds. Invalid: no
    /// brains.json, one written for another zip's Brains, or one past its
    /// bounds, refuses the stage, saying why: the importer would open every
    /// folder to the whole team.
    #[test]
    fn brains_travel_with_their_restrictions() {
        let dir = std::env::temp_dir().join(format!("box-mover-brains-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = Survey { brains: vec!["team".into()], brain_folders: BTreeMap::from([("team".into(), BTreeSet::from(["HR".to_string(), "Notes".to_string()]))]), ..Survey::default() };
        assert!(restricted(&dir, &s).unwrap_err().contains("no brains.json"));
        let folder = |path: &str| RestrictedFolder { path: path.into(), access: "restricted".into(), readers: vec!["ann@example.org".into()] };
        let write = |b: &Brains| std::fs::write(dir.join(BRAINS), serde_json::to_vec(b).unwrap()).unwrap();
        write(&Brains { read_for: vec!["team".into()], restricted: vec![RestrictedBrain { brain: "team".into(), members: 3, folders: vec![folder("/HR/"), folder("Gone")] }] });
        let kept = restricted(&dir, &s).unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].folders, vec![folder("/HR/")], "a folder the zip doesn't hold is left out");
        assert_eq!(restricted(&dir, &Survey::default()).unwrap(), vec![], "no Brains, nothing to read");
        write(&Brains { read_for: vec!["other".into()], restricted: vec![] });
        assert!(restricted(&dir, &s).unwrap_err().contains("not written for this zip's Brains (team)"));
        write(&Brains { read_for: vec!["team".into()], restricted: vec![RestrictedBrain { brain: "team".into(), members: 3, folders: vec![RestrictedFolder { readers: vec!["x".into(); READERS_MAX + 1], ..folder("HR") }] }] });
        assert!(restricted(&dir, &s).unwrap_err().contains("readers a folder"));
        std::fs::write(dir.join(BRAINS), b"[]").unwrap();
        assert!(restricted(&dir, &s).unwrap_err().contains("is not the file Finite writes"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
