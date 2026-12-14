//! Per-target cross-fragment invoke grants (`job.invoke`, FIN-1121): pure
//! validation, source-fragment policy, actor rules, and wait-poll scheduling.
//!
//! A grant lives on the source fragment's Durable Object (`call_grants`),
//! binding `(target, op)` to the target's life (`target_life`, its npub at
//! grant time). Both grant time and use time enforce that the source fragment
//! belongs solely to its owner (`only_you`, never written by others, not an
//! unmade connector). Live membership and role on the target are enforced by
//! the target fragment itself on every call.

use fragment_proto::{valid_fragment_name, valid_op_name, Role};

/// Why a source fragment cannot hold or use a cross-fragment invoke grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourcePolicyError {
    /// Fragment has no person owner (e.g. an org-owned fragment).
    NoOwner,
    /// Shared beyond its owner and their own agents (`!only_you`).
    Shared,
    /// Someone other than the owner wrote code to this fragment (`MetaKey::OthersWrote`).
    OthersWrote,
    /// Was a blessed connector that ran other code since (`MetaKey::Unmade`).
    Unmade,
}

impl SourcePolicyError {
    pub fn message(self) -> &'static str {
        match self {
            SourcePolicyError::NoOwner => "cross-fragment grants require a personal owner",
            SourcePolicyError::Shared => "this app can invoke granted operations on other apps only while it's yours alone (members only, with no other people or pending invites)",
            SourcePolicyError::OthersWrote => "this app's code was written by someone else, so it cannot hold or use cross-fragment grants",
            SourcePolicyError::Unmade => "this app was a connector that runs other code now, so it cannot hold or use cross-fragment grants",
        }
    }
}

/// Checks whether a source fragment may grant or execute `job.invoke`.
pub fn check_source(has_owner: bool, only_you: bool, others_wrote: bool, unmade: bool) -> Result<(), SourcePolicyError> {
    if !has_owner {
        return Err(SourcePolicyError::NoOwner);
    }
    if unmade {
        return Err(SourcePolicyError::Unmade);
    }
    if others_wrote {
        return Err(SourcePolicyError::OthersWrote);
    }
    if !only_you {
        return Err(SourcePolicyError::Shared);
    }
    Ok(())
}

/// Validates a `(target, op)` grant pair for source fragment `source_name`.
pub fn check_grant_target(source_name: &str, target: &str, op: &str) -> Result<(), String> {
    if !valid_fragment_name(target) {
        return Err(format!("{target:?} is not a fragment's name (<label>--<suffix>)"));
    }
    if target == source_name {
        return Err("a fragment does not need a grant to call its own operations (use job.call)".into());
    }
    if !valid_op_name(op) {
        return Err(format!("{op:?} is not a valid operation name (^[a-z][a-z0-9_]{{0,63}}$)"));
    }
    Ok(())
}

/// Checks whether a job run's actor may execute a granted `job.invoke` step.
/// Triggered runs (`own_key`, role `Editor`), owner in person (`Owner`), and
/// unheld owner's agents (`Editor`) are admitted; viewer-capped runs and
/// mandated runs on someone else's ask (`has_other_asker`) are refused.
pub fn check_invoke_actor(role: Role, has_other_asker: bool) -> Result<(), &'static str> {
    if has_other_asker {
        return Err("a run acting on someone else's ask cannot use this app's cross-fragment grants");
    }
    if role < Role::Editor {
        return Err("job.invoke requires editor role on the source app");
    }
    Ok(())
}

/// Maximum number of wait-poll cycles for `job.invoke(..., { wait: true })`.
pub const INVOKE_WAIT_POLLS_MAX: u32 = 40;

/// Next poll delay (in milliseconds) for `job.invoke(..., { wait: true })`
/// after `waited` polls so far, or `None` once the bounded wait budget is spent.
/// Gentle ramp: 250ms, 500ms, 500ms, 1000ms, 1000ms, then 2000ms (~73s total).
pub fn invoke_wait_ms(waited: u32) -> Option<u64> {
    if waited >= INVOKE_WAIT_POLLS_MAX {
        return None;
    }
    Some(match waited {
        0 => 250,
        1..=2 => 500,
        3..=4 => 1_000,
        _ => 2_000,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_policy_requires_owner_only_you_clean_code() {
        assert_eq!(check_source(true, true, false, false), Ok(()));
        assert_eq!(check_source(false, true, false, false), Err(SourcePolicyError::NoOwner));
        assert_eq!(check_source(true, false, false, false), Err(SourcePolicyError::Shared));
        assert_eq!(check_source(true, true, true, false), Err(SourcePolicyError::OthersWrote));
        assert_eq!(check_source(true, true, false, true), Err(SourcePolicyError::Unmade));
        // Unmade and OthersWrote take precedence over Shared so the permanent refusal is clear.
        assert_eq!(check_source(true, false, true, false), Err(SourcePolicyError::OthersWrote));
        assert_eq!(check_source(true, false, true, true), Err(SourcePolicyError::Unmade));
    }

    #[test]
    fn grant_target_validates_names_and_rejects_self() {
        assert_eq!(check_grant_target("chute--a1b2", "brain--c3d4", "ingest"), Ok(()));
        assert!(check_grant_target("chute--a1b2", "chute--a1b2", "ingest").is_err());
        assert!(check_grant_target("chute--a1b2", "not-a-fragment", "ingest").is_err());
        assert!(check_grant_target("chute--a1b2", "brain--c3d4", "BadOp").is_err());
        assert!(check_grant_target("chute--a1b2", "brain--c3d4", "").is_err());
    }

    #[test]
    fn invoke_actor_blocks_other_asker_and_viewers() {
        assert_eq!(check_invoke_actor(Role::Editor, false), Ok(()));
        assert_eq!(check_invoke_actor(Role::Owner, false), Ok(()));
        assert!(check_invoke_actor(Role::Viewer, false).is_err());
        assert!(check_invoke_actor(Role::Public, false).is_err());
        assert!(check_invoke_actor(Role::Editor, true).is_err());
        assert!(check_invoke_actor(Role::Owner, true).is_err());
    }

    #[test]
    fn wait_schedule_is_bounded() {
        assert_eq!(invoke_wait_ms(0), Some(250));
        assert_eq!(invoke_wait_ms(1), Some(500));
        assert_eq!(invoke_wait_ms(3), Some(1_000));
        assert_eq!(invoke_wait_ms(5), Some(2_000));
        assert_eq!(invoke_wait_ms(INVOKE_WAIT_POLLS_MAX - 1), Some(2_000));
        assert_eq!(invoke_wait_ms(INVOKE_WAIT_POLLS_MAX), None);
    }
}
