//! Requests for access to a fragment (FIN-502; docs/api.md, "Asking for
//! access"): the registry's statements and limits, which
//! cell/src/registry/asks.rs runs as they are here, so each is tested on
//! the registry's own schema with a clock the test moves (FIN-512).
//!
//! - **One request a fragment and person**, kept against the life it was
//!   asked of (its npub: a name made again is another life, whose owner a
//!   request of the old one never reaches) and the owner that life named.
//!   It runs out after `ACCESS_ASK_TTL_S`. A life's end takes its own
//!   requests (`ENDED`), never a newer life's; and a request from a life
//!   ends any left of the name's earlier lives (`EARLIER`), so one whose
//!   end the registry never heard of goes once the name is made again.
//! - **Bounded**: a fragment holds at most `ACCESS_ASKS_PER_FRAGMENT_MAX`,
//!   and a person asks at most `ACCESS_ASKS_DAILY_MAX` a day (`may_keep`).
//!   An owner is mailed about at most `ACCESS_ASK_MAILS_DAILY_MAX` a day;
//!   the rest are their notices alone. A place in that day is taken in one
//!   statement (`TAKE_MAIL`), so two requests at once never both take the
//!   last one.
//! - **Dismissed**, a request stays `ACCESS_ASK_QUIET_S`, out of its
//!   owner's notices, so the same person asking again tells them nothing;
//!   then it goes, and asking again is a new request.
//! - **A wipe** takes a person's requests, those to them, and their counts.
//! - **A move** to another owner (FIN-222) takes its life's requests with
//!   it (`MOVED`), a dismissed one's quiet kept; one from whoever speaks
//!   for the new owner is met (`MET_AS_OWNER`).

use fragment_proto::limits;

/// A day, the unit of the daily counts.
pub const DAY_MS: i64 = 24 * 3600 * 1000;

/// The day `now` (ms since the epoch) is in.
pub fn day(now: i64) -> i64 {
    now.div_euclid(DAY_MS)
}

/// When a request asked at `now` runs out.
pub fn expires(now: i64) -> i64 {
    now + limits::ACCESS_ASK_TTL_S * 1000
}

/// Until when a request dismissed at `now` keeps asking again quiet.
pub fn quiet_until(now: i64) -> i64 {
    now + limits::ACCESS_ASK_QUIET_S * 1000
}

/// What ran out by now (`?1`): requests past their time, a dismissed
/// one's quiet included.
pub const SWEEP_ASKS: &str = "DELETE FROM access_asks WHERE expires_at <= ?1";

/// The daily counts before yesterday (`?1`, yesterday's `day`): today's
/// and yesterday's are kept.
pub const SWEEP_DAYS: &str = "DELETE FROM access_ask_days WHERE day < ?1";

/// The life a person's request to a fragment was asked of, if one is
/// kept: (fragment, requester) → `life`.
pub const KEPT: &str = "SELECT life FROM access_asks WHERE fragment = ?1 AND requester = ?2";

/// A request from a life (`?2`, its npub) ends every request to the
/// name's earlier lives, whose ends the registry may not have heard of:
/// (fragment, life) → each one's `owner`.
pub const EARLIER: &str = "DELETE FROM access_asks WHERE fragment = ?1 AND life <> ?2 RETURNING owner";

/// How many requests a fragment's name holds: (fragment) → `n`.
pub const WAITING: &str = "SELECT COUNT(*) AS n FROM access_asks WHERE fragment = ?1";

/// How many requests a person made on a day: (who, day) → `n`.
pub const ASKED_ON: &str = "SELECT COALESCE(SUM(n), 0) AS n FROM access_ask_days WHERE who = ?1 AND kind = 'asked' AND day = ?2";

/// A request kept: (fragment, requester, life, owner, title, asked at,
/// runs out at).
pub const KEEP: &str = "INSERT INTO access_asks (fragment, requester, life, owner, title, asked_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";

