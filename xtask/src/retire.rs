//! The debt ledger's retirement dates (docs/technical-debt-ledger.md, "Retire
//! by"). An entry that is a retirement (a second way to do one job, a path
//! kept for older releases or clients, a move's leftovers) says by when it
//! goes, as a date or as after another entry. `cargo xtask check` warns of
//! each date passed, and of each entry still waiting on one the ledger no
//! longer holds. A warning, never a failure: a day passing never stops a
//! merge (a new gate warns first). The date lives in the ledger alone; the
//! Linear issue that does the work links the entry.

use std::fmt;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub const LEDGER: &str = "docs/technical-debt-ledger.md";
/// An entry's line, a bullet of its own (an empty one is read, and warns).
const MARK: &str = "- **Retire by:**";

/// Why one entry is due.
#[derive(Debug, PartialEq, Eq)]
pub enum Why {
    /// Its date (YYYY-MM-DD) is before today.
    Passed(String),
    /// It retires after an entry the ledger no longer holds.
    Gone(String),
    /// Its line names neither a date nor `after "<an entry's title>"`.
    Unread(String),
    /// It has more than one line.
    Twice,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Due {
    /// Its `Retire by` line, from 1.
    pub line: usize,
    pub title: String,
    pub why: Why,
}

impl fmt::Display for Due {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (line, title) = (self.line, &self.title);
        match &self.why {
            Why::Passed(date) => write!(f, "{LEDGER}:{line}: \"{title}\" was to retire by {date}: retire it, or move its date in a PR that says why"),
            Why::Gone(after) => write!(f, "{LEDGER}:{line}: \"{title}\" retires after \"{after}\", which the ledger no longer holds: give it a date of its own"),
            Why::Unread(value) => write!(f, "{LEDGER}:{line}: \"{title}\" says Retire by {value:?}: name a date (YYYY-MM-DD) or after \"<another entry's title>\""),
            Why::Twice => write!(f, "{LEDGER}:{line}: \"{title}\" has a second Retire by line: keep one"),
        }
    }
}

/// What a line names: a date, or another entry's title.
enum By<'a> {
    Date(&'a str),
    After(&'a str),
}

fn by(value: &str) -> Option<By<'_>> {
    if let Some(rest) = value.strip_prefix("after \"") {
        return rest.split_once('"').map(|(title, _)| By::After(title)).filter(|b| matches!(b, By::After(t) if !t.is_empty()));
    }
    let date = value.get(..10)?;
    let b = date.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if !(digits(0..4) && b[4] == b'-' && digits(5..7) && b[7] == b'-' && digits(8..10)) || value[10..].chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    let (year, month, day): (u32, u32, u32) = (date[..4].parse().ok()?, date[5..7].parse().ok()?, date[8..10].parse().ok()?);
    // a day its month has, February's in a leap year too
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    (1..=days).contains(&day).then_some(By::Date(date))
}

/// Every entry of `ledger` due on `today` (YYYY-MM-DD).
pub fn due(ledger: &str, today: &str) -> Vec<Due> {
    let mut titles: Vec<&str> = Vec::new();
    // (its line, its entry, what it says, its entry's earlier lines)
    let mut said: Vec<(usize, &str, String, usize)> = Vec::new();
    let mut lines = ledger.lines().enumerate().peekable();
    while let Some((i, line)) = lines.next() {
        if let Some(title) = line.strip_prefix("## ") {
            titles.push(title.trim());
        } else if let Some(value) = line.strip_prefix(MARK) {
            let title = titles.last().copied().unwrap_or("");
            let mut value = value.trim().to_string();
            // its bullet's wrapped lines
            while let Some((_, next)) = lines.next_if(|(_, l)| l.starts_with("  ") && !l.trim().is_empty()) {
                value.push(' ');
                value.push_str(next.trim());
            }
            let earlier = said.iter().filter(|(_, t, _, _)| *t == title).count();
            said.push((i + 1, title, value, earlier));
        }
    }
    let mut due = Vec::new();
    for (line, title, value, earlier) in said {
        let why = if earlier > 0 {
            Some(Why::Twice)
        } else {
            match by(&value) {
                Some(By::Date(date)) => (date < today).then(|| Why::Passed(date.to_string())),
                Some(By::After(after)) if after == title => Some(Why::Unread(value.clone())),
                Some(By::After(after)) => (!titles.contains(&after)).then(|| Why::Gone(after.to_string())),
                None => Some(Why::Unread(value.clone())),
            }
        };
        due.extend(why.map(|why| Due { line, title: title.to_string(), why }));
    }
    due
}

