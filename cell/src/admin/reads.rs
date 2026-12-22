//! The operators' pages of the registry's rows: people, orgs, billing's
//! health, the log, and the glance's people. The registry reads its rows
//! as stored, each read named with its SQL there (registry/admin.rs,
//! `Rows`), one call per page; this module decodes and shapes them in the
//! admin Worker, so no fragment's isolate carries this code (FIN-983).

use fragment_core::org::Status;
use fragment_proto::org::{AdminHealth, AdminLog, AdminLogEntry, AdminOrg, AdminOrgs, AdminPeople, AdminPerson, AdminSeat, Failing, GlancePerson, GlanceSignedIn, GlanceSignups, Invoiced, OrgRef, SeatKind};
use fragment_proto::ErrorCode;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use worker::Env;

use crate::error::{CellError, CellResult};
use crate::registry::admin::{Asked, Rows, ADMIN_PAGE};

/// The rows of each read named, in one call, read as `A` (a tuple of each
/// read's rows).
async fn rows<A: DeserializeOwned>(env: &Env, reads: Vec<Asked>) -> CellResult<A> {
    crate::ask_registry_as::<Rows, A>(env, &Rows { reads }).await
}

/// A page's rows, refused past its size: the registry's bound, held here too.
fn page<T>(rows: Vec<T>, max: u32) -> CellResult<Vec<T>> {
    match rows.len() <= max as usize {
        true => Ok(rows),
        false => Err(CellError::host(format!("a page answered {} rows, past its {max}", rows.len()))),
    }
}

/// Where the next page starts: after a full page's last row.
fn next<T>(rows: &[T], key: impl Fn(&T) -> String) -> Option<String> {
    (rows.len() == ADMIN_PAGE as usize).then(|| rows.last().map(key)).flatten()
}

#[derive(Deserialize)]
struct PersonRow {
    id: String,
    created_at: i64,
    email: Option<String>,
    last_sign_in: Option<i64>,
    member: Option<String>,
    org: Option<String>,
    org_name: Option<String>,
    status: Option<String>,
    seat: Option<String>,
    comped: Option<i64>,
    admin: Option<i64>,
    sleeps: Option<i64>,
}

impl PersonRow {
    fn wire(self) -> CellResult<AdminPerson> {
        let comped = self.comped.unwrap_or(0) != 0;
        let status = self.status.as_deref().and_then(Status::parse);
        let seat = match (&self.member, self.seat.as_deref()) {
            (Some(id), Some(s)) => {
                let kind = SeatKind::parse(s).ok_or_else(|| CellError::host(format!("org_members.seat of {id} is {s:?}")))?;
                Some(AdminSeat { id: id.clone(), kind, comped, good: comped || status.is_some_and(Status::is_good), sleeps: self.sleeps.unwrap_or(0) != 0 })
            }
            _ => None,
        };
        let org = self.org.zip(self.org_name).map(|(id, name)| OrgRef { id, name });
        Ok(AdminPerson { npub: self.id, email: self.email, joined_at: self.created_at, last_sign_in_at: self.last_sign_in, org, admin: self.admin.unwrap_or(0) != 0, seat })
    }
}

/// `GET /api/admin/people`: people by identity after `after`, their latest
/// email starting with `q` when it is named.
pub(crate) async fn people(env: &Env, q: Option<String>, after: Option<String>) -> CellResult<AdminPeople> {
    let like = q.as_deref().map(str::trim).filter(|q| !q.is_empty()).map(fragment_core::org::like_prefix);
    let (rows,): (Vec<PersonRow>,) = rows(env, vec![Asked::people(&after.unwrap_or_default(), like)]).await?;
    let rows = page(rows, ADMIN_PAGE)?;
    let next = next(&rows, |r| r.id.clone());
    Ok(AdminPeople { people: rows.into_iter().map(PersonRow::wire).collect::<CellResult<_>>()?, next })
}

/// One person, as the list shows them.
pub(crate) async fn person(env: &Env, person: &str) -> CellResult<AdminPerson> {
    let (rows,): (Vec<PersonRow>,) = rows(env, vec![Asked::person(person)]).await?;
    rows.into_iter().next().ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no person {person}")))?.wire()
}

/// `GET /api/admin/orgs`: orgs by id after `after`.
pub(crate) async fn orgs(env: &Env, after: Option<String>) -> CellResult<AdminOrgs> {
    #[derive(Deserialize)]
    struct Row {
        id: String,
        name: String,
        created_at: i64,
        status: Option<String>,
        customer: Option<String>,
        subscription: Option<String>,
        period_end: Option<i64>,
        cancel_at_end: i64,
        admins: u64,
        paid_seats: u64,
        comped_seats: u64,
        pending: u64,
        #[serde(default)]
        invoiced: Option<Invoiced>,
    }
    let (rows,): (Vec<Row>,) = rows(env, vec![Asked::orgs(&after.unwrap_or_default())]).await?;
    let rows = page(rows, ADMIN_PAGE)?;
    let next = next(&rows, |r| r.id.clone());
    let orgs = rows
        .into_iter()
        .map(|r| AdminOrg {
            id: r.id,
            name: r.name,
            created_at: r.created_at,
            status: r.status,
            customer: r.customer,
            subscription: r.subscription,
            period_end: r.period_end,
            cancel_at_end: r.cancel_at_end != 0,
            admins: r.admins,
            paid_seats: r.paid_seats,
            comped_seats: r.comped_seats,
            pending: r.pending,
            invoiced: r.invoiced,
        })
        .collect();
    Ok(AdminOrgs { orgs, next })
}

