//! Who owns a fragment, and how it moves (FIN-222; docs/cloudflare-v1.md,
//! decisions 66 to 70). An owner is a person or an org: its `owner` meta
//! row's name, which is the ledger it bills (`ledger::org::Payer`), so one
//! row says both whose it is and who pays.
//!
//! - **An org's admins are its apps' owner** (Paul, 2026-12-16). Whether
//!   someone speaks for an owner is `speaks_for`: they are that person, or
//!   the org's apps are theirs to administer (`admin_of`, the registry's
//!   answer at their request). A fragment reads it as a membership, the
//!   owner's role, so `permit::decide` asks nothing of orgs.
//! - **A move is one owner change, either way** (`may_move`): a person's
//!   app or brain into their org, or an org's to a person. Its owner
//!   offers it, and whoever speaks for the new owner says yes; an offerer
//!   who speaks for the new owner too says it in the same act. Agents,
//!   chats, skills and session archives are a person's own, and never an
//!   org's (`org_may_own`); nor is a connector, its owner's door.

pub use crate::ledger::org::Payer as Owner;
use fragment_proto::FragmentKind;

/// Whether `person` speaks for `owner`: they are that person, or `owner`
/// is the org whose apps they administer (`admin_of`). Who answers a move,
/// and an org's admin acting as its apps' owner.
pub fn speaks_for(owner: &Owner, person: &str, admin_of: Option<&str>) -> bool {
    match owner {
        Owner::Person(id) => crate::permit::owner_is(person, id),
        Owner::Org(org) => admin_of == Some(org.as_str()),
    }
}

/// Whether `admin_of` (the org whose apps someone administers) makes them
/// `owner`'s owner: an org's admin, on one of its apps. A person-owned
/// fragment's owner is its owner's own membership row.
pub fn administers(owner: &Owner, admin_of: Option<&str>) -> bool {
    matches!(owner, Owner::Org(org) if admin_of == Some(org.as_str()))
}

/// Why a move is refused, whatever its offerer may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotMovable {
    /// It is the new owner's already.
    Theirs,
    /// A person's own kind: an agent, a chat, skills or a session archive.
    PersonsOwn(FragmentKind),
    /// A connector: its owner's door (doors.rs), never an org's.
    Connector,
    /// From one person to another: not a move this platform makes.
    PersonToPerson,
    /// From one org to another: a person is in one org (decision 51).
    OrgToOrg,
}

impl NotMovable {
    pub fn message(self) -> String {
        match self {
            NotMovable::Theirs => "it is theirs already".to_string(),
            NotMovable::PersonsOwn(kind) => format!("an org owns apps and brains; a {} stays its person's own", kind.as_str()),
            NotMovable::Connector => "a connector is its owner's door, never an org's".to_string(),
            NotMovable::PersonToPerson => "a person's app moves only into their org".to_string(),
            NotMovable::OrgToOrg => "an org's app moves only to a person".to_string(),
        }
    }
}

/// Whether an org may own a fragment of `kind` (a `connector` or not): an
/// app or a brain. Asked as one moves in, and at each install of an org's,
/// so no deploy makes it a person's kind.
pub fn org_may_own(kind: FragmentKind, connector: bool) -> Result<(), NotMovable> {
    if connector {
        return Err(NotMovable::Connector);
    }
    match kind {
        FragmentKind::App | FragmentKind::Brain => Ok(()),
        // a kind a newer release stored: not known to be an app
        FragmentKind::Chat | FragmentKind::Agent | FragmentKind::Skills | FragmentKind::Sessions | FragmentKind::Other => Err(NotMovable::PersonsOwn(kind)),
    }
}

/// Whether a fragment of `kind` may move from `from` to `to`: a person's
/// into an org, or an org's to a person.
pub fn may_move(from: &Owner, to: &Owner, kind: FragmentKind, connector: bool) -> Result<(), NotMovable> {
    match (from, to) {
        (Owner::Person(a), Owner::Person(b)) if crate::permit::owner_is(a, b) => Err(NotMovable::Theirs),
        (Owner::Org(a), Owner::Org(b)) if a == b => Err(NotMovable::Theirs),
        (Owner::Person(_), Owner::Org(_)) => org_may_own(kind, connector),
        (Owner::Org(_), Owner::Person(_)) => Ok(()),
        (Owner::Person(_), Owner::Person(_)) => Err(NotMovable::PersonToPerson),
        (Owner::Org(_), Owner::Org(_)) => Err(NotMovable::OrgToOrg),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORG: &str = "org-0123456789abcdef";
    const OTHER: &str = "org-fedcba9876543210";

    fn person(n: u8) -> String {
        crate::npub::encode(&format!("{n:02x}").repeat(32))
    }

    /// Valid: a person speaks for themselves, and an org's admin for its
    /// apps; invalid: anyone else, an admin of another org, or no one's.
    #[test]
    fn who_speaks_for_an_owner() {
        let (first, second) = (person(1), person(2));
        let org = Owner::Org(ORG.into());
        assert!(speaks_for(&Owner::Person(first.clone()), &first, None));
        assert!(speaks_for(&Owner::Person(first.clone()), &first, Some(OTHER)), "their org changes nothing of their own");
        assert!(speaks_for(&org, &second, Some(ORG)));
        assert!(administers(&org, Some(ORG)));
        assert!(!speaks_for(&Owner::Person(first.clone()), &second, None));
        assert!(!speaks_for(&org, &second, None), "in no org");
        assert!(!speaks_for(&org, &second, Some(OTHER)), "another org's admin");
        assert!(!administers(&Owner::Person(first.clone()), Some(ORG)), "a person's fragment has no org admins");
        assert!(!administers(&org, Some(OTHER)));
    }

    /// Valid: an app or a brain into an org, and any of an org's to a
    /// person; invalid: a person's own kind or a connector into an org, a
    /// move to who owns it already, person to person, org to org.
    #[test]
    fn what_moves() {
        let (first, second) = (Owner::Person(person(1)), Owner::Person(person(2)));
        let org = Owner::Org(ORG.into());
        for kind in [FragmentKind::App, FragmentKind::Brain] {
            assert_eq!(may_move(&first, &org, kind, false), Ok(()), "{kind:?}");
            assert_eq!(may_move(&org, &first, kind, false), Ok(()), "{kind:?}");
            assert_eq!(org_may_own(kind, false), Ok(()));
        }
        for kind in [FragmentKind::Chat, FragmentKind::Agent, FragmentKind::Skills, FragmentKind::Sessions, FragmentKind::Other] {
            assert_eq!(may_move(&first, &org, kind, false), Err(NotMovable::PersonsOwn(kind)), "{kind:?}");
            assert_eq!(org_may_own(kind, false), Err(NotMovable::PersonsOwn(kind)));
        }
        assert_eq!(may_move(&first, &org, FragmentKind::App, true), Err(NotMovable::Connector));
        assert_eq!(may_move(&first, &first, FragmentKind::App, false), Err(NotMovable::Theirs));
        assert_eq!(may_move(&org, &org, FragmentKind::App, false), Err(NotMovable::Theirs));
        assert_eq!(may_move(&first, &second, FragmentKind::App, false), Err(NotMovable::PersonToPerson));
        assert_eq!(may_move(&org, &Owner::Org(OTHER.into()), FragmentKind::App, false), Err(NotMovable::OrgToOrg));
        assert!(NotMovable::PersonsOwn(FragmentKind::Chat).message().contains("chat stays its person's own"));
    }
}
