//! A stack's run under a supervisor, as a self-hosted box runs it: a
//! systemd unit with `Restart=on-failure`, `KillMode=control-group` and
//! `KillSignal=SIGINT`. The run lasts until a stop is asked for or a
//! process it needs exits, and ends cleanly only on a stop asked for:
//! Ctrl-C to its group (a terminal's, or the unit's stop), or SIGTERM or
//! SIGHUP to it (`signals::on_termination`). A node or OpenBao that ends
//! by itself fails the run, whatever its own status, so the supervisor
//! starts it again (FIN-516). `xtask dev` runs its stack so.

use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::Duration;

use anyhow::{bail, Result};

use crate::openbao::OpenBao;
use crate::signals::Interrupt;
use crate::Node;

/// How often the run looks whether its node or OpenBao has exited.
const WATCH_EVERY: Duration = Duration::from_millis(250);

/// The lines of a log a failed run shows: the reason is near its end.
const TAIL_LINES: usize = 30;

/// The bytes of a log's end read for them, at most: a box's node log
/// grows with every request for as long as the node runs.
const TAIL_BYTES: u64 = 16 * 1024;

/// What ended a run.
#[derive(Debug)]
pub enum Ended {
    /// Its node's process exited.
    Node { what: &'static str, status: ExitStatus },
    /// Its OpenBao exited, and the node was stopped.
    OpenBao { status: ExitStatus },
}

/// How a run ended: what ended it, whether a stop was asked for, and the
/// log of what ended, which says why.
#[derive(Debug)]
pub struct End {
    pub ended: Ended,
    pub asked: bool,
    pub log: PathBuf,
}

/// Runs until a stop is asked for or the node or OpenBao exits, then
/// stops the node if it still runs, and says how the run ended. Call it
/// once the node has started, Ctrl-C is outlived (`interrupt`) and
/// termination is handled (`signals::on_termination`): a termination's own
/// thread kills what the process started and ends the process, so on one
/// this never returns. Unbounded, as a server's run is.
pub fn until_end(node: Node, mut openbao: Option<&mut OpenBao>, interrupt: Interrupt) -> Result<End> {
    let bao_exit = loop {
        if node.exited()? {
            break None;
        }
        if let Some(status) = openbao.as_deref_mut().map(OpenBao::exited).transpose()?.flatten() {
            break Some(status);
        }
        std::thread::sleep(WATCH_EVERY);
    };
    if crate::signals::terminating() {
        // bounded by the termination's thread, which ends the process
        loop {
            std::thread::park();
        }
    }
    let (what, node_log) = (node.what(), node.log.clone());
    let (ended, log) = match bao_exit {
        None => (Ended::Node { what, status: node.wait()? }, node_log),
        Some(status) => {
            // a Ctrl-C stops OpenBao and the node together; else the node
            // runs on without its secrets, so it is stopped
            if interrupt.heard() {
                node.wait()?;
            } else {
                println!("OpenBao exited ({status}) with no stop asked: stopping the node");
                // past its stop's time it is killed; the caller's sweep
                // runs either way
                if let Err(e) = node.stop() {
                    println!("the node did not stop cleanly: {e:#}");
                }
            }
            (Ended::OpenBao { status }, openbao.map(|b| b.layout().log()).unwrap_or(node_log))
        }
    };
    let asked = interrupt.settle()?;
    Ok(End { ended, asked, log })
}

impl End {
    /// What ended the run, in a line.
    pub fn line(&self) -> String {
        match &self.ended {
            Ended::Node { what, status } => format!("the node ({what}) exited: {status}"),
            Ended::OpenBao { status } => format!("OpenBao exited: {status}; the node is stopped"),
        }
    }

