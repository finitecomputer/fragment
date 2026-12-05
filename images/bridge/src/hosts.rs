//! The platform's names, pinned in `/etc/hosts` (FIN-1065;
//! docs/computers.md, "The platform's names"). On Cloudflare, a
//! container's DNS asks the public resolvers its `resolv.conf` names first
//! even for a name the platform intercepts, and answers that name itself
//! only once they reply: from a location where they did not, every lookup
//! of `model.fragment.internal` and `backups.sandbox.internal` failed
//! (EAI_AGAIN) for most of an hour, though the platform was up. Its
//! intercepts match the request's Host and the TLS server name at any
//! address (measured on preview, 2026-12-04), so a guest whose hosts file
//! names them looks nothing up.
//!
//! The start says where (`FRAGMENT_INTERNAL_PIN`, an IPv4 address: the
//! runtime's answer for an intercepted name), and the image's first
//! program writes the pin at once, before anything looks a name up, with
//! no lookup of its own (`pin_from_env`). A start that names none (a
//! self-hosted box: its engine answers each name itself, with an address of
//! its own) is left as it is. Then, in the background, the runtime's own
//! answer is asked once of the resolvers (`check`): one that differs is
//! pinned instead, and said.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;

use crate::ev;
use crate::net::Backoff;

/// The hosts file.
pub const HOSTS: &str = "/etc/hosts";
/// The pinned hosts file, bound over `HOSTS` where the runtime mounts that
/// read-only (Cloudflare's, measured on preview 2026-12-04: `/etc/hosts`
/// `ro`, its container's PID 1 holding CAP_SYS_ADMIN); later writes go to
/// it through the bind.
pub const BOUND: &str = "/run/fragment-hosts";
/// The resolvers' file, read by `check`.
pub const RESOLV_CONF: &str = "/etc/resolv.conf";
/// What the pin and its check came to, `{pin, dns}`, which the bridge
/// tells the platform on its next read of its view (`reach`): written by
/// whichever program pins (Hermes' pre-init and its `pin-check`, the
/// stub's PID 1).
pub const STATE: &str = "/run/fragment-hosts.json";
/// Where the start says to pin them: an IPv4 address.
pub const PIN_ENV: &str = "FRAGMENT_INTERNAL_PIN";
/// Every name the platform intercepts for a computer's guest: its egress
/// routes (cell/intercepts.mjs `intercept`) and the Sandbox SDK's backups
/// host, which each save and restore registers for itself, so it is
/// pinned before its intercept exists.
pub const NAMES: [&str; 5] = ["api.fragment.internal", "model.fragment.internal", "fpac.fragment.internal", "codestorage.fragment.internal", "backups.sandbox.internal"];
/// The name `check` asks about: registered before every start.
const ASKED: &str = "api.fragment.internal";
/// The pin's lines, between these two.
const BEGIN: &str = "# fragment: the platform's names, pinned at each start (FRAGMENT_INTERNAL_PIN)";
const END: &str = "# fragment: end of the platform's names";
/// A hosts file read whole is at most this large (a container's has a few
/// lines; one past it is no one's to rewrite).
const HOSTS_MAX_BYTES: u64 = 64 * 1024;
/// The resolvers `check` asks, at most: musl's MAXNS.
const RESOLVERS_MAX: usize = 3;
/// One round's wait for an answer from any of them.
const ASK_MS: u64 = 2_000;
/// How often `check` asks again, all its life, unless `BRIDGE_DNS_CHECK_MS`
/// says (the stub's lanes: seconds): public DNS can stop answering where a
/// computer runs at any time, and its owner is told (FIN-1108).
const CHECK_EVERY_MS: u64 = 5 * 60_000;
/// The least it may say: a period under it would ask public DNS needlessly.
const CHECK_EVERY_MS_MIN: u64 = 1_000;
/// A DNS answer read, at most (UDP without EDNS).
const ANSWER_MAX_BYTES: usize = 512;

/// What a pin did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pin {
    /// The names are pinned to it.
    Pinned(Ipv4Addr),
    /// The start named no address: nothing written, any old pin taken out.
    Unasked,
    /// A line of the file's own names one of them (`--add-host`, an
    /// operator's): the file is left as it is.
    Theirs(&'static str),
}

