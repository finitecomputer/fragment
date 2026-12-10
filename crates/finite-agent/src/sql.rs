//! Synchronous SQL storage seam compatible with Cloudflare Durable Object
//! SQLite (`SqlStorage`) and host `rusqlite` tests.

use anyhow::{anyhow, bail, Result};
use oi_kit_provider_types::maybe_send::{MaybeSend, MaybeSync};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
}

pub type Row = Vec<Val>;

impl Val {
    pub fn int(&self) -> Result<i64> {
        match self {
            Val::Int(v) => Ok(*v),
            // Durable Object SQLite surfaces numbers through JS doubles.
            Val::Real(v) if v.fract() == 0.0 && v.abs() < 9.0e15 => Ok(*v as i64),
            other => Err(anyhow!("expected integer, got {other:?}")),
        }
    }

    pub fn opt_int(&self) -> Result<Option<i64>> {
        match self {
            Val::Null => Ok(None),
            other => other.int().map(Some),
        }
    }

    pub fn text(&self) -> Result<&str> {
        match self {
            Val::Text(v) => Ok(v),
            other => Err(anyhow!("expected text, got {other:?}")),
        }
    }

    pub fn opt_text(&self) -> Result<Option<&str>> {
        match self {
            Val::Null => Ok(None),
            other => other.text().map(Some),
        }
    }
}

impl From<i64> for Val {
    fn from(v: i64) -> Self {
        Val::Int(v)
    }
}

impl From<&str> for Val {
    fn from(v: &str) -> Self {
        Val::Text(v.to_owned())
    }
}

impl From<String> for Val {
    fn from(v: String) -> Self {
        Val::Text(v)
    }
}

impl<T: Into<Val>> From<Option<T>> for Val {
    fn from(v: Option<T>) -> Self {
        v.map_or(Val::Null, Into::into)
    }
}

/// Minimal synchronous SQLite seam implemented by Durable Object SQLite on
/// `wasm32` and `rusqlite` in host tests.
pub trait Sql: MaybeSend + MaybeSync {
    /// Execute one parameterized SQL statement and return its rows (empty for writes).
    fn query(&self, sql: &str, params: &[Val]) -> Result<Vec<Row>>;

    /// Execute one validated single-statement read-only SQL query and return
    /// up to `max_rows` rows as JSON objects keyed by column name.
    fn query_readonly_json(&self, sql: &str, params: &[Val], max_rows: usize) -> Result<Vec<Value>>;

    /// Run `body` inside a single atomic transaction (`transactionSync` on DOs).
    fn atomically(&self, body: &mut dyn FnMut() -> Result<()>) -> Result<()>;
}

/// Validate that an agent-supplied SQL string is a single read-only SELECT / WITH
/// statement with no stacked statements, PRAGMAs, or mutation keywords.
pub fn validate_readonly_sql(sql: &str) -> Result<String> {
    let trimmed = sql.trim().trim_end_matches(';').trim();
    if trimmed.is_empty() {
        bail!("empty SQL query");
    }
    if trimmed.contains(';') {
        bail!("only a single SQL statement is allowed in memory.sql");
    }
    if trimmed.contains("--") || trimmed.contains("/*") {
        bail!("SQL comments are not allowed in memory.sql");
    }
    let first = trimmed
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    if first != "SELECT" && first != "WITH" {
        bail!("memory.sql is read-only (only SELECT / WITH queries are allowed)");
    }
    Ok(trimmed.to_owned())
}

#[cfg(test)]
pub mod test_sqlite {
    use super::*;
    use rusqlite::{params_from_iter, types::ValueRef, Connection};
    use serde_json::{json, Map};
    use std::sync::Mutex;

    pub struct TestSql {
        conn: Mutex<Connection>,
    }

    impl TestSql {
        pub fn in_memory() -> Result<Self> {
            let conn = Connection::open_in_memory()?;
            conn.execute_batch(include_str!("../../core/migrations/finiteagent/0001_baseline.sql"))?;
            Ok(Self {
                conn: Mutex::new(conn),
            })
        }
    }

