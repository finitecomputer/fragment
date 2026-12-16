//! The operators' admin (docs/billing.md, "The operator's admin";
//! decision 59), as far as the registry holds it: the rows the operators'
//! pages read (`Rows`), each read named here with its SQL and answered as
//! stored, and the log of what operators did, written in the same turn as
//! each act (`log_admin`, `Note`). The admin Worker turns those rows into
//! its pages (admin/reads.rs), so no fragment's isolate carries that code
//! (FIN-983). The router checked who asks.

use serde::Serialize;

use super::calls::Call;
use super::*;

/// People and orgs a page lists; the log's entries a page shows.
pub(crate) const ADMIN_PAGE: u32 = 100;

/// `POST /admin/rows`: rows of the registry's that an operators' page reads,
/// in one turn, as stored. It answers a JSON array holding each read's rows,
/// in the order named, each row an object of its columns. Its asker names
/// reads and the values they bind, never SQL. The registry reads it by its
/// values (`rows_of`): a typed decode would cost every fragment's Wasm a
/// decoder of its own for each type, and `Value`'s is the cell's already.
#[derive(Serialize)]
pub(crate) struct Rows {
    pub reads: Vec<Asked>,
}

impl Call for Rows {
    const PATH: &'static str = "/admin/rows";
    /// Each read's rows. Its asker reads them as rows of its own types
    /// (`crate::ask_registry_as`).
    type Answer = Vec<Vec<Value>>;
}

/// A read, and the values its SQL binds, in order, before a page's size
/// (`Read::page`): text, an integer or null. `Owners` binds none: its
/// values are the computers named. Made by its constructors below, which
/// keep each read's values in its SQL's order.
#[derive(Serialize)]
pub(crate) struct Asked {
    pub read: Read,
    pub binds: Vec<Value>,
}

/// The operators' reads of the registry's rows, each named by `name`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Read {
    /// People by identity after the one named: a page.
    People,
    /// People whose latest email is LIKE the pattern named, by identity
    /// after the one named: a page.
    PeopleLike,
    /// The person named.
    Person,
    /// The newest people, `NEW_PEOPLE_MAX`.
    Newest,
    /// When each of the newest people made their first agent.
    FirstAgents,
    /// People made since each of three times, and ever; people who signed
    /// in since each of two.
    Signups,
    /// Orgs by id after the one named, a page, each with its invoiced mark
    /// (`invoiced`, when set).
    Orgs,
    /// Billing's counts: orgs, seats, queued pushes, Stripe's newest event
    /// and the oldest copy of a subscription.
    Billing,
    /// Pushes tried and failed, the most tries first, at most 50.
    Failing,
    /// The people whose computer each computer named is (at most
    /// `TROUBLE_MAX`), their ids and latest emails.
    Owners,
    /// The log's entries before the number named, newest first: a page.
    Log,
}

impl Serialize for Read {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(self.name())
    }
}

impl Read {
    /// Its name in a call.
    pub(super) fn name(self) -> &'static str {
        match self {
            Read::People => "people",
            Read::PeopleLike => "people-like",
            Read::Person => "person",
            Read::Newest => "newest",
            Read::FirstAgents => "first-agents",
            Read::Signups => "signups",
            Read::Orgs => "orgs",
            Read::Billing => "billing",
            Read::Failing => "failing",
            Read::Owners => "owners",
            Read::Log => "log",
        }
    }
}

impl Asked {
    fn of(read: Read, binds: Vec<Value>) -> Asked {
        Asked { read, binds }
    }

    /// People after `after`, those whose latest email is LIKE `like` when
    /// it is named (`fragment_core::org::like_prefix`).
    pub(crate) fn people(after: &str, like: Option<String>) -> Asked {
        match like {
            Some(like) => Asked::of(Read::PeopleLike, vec![after.into(), like.into()]),
            None => Asked::of(Read::People, vec![after.into()]),
        }
    }

    pub(crate) fn person(person: &str) -> Asked {
        Asked::of(Read::Person, vec![person.into()])
    }

    pub(crate) fn newest() -> Asked {
        Asked::of(Read::Newest, vec![])
    }

    pub(crate) fn first_agents() -> Asked {
        Asked::of(Read::FirstAgents, vec![])
    }

    /// Signups at `now_ms`, the day starting at `day_start` (checked by the
    /// glance: `fragment_core::glance::day_start`).
    pub(crate) fn signups(now_ms: i64, day_start: i64) -> Asked {
        use fragment_core::glance::{DAY_MS, WEEK_MS};
        Asked::of(Read::Signups, vec![(now_ms - 3_600_000).into(), day_start.into(), (now_ms - WEEK_MS).into(), (now_ms - DAY_MS).into(), (now_ms - WEEK_MS).into()])
    }

    pub(crate) fn orgs(after: &str) -> Asked {
        Asked::of(Read::Orgs, vec![after.into()])
    }

    pub(crate) fn billing() -> Asked {
        Asked::of(Read::Billing, vec![])
    }

    pub(crate) fn failing() -> Asked {
        Asked::of(Read::Failing, vec![])
    }

    pub(crate) fn owners(computers: Vec<String>) -> Asked {
        Asked::of(Read::Owners, computers.into_iter().map(Value::String).collect())
    }

    /// The log's entries before `before` (`None`: the newest).
    pub(crate) fn log(before: Option<u64>) -> Asked {
        Asked::of(Read::Log, vec![before.map_or(i64::MAX, |n| n as i64).into()])
    }
}

/// `POST /admin/note`: an act of an operator's done elsewhere (a grant on
/// a ledger, a trial mailed), for the log. A ledger command names its id
/// (`request`): on an org's ledger it is the org's governance log's too,
/// once by it (content.rs `org_noted`).
#[derive(Serialize, Deserialize)]
pub(crate) struct Note {
    pub by: String,
    pub action: String,
    pub target: String,
    pub detail: String,
    #[serde(default)]
    pub request: Option<String>,
}

impl Call for Note {
    const PATH: &'static str = "/admin/note";
    type Answer = ();
}
