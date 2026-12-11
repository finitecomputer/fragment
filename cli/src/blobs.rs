//! Large files on the Rust cell (phase 2 slice E): a file of 1 MiB or more
//! is kept in git as a git-lfs pointer, and its bytes in the fragment's
//! blob store. Sync uploads the bytes before it commits the pointer, and
//! downloads a pointer's bytes when it pulls one, so a folder always holds
//! real files, at the threshold the host names (`blobMinBytes` in status).

use std::sync::Mutex;

use anyhow::{anyhow, bail, Result};
use fragment_core::blob::{self, sha256_hex};
use fragment_proto::{ErrorBody, FragmentStatus, Reason};

use crate::api::Client;

/// Returned by [`Blobs::store`] when a private (`only_you`) blob upload is
/// refused because the destination shard is no longer strictly private.
#[derive(Debug)]
pub struct BlobNotPrivate(pub String);

impl std::fmt::Display for BlobNotPrivate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BlobNotPrivate {}

pub struct Blobs<'a> {
    client: &'a Client,
    name: &'a str,
    only_you: bool,
    /// the host's threshold once asked: a pass's transfers at once
    /// (`sync::BLOB_TRANSFERS_AT_ONCE`) share it, and ask it once
    min: Mutex<Option<Option<u64>>>,
}

impl<'a> Blobs<'a> {
    pub fn new(client: &'a Client, name: &'a str) -> Blobs<'a> {
        Blobs { client, name, only_you: false, min: Mutex::new(None) }
    }

    /// Like [`Blobs::new`], but asks the server to enforce strict `only_you`
    /// privacy (`?onlyYou=1`) on every blob upload.
    pub fn new_private(client: &'a Client, name: &'a str) -> Blobs<'a> {
        Blobs { client, name, only_you: true, min: Mutex::new(None) }
    }

    /// The host's blob threshold, asked once per pass (`None`: it keeps
    /// everything in git).
    fn min_bytes(&self) -> Result<Option<u64>> {
        let mut min = self.min.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = *min {
            return Ok(m);
        }
        let status: FragmentStatus = self.client.call_as(self.client.get(&format!("/api/f/{}/status", self.name))?)?;
        *min = Some(status.blob_min_bytes);
        Ok(status.blob_min_bytes)
    }

    /// Whether bytes of `size` are kept as a blob here (else in git).
    pub fn keeps(&self, size: u64) -> Result<bool> {
        Ok(size >= blob::BLOB_MIN_BYTES as u64 && self.min_bytes()?.is_some_and(|min| size >= min))
    }

    fn path(&self, sha: &str) -> String {
        format!("/api/f/{}/blobs/{sha}", self.name)
    }

    /// What git holds for these local bytes: the bytes themselves, or, for
    /// a large file on a host with blobs, its pointer once the bytes are
    /// uploaded (an upload the store already has is skipped).
    pub fn store(&self, bytes: Vec<u8>) -> Result<Vec<u8>> {
        if bytes.len() < blob::BLOB_MIN_BYTES {
            return Ok(bytes);
        }
        match self.min_bytes()? {
            Some(min) if bytes.len() as u64 >= min => {}
            _ => return Ok(bytes),
        }
        let sha = sha256_hex(&bytes);
        let size = bytes.len() as u64;
        let put_path = if self.only_you { format!("{}?onlyYou=1", self.path(&sha)) } else { self.path(&sha) };
        let head = self.client.head(&self.path(&sha))?;
        if head.status == 404 || self.only_you {
            let resp = self.client.put_blob(&put_path, bytes, None)?;
            if resp.status == 403 {
                if let Ok(err) = serde_json::from_slice::<ErrorBody>(&resp.body) {
                    if err.reason == Some(Reason::NotPrivate) {
                        return Err(anyhow::Error::new(BlobNotPrivate(err.message)));
                    }
                }
            }
            self.client.call(resp)?;
        } else if !head.ok() {
            bail!("checking blob {sha}: http {}", head.status);
        }
        Ok(blob::pointer(&sha, size).into_bytes())
    }

    /// A file's bytes from what git holds: a pointer's come from the blob
    /// store, checked against the hash it names.
    pub fn resolve(&self, bytes: Vec<u8>) -> Result<Vec<u8>> {
        let Some(p) = blob::parse(&bytes) else { return Ok(bytes) };
        let resp = self.client.get_sized(&self.path(&p.sha256), p.size)?;
        if !resp.ok() {
            return Err(anyhow::Error::new(resp.refusal()).context(format!("the bytes of blob {}", p.sha256)));
        }
        if sha256_hex(&resp.body) != p.sha256 {
            return Err(anyhow!("blob {} arrived with other bytes", p.sha256));
        }
        Ok(resp.body)
    }
}

/// The hash a local file is compared by: a pointer names its bytes' hash.
pub fn content_sha(git_bytes: &[u8]) -> String {
    match blob::parse(git_bytes) {
        Some(p) => p.sha256,
        None => sha256_hex(git_bytes),
    }
}

/// Whether a file this size in git could be a pointer to a local file this size.
pub fn could_point(git_size: u64, local_size: u64) -> bool {
    git_size <= blob::POINTER_MAX_BYTES as u64 && local_size >= blob::BLOB_MIN_BYTES as u64
}
