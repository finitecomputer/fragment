//! A disk's remote, as the platform's route answers its guest (FPAC's
//! docs/contract.md, "The remote's calls"; the cell's `fpac.mjs`), from a
//! folder on this host: a stand-in for that route and its bucket, so the
//! Docker lane runs a real disk's daemon in a real image (docs/computers.md,
//! "A disk"). One disk; each life's epoch named at its start (`life`). The
//! head moves for the running life alone, as the contract's rules say
//! (`fpac_store::head::decide`), less their checks within a life.
//!
//! The daemon dials `fpac.fragment.internal` on port 80, which a test may
//! not listen on: a forwarder in a container of its own carries it here
//! (`Forwarder`), and the guest's `--add-host` names that container.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Body as _, Incoming};
use hyper::{Method, Request, Response, StatusCode};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use fragment_bridge::net::{self, Body};

/// The disk's name, as `GET /open` says it.
pub const DISK: &str = "disk-1";
/// The computer's 20 GB, as the platform gives it
/// (`fragment_core::computer::fpac::DISK_VOLUME_BYTES`): FPAC refuses a
/// cache under twice its unshipped budget, which a smaller volume is.
pub const VOLUME_BYTES: u64 = 20_000 << 20;
/// An object's largest body: a pack's (`OBJECT_BYTES_MAX`).
const OBJECT_BYTES_MAX: usize = 96 << 20;
/// An object's name, at most (`NAME_BYTES_MAX`).
const NAME_BYTES_MAX: usize = 96;
/// A head's line, at most.
const HEAD_BYTES_MAX: usize = 1 << 10;

struct State {
    root: PathBuf,
    epoch: u64,
    head: Option<String>,
    /// Its puts' and gets' rates, as Cloudflare's carry a container's
    /// (`pace`): none, as fast as this host's disk.
    paced: Option<Paced>,
}

/// A link's rate each way, bytes a second, and when each is next free:
/// a body takes its bytes' share of it, after any before it.
struct Paced {
    put_bytes_per_s: u64,
    get_bytes_per_s: u64,
    put_free: tokio::time::Instant,
    get_free: tokio::time::Instant,
}

pub struct Remote {
    pub addr: SocketAddr,
    state: Arc<Mutex<State>>,
    _stop: watch::Sender<bool>,
}

impl Remote {
    /// Its objects under `root` (made anew), its first life's epoch 1.
    pub async fn start(root: &Path) -> Remote {
        let _ = std::fs::remove_dir_all(root);
        std::fs::create_dir_all(root).expect("the remote's folder");
        let state = Arc::new(Mutex::new(State { root: root.to_path_buf(), epoch: 1, head: None, paced: None }));
        let listener = tokio::net::TcpListener::bind("0.0.0.0:0").await.expect("the remote listens");
        let addr = listener.local_addr().expect("an address");
        let (stop, stop_rx) = watch::channel(false);
        let s = state.clone();
        tokio::spawn(net::serve(listener, move |req, _| answer(s.clone(), req), stop_rx));
        Remote { addr, state, _stop: stop }
    }

    /// The next start's life: its epoch, later than any before.
    pub fn life(&self, epoch: u64) {
        let mut s = self.state.lock().unwrap();
        assert!(epoch > s.epoch, "a life's epoch grows");
        s.epoch = epoch;
    }

    /// The disk's head, as the last post of a running life left it.
    pub fn head(&self) -> Option<String> {
        self.state.lock().unwrap().head.clone()
    }

    /// Its objects' bodies carried at these rates from now (bytes a
    /// second), as a container's link to the bucket is, not this host's
    /// disk: what a move's copy waits on (FIN-1204).
    #[allow(dead_code)]
    pub fn pace(&self, put_bytes_per_s: u64, get_bytes_per_s: u64) {
        let now = tokio::time::Instant::now();
        self.state.lock().unwrap().paced = Some(Paced { put_bytes_per_s, get_bytes_per_s, put_free: now, get_free: now });
    }
}

/// Waits for a body of `bytes` its share of the link, if paced: from when
/// the link is next free, its bytes' time.
async fn paced(state: &Arc<Mutex<State>>, put: bool, bytes: usize) {
    let until = {
        let mut s = state.lock().unwrap();
        let Some(p) = s.paced.as_mut() else { return };
        let (rate, free) = if put { (p.put_bytes_per_s, &mut p.put_free) } else { (p.get_bytes_per_s, &mut p.get_free) };
        let took = std::time::Duration::from_secs_f64(bytes as f64 / rate.max(1) as f64);
        *free = (*free).max(tokio::time::Instant::now()) + took;
        *free
    };
    tokio::time::sleep_until(until).await;
}

