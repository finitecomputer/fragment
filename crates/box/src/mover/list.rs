//! IT's list of agents to bring over: the CSV they keep, one row per old
//! agent (docs/self-host/move-agents.md). IT own it, so they choose which
//! agent is offered, when, and to which email. The box mover reads it
//! again before each roster.
//!
//! Columns are found by their header, case and spaces aside, in any order:
//!
//! | Column | Needed | Says |
//! |---|---|---|
//! | `Agent ID` | yes | the old agent's id, as Finite named it, and the folder its staged files are in |
//! | `Agent` | yes | its name, as its offer shows it |
//! | `New address` (or `New address (IT fills in)`) | one of these two | the email its person signs in to the box with |
//! | `Current sign-in email` | | their email on the old platform, used when `New address` is blank unless the row says it needs a new one |
//! | `Needs a new … address` | no | `yes`: the current email can't sign in to the box, so the row waits for `New address` |
//! | `Bring over` | no | blank or `no`: not yet; `yes`; or a date, `2026-12-31`, from that day on (UTC). Without this column, a row is offered once it has an address and its files are staged |
//! | `#` | no | the row's number, as the box mover prints it |
//!
//! Every other column (sizes, notes) is read by no one. A list whose rows
//! are not as wide as its header, or with two columns either address could
//! be read from, is refused whole: a field read from the wrong column could
//! offer an agent to the wrong person.

use std::path::Path;

use fragment_proto::migrations::{valid_old, TEXT_MAX_BYTES};

/// The list's file at most: a few hundred rows are a few kilobytes.
pub const LIST_MAX_BYTES: u64 = 4 * 1024 * 1024;
/// Rows at most (a roster takes `ROSTER_PEOPLE_MAX` people).
pub const ROWS_MAX: usize = 5_000;

/// One row, as read: nothing decided yet but its own fields' shape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// `#`, or the row's line in the file.
    pub number: String,
    pub old: String,
    pub name: String,
    /// Whom it is for: the email they sign in to the box with, as the
    /// box's registry keeps it; `None` while it has none.
    pub email: Option<String>,
    pub bring_over: BringOver,
    /// Why the row can't be used as it is (an id that is none, an email
    /// that is none): it is never offered, and the mover says why.
    pub refused: Option<String>,
}

/// IT's word on when a row is offered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BringOver {
    /// The list has no `Bring over` column: once it is staged.
    Unmarked,
    /// Blank or `no`: not yet.
    NotYet,
    Yes,
    /// From this day on (`YYYY-MM-DD`, UTC).
    From(String),
}

