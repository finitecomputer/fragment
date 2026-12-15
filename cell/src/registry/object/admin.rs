//! The Registry's object (registry/object.rs): its part of admin.rs, moved
//! as it was, so the object can build into a Wasm module of its own
//! (FIN-983, decision 72).

use crate::registry::admin::*;
use fragment_core::glance::{NEW_PEOPLE_MAX, TROUBLE_MAX};
use worker::js_sys::Array;
use super::calls::Call;
use super::*;

/// A person as the operators' pages show them, and the WHERE that follows.
macro_rules! person_select {
    () => {
        "SELECT i.id, i.created_at,
  (SELECT email FROM subjects WHERE identity = i.id ORDER BY signed_in_at DESC LIMIT 1) AS email,
  (SELECT MAX(signed_in_at) FROM subjects WHERE identity = i.id) AS last_sign_in,
  m.id AS member, m.org, o.name AS org_name, o.status, m.seat, m.comped, m.admin, m.sleeps
  FROM identities i LEFT JOIN org_members m ON m.person = i.id LEFT JOIN orgs o ON o.id = m.org"
    };
}

impl Read {
    const ALL: [Read; 11] =
        [Read::People, Read::PeopleLike, Read::Person, Read::Newest, Read::FirstAgents, Read::Signups, Read::Orgs, Read::Billing, Read::Failing, Read::Owners, Read::Log];

    /// The read a call names.
    fn named(name: &str) -> Option<Read> {
        Read::ALL.into_iter().find(|r| r.name() == name)
    }

    /// Its statement: each `?` a value its asker binds, then, for a page,
    /// its size.
    fn sql(self) -> &'static str {
        match self {
            Read::People => concat!(person_select!(), " WHERE i.kind = 'person' AND i.id > ? ORDER BY i.id LIMIT ?"),
            Read::PeopleLike => concat!(
                person_select!(),
                " WHERE i.kind = 'person' AND i.id > ? AND i.id IN (SELECT identity FROM subjects WHERE email LIKE ? ESCAPE '\\') ORDER BY i.id LIMIT ?"
            ),
            Read::Person => concat!(person_select!(), " WHERE i.kind = 'person' AND i.id = ?"),
            Read::Newest => concat!(person_select!(), " WHERE i.kind = 'person' ORDER BY i.created_at DESC, i.id LIMIT ?"),
            Read::FirstAgents => {
                "SELECT owner, MIN(created_at) AS at FROM identities WHERE kind = 'agent' AND owner IN
               (SELECT id FROM identities WHERE kind = 'person' ORDER BY created_at DESC, id LIMIT ?) GROUP BY owner"
            }
            Read::Signups => {
                "SELECT (SELECT COUNT(*) FROM identities WHERE kind = 'person' AND created_at >= ?) AS hour,
                        (SELECT COUNT(*) FROM identities WHERE kind = 'person' AND created_at >= ?) AS today,
                        (SELECT COUNT(*) FROM identities WHERE kind = 'person' AND created_at >= ?) AS week,
                        (SELECT COUNT(*) FROM identities WHERE kind = 'person') AS total,
                        (SELECT COUNT(DISTINCT identity) FROM subjects WHERE signed_in_at >= ?) AS day_in,
                        (SELECT COUNT(DISTINCT identity) FROM subjects WHERE signed_in_at >= ?) AS week_in"
            }
            Read::Orgs => {
                "SELECT o.id, o.name, o.created_at, o.status, o.customer, o.subscription, o.period_end, o.cancel_at_end,
               (SELECT COUNT(*) FROM org_members WHERE org = o.id AND admin = 1 AND person IS NOT NULL) AS admins,
               (SELECT COUNT(*) FROM org_members WHERE org = o.id AND seat IS NOT NULL AND comped = 0) AS paid_seats,
               (SELECT COUNT(*) FROM org_members WHERE org = o.id AND seat IS NOT NULL AND comped = 1) AS comped_seats,
               (SELECT COUNT(*) FROM org_members WHERE org = o.id AND person IS NULL) AS pending
             FROM orgs o WHERE o.id > ? ORDER BY o.id LIMIT ?"
            }
            Read::Billing => {
                "SELECT (SELECT COUNT(*) FROM orgs WHERE status IN ('trialing', 'active', 'past_due')) AS paying,
                        (SELECT COUNT(*) FROM orgs WHERE subscription IS NOT NULL AND status NOT IN ('trialing', 'active', 'past_due')) AS lapsed,
                        (SELECT COUNT(*) FROM org_members WHERE seat IS NOT NULL AND comped = 0) AS seats_paid,
                        (SELECT COUNT(*) FROM org_members WHERE seat IS NOT NULL AND comped = 1) AS seats_comped,
                        (SELECT COUNT(*) FROM plan_syncs) AS plans,
                        (SELECT COUNT(*) FROM quantity_syncs) AS quantities,
                        (SELECT MAX(event_at) FROM orgs) AS last_event,
                        (SELECT MIN(synced_at) FROM orgs WHERE subscription IS NOT NULL) AS oldest"
            }
            Read::Failing => {
                "SELECT 'plan' AS queue, person AS target, tries, due FROM plan_syncs WHERE tries > 0
                 UNION ALL SELECT 'quantity' AS queue, org AS target, tries, due FROM quantity_syncs WHERE tries > 0
                 UNION ALL SELECT 'cancel' AS queue, subscription AS target, tries, due FROM stripe_cancels WHERE tries > 0
                 ORDER BY tries DESC LIMIT 50"
            }
            // each person, and each agent with a fragment (whose own computer
            // is its owner's), with the person's email
            Read::Owners => {
                "SELECT i.id, COALESCE(i.owner, i.id) AS person, (SELECT email FROM subjects WHERE identity = COALESCE(i.owner, i.id) ORDER BY signed_in_at DESC LIMIT 1) AS email FROM identities i WHERE i.kind = 'person' OR (i.kind = 'agent' AND i.owner IS NOT NULL AND EXISTS (SELECT 1 FROM agent_fragments a WHERE a.identity = i.id))"
            }
            Read::Log => "SELECT n, at, operator, action, target, detail FROM admin_log WHERE n < ? ORDER BY n DESC LIMIT ?",
        }
    }

    /// A page's size, bound last: the registry's bound, never its asker's.
    fn page(self) -> Option<u32> {
        match self {
            Read::People | Read::PeopleLike | Read::Orgs | Read::Log => Some(ADMIN_PAGE),
            Read::Newest | Read::FirstAgents => Some(NEW_PEOPLE_MAX),
            Read::Person | Read::Signups | Read::Billing | Read::Failing | Read::Owners => None,
        }
    }
}

