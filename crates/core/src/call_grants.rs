//! Per-target cross-fragment invoke grants (`job.invoke`, FIN-1121): pure
//! validation and wait-poll scheduling.
//!
//! A grant lives on the source fragment's Durable Object (`call_grants`),
//! binding `(target, op)` to the target's life (`target_life`, its npub at
//! grant time). A grant is what its owner lent the app: whether it goes is
//! `permit::may_use`'s, as for any lend (FIN-1277). Live membership and role
//! on the target are enforced by the target fragment itself on every call.

use fragment_proto::{valid_fragment_name, valid_op_name};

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
    fn grant_target_validates_names_and_rejects_self() {
        assert_eq!(check_grant_target("chute--a1b2", "brain--c3d4", "ingest"), Ok(()));
        assert!(check_grant_target("chute--a1b2", "chute--a1b2", "ingest").is_err());
        assert!(check_grant_target("chute--a1b2", "not-a-fragment", "ingest").is_err());
        assert!(check_grant_target("chute--a1b2", "brain--c3d4", "BadOp").is_err());
        assert!(check_grant_target("chute--a1b2", "brain--c3d4", "").is_err());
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