fn refuse(status: StatusCode, why: &str) -> Response<Body> {
    net::respond(status, "text/plain", why.to_string())
}

/// `e<epoch>/<rest>`: its epoch, if the name is the contract's.
fn name_epoch(name: &str) -> Option<u64> {
    let (epoch, rest) = name.strip_prefix('e')?.split_once('/')?;
    let well_formed = name.len() <= NAME_BYTES_MAX
        && !epoch.is_empty()
        && epoch.len() <= 20
        && !epoch.starts_with('0')
        && epoch.bytes().all(|b| b.is_ascii_digit())
        && rest.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
        && rest.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-');
    well_formed.then(|| epoch.parse().ok()).flatten()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

async fn answer(state: Arc<Mutex<State>>, req: Request<Incoming>) -> Response<Body> {
    let (parts, body) = req.into_parts();
    let path = parts.uri.path().to_string();
    let header = |n: &str| parts.headers.get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
    match (&parts.method, path.as_str()) {
        (&Method::GET, "/open") => {
            let s = state.lock().unwrap();
            Response::builder()
                .status(StatusCode::OK)
                .header("x-fpac-disk", DISK)
                .header("x-fpac-epoch", s.epoch.to_string())
                .header("x-fpac-volume-bytes", VOLUME_BYTES.to_string())
                .header("x-fpac-head", s.head.clone().unwrap_or_else(|| "none".into()))
                .body(Full::new(Bytes::new()))
                .unwrap()
        }
        (&Method::POST, "/head") => {
            let Ok(Ok(line)) = Limited::new(body, HEAD_BYTES_MAX).collect().await.map(|b| String::from_utf8(b.to_bytes().to_vec())) else {
                return refuse(StatusCode::BAD_REQUEST, "a head too long");
            };
            let line = line.trim().to_string();
            let mut s = state.lock().unwrap();
            if line.split(' ').next().and_then(|e| e.parse::<u64>().ok()) != Some(s.epoch) {
                return refuse(StatusCode::CONFLICT, "another life's head");
            }
            let same = s.head.as_deref() == Some(line.as_str());
            s.head = Some(line);
            Response::builder().status(StatusCode::OK).header("x-fpac-head-answer", if same { "same" } else { "taken" }).body(Full::new(Bytes::new())).unwrap()
        }
        (method, p) if p.starts_with("/o/") => {
            let name = &p[3..];
            let Some(epoch) = name_epoch(name) else { return refuse(StatusCode::BAD_REQUEST, "a name outside the grammar") };
            let file = state.lock().unwrap().root.join(name);
            match *method {
                Method::GET => {
                    let got = get(&file, header("range").as_deref());
                    paced(&state, false, got.body().size_hint().exact().unwrap_or(0) as usize).await;
                    got
                }
                Method::PUT => {
                    if epoch != state.lock().unwrap().epoch {
                        return refuse(StatusCode::FORBIDDEN, "another life's epoch");
                    }
                    let Ok(collected) = Limited::new(body, OBJECT_BYTES_MAX).collect().await else { return refuse(StatusCode::PAYLOAD_TOO_LARGE, "past an object's bound") };
                    let bytes = collected.to_bytes();
                    paced(&state, true, bytes.len()).await;
                    put(&file, &bytes, header("x-fpac-sha256").as_deref())
                }
                _ => refuse(StatusCode::METHOD_NOT_ALLOWED, "get or put"),
            }
        }
        _ => refuse(StatusCode::NOT_FOUND, "not the contract's"),
    }
}

fn get(file: &Path, range: Option<&str>) -> Response<Body> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(file) else { return refuse(StatusCode::NOT_FOUND, "no such object") };
    let Some(range) = range else {
        let mut bytes = vec![];
        f.read_to_end(&mut bytes).expect("an object read");
        return Response::builder().status(StatusCode::OK).header("x-fpac-sha256", hex(&Sha256::digest(&bytes))).body(Full::new(Bytes::from(bytes))).unwrap();
    };
    let Some((first, last)) = range.strip_prefix("bytes=").and_then(|r| r.split_once('-')).and_then(|(f, l)| Some((f.parse::<u64>().ok()?, l.parse::<u64>().ok()?))) else {
        return refuse(StatusCode::BAD_REQUEST, "a range we do not serve");
    };
    let len = f.metadata().expect("an object's size").len();
    if first >= len || last < first {
        return refuse(StatusCode::RANGE_NOT_SATISFIABLE, "past its end");
    }
    let last = last.min(len - 1);
    let mut bytes = vec![0u8; (last - first + 1) as usize];
    f.seek(SeekFrom::Start(first)).and_then(|_| f.read_exact(&mut bytes)).expect("a range read");
    Response::builder().status(StatusCode::PARTIAL_CONTENT).header("content-range", format!("bytes {first}-{last}/{len}")).body(Full::new(Bytes::from(bytes))).unwrap()
}

