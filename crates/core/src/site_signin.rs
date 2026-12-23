//! A fragment's sign-in rows belong to its life, named by the life's npub
//! (its key: fragment.rs `life_key`), as a Vault grant and a request for
//! access are (docs/MODEL.md: a life's one identity). The registry keeps
//! a fragment's site sessions (top-level and frame), the redemptions
//! minted for them, and each person's remembered yes to it (`consents`)
//! by its name and that life (`life`, registry step 20), and a name is
//! free the moment its fragment is deleted. A row acts only for the life
//! it names, so a name's new life begins with none of the old one's, and
//! a person signed in to, or saying yes to, one life of a name is asked
//! again by the next:
//!
//! - **Who names the life**: the fragment, always. A member's mint names
//!   the life the fragment answered as it said it knows them; a yes names
//!   the life its page asked about; an invite's names the life its claim
//!   was made in. A redemption carries its mint's life to the session it
//!   makes.
//! - **Who checks it**: whoever acts on a row, against the life asking
//!   (`its_life`): the fragment, for a site session the registry resolved
//!   (its own ask, or the router's for a frame), and the router, for a
//!   remembered yes, against the life the fragment answered beside the
//!   mint. A row of another life is nobody's there.
//! - **A create forgets every row of its name** (`FORGETS`), and a delete
//!   its own life's (`FORGETS_LIFE`), by the life's npub, never a newer
//!   life's. A life can end with its rows left: a wipe ends it asking
//!   nothing (ended.rs `wipe_owned`), and a delete whose forget the
//!   registry did not hear leaves them. Such a row acts for no life, but
//!   whoever reads a row without its fragment's life (the router's
//!   `signed_in_here`, a sign-out's forget of yeses) would take it for the
//!   name's, so a name's new life begins with none at all.
//!
//! Each forget is one `DELETE` on an index of its own (registry step 16),
//! bounded by the people the name's lives knew: a person's site sessions
//! on a name are at most `SITE_SESSIONS_PER_FRAGMENT_MAX` of each kind a
//! platform session, their redemptions `REDEMPTIONS_PER_SESSION_MAX` a
//! platform session, and their yeses one a name.

/// A create's: nothing of the name's earlier lives is kept. Each statement
/// binds the fragment's name and answers one row per row it forgot: the
/// unspent redemptions for it, its site and frame sessions, and the yeses
/// given to it, in that order (a redemption names a platform session,
/// never a site one, so the order is the reader's only).
pub const FORGETS: [&str; 3] = [
    "DELETE FROM redemptions WHERE fragment = ?1 RETURNING fragment",
    "DELETE FROM sessions WHERE fragment = ?1 RETURNING fragment",
    "DELETE FROM consents WHERE fragment = ?1 RETURNING fragment",
];

/// A delete's: the rows of the life it ended (binds the name, then the
/// life's npub), in `FORGETS`' order, each answering a row per row it
/// forgot.
pub const FORGETS_LIFE: [&str; 3] = [
    "DELETE FROM redemptions WHERE fragment = ?1 AND life = ?2 RETURNING fragment",
    "DELETE FROM sessions WHERE fragment = ?1 AND life = ?2 RETURNING fragment",
    "DELETE FROM consents WHERE fragment = ?1 AND life = ?2 RETURNING fragment",
];