/// Today, UTC, as the ledger writes a date.
fn today() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (y, m, d) = fragment_core::cron::civil((secs / 86_400) as i64);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Each entry due, said on stderr as a warning; nothing fails.
pub fn warn(root: &Path) {
    match std::fs::read_to_string(root.join(LEDGER)) {
        Ok(text) => {
            for d in due(&text, &today()) {
                eprintln!("warning: {d}");
            }
        }
        Err(e) => eprintln!("warning: {LEDGER} not read, so no retirement was checked: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEDGER_TEXT: &str = "# Technical debt ledger\n\n## Old flags\n\n- **Shortcut:** kept.\n- **Delete when:** a sweep.\n- **Retire by:** 2027-01-15 (FIN-527).\n\n## Two doors\n\n- **Delete when:** the last move.\n- **Retire by:** 2027-01-31\n\n## Root trust\n\n- **Retire by:** after \"Two doors\".\n\n## A vendor's workaround\n\n- **Delete when:** upstream fixes it.\n";

    fn whys(text: &str, today: &str) -> Vec<(usize, String, Why)> {
        due(text, today).into_iter().map(|d| (d.line, d.title, d.why)).collect()
    }

    /// Goal: an entry warns only once its date has passed; on its date, and
    /// before it, nothing. Method: the same ledger read on three days.
    #[test]
    fn an_entry_is_due_the_day_after_its_date() {
        assert_eq!(whys(LEDGER_TEXT, "2027-01-14"), vec![]);
        assert_eq!(whys(LEDGER_TEXT, "2027-01-15"), vec![]);
        assert_eq!(whys(LEDGER_TEXT, "2027-01-16"), vec![(7, "Old flags".into(), Why::Passed("2027-01-15".into()))]);
        assert_eq!(whys(LEDGER_TEXT, "2027-02-01").len(), 2, "both dates passed; the after waits on an entry still there");
    }

    /// Goal: an entry that retires after another is quiet while that one is
    /// in the ledger, and due once it is gone (retired). Method: the ledger
    /// without "Two doors".
    #[test]
    fn an_after_is_due_once_its_entry_is_gone() {
        let retired = LEDGER_TEXT.replace("## Two doors\n\n- **Delete when:** the last move.\n- **Retire by:** 2027-01-31\n\n", "");
        assert_eq!(whys(&retired, "2026-12-08"), vec![(11, "Root trust".into(), Why::Gone("Two doors".into()))]);
        let d = &due(&retired, "2026-12-08")[0];
        assert_eq!(d.to_string(), "docs/technical-debt-ledger.md:11: \"Root trust\" retires after \"Two doors\", which the ledger no longer holds: give it a date of its own");
    }

    /// Goal: a line's wrapped title reads whole, as the ledger wraps its
    /// bullets at two spaces. Method: an after split across two lines.
    #[test]
    fn a_wrapped_after_reads_whole() {
        let text = "## The finite.computer move (FIN-463)\n\n- **Delete when:** x.\n\n## A team brain\n\n- **Retire by:** after \"The finite.computer\n  move (FIN-463)\", or with FIN-780.\n\n## Next\n";
        assert_eq!(whys(text, "2030-01-01"), vec![]);
        assert_eq!(whys(&text.replace("## The finite.computer move (FIN-463)\n\n- **Delete when:** x.\n\n", ""), "2030-01-01"), vec![(3, "A team brain".into(), Why::Gone("The finite.computer move (FIN-463)".into()))]);
    }

    /// Goal: a line that names neither a date nor an entry, an after naming
    /// its own entry, and a second line each warn, whatever the day; none is
    /// taken as a date. Method: each form in an entry of its own.
    #[test]
    fn a_line_that_does_not_read_warns() {
        for (value, unread) in [("soon", true), ("", true), ("2027-1-15", true), ("2027-13-01", true), ("2027-02-29", true), ("2027-04-31", true), ("1900-02-29", true), ("15/01/2027", true), ("2027-01-15x", true), ("20270115", true), ("after Two doors", true), ("after \"\"", true), ("after \"Me\"", true), ("2027-01-15, FIN-947", false), ("2027-01-15", false), ("2028-02-29", false), ("2000-02-29", false)] {
            let text = format!("## Me\n\n- **Retire by:** {value}\n");
            let got = whys(&text, "2000-01-01");
            assert_eq!(got.iter().any(|(_, _, w)| matches!(w, Why::Unread(_))), unread, "{value}");
        }
        let twice = "## Me\n\n- **Retire by:** 2027-01-15\n- **Retire by:** 2027-02-15\n";
        assert_eq!(whys(twice, "2000-01-01"), vec![(4, "Me".into(), Why::Twice)]);
        // a bullet with nothing after it, not even a space, is still its line
        assert_eq!(whys("## Me\n\n- **Retire by:**\n", "2000-01-01"), vec![(3, "Me".into(), Why::Unread(String::new()))]);
    }

    /// Goal: the real ledger's lines all read, so a typo is caught when it
    /// is written, not as a silent entry that never warns. Only a line that
    /// does not read fails here: a date passing, or an entry retired before
    /// the one waiting on it, is a warning of `check`'s and never this
    /// test's. Method: the ledger as committed, read on the first day.
    #[test]
    fn the_ledgers_own_lines_read() {
        let text = std::fs::read_to_string(fragment_devstack::repo_root().join(LEDGER)).expect("the ledger");
        let unread: Vec<String> = due(&text, "0000-00-00").iter().filter(|d| matches!(d.why, Why::Unread(_) | Why::Twice)).map(ToString::to_string).collect();
        assert!(unread.is_empty(), "{unread:#?}");
    }

    /// Goal: today reads as the ledger writes a date. Method: its shape.
    #[test]
    fn today_is_a_date_the_ledger_writes() {
        let t = today();
        assert!(matches!(by(&t), Some(By::Date(d)) if d == t), "{t}");
    }
}