/// One more of a person's requests counted on a day: (who, day).
pub const COUNT_ASKED: &str = "INSERT INTO access_ask_days (who, kind, day, n) VALUES (?1, 'asked', ?2, 1) ON CONFLICT (who, kind, day) DO UPDATE SET n = n + 1";

/// A place in an owner's day of mails about requests, taken while one is
/// left: (owner, day, the day's most) → one row, the count, when taken;
/// none when the day is full. The check and the count are one statement,
/// so the last place is taken once, whatever runs beside it.
pub const TAKE_MAIL: &str = "INSERT INTO access_ask_days (who, kind, day, n) VALUES (?1, 'mailed', ?2, 1) ON CONFLICT (who, kind, day) DO UPDATE SET n = n + 1 WHERE n < ?3 RETURNING n";

/// Whether a request from a requester waits on its owner, undismissed:
/// (fragment, requester, owner) → `n`.
pub const WAITS: &str = "SELECT COUNT(*) AS n FROM access_asks WHERE fragment = ?1 AND requester = ?2 AND owner = ?3 AND dismissed_at IS NULL";

/// Its owner's Dismiss: out of their notices, kept until its quiet ends:
/// (now, quiet until, fragment, requester, owner).
pub const DISMISS: &str = "UPDATE access_asks SET dismissed_at = ?1, expires_at = ?2 WHERE fragment = ?3 AND requester = ?4 AND owner = ?5";

/// The requests waiting on an owner as their notices tell them, newest
/// first, each with the email its requester last signed in with (none:
/// no one signs in as them now): (owner, now, most) → `fragment`,
/// `requester`, `title`, `email`.
pub const NOTICED: &str = "SELECT a.fragment, a.requester, a.title, \
     (SELECT s.email FROM subjects s WHERE s.identity = a.requester ORDER BY s.signed_in_at DESC LIMIT 1) AS email \
     FROM access_asks a WHERE a.owner = ?1 AND a.dismissed_at IS NULL AND a.expires_at > ?2 \
     ORDER BY a.asked_at DESC LIMIT ?3";

/// An invite to an email answers the request of whoever signs in as it,
/// dismissed or not: (fragment, email) → each one's `owner`.
pub const MET_BY: &str = "DELETE FROM access_asks WHERE fragment = ?1 AND requester IN (SELECT identity FROM subjects WHERE email = ?2) RETURNING owner";

/// A fragment's life ended: its requests go, and a newer life's stay:
/// (fragment, the ended life) → each one's `owner`.
pub const ENDED: &str = "DELETE FROM access_asks WHERE fragment = ?1 AND life = ?2 RETURNING owner";

/// Its life moved to another owner: its requests wait on the new one, a
/// newer life's untouched: (fragment, the life, the new owner).
pub const MOVED: &str = "UPDATE access_asks SET owner = ?3 WHERE fragment = ?1 AND life = ?2";

/// A requester who speaks for its new owner now asks no more, of the life
/// that moved: (fragment, the life, requester).
pub const MET_AS_OWNER: &str = "DELETE FROM access_asks WHERE fragment = ?1 AND life = ?2 AND requester = ?3";

/// A person's wipe: their requests, those to fragments of theirs, and
/// their counts: (identity).
pub const WIPE: [&str; 2] = ["DELETE FROM access_asks WHERE requester = ?1 OR owner = ?1", "DELETE FROM access_ask_days WHERE who = ?1"];

/// Which limit a new request would pass (each answered 429).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Full {
    /// Its fragment holds `ACCESS_ASKS_PER_FRAGMENT_MAX` already.
    Fragment,
    /// Its person asked `ACCESS_ASKS_DAILY_MAX` times today.
    Person,
}