/// Put-if-absent: created, the same bytes again (an answer lost), or
/// another writer's.
fn put(file: &Path, body: &[u8], named: Option<&str>) -> Response<Body> {
    let sum = hex(&Sha256::digest(body));
    if named != Some(sum.as_str()) {
        return refuse(StatusCode::BAD_REQUEST, "a body that is not its checksum's");
    }
    let (status, stored) = match std::fs::read(file) {
        Ok(there) if there == body => (StatusCode::OK, sum),
        Ok(there) => (StatusCode::CONFLICT, hex(&Sha256::digest(&there))),
        Err(_) => {
            let tmp = file.with_extension("put");
            std::fs::create_dir_all(file.parent().expect("e<epoch>/")).expect("the epoch's folder");
            std::fs::write(&tmp, body).and_then(|()| std::fs::rename(&tmp, file)).expect("the object kept");
            (StatusCode::CREATED, sum)
        }
    };
    Response::builder().status(status).header("x-fpac-sha256", stored).body(Full::new(Bytes::new())).unwrap()
}

/// Port 80 of a container of its own, carried to `remote` on this host:
/// the address a guest's `--add-host fpac.fragment.internal:<it>` names.
/// Python's, from the image under test (it has no other forwarder).
pub struct Forwarder {
    pub ip: String,
    id: String,
    docker: String,
}

const FORWARD: &str = r#"import asyncio, sys
to = (sys.argv[1], int(sys.argv[2]))
async def pipe(r, w):
    try:
        while (b := await r.read(1 << 16)):
            w.write(b)
            await w.drain()
    finally:
        w.close()
async def serve(r, w):
    tr, tw = await asyncio.open_connection(*to)
    await asyncio.gather(pipe(r, tw), pipe(tr, w), return_exceptions=True)
async def main():
    s = await asyncio.start_server(serve, '0.0.0.0', 80)
    async with s:
        await s.serve_forever()
asyncio.run(main())
"#;

impl Forwarder {
    pub fn start(docker: &str, image: &str, remote: &Remote) -> Forwarder {
        let out = Command::new(docker)
            .args(["run", "-d", "--platform", super::platform(), "--add-host", "host.docker.internal:host-gateway", "--entrypoint", "/usr/bin/python3", image, "-c", FORWARD, "host.docker.internal"])
            .arg(remote.addr.port().to_string())
            .output()
            .expect("docker runs");
        assert!(out.status.success(), "the forwarder: {}", String::from_utf8_lossy(&out.stderr));
        let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let ip = Command::new(docker).args(["inspect", "-f", "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}", &id]).output().expect("docker runs");
        let ip = String::from_utf8_lossy(&ip.stdout).trim().to_string();
        assert!(!ip.is_empty(), "the forwarder's address");
        Forwarder { ip, id, docker: docker.to_string() }
    }
}

impl Drop for Forwarder {
    fn drop(&mut self) {
        let _ = Command::new(&self.docker).args(["rm", "-f", &self.id]).output();
    }
}

#[cfg(test)]
mod tests {
    use super::name_epoch;

    #[test]
    fn a_name_is_the_contracts() {
        assert_eq!(name_epoch("e1/p0"), Some(1));
        assert_eq!(name_epoch("e12/m3-0.pack"), Some(12));
        for bad in ["e0/p0", "e01/p0", "e1/", "e1/0p", "e1/P0", "e1/../x", "x1/p0", "e/p0", "e1"] {
            assert_eq!(name_epoch(bad), None, "{bad}");
        }
    }
}
