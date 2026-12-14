//! A wipe's registry side (docs/api.md, Operators; the router's
//! cell/src/wipe.rs runs the wipe, `fragment_core::wipe` holds its rules).
//! The Registry already serializes every change to an identity, so it is
//! where a wipe is recorded, locked and finished:
//!
//! - **The record** (`wipes`): one row per person a wipe began for, with how
//!   many of its steps are done (`fragment_core::wipe::Progress`), and their
//!   agents as they were when it began (`wiped_agents`), so a wipe run again
//!   after the registry forgot them still finds their lists and ledgers. A
//!   finished wipe's row keeps the identity and its times, nothing of the
//!   person.
//! - **The lock**, from `begin` until the last step: their and their
//!   agents' sessions and keys end at once (a signed-in browser is out, a
//!   CLI's key is no one's), and nothing acts as them or for them again
//!   (`wiping`: `by`, a sign-in's `person_for`, `lookup`, so no one adds
//!   them to a fragment); their sign-ins and email stay theirs, so no one
//!   signs in as them meanwhile.
//! - **Their org** (`Step::Billing`, before the end; docs/billing.md): in
//!   one turn their place goes, and with it every row of an org it ends
//!   (no one else in it, or they its last admin: `fragment_core::org::
//!   wiped`); what each org then asks of Stripe is queued (its
//!   subscription's cancel, at once, when it ends or their card pays for
//!   it; else its seats' count) and recorded (`wiped_orgs`), so a call cut
//!   anywhere goes on with it. The step is done once Stripe has it all.
//! - **Their connections** (`Step::Connections`, before the end; FIN-588):
//!   the router revokes and deletes each account Pipes holds for their
//!   WorkOS user, asking here first and after it lists them
//!   (`wipe_connections`): in one turn, that the wipe stands at the step,
//!   every connection fenced for them (none imports after: 429 while one
//!   is), their WorkOS user, and what each account's revokes failed so far
//!   and how its revoke ended, kept until its delete (`wipe_revokes`,
//!   kept by `wipe_revoke_noted`).
//! - **The end** (`Step::Registry`, the last): every row naming them or
//!   their agents goes in one turn: identities, keys (their own sealed
//!   key with the rest), sign-in subjects and emails, picture, agent
//!   fragments, sessions, consents. Their next sign-in finds no subject,
//!   and is a new person, named by a new key.

use fragment_core::wipe::Refusal;

use super::*;

/// A refusal of the operator's, as the router answers it.
pub(crate) fn refused(r: Refusal) -> CellError {
    let code = match &r {
        Refusal::Mismatch { .. } => ErrorCode::AlreadyExists,
        Refusal::Malformed(_) | Refusal::NotAPerson | Refusal::Unconfirmed | Refusal::Themselves => ErrorCode::InvalidRequest,
    };
    CellError::new(code, r.message())
}
