//! Who pays (docs/ledger.md, "Who pays"; decisions 26, 36, 67 and 68): one
//! rule for every spend, whichever surface it came in by. A spend's cause
//! says whose hand it is in and where; the rule answers whose ledger pays,
//! what it is asked before the spend, the agent its rows name, the payer's
//! own fragment its month's spend counts, and whose cap holds it. No I/O
//! and no clock: the cell asks it at each spend and sends the question and
//! the rows where it says.
//!
//! - A paid call (`Cause::Call`: a model call, an operator key's, an
//!   embedding, a transcription) bills its spender: the person, or an
//!   agent's owner, in an org's fragment too (decision 67). It asks an
//!   agent's turn.
//! - A fragment's own work (`Cause::Work`: a job's AI step, an icon's
//!   making, its index's embeddings) bills its owner, a person or an org,
//!   and names the agent that started it, if one did (an app's step is its
//!   app's, whoever starts it). It asks an AI step: on a person's ledger
//!   the same answer as a turn, and one an org's ledger takes.
//! - Its hosting (`Cause::Hosting`) bills its owner too, and asks a write;
//!   its making (`Cause::Making`), its new owner, asked as a create.
//! - A computer (`Cause::Computer`) bills its owner, a person, and asks a
//!   wake.
//!
//! The cap (decisions 26 and 68): a spend in a fragment is held to its cap
//! unless it is its owner's own hand: the owner, an agent of theirs that
//! acts for no one else, or the fragment's own app by its owner's say. No
//! hand is an org's, its app's neither, so an org's fragment caps everyone.
//! The cap is on the fragment owner's ledger: the payer's own
//! (`Cap::Payers`), or another's, asked whether it is open (`Cap::Owners`).
//!
//! Names are kept as given: a payer is the very string the cell names its
//! ledger by (a person's identity, or `org:<id>`), never spelled again, and
//! two spellings of one identity are one owner (`permit::owner_is`).

use crate::permit::owner_is;

use super::org::ORG_LEDGER_PREFIX;
use super::Spend;

/// Who makes a paid call, and so pays for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spender<'a> {
    /// A principal as itself: a person (no one acts for another in person:
    /// a `for` is an agent's), or a job run's that is no one's identity (an
    /// anonymous visitor's, the fragment's own key).
    Person(&'a str),
    /// An agent, its owner, and whom it acts for when that is someone other
    /// than its owner (a mandate's asker: FIN-720).
    Agent { id: &'a str, owner: &'a str, other: Option<&'a str> },
}

/// Whose hand a fragment's work is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hand<'a> {
    Spender(Spender<'a>),
    /// No one who signed.
    Anyone,
    /// The fragment's own app, by its owner's say (its `Search` capability):
    /// its owner's own hand.
    App,
}

/// The fragment a spend is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Within<'a> {
    pub fragment: &'a str,
    /// Its owner's ledger's name: a person's identity, or `org:<id>`.
    pub owner: &'a str,
}

/// What a spend is, for whom it bills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause<'a> {
    /// A paid call, in the fragment it is spent in, if any.
    Call { by: Spender<'a>, within: Option<Within<'a>> },
    /// A fragment's own work, in whosever hand.
    Work { by: Hand<'a>, within: Within<'a> },
    /// A fragment's hosting: its requests, storage and writes.
    Hosting { owner: &'a str },
    /// A fragment made, or taken on by a move: its hosting from now on,
    /// which its new owner pays (a guest makes none).
    Making { owner: &'a str },
    /// A computer's awake time, storage and disk writes, and its wake.
    Computer { owner: &'a str },
}

/// Whose cap holds a spend (decision 26).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cap {
    /// None: it is in no fragment, or it is its owner's own hand.
    Unheld,
    /// The payer's own fragment's (`Bill::fragment`), on the payer's ledger.
    Payers,
    /// Another owner's fragment's: their ledger is asked whether it is open
    /// to others this month (`fragment_open`).
    Owners { owner: String, fragment: String },
}

/// The rule's answer for one cause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bill {
    /// Whose ledger pays: its name, as given.
    pub payer: String,
    /// What that ledger is asked before it starts (`may_spend`).
    pub spend: Spend,
    /// The agent its rows name, if one spends or started it.
    pub agent: Option<String>,
    /// The payer's own fragment it is spent in: its month's spend counts it.
    pub fragment: Option<String>,
    pub cap: Cap,
}

