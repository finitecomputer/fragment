//! Who owns a fragment, and moving it (FIN-222; docs/cloudflare-v1.md,
//! decisions 66 to 70; docs/api.md, "An app's owner"): a person or an org,
//! and a move from one to the other, which its owner offers and the new
//! owner accepts. The rules are `fragment_core::owner`.

use serde::{Deserialize, Serialize};

use crate::ListedFragment;

/// Who owns a fragment: a person (their npub, and their email where the
/// asker may see it) or an org (its id and name).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OwnerRef {
    Person {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
        email: Option<String>,
    },
    Org {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
        name: Option<String>,
    },
}

impl OwnerRef {
    /// Its id: a person's npub, or an org's id.
    pub fn id(&self) -> &str {
        match self {
            OwnerRef::Person { id, .. } | OwnerRef::Org { id, .. } => id,
        }
    }

    /// How a page names it: an org's name, a person's email, else its id.
    pub fn shown(&self) -> &str {
        match self {
            OwnerRef::Person { email: Some(email), .. } => email,
            OwnerRef::Org { name: Some(name), .. } => name,
            OwnerRef::Person { id, .. } | OwnerRef::Org { id, .. } => id,
        }
    }
}

/// An org's name and id: as a seat's holder sees it (`org::MySeat`), and
/// as an app's owner, or the org its owner could move it into.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct OrgRef {
    pub id: String,
    pub name: String,
}

/// A move waiting on its new owner's yes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Moving {
    pub to: OwnerRef,
    /// Who offered it (an npub): its owner, or one of its org's admins.
    pub by: String,
    pub at: i64,
}

/// `GET /api/f/{name}/owner` (its members): who owns it; to its owner
/// (the person, or an admin of its org), the move waiting, if any, and
/// the org they could move it into.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct AppOwner {
    pub owner: OwnerRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub moving: Option<Moving>,
    /// The asker's own org, when they own it in person and it may move
    /// there (an app or a brain): what "Move to" names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub your_org: Option<OrgRef>,
    /// In place of `your_org`, when their org could not take it now (its
    /// ledger takes nothing new: an org pays from credit of its own):
    /// why, in words, said before anyone presses Move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub cant_move: Option<String>,
}

/// `POST /api/f/{name}/owner` (its owner, in person): offers it to a new
/// owner, its person's own org (`{"kind": "org", "id": "<org id>"}`) or,
/// an org's, a person by their email (`{"kind": "person", "email": "…"}`).
/// An offerer who speaks for the new owner too (an admin of that org, or
/// that person) moves it at once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MoveTo {
    Org { id: String },
    Person { email: String },
}

/// A move waiting on someone: on them, or on an org whose apps they
/// administer (`GET /api/moves`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct MoveWaiting {
    /// Names just this offer, even after another move of the same app.
    pub id: String,
    pub fragment: String,
    /// Its title as it was offered.
    pub title: String,
    pub from: OwnerRef,
    pub to: OwnerRef,
    /// Who offered it (an npub), and their email.
    pub by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub by_email: Option<String>,
    pub at: i64,
}

/// `GET /api/moves`: the moves waiting on the signer's yes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MovesWaiting {
    pub moves: Vec<MoveWaiting>,
}

/// `POST /api/moves/{id}/accept` or `…/decline`: its owner now on a
/// yes, none on a no.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct MoveAnswered {
    pub fragment: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub owner: Option<OwnerRef>,
}

/// `GET /api/org/apps` (its admins): the apps their org owns, a row each,
/// its role `owner`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OrgApps {
    pub org: OrgRef,
    pub apps: Vec<ListedFragment>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A move's body is one of its two shapes, and nothing else.
    #[test]
    fn a_move_names_one_new_owner() {
        assert_eq!(serde_json::from_str::<MoveTo>(r#"{"kind":"org","id":"org-0123456789abcdef"}"#).unwrap(), MoveTo::Org { id: "org-0123456789abcdef".into() });
        assert_eq!(serde_json::from_str::<MoveTo>(r#"{"kind":"person","email":"a@b.test"}"#).unwrap(), MoveTo::Person { email: "a@b.test".into() });
        for bad in [r#"{}"#, r#"{"kind":"org","id":"x","email":"a@b.test"}"#, r#"{"kind":"person","id":"npub1x"}"#, r#"{"org":"x"}"#, r#""org""#] {
            assert!(serde_json::from_str::<MoveTo>(bad).is_err(), "{bad}");
        }
        let org = OwnerRef::Org { id: "org-0123456789abcdef".into(), name: Some("Acme".into()) };
        assert_eq!(serde_json::to_value(&org).unwrap(), serde_json::json!({ "kind": "org", "id": "org-0123456789abcdef", "name": "Acme" }));
        assert_eq!((org.id(), org.shown()), ("org-0123456789abcdef", "Acme"));
    }
}