/// `GET /api/admin/health`: billing's health.
pub(crate) async fn health(env: &Env) -> CellResult<AdminHealth> {
    #[derive(Deserialize)]
    struct Row {
        paying: u64,
        lapsed: u64,
        seats_paid: u64,
        seats_comped: u64,
        plans: u64,
        quantities: u64,
        last_event: Option<i64>,
        oldest: Option<i64>,
    }
    let (counts, failing): (Vec<Row>, Vec<Failing>) = rows(env, vec![Asked::billing(), Asked::failing()]).await?;
    let r = counts.into_iter().next().ok_or_else(|| CellError::host("COUNT answered no row"))?;
    Ok(AdminHealth {
        orgs_paying: r.paying,
        orgs_lapsed: r.lapsed,
        seats_paid: r.seats_paid,
        seats_comped: r.seats_comped,
        plan_pushes_queued: r.plans,
        quantity_pushes_queued: r.quantities,
        failing,
        last_event_at: r.last_event,
        oldest_copy_at: r.oldest,
    })
}

/// `GET /api/admin/log`: the entries before `before`, newest first.
pub(crate) async fn log(env: &Env, before: Option<u64>) -> CellResult<AdminLog> {
    let (entries,): (Vec<AdminLogEntry>,) = rows(env, vec![Asked::log(before)]).await?;
    let entries = page(entries, ADMIN_PAGE)?;
    let next = (entries.len() == ADMIN_PAGE as usize).then(|| entries.last().map(|e| e.n)).flatten();
    Ok(AdminLog { entries, next })
}

/// The glance's people (glance.rs): signups, sign-ins, the newest people,
/// and whose each of `computers` is.
pub(crate) struct Glanced {
    pub signups: GlanceSignups,
    pub signed_in: GlanceSignedIn,
    pub new_people: Vec<GlancePerson>,
    /// Each of the computers named that is a person's: (computer, person, their email).
    pub owners: Vec<(String, String, Option<String>)>,
}

/// The glance's people at `now_ms`, the day starting at `day_start` (both
/// checked by the glance: `fragment_core::glance::day_start`), and whose
/// each of `computers` is (at most `glance::TROUBLE_MAX`: those in trouble).
pub(crate) async fn glanced(env: &Env, now_ms: i64, day_start: i64, computers: Vec<String>) -> CellResult<Glanced> {
    use fragment_core::glance::{NEW_PEOPLE_MAX, TROUBLE_MAX};
    if computers.len() > TROUBLE_MAX {
        return Err(CellError::invalid(format!("a glance names at most {TROUBLE_MAX} computers")));
    }
    #[derive(Deserialize)]
    struct Counts {
        hour: u64,
        today: u64,
        week: u64,
        total: u64,
        day_in: u64,
        week_in: u64,
    }
    #[derive(Deserialize)]
    struct FirstAgent {
        owner: String,
        at: i64,
    }
    #[derive(Deserialize)]
    struct Owner {
        computer: String,
        person: String,
        email: Option<String>,
    }
    let reads = vec![Asked::signups(now_ms, day_start), Asked::newest(), Asked::first_agents(), Asked::owners(computers)];
    let (counts, newest, agents, owners): (Vec<Counts>, Vec<PersonRow>, Vec<FirstAgent>, Vec<Owner>) = rows(env, reads).await?;
    let c = counts.into_iter().next().ok_or_else(|| CellError::host("COUNT answered no row"))?;
    let newest = page(newest, NEW_PEOPLE_MAX)?;
    let mut new_people = Vec::with_capacity(newest.len());
    for row in newest {
        let p = row.wire()?;
        let agent_at = agents.iter().find(|a| a.owner == p.npub).map(|a| a.at);
        let computer = fragment_core::computer::default_computer_of(&p.npub);
        new_people.push(GlancePerson { npub: p.npub, email: p.email, joined_at: p.joined_at, last_sign_in_at: p.last_sign_in_at, seat: p.seat, agent_at, computer, computer_up: None });
    }
    // a person's own computer, or one of their agents' own
    let owners = owners.into_iter().map(|o| (o.computer, o.person, o.email)).collect();
    Ok(Glanced {
        signups: GlanceSignups { hour: c.hour, today: c.today, week: c.week, total: c.total },
        signed_in: GlanceSignedIn { day: c.day_in, week: c.week_in },
        new_people,
        owners,
    })
}
