//! A channel subscription's rules (cell/src/subscriptions.rs): whether a
//! record goes to its subscriber, and what the delivery queue's consumer
//! does with one it holds.
//!
//! A subscription is made by a member who may read its channel, but
//! access narrows after that: a member is lowered, an agent beside its
//! person is held below it, a deploy raises the channel's read role or
//! drops the channel. So each delivery asks again, of the subscriber's
//! standing and the channel's read role as they are when it is sent, and
//! a record goes only to someone who may read it now. The subscriber is
//! judged as itself, by `permit::decide`, as a signed request of its own
//! would be: its membership, capped by its hold where one applies (an
//! agent beside its person, rule 4). The subscription is kept: should the
//! access come back, it delivers again.
//!
//! The hold is the registry's to say, and asking it lets other requests
//! run in the fragment meanwhile. So a check (`may_read`) asks it first,
//! then reads the subscriber and its channel, and decides on that read
//! alone: nothing read before the ask decides.
//!
//! A record delivery waits on the queue after the fragment's outbox
//! queued it, and is retried from there. So the consumer asks the
//! fragment again before each send (`at_send`): the queue holds the URL
//! and the record, and only the fragment knows whether its subscriber
//! still reads them.

use std::future::Future;

use fragment_proto::{Role, Visibility};

use crate::permit::{decide, Action, Facts, Standing, Verdict};

/// Whether a record goes to a subscriber with `standing` (as itself) in a
/// fragment of `visibility`, on a channel whose read role is now `read`
/// (`None`: no longer declared, so read by no one). Only a member is
/// delivered to: a subscription ends with its membership, and what
/// anyone may read of a public fragment is not a reason to keep sending.
pub fn delivers(visibility: Visibility, standing: Standing, read: Option<Role>) -> bool {
    let Some(read) = read else { return false };
    standing.member.is_some() && matches!(decide(&Facts { visibility, standing, action: Action::Read(read) }), Verdict::Allow(_))
}

/// What a fragment holds of a subscriber and its channel, read in one turn
/// (no await between): its standing as itself, but its hold, and the
/// channel's read role (`None`: no longer declared).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Read {
    pub visibility: Visibility,
    pub standing: Standing,
    pub channel: Option<Role>,
}

/// Whether a subscriber may read its channel now (`delivers`), from what
/// `read` answers (`None`: no member, or, of a delivery, its subscription
/// gone). Its hold applies only to an agent beside its person (permit rule
/// 4), so it is asked (`ask`: the registry, or its signed request) only of
/// one; asking lets other requests run, so `read` is asked again after,
/// and that read alone decides (FIN-656). A member lowered or gone, a
/// channel raised or dropped, or a subscription ended while the registry
/// answered is sent nothing. One beside its person read again is asked of
/// once at most: its hold, asked already, is the registry's, not the
/// fragment's. A hold is viewer or editor (permit rule 4), so where the
/// answer is the same held at viewer as unheld, no hold changes it, and
/// none is asked (an agent beside its person on a viewers' channel). An
/// ask that fails is the check's failure.
pub async fn may_read<E, F>(mut read: impl FnMut() -> Result<Option<Read>, E>, ask: impl FnOnce() -> F) -> Result<bool, E>
where
    F: Future<Output = Result<Option<Role>, E>>,
{
    let mut ask = Some(ask);
    let mut held = None;
    // at most twice: once asked, the next read decides
    loop {
        let Some(r) = read()? else { return Ok(false) };
        let delivers_held = |held| delivers(r.visibility, Standing { held, ..r.standing }, r.channel);
        let matters = delivers_held(Some(Role::Viewer)) != delivers_held(None);
        match (r.standing.beside_person && matters, ask.take()) {
            (true, Some(ask)) => held = ask().await?,
            _ => return Ok(delivers_held(held)),
        }
    }
}

/// What the fragment answered when the consumer asked whether a queued
/// record may still go (`delivers`, asked by the fragment).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    Yes,
    No,
    /// No answer came (unreachable, another release, an error).
    Unanswered,
}

/// What the consumer does with one queued record delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtSend {
    Send,
    /// Acked unsent: its subscriber may not read it now.
    Withhold,
    /// Tried again later: whether it may go is not known.
    Retry,
}