    fn to_rusqlite(val: &Val) -> rusqlite::types::Value {
        match val {
            Val::Null => rusqlite::types::Value::Null,
            Val::Int(i) => rusqlite::types::Value::Integer(*i),
            Val::Real(r) => rusqlite::types::Value::Real(*r),
            Val::Text(s) => rusqlite::types::Value::Text(s.clone()),
        }
    }

    fn from_rusqlite(v: ValueRef<'_>) -> Val {
        match v {
            ValueRef::Null => Val::Null,
            ValueRef::Integer(i) => Val::Int(i),
            ValueRef::Real(r) => Val::Real(r),
            ValueRef::Text(b) => Val::Text(String::from_utf8_lossy(b).into_owned()),
            ValueRef::Blob(b) => Val::Text(String::from_utf8_lossy(b).into_owned()),
        }
    }

    impl Sql for TestSql {
        fn query(&self, sql: &str, params: &[Val]) -> Result<Vec<Row>> {
            let conn = self.conn.lock().map_err(|_| anyhow!("sqlite poisoned"))?;
            let mut stmt = conn.prepare(sql)?;
            let count = stmt.column_count();
            let bound: Vec<rusqlite::types::Value> = params.iter().map(to_rusqlite).collect();
            if count == 0 {
                stmt.execute(params_from_iter(bound))?;
                return Ok(Vec::new());
            }
            let mut rows = stmt.query(params_from_iter(bound))?;
            let mut out = Vec::new();
            while let Some(row) = rows.next()? {
                let mut vals = Vec::with_capacity(count);
                for i in 0..count {
                    vals.push(from_rusqlite(row.get_ref(i)?));
                }
                out.push(vals);
            }
            Ok(out)
        }

        fn query_readonly_json(
            &self,
            sql: &str,
            params: &[Val],
            max_rows: usize,
        ) -> Result<Vec<Value>> {
            let clean = validate_readonly_sql(sql)?;
            let conn = self.conn.lock().map_err(|_| anyhow!("sqlite poisoned"))?;
            conn.execute_batch("PRAGMA query_only = ON;")?;
            struct Guard<'a>(&'a Connection);
            impl Drop for Guard<'_> {
                fn drop(&mut self) {
                    let _ = self.0.execute_batch("PRAGMA query_only = OFF;");
                }
            }
            let _g = Guard(&conn);

            let mut stmt = conn.prepare(&clean)?;
            let names: Vec<String> = stmt.column_names().map(ToOwned::to_owned).collect();
            let bound: Vec<rusqlite::types::Value> = params.iter().map(to_rusqlite).collect();
            let mut rows = stmt.query(params_from_iter(bound))?;
            let mut out = Vec::new();
            while let Some(row) = rows.next()? {
                if out.len() >= max_rows {
                    break;
                }
                let mut obj = Map::with_capacity(names.len());
                for (idx, name) in names.iter().enumerate() {
                    let val = match row.get_ref(idx)? {
                        ValueRef::Null => Value::Null,
                        ValueRef::Integer(i) => json!(i),
                        ValueRef::Real(f) => json!(f),
                        ValueRef::Text(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
                        ValueRef::Blob(b) => json!(format!("<{} bytes>", b.len())),
                    };
                    obj.insert(name.clone(), val);
                }
                out.push(Value::Object(obj));
            }
            Ok(out)
        }

        fn atomically(&self, body: &mut dyn FnMut() -> Result<()>) -> Result<()> {
            {
                let conn = self.conn.lock().map_err(|_| anyhow!("sqlite poisoned"))?;
                conn.execute_batch("SAVEPOINT sp_atomic;")?;
            }
            match body() {
                Ok(()) => {
                    let conn = self.conn.lock().map_err(|_| anyhow!("sqlite poisoned"))?;
                    conn.execute_batch("RELEASE SAVEPOINT sp_atomic;")?;
                    Ok(())
                }
                Err(err) => {
                    if let Ok(conn) = self.conn.lock() {
                        let _ = conn.execute_batch(
                            "ROLLBACK TO SAVEPOINT sp_atomic; RELEASE SAVEPOINT sp_atomic;",
                        );
                    }
                    Err(err)
                }
            }
        }
    }
}
