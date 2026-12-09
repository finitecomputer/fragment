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
//! - **A delete forgets its own life's rows** (`FORGETS_LIFE`), by the
//!   life's npub, never a newer life's; **a create forgets every row of
//!   its name** (`FORGETS`), so a name made again begins with none, even
//!   those a delete could not forget (its registry did not answer), which
//!   a cookie of the old life would otherwise still name.
//!
//! Each forget is one `DELETE` on an index of its own (registry step 16),
//! bounded by the people the life knew: a person's site sessions on a name
//! are at most `SITE_SESSIONS_PER_FRAGMENT_MAX` of each kind a platform
//! session, their redemptions `REDEMPTIONS_PER_SESSION_MAX` a platform
//! session, and their yeses one a name.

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
/// acts for the life `asking`, the fragment's own: only its own life's. A
/// row naming none (a platform session's) acts for no fragment's.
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

    fn registry() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        for step in crate::migrate::REGISTRY.steps {
            db.execute_batch(step.sql).unwrap();
        }
        db
    }

    fn count(db: &Connection, sql: &str) -> i64 {
        db.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn run(db: &Connection, statements: &[&str], binds: &[&dyn rusqlite::ToSql]) -> Vec<usize> {
        statements.iter().map(|sql| db.prepare(sql).unwrap().query_map(binds, |_| Ok(())).unwrap().count()).collect()
    }

    /// A person's site session, frame session, unspent redemption and yes
    /// on `name`, for the life `life`.
    fn signed_in(db: &Connection, name: &str, life: &str, tag: &str) {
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

    /// Goal: a create keeps nothing of its name's earlier lives: their site
    /// and frame sessions, unspent redemptions and yeses go, and never
    /// another name's, nor the platform session. Replay: forgetting it again
    /// finds nothing. Each statement reads an index, never a whole table.
    #[test]
    fn a_create_keeps_no_session_redemption_or_yes_of_the_names_earlier_lives() {
        let db = registry();
        db.execute("INSERT INTO sessions (hash, identity, created_at, expires_at) VALUES ('platform', 'npub1ann', 1, 100)", []).unwrap();
        signed_in(&db, NAME, OLD, "a");
        signed_in(&db, OTHER, "npub1other", "a");
        db.execute("INSERT INTO consents (identity, fragment, at, life) VALUES ('npub1bob', ?, 4, ?)", params![NAME, OLD]).unwrap();
        assert_eq!(run(&db, &FORGETS, &[&NAME]), [1, 2, 2], "its redemption, its site and frame sessions, and both people's yeses");
        let of = |table: &str, name: &str| count(&db, &format!("SELECT COUNT(*) FROM {table} WHERE fragment = '{name}'"));
        for table in ["sessions", "redemptions", "consents"] {
            assert_eq!(of(table, NAME), 0, "{table} keeps nothing of the name's earlier life");
        }
        assert_eq!((of("sessions", OTHER), of("redemptions", OTHER), of("consents", OTHER)), (2, 1, 1), "another name's rows are its own");
        assert_eq!(count(&db, "SELECT COUNT(*) FROM sessions WHERE fragment IS NULL"), 1, "the platform session stays");
        assert_eq!(run(&db, &FORGETS, &[&NAME]), [0, 0, 0], "a second forget finds nothing");
        assert_reads_indexes(&db, FORGETS.iter().chain(FORGETS_LIFE.iter()).copied());
    }

    /// Goal: a delete forgets its own life's rows, and never a newer
    /// life's, nor another name's. Method: the name's old life signs a
    /// person in, the name is made again and signs them in again, beside
    /// another name's rows and the platform session. Invalid: the old
    /// life's late delete takes the new life's rows. Valid: the new life's
    /// own delete takes them, and only them. Replay: forgetting again finds
    /// nothing. Each statement reads an index, never a whole table.
    #[test]
    fn a_delete_forgets_only_its_own_lifes_rows() {
        let db = registry();
        db.execute("INSERT INTO sessions (hash, identity, created_at, expires_at) VALUES ('platform', 'npub1ann', 1, 100)", []).unwrap();
        signed_in(&db, NAME, OLD, "old");
        assert_eq!(run(&db, &FORGETS_LIFE, &[&NAME, &OLD]), [1, 2, 1], "the old life's delete takes its rows");
        signed_in(&db, NAME, NEW, "new");
        signed_in(&db, OTHER, OLD, "other");
        assert_eq!(run(&db, &FORGETS_LIFE, &[&NAME, &OLD]), [0, 0, 0], "a late delete of the old life finds none of the new life's rows");
        for table in ["sessions", "redemptions", "consents"] {
            assert!(lives(&db, table, NAME).iter().all(|l| l.as_deref() == Some(NEW)), "{table} keeps the new life's");
        }
        assert_eq!(run(&db, &FORGETS_LIFE, &[&NAME, &NEW]), [1, 2, 1], "the new life's own delete takes them");
        assert_eq!(run(&db, &FORGETS_LIFE, &[&NAME, &NEW]), [0, 0, 0], "and finds nothing again");
        let of = |table: &str, name: &str| count(&db, &format!("SELECT COUNT(*) FROM {table} WHERE fragment = '{name}'"));
        assert_eq!((of("sessions", OTHER), of("redemptions", OTHER), of("consents", OTHER)), (2, 1, 1), "another name's rows are its own");
        assert_eq!(count(&db, "SELECT COUNT(*) FROM sessions WHERE fragment IS NULL"), 1, "the platform session stays");
        assert_reads_indexes(&db, FORGETS_LIFE.iter().copied());
    }

    /// Goal: a row acts for the life it names alone. Valid: its own life.
    /// Invalid: another life of the name, and a row naming none (the
    /// platform's own session, or one a step forgot).
    #[test]
    fn a_row_acts_for_its_own_life_alone() {
        assert!(its_life(Some(NEW), NEW));
        assert!(!its_life(Some(OLD), NEW), "another life of the name is nobody's");
        assert!(!its_life(None, NEW), "a row naming no life acts for none");
    }

    /// Each of `statements` reads an index, never a whole table.
    fn assert_reads_indexes<'a>(db: &Connection, statements: impl Iterator<Item = &'a str>) {
        for sql in statements {
            let binds = sql.matches('?').count().min(2);
            let args: Vec<&dyn rusqlite::ToSql> = [&NAME as &dyn rusqlite::ToSql, &OLD][..binds].to_vec();
            let plan: Vec<String> = db.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap().query_map(args.as_slice(), |r| r.get::<_, String>(3)).unwrap().map(Result::unwrap).collect();
            assert!(plan.iter().any(|p| p.contains("USING INDEX") || p.contains("USING COVERING INDEX")), "{sql} reads an index: {plan:?}");
            assert!(!plan.iter().any(|p| p.starts_with("SCAN") && p != "SCAN CONSTANT ROW"), "{sql} reads no whole table: {plan:?}");
        }
    }
}