/// The log's entries kept (the oldest go).
const ADMIN_LOG_MAX: i64 = 10_000;

/// A log entry's detail, at most.
pub(super) const DETAIL_MAX_BYTES: usize = 1_000;

/// The reads one `Rows` names, at most: the glance names the most, four.
const READS_MAX: usize = 4;

/// A value a read binds: text, an integer or null.
fn bound(v: &Value) -> CellResult<SqlStorageValue> {
    match v {
        Value::String(s) => Ok(s.as_str().into()),
        Value::Number(n) => n.as_i64().map(SqlStorageValue::Integer).ok_or_else(|| CellError::invalid("a read binds integers, not fractions")),
        Value::Null => Ok(SqlStorageValue::Null),
        _ => Err(CellError::invalid("a read binds text, an integer or null")),
    }
}

impl RegistryCell {
    /// A line in the operators' log, in the act's own turn; the oldest
    /// past `ADMIN_LOG_MAX` go.
    pub(super) fn log_admin(&self, operator: &str, action: &str, target: &str, detail: &str) -> CellResult<()> {
        let detail: String = detail.chars().take(DETAIL_MAX_BYTES).collect();
        #[derive(Deserialize)]
        struct N {
            n: i64,
        }
        let n = self
            .row::<N>(
                "INSERT INTO admin_log (at, operator, action, target, detail) VALUES (?, ?, ?, ?, ?) RETURNING n",
                vec![SqlStorageValue::Integer(js::now_ms()), operator.into(), action.into(), target.into(), detail.into()],
            )?
            .ok_or_else(|| CellError::host("an admin log's insert answered no row"))?
            .n;
        self.exec("DELETE FROM admin_log WHERE n <= ?", vec![SqlStorageValue::Integer(n - ADMIN_LOG_MAX)])
    }