/// Whether a new request may be kept, with `waiting` held by its fragment
/// and `asked` made by its person today.
pub fn may_keep(waiting: u64, asked: u64) -> Result<(), Full> {
    if waiting >= limits::ACCESS_ASKS_PER_FRAGMENT_MAX as u64 {
        return Err(Full::Fragment);
    }
    if asked >= u64::from(limits::ACCESS_ASKS_DAILY_MAX) {
        return Err(Full::Person);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::{params, Connection, OptionalExtension};

    const NAME: &str = "garden--k3x9";
    const LIFE: &str = "npub1life";
    const OWNER: &str = "npub1owner";
    const T0: i64 = 1_800_000_000_000;

    fn registry() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        for step in crate::migrate::REGISTRY.steps {
            db.execute_batch(step.sql).unwrap();
        }
        db
    }

    fn n(db: &Connection, sql: &str, binds: impl rusqlite::Params) -> u64 {
        db.query_row(sql, binds, |r| r.get::<_, i64>(0)).unwrap() as u64
    }

    /// The registry's sweep, as `ask_access` and `dismiss` run it first.
    fn sweep(db: &Connection, now: i64) {
        db.execute(SWEEP_ASKS, params![now]).unwrap();
        db.execute(SWEEP_DAYS, params![day(now) - 1]).unwrap();
    }

    fn keep(db: &Connection, fragment: &str, requester: &str, owner: &str, now: i64) {
        db.execute(KEEP, params![fragment, requester, LIFE, owner, "Garden", now, expires(now)]).unwrap();
    }

    fn signs_in(db: &Connection, identity: &str, email: &str) {
        db.execute("INSERT INTO subjects (issuer, subject, identity, linked_at, email, signed_in_at) VALUES ('e2e', ?1, ?1, 0, ?2, 0)", params![identity, email]).unwrap();
    }

    fn noticed(db: &Connection, owner: &str, now: i64) -> Vec<(String, String)> {
        let mut q = db.prepare(NOTICED).unwrap();
        q.query_map(params![owner, now, limits::ACCESS_ASKS_NOTICED_MAX as i64], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).unwrap().map(Result::unwrap).collect()
    }

    fn take_mail(db: &Connection, owner: &str, now: i64) -> Option<i64> {
        db.query_row(TAKE_MAIL, params![owner, day(now), i64::from(limits::ACCESS_ASK_MAILS_DAILY_MAX)], |r| r.get(0)).optional().unwrap()
    }

    /// Goal: a fragment holds 50 requests at most and a person makes 20 a
    /// day, each limit refusing the next and no sooner, and a person's
    /// count is a day's (FIN-512). Method: the counts the cell reads, at
    /// each side of each bound.
    #[test]
    fn a_fragment_holds_fifty_requests_and_a_person_asks_twenty_a_day() {
        let db = registry();
        let per_fragment = limits::ACCESS_ASKS_PER_FRAGMENT_MAX as u64;
        for i in 0..per_fragment - 1 {
            keep(&db, NAME, &format!("npub1r{i}"), OWNER, T0);
        }
        assert_eq!(may_keep(n(&db, WAITING, params![NAME]), 0), Ok(()), "the 50th is kept");
        keep(&db, NAME, "npub1r49", OWNER, T0);
        assert_eq!(may_keep(n(&db, WAITING, params![NAME]), 0), Err(Full::Fragment), "the 51st is refused");
        assert_eq!(n(&db, WAITING, params!["other--k3x9"]), 0, "another fragment's are its own");

        let daily = u64::from(limits::ACCESS_ASKS_DAILY_MAX);
        for _ in 0..daily - 1 {
            db.execute(COUNT_ASKED, params!["npub1bea", day(T0)]).unwrap();
        }
        assert_eq!(may_keep(0, n(&db, ASKED_ON, params!["npub1bea", day(T0)])), Ok(()), "the 20th of the day is kept");
        db.execute(COUNT_ASKED, params!["npub1bea", day(T0)]).unwrap();
        assert_eq!(may_keep(0, n(&db, ASKED_ON, params!["npub1bea", day(T0)])), Err(Full::Person), "the 21st is refused");
        let tomorrow = T0 + DAY_MS;
        sweep(&db, tomorrow);
        assert_eq!(may_keep(0, n(&db, ASKED_ON, params!["npub1bea", day(tomorrow)])), Ok(()), "the next day counts from none");
        assert_eq!(n(&db, ASKED_ON, params!["npub1bea", day(T0)]), daily, "yesterday's count is kept");
        sweep(&db, tomorrow + DAY_MS);
        assert_eq!(n(&db, "SELECT COUNT(*) FROM access_ask_days", []), 0, "a count before yesterday goes");
    }

    /// Goal: an owner is mailed about 20 requests a day, the 21st is their
    /// notice alone, and two requests at the 19th mail send one mail, not
    /// two (FIN-512). Method: `TAKE_MAIL` as the cell runs it before each
    /// send, through a day and into the next; then the last place asked
    /// for twice.
    #[test]
    fn an_owner_is_mailed_twenty_a_day_and_the_last_place_goes_once() {
        let db = registry();
        let max = i64::from(limits::ACCESS_ASK_MAILS_DAILY_MAX);
        for i in 1..=max {
            assert_eq!(take_mail(&db, OWNER, T0), Some(i), "mail {i} of the day goes");
        }
        assert_eq!(take_mail(&db, OWNER, T0), None, "the 21st is a notice alone");
        assert_eq!(take_mail(&db, OWNER, T0), None, "and every one after it");
        assert_eq!(take_mail(&db, "npub1other", T0), Some(1), "another owner's day is their own");
        assert_eq!(take_mail(&db, OWNER, T0 + DAY_MS), Some(1), "the next day mails again");

        let db = registry();
        for _ in 0..max - 2 {
            take_mail(&db, OWNER, T0).expect("a place");
        }
        assert_eq!(take_mail(&db, OWNER, T0), Some(max - 1), "the 19th");
        let (a, b) = (take_mail(&db, OWNER, T0), take_mail(&db, OWNER, T0));
        assert_eq!((a, b), (Some(max), None), "two at the last place: one mail");
    }

    /// Goal: a request is gone from its owner's notices once 30 days pass,
    /// and asking after is a new request (FIN-512). Method: kept at T0, its
    /// notice read a moment before its end and at it.
    #[test]
    fn a_request_runs_out_after_thirty_days() {
        let db = registry();
        signs_in(&db, "npub1bea", "bea@example.com");
        keep(&db, NAME, "npub1bea", OWNER, T0);
        let end = expires(T0);
        assert_eq!(end - T0, 30 * DAY_MS);
        sweep(&db, end - 1);
        assert_eq!(noticed(&db, OWNER, end - 1), [(NAME.to_string(), "npub1bea".to_string())]);
        assert_eq!(noticed(&db, OWNER, end), [], "not told at its end, swept or not");
        sweep(&db, end);
        let kept: Option<String> = db.query_row(KEPT, params![NAME, "npub1bea"], |r| r.get(0)).optional().unwrap();
        assert_eq!(kept, None, "gone: asking again is a new request");
    }

    /// Goal: a dismissed request leaves its owner's notices, keeps the same
    /// person asking again quiet for 7 days, and then goes, so asking again
    /// is a new request its owner hears (FIN-512). Method: dismissed at T1,
    /// read at its quiet's edges.
    #[test]
    fn a_dismissed_request_is_quiet_seven_days_then_asks_anew() {
        let db = registry();
        signs_in(&db, "npub1bea", "bea@example.com");
        keep(&db, NAME, "npub1bea", OWNER, T0);
        let t1 = T0 + DAY_MS;
        assert_eq!(n(&db, WAITS, params![NAME, "npub1bea", OWNER]), 1);
        assert_eq!(n(&db, WAITS, params![NAME, "npub1bea", "npub1stranger"]), 0, "only its owner's to dismiss");
        db.execute(DISMISS, params![t1, quiet_until(t1), NAME, "npub1bea", OWNER]).unwrap();
        assert_eq!(n(&db, WAITS, params![NAME, "npub1bea", OWNER]), 0, "dismissed again: none waits (404)");
        assert_eq!(noticed(&db, OWNER, t1), [], "out of their notices");
        let quiet = quiet_until(t1);
        assert_eq!(quiet - t1, 7 * DAY_MS);
        sweep(&db, quiet - 1);
        let kept: Option<String> = db.query_row(KEPT, params![NAME, "npub1bea"], |r| r.get(0)).optional().unwrap();
        assert_eq!(kept.as_deref(), Some(LIFE), "asked again in its quiet: kept, so its owner is told nothing");
        sweep(&db, quiet);
        let kept: Option<String> = db.query_row(KEPT, params![NAME, "npub1bea"], |r| r.get(0)).optional().unwrap();
        assert_eq!(kept, None, "after it: gone, and asking again is heard anew");
    }

    /// Goal: wiping the requester takes their requests and their counts,
    /// and wiping an owner takes the requests to them and theirs; no one
    /// else's goes (FIN-512). Method: the wipe's statements on a registry
    /// holding each kind of row.
    #[test]
    fn a_wipe_takes_a_persons_requests_those_to_them_and_their_counts() {
        let db = registry();
        keep(&db, NAME, "npub1bea", OWNER, T0);
        keep(&db, "barn--k3x9", "npub1bea", "npub1other", T0);
        keep(&db, NAME, "npub1cy", OWNER, T0);
        keep(&db, "barn--k3x9", "npub1cy", "npub1other", T0);
        db.execute(COUNT_ASKED, params!["npub1bea", day(T0)]).unwrap();
        db.execute(COUNT_ASKED, params!["npub1cy", day(T0)]).unwrap();
        take_mail(&db, OWNER, T0).expect("a mail");
        take_mail(&db, "npub1other", T0).expect("a mail");
        let rows = |db: &Connection| -> Vec<String> {
            let mut q = db.prepare("SELECT fragment || ' ' || requester FROM access_asks UNION ALL SELECT who || ' ' || kind FROM access_ask_days ORDER BY 1").unwrap();
            q.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
        };
        for sql in WIPE {
            db.execute(sql, params!["npub1bea"]).unwrap();
        }
        assert_eq!(rows(&db), ["barn--k3x9 npub1cy", "garden--k3x9 npub1cy", "npub1cy asked", "npub1other mailed", "npub1owner mailed"], "the requester's requests and count go");
        for sql in WIPE {
            db.execute(sql, params![OWNER]).unwrap();
        }
        assert_eq!(rows(&db), ["barn--k3x9 npub1cy", "npub1cy asked", "npub1other mailed"], "the owner's requests to them and their count go");
    }

    /// Goal: an invite to a requester's email answers their request alone,
    /// and a fragment's end takes all of its; each names the owner to tell.
    #[test]
    fn an_invite_answers_its_persons_request_and_an_end_all_of_them() {
        let db = registry();
        signs_in(&db, "npub1bea", "bea@example.com");
        signs_in(&db, "npub1cy", "cy@example.com");
        keep(&db, NAME, "npub1bea", OWNER, T0);
        keep(&db, NAME, "npub1cy", OWNER, T0);
        let mut met = db.prepare(MET_BY).unwrap();
        let owners: Vec<String> = met.query_map(params![NAME, "bea@example.com"], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(owners, [OWNER]);
        assert_eq!(noticed(&db, OWNER, T0), [(NAME.to_string(), "npub1cy".to_string())]);
        let mut ended = db.prepare(ENDED).unwrap();
        let owners: Vec<String> = ended.query_map(params![NAME, LIFE], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(owners, [OWNER]);
        assert_eq!(n(&db, WAITING, params![NAME]), 0);
    }

    /// Goal: a life's end takes its own requests and never those of the
    /// life made since under its name, however late it reaches the
    /// registry; and a request from the new life ends the earlier life's
    /// left behind (its end never heard), so neither owner is told of the
    /// other's (Codex on #1287). Method: requests of two lives of one name,
    /// each statement in either order.
    #[test]
    fn a_lifes_end_takes_its_own_requests_and_a_new_life_the_rest() {
        let db = registry();
        let (old, new) = ("npub1old", "npub1new");
        let keep_of = |requester: &str, life: &str, owner: &str| {
            db.execute(KEEP, params![NAME, requester, life, owner, "Garden", T0, expires(T0)]).unwrap();
        };
        keep_of("npub1bea", old, OWNER);
        keep_of("npub1cy", new, "npub1newowner");
        let gone: Vec<String> = db.prepare(ENDED).unwrap().query_map(params![NAME, old], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(gone, [OWNER], "the ended life's request goes, told its owner");
        assert_eq!(n(&db, WAITING, params![NAME]), 1, "the new life's stays, its end late or not");

        keep_of("npub1bea", old, OWNER);
        let gone: Vec<String> = db.prepare(EARLIER).unwrap().query_map(params![NAME, new], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(gone, [OWNER], "a request from the new life ends the earlier life's, told its owner");
        let kept: Vec<String> = db.prepare("SELECT requester FROM access_asks").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(kept, ["npub1cy"]);
    }

    /// Goal: a life moved to another owner takes its requests with it, a
    /// dismissed one still quiet, and leaves a newer life's; a requester
    /// who speaks for the new owner asks no more (FIN-222). Method: the
    /// statements the registry runs at a move, on requests of two lives.
    #[test]
    fn a_move_takes_its_lifes_requests_to_the_new_owner() {
        let db = registry();
        let org = "org:o1";
        signs_in(&db, "npub1bea", "bea@example.com");
        signs_in(&db, "npub1cy", "cy@example.com");
        signs_in(&db, "npub1dee", "dee@example.com");
        keep(&db, NAME, "npub1bea", OWNER, T0);
        keep(&db, NAME, "npub1cy", OWNER, T0);
        keep(&db, NAME, "npub1dee", OWNER, T0);
        db.execute(DISMISS, params![T0, quiet_until(T0), NAME, "npub1dee", OWNER]).unwrap();
        db.execute(KEEP, params!["barn--k3x9", "npub1bea", "npub1barn", OWNER, "Barn", T0, expires(T0)]).unwrap();
        db.execute(MOVED, params![NAME, LIFE, org]).unwrap();
        let mut theirs = noticed(&db, org, T0);
        theirs.sort();
        assert_eq!(theirs, [(NAME.to_string(), "npub1bea".to_string()), (NAME.to_string(), "npub1cy".to_string())], "the moved life's requests wait on the new owner");
        assert_eq!(noticed(&db, OWNER, T0), [("barn--k3x9".to_string(), "npub1bea".to_string())], "the old owner keeps only what is still theirs");
        assert_eq!(n(&db, WAITS, params![NAME, "npub1dee", org]), 0, "a dismissed one stays quiet");
        assert_eq!(n(&db, "SELECT COUNT(*) FROM access_asks WHERE fragment = ?1 AND requester = 'npub1dee' AND owner = ?2", params![NAME, org]), 1);
        db.execute(MET_AS_OWNER, params![NAME, "npub1other-life", "npub1cy"]).unwrap();
        assert_eq!(noticed(&db, org, T0).len(), 2, "another life's move meets none of this one's");
        db.execute(MET_AS_OWNER, params![NAME, LIFE, "npub1cy"]).unwrap();
        assert_eq!(noticed(&db, org, T0), [(NAME.to_string(), "npub1bea".to_string())], "one who speaks for the new owner asks no more");
    }
}