/// The consumer's step for a queued record, from what its fragment said:
/// `None` when it could not be asked (a delivery that names no
/// subscription), which never sends.
pub fn at_send(asked: Option<Asked>) -> AtSend {
    match asked {
        Some(Asked::Yes) => AtSend::Send,
        Some(Asked::No) | None => AtSend::Withhold,
        Some(Asked::Unanswered) => AtSend::Retry,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permit::AGENT_ROLE_MAX;

    const ROLES: [Role; 4] = [Role::Public, Role::Viewer, Role::Editor, Role::Owner];
    const VISIBILITIES: [Visibility; 3] = [Visibility::Members, Visibility::Link, Visibility::Public];

    fn member(role: Role) -> Standing {
        Standing { member: Some(role), signed: true, ..Standing::default() }
    }

    /// An agent beside its person (decision 64), held at `held`.
    fn held_beside(role: Role, held: Role) -> Standing {
        Standing { held: Some(held), beside_person: true, ..member(role) }
    }

    /// Valid: a member whose role still reads the channel is delivered to.
    #[test]
    fn a_member_who_still_reads_is_delivered_to() {
        for v in VISIBILITIES {
            assert!(delivers(v, member(Role::Viewer), Some(Role::Viewer)));
            assert!(delivers(v, member(Role::Editor), Some(Role::Viewer)));
            assert!(delivers(v, member(Role::Owner), Some(Role::Owner)));
        }
    }

    /// Invalid: lowered below the channel's read role (a member downgrade),
    /// or the channel's read role raised past theirs (a deploy), or no
    /// member, or the channel gone: nothing goes.
    #[test]
    fn narrowed_access_stops_delivery() {
        let v = Visibility::Members;
        assert!(!delivers(v, member(Role::Viewer), Some(Role::Editor)), "an editor lowered to viewer on an editors' channel");
        assert!(!delivers(v, member(Role::Editor), Some(Role::Owner)), "a channel raised to owner");
        assert!(!delivers(v, Standing::default(), Some(Role::Viewer)), "no longer a member");
        for role in ROLES {
            assert!(!delivers(v, member(role), None), "{role:?} on a channel no longer declared");
        }
    }

    /// Invalid: no longer a member of a public fragment, whose floor reads
    /// a public channel, is still sent nothing.
    #[test]
    fn a_public_floor_is_not_a_subscription() {
        let signed = Standing { signed: true, ..Standing::default() };
        assert!(!delivers(Visibility::Public, signed, Some(Role::Public)));
        assert!(!delivers(Visibility::Link, Standing { link: true, ..signed }, Some(Role::Viewer)));
    }

    /// Invalid: an agent beside its person keeps its stored editor role,
    /// but its hold at viewer is what it reads with: an editors' channel
    /// goes to it no more, a viewers' channel still does.
    #[test]
    fn a_held_agent_beside_its_person_reads_with_its_hold() {
        for v in VISIBILITIES {
            assert!(!delivers(v, held_beside(Role::Editor, Role::Viewer), Some(Role::Editor)), "{v:?}");
            assert!(delivers(v, held_beside(Role::Editor, Role::Viewer), Some(Role::Viewer)), "{v:?}");
        }
        // a hold limits an agent beside its person, never its own
        // memberships elsewhere (permit rule 4)
        let alone = Standing { held: Some(Role::Viewer), ..member(Role::Editor) };
        assert!(delivers(Visibility::Members, alone, Some(Role::Editor)));
    }

    /// Every pair, and every hold beside a person: delivered exactly when
    /// the lower of the role and the hold reads the channel now.
    #[test]
    fn delivered_exactly_when_the_effective_role_reads_now() {
        for role in ROLES {
            for read in ROLES {
                assert_eq!(delivers(Visibility::Members, member(role), Some(read)), role >= read, "{role:?} on a channel {read:?} reads");
                for held in [Role::Viewer, AGENT_ROLE_MAX] {
                    let effective = role.min(held);
                    assert_eq!(delivers(Visibility::Members, held_beside(role, held), Some(read)), effective >= read, "{role:?} held at {held:?} on {read:?}");
                }
            }
        }
    }

    /// An agent beside its person, at `role`, on a members' fragment's
    /// channel `read` reads.
    fn beside(role: Role, read: Role) -> Read {
        Read { visibility: Visibility::Members, standing: Standing { beside_person: true, ..member(role) }, channel: Some(read) }
    }

    /// The check, its registry answering `held` (or failing) and `meanwhile`
    /// changing what the fragment holds before it does: a delayed answer
    /// with a request run in between.
    fn checked(first: Option<Read>, held: Result<Option<Role>, &'static str>, meanwhile: impl FnOnce(&mut Option<Read>)) -> (Result<bool, &'static str>, usize) {
        use futures_util::FutureExt;
        let now = std::cell::RefCell::new(first);
        let (reads, asks) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
        let read = || {
            reads.set(reads.get() + 1);
            Ok(*now.borrow())
        };
        let ask = || {
            asks.set(asks.get() + 1);
            meanwhile(&mut now.borrow_mut());
            std::future::ready(held)
        };
        let answer = may_read(read, ask).now_or_never().expect("ready asks answer at once");
        assert!(asks.get() <= 1 && reads.get() <= 2, "one ask, two reads, at most");
        (answer, asks.get())
    }

    /// Goal (FIN-656, the second review): a check of an agent beside its
    /// person decides on what the fragment holds after the registry
    /// answered its hold, never before: valid (unchanged, it reads),
    /// invalid (lowered, its person or itself no longer a member, its
    /// subscription gone, its channel raised or dropped meanwhile: no),
    /// a failed ask (an error, tried again), and one not beside its person
    /// (no ask). Method: a registry whose answer comes after a change.
    #[test]
    fn a_check_decides_on_what_holds_after_the_registry_answered() {
        let unchanged = |_: &mut Option<Read>| {};
        assert_eq!(checked(Some(beside(Role::Editor, Role::Editor)), Ok(Some(Role::Editor)), unchanged), (Ok(true), 1), "unchanged: it reads");
        assert_eq!(checked(Some(beside(Role::Editor, Role::Editor)), Ok(Some(Role::Viewer)), unchanged), (Ok(false), 1), "its hold at viewer caps it");
        let lowered = |r: &mut Option<Read>| r.as_mut().expect("a member").standing.member = Some(Role::Viewer);
        assert_eq!(checked(Some(beside(Role::Editor, Role::Editor)), Ok(Some(Role::Editor)), lowered), (Ok(false), 1), "lowered to viewer while the registry answered");
        let gone = |r: &mut Option<Read>| *r = None;
        assert_eq!(checked(Some(beside(Role::Editor, Role::Editor)), Ok(Some(Role::Editor)), gone), (Ok(false), 1), "removed, or its subscription gone, while the registry answered");
        let raised = |r: &mut Option<Read>| r.as_mut().expect("a member").channel = Some(Role::Owner);
        assert_eq!(checked(Some(beside(Role::Editor, Role::Editor)), Ok(Some(Role::Editor)), raised), (Ok(false), 1), "its channel raised while the registry answered");
        let dropped = |r: &mut Option<Read>| r.as_mut().expect("a member").channel = None;
        assert_eq!(checked(Some(beside(Role::Editor, Role::Editor)), Ok(Some(Role::Editor)), dropped), (Ok(false), 1), "its channel dropped while the registry answered");
        let left = |r: &mut Option<Read>| r.as_mut().expect("a member").standing.beside_person = false;
        assert_eq!(checked(Some(beside(Role::Editor, Role::Editor)), Ok(Some(Role::Viewer)), left), (Ok(true), 1), "its person left meanwhile: its hold caps it no more");
        assert_eq!(checked(Some(beside(Role::Editor, Role::Editor)), Err("the registry did not answer"), unchanged), (Err("the registry did not answer"), 1), "a failed ask fails the check");
        let alone = Read { visibility: Visibility::Members, standing: member(Role::Editor), channel: Some(Role::Editor) };
        assert_eq!(checked(Some(alone), Err("never asked"), unchanged), (Ok(true), 0), "not beside its person: no ask");
        assert_eq!(checked(None, Err("never asked"), unchanged), (Ok(false), 0), "no member: no ask");
    }

    /// Goal (the review at `1ad00089`): the registry is asked only where a
    /// hold could change the answer, an agent beside its person on a
    /// channel its role reads above viewer; on a viewers' channel, or one
    /// its role does not read, it is not asked, so a delivery waits on no
    /// registry call (nor fails with one). Method: every role and channel
    /// pair, a registry that fails if asked.
    #[test]
    fn the_registry_is_asked_only_where_a_hold_could_change_the_answer() {
        let unchanged = |_: &mut Option<Read>| {};
        for role in [Role::Viewer, Role::Editor] {
            for read in ROLES {
                let asked = role >= read && read > Role::Viewer;
                let answer = checked(Some(beside(role, read)), Err("asked"), unchanged);
                match asked {
                    true => assert_eq!(answer, (Err("asked"), 1), "{role:?} on {read:?}: its hold decides"),
                    false => assert_eq!(answer, (Ok(role >= read), 0), "{role:?} on {read:?}: no hold changes it"),
                }
            }
        }
    }

    /// The consumer sends only on the fragment's yes; a no, or a delivery
    /// it cannot ask about, is withheld; no answer is tried again.
    #[test]
    fn the_consumer_sends_only_on_a_yes() {
        assert_eq!(at_send(Some(Asked::Yes)), AtSend::Send);
        assert_eq!(at_send(Some(Asked::No)), AtSend::Withhold, "revoked after it was queued");
        assert_eq!(at_send(None), AtSend::Withhold, "names no subscription");
        assert_eq!(at_send(Some(Asked::Unanswered)), AtSend::Retry);
    }
}
