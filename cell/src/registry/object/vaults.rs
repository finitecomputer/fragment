//! Every person's Vault asked, once, to bind its grants from before lives
//! were kept (vault.rs `bind_all`; docs/technical-debt-ledger.md, "Vault
//! grants from before lives were kept"): a batch of people a run of the
//! registry's alarm, in the order of their npubs, on from the last person
//! asked (`vault_binds`, Registry step 21). A Vault that cannot answer is
//! asked first on a later run, and the people after it wait for it. The
//! row goes once every person was asked: the sweep is done.

use futures_util::future::join_all;
use serde::Deserialize;
use worker::*;

use super::RegistryCell;
use crate::error::CellResult;
use crate::js;

/// The most people asked a run: their Vaults are asked side by side.
const VAULTS_AT_ONCE: i64 = 16;
/// How soon the next run comes while people are left, after one that
/// asked every person it read.
const VAULTS_AGAIN_MS: i64 = 1_000;
/// And after one whose Vault could not answer.
const VAULTS_LATER_MS: i64 = 60_000;

#[derive(Deserialize)]
struct AfterRow {
    after: String,
}

#[derive(Deserialize)]
struct PersonRow {
    id: String,
}

impl RegistryCell {
    /// A run of the sweep: the next batch of people after the last asked,
    /// each Vault asked side by side, and the sweep's place moved on to
    /// the last person before the first that could not answer.
    pub(super) async fn vaults_alarm(&self) -> CellResult<()> {
        let Some(at) = self.row::<AfterRow>("SELECT after FROM vault_binds WHERE one = 1", vec![])? else { return Ok(()) };
        let people: Vec<PersonRow> = self.rows(
            "SELECT id FROM identities WHERE kind = 'person' AND id > ? ORDER BY id LIMIT ?",
            vec![at.after.as_str().into(), SqlStorageValue::Integer(VAULTS_AT_ONCE)],
        )?;
        assert!(people.len() as i64 <= VAULTS_AT_ONCE, "a run asks a batch of people at most");
        let answers = join_all(people.iter().map(|p| crate::vault::bind_all(&self.env, &p.id))).await;
        let asked = answers.iter().take_while(|a| a.is_ok()).count();
        let failed = answers.iter().filter(|a| a.is_err()).count();
        let bound: u64 = answers.iter().filter_map(|a| a.as_ref().ok()).sum();
        let done = failed == 0 && (people.len() as i64) < VAULTS_AT_ONCE;
        if done {
            self.exec("DELETE FROM vault_binds WHERE one = 1", vec![])?;
        } else if let Some(last) = asked.checked_sub(1).map(|i| &people[i]) {
            self.exec("UPDATE vault_binds SET after = ? WHERE one = 1", vec![last.id.as_str().into()])?;
        }
        console_log!("{}", serde_json::json!({ "vault-binds": { "asked": asked, "bound": bound, "failed": failed, "done": done } }));
        if !done {
            self.arm_at(js::now_ms() + if failed == 0 { VAULTS_AGAIN_MS } else { VAULTS_LATER_MS }).await?;
        }
        Ok(())
    }
}