    /// Ok on a stop asked for. Else an error saying what ended, how, and
    /// the end of its log: the process exits non-zero, and its supervisor
    /// starts it again.
    pub fn result(&self) -> Result<()> {
        if self.asked {
            return Ok(());
        }
        let lines = tail(&self.log);
        let log = self.log.display();
        match &self.ended {
            Ended::Node { what, status } => bail!("the node ({what}) exited by itself ({status}), with no stop asked: the run fails, so its supervisor starts it again. The end of its log, {log}:\n{lines}"),
            Ended::OpenBao { status } => bail!("OpenBao exited by itself ({status}), with no stop asked, so the node was stopped: the run fails, so its supervisor starts it again. The end of its log, {log}:\n{lines}"),
        }
    }
}

/// The last `TAIL_LINES` lines of a log, from its last `TAIL_BYTES` alone,
/// or why it can't be read.
pub fn tail(log: &Path) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let read = || -> std::io::Result<String> {
        let mut f = std::fs::File::open(log)?;
        let len = f.metadata()?.len();
        f.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))?;
        let mut bytes = Vec::new();
        f.take(TAIL_BYTES).read_to_end(&mut bytes)?;
        let text = String::from_utf8_lossy(&bytes);
        let mut lines: Vec<&str> = text.lines().collect();
        // a read that starts mid-file starts mid-line: that line goes,
        // unless it is all there is
        if len > TAIL_BYTES && lines.len() > 1 {
            lines.remove(0);
        }
        Ok(lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n"))
    };
    read().unwrap_or_else(|e| format!("(unread: {e})"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    /// A directory of this test's own under target/tmp.
    fn scratch(name: &str) -> PathBuf {
        let dir = crate::repo_root().join(format!("target/tmp/watch-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        dir
    }

    /// Goal: a run ends cleanly only on a stop asked for; a node or OpenBao
    /// that exits by itself fails it, whatever its status (a celld node
    /// that fences exits 3; one sent SIGTERM by someone else exits 0), and
    /// says what ended, how, where its log is, and the log's end. Valid:
    /// asked, either way. Invalid: unasked, each kind and status, and a
    /// log that can't be read.
    #[test]
    fn a_run_ends_cleanly_only_on_a_stop_asked_for() {
        let exit = |code: i32| ExitStatus::from_raw(code << 8);
        let killed = ExitStatus::from_raw(9);
        let dir = scratch("end");
        // a long-running node's log: far more than the end that is read
        let log = dir.join("node.log");
        let mut text: String = (0..20_000).map(|i| format!("request {i}: 200\n")).collect();
        text.push_str("SELF-FENCE: node lease not renewed within TTL\n");
        std::fs::write(&log, &text).expect("write the log");
        let end = |asked: bool, ended: Ended, log: &Path| End { ended, asked, log: log.to_path_buf() };
        for status in [exit(0), exit(3), killed] {
            assert!(end(true, Ended::Node { what: "celld dev", status }, &log).result().is_ok(), "asked, {status}");
            assert!(end(true, Ended::OpenBao { status }, &log).result().is_ok(), "asked, OpenBao {status}");
            let e = end(false, Ended::Node { what: "celld dev", status }, &log).result().expect_err("unasked fails").to_string();
            assert!(e.contains("the node (celld dev) exited by itself") && e.contains(&status.to_string()), "{e}");
            assert!(e.contains(&log.display().to_string()) && e.ends_with("SELF-FENCE: node lease not renewed within TTL"), "names its log and ends with its end: {e}");
            assert!(e.contains("request 19999: 200") && !e.contains("request 19900: 200"), "its last lines alone: {e}");
            let e = end(false, Ended::OpenBao { status }, &log).result().expect_err("unasked fails").to_string();
            assert!(e.contains("OpenBao exited by itself") && e.contains("the node was stopped"), "{e}");
            let e = end(false, Ended::Node { what: "celld dev", status }, &dir.join("gone.log")).result().expect_err("unasked fails").to_string();
            assert!(e.contains("(unread: "), "a log that can't be read still fails the run, saying so: {e}");
        }
        std::fs::remove_dir_all(&dir).expect("remove the log");
    }

    /// Goal: a log's end is read from its last bytes alone, whole lines
    /// only, however long the log; a log of one long line keeps that
    /// line's end; a short log is read whole.
    #[test]
    fn a_log_tail_reads_only_the_end() {
        let dir = scratch("tail");
        let long = dir.join("long.log");
        let text: String = (0..100_000).map(|i| format!("line {i}\n")).collect();
        std::fs::write(&long, &text).expect("write the long log");
        let got = tail(&long);
        let lines: Vec<&str> = got.lines().collect();
        assert_eq!(lines.len(), TAIL_LINES);
        assert_eq!(lines.last(), Some(&"line 99999"));
        assert_eq!(lines.first(), Some(&format!("line {}", 100_000 - TAIL_LINES).as_str()));
        let one = dir.join("one.log");
        std::fs::write(&one, "x".repeat(40_000)).expect("write a log of one long line");
        assert_eq!(tail(&one).len(), TAIL_BYTES as usize, "a single long line keeps its end");
        let short = dir.join("short.log");
        std::fs::write(&short, "one\ntwo\n").expect("write the short log");
        assert_eq!(tail(&short), "one\ntwo");
        std::fs::remove_dir_all(&dir).expect("remove the logs");
    }
}