impl BringOver {
    /// Whether it is offered on `today` (`YYYY-MM-DD`).
    pub fn now(&self, today: &str) -> bool {
        match self {
            BringOver::Unmarked | BringOver::Yes => true,
            BringOver::NotYet => false,
            BringOver::From(day) => day.as_str() <= today,
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ListError {
    #[error("{0}")]
    Unreadable(String),
    #[error("the list is past {LIST_MAX_BYTES} bytes")]
    TooLarge,
    #[error("the list has no header row")]
    NoHeader,
    #[error("the list has no {0:?} column")]
    NoColumn(&'static str),
    #[error("the list has no \"New address\" or \"Current sign-in email\" column: no row could say whom it is for")]
    NoAddress,
    #[error("the list names the column {0:?} twice")]
    ColumnTwice(String),
    #[error("the list is past {ROWS_MAX} rows")]
    TooManyRows,
    #[error("line {0} has a quote that never closes")]
    OpenQuote(usize),
    #[error("line {line} has {got} fields, and the header {want}: a field may be in the wrong column")]
    Width { line: usize, got: usize, want: usize },
    #[error("the list has two columns {0:?} could be read from: keep one")]
    Ambiguous(&'static str),
}

/// The list at `path`, each row read.
pub fn read(path: &Path) -> Result<Vec<Row>, ListError> {
    let unreadable = |error: std::io::Error| ListError::Unreadable(format!("{}: {error}", path.display()));
    let metadata = std::fs::metadata(path).map_err(unreadable)?;
    if metadata.len() > LIST_MAX_BYTES {
        return Err(ListError::TooLarge);
    }
    let bytes = std::fs::read(path).map_err(unreadable)?;
    // a spreadsheet's export may be in its own code page: UTF-8 alone is
    // read, never guessed at
    let text = String::from_utf8(bytes).map_err(|_| ListError::Unreadable(format!("{}: not UTF-8 text (save it as \"CSV UTF-8\")", path.display())))?;
    parse(&text)
}

/// The list's text, each row read.
pub fn parse(text: &str) -> Result<Vec<Row>, ListError> {
    let mut records = records(text.strip_prefix('\u{feff}').unwrap_or(text))?.into_iter();
    let (_, header) = records.next().ok_or(ListError::NoHeader)?;
    let columns = Columns::of(&header)?;
    let mut rows = Vec::new();
    for (line, fields) in records {
        if fields.iter().all(|field| field.trim().is_empty()) {
            continue;
        }
        if rows.len() == ROWS_MAX {
            return Err(ListError::TooManyRows);
        }
        if fields.len() != header.len() {
            return Err(ListError::Width { line, got: fields.len(), want: header.len() });
        }
        rows.push(columns.row(line, &fields));
    }
    Ok(rows)
}

/// Where each column the mover reads is, by its header.
struct Columns {
    number: Option<usize>,
    old: usize,
    name: usize,
    new_address: Option<usize>,
    current: Option<usize>,
    needs_new: Option<usize>,
    bring_over: Option<usize>,
}

/// A header as it is compared: lower case, its spaces one.
fn key(header: &str) -> String {
    header.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

impl Columns {
    fn of(header: &[String]) -> Result<Columns, ListError> {
        let keys: Vec<String> = header.iter().map(|h| key(h)).collect();
        for (i, k) in keys.iter().enumerate() {
            if !k.is_empty() && keys[..i].contains(k) {
                return Err(ListError::ColumnTwice(header[i].trim().to_string()));
            }
        }
        let find = |name: &str| keys.iter().position(|k| k == name);
        // the one column `named` matches, if any; two are refused
        let one = |named: &dyn Fn(&str) -> bool, what: &'static str| {
            let mut found = keys.iter().enumerate().filter(|(_, k)| named(k)).map(|(i, _)| i);
            match (found.next(), found.next()) {
                (at, None) => Ok(at),
                _ => Err(ListError::Ambiguous(what)),
            }
        };
        let columns = Columns {
            number: find("#"),
            old: find("agent id").ok_or(ListError::NoColumn("Agent ID"))?,
            name: find("agent").ok_or(ListError::NoColumn("Agent"))?,
            new_address: one(&|k| k == "new address" || k == "new address (it fills in)", "New address")?,
            current: find("current sign-in email"),
            // `Needs a new @<org> address`: its middle is the org's own domain
            needs_new: one(&|k| k.starts_with("needs a new ") && k.ends_with(" address"), "Needs a new … address")?,
            bring_over: find("bring over"),
        };
        if columns.new_address.is_none() && columns.current.is_none() {
            return Err(ListError::NoAddress);
        }
        Ok(columns)
    }

    fn row(&self, line: usize, fields: &[String]) -> Row {
        let at = |i: Option<usize>| i.and_then(|i| fields.get(i)).map(|f| f.trim()).unwrap_or("");
        let number = Some(at(self.number)).filter(|n| !n.is_empty()).map_or_else(|| format!("line {line}"), str::to_string);
        let old = at(Some(self.old)).to_string();
        let name = at(Some(self.name)).to_string();
        let mut refused = None;
        if !valid_old(&old) {
            refused = Some("its Agent ID is not one: 1 to 64 letters, digits, - and _".to_string());
        } else if name.is_empty() || name.len() > TEXT_MAX_BYTES {
            refused = Some(format!("its Agent is its name, 1 to {TEXT_MAX_BYTES} bytes"));
        }
        let new_address = at(self.new_address);
        let needs_new = yes(at(self.needs_new));
        let written = if !new_address.is_empty() {
            Some(new_address)
        } else if !needs_new {
            Some(at(self.current)).filter(|c| !c.is_empty())
        } else {
            None
        };
        let email = match written.map(email) {
            Some(Some(email)) => Some(email),
            Some(None) => {
                refused.get_or_insert_with(|| "its address is not an email".to_string());
                None
            }
            None => None,
        };
        let bring_over = match self.bring_over {
            None => BringOver::Unmarked,
            Some(i) => {
                let word = fields.get(i).map(|f| f.trim()).unwrap_or("");
                match word.to_lowercase().as_str() {
                    "" | "no" | "n" => BringOver::NotYet,
                    w if yes(w) => BringOver::Yes,
                    _ if day(word) => BringOver::From(word.to_string()),
                    _ => {
                        refused.get_or_insert_with(|| "its Bring over is blank, yes, or a date (2026-12-31)".to_string());
                        BringOver::NotYet
                    }
                }
            }
        };
        Row { number, old, name, email, bring_over, refused }
    }
}

fn yes(word: &str) -> bool {
    matches!(word.trim().to_lowercase().as_str(), "yes" | "y" | "x" | "true")
}

/// An email as the box's registry keeps it (`signin.rs` `email_of`, and
/// `fragment_core::migrations::email_key`): trimmed, ASCII lower case,
/// something either side of one `@`, within a roster's text.
pub fn email(text: &str) -> Option<String> {
    let email = text.trim().to_ascii_lowercase();
    let (local, domain) = email.split_once('@')?;
    let fine = !local.is_empty() && !domain.is_empty() && !domain.contains('@') && email.len() <= TEXT_MAX_BYTES && !email.chars().any(|c| c.is_whitespace() || c.is_control());
    fine.then_some(email)
}

/// Whether `word` is a day, `YYYY-MM-DD`.
fn day(word: &str) -> bool {
    let b = word.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' || !digits(0..4) || !digits(5..7) || !digits(8..10) {
        return false;
    }
    let (month, date) = (&word[5..7], &word[8..10]);
    ("01"..="12").contains(&month) && ("01"..="31").contains(&date)
}

/// Today, `YYYY-MM-DD`, in UTC, from the days since the epoch (Howard
/// Hinnant's `civil_from_days`).
pub fn today(epoch_ms: i64) -> String {
    let z = epoch_ms.div_euclid(86_400_000) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The CSV's records (RFC 4180: fields in double quotes may hold commas,
/// line breaks and doubled quotes), each with the line it starts on.
fn records(text: &str) -> Result<Vec<(usize, Vec<String>)>, ListError> {
    let mut records = Vec::new();
    let (mut fields, mut field) = (Vec::new(), String::new());
    let (mut quoted, mut line, mut starts) = (false, 1usize, 1usize);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            (true, '"') => quoted = false,
            (true, c) => {
                if c == '\n' {
                    line += 1;
                }
                field.push(c);
            }
            (false, '"') if field.trim().is_empty() => {
                field.clear();
                quoted = true;
            }
            (false, ',') => fields.push(std::mem::take(&mut field)),
            (false, '\r') if chars.peek() == Some(&'\n') => {}
            (false, '\n' | '\r') => {
                fields.push(std::mem::take(&mut field));
                records.push((starts, std::mem::take(&mut fields)));
                line += 1;
                starts = line;
            }
            (false, c) => field.push(c),
        }
    }
    if quoted {
        return Err(ListError::OpenQuote(starts));
    }
    if !field.is_empty() || !fields.is_empty() {
        fields.push(field);
        records.push((starts, fields));
    }
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "#,Agent,Agent ID,Current sign-in email,Needs a new @example.org address,New address (IT fills in),Size (GiB)";

    fn rows(body: &str) -> Vec<Row> {
        parse(&format!("{HEADER}\n{body}")).unwrap()
    }

    /// Goal: IT's list reads as they keep it: whom each row is for (the
    /// new address, or the current one unless it needs a new one), as the
    /// registry keeps an email, quoted fields, a spreadsheet's BOM and
    /// CRLF, blank lines skipped. Replay: read again, the same.
    #[test]
    fn the_list_reads_as_it_reaches_its_it() {
        let text = format!(
            "\u{feff}{HEADER}\r\n1,Wren,wren-1,ann@old.example,no,,1.5\r\n2,\"Kite, the second\",kite-2,bob@gmail.example,yes,Bob@Example.org ,0.1\r\n\r\n3,Finch,finch-3,cy@gmail.example,yes,,2\r\n4,\"Says \"\"hi\"\"\nthen\",owl-4,dee@example.org,No,dee.new@example.org,3\r\n"
        );
        for _ in 0..2 {
            let r = parse(&text).unwrap();
            assert_eq!(r.len(), 4, "the blank line skipped");
            assert_eq!((r[0].number.as_str(), r[0].old.as_str(), r[0].name.as_str()), ("1", "wren-1", "Wren"));
            assert_eq!(r[0].email.as_deref(), Some("ann@old.example"), "no new one needed: the current one");
            assert_eq!((r[1].name.as_str(), r[1].email.as_deref()), ("Kite, the second", Some("bob@example.org")), "the new one, as the box keeps it");
            assert_eq!(r[2].email, None, "needs a new one, none yet: it waits");
            assert_eq!((r[3].name.as_str(), r[3].email.as_deref()), ("Says \"hi\"\nthen", Some("dee.new@example.org")), "a new address wins");
            assert!(r.iter().all(|row| row.refused.is_none() && row.bring_over == BringOver::Unmarked), "{r:?}");
        }
        assert_eq!(email("Ümit@Example.ORG").as_deref(), Some("Ümit@example.org"), "ASCII lower case, as the registry keeps it");
        let key = |e: &str| fragment_core::migrations::email_key(e);
        assert_eq!(key(&email(" Bob@Example.org ").unwrap()), key("bob@example.org"), "the box's key for it");
    }

    /// Goal: a `Bring over` column is IT's go per row: blank or no, not yet;
    /// yes; a date, from that day on. Invalid: another word refuses the row,
    /// saying why.
    #[test]
    fn bring_over_is_its_go() {
        let text = "Agent,Agent ID,New address,Bring over\nA,a1,a@x.org,\nB,b1,b@x.org,yes\nC,c1,c@x.org,2026-12-24\nD,d1,d@x.org,No\nE,e1,e@x.org,soon\nF,f1,f@x.org,2026-13-01";
        let r = parse(text).unwrap();
        let today = "2026-12-23";
        let now: Vec<bool> = r.iter().map(|row| row.refused.is_none() && row.bring_over.now(today)).collect();
        assert_eq!(now, [false, true, false, false, false, false]);
        assert!(r[2].bring_over.now("2026-12-24") && r[2].bring_over.now("2027-01-01"), "from that day on");
        assert_eq!(r[4].refused.as_deref(), Some("its Bring over is blank, yes, or a date (2026-12-31)"));
        assert!(r[5].refused.is_some(), "no 13th month");
        assert_eq!(r[0].number, "line 2", "no # column: its line");
    }

    /// Goal: a row that can't be used says why and is never offered: an id
    /// that is no id, a name too long, an address that is no email. A list
    /// that can't say whom its rows are for, or names a column twice, or
    /// whose quote never closes, is refused whole.
    #[test]
    fn what_cannot_be_used_says_why() {
        let r = rows("1,Wren,not an id,ann@x.org,no,,1\n2,Kite,kite-2,ann,no,,1\n3,,owl-3,ann@x.org,no,,1");
        assert_eq!(r[0].refused.as_deref(), Some("its Agent ID is not one: 1 to 64 letters, digits, - and _"));
        assert_eq!((r[1].refused.as_deref(), r[1].email.as_deref()), (Some("its address is not an email"), None));
        assert!(r[2].refused.as_deref().is_some_and(|w| w.starts_with("its Agent is its name")));
        assert_eq!(parse("Agent,Agent ID\nA,a1").unwrap_err(), ListError::NoAddress);
        assert_eq!(parse("Agent,Current sign-in email\nA,a@x.org").unwrap_err(), ListError::NoColumn("Agent ID"));
        assert_eq!(parse("Agent,Agent ID,New address,new  ADDRESS\n").unwrap_err(), ListError::ColumnTwice("new  ADDRESS".into()));
        assert_eq!(parse("Agent,Agent ID,New address\n\"A,a1,a@x.org\n").unwrap_err(), ListError::OpenQuote(2));
        assert_eq!(parse("").unwrap_err(), ListError::NoHeader);
    }

    /// Goal: a field is never read from another column. Invalid: a row
    /// wider or narrower than the header (a blank field left out shifts
    /// the next column's email into the address), or two columns an
    /// address could be read from, refuse the list whole. Valid: a column
    /// merely named like one (`New address contact`) is read by no one.
    #[test]
    fn a_list_out_of_line_is_refused_whole() {
        let header = "Agent ID,Agent,Current sign-in email,New address,Manager";
        assert_eq!(parse(&format!("{header}\na1,A,ann@x.org,,boss@x.org\na2,B,bob@x.org,boss@x.org")).unwrap_err(), ListError::Width { line: 3, got: 4, want: 5 });
        assert!(matches!(parse(&format!("{header}\na1,A,ann@x.org,,boss@x.org,extra")).unwrap_err(), ListError::Width { got: 6, .. }));
        let r = parse("Agent ID,Agent,New address contact,New address (IT fills in)\na1,A,boss@x.org,ann@x.org").unwrap();
        assert_eq!(r[0].email.as_deref(), Some("ann@x.org"), "the contact is read by no one");
        assert_eq!(parse("Agent ID,Agent,New address,New address (IT fills in)\n").unwrap_err(), ListError::Ambiguous("New address"));
        assert_eq!(
            parse("Agent ID,Agent,Current sign-in email,Needs a new @x.org address,Needs a new @y.org address\n").unwrap_err(),
            ListError::Ambiguous("Needs a new … address")
        );
    }

    #[test]
    fn today_is_the_utc_day() {
        assert_eq!(today(0), "1970-01-01");
        assert_eq!(today(1_798_070_400_000 - 1), "2026-12-23");
        assert_eq!(today(1_798_070_400_000), "2026-12-24");
        assert_eq!(today(951_782_400_000), "2000-02-29");
    }
}