/// Whether a row naming the life `row` (a session, a redemption, a yes)
/// acts for the life `asking`, the fragment's own: only its own life's.
/// A row naming none acts for none.
pub fn its_life(row: Option<&str>, asking: &str) -> bool {
    row == Some(asking)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::{params, Connection};

    const NAME: &str = "notes--k3x9";
    const OTHER: &str = "notes--m4p2";
    const OLD: &str = "npub1old";
    const NEW: &str = "npub1new";

    /// A registry at the first `steps` of its class's steps.
    fn registry_at(steps: usize) -> Connection {
        let db = Connection::open_in_memory().unwrap();
        for step in &crate::migrate::REGISTRY.steps[..steps] {
            db.execute_batch(step.sql).unwrap();
        }
        db
    }

    fn registry() -> Connection {
        registry_at(crate::migrate::REGISTRY.steps.len())
    }

    /// The registry's step that forgot the rows naming no life.
    fn unbound_gone() -> usize {
        crate::migrate::REGISTRY.steps.iter().position(|s| s.name == "site_signins_unbound_gone").expect("the step") + 1
    }

    fn count(db: &Connection, sql: &str) -> i64 {
        db.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn run(db: &Connection, statements: &[&str], binds: &[&dyn rusqlite::ToSql]) -> Vec<usize> {
        statements.iter().map(|sql| db.prepare(sql).unwrap().query_map(binds, |_| Ok(())).unwrap().count()).collect()
    }

    /// A person's site session, frame session, unspent redemption and yes
    /// on `name`, for the life `life` (none: as a row made before lives were
    /// kept).
    fn signed_in(db: &Connection, name: &str, life: Option<&str>, tag: &str) {
        for (kind, embedder) in [("site", None), ("frame", Some("https://platform.example"))] {
            db.execute(
                "INSERT INTO sessions (hash, identity, fragment, parent, embedder, created_at, expires_at, life) VALUES (?, 'npub1ann', ?, 'platform', ?, 2, 100, ?)",
                params![format!("{kind}-{name}-{tag}"), name, embedder, life],
            )
            .unwrap();
        }
        db.execute("INSERT INTO redemptions (hash, session, fragment, return_to, expires_at, life) VALUES (?, 'platform', ?, '/', 100, ?)", params![format!("redeem-{name}-{tag}"), name, life]).unwrap();
        db.execute("INSERT OR REPLACE INTO consents (identity, fragment, at, life) VALUES ('npub1ann', ?, 3, ?)", params![name, life]).unwrap();
    }

    fn lives(db: &Connection, table: &str, name: &str) -> Vec<Option<String>> {
        db.prepare(&format!("SELECT life FROM {table} WHERE fragment = ?1 ORDER BY life")).unwrap().query_map(params![name], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    }

    /// Goal: a create keeps nothing of a name's earlier lives, its rows
    /// a wipe or an unheard delete left included. Method: a registry at
    /// every step holds one person's platform session, and for two names a
    /// site session, a frame session, an unspent redemption and a yes each
    /// (one more yes from another person on the first). Valid: forgetting
    /// the first name takes each of its rows, and nothing of the other
    /// name's, nor the platform session. Replay: forgetting it again finds
    /// nothing. Each statement reads an index, never a whole table.
    #[test]
    fn a_create_keeps_no_session_redemption_or_yes_of_the_names_earlier_lives() {
        let db = registry();
        db.execute("INSERT INTO sessions (hash, identity, created_at, expires_at) VALUES ('platform', 'npub1ann', 1, 100)", []).unwrap();
        signed_in(&db, NAME, Some(OLD), "a");
        signed_in(&db, OTHER, Some("npub1other"), "a");
        db.execute("INSERT INTO consents (identity, fragment, at, life) VALUES ('npub1bob', ?, 4, ?)", params![NAME, OLD]).unwrap();
        assert_eq!(run(&db, &FORGETS, &[&NAME]), [1, 2, 2], "its redemption, its site and frame sessions, and both people's yeses");
        let of = |table: &str, name: &str| count(&db, &format!("SELECT COUNT(*) FROM {table} WHERE fragment = '{name}'"));
        for table in ["sessions", "redemptions", "consents"] {
            assert_eq!(of(table, NAME), 0, "{table} keeps nothing of the name's earlier life");
        }
        assert_eq!((of("sessions", OTHER), of("redemptions", OTHER), of("consents", OTHER)), (2, 1, 1), "another name's rows are its own");
        assert_eq!(count(&db, "SELECT COUNT(*) FROM sessions WHERE fragment IS NULL"), 1, "the platform session stays");
        assert_eq!(run(&db, &FORGETS, &[&NAME]), [0, 0, 0], "a second forget finds nothing");
        for sql in FORGETS.iter().chain(FORGETS_LIFE.iter()) {
            let binds = sql.matches('?').count().min(2);
            let args: Vec<&dyn rusqlite::ToSql> = [&NAME as &dyn rusqlite::ToSql, &OLD][..binds].to_vec();
            let plan: Vec<String> = db.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap().query_map(args.as_slice(), |r| r.get::<_, String>(3)).unwrap().map(Result::unwrap).collect();
            assert!(plan.iter().any(|p| p.contains("USING INDEX") || p.contains("USING COVERING INDEX")), "{sql} reads an index: {plan:?}");
            assert!(!plan.iter().any(|p| p.starts_with("SCAN") && p != "SCAN CONSTANT ROW"), "{sql} reads no whole table: {plan:?}");
        }
    }

    /// Goal: a delete forgets its own life's rows, and never a newer
    /// life's, and a row acts only for the life it names. Method: the
    /// name's old life signs a person in, the name is made again (its
    /// create forgot them) and signs them in again, then the old life's
    /// late delete forgets by its npub. Invalid: the old life's forget
    /// takes the new life's rows; an old life's row, or one naming none,
    /// acts for the new life. Valid: the new life's own delete takes its
    /// rows. Replay: forgetting again finds nothing.
    #[test]
    fn a_late_delete_forgets_only_its_own_lifes_rows() {
        let db = registry();
        signed_in(&db, NAME, Some(OLD), "old");
        run(&db, &FORGETS, &[&NAME]);
        signed_in(&db, NAME, Some(NEW), "new");
        assert!(!its_life(Some(OLD), NEW) && !its_life(None, NEW), "an earlier life's row, or one naming none, is nobody's in the new life");
        assert!(its_life(Some(NEW), NEW), "a row acts for its own life");
        assert_eq!(run(&db, &FORGETS_LIFE, &[&NAME, &OLD]), [0, 0, 0], "the old life's delete finds none of the new life's rows");
        for table in ["sessions", "redemptions", "consents"] {
            assert!(lives(&db, table, NAME).iter().all(|l| l.as_deref() == Some(NEW)), "{table} keeps the new life's");
        }
        assert_eq!(run(&db, &FORGETS_LIFE, &[&NAME, &NEW]), [1, 2, 1], "the new life's own delete takes them");
        assert_eq!(run(&db, &FORGETS_LIFE, &[&NAME, &NEW]), [0, 0, 0], "and finds nothing again");
    }

    /// Goal: the step that ended the binding forgets every row still
    /// naming no life, and nothing else. Method: a registry before the
    /// step holds one person's platform session, a name's rows from before
    /// lives were kept, and another name's rows of a life; the step runs.
    /// Valid: the rows naming none are gone, the bound ones and the
    /// platform session stay, and the indexes of unbound rows and the
    /// lives count are gone. Replay: the step again changes nothing.
    #[test]
    fn the_step_forgets_rows_naming_no_life_and_keeps_the_rest() {
        let step = unbound_gone();
        let db = registry_at(step - 1);
        db.execute("INSERT INTO sessions (hash, identity, created_at, expires_at) VALUES ('platform', 'npub1ann', 1, 100)", []).unwrap();
        signed_in(&db, NAME, None, "before");
        signed_in(&db, OTHER, Some(NEW), "bound");
        let sql = crate::migrate::REGISTRY.steps[step - 1].sql;
        let left = |db: &Connection| -> (i64, i64, i64, i64) {
            let of = |table: &str| count(db, &format!("SELECT COUNT(*) FROM {table} WHERE fragment IS NOT NULL"));
            (of("sessions"), of("redemptions"), of("consents"), count(db, "SELECT COUNT(*) FROM sessions WHERE fragment IS NULL"))
        };
        assert_eq!(left(&db), (4, 2, 2, 1), "before: both names' rows and the platform session");
        db.execute_batch(sql).unwrap();
        assert_eq!(left(&db), (2, 1, 1, 1), "the rows naming no life went; the rest stayed");
        for table in ["sessions", "redemptions", "consents"] {
            assert!(lives(&db, table, NAME).is_empty(), "{table}: none of the unbound name's rows is left");
            assert!(lives(&db, table, OTHER).iter().all(|l| l.as_deref() == Some(NEW)), "{table}: the bound name's rows keep their life");
        }
        let gone = |name: &str| count(&db, &format!("SELECT COUNT(*) FROM sqlite_master WHERE name = '{name}'")) == 0;
        assert!(["sessions_unbound", "redemptions_unbound", "consents_unbound", "site_lives"].into_iter().all(gone), "the unbound rows' indexes and the lives count are gone");
        db.execute_batch(sql).unwrap();
        assert_eq!(left(&db), (2, 1, 1, 1), "a second run changes nothing");
    }
}