/// `text` without its pin.
pub fn unpinned(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut inside = false;
    for line in text.lines() {
        match line.trim() {
            l if l == BEGIN => inside = true,
            l if l == END && inside => inside = false,
            _ if inside => {}
            _ => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out
}

/// The first of `NAMES` a line of `text` maps (comments aside).
pub fn named(text: &str) -> Option<&'static str> {
    text.lines().filter_map(|l| l.split('#').next()).flat_map(|l| l.split_whitespace().skip(1)).find_map(|n| NAMES.iter().copied().find(|p| n.eq_ignore_ascii_case(p)))
}

/// `text` (unpinned) with the names pinned to `addr`, after its own lines.
pub fn pinned(text: &str, addr: Ipv4Addr) -> String {
    let mut out = unpinned(text);
    out.push_str(BEGIN);
    out.push('\n');
    out.push_str(&addr.to_string());
    for name in NAMES {
        out.push(' ');
        out.push_str(name);
    }
    out.push('\n');
    out.push_str(END);
    out.push('\n');
    out
}

/// The address `value` names, or why it names none.
pub fn address(value: &str) -> Result<Ipv4Addr, String> {
    value.trim().parse::<Ipv4Addr>().map_err(|_| format!("{PIN_ENV} is an IPv4 address, not {value:?}"))
}

/// Pins the names in the hosts file at `path` to `addr` (None: takes any
/// old pin out), unless a line of its own names one of them. Written in
/// place: Docker's hosts file is a bind mount, which a rename cannot
/// replace; one mounted read-only gets a copy bound over it (`bind_over`).
pub fn pin_at(path: &Path, addr: Option<Ipv4Addr>) -> std::io::Result<Pin> {
    let len = std::fs::metadata(path)?.len();
    if len > HOSTS_MAX_BYTES {
        return Err(std::io::Error::other(format!("{} is {len} bytes, past {HOSTS_MAX_BYTES}", path.display())));
    }
    let text = std::fs::read_to_string(path)?;
    let own = unpinned(&text);
    if let Some(name) = named(&own) {
        return Ok(Pin::Theirs(name));
    }
    let (next, pin) = match addr {
        Some(a) => (pinned(&own, a), Pin::Pinned(a)),
        None => (own, Pin::Unasked),
    };
    if next != text {
        match overwrite(path, &next) {
            Err(e) if e.raw_os_error() == Some(libc::EROFS) => bind_over(path, &next, Path::new(BOUND))?,
            written => written?,
        }
    }
    Ok(pin)
}

/// Records `key` (`pin`, `dns`: one of `reach::PINS` or `reach::CHECKS`;
/// `dnsSince`: ms) as `value` in `STATE`, beside the others; a write that
/// fails is left unsaid.
fn record(key: &str, value: impl Into<serde_json::Value>) {
    let mut v: serde_json::Value = std::fs::read_to_string(STATE).ok().and_then(|t| serde_json::from_str(&t).ok()).filter(serde_json::Value::is_object).unwrap_or_else(|| serde_json::json!({}));
    v[key] = value.into();
    let _ = std::fs::write(STATE, v.to_string());
}

/// `text` over the file at `path`, in place, then the file cut to its
/// length: never empty while every process reads it (a truncate first
/// left a moment with no names, when a lookup would ask DNS: Codex on
/// FIN-1065's PR). Opening a read-only mount for writing fails with EROFS.
fn overwrite(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
    f.write_all(text.as_bytes())?;
    f.set_len(text.len() as u64)
}

/// `text` written to `copy` (readable by all, as a hosts file is) and
/// bound over `path`, a file the runtime mounted read-only: every process
/// of the container reads the copy there from then on, and a later write
/// to `path` writes the copy.
fn bind_over(path: &Path, text: &str, copy: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(copy, text)?;
    std::fs::set_permissions(copy, std::fs::Permissions::from_mode(0o644))?;
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(std::io::Error::other);
    let (from, to) = (c(copy)?, c(path)?);
    // SAFETY: two NUL-terminated paths that live past the call; a bind
    // mount takes no filesystem type and no data
    let bound = unsafe { libc::mount(from.as_ptr(), to.as_ptr(), std::ptr::null(), libc::MS_BIND, std::ptr::null()) };
    match bound {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// The start's pin (`PIN_ENV`), written at once, said: what the image's
/// first program does, before anything looks a name up. Its address, when
/// pinned, for `check`.
pub fn pin_from_env() -> Option<Ipv4Addr> {
    // a start's own state: a snapshot's carries its last
    let _ = std::fs::remove_file(STATE);
    let asked = match std::env::var(PIN_ENV).ok().filter(|v| !v.trim().is_empty()) {
        None => None,
        Some(v) => match address(&v) {
            Ok(a) => Some(a),
            Err(why) => {
                ev!("hosts.unpinned", { "error": why });
                record("pin", "unpinned");
                return None;
            }
        },
    };
    match pin_at(Path::new(HOSTS), asked) {
        Ok(Pin::Pinned(a)) => {
            ev!("hosts.pinned", { "address": a.to_string(), "names": NAMES });
            record("pin", "pinned");
            Some(a)
        }
        Ok(Pin::Unasked) => None,
        Ok(Pin::Theirs(name)) => {
            ev!("hosts.theirs", { "name": name });
            record("pin", "theirs");
            None
        }
        Err(e) => {
            ev!("hosts.unpinned", { "error": e.to_string() });
            record("pin", "unpinned");
            None
        }
    }
}

/// The resolvers `resolv.conf`'s `text` names, at most `RESOLVERS_MAX`.
pub fn resolvers(text: &str) -> Vec<IpAddr> {
    text.lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            (w.next() == Some("nameserver")).then(|| w.next()).flatten()
        })
        .filter_map(|a| a.parse::<IpAddr>().ok())
        .take(RESOLVERS_MAX)
        .collect()
}

/// A standard query, recursion desired, for `name`'s A record.
pub fn query(id: u16, name: &str) -> Vec<u8> {
    let mut q = Vec::with_capacity(18 + name.len());
    q.extend_from_slice(&id.to_be_bytes());
    q.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.split('.') {
        assert!(!label.is_empty() && label.len() < 64, "a name of ours has proper labels");
        q.push(label.len() as u8);
        q.extend_from_slice(label.as_bytes());
    }
    q.extend_from_slice(&[0, 0, 1, 0, 1]);
    q
}

/// The first A record for `query`'s own name in `answer`, if `answer` is
/// its reply: a record of any other name (a CNAME's target, or anything a
/// reply adds) is no answer for it, since its address would pin every
/// platform name (Codex on FIN-1065's PR). Bounded by `answer`'s length;
/// anything malformed is no answer.
pub fn a_record(query: &[u8], answer: &[u8]) -> Option<Ipv4Addr> {
    let header = 12;
    let question = query.get(header..)?;
    // the question's name, without its type and class
    let name = question.get(..question.len().checked_sub(4)?)?;
    // its id, a reply (QR), no error (RCODE 0), and its own question
    if answer.get(..2)? != query.get(..2)? || answer.get(2)? & 0x80 == 0 || answer.get(3)? & 0x0f != 0 || answer.get(header..header + question.len())? != question {
        return None;
    }
    let count = u16::from_be_bytes([*answer.get(6)?, *answer.get(7)?]);
    let mut i = header + question.len();
    for _ in 0..count {
        // its owner: the question's when it points at it (offset 12) or
        // spells it out whole; labels then a pointer, or a pointer
        // elsewhere, are another name's
        let start = i;
        let ours = loop {
            let b = *answer.get(i)?;
            match b {
                0 => {
                    i += 1;
                    break answer.get(start..i)?.eq_ignore_ascii_case(name);
                }
                b if b & 0xc0 == 0xc0 => {
                    let pointer = answer.get(i..i + 2)?;
                    i += 2;
                    break i - start == 2 && pointer == [0xc0, 0x0c];
                }
                // the reserved label types (0x40, 0x80): malformed
                b if b & 0xc0 != 0 => return None,
                b => i += 1 + usize::from(b),
            }
        };
        let fixed = answer.get(i..i + 10)?;
        let (kind, class, len) = (u16::from_be_bytes([fixed[0], fixed[1]]), u16::from_be_bytes([fixed[2], fixed[3]]), usize::from(u16::from_be_bytes([fixed[8], fixed[9]])));
        let data = answer.get(i + 10..i + 10 + len)?;
        if ours && kind == 1 && class == 1 && len == 4 {
            return Some(Ipv4Addr::new(data[0], data[1], data[2], data[3]));
        }
        i += 10 + len;
    }
    None
}

/// One round: `ASKED`'s A record from the first of `servers` to answer,
/// within `ASK_MS`.
async fn ask(servers: &[SocketAddr]) -> Option<Ipv4Addr> {
    let id = (crate::net::jitter_seed() & 0xffff) as u16;
    let q = query(id, ASKED);
    let asks = servers.iter().map(|server| {
        let q = q.clone();
        let server = *server;
        Box::pin(async move {
            let bind: SocketAddr = if server.is_ipv4() { (Ipv4Addr::UNSPECIFIED, 0).into() } else { (std::net::Ipv6Addr::UNSPECIFIED, 0).into() };
            let sock = UdpSocket::bind(bind).await.ok()?;
            sock.send_to(&q, server).await.ok()?;
            let mut buf = [0u8; ANSWER_MAX_BYTES];
            // replies to another query, or from another host, are skipped
            loop {
                let (n, from) = sock.recv_from(&mut buf).await.ok()?;
                if from == server {
                    if let Some(a) = a_record(&q, &buf[..n]) {
                        return Some(a);
                    }
                }
            }
        })
    });
    let first = async {
        let mut pending: Vec<_> = asks.collect();
        while !pending.is_empty() {
            let (answer, _, rest) = futures_util::future::select_all(pending).await;
            if answer.is_some() {
                return answer;
            }
            pending = rest;
        }
        None
    };
    tokio::time::timeout(Duration::from_millis(ASK_MS), first).await.ok().flatten()
}

/// The runtime's own answer for an intercepted name, asked of the
/// resolvers `resolv.conf` names (the hosts file would answer the pin)
/// every `CHECK_EVERY_MS`, all its life: one that differs from the pin is
/// pinned instead (`repinned`); no answer within a round is `failing`,
/// from that round's time (`dnsSince`) until one answers. Each change is
/// recorded for the bridge to tell the platform (`reach`), which tells the
/// computer's owner: their agents' web may not work. The platform's own
/// names go on through the pin.
pub async fn check(pin: Ipv4Addr) {
    let every = std::env::var("BRIDGE_DNS_CHECK_MS").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(CHECK_EVERY_MS).max(CHECK_EVERY_MS_MIN);
    let servers: Vec<SocketAddr> = resolvers(&std::fs::read_to_string(RESOLV_CONF).unwrap_or_default()).into_iter().map(|ip| SocketAddr::new(ip, 53)).collect();
    if servers.is_empty() {
        ev!("hosts.unchecked", { "address": pin.to_string(), "why": "resolv.conf names no resolver" });
        record("dnsSince", crate::log::now_ms());
        record("dns", "failing");
        return;
    }
    let (mut pinned, mut settled, mut said) = (pin, "ok", None);
    // bounded by its container's life: one round each `every`
    loop {
        let now = match ask(&servers).await {
            Some(answer) if answer != pinned => {
                match pin_at(Path::new(HOSTS), Some(answer)) {
                    Ok(Pin::Pinned(_)) => ev!("hosts.repinned", { "from": pinned.to_string(), "to": answer.to_string() }),
                    Ok(other) => ev!("hosts.repinned", { "from": pinned.to_string(), "to": answer.to_string(), "left": format!("{other:?}") }),
                    Err(e) => ev!("hosts.unpinned", { "from": pinned.to_string(), "to": answer.to_string(), "error": e.to_string() }),
                }
                (pinned, settled) = (answer, "repinned");
                settled
            }
            Some(_) => settled,
            None => "failing",
        };
        if said != Some(now) {
            if now == "failing" {
                record("dnsSince", crate::log::now_ms());
            }
            record("dns", now);
            ev!("hosts.dns", { "address": pinned.to_string(), "dns": now });
            said = Some(now);
        }
        tokio::time::sleep(Duration::from_millis(every)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOCKERS: &str = "127.0.0.1\tlocalhost\n::1\tlocalhost ip6-localhost ip6-loopback\n172.17.0.5\tabc123\n";

    #[test]
    fn a_pin_names_every_platform_name_after_the_files_own_lines() {
        let a = Ipv4Addr::new(11, 9, 0, 1);
        let text = pinned(DOCKERS, a);
        assert!(text.starts_with(DOCKERS), "its own lines kept, first: {text}");
        let line = format!("11.9.0.1 {}", NAMES.join(" "));
        assert!(text.lines().any(|l| l == line), "{text}");
        // a start again replaces it, never stacks another
        assert_eq!(pinned(&text, a), text);
        let moved = pinned(&text, Ipv4Addr::new(11, 0, 0, 1));
        assert_eq!(moved.matches(BEGIN).count(), 1);
        assert!(moved.contains("11.0.0.1 api.fragment.internal") && !moved.contains("11.9.0.1"), "{moved}");
        assert_eq!(unpinned(&moved), DOCKERS);
    }

    #[test]
    fn a_file_that_names_one_itself_is_left_as_it_is() {
        // the bridge's Docker tests (`--add-host api.fragment.internal:host-gateway`)
        let theirs = format!("{DOCKERS}172.17.0.1\tapi.fragment.internal\n");
        assert_eq!(named(&theirs), Some("api.fragment.internal"));
        assert_eq!(named(DOCKERS), None);
        // a comment or a pin of ours names none
        assert_eq!(named(&format!("{DOCKERS}# 1.2.3.4 api.fragment.internal\n")), None);
        assert_eq!(named(&unpinned(&pinned(DOCKERS, Ipv4Addr::LOCALHOST))), None);
        let dir = std::env::temp_dir().join(format!("hosts-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("hosts");
        std::fs::write(&path, &theirs).unwrap();
        assert_eq!(pin_at(&path, Some(Ipv4Addr::new(11, 9, 0, 1))).unwrap(), Pin::Theirs("api.fragment.internal"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);
        // pinned, then a start that names no address takes it out
        std::fs::write(&path, DOCKERS).unwrap();
        assert_eq!(pin_at(&path, Some(Ipv4Addr::new(11, 9, 0, 1))).unwrap(), Pin::Pinned(Ipv4Addr::new(11, 9, 0, 1)));
        assert!(std::fs::read_to_string(&path).unwrap().contains("11.9.0.1 api.fragment.internal"));
        assert_eq!(pin_at(&path, None).unwrap(), Pin::Unasked);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), DOCKERS);
        // a re-pin to a shorter address leaves nothing of the longer one
        pin_at(&path, Some(Ipv4Addr::new(111, 111, 111, 111))).unwrap();
        pin_at(&path, Some(Ipv4Addr::new(1, 1, 1, 1))).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), pinned(DOCKERS, Ipv4Addr::new(1, 1, 1, 1)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bind_that_cannot_be_made_says_why_and_changes_nothing() {
        // run unprivileged: mount(2) refuses, the copy written, the target as it was
        let dir = std::env::temp_dir().join(format!("hosts-bind-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (target, copy) = (dir.join("hosts"), dir.join("copy"));
        std::fs::write(&target, DOCKERS).unwrap();
        let text = pinned(DOCKERS, Ipv4Addr::new(11, 9, 0, 1));
        match bind_over(&target, &text, &copy) {
            Err(e) => assert!(matches!(e.raw_os_error(), Some(libc::EPERM) | Some(libc::EACCES)), "{e}"),
            // a root test run may bind: the target reads the copy, then undo it
            Ok(()) => {
                assert_eq!(std::fs::read_to_string(&target).unwrap(), text);
                let to = std::ffi::CString::new(target.to_str().unwrap()).unwrap();
                assert_eq!(unsafe { libc::umount(to.as_ptr()) }, 0);
            }
        }
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), text);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), DOCKERS);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_start_names_an_ipv4_address() {
        assert_eq!(address(" 11.9.0.1 "), Ok(Ipv4Addr::new(11, 9, 0, 1)));
        for bad in ["", "fd00::119:1", "api.fragment.internal", "11.9.0"] {
            assert!(address(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_resolvers_are_resolv_confs_first_three() {
        let text = "# Generated\nnameserver 1.1.1.1\nnameserver 9.9.9.9\noptions edns0\nnameserver 2606:4700:4700::1111\nnameserver 8.8.8.8\nnameserver nonsense\n";
        assert_eq!(resolvers(text), vec!["1.1.1.1".parse::<IpAddr>().unwrap(), "9.9.9.9".parse().unwrap(), "2606:4700:4700::1111".parse().unwrap()]);
        assert!(resolvers("").is_empty());
    }

    /// `query`'s reply, with `answers` (type, data) after it, each named
    /// by a pointer to the question.
    fn reply(q: &[u8], rcode: u8, answers: &[(u16, &[u8])]) -> Vec<u8> {
        let mut r = q.to_vec();
        r[2] = 0x81;
        r[3] = 0x80 | rcode;
        r[6..8].copy_from_slice(&(answers.len() as u16).to_be_bytes());
        for (kind, data) in answers {
            r.extend_from_slice(&[0xc0, 0x0c]);
            r.extend_from_slice(&kind.to_be_bytes());
            r.extend_from_slice(&[0, 1, 0, 0, 0, 1]);
            r.extend_from_slice(&(data.len() as u16).to_be_bytes());
            r.extend_from_slice(data);
        }
        r
    }

    #[tokio::test]
    async fn a_round_takes_the_first_resolver_that_answers() {
        // one resolver never answers (public DNS down from a location), one
        // answers another id first, then the A record
        let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let fake = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let fake_at = fake.local_addr().unwrap();
        let answering = tokio::spawn(async move {
            let mut buf = [0u8; 512];
            let (n, from) = fake.recv_from(&mut buf).await.unwrap();
            let q = buf[..n].to_vec();
            let mut stale = reply(&q, 0, &[(1, &[6, 6, 6, 6])]);
            stale[0] ^= 0xff;
            fake.send_to(&stale, from).await.unwrap();
            fake.send_to(&reply(&q, 0, &[(1, &[11, 9, 0, 1])]), from).await.unwrap();
        });
        let t0 = Instant::now();
        assert_eq!(ask(&[silent.local_addr().unwrap(), fake_at]).await, Some(Ipv4Addr::new(11, 9, 0, 1)));
        assert!(t0.elapsed() < Duration::from_millis(ASK_MS), "the first answer, not the round's bound");
        answering.await.unwrap();
        // none answering: the round's bound, then none
        let t0 = Instant::now();
        assert_eq!(ask(&[silent.local_addr().unwrap()]).await, None);
        assert!(t0.elapsed() >= Duration::from_millis(ASK_MS));
    }

    #[test]
    fn an_a_record_is_read_from_its_own_reply_alone() {
        let q = query(0x1234, ASKED);
        assert_eq!(&q[..2], &[0x12, 0x34]);
        assert_eq!(q.len(), 12 + ASKED.len() + 2 + 4);
        // a CNAME's record first, then the A record (11.9.0.1, as preview's)
        let ok = reply(&q, 0, &[(5, &[3, b'a', b'b', b'c', 0]), (1, &[11, 9, 0, 1])]);
        assert_eq!(a_record(&q, &ok), Some(Ipv4Addr::new(11, 9, 0, 1)));
        // NXDOMAIN, no answer, another id, another question: none
        assert_eq!(a_record(&q, &reply(&q, 3, &[])), None);
        assert_eq!(a_record(&q, &reply(&q, 0, &[])), None);
        let mut other = ok.clone();
        other[1] ^= 1;
        assert_eq!(a_record(&q, &other), None);
        assert_eq!(a_record(&q, &reply(&query(0x1234, "model.fragment.internal"), 0, &[(1, &[1, 2, 3, 4])])), None);
        // an A record of another name: a CNAME's target (a pointer past the
        // question), another name spelled out, or labels then a pointer
        let another = |owner: &[u8]| {
            let mut r = reply(&q, 0, &[]);
            r[6..8].copy_from_slice(&1u16.to_be_bytes());
            r.extend_from_slice(owner);
            r.extend_from_slice(&[0, 1, 0, 1, 0, 0, 0, 1, 0, 4, 6, 6, 6, 6]);
            r
        };
        assert_eq!(a_record(&q, &another(&[0xc0, 0x20])), None);
        assert_eq!(a_record(&q, &another(b"\x04evil\x07example\x00")), None);
        assert_eq!(a_record(&q, &another(&[3, b'a', b'p', b'i', 0xc0, 0x10])), None);
        // its own name spelled out, in any case, is its own
        let spelled: Vec<u8> = q[12..q.len() - 4].iter().map(u8::to_ascii_uppercase).collect();
        assert_eq!(a_record(&q, &another(&spelled)), Some(Ipv4Addr::new(6, 6, 6, 6)));
        // a reserved label type: malformed
        assert_eq!(a_record(&q, &another(&[0x40, 0])), None);
        // cut anywhere, or a length past its end: none, never a panic
        for n in 0..ok.len() {
            assert_eq!(a_record(&q, &ok[..n]), None, "cut at {n}");
        }
        let mut long = ok.clone();
        let at = long.len() - 6;
        long[at..at + 2].copy_from_slice(&[0xff, 0xff]);
        assert_eq!(a_record(&q, &long), None);
    }
}