impl Bill {
    /// The payer's own fragment whose cap its ledger is asked to hold the
    /// spend to (`may_spend`'s `fragment`).
    pub fn capped(&self) -> Option<&str> {
        match self.cap {
            Cap::Payers => self.fragment.as_deref(),
            Cap::Unheld | Cap::Owners { .. } => None,
        }
    }

    /// Another owner, and their fragment, whose ledger is asked whether it
    /// is open to the spend (`fragment_open`).
    pub fn open(&self) -> Option<(&str, &str)> {
        match &self.cap {
            Cap::Owners { owner, fragment } => Some((owner.as_str(), fragment.as_str())),
            Cap::Unheld | Cap::Payers => None,
        }
    }
}

/// Whether a ledger's name is an org's.
pub fn is_org(payer: &str) -> bool {
    payer.starts_with(ORG_LEDGER_PREFIX)
}

/// Who pays for `cause`, and whose cap holds it.
pub fn payer(cause: &Cause<'_>) -> Bill {
    let bill = match *cause {
        Cause::Call { by, within } => {
            let (payer, agent) = match by {
                Spender::Person(person) => (person, None),
                Spender::Agent { id, owner, .. } => (owner, Some(id)),
            };
            assert!(!is_org(payer), "a paid call bills a person, or an agent's owner: never an org (decision 67)");
            billed(payer, Spend::AgentTurn, agent, Hand::Spender(by), within)
        }
        Cause::Work { by, within } => billed(within.owner, Spend::AiStep, agent_of(by), by, Some(within)),
        Cause::Hosting { owner } => Bill { payer: owner.to_string(), spend: Spend::Write, agent: None, fragment: None, cap: Cap::Unheld },
        Cause::Making { owner } => Bill { payer: owner.to_string(), spend: Spend::Create, agent: None, fragment: None, cap: Cap::Unheld },
        Cause::Computer { owner } => {
            assert!(!is_org(owner), "a computer is a person's: it never bills an org (decision 67)");
            Bill { payer: owner.to_string(), spend: Spend::Wake, agent: None, fragment: None, cap: Cap::Unheld }
        }
    };
    if is_org(&bill.payer) {
        assert!(!matches!(bill.spend, Spend::AgentTurn | Spend::Wake), "an org's ledger is asked no agent's turn and no wake (decision 67)");
        assert!(bill.fragment.is_none() || bill.cap == Cap::Payers, "an org's fragment caps everyone (decision 68)");
    }
    match bill.cap {
        Cap::Payers => assert!(bill.fragment.is_some(), "a payer's cap is its own fragment's"),
        Cap::Owners { .. } => assert!(bill.fragment.is_none(), "another owner's fragment is not the payer's"),
        Cap::Unheld => {}
    }
    bill
}

/// The agent a fragment's work names: its hand's, when an agent's.
fn agent_of(by: Hand<'_>) -> Option<&str> {
    match by {
        Hand::Spender(Spender::Agent { id, .. }) => Some(id),
        Hand::Spender(Spender::Person(_)) | Hand::Anyone | Hand::App => None,
    }
}

/// Whether `by` is `owner`'s own hand: the owner, an agent of theirs that
/// acts for no one else, or the fragment's own app. No hand is an org's,
/// its app's neither: an org's fragment caps everyone (decision 68).
fn owners_own(by: Hand<'_>, owner: &str) -> bool {
    match by {
        Hand::Spender(Spender::Person(person)) => owner_is(person, owner),
        Hand::Spender(Spender::Agent { owner: its, other, .. }) => other.is_none() && owner_is(its, owner),
        Hand::Anyone => false,
        Hand::App => !is_org(owner),
    }
}

fn billed(payer: &str, spend: Spend, agent: Option<&str>, by: Hand<'_>, within: Option<Within<'_>>) -> Bill {
    let (fragment, cap) = match within {
        None => (None, Cap::Unheld),
        Some(w) if !owner_is(payer, w.owner) => (None, Cap::Owners { owner: w.owner.to_string(), fragment: w.fragment.to_string() }),
        Some(w) if owners_own(by, w.owner) => (Some(w.fragment.to_string()), Cap::Unheld),
        Some(w) => (Some(w.fragment.to_string()), Cap::Payers),
    };
    Bill { payer: payer.to_string(), spend, agent: agent.map(str::to_string), fragment, cap }
}

#[cfg(test)]
mod tests;