    /// Each read's rows (`Rows`), in one turn, as one JSON array: the rows
    /// are the storage's own objects, written as JSON as they came, so the
    /// registry decodes none of them.
    fn rows_of(&self, bytes: &[u8]) -> CellResult<Response> {
        let b: Value = body(bytes)?;
        let reads = b.get("reads").and_then(Value::as_array).ok_or_else(|| CellError::invalid("a call names its reads"))?;
        if reads.len() > READS_MAX {
            return Err(CellError::invalid(format!("a call names at most {READS_MAX} reads")));
        }
        let all = Array::new();
        for asked in reads {
            let read = asked.get("read").and_then(Value::as_str).and_then(Read::named).ok_or_else(|| CellError::invalid("a read is one of the registry's"))?;
            let binds = asked.get("binds").and_then(Value::as_array).ok_or_else(|| CellError::invalid("a read names its values"))?;
            all.push(&self.read(read, binds)?);
        }
        crate::json_response::json_passed(js::json_of(&all)?.into_bytes())
    }

    fn read(&self, read: Read, binds: &[Value]) -> CellResult<JsValue> {
        if read == Read::Owners {
            return self.owners(binds);
        }
        let sql = read.sql();
        let mut values = binds.iter().map(bound).collect::<CellResult<Vec<_>>>()?;
        // its asker's values, then a page's size: every `?` bound once
        let named = sql.bytes().filter(|b| *b == b'?').count() - usize::from(read.page().is_some());
        if values.len() != named {
            return Err(CellError::invalid(format!("this read binds {named} values, not {}", values.len())));
        }
        values.extend(read.page().map(|n| SqlStorageValue::Integer(n.into())));
        seat_log::refuse(sql)?;
        let rows = self.state.storage().sql().exec(sql, values)?.collect::<Result<Array>>()?;
        if read == Read::Orgs {
            // bounded: a page of ADMIN_PAGE orgs, a mark's one read each
            for row in rows.iter() {
                if let Some(mark) = self.invoiced(&js::text_property(&row, "id")?)? {
                    js::set_property(&row, "invoiced", &js::to_js(&mark))?;
                }
            }
        }
        Ok(rows.into())
    }

    /// Whose each computer named is: a person's computer's id is its
    /// owner's hash (`default_computer_of`), an agent's own its agent's, so
    /// each person and agent is hashed (a few thousand: microseconds each)
    /// when any computer is named. Each row found names its `computer`, and
    /// the `person` it is theirs.
    fn owners(&self, computers: &[Value]) -> CellResult<JsValue> {
        if computers.len() > TROUBLE_MAX {
            return Err(CellError::invalid(format!("a read names at most {TROUBLE_MAX} computers")));
        }
        let computers = computers.iter().map(|c| c.as_str().ok_or_else(|| CellError::invalid("a computer is named by its id"))).collect::<CellResult<Vec<_>>>()?;
        let found = Array::new();
        if computers.is_empty() {
            return Ok(found.into());
        }
        let sql = Read::Owners.sql();
        seat_log::refuse(sql)?;
        for row in self.state.storage().sql().exec(sql, vec![])? {
            let row = row?;
            let computer = fragment_core::computer::default_computer_of(&js::text_property(&row, "id")?);
            if computers.contains(&computer.as_str()) {
                js::set_property(&row, "computer", &JsValue::from_str(&computer))?;
                found.push(&row);
            }
        }
        Ok(found.into())
    }

    pub(super) fn admin_route(&self, path: &str, bytes: &[u8]) -> Option<CellResult<Response>> {
        Some(match path {
            Rows::PATH => self.rows_of(bytes),
            Note::PATH => reply::<Note>(body::<Note>(bytes).and_then(|b| match (&b.request, fragment_core::ledger::org::Payer::parse(&b.target)) {
                (Some(request), Some(fragment_core::ledger::org::Payer::Org(org))) => self.org_noted(&org, request, &b),
                _ => self.log_admin(&b.by, &b.action, &b.target, &b.detail),
            })),
            _ => return None,
        })
    }
}
