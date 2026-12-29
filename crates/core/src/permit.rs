//! Who may do what: the one place that decides permission (docs/api.md,
//! Principals and access; FIN-615, "Who acts for whom: One Right Way").
//! It is pure: no storage, no clock, no network. A caller reads what it
//! knows of a request once (`Facts`) and asks `decide`, whose `Verdict`
//! carries its reason; the caller only says it in its own wire's words.
//!
//! `decide`'s rules, in the order they apply:
//!
//! 1. **A caller's own role.** Their membership role if they have one.
//!    Otherwise the fragment's visibility gives it: a public fragment
//!    gives everyone the `public` floor, and a share link (on a `link` or
//!    `public` fragment) counts as a viewer. A `members` fragment gives
//!    non-members nothing.
//! 2. **An agent's owner reads what the agent reads** (FIN-11): a person
//!    who owns an agent member reads the fragment as a viewer, and never
//!    acts through it (no operations, nothing a membership would let them
//!    change).
//! 3. **An agent acts for its owner, capped** (decision R17): a request an
//!    agent signs `for=<its owner>` (no one else: `may_act_for`; its
//!    egress, while no one else's turn is open: `mandate::signs`) acts with
//!    the lower of that identity's role and a cap. The cap is the agent's
//!    own role (its membership, or the visibility floor), or, on a
//!    fragment its owner belongs to, the owner's role; never more than
//!    `editor`. The owner's part is the owner's own role capped at
//!    `editor`, not `editor` outright: an agent never reaches further than
//!    its owner could, so a key that signs `for` someone else gains nothing
//!    its owner does not hold. **Where its owner is not in**, and it is,
//!    a request it signs for its owner is its own: it acts as itself, with
//!    its own membership, under its own name (`acts_as_itself`; FIN-615,
//!    Paul, 2026-11-21: "something that should OBVIOUSLY work is if ben is
//!    talking to my agent and he asks it to do something with a fragment
//!    he's shared as an editor on"). An app is never told its owner with a
//!    role its owner does not hold. The same key reaches that much signing
//!    as itself, so this reaches no further. This is for a bare `for`
//!    alone: a request that proves who asked (a mandate) acts for that
//!    asker, its owner or anyone else, held to their own role, and an
//!    asker other than its owner reaches nothing of its owner's but the
//!    place's lend (FIN-720; `mandate::Lend`).
//! 4. **A hold** (decision 36): an agent its owner holds below them acts
//!    with at most its hold with its owner's access, whomever it acts for,
//!    and as itself where its person is a guest (decision 64: the whole
//!    entity is secured); never in its own memberships elsewhere (its
//!    chats), where it answers and records its turns. Its other, a share
//!    marked "people only" that lent the member's agents nothing, went on
//!    2026-10-13 (Paul: "Giving a person access should imply giving their
//!    agent access. It's basically 'giving all the pubkeys under the
//!    umbrella of this email' access"): a member's agents reach what the
//!    member does, capped as above.
//! 5. **A connector is its owner's alone to edit**: everyone else, their
//!    own agent acting for them included, is at most a viewer there. Its
//!    one exception: the agent it is an open door of, acting as itself,
//!    uploads the files its replies there carry (`Action::Upload`), which
//!    its door sends on; it is a viewer there for everything else.
//! 6. **The repo is its members'** (`Action::Repo`): its whole history,
//!    whatever the visibility; no floor, share link or agent of theirs
//!    that is a member lends it.
//! 7. **Short of the role**, an anonymous caller is told to sign in (401)
//!    and a signed one is refused (403).
//! 8. **A dangerous action an agent asks for someone** (`Action::Dangerous`),
//!    unheld, asks the fragment's owner to confirm it (`Ask::Confirm`): the
//!    asker, when they own it, else the agent's own owner, when the asker
//!    is in it too. Anyone else's fragment is its owner's alone: refused,
//!    as rule 7.
//!
//! Some control routes need more than a role (`reserved`). Sharing
//! (members, invites, visibility, the links) is the owner's, and, since
//! Paul's "yes, your agent can share on your behalf" (2026-10-04), their
//! own agent's acting for them: an agent that acts for its own owner, held
//! at nothing below them, shares a fragment its owner owns as its owner
//! would (`agent_shares`), under the same role rules (it never makes
//! anyone owner, itself included). For anyone else, as itself, held, or on
//! a fragment its owner only edits or views, it shares nothing. What an
//! agent shares is recorded as the agent's, for its owner, so its owner
//! sees it did.
//!
//! **A deployment may share nothing beyond its members** (`Shareable`, a
//! private home's): `decide` is asked with the visibility it serves, never
//! wider than it allows, and a visibility it does not allow is never set.
//!
//! **A question is answered only by whom it asks** (`may_answer`). A
//! record whose body names whom it `asks` is a question (a card: an agent
//! asking its owner to confirm), and a record whose `answers` names it is
//! its answer, taken only as that identity's own post: never an agent's
//! for its owner, so an agent never answers its own card. The cell checks
//! it as it takes a post (docs/api.md, "Questions and answers"); app code
//! and the platform's own records answer nothing. Invites and offers are
//! asked on the person's own routes (registry/invites.rs, offers.rs).
//!
//! **One ask** (FIN-615). Where a call is not refused but needs someone's
//! yes, it asks them on one card (`Ask`), in the chat it was asked in:
//!
//! - **A dangerous action** (`Action::Dangerous`: deleting the fragment,
//!   setting its money cap) an agent asks for someone is its owner's to
//!   confirm, every time, never remembered (Paul, 2026-11-21: "I want my
//!   agent to be able to delete fragments, it should just pop open an
//!   approval card for that. just like it has me confirm when I do it
//!   myself in the UI"): the asker's, when they own it, else the agent's
//!   own owner's (`decide`'s rule 8). Its Confirm is the owner's own
//!   request, in person; the agent never holds the right.
//! - **Someone else's ask needs what its place doesn't lend** (`may_use`):
//!   asked of the agent's owner, who answers Allow once (the asker's next
//!   request there), Always here (the place's lend) or No.
//!
//! **What may be used of a person's** (`may_use`, FIN-1277). `decide`
//! says what role a caller has on a fragment; `may_use` says whether a use
//! of a person's things goes: what they lent, or their own reach. Its
//! rule is the person's, so no one is surprised (Paul, 2026-12-15: "if I
//! build an app that has a token my agent doesn't have, but my agent has
//! access to the app, my agent can use the app"):
//!
//! - **Their app holds what they lent it** (a Vault key bound to its life,
//!   docs/secrets.md; a call grant, `job.invoke`), for everyone its owner
//!   shares it with, through its own operations: its runs, whoever's ask
//!   started them, its triggers' too. Who may start a run is `decide`'s.
//!   Its bound: a person's app, members only (a key is reach: no link
//!   opens it, reach.rs), never a connector that runs other code now.
//! - **Their agent holds what they granted it** (their credit for paid
//!   tools, their accounts and keys), narrowed to what they named
//!   (decision 44: its specialization, not a wall). On someone else's ask
//!   it uses of theirs only what that ask's place lends (FIN-720), and asks
//!   them on a card for the rest: their choice, made once where they lend.
//! - **Their reach, lent to nothing** (their other apps, read as them:
//!   `job.read`), goes through it only while it is theirs alone: no one
//!   else in it, its code never written at anyone else's ask, and the run
//!   theirs in person. Acting as them is not a lend: it lends nothing to
//!   the people it is shared with, nor to code they wrote.
//!
//! **What stays outside** (FIN-1277). `decide` gives a caller's role on a
//! fragment, and `owner_is` says whose a thing is. These answer other
//! questions, and stay where they are:
//!
//! - Comparing a role `decide` gave (`role >= read`): ordering, not a
//!   second decision.
//! - A membership (only a member subscribes; decision 48's emails): a fact
//!   `decide` reads, not a role it gives.
//! - Who pays: One Pipe's (cell/src/pipe.rs).
//! - Which kind of signer a route takes (a person's, an agent's): the
//!   route's shape, said at its door.
//! - Orgs, seats, billing, operators and wipes: `org`, `governance`,
//!   `wipe` and `registry`, with `operator`, `org_admin` and `guest` here.
//! - A fragment's shape (an agent's fragment is never shared, a chat keeps
//!   its lead agent): invariants, not who may.
//! - Transport and credentials (Origin checks, egress allowlists, sign-in),
//!   and the facts `decide` reads (`mandate`, a life).

use fragment_proto::ledger::{Plan, SeatState};
use crate::owner::Owner;
use fragment_proto::{valid_channel_name, Author, FragmentKind, IdentityKind, Lend, Member, Role, Visibility};
use serde_json::Value;

/// What `decide` decides over: the fragment's visibility, what the caller
/// brings to it, and what they would do. Read once per request, by the
/// caller, from rows it already holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    pub visibility: Visibility,
    pub standing: Standing,
    pub action: Action,
}

/// What a caller would do, and the weakest role that may.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Read: a page, a file, a query, a channel's records. An agent's
    /// owner reads what the agent reads (rule 2).
    Read(Role),
    /// Act: a mutation, a job, a post. It takes a standing of one's own.
    Act(Role),
    /// Its repo, through a storage token: its whole git history, not only
    /// main's files. It is read first, as `Read`, then decided by
    /// memberships alone (rule 6).
    Repo(Role),
    /// Upload a blob: a file one of its records will carry (`PUT
    /// …/blobs/<sha256>`), an editor's act; on a connector, its bound
    /// agent's too (rule 5's exception).
    Upload,
    /// Something dangerous: its owner's, and an agent's asks its owner to
    /// confirm it (rule 8).
    Dangerous(Danger),
}

impl Action {
    fn needs(self) -> Role {
        match self {
            Action::Read(role) | Action::Act(role) | Action::Repo(role) => role,
            Action::Upload => Role::Editor,
            Action::Dangerous(_) => Role::Owner,
        }
    }
}

/// What is dangerous to a fragment (docs/ledger.md for its cap).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Danger {
    /// Deleting it (`DELETE /api/f/<name>`).
    Delete,
    /// Setting its monthly cap (`PUT /api/f/<name>/cap`).
    Cap,
}

/// What a caller brings to a fragment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Standing {
    /// Their own membership.
    pub member: Option<Role>,
    /// They own an agent that is a member.
    pub owns_member_agent: bool,
    /// They hold the share link.
    pub link: bool,
    /// The request is signed (or has a session).
    pub signed: bool,
    /// An agent acts for the caller this standing describes (its asker):
    /// what caps it. `None`: the caller acts as themselves.
    pub cap: Option<Cap>,
    /// The caller is an agent held below its owner (decision 36): the most
    /// it acts with wherever a hold applies (rule 4).
    pub held: Option<Role>,
    /// The caller is an agent acting as itself, and its person is a member
    /// here who is not the owner (decision 64: the whole entity is
    /// secured), so its hold caps its own membership too.
    pub beside_person: bool,
    /// The fragment is a connector: its owner's alone to edit (rule 5).
    pub connector: bool,
    /// The caller is the fragment's owner, a person signing as themselves.
    pub owner_in_person: bool,
    /// The caller is the agent this connector is an open door of, signing
    /// as itself (rule 5's exception).
    pub door_agent: bool,
}

impl Standing {
    /// A role decided earlier and kept, as a membership is held: a live
    /// socket's, from when it connected (it reopens when its role changes).
    /// On a `members` fragment nothing else lends it more.
    pub fn kept(role: Role) -> Standing {
        Standing { member: Some(role), signed: true, ..Standing::default() }
    }
}

/// What an agent acting for someone brings to a fragment (decision R17).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cap {
    /// The agent's own membership.
    pub agent: Option<Role>,
    /// Its owner's membership.
    pub owner: Option<Role>,
}

/// `decide`'s answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Verdict {
    /// Allowed, with the role the caller acts with.
    Allow(Role),
    /// Allowed once whom it names says yes.
    Ask(Ask),
    /// Refused, and why.
    Refuse(Refusal),
}

/// Whom a call asks, and for what: one card, in the chat it was asked in
/// (docs/api.md, "One ask"). The grant and device rules will add theirs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// Someone else's ask needs what its place does not lend (`may_use`):
    /// asked of the agent's owner.
    Lend(Lent),
    /// A dangerous action, asked of `of` each time (rule 8).
    Confirm { danger: Danger, of: Whom },
}

/// What of its owner's an agent's call uses on someone else's ask, as a
/// place's lend keeps it (`fragment_proto::Lend`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lent {
    /// Their credit, for paid tools.
    Spend,
    /// Their accounts and keys.
    Accounts,
}

/// Whom a confirm asks: the agent's asker, or its own owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whom {
    Asker,
    AgentsOwner,
}

/// An answer to an `Ask`, as its card's option names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// The asker's next request there, all its calls, then gone.
    Once,
    /// Written in the place's lend: the same facts are not asked again.
    Always,
    No,
    /// A confirm's: its owner did it, in person.
    Yes,
}

impl Ask {
    /// What a card names it (`what`).
    pub fn what(self) -> &'static str {
        match self {
            Ask::Lend(Lent::Spend) => "spend",
            Ask::Lend(Lent::Accounts) => "accounts",
            Ask::Confirm { danger: Danger::Delete, .. } => "delete",
            Ask::Confirm { danger: Danger::Cap, .. } => "cap",
        }
    }

    /// The answers it takes: a lend's three, a confirm's two (never
    /// remembered, so no "always").
    pub fn answers(self) -> &'static [Answer] {
        answers_of(self.what()).expect("what an ask names takes answers")
    }
}

/// The answers a card asking `what` (`Ask::what`) takes, or `None` for a
/// `what` no ask names.
pub fn answers_of(what: &str) -> Option<&'static [Answer]> {
    match what {
        "spend" | "accounts" => Some(&[Answer::Once, Answer::Always, Answer::No]),
        "delete" | "cap" => Some(&[Answer::Yes, Answer::No]),
        _ => None,
    }
}

/// An answer to the platform's card asking `what` (docs/api.md, "One
/// ask"): `{kind: "ask_answer", option, answers}` alone, `option` one it
/// takes. Never words, nor a message: a bridge starts no turn on it, so an
/// answer resumes nothing and never wakes an agent on its answerer's
/// authority. What is wrong with any other.
pub fn ask_answer(body: &Value, what: &str) -> Result<Answer, &'static str> {
    let shape = "is {kind: \"ask_answer\", option, answers} alone";
    let o = body.as_object().filter(|o| o.len() == 3 && o.contains_key("answers")).ok_or(shape)?;
    if o.get("kind").and_then(Value::as_str) != Some("ask_answer") {
        return Err(shape);
    }
    let option = o.get("option").and_then(Value::as_str).ok_or(shape)?;
    answers_of(what).and_then(|a| a.iter().copied().find(|a| a.as_str() == option)).ok_or("names one of its card's options")
}

impl Lent {
    /// The lent thing a card names (`what`), or `None` for a confirm's.
    pub fn of_what(what: &str) -> Option<Lent> {
        match what {
            "spend" => Some(Lent::Spend),
            "accounts" => Some(Lent::Accounts),
            _ => None,
        }
    }

    /// Whether `lend` lends it.
    pub fn in_lend(self, lend: Lend) -> bool {
        match self {
            Lent::Spend => lend.spend,
            Lent::Accounts => lend.accounts,
        }
    }

    /// `lend` with it lent too.
    pub fn added_to(self, lend: Lend) -> Lend {
        match self {
            Lent::Spend => Lend { spend: true, ..lend },
            Lent::Accounts => Lend { accounts: true, ..lend },
        }
    }
}

impl Answer {
    pub fn as_str(self) -> &'static str {
        match self {
            Answer::Once => "once",
            Answer::Always => "always",
            Answer::No => "no",
            Answer::Yes => "yes",
        }
    }

    /// The answer an option names, if `ask` takes it.
    pub fn of(option: &str, ask: Ask) -> Option<Answer> {
        ask.answers().iter().copied().find(|a| a.as_str() == option)
    }
}

/// Whether someone else's ask may use `needs` of its agent's owner's,
/// where its places lend `lend` now: `None` lent, else what it asks the
/// owner (FIN-720): `may_use`'s, for an agent.
fn lend_asks(lend: Lend, needs: Lent) -> Option<Ask> {
    (!needs.in_lend(lend)).then_some(Ask::Lend(needs))
}

/// Why `decide` refused, as one refusal says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal {
    /// The weakest role that may.
    pub needs: Role,
    pub why: Why,
    /// Anonymous and short of the role: signing in could help (401).
    /// Otherwise the caller is signed and still short of it (403).
    pub sign_in: bool,
}

/// What a refused caller lacks, most specific first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// An agent acting for someone, short of what its cap allows (rule 3).
    Capped,
    /// They read it through their agent's membership, and acting needs a
    /// standing of their own (rule 2).
    ThroughAgent,
    /// A `link` fragment, opened without its share link.
    NoLink,
    /// A `members` fragment, and they are not one.
    MembersOnly,
    /// Their role is below the one it needs.
    Short,
    /// Its repo is its members' alone, and they read it otherwise (rule 6).
    RepoIsMembers,
}

impl Refusal {
    /// How the caller is told.
    pub fn message(self) -> String {
        let needs = self.needs.as_str();
        let why = match self.why {
            Why::Capped => format!("this needs the {needs} role: an agent acts with the lower of its asker's role and its own (or its owner's), at most editor"),
            Why::ThroughAgent => "you read this fragment through your agent's membership; acting here needs your own".to_string(),
            Why::NoLink => "this fragment is shared by link: open it with its share link (?view=)".to_string(),
            Why::MembersOnly => "this fragment is for its members only".to_string(),
            Why::Short => format!("this needs the {needs} role"),
            Why::RepoIsMembers => "a storage token reads the repo's whole history, so it is its members' alone: reading it through your agent's membership lends none".to_string(),
        };
        match self.sign_in {
            true => format!("{why}; sign in or sign the request"),
            false => why,
        }
    }
}

/// Whether the caller may do `facts.action`, with the role they act with
/// or why not: the rules of the module doc, in their order.
pub fn decide(facts: &Facts) -> Verdict {
    let Facts { visibility, standing, action } = *facts;
    let needs = action.needs();
    // rule 5's one exception: a connector's bound agent, as itself and a
    // member there, uploads the files its replies there carry
    let door_upload = action == Action::Upload && standing.connector && standing.door_agent && standing.cap.is_none() && standing.signed && standing.member.is_some();
    if door_upload {
        return Verdict::Allow(Role::Editor);
    }
    // rule 8: an agent's dangerous ask for someone is its owner's to
    // confirm, unheld: the asker's when they own it, else its owner's
    // when the asker is in it too (what they cannot open, they never
    // have an agent ask about)
    if let (Action::Dangerous(danger), Some(cap), None) = (action, standing.cap, standing.held) {
        let of = match (standing.member, cap.owner) {
            (Some(Role::Owner), _) => Some(Whom::Asker),
            (Some(_), Some(Role::Owner)) => Some(Whom::AgentsOwner),
            _ => None,
        };
        if let Some(of) = of {
            return Verdict::Ask(Ask::Confirm { danger, of });
        }
    }
    let purpose = match action {
        Action::Read(_) | Action::Repo(_) => Purpose::Read,
        Action::Act(_) | Action::Upload | Action::Dangerous(_) => Purpose::Act,
    };
    let role = match effective_role(visibility, standing, purpose) {
        Some(role) if role >= needs => role,
        _ => return Verdict::Refuse(Refusal { needs, why: short(facts, purpose), sign_in: !standing.signed }),
    };
    let Action::Repo(_) = action else { return Verdict::Allow(role) };
    // what a visibility floor, a share link or an agent of theirs that is a
    // member gave the read above, the repo never does
    let members = Standing { link: false, owns_member_agent: false, ..standing };
    match effective_role(Visibility::Members, members, Purpose::Read) {
        Some(repo) if repo >= needs => {
            assert!(repo <= role, "memberships alone lend no more than the read");
            Verdict::Allow(repo)
        }
        _ => Verdict::Refuse(Refusal { needs, why: Why::RepoIsMembers, sign_in: false }),
    }
}

/// What a caller short of the role lacks, most specific first.
fn short(facts: &Facts, purpose: Purpose) -> Why {
    let Facts { visibility, standing, action } = *facts;
    if standing.cap.is_some() {
        return Why::Capped;
    }
    if standing.owns_member_agent && purpose == Purpose::Act {
        return Why::ThroughAgent;
    }
    match (action.needs(), visibility) {
        (Role::Public, Visibility::Link) => Why::NoLink,
        (Role::Public, Visibility::Members) => Why::MembersOnly,
        _ => Why::Short,
    }
}

/// Whether the caller reads or acts: an owner's view through their agent
/// counts only for reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Read,
    Act,
}

/// The role a caller acts with, or `None` when they cannot see the fragment.
/// An agent acting for them (`standing.cap`) acts with the lower of that
/// and its cap, and of its hold: a hold limits what an agent does with its
/// owner's access (decision 36; Paul, 2026-10-05), never its own
/// memberships, so an agent held at viewer still answers in the chats it is
/// a member of, recording its turns there.
fn effective_role(visibility: Visibility, standing: Standing, purpose: Purpose) -> Option<Role> {
    // a hold is set below its owner (registry.rs), never at the `public`
    // floor: a held agent's floor is the floor anyone has
    assert!(standing.held.is_none_or(|h| h > Role::Public && h <= AGENT_ROLE_MAX), "a hold is viewer or editor");
    let own = own_role(visibility, standing, purpose);
    // `None` is below every role: nothing on either side is nothing
    let role = match standing.cap {
        None => own,
        Some(cap) => own.min(cap_role(visibility, cap, standing.link)),
    };
    // rule 4: with its owner's access, and as itself where its person is a
    // guest; never its own memberships elsewhere (its chats, its own agent
    // fragment), where it answers and records its turns
    let held = match (standing.cap, standing.beside_person) {
        (Some(_), _) | (None, true) => standing.held,
        (None, false) => None,
    };
    let role = match held {
        Some(held) => role.map(|r| r.min(held)),
        None => role,
    };
    // rule 5: everyone but its owner, in person, is at most a viewer there
    match standing.connector && !standing.owner_in_person {
        true => role.map(|r| r.min(Role::Viewer)),
        false => role,
    }
}

fn own_role(visibility: Visibility, standing: Standing, purpose: Purpose) -> Option<Role> {
    if standing.member.is_some() {
        return standing.member;
    }
    let floor = match visibility {
        Visibility::Members => None,
        Visibility::Link => standing.link.then_some(Role::Viewer),
        Visibility::Public => Some(if standing.link { Role::Viewer } else { Role::Public }),
    };
    if purpose == Purpose::Read && standing.owns_member_agent {
        return floor.max(Some(Role::Viewer));
    }
    floor
}

/// The role a cap allows: the agent's own (its membership, or the floor
/// anyone has) or its owner's membership, whichever is higher, and never
/// above `AGENT_ROLE_MAX`.
fn cap_role(visibility: Visibility, cap: Cap, link: bool) -> Option<Role> {
    let agent = own_role(visibility, Standing { member: cap.agent, link, signed: true, ..Standing::default() }, Purpose::Act);
    agent.max(cap.owner).map(|r| r.min(AGENT_ROLE_MAX))
}

/// The role an agent acting for someone holds in a fragment it lists for
/// them, from the memberships alone (the asker's, its own, and its
/// owner's) and its hold (`held`, as a call's standing carries it); `None`
/// leaves the fragment out. A call decides again, with the fragment's
/// visibility.
pub fn listed_role(asker: Option<Role>, cap: Cap, held: Option<Role>) -> Option<Role> {
    let standing = Standing { member: asker, signed: true, cap: Some(cap), held, ..Standing::default() };
    // every role is at least `public`: what it acts with at all lists it
    match decide(&Facts { visibility: Visibility::Members, standing, action: Action::Act(Role::Public) }) {
        Verdict::Allow(role) => Some(role),
        // only what is dangerous asks, and listing is not
        Verdict::Ask(_) | Verdict::Refuse(_) => None,
    }
}

/// The highest role an agent ever acts with: owning is never its. Sharing
/// for its owner (`agent_shares`) is its owner's authority lent on the
/// sharing routes alone, not a role it holds anywhere else.
pub const AGENT_ROLE_MAX: Role = Role::Editor;
// an agent's role never reaches the role sharing needs: only the lent
// authority shares, and only where `agent_shares` lends it
const _: () = assert!((AGENT_ROLE_MAX as u8) < (Role::Owner as u8));

/// What an agent's owner is told of it in a chat with other people, the
/// one warning of sharing it (FIN-896): in the share sheet's card for it,
/// and after the CLI's invite to a chat it is in. Whoever is in a chat can
/// ask the agents in it, and in its owner's chat it does what they ask
/// for its owner, as if they had asked (`mandate::told_as`). Decided
/// 2026-10-24: only on a chat, and short; 2026-12-02: "one warning of the
/// risks… then let it rip".
pub fn asked_here(agent: &str) -> String {
    format!("Anyone here can ask {agent} to do anything you can, and see what it finds.")
}

/// Whether whoever a fragment's owner lets in can ask an agent of theirs:
/// it is a chat, and one of the owner's agents is in it (a chat's own agent
/// is its owner's). Where it is, inviting someone says so (`asked_here`);
/// an app or a doc an agent of theirs is in never does, as no agent hears
/// it.
pub fn talks_to_owners_agent(kind: FragmentKind, members: &[Member]) -> bool {
    if kind != FragmentKind::Chat {
        return false;
    }
    let Some(owner) = members.iter().find(|m| m.role == Role::Owner) else { return false };
    members.iter().any(|m| m.kind == Some(IdentityKind::Agent) && m.owner.as_deref() == Some(owner.principal.as_str()))
}

/// What a control request needs beyond a role (`reserved`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reserved {
    /// Sharing: adding, changing, or removing members (but not leaving),
    /// invites, visibility, rotating links, and claiming an app address. The owner's, and their
    /// own agent's acting for them (`agent_shares`; Paul, 2026-10-04).
    Sharing,
}

/// What a control API request (`method`, and its path under
/// `/api/f/<name>`) reserves, or `None` when a role alone decides it. A
/// member leaving (`DELETE members/me`) reserves nothing, nor does what is
/// dangerous (deleting, the cap): its fragment decides that (rule 8). The
/// router asks this of its undecoded path; the fragment's handlers decide
/// again on their own, so a path spelled otherwise (`%69nvites`) gains
/// nothing.
pub fn reserved(method: &str, rest: &[&str]) -> Option<Reserved> {
    match (method, rest) {
        ("PUT", ["address"]) => Some(Reserved::Sharing),
        ("PUT", ["members", _]) => Some(Reserved::Sharing),
        ("DELETE", ["members", "me"]) => None,
        ("DELETE", ["members", _]) => Some(Reserved::Sharing),
        (_, ["invites", ..]) => Some(Reserved::Sharing),
        ("PUT", ["visibility"]) => Some(Reserved::Sharing),
        ("POST", ["rotate"]) => Some(Reserved::Sharing),
        _ => None,
    }
}

/// An agent on a reserved route, as who it is says: what the router knows
/// of it from the registry, before any fragment is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sharer {
    /// It acts for its own owner (`for=<its owner>`): not as itself, and
    /// not for anyone else.
    pub for_owner: bool,
    /// Its owner holds it below them (decision 36): the most it acts with.
    pub held: Option<Role>,
}

impl Sharer {
    /// An agent as who it is says (`owner`, whom it names in `for`, its
    /// hold): it acts for its own owner when it names them. The router
    /// honors no other `for` (`may_act_for`).
    pub fn of(owner: Option<&str>, named: Option<&str>, held: Option<Role>) -> Sharer {
        Sharer { for_owner: owner.is_some() && named == owner, held }
    }
}

/// Why an agent's request on a reserved route carries no owner's
/// authority (403).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareRefusal {
    /// It acts as itself, or for someone other than its owner.
    NotForOwner,
    /// Its owner holds it below them, and sharing is above every hold.
    Held,
    /// Its owner does not own the fragment: their own role there caps it,
    /// and only an owner shares.
    NotOwner,
}

impl ShareRefusal {
    pub fn message(self) -> &'static str {
        match self {
            ShareRefusal::NotForOwner => "an agent shares only acting for its own owner (`for=<its owner>`), never as itself or for anyone else",
            ShareRefusal::Held => "an agent its owner holds below them shares nothing",
            ShareRefusal::NotOwner => "an agent shares only what its owner owns",
        }
    }
}

/// The half of `agent_shares` that who the agent is decides (the router
/// asks it): whether its request on a reserved route may go on to the
/// fragment, which decides the rest from its owner's share there.
pub fn agent_may_ask(reserved: Reserved, sharer: Sharer) -> Result<(), ShareRefusal> {
    match reserved {
        Reserved::Sharing => {
            if !sharer.for_owner {
                return Err(ShareRefusal::NotForOwner);
            }
            match sharer.held {
                // a hold is at most `AGENT_ROLE_MAX`, below the owner's role
                // sharing needs: a held agent shares nothing above its hold
                Some(held) if held < Role::Owner => Err(ShareRefusal::Held),
                Some(_) | None => Ok(()),
            }
        }
    }
}

/// Whether an agent shares a fragment with its owner's authority (Paul,
/// 2026-10-04: "your agent can share on your behalf"), and the role it
/// shares with: `owner`, when it acts for its own owner, its owner holds it
/// at nothing below them, and its owner (whose membership is `owner`) owns
/// the fragment. The role rules still apply to what it does
/// (`refuse_set_role`, `refuse_remove`): it never makes anyone owner.
/// Anywhere else its owner's own role caps it, as `decide` has it.
pub fn agent_shares(sharer: Sharer, owner: Option<Role>) -> Result<Role, ShareRefusal> {
    agent_may_ask(Reserved::Sharing, sharer)?;
    if owner != Some(Role::Owner) {
        return Err(ShareRefusal::NotOwner);
    }
    Ok(Role::Owner)
}

/// Why a request may not name `for` whom it names (403).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForRefusal {
    /// A person, or an agent with no owner: it acts as itself.
    NotAnAgent,
    /// An agent naming someone other than its own owner.
    NotItsOwner,
}

impl ForRefusal {
    pub fn message(self) -> &'static str {
        match self {
            ForRefusal::NotAnAgent => "only an agent acts for someone (`for`); a person acts as themselves",
            ForRefusal::NotItsOwner => "an agent acts only for its own owner (`for=<its owner>`)",
        }
    }
}

/// Whom a request signed by an identity of `kind`, owned by `owner`, may
/// name in `for`: an agent its own owner, and no one else. An app is told
/// the named identity as `call.principal` and keys "who did it" on it
/// (cli/GUIDE.md, "Who did it"). An agent's computer names its owner to
/// say a call is their work; its egress honors that only while no one
/// else's turn is open, and names them itself where a route takes `for`
/// (`mandate::signs`). Anyone else's ask is their mandate's.
pub fn may_act_for(kind: IdentityKind, owner: Option<&str>, named: &str) -> Result<(), ForRefusal> {
    match (kind, owner) {
        (IdentityKind::Agent, Some(owner)) if owner == named => Ok(()),
        (IdentityKind::Agent, Some(_)) => Err(ForRefusal::NotItsOwner),
        _ => Err(ForRefusal::NotAnAgent),
    }
}

/// Whether a request an agent signs `for` its own owner is the agent's own
/// on a fragment (rule 3, where its owner is not in), from their two
/// memberships there: where its owner holds none and the agent holds one,
/// that membership is all the request brings, so it acts as itself, under
/// its own name. Its owner's other standing there (reading through it, a
/// share link, a visibility floor) is not the agent's to act with. An
/// agent owning a fragment never does: owning is never an agent's
/// (`AGENT_ROLE_MAX`), so that stays its owner's request.
pub fn acts_as_itself(owner: Option<Role>, agent: Option<Role>) -> bool {
    owner.is_none() && agent.is_some_and(|role| role <= AGENT_ROLE_MAX)
}

/// Whether `who` is `owner`: the one owner test (FIN-1277), of a fragment,
/// an agent or a computer. A principal is spelled as an identity's npub or
/// as the 64 hex of the key it was made with (`npub`), so each is compared
/// as `npub::display` writes it. It says whose a thing is; the role anyone
/// acts with is `decide`'s.
pub fn owner_is(who: &str, owner: &str) -> bool {
    crate::npub::display(who) == crate::npub::display(owner)
}

/// The question a record answers, as its body names it (docs/api.md,
/// "Questions and answers"): `answers`, the question's own record in the
/// same fragment. A question is a record whose body names whom it `asks`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answers {
    pub channel: String,
    pub seq: i64,
}

/// `body`'s question, if it answers one: its `answers` names a `seq`. An
/// `answers` naming none (a quiz's own answers) is its app's own field.
/// What is wrong with one that names a `seq` but is not `{channel, seq}`.
pub fn answers(body: &Value) -> Option<Result<Answers, &'static str>> {
    let named = body.get("answers")?.as_object().filter(|o| o.contains_key("seq"))?;
    let read = || -> Result<Answers, &'static str> {
        let channel = named.get("channel").and_then(Value::as_str).filter(|c| valid_channel_name(c)).ok_or("names the question's channel")?;
        let seq = named.get("seq").and_then(Value::as_i64).filter(|s| *s >= 1).ok_or("names the question's seq, an integer from 1")?;
        if named.len() != 2 {
            return Err("is {channel, seq} alone");
        }
        Ok(Answers { channel: channel.into(), seq })
    };
    Some(read())
}

/// A question is answered only by whom it asks (FIN-615): `asks` is whom
/// the record an answer names asks (`None`: no such record, one its poster
/// may not read, or one asking no one). An answer is an action, and its
/// asker (`acts_for`, an agent's `for`, else the poster) and its writer
/// are both that identity: its own post, written as itself
/// (`Author::Person` or `Author::Agent`). Never anyone else, an agent for
/// whom it asks (an agent never answers its own card), an agent asked a
/// question answering it for someone, app code, the platform or a door.
pub fn may_answer(asks: Option<&str>, poster: &str, author: Author, acts_for: Option<&str>) -> bool {
    let asker = acts_for.unwrap_or(poster);
    let same = |a: &str, b: &str| crate::npub::display(a) == crate::npub::display(b);
    matches!(author, Author::Person | Author::Agent) && same(asker, poster) && asks.is_some_and(|asks| same(asks, poster))
}

/// Whether a request of `standing` may start a fragment's `woke` trigger
/// (cell/src/jobs.rs `woke_chance`, FIN-372): it is signed, by someone the
/// fragment would answer at its floor for reading (`public`), so a
/// stranger to a members-only or link fragment starts no run its owner
/// pays for (FIN-660). The share link never counts: the wake is offered
/// before the site reads its link (cell/src/jobs.rs `woke_run` reads the
/// standing without it). This is the fragment's floor, not each route's
/// decision: a route that needs more (`status` needs a viewer) can still
/// refuse a signed visitor to a public fragment whose request woke it.
pub fn wakes(visibility: Visibility, standing: Standing) -> bool {
    let standing = Standing { link: false, ..standing };
    standing.signed && matches!(decide(&Facts { visibility, standing, action: Action::Read(Role::Public) }), Verdict::Allow(_))
}

/// How far a deployment lets its fragments be shared (`FRAGMENT_SHARING`;
/// FIN-1254, gap 6). A private home is a whole cell run for one owner and
/// the people they invite, and it makes nothing public (Paul, 2026-12-11:
/// "Public apps shouldn't be on the home they should be on finite.place").
/// The one rule for it: a fragment is served with `served`'s visibility,
/// which every decision, page and answer reads, and its owner sets only
/// what `allows`, at its making and after.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shareable {
    /// As each owner sets it: members, link or public (unset).
    #[default]
    AsSet,
    /// Nothing beyond its members (`members`): a fragment set to link or
    /// public before is served as members only, and setting either is
    /// refused. What its owner set is kept, not rewritten: unset again,
    /// each is served as its owner last set it.
    MembersOnly,
}

impl Shareable {
    /// `FRAGMENT_SHARING`'s value, trimmed: unset or blank shares as each
    /// owner sets it, `members` nothing beyond members; anything else is a
    /// broken deploy.
    pub fn parse(var: Option<&str>) -> Result<Shareable, String> {
        match var.map(str::trim) {
            None | Some("") => Ok(Shareable::AsSet),
            Some("members") => Ok(Shareable::MembersOnly),
            Some(other) => Err(format!("FRAGMENT_SHARING is members or unset, not {other:?}")),
        }
    }

    /// Its `FRAGMENT_SHARING` value, as a fleet writes it (`parse` reads
    /// it back): none where each owner sets it.
    pub fn var(self) -> Option<&'static str> {
        match self {
            Shareable::AsSet => None,
            Shareable::MembersOnly => Some("members"),
        }
    }

    /// The visibility a fragment its owner set to `set` is served with here.
    pub fn served(self, set: Visibility) -> Visibility {
        let served = match self {
            Shareable::AsSet => set,
            Shareable::MembersOnly => Visibility::Members,
        };
        assert!(self.allows(served), "a deployment serves only what it allows");
        served
    }

    /// Whether its owner may set a fragment to `v` here, or make one with it.
    pub fn allows(self, v: Visibility) -> bool {
        match self {
            Shareable::AsSet => true,
            Shareable::MembersOnly => v == Visibility::Members,
        }
    }
}

/// Why a membership change is refused, or `None` when it is allowed. Only
/// the owner manages members (their own agent sharing for them acts with
/// their role: `agent_shares`); the owner's own row is never changed here
/// (there is no owner transfer yet); `public` is a floor, not a grant.
pub fn refuse_set_role(actor: Option<Role>, target_current: Option<Role>, new_role: Role) -> Option<&'static str> {
    if actor != Some(Role::Owner) {
        return Some("only the owner manages members");
    }
    if target_current == Some(Role::Owner) {
        return Some("the owner's role cannot be changed");
    }
    match new_role {
        Role::Viewer | Role::Editor => None,
        Role::Owner => Some("a fragment has one owner; ownership transfer is not supported"),
        Role::Public => Some("`public` is what everyone gets on a public fragment; it cannot be granted"),
    }
}

/// Why removing `target` is refused, or `None`. The owner removes anyone
/// but themselves; any other member may leave.
pub fn refuse_remove(actor: Option<Role>, actor_is_target: bool, target_current: Option<Role>) -> Option<&'static str> {
    match target_current {
        None => Some("not a member"),
        Some(Role::Owner) => Some("the owner cannot be removed"),
        Some(_) if actor_is_target || actor == Some(Role::Owner) => None,
        Some(_) => Some("only the owner removes other members"),
    }
}

/// The agents an owner's access view names on one of their fragments
/// (docs/cloudflare-v1.md, decision 64: a person's agents in with them are
/// never named to the owner). Its members read (`entity`: the agents in
/// with a person there), its listed agents less those; its members unread
/// (past the view's bound, or not answering) while someone else may be in
/// it (`others`), none, since one of theirs may be among them; with no one
/// else in it, its listed agents, the owner's own.
pub fn access_agents(listed: Vec<String>, entity: Option<&[String]>, others: bool) -> Vec<String> {
    match (entity, others) {
        (Some(entity), _) => listed.into_iter().filter(|a| !entity.contains(a)).collect(),
        (None, true) => vec![],
        (None, false) => listed,
    }
}

/// Whether someone is one of the deployment's operators (decision 59;
/// `FRAGMENT_OPERATORS`, keys): an identity it lists (one of its keys is
/// the identity's own), or anyone who has proven a key it lists. A signed
/// request proves its own key; a platform session proves its person, and
/// with them each live key they hold. The one operator test (FIN-615):
/// each caller passes what it holds; how a request must be proven (a wipe
/// takes a signed one alone) is the caller's.
pub fn operator<'a>(listed: &[String], identity: Option<&str>, proven: impl IntoIterator<Item = &'a str>) -> bool {
    identity.is_some_and(|id| listed.iter().any(|l| crate::npub::identity_of(l) == id)) || proven.into_iter().any(|k| listed.iter().any(|l| l == k))
}

/// Whether a person is the owner of the private home this cell is
/// (`places::HomeOf`; FIN-1266): the one its config names by their email
/// (`owner`), as their account here says it (`email`), letters' case
/// aside. The home's key for its other place acts as its owner there, so
/// it is theirs alone: no one else the home lets in reads it, mints a
/// frame with it, or pairs it. A cell that is no home (`owner` none)
/// has no owner. The one home-owner test.
pub fn home_owner(owner: Option<&str>, email: Option<&str>) -> bool {
    matches!((owner, email), (Some(o), Some(e)) if !o.is_empty() && o.eq_ignore_ascii_case(e))
}

/// Whether `person` speaks for `owner`: they are that person, or `owner`
/// is the org whose apps they administer (`admin_of`). Who answers a move,
/// and an org's admin acting as its apps' owner.
pub fn speaks_for(owner: &Owner, person: &str, admin_of: Option<&str>) -> bool {
    match owner {
        Owner::Person(id) => owner_is(person, id),
        Owner::Org(_) => administers(owner, admin_of),
    }
}

/// Whether `admin_of` (the org whose apps someone administers) makes them
/// `owner`'s owner: an org's admin, on one of its apps. A person-owned
/// fragment's owner is its owner's own membership row.
pub fn administers(owner: &Owner, admin_of: Option<&str>) -> bool {
    matches!(owner, Owner::Org(org) if admin_of == Some(org.as_str()))
}

/// An org's admin has the owner role in person and as the person
/// behind their own agent. An agent cannot lend this to another asker.
pub fn app_roles(owner: Option<&str>, admin_of: &str, as_person: bool, agent: bool, member: Option<Role>, person: Option<Role>) -> (Option<Role>, Option<Role>) {
    if owner.and_then(Owner::parse).is_some_and(|o| administers(&o, Some(admin_of))) {
        (if as_person { Some(Role::Owner) } else { member }, if agent { Some(Role::Owner) } else { person })
    } else {
        (member, person)
    }
}

/// Check the offerer's current authority in both directions. A person
/// can offer their own app only to the org they belong to.
pub fn may_offer_app(from: &Owner, to: &Owner, by: &str, member_of: Option<&str>, admin_of: Option<&str>) -> bool {
    speaks_for(from, by, admin_of) && to.org().is_none_or(|org| member_of == Some(org))
}

/// With no other admin, every potential app must confirm it belongs elsewhere.
pub fn may_leave_org(change: crate::org::Change, org: &str, checked_empty: Option<&str>) -> bool {
    change != crate::org::Change::EndOrg || checked_empty == Some(org)
}

/// Whether a person's place in an org (`of`, `admin`: their row there) is
/// an admin's of `org`, when one is named: who offers its seats and
/// admins' places, sees it, and pays for it (docs/billing.md). The one
/// billing-admin test (FIN-615).
pub fn org_admin(admin: bool, of: &str, org: Option<&str>) -> bool {
    admin && org.is_none_or(|o| o == of)
}

/// Whether a person's ledger makes them a guest (decision 49: they make
/// no fragment, and are offered a seat): it gives them no plan of its own
/// (`guest`, a new person's on a deployment whose plan is guest), or their
/// seat is canceled: it ended, or its org stopped paying, the plan it left
/// kept (decision 53). What is theirs stays, and takes writes. A
/// deployment's plan for everyone (dev, the e2e) is a seat to them. The
/// one guest test (FIN-615): the ledger's, as it decides a new fragment,
/// and the seat page's for someone who holds no seat (`GET /api/seat`).
pub fn guest(plan: Plan, seat: SeatState) -> bool {
    plan == Plan::Guest || seat == SeatState::Canceled
}

/// Whose hand a use of a person's things is in (`may_use`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hand {
    /// One of their apps, as it stands now.
    App(App),
    /// Their agent, for the one provider a use takes, as its fragment
    /// answers at this use (`computer/grants`).
    Agent(Agent),
}

/// An agent as `may_use` reads it, for one provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Agent {
    /// What someone else's open ask lends of its owner's there, its
    /// place's word (runs_on.rs `lent_now`); `None`, its owner's own ask or no one's:
    /// all they granted it.
    pub lend: Option<Lend>,
    /// What the provider takes of theirs: their credit (an operator key)
    /// or their accounts and keys (a connection, their own key, a Vault's).
    pub takes: Lent,
    /// Its owner narrowed it to providers other than this one
    /// (`Grants::may_use`).
    pub narrowed: bool,
}

/// An app as `may_use` reads it: its own metas, read once by its caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct App {
    /// Its owner is a person: an org's app has no Vault, and is lent nothing.
    pub person_owned: bool,
    /// What opens it.
    pub visibility: Visibility,
    /// It was a connector that runs other code now (`MetaKey::Unmade`):
    /// what was lent it then is not the new code's to use.
    pub unmade: bool,
}

/// What a use takes of the owner's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// What they lent it (an app: a Vault key bound to its life, a call
    /// grant) or granted it (an agent: its `takes`).
    Lent,
    /// Their reach, lent to nothing: their other apps, read as them
    /// (`job.read`). Asked only of it, since only it needs to know:
    Reach {
        /// the run is theirs in person (not their agent's, nor a trigger's);
        in_person: bool,
        /// and the app theirs alone: no one else in it (`Sharing::only_you`),
        /// its code never written at anyone else's ask (`MetaKey::OthersWrote`).
        alone: bool,
    },
}

/// Why `may_use` refused: each its own words, the same on every path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotUsable {
    /// Its owner is no person.
    NoPerson,
    /// Its link or public opens it.
    Linked,
    /// It was a connector that runs other code now.
    Unmade,
    /// Their reach, while it is not theirs alone or the run not theirs.
    NotAlone,
    /// Someone else's ask, where its place does not lend this of theirs:
    /// asked of them on a card (`owner_ask::lend_card(Ask::Lend(..))`).
    Unlent(Lent),
    /// Their agent, narrowed to providers other than this one.
    Narrowed,
}

impl NotUsable {
    pub fn message(self) -> &'static str {
        match self {
            NotUsable::NoPerson => "this app's owner is no person, so it is lent nothing",
            NotUsable::Linked => "its owner lends nothing to an app shared by link or public: make it members only first",
            NotUsable::Unmade => "this app was a connector that runs other code now, so it is lent nothing of its owner's",
            NotUsable::NotAlone => "This app can read your other apps only while it's yours alone.",
            NotUsable::Unlent(Lent::Spend) => "its owner hasn't lent it their credit for someone else's ask here",
            NotUsable::Unlent(Lent::Accounts) => "its owner hasn't lent it their accounts and keys for someone else's ask here",
            NotUsable::Narrowed => "its owner narrowed what it may use",
        }
    }
}

/// Whether `what` of a person's goes through `hand` (the module's "What
/// may be used of a person's"). Pure: its caller reads each fact from
/// its one home (the app's metas, the run), and asks again as it sends.
pub fn may_use(hand: Hand, what: What) -> Result<(), NotUsable> {
    let app = match hand {
        Hand::App(app) => app,
        // their agent acts as itself: it never reads as them
        Hand::Agent(_) if matches!(what, What::Reach { .. }) => return Err(NotUsable::NotAlone),
        Hand::Agent(agent) => {
            if lend_asks(agent.lend.unwrap_or(Lend::OWNER), agent.takes).is_some() {
                return Err(NotUsable::Unlent(agent.takes));
            }
            return if agent.narrowed { Err(NotUsable::Narrowed) } else { Ok(()) };
        }
    };
    if !app.person_owned {
        return Err(NotUsable::NoPerson);
    }
    if app.unmade {
        return Err(NotUsable::Unmade);
    }
    if app.visibility != Visibility::Members {
        return Err(NotUsable::Linked);
    }
    match what {
        What::Lent | What::Reach { in_person: true, alone: true } => Ok(()),
        What::Reach { .. } => Err(NotUsable::NotAlone),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Role::*;
    use Visibility as V;

    fn st(member: Option<Role>, link: bool, signed: bool) -> Standing {
        Standing { member, link, signed, ..Standing::default() }
    }

    fn owner_of_agent() -> Standing {
        Standing { owns_member_agent: true, signed: true, ..Standing::default() }
    }

    /// An agent acting for someone whose membership is `asker`, beside its
    /// own membership and its owner's.
    fn acting(asker: Option<Role>, agent: Option<Role>, owner: Option<Role>) -> Standing {
        Standing { member: asker, signed: true, cap: Some(Cap { agent, owner }), ..Standing::default() }
    }

    fn verdict(visibility: Visibility, standing: Standing, action: Action) -> Verdict {
        decide(&Facts { visibility, standing, action })
    }

    /// `decide`'s role, or `None` when it refuses.
    fn allowed(visibility: Visibility, standing: Standing, action: Action) -> Option<Role> {
        match verdict(visibility, standing, action) {
            Verdict::Allow(role) => Some(role),
            Verdict::Ask(_) | Verdict::Refuse(_) => None,
        }
    }

    fn refused(needs: Role, why: Why, sign_in: bool) -> Verdict {
        Verdict::Refuse(Refusal { needs, why, sign_in })
    }

    /// Goal: today's rules as one table, each row the facts a request
    /// reads and the verdict, reason included, that the cell answered
    /// before the rules moved here (no behavior change). Method: every
    /// kind of caller (anonymous, a link holder, a member at each role, an
    /// agent's owner, an agent acting for its owner, held or not) on every
    /// visibility, reading, acting and asking for the repo; each row is
    /// decided twice, as a retried request would be, and answers the same.
    ///
    /// The target (FIN-615, "Who acts for whom: One Right Way", with
    /// Paul's answers of 2026-11-21), so that no later reader takes
    /// today's refusals for the design:
    ///
    /// - **Refuse** only an unsigned or unproven ask; an answer to a
    ///   question that did not ask whoever answers (an agent never answers
    ///   its own card); and a page touching a secret.
    /// - **Dangerous** (deleting, a cap, a transfer, managing keys, an
    ///   agent changing its own grants) asks for a confirm card instead,
    ///   of whoever would click Confirm in the UI: the thing's owner. It is
    ///   asked every time, like the UI's own confirm, and never remembered
    ///   as "always". Deleting and the cap do (rule 8); the rest are still
    ///   their owner's, in person.
    /// - **What should obviously work, works** (Paul: "let's make sure
    ///   things that should obviously work do work"): `the_obvious_cases`.
    /// - **A secret lives with whoever it belongs to** (Paul, 2026-11-21:
    ///   "yes I agree B"). A person's (their API keys, bot tokens, Nostr
    ///   key) stays in their Vault, and their agents and their own apps use
    ///   it in place. An app's own (a webhook's signing key, a team app's
    ///   shared key) stays with the app, set by its editors. Both stores
    ///   stay; only the move between them goes.
    #[test]
    fn the_rule_table() {
        use Action::{Act, Dangerous, Read, Repo, Upload};
        let confirm = |danger, of| Verdict::Ask(Ask::Confirm { danger, of });
        let anon = st(None, false, false);
        let link = st(None, true, false);
        let signed = st(None, false, true);
        let member = |role| st(Some(role), false, true);
        let held = |held, s: Standing| Standing { held: Some(held), ..s };
        let beside = |s: Standing| Standing { beside_person: true, ..s };
        let connector = |s: Standing| Standing { connector: true, ..s };
        let door = |s: Standing| Standing { door_agent: true, ..s };
        let rows: &[(&str, Visibility, Standing, Action, Verdict)] = &[
            // rule 1: a caller's own role
            ("anonymous reads a public page", V::Public, anon, Read(Public), Verdict::Allow(Public)),
            ("anonymous, short of viewer on a public fragment", V::Public, anon, Read(Viewer), refused(Viewer, Why::Short, true)),
            ("signed, short of viewer on a public fragment", V::Public, signed, Read(Viewer), refused(Viewer, Why::Short, false)),
            ("a link holder reads a link fragment as a viewer", V::Link, link, Read(Viewer), Verdict::Allow(Viewer)),
            ("a link holder on a public fragment is a viewer", V::Public, link, Read(Public), Verdict::Allow(Viewer)),
            ("a link holder is no editor", V::Link, link, Act(Editor), refused(Editor, Why::Short, true)),
            ("a link fragment without its link", V::Link, anon, Read(Public), refused(Public, Why::NoLink, true)),
            ("a link fragment without its link, signed", V::Link, signed, Read(Public), refused(Public, Why::NoLink, false)),
            ("a members fragment, to a non-member", V::Members, signed, Read(Public), refused(Public, Why::MembersOnly, false)),
            ("a members fragment, its link no help", V::Members, link, Read(Public), refused(Public, Why::MembersOnly, true)),
            ("a members fragment, anonymous and short of viewer", V::Members, anon, Read(Viewer), refused(Viewer, Why::Short, true)),
            ("a viewer reads", V::Members, member(Viewer), Read(Viewer), Verdict::Allow(Viewer)),
            ("a viewer does not edit", V::Members, member(Viewer), Act(Editor), refused(Editor, Why::Short, false)),
            ("an editor edits", V::Members, member(Editor), Act(Editor), Verdict::Allow(Editor)),
            ("an editor's membership beats the floor", V::Public, member(Editor), Read(Public), Verdict::Allow(Editor)),
            ("the owner deletes", V::Members, member(Owner), Act(Owner), Verdict::Allow(Owner)),
            // rule 2: an agent's owner reads what the agent reads, and never acts
            ("an agent's owner reads as a viewer", V::Members, owner_of_agent(), Read(Viewer), Verdict::Allow(Viewer)),
            ("an agent's owner reads no more", V::Members, owner_of_agent(), Read(Editor), refused(Editor, Why::Short, false)),
            ("an agent's owner acts with nothing it lends", V::Members, owner_of_agent(), Act(Viewer), refused(Viewer, Why::ThroughAgent, false)),
            ("an agent's owner acts with the public floor", V::Public, owner_of_agent(), Act(Public), Verdict::Allow(Public)),
            // rule 3: an agent acting for its owner, capped
            ("for its owner, who owns it: editor", V::Members, acting(Some(Owner), None, Some(Owner)), Act(Editor), Verdict::Allow(Editor)),
            ("for its owner, never owner", V::Members, acting(Some(Owner), Some(Owner), Some(Owner)), Act(Owner), refused(Owner, Why::Capped, false)),
            ("for an asker neither it nor its owner is in with", V::Members, acting(Some(Owner), None, None), Read(Viewer), refused(Viewer, Why::Capped, false)),
            ("its own viewer membership caps it", V::Members, acting(Some(Editor), Some(Viewer), None), Act(Editor), refused(Editor, Why::Capped, false)),
            ("its owner's viewer share caps it", V::Members, acting(Some(Editor), None, Some(Viewer)), Read(Editor), refused(Editor, Why::Capped, false)),
            ("the public floor, for anyone", V::Public, acting(None, None, None), Read(Public), Verdict::Allow(Public)),
            ("the link is not the agent's to hold", V::Link, acting(None, None, None), Read(Public), refused(Public, Why::Capped, false)),
            // rule 4: a hold
            ("held at viewer, it reads", V::Members, held(Viewer, acting(Some(Editor), None, Some(Editor))), Read(Viewer), Verdict::Allow(Viewer)),
            ("held at viewer, it does not edit", V::Members, held(Viewer, acting(Some(Editor), None, Some(Editor))), Act(Editor), refused(Editor, Why::Capped, false)),
            ("a hold never limits its own memberships", V::Members, held(Viewer, member(Editor)), Act(Editor), Verdict::Allow(Editor)),
            ("a hold never raises", V::Members, held(Editor, acting(Some(Viewer), None, Some(Editor))), Act(Editor), refused(Editor, Why::Capped, false)),
            ("as itself beside its guest person, its hold caps it", V::Members, beside(held(Viewer, member(Editor))), Act(Editor), refused(Editor, Why::Short, false)),
            ("as itself beside its guest person, it reads", V::Members, beside(held(Viewer, member(Editor))), Read(Viewer), Verdict::Allow(Viewer)),
            ("beside its person, unheld, its membership stands", V::Members, beside(member(Editor)), Act(Editor), Verdict::Allow(Editor)),
            ("beside its person, the floor stays the floor", V::Public, beside(held(Viewer, signed)), Read(Public), Verdict::Allow(Public)),
            // rule 5: a connector is its owner's alone to edit
            ("a connector's editor is a viewer there", V::Members, connector(member(Editor)), Act(Editor), refused(Editor, Why::Short, false)),
            ("a connector's editor reads", V::Members, connector(member(Editor)), Read(Viewer), Verdict::Allow(Viewer)),
            ("a connector's owner, in person, deletes", V::Members, Standing { owner_in_person: true, ..connector(member(Owner)) }, Act(Owner), Verdict::Allow(Owner)),
            ("a connector's owner as their own agent is a viewer", V::Members, connector(acting(Some(Owner), None, Some(Owner))), Act(Editor), refused(Editor, Why::Capped, false)),
            ("a connector's owner's agent reads", V::Members, connector(acting(Some(Owner), None, Some(Owner))), Read(Viewer), Verdict::Allow(Viewer)),
            ("a connector, by its link", V::Link, connector(link), Read(Viewer), Verdict::Allow(Viewer)),
            // rule 5's exception: its bound agent uploads its replies' files there
            ("a connector's bound agent, as itself, uploads its replies' files", V::Members, door(connector(member(Viewer))), Upload, Verdict::Allow(Editor)),
            ("…and does nothing else an editor does", V::Members, door(connector(member(Viewer))), Act(Editor), refused(Editor, Why::Short, false)),
            ("the same agent acting for someone uploads nothing there", V::Members, door(connector(acting(Some(Owner), Some(Viewer), Some(Owner)))), Upload, refused(Editor, Why::Capped, false)),
            ("another agent, a member there, uploads nothing", V::Members, connector(member(Viewer)), Upload, refused(Editor, Why::Short, false)),
            ("its owner's other agent, acting for its owner, uploads nothing", V::Members, connector(acting(Some(Owner), None, Some(Owner))), Upload, refused(Editor, Why::Capped, false)),
            ("its bound agent's fact on a fragment no connector lends nothing", V::Members, door(member(Viewer)), Upload, refused(Editor, Why::Short, false)),
            ("a connector's owner, in person, uploads", V::Members, Standing { owner_in_person: true, ..connector(member(Owner)) }, Upload, Verdict::Allow(Owner)),
            ("an editor uploads", V::Members, member(Editor), Upload, Verdict::Allow(Editor)),
            ("a viewer uploads nothing", V::Members, member(Viewer), Upload, refused(Editor, Why::Short, false)),
            // a role kept from earlier (a socket's)
            ("a kept role reaches what it holds", V::Members, Standing::kept(Editor), Read(Editor), Verdict::Allow(Editor)),
            ("a kept role is short of more", V::Members, Standing::kept(Viewer), Read(Editor), refused(Editor, Why::Short, false)),
            // rule 6: the repo is its members'
            ("a member reads the repo", V::Members, member(Viewer), Repo(Viewer), Verdict::Allow(Viewer)),
            ("an editor writes the repo", V::Members, member(Editor), Repo(Editor), Verdict::Allow(Editor)),
            ("a viewer does not write the repo", V::Members, member(Viewer), Repo(Editor), refused(Editor, Why::Short, false)),
            ("a link holder reads a link fragment, not its repo", V::Link, st(None, true, true), Repo(Viewer), refused(Viewer, Why::RepoIsMembers, false)),
            ("a link holder not signed in is told to sign in", V::Link, link, Repo(Editor), refused(Editor, Why::Short, true)),
            ("a public fragment's floor is below the repo's", V::Public, signed, Repo(Viewer), refused(Viewer, Why::Short, false)),
            ("an agent's owner reads, but not its repo", V::Members, owner_of_agent(), Repo(Viewer), refused(Viewer, Why::RepoIsMembers, false)),
            ("for its owner who owns it: the repo at most editor", V::Members, acting(Some(Owner), None, Some(Owner)), Repo(Editor), Verdict::Allow(Editor)),
            ("held at viewer: the repo's viewer", V::Members, held(Viewer, acting(Some(Editor), None, Some(Editor))), Repo(Viewer), Verdict::Allow(Viewer)),
            // rule 8: what is dangerous is its owner's, and an agent's asks them to confirm
            ("the owner deletes, in person", V::Members, member(Owner), Dangerous(Danger::Delete), Verdict::Allow(Owner)),
            ("an editor never deletes", V::Members, member(Editor), Dangerous(Danger::Delete), refused(Owner, Why::Short, false)),
            ("for its owner, who owns it: a confirm for them", V::Members, acting(Some(Owner), None, Some(Owner)), Dangerous(Danger::Cap), confirm(Danger::Cap, Whom::Asker)),
            ("for an editor, its owner owning it: a confirm for its owner", V::Members, acting(Some(Editor), None, Some(Owner)), Dangerous(Danger::Delete), confirm(Danger::Delete, Whom::AgentsOwner)),
            ("for an asker not in it: refused, whoever owns it", V::Members, acting(None, None, Some(Owner)), Dangerous(Danger::Delete), refused(Owner, Why::Capped, false)),
            ("for an asker who owns it, held: refused", V::Members, held(Editor, acting(Some(Owner), None, Some(Owner))), Dangerous(Danger::Delete), refused(Owner, Why::Capped, false)),
            ("as itself, an editor: refused", V::Members, member(Editor), Dangerous(Danger::Cap), refused(Owner, Why::Short, false)),
        ];
        for &(row, visibility, standing, action, want) in rows {
            let facts = Facts { visibility, standing, action };
            assert_eq!(decide(&facts), want, "{row}");
            assert_eq!(decide(&facts), decide(&facts), "{row}: decided again, the same");
        }
    }

    /// Goal: the two rules the cell applied itself, by narrowing the
    /// standing it read before deciding (an agent's hold beside its guest
    /// person, decision 64; a connector's viewer ceiling), moved here
    /// unchanged. Method: every standing on every visibility for every
    /// action, decided once as the cell did (`as_the_cell_did`, the old
    /// code's narrowing, then `decide` over the narrowed standing with no
    /// facts) and once from the facts; the two agree, verdict and reason.
    #[test]
    fn the_cells_own_rules_moved_in_unchanged() {
        /// fragment.rs `standing`'s hold and doors.rs `only_owner_edits`, as
        /// they read before the rules moved here.
        fn as_the_cell_did(s: Standing) -> Standing {
            let mut t = Standing { beside_person: false, connector: false, owner_in_person: false, ..s };
            if s.cap.is_none() {
                // as itself the hold was never passed on: it narrowed the membership, beside its person
                t.held = None;
                if let (true, Some(held)) = (s.beside_person, s.held) {
                    t.member = t.member.map(|m| m.min(held));
                }
            }
            if s.connector && !s.owner_in_person {
                t.member = t.member.map(|m| m.min(Viewer));
                if t.cap.is_some() {
                    t.held = Some(t.held.map_or(Viewer, |h| h.min(Viewer)));
                }
            }
            t
        }
        let roles = [None, Some(Public), Some(Viewer), Some(Editor), Some(Owner)];
        let mut caps = vec![None];
        for agent in roles {
            for owner in roles {
                caps.push(Some(Cap { agent, owner }));
            }
        }
        let mut actions = vec![];
        for role in [Public, Viewer, Editor, Owner] {
            actions.extend([Action::Read(role), Action::Act(role), Action::Repo(role)]);
        }
        let mut n: u64 = 0;
        for visibility in [V::Members, V::Link, V::Public] {
            for member in roles {
                for cap in &caps {
                    for held in [None, Some(Viewer), Some(Editor)] {
                        for bits in 0u8..32 {
                            let flag = |i: u8| bits & (1 << i) != 0;
                            let standing = Standing { member, owns_member_agent: flag(0), link: flag(1), signed: flag(2), cap: *cap, held, beside_person: flag(3), connector: flag(4), owner_in_person: false, door_agent: false };
                            for standing in [standing, Standing { owner_in_person: true, ..standing }] {
                                for &action in &actions {
                                    let new = decide(&Facts { visibility, standing, action });
                                    let old = decide(&Facts { visibility, standing: as_the_cell_did(standing), action });
                                    assert_eq!(new, old, "{visibility:?} {standing:?} {action:?}");
                                    n += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(n, 3 * 5 * 26 * 3 * 32 * 2 * 12, "every combination, once");
    }

    /// Goal: what should obviously work works, and stays working (Paul,
    /// 2026-11-21: "something that should OBVIOUSLY work is if ben is
    /// talking to my agent and he asks it to do something with a fragment
    /// he's shared as an editor on"). Every later change keeps this table
    /// green. Method: each case as the facts its request reads today (the
    /// agent's terminal signs `for` its owner, Ana, whoever asked; where
    /// she is not in and it is, the request is its own: `acts_as_itself`),
    /// its verdict today, and the one it must have. A row whose two differ
    /// is a known gap, named in `GAPS`: fixing it moves it out of there,
    /// and a change that breaks any other row fails here. Then whom else
    /// acting as itself reaches, each with its verdict: nobody past what
    /// the same agent holds signing as itself.
    #[test]
    fn the_obvious_cases() {
        use Action::{Act, Dangerous, Read};
        // Juniper is Ana's agent, Fred her second; Ben is in Ana's shared
        // chat; the facts as the cell reads them (fragment.rs `standing`,
        // after `as_whom`)
        let for_ana = |ana: Option<Role>, juniper: Option<Role>| match acts_as_itself(ana, juniper) {
            // its own membership, as itself; its person is not in, so none of hers beside it
            true => Standing { member: juniper, signed: true, ..Standing::default() },
            false => Standing {
                member: ana,
                // her agent is in where she is not: she reads through it
                owns_member_agent: ana.is_none() && juniper.is_some(),
                link: false,
                signed: true,
                cap: Some(Cap { agent: juniper, owner: ana }),
                // she is in here, and not its owner
                beside_person: ana.is_some_and(|r| r != Owner),
                ..Standing::default()
            },
        };
        let held = |s: Standing| Standing { held: Some(Viewer), ..s };
        // Ben's fragment, Juniper an editor of its own and Ana not in it: a
        // membership from before decision 64 (today an agent comes in only
        // with its person)
        let bens = Facts { visibility: V::Members, standing: for_ana(None, Some(Editor)), action: Act(Editor) };
        const GAPS: &[&str] = &[];
        let rows: &[(&str, Facts, Verdict, Verdict)] = &[
            ("Ben asks Juniper to edit the fragment he shared with it as an editor", bens, Verdict::Allow(Editor), Verdict::Allow(Editor)),
            (
                "Ben asks Juniper to edit a fragment he invited Ana to as an editor",
                // her yes brought her agents in beside her, at her role (decisions 63, 64)
                Facts { visibility: V::Members, standing: for_ana(Some(Editor), Some(Editor)), action: Act(Editor) },
                Verdict::Allow(Editor),
                Verdict::Allow(Editor),
            ),
            (
                "Ana asks Juniper to edit an app she can edit",
                Facts { visibility: V::Members, standing: for_ana(Some(Editor), None), action: Act(Editor) },
                Verdict::Allow(Editor),
                Verdict::Allow(Editor),
            ),
            (
                "Ana asks Juniper to edit an app she owns",
                Facts { visibility: V::Members, standing: for_ana(Some(Owner), None), action: Act(Editor) },
                Verdict::Allow(Editor),
                Verdict::Allow(Editor),
            ),
            (
                "Ben asks Juniper about what everyone in the chat can see",
                // Ana's chat: she owns it, Juniper is in it with her
                Facts { visibility: V::Members, standing: for_ana(Some(Owner), Some(Editor)), action: Read(Viewer) },
                Verdict::Allow(Editor),
                Verdict::Allow(Editor),
            ),
            (
                "Juniper asks Fred (fragment ask) to edit an app Ana can edit",
                Facts { visibility: V::Members, standing: for_ana(Some(Editor), None), action: Act(Editor) },
                Verdict::Allow(Editor),
                Verdict::Allow(Editor),
            ),
            (
                "Juniper asks Fred (fragment ask) to read a doc Ana views",
                Facts { visibility: V::Members, standing: for_ana(Some(Viewer), None), action: Read(Viewer) },
                Verdict::Allow(Viewer),
                Verdict::Allow(Viewer),
            ),
            // whom else acting as itself reaches
            (
                "Carol, in Ana's chat and not in Ben's fragment, asks Juniper to edit it",
                // the same request as Ben's, unproven: a bare `for`; with
                // Carol's mandate it acts as Carol, who holds nothing there
                // (FIN-720), and is refused
                bens,
                Verdict::Allow(Editor),
                Verdict::Allow(Editor),
            ),
            (
                "Ana holds Juniper at viewer, and Ben asks it to edit the fragment he shared with it",
                // a hold limits what it does with Ana's access, never its own
                // memberships (decision 36), as signing as itself
                Facts { standing: held(bens.standing), ..bens },
                Verdict::Allow(Editor),
                Verdict::Allow(Editor),
            ),
            (
                "Juniper is in beside Ana, a viewer, and held: for her it never edits",
                // she is in, so it acts for her (R17), and her guest standing secures the whole entity (decision 64)
                Facts { visibility: V::Members, standing: held(for_ana(Some(Viewer), Some(Editor))), action: Act(Editor) },
                refused(Editor, Why::Capped, false),
                refused(Editor, Why::Capped, false),
            ),
            (
                "Ana, signed in herself, still only reads Ben's fragment through Juniper",
                Facts { visibility: V::Members, standing: Standing { owns_member_agent: true, signed: true, ..Standing::default() }, action: Act(Editor) },
                refused(Editor, Why::ThroughAgent, false),
                refused(Editor, Why::ThroughAgent, false),
            ),
            ("Juniper, for Ana, never owns Ben's fragment", Facts { action: Act(Owner), ..bens }, refused(Owner, Why::Short, false), refused(Owner, Why::Short, false)),
            // a dangerous ask pops a confirm for its owner, each time (Paul, 2026-11-21)
            (
                "Ana asks Juniper to delete an app she owns",
                Facts { visibility: V::Members, standing: for_ana(Some(Owner), None), action: Dangerous(Danger::Delete) },
                Verdict::Ask(Ask::Confirm { danger: Danger::Delete, of: Whom::Asker }),
                Verdict::Ask(Ask::Confirm { danger: Danger::Delete, of: Whom::Asker }),
            ),
            (
                "Ben asks Juniper to delete the app Ana shared with him",
                Facts { visibility: V::Members, standing: acting(Some(Editor), Some(Editor), Some(Owner)), action: Dangerous(Danger::Delete) },
                Verdict::Ask(Ask::Confirm { danger: Danger::Delete, of: Whom::AgentsOwner }),
                Verdict::Ask(Ask::Confirm { danger: Danger::Delete, of: Whom::AgentsOwner }),
            ),
            (
                "Ben asks Juniper to set the cap of his own app",
                Facts { visibility: V::Members, standing: acting(Some(Owner), Some(Editor), Some(Editor)), action: Dangerous(Danger::Cap) },
                Verdict::Ask(Ask::Confirm { danger: Danger::Cap, of: Whom::Asker }),
                Verdict::Ask(Ask::Confirm { danger: Danger::Cap, of: Whom::Asker }),
            ),
            ("Juniper, for Ana, never deletes Ben's fragment", Facts { action: Dangerous(Danger::Delete), ..bens }, refused(Owner, Why::Short, false), refused(Owner, Why::Short, false)),
            // with no turn open (a routine, the skill sync, a delegate) its
            // egress signs for Ana (`mandate::signs`): her own fragments are
            // its, at most an editor's, and never owning
            (
                "With no turn open, Juniper reads Ana's private notes for her (her skill sync, her routine)",
                Facts { visibility: V::Members, standing: for_ana(Some(Owner), None), action: Read(Viewer) },
                Verdict::Allow(Editor),
                Verdict::Allow(Editor),
            ),
            (
                "With no turn open, Juniper edits them for her, at most an editor",
                Facts { visibility: V::Members, standing: for_ana(Some(Owner), None), action: Act(Editor) },
                Verdict::Allow(Editor),
                Verdict::Allow(Editor),
            ),
            (
                "With no turn open, Juniper never does what only their owner does",
                Facts { visibility: V::Members, standing: for_ana(Some(Owner), None), action: Act(Owner) },
                refused(Owner, Why::Capped, false),
                refused(Owner, Why::Capped, false),
            ),
            (
                "During Ben's turn the same call goes as Ben, who is not in Ana's notes: refused",
                // his mandate: he is the asker, with nothing there; Juniper's
                // cap is hers, which his standing never reaches past
                Facts { visibility: V::Members, standing: Standing { signed: true, cap: Some(Cap { agent: None, owner: Some(Owner) }), ..Standing::default() }, action: Read(Viewer) },
                refused(Viewer, Why::Capped, false),
                refused(Viewer, Why::Capped, false),
            ),
        ];
        for &(case, facts, today, target) in rows {
            assert_eq!(decide(&facts), today, "{case}: today");
            assert_eq!(today == target, !GAPS.contains(&case), "{case}: a gap is named in GAPS, and only a gap");
        }
        assert!(GAPS.iter().all(|gap| rows.iter().any(|(case, ..)| case == gap)), "every gap is a row");
        // and what Ana could do herself through Fred includes sharing what she owns
        let for_ana = Sharer { for_owner: true, held: None };
        assert_eq!(agent_shares(for_ana, Some(Owner)), Ok(Owner), "Fred shares Ana's app for her");
        // and Juniper never shares Ben's fragment: its request there is its
        // own, and as itself it shares nothing
        assert_eq!(agent_shares(Sharer { for_owner: false, held: None }, None), Err(ShareRefusal::NotForOwner), "nor shares it");
    }

    /// Goal: rule 3's "where its owner is not in": a request an agent
    /// signs for its owner is its own only where its owner holds no
    /// membership and it holds one, at most an editor's. Method: valid, its
    /// owner out and it in at viewer or editor; invalid, its owner in at any
    /// role (R17 as ever, whatever the agent's), neither in, and an agent
    /// that owns the fragment; decided twice, the same.
    #[test]
    fn where_its_owner_is_not_in_an_agent_acts_as_itself() {
        let rows = [
            (None, Some(Editor), true, "its owner out, it an editor: its own"),
            (None, Some(Viewer), true, "its owner out, it a viewer: its own"),
            (None, None, false, "neither in: its owner's request, which reaches what the visibility gives"),
            (Some(Viewer), Some(Editor), false, "its owner in, a viewer: for its owner, capped (R17)"),
            (Some(Editor), Some(Editor), false, "in with its person, at their role: for its owner"),
            (Some(Owner), Some(Editor), false, "its owner's own fragment: for its owner"),
            (Some(Editor), None, false, "its owner in, it not: for its owner"),
            (None, Some(Owner), false, "owning is never an agent's: its owner's request, which reaches nothing there"),
        ];
        for (owner, agent, itself, why) in rows {
            assert_eq!(acts_as_itself(owner, agent), itself, "{why}");
            assert_eq!(acts_as_itself(owner, agent), acts_as_itself(owner, agent), "{why}: decided again, the same");
        }
    }

    /// Goal: each reason says what the cell said before the rules moved
    /// here, word for word (the e2e lanes and the CLI read these). Method:
    /// one refusal of each kind, signed and not.
    #[test]
    fn refusals_say_what_the_cell_said() {
        let say = |needs, why, sign_in| Refusal { needs, why, sign_in }.message();
        assert_eq!(say(Editor, Why::Capped, false), "this needs the editor role: an agent acts with the lower of its asker's role and its own (or its owner's), at most editor");
        assert_eq!(say(Viewer, Why::ThroughAgent, false), "you read this fragment through your agent's membership; acting here needs your own");
        assert_eq!(say(Public, Why::NoLink, true), "this fragment is shared by link: open it with its share link (?view=); sign in or sign the request");
        assert_eq!(say(Public, Why::MembersOnly, false), "this fragment is for its members only");
        assert_eq!(say(Viewer, Why::Short, true), "this needs the viewer role; sign in or sign the request");
        assert_eq!(say(Editor, Why::Short, false), "this needs the editor role");
        assert!(say(Viewer, Why::RepoIsMembers, false).starts_with("a storage token reads the repo's whole history"));
    }

    /// Goal: the access view never names a guest's agent, read or not
    /// (decision 64). Method: each way a row is drawn: its members read; its
    /// members unread with others possible (the view's 65th fragment, a
    /// fragment that did not answer); and no one else in it.
    #[test]
    fn the_access_view_names_no_agent_in_with_its_person() {
        let listed = || vec!["npub1mine".to_string(), "npub1guests".to_string()];
        let entity = ["npub1guests".to_string()];
        assert_eq!(access_agents(listed(), Some(&entity), true), vec!["npub1mine".to_string()], "read: the guest's agent goes, the owner's stays");
        assert_eq!(access_agents(listed(), None, true), Vec::<String>::new(), "unread, past the bound or failed, with others possible: none named");
        assert_eq!(access_agents(vec!["npub1mine".to_string()], None, false), vec!["npub1mine".to_string()], "no one else in it: its agents are its owner's");
    }

    /// Goal: inviting warns where the invitee can talk to the owner's
    /// agent, and only there: a chat it is in (Paul, 2026-10-23 and 10-24).
    /// Method: a chat of a person's alone; with someone else's agent in it;
    /// with the owner's agent in it (a chat's lead is one); an app and a doc
    /// (an app too) with the owner's agent in it.
    #[test]
    fn inviting_warns_where_the_owners_agent_is_in_a_chat() {
        use FragmentKind::{App, Chat};
        let m = |principal: &str, role: Role, owner: Option<&str>| Member {
            principal: principal.into(),
            role,
            added_by: "npub1paul".into(),
            added_at: 0,
            kind: Some(if owner.is_some() { IdentityKind::Agent } else { IdentityKind::Person }),
            owner: owner.map(str::to_string),
            email: None,
            door: None,
            lend: None,
        };
        let alone = vec![m("npub1paul", Owner, None), m("npub1bea", Editor, None)];
        assert!(!talks_to_owners_agent(Chat, &alone), "no agent in it: nothing to warn of");
        let theirs = [alone.clone(), vec![m("npub1beasagent", Editor, Some("npub1bea"))]].concat();
        assert!(!talks_to_owners_agent(Chat, &theirs), "someone else's agent is not the owner's");
        let mine = [alone, vec![m("npub1paulsagent", Editor, Some("npub1paul"))]].concat();
        assert!(talks_to_owners_agent(Chat, &mine), "the owner's agent is in the chat: whoever comes in can talk to it");
        assert!(!talks_to_owners_agent(App, &mine), "an app or a doc the owner's agent is in: no agent hears it, nothing to warn of");
        assert!(!talks_to_owners_agent(Chat, &[]), "no members read: no owner to warn");
    }

    /// Goal: `for` names only the agent's own owner, so no key speaks as
    /// someone who never asked it (an app trusts `call.principal`).
    /// Method: valid, an agent naming its owner; invalid, an agent naming
    /// another person, another agent, or its own id; a person naming
    /// anyone, themselves too; an agent with no owner.
    #[test]
    fn an_agent_names_only_its_own_owner_in_for() {
        use IdentityKind::{Agent, Person};
        assert_eq!(may_act_for(Agent, Some("npub1paul"), "npub1paul"), Ok(()), "its owner");
        for named in ["npub1skyler", "npub1juniper", "npub1hand"] {
            assert_eq!(may_act_for(Agent, Some("npub1paul"), named), Err(ForRefusal::NotItsOwner), "{named}: not its owner");
        }
        assert_eq!(may_act_for(Person, None, "npub1paul"), Err(ForRefusal::NotAnAgent), "a person acts as themselves");
        assert_eq!(may_act_for(Person, Some("npub1paul"), "npub1paul"), Err(ForRefusal::NotAnAgent), "even with an owner field, a person names no one");
        assert_eq!(may_act_for(Agent, None, "npub1paul"), Err(ForRefusal::NotAnAgent), "an agent with no owner acts as itself");
        assert!(ForRefusal::NotItsOwner.message().contains("its own owner"), "the sharing lanes read this phrase");
    }

    /// Goal: decision 36's example and its limit. Skyler's agent edits
    /// what Paul shared with Skyler as an editor, acting for Skyler (a
    /// share is Skyler's and their agents': Paul, 2026-10-13); held at
    /// viewer it only reads with whatever it reaches for whomever it acts,
    /// and keeps its own memberships.
    #[test]
    fn delegation_and_its_limits() {
        let d = |s, needs| allowed(V::Members, s, Action::Act(needs));
        let skylers_agent = acting(Some(Editor), None, Some(Editor));
        assert_eq!(d(skylers_agent, Editor), Some(Editor));
        // Skyler's viewer share lends it viewer, for Skyler, and no more
        let skylers_viewer = acting(Some(Viewer), None, Some(Viewer));
        assert_eq!(d(skylers_viewer, Viewer), Some(Viewer));
        assert_eq!(d(skylers_viewer, Editor), None);
        let held = Standing { held: Some(Viewer), ..skylers_agent };
        assert_eq!(d(held, Editor), None);
        assert_eq!(d(held, Viewer), Some(Viewer));
        // a hold never limits what it is a member of itself (its chats)
        let as_itself = Standing { member: Some(Editor), held: Some(Viewer), ..st(None, false, true) };
        assert_eq!(d(as_itself, Editor), Some(Editor));
        // a hold never raises anything
        let raised = Standing { held: Some(Editor), ..acting(Some(Viewer), None, Some(Editor)) };
        assert_eq!(d(raised, Editor), None);
    }

    #[test]
    fn roles_from_visibility() {
        let r = |v, s| allowed(v, s, Action::Read(Public));
        assert_eq!(r(V::Members, st(None, true, false)), None);
        assert_eq!(r(V::Members, st(Some(Viewer), false, false)), Some(Viewer));
        assert_eq!(r(V::Link, st(None, false, false)), None);
        assert_eq!(r(V::Link, st(None, true, false)), Some(Viewer));
        assert_eq!(r(V::Public, st(None, false, false)), Some(Public));
        assert_eq!(r(V::Public, st(None, true, false)), Some(Viewer));
        assert_eq!(r(V::Public, st(Some(Editor), false, false)), Some(Editor));
    }

    /// Goal: a fragment's repo (its history, through a storage token) is
    /// its members' alone, on every visibility. Method: each standing that
    /// reads a fragment without being in it (a signed-in visitor of a
    /// public one, a link holder, a person whose agent is in, an agent
    /// acting for any of them) holds no repo role where it holds a viewer's
    /// or a public role; a member holds theirs; an agent acting for a
    /// member holds the lower of theirs and its cap, at most its hold.
    #[test]
    fn the_repo_is_its_members_whatever_its_visibility() {
        let repo = |v, s| allowed(v, s, Action::Repo(Viewer));
        // what a visibility floor gives (a link holder reads as a viewer, a
        // visitor of a public one as public), the repo never does
        assert_eq!(allowed(V::Link, st(None, true, true), Action::Read(Viewer)), Some(Viewer));
        assert_eq!(allowed(V::Public, st(None, false, true), Action::Read(Public)), Some(Public));
        for v in [V::Members, V::Link, V::Public] {
            assert_eq!(repo(v, st(None, false, true)), None, "a signed-in non-member, on {v:?}");
            assert_eq!(repo(v, st(None, true, true)), None, "a link holder, on {v:?}");
            assert_eq!(repo(v, st(None, true, false)), None, "a link holder not signed in, on {v:?}");
            assert_eq!(repo(v, owner_of_agent()), None, "a person whose agent is in, on {v:?}");
            assert_eq!(repo(v, acting(None, Some(Viewer), Some(Editor))), None, "an agent acting for a non-member, its own and its owner's roles notwithstanding");
            assert_eq!(repo(v, Standing { link: true, ..acting(None, Some(Viewer), Some(Editor)) }), None, "nor with a link");
            assert_eq!(repo(v, Standing { owns_member_agent: true, ..acting(None, None, Some(Viewer)) }), None, "nor for a person whose agent is in");
            for role in [Viewer, Editor, Owner] {
                assert_eq!(repo(v, st(Some(role), false, true)), Some(role), "a member holds their own role");
            }
            assert_eq!(repo(v, acting(Some(Viewer), None, Some(Viewer))), Some(Viewer), "an agent acting for its viewer owner: viewer");
            assert_eq!(repo(v, acting(Some(Owner), None, Some(Owner))), Some(Editor), "for its owner who owns it: at most editor");
            assert_eq!(repo(v, acting(Some(Editor), None, None)), None, "for an editor, with neither it nor its owner in: nothing (R17's cap)");
            assert_eq!(repo(v, Standing { held: Some(Viewer), ..acting(Some(Editor), None, Some(Editor)) }), Some(Viewer), "held at viewer: viewer");
        }
    }

    #[test]
    fn an_agent_acts_for_its_asker_capped() {
        let d = |v, s, needs| allowed(v, s, Action::Act(needs));
        // the owner's turn on an app the owner made, which the agent is not in
        assert_eq!(d(V::Members, acting(Some(Owner), None, Some(Owner)), Editor), Some(Editor));
        // a guest who is in the owner's chat only: the owner's app is out of reach
        assert_eq!(d(V::Members, acting(None, None, Some(Owner)), Viewer), None);
        assert_eq!(d(V::Link, acting(None, Some(Editor), Some(Owner)), Public), None);
        // what the owner shared with the guest: the guest's own role
        assert_eq!(d(V::Members, acting(Some(Editor), None, Some(Owner)), Editor), Some(Editor));
        assert_eq!(d(V::Members, acting(Some(Viewer), None, Some(Owner)), Editor), None);
        // what neither the agent nor its owner is in: nothing, whoever asks
        assert_eq!(d(V::Members, acting(Some(Owner), None, None), Viewer), None);
        // the agent's own membership caps it
        assert_eq!(d(V::Members, acting(Some(Editor), Some(Viewer), None), Editor), None);
        assert_eq!(d(V::Members, acting(Some(Editor), Some(Viewer), None), Viewer), Some(Viewer));
        // never above editor: owning is never an agent's (sharing for its owner is `agent_shares`)
        assert_eq!(d(V::Members, acting(Some(Owner), Some(Owner), Some(Owner)), Owner), None);
        assert_eq!(d(V::Members, acting(Some(Owner), Some(Owner), Some(Owner)), Public), Some(Editor));
        // never further than its owner: an owner who only views caps a guest who edits
        assert_eq!(d(V::Members, acting(Some(Editor), None, Some(Viewer)), Public), Some(Viewer));
        // the floor anyone has: a public fragment, for anyone
        assert_eq!(d(V::Public, acting(None, None, None), Public), Some(Public));
        assert_eq!(d(V::Public, acting(None, None, None), Viewer), None);
        // the link is not the agent's to hold for anyone
        assert_eq!(allowed(V::Link, acting(None, None, None), Action::Read(Public)), None);
        // an asker who reads through their own agent's membership reads, and never acts
        let owner_reads = Standing { owns_member_agent: true, ..acting(None, Some(Editor), None) };
        assert_eq!(allowed(V::Members, owner_reads, Action::Read(Viewer)), Some(Viewer));
        assert_eq!(allowed(V::Members, owner_reads, Action::Act(Viewer)), None);
    }

    #[test]
    fn listing_for_an_asker() {
        let cap = |agent, owner| Cap { agent, owner };
        assert_eq!(listed_role(Some(Owner), cap(None, Some(Owner)), None), Some(Editor));
        assert_eq!(listed_role(Some(Viewer), cap(Some(Editor), None), None), Some(Viewer));
        assert_eq!(listed_role(Some(Editor), cap(None, None), None), None);
        assert_eq!(listed_role(None, cap(Some(Editor), Some(Owner)), None), None);
        // a hold caps it, as it caps a call
        assert_eq!(listed_role(Some(Owner), cap(None, Some(Owner)), Some(Viewer)), Some(Viewer));
        assert_eq!(listed_role(Some(Viewer), cap(Some(Editor), None), Some(Editor)), Some(Viewer));
    }

    #[test]
    fn reserved_routes() {
        // what is dangerous its fragment decides (rule 8), whoever signs
        for (method, rest) in [("DELETE", &[][..]), ("DELETE", &[""][..]), ("PUT", &["cap"][..])] {
            assert_eq!(reserved(method, rest), None, "{method} {rest:?}");
        }
        for (method, rest) in [
            ("PUT", &["address"][..]),
            ("PUT", &["members", "id:00"][..]),
            ("DELETE", &["members", "npub1x"][..]),
            ("POST", &["invites"][..]),
            ("GET", &["invites"][..]),
            ("DELETE", &["invites", "ann@example.com"][..]),
            ("PUT", &["visibility"][..]),
            ("POST", &["rotate"][..]),
        ] {
            assert_eq!(reserved(method, rest), Some(Reserved::Sharing), "{method} {rest:?}");
        }
        for (method, rest) in [
            ("DELETE", &["members", "me"][..]),
            ("GET", &["members"][..]),
            ("GET", &["status"][..]),
            ("POST", &["ops", "add"][..]),
            ("POST", &["files"][..]),
            ("POST", &["deploy"][..]),
            ("PUT", &["secrets", "K"][..]),
            ("GET", &["cap"][..]),
            ("GET", &["visibility"][..]),
        ] {
            assert_eq!(reserved(method, rest), None, "{method} {rest:?}");
        }
    }

    /// Goal: Paul's decision of 2026-10-04 ("your agent can share on your
    /// behalf") and its limits. Method: the rule's two halves over each
    /// case: the router's (`agent_may_ask`, from who the agent is) and the
    /// fragment's (`agent_shares`, from its owner's share there), then the
    /// role rules over what the lent authority does.
    #[test]
    fn an_agent_shares_for_its_owner() {
        let for_owner = Sharer { for_owner: true, held: None };
        let owns = Some(Owner);
        // valid: the owner's own agent shares the owner's fragment, as its owner
        assert_eq!(agent_may_ask(Reserved::Sharing, for_owner), Ok(()));
        assert_eq!(agent_shares(for_owner, owns), Ok(Owner));
        // ...under the role rules: it adds, changes, and removes members
        assert_eq!(refuse_set_role(Some(Owner), None, Viewer), None);
        assert_eq!(refuse_set_role(Some(Owner), Some(Viewer), Editor), None);
        assert_eq!(refuse_remove(Some(Owner), false, Some(Editor)), None);
        // ...and never makes anyone owner, itself included, nor changes or removes the owner
        assert!(refuse_set_role(Some(Owner), Some(Editor), Owner).is_some());
        assert!(refuse_set_role(Some(Owner), None, Public).is_some());
        assert!(refuse_set_role(Some(Owner), Some(Owner), Viewer).is_some());
        assert!(refuse_remove(Some(Owner), false, Some(Owner)).is_some());

        // invalid: as itself, or for anyone but its owner (another
        // person's agent naming you, or your agent naming someone else)
        let not_for_owner = Sharer { for_owner: false, held: None };
        assert_eq!(agent_may_ask(Reserved::Sharing, not_for_owner), Err(ShareRefusal::NotForOwner));
        assert_eq!(agent_shares(not_for_owner, owns), Err(ShareRefusal::NotForOwner));
        // another person's agent for its own owner, on what that person only edits
        let editor = Some(Editor);
        assert_eq!(agent_shares(for_owner, editor), Err(ShareRefusal::NotOwner));
        // a fragment its owner merely edits, views, or is not in
        for role in [Some(Editor), Some(Viewer), Some(Public), None] {
            assert_eq!(agent_shares(for_owner, role), Err(ShareRefusal::NotOwner), "{role:?}");
        }
        // held below its owner, at any hold: it shares nothing above its hold
        for held in [Viewer, Editor] {
            let held = Sharer { for_owner: true, held: Some(held) };
            assert_eq!(agent_may_ask(Reserved::Sharing, held), Err(ShareRefusal::Held));
            assert_eq!(agent_shares(held, owns), Err(ShareRefusal::Held));
        }
        // and the lent authority is no role: acting for its owner it is
        // still an editor, so what needs owner (deleting) is refused there too
        let acting_for_owner = acting(Some(Owner), None, Some(Owner));
        assert_eq!(allowed(V::Members, acting_for_owner, Action::Act(Owner)), None);

        // replay: the same member PUT twice decides the same, the second
        // finding the role the first granted
        assert_eq!(agent_shares(for_owner, owns), agent_shares(for_owner, owns));
        let first = refuse_set_role(Some(Owner), None, Viewer);
        let again = refuse_set_role(Some(Owner), Some(Viewer), Viewer);
        assert_eq!((first, again), (None, None));
    }

    /// Goal: one ask (FIN-615). Someone else's ask that needs what its
    /// place doesn't lend asks the agent's owner, who answers Allow once,
    /// Always here or No; a confirm takes Yes or No and nothing else, so it
    /// is never remembered. Method: each lend against each need; each
    /// option against each ask, its name read back; decided twice.
    #[test]
    fn one_ask() {
        for (lend, spend, accounts) in [(Lend::NONE, false, false), (Lend::DEFAULT, true, false), (Lend::OWNER, true, true)] {
            for (needs, lent) in [(Lent::Spend, spend), (Lent::Accounts, accounts)] {
                let want = (!lent).then_some(Ask::Lend(needs));
                assert_eq!(lend_asks(lend, needs), want, "{lend:?} {needs:?}");
                assert_eq!(lend_asks(lend, needs), want, "again");
                assert!(needs.in_lend(needs.added_to(lend)), "always here lends it from then on");
            }
        }
        let lend = Ask::Lend(Lent::Accounts);
        let confirm = Ask::Confirm { danger: Danger::Delete, of: Whom::Asker };
        for (option, of_lend, of_confirm) in [("once", Some(Answer::Once), None), ("always", Some(Answer::Always), None), ("no", Some(Answer::No), Some(Answer::No)), ("yes", None, Some(Answer::Yes)), ("maybe", None, None)] {
            assert_eq!(Answer::of(option, lend), of_lend, "{option}");
            assert_eq!(Answer::of(option, confirm), of_confirm, "{option}");
        }
        for ask in [lend, Ask::Lend(Lent::Spend), confirm, Ask::Confirm { danger: Danger::Cap, of: Whom::AgentsOwner }] {
            assert!(ask.answers().iter().all(|a| Answer::of(a.as_str(), ask) == Some(*a)), "{ask:?}");
            assert_eq!(Lent::of_what(ask.what()).map(Ask::Lend), matches!(ask, Ask::Lend(_)).then_some(ask), "{ask:?}");
        }
    }

    /// Goal: an answer to the platform's card never starts a turn: it is
    /// `{kind: "ask_answer", option, answers}` and nothing else, so no
    /// bridge reads it as a message (Ana pressing Allow wakes her agent on
    /// no one's authority). Method: valid, each option a card takes;
    /// invalid, words (a message a bridge starts a turn on), a runtime
    /// card's `prompt_response`, an option it does not take, any field
    /// more; read twice, the same.
    #[test]
    fn a_cards_answer_starts_no_turn() {
        let answers = serde_json::json!({ "channel": "work", "seq": 7 });
        let answer = |option: &str| serde_json::json!({ "kind": "ask_answer", "option": option, "answers": answers });
        for (what, option, want) in [("accounts", "once", Answer::Once), ("spend", "always", Answer::Always), ("accounts", "no", Answer::No), ("delete", "yes", Answer::Yes), ("cap", "no", Answer::No)] {
            assert_eq!(ask_answer(&answer(option), what), Ok(want), "{what} {option}");
            assert_eq!(ask_answer(&answer(option), what), Ok(want), "again");
        }
        let bad = [
            ("words, a message a bridge starts a turn on", serde_json::json!({ "text": "Allow once", "answers": answers }), "accounts"),
            ("a message naming its kind", serde_json::json!({ "kind": "message", "text": "yes", "answers": answers }), "delete"),
            ("a runtime card's answer", serde_json::json!({ "kind": "prompt_response", "option": "once", "answers": answers }), "accounts"),
            ("with words beside it", serde_json::json!({ "kind": "ask_answer", "option": "once", "answers": answers, "text": "go on" }), "accounts"),
            ("a confirm remembered", answer("always"), "delete"),
            ("a lend confirmed", answer("yes"), "spend"),
            ("no option", serde_json::json!({ "kind": "ask_answer", "answers": answers, "x": 1 }), "spend"),
            ("an ask no card names", answer("no"), "grant"),
        ];
        for (case, body, what) in bad {
            assert!(ask_answer(&body, what).is_err(), "{case}");
        }
    }

    #[test]
    fn membership_changes() {
        assert!(refuse_set_role(Some(Owner), None, Editor).is_none());
        assert!(refuse_set_role(Some(Owner), Some(Viewer), Editor).is_none());
        assert!(refuse_set_role(Some(Editor), None, Viewer).is_some());
        assert!(refuse_set_role(Some(Owner), Some(Owner), Viewer).is_some());
        assert!(refuse_set_role(Some(Owner), None, Owner).is_some());
        assert!(refuse_set_role(Some(Owner), None, Public).is_some());
        assert!(refuse_remove(Some(Owner), false, Some(Editor)).is_none());
        assert!(refuse_remove(Some(Viewer), true, Some(Viewer)).is_none());
        assert!(refuse_remove(Some(Editor), false, Some(Viewer)).is_some());
        assert!(refuse_remove(Some(Owner), true, Some(Owner)).is_some());
        assert!(refuse_remove(Some(Owner), false, None).is_some());
    }

    /// Goal: a question is answered only by whom it asks, in their own
    /// post. Method: Ana's agent Juniper asks her on a card, and each
    /// writer answers it; an answer to a record that asks no one, or is
    /// not there, is no one's; `asks` and the poster in either form (an
    /// npub, 64 hex) are one identity; a retried post decides the same.
    #[test]
    fn a_question_is_answered_by_whom_it_asks() {
        let hex = "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d";
        let ana = crate::npub::encode(hex);
        let juniper = crate::npub::encode(&"1".repeat(64));
        let ben = crate::npub::encode(&"2".repeat(64));
        // (case, whom it asks, poster, author, whom the poster acts for, answered)
        type Row<'a> = (&'a str, Option<&'a str>, &'a str, Author, Option<&'a str>, bool);
        let rows: &[Row] = &[
            ("Ana answers her card", Some(&ana), &ana, Author::Person, None, true),
            ("Ana's signed key, as 64 hex", Some(&ana), hex, Author::Person, None, true),
            ("a card naming Ana as 64 hex", Some(hex), &ana, Author::Person, None, true),
            ("Ben answers Ana's card", Some(&ana), &ben, Author::Person, None, false),
            ("Juniper answers its own card, as itself", Some(&ana), &juniper, Author::Agent, None, false),
            ("Juniper answers its own card, for Ana", Some(&ana), &juniper, Author::Agent, Some(&ana), false),
            ("a question asking Juniper, answered by Juniper", Some(&juniper), &juniper, Author::Agent, None, true),
            ("a question asking Juniper, answered by Juniper for Ana", Some(&juniper), &juniper, Author::Agent, Some(&ana), false),
            ("app code Ana called writes the answer", Some(&ana), &ana, Author::Code, None, false),
            ("the platform writes it as Ana", Some(&ana), &ana, Author::Platform, None, false),
            ("a door relays Ana's answer", Some(&ana), &ana, Author::Door, None, false),
            ("an answer to what asks no one, is not there, or its poster may not read", None, &ana, Author::Person, None, false),
        ];
        for (case, asks, poster, author, acts_for, ok) in rows {
            assert_eq!(may_answer(*asks, poster, *author, *acts_for), *ok, "{case}");
            // replay: the same post again decides the same
            assert_eq!(may_answer(*asks, poster, *author, *acts_for), *ok, "{case}, again");
        }

        let named = |answers: Value| super::answers(&serde_json::json!({ "kind": "prompt_response", "option": "yes", "answers": answers }));
        assert_eq!(named(serde_json::json!({ "channel": "work", "seq": 12 })), Some(Ok(Answers { channel: "work".into(), seq: 12 })));
        // an `answers` naming no seq is its app's own: no question
        for own in [serde_json::json!(["a", "b"]), serde_json::json!({ "q1": "a" }), serde_json::json!("work/12"), serde_json::json!(12)] {
            assert_eq!(named(own.clone()), None, "{own}");
        }
        assert_eq!(super::answers(&serde_json::json!("a bare string body")), None);
        // one that names a seq is checked whole: a reader of either kind (a
        // JSON number read in JavaScript) finds the record the platform did
        for bad in [
            serde_json::json!({ "channel": "work", "seq": "12" }),
            serde_json::json!({ "channel": "work", "seq": 12.0 }),
            serde_json::json!({ "channel": "work", "seq": 0 }),
            serde_json::json!({ "channel": "work", "seq": -3 }),
            serde_json::json!({ "channel": "work", "seq": u64::MAX }),
            serde_json::json!({ "seq": 12 }),
            serde_json::json!({ "channel": "Work!", "seq": 12 }),
            serde_json::json!({ "channel": "work", "seq": 12, "by": "npub1ana" }),
        ] {
            assert!(named(bad.clone()).is_some_and(|r| r.is_err()), "{bad}");
        }
    }

    /// Goal: one operator test (FIN-615). Method: a key listed, the
    /// identity that is a listed key, a session's person holding one among
    /// their keys; and what proves nothing.
    #[test]
    fn an_operator_is_a_listed_identity_or_a_proven_listed_key() {
        let (k1, k2, k3) = ("1".repeat(64), "2".repeat(64), "3".repeat(64));
        let listed = vec![k1.clone()];
        let ana = crate::npub::identity_of(&k1);
        assert!(operator(&listed, None, [k1.as_str()]), "a listed key, held by no one");
        assert!(operator(&listed, Some(&ana), [k2.as_str()]), "the identity it lists, signing with another of its keys");
        assert!(operator(&listed, Some("npub1ben"), [k3.as_str(), k1.as_str()]), "a session's person, holding a listed key");
        assert!(!operator(&listed, Some("npub1ben"), [k2.as_str()]), "someone else, with a key it doesn't list");
        assert!(!operator(&listed, None, []), "nothing proven");
        assert!(!operator(&[], Some(&ana), [k1.as_str()]), "a deployment that lists none");
    }

    /// Goal: one home-owner test (FIN-1266): the person the home's config
    /// names, and no one else it lets in. Method: their email in another
    /// case, someone else's, none, and a cell that is no home.
    #[test]
    fn a_homes_owner_is_the_person_its_config_names() {
        assert!(home_owner(Some("ana@example.com"), Some("ana@example.com")));
        assert!(home_owner(Some("Ana@Example.com"), Some("ana@example.COM")), "an email's letters' case aside");
        assert!(!home_owner(Some("ana@example.com"), Some("ben@example.com")), "someone else the home lets in");
        assert!(!home_owner(Some("ana@example.com"), Some("ana@example.com.evil")), "a near miss");
        assert!(!home_owner(Some("ana@example.com"), None), "no email");
        assert!(!home_owner(None, Some("ana@example.com")), "a cell that is no home");
        assert!(!home_owner(Some(""), Some("")), "an empty owner names no one");
    }

    /// Goal: one owner test (FIN-1277). Method: the owner as an npub or as
    /// the hex of the key it was made with, either way round; someone else,
    /// and an anonymous visitor.
    #[test]
    fn the_owner_is_one_identity_however_it_is_spelled() {
        let (k1, k2) = ("1".repeat(64), "2".repeat(64));
        let ana = crate::npub::identity_of(&k1);
        assert!(owner_is(&ana, &ana), "the same npub");
        assert!(owner_is(&k1, &ana) && owner_is(&ana, &k1), "its key's hex, on either side");
        assert!(owner_is(&k1, &k1), "the same hex");
        assert!(!owner_is(&crate::npub::identity_of(&k2), &ana) && !owner_is(&k2, &ana), "someone else, spelled either way");
        let anon = "anon:0123456789abcdef0123456789abcdef";
        assert!(owner_is(anon, anon) && !owner_is(anon, &ana), "an anonymous visitor is only itself");
        assert!(!owner_is("", &ana), "no one");
    }

    #[test]
    fn app_authority_is_current_and_scoped_to_one_org() {
        let org = "org-0123456789abcdef";
        let from = super::Owner::Org(org.into());
        let to = super::Owner::Person(crate::npub::encode(&"ab".repeat(32)));
        assert!(may_offer_app(&from, &to, "admin", Some(org), Some(org)));
        assert!(!may_offer_app(&from, &to, "admin", Some(org), None));
        assert!(may_offer_app(&to, &from, &to.name(), Some(org), None));
        assert!(!may_offer_app(&to, &from, &to.name(), None, None));
        assert_eq!(app_roles(Some(&from.name()), org, false, true, None, None), (None, Some(Role::Owner)));
        assert_eq!(app_roles(Some(&from.name()), org, true, false, Some(Role::Editor), None), (Some(Role::Owner), None));
        assert_eq!(app_roles(Some(&from.name()), "another", true, false, None, None), (None, None));
        assert!(!may_leave_org(crate::org::Change::EndOrg, org, Some("another")));
        assert!(may_leave_org(crate::org::Change::EndOrg, org, Some(org)));
    }

    /// Goal: one billing-admin test (FIN-615). Method: an admin's row, of
    /// their own org or another, and a seat holder's.
    #[test]
    fn an_org_admin_is_an_admins_row_of_that_org() {
        assert!(org_admin(true, "org-a", None), "an admin, of their org");
        assert!(org_admin(true, "org-a", Some("org-a")), "of the org named");
        assert!(!org_admin(true, "org-a", Some("org-b")), "never of another org");
        assert!(!org_admin(false, "org-a", Some("org-a")), "a seat holder is no admin");
    }

    /// Goal: one guest test (FIN-615; decisions 49 and 53). Method: a plan
    /// of its own or none, and a seat good, past due or canceled.
    #[test]
    fn a_guest_has_no_plan_or_a_canceled_seat() {
        assert!(guest(Plan::Guest, SeatState::Active), "never had a plan");
        assert!(!guest(Plan::Seat, SeatState::Active), "a seat, or the deployment's plan for everyone");
        assert!(!guest(Plan::SeatAlwaysOn, SeatState::PastDue), "past due is good");
        let ended = crate::org::desired(None);
        assert!(guest(Plan::SeatAlwaysOn, ended.seat) && guest(Plan::Seat, ended.seat), "a seat that ended: whatever plan it left");
        let lapsed = crate::org::desired(Some(crate::org::Held { kind: fragment_proto::org::SeatKind::Seat, comped: false, status: Some(crate::org::Status::Canceled), sleeps: false }));
        assert!(guest(Plan::Seat, lapsed.seat), "a seat whose org stopped paying");
    }

    /// A woke trigger starts for someone signed whom the fragment answers,
    /// and for no one it refuses or anyone unsigned (FIN-660).
    #[test]
    fn a_wake_is_someone_the_fragment_answers() {
        let signed = |member| Standing { member, signed: true, ..Standing::default() };
        // valid: a member, on any visibility; anyone signed, on a public fragment
        for v in [V::Members, V::Link, V::Public] {
            for role in [Viewer, Editor, Owner] {
                assert!(wakes(v, signed(Some(role))), "a {role:?} on {v:?}");
            }
        }
        assert!(wakes(V::Public, signed(None)), "a signed visitor to a public fragment");
        assert!(wakes(V::Members, Standing { owns_member_agent: true, ..signed(None) }), "a person whose agent is in reads");
        // invalid: a signed stranger the route refuses, and anyone unsigned
        assert!(!wakes(V::Members, signed(None)), "a stranger to a members-only fragment");
        assert!(!wakes(V::Link, signed(None)), "a stranger without the link");
        // the share link lends a wake nothing, whatever standing says of it
        // (the Worker reads it without the link): a link holder who is no
        // member wakes no link fragment
        assert!(!wakes(V::Link, Standing { link: true, ..signed(None) }), "a link holder on a link fragment");
        assert!(!wakes(V::Members, Standing { link: true, ..signed(None) }), "a link holder on a members-only fragment");
        // a signed visitor to a public fragment wakes it, though a route
        // that needs a viewer (`status`) refuses them after
        assert!(wakes(V::Public, Standing { link: true, ..signed(None) }), "a public fragment's visitor, link or not");
        for v in [V::Members, V::Link, V::Public] {
            assert!(!wakes(v, Standing { signed: false, ..signed(None) }), "unsigned on {v:?}");
        }
        // an agent acting for someone wakes as it may read
        let agent = |cap| Standing { cap: Some(cap), ..signed(Some(Editor)) };
        assert!(!wakes(V::Members, agent(Cap { agent: None, owner: None })), "an agent whose cap lends nothing");
        assert!(wakes(V::Members, agent(Cap { agent: Some(Viewer), owner: None })), "an agent that is itself a member");
    }

    /// Goal: nobody reaches a fragment by naming it, and everyone reaches
    /// what their standing gives (FIN-584, the CASA lab's IDOR check;
    /// docs/security/access-control.md). Method: every standing a request
    /// can bring (member or not at each role, the share link or not,
    /// signed or not, an agent of theirs in it or not, an agent acting for
    /// them with each cap and hold, an agent beside its person, a
    /// connector, its owner in person, its door's agent), on every
    /// visibility, reading and acting, against every role a route may need, compared with a model
    /// of the rules written from their prose: who is no member has the
    /// visibility's floor (nothing on `members`; a viewer with the link on
    /// `link`; `public`, or viewer with the link, on `public`), and a
    /// person whose agent is in reads, never acts, as a viewer; an agent
    /// acting for someone holds the lower of their role and its cap (its
    /// own membership or the floor, or its owner's membership, the higher,
    /// never above editor); a hold caps an agent acting for someone, or
    /// one beside its person; on a connector everyone but its owner in
    /// person is at most a viewer (its door's agent too: its one exception
    /// is an upload, not a read or an act). Each request is allowed exactly
    /// when the model's role reaches its need, at that role, and none asks
    /// (only a dangerous action does); a refusal asks to sign in only
    /// someone unsigned. A woke trigger starts (`wakes`, FIN-660) exactly
    /// for a signer whose standing, its share link left out, reads at the
    /// floor. So a rule that grants more (an agent its owner's editor role
    /// past an empty or viewer cap, a stranger's wake) and one that grants
    /// less (refusing everyone) both fail here.
    #[test]
    fn no_one_reaches_more_than_their_own_standing_gives() {
        let roles = [Public, Viewer, Editor, Owner];
        let members = [None, Some(Viewer), Some(Editor), Some(Owner)];
        let caps: Vec<Option<Cap>> = std::iter::once(None).chain(members.iter().flat_map(|a| members.iter().map(move |o| Some(Cap { agent: *a, owner: *o })))).collect();
        // the role a standing gives on a visibility, read or acting, as the
        // rules' prose says it (`None`: nothing)
        let model = |standing: Standing, visibility: Visibility, read: bool| -> Option<Role> {
            let floor = match (visibility, standing.link) {
                (V::Members, _) | (V::Link, false) => None,
                (V::Link, true) | (V::Public, true) => Some(Viewer),
                (V::Public, false) => Some(Public),
            };
            let through_agent = (standing.owns_member_agent && read).then_some(Viewer);
            let own = standing.member.or(floor.max(through_agent));
            let lent = standing.cap.map(|c| c.agent.or(floor).max(c.owner).map(|r| r.min(AGENT_ROLE_MAX)));
            let role = match lent {
                None => own,
                Some(lent) => own.min(lent),
            };
            let role = match (standing.cap.is_some() || standing.beside_person, standing.held) {
                (true, Some(h)) => role.map(|r| r.min(h)),
                _ => role,
            };
            match standing.connector && !standing.owner_in_person {
                true => role.map(|r| r.min(Viewer)),
                false => role,
            }
        };
        let (mut asked, mut allowed, mut wakes_asked, mut woke) = (0, 0, 0, 0);
        for cap in caps {
            for member in members {
                for held in [None, Some(Viewer), Some(Editor)] {
                    for bits in 0..128u8 {
                        let bit = |n: u8| bits & (1 << n) != 0;
                        let standing = Standing {
                            member,
                            owns_member_agent: bit(0),
                            link: bit(1),
                            signed: bit(2),
                            cap,
                            held,
                            beside_person: bit(3),
                            connector: bit(4),
                            owner_in_person: bit(5),
                            door_agent: bit(6),
                        };
                        for visibility in [V::Members, V::Link, V::Public] {
                            // a woke trigger: a signer the fragment answers at
                            // its floor, the share link never counted
                            let wake = standing.signed && model(Standing { link: false, ..standing }, visibility, true).is_some();
                            assert_eq!(wakes(visibility, standing), wake, "a wake, {wake}: {standing:?} {visibility:?}");
                            wakes_asked += 1;
                            woke += usize::from(wake);
                            for read in [true, false] {
                                let expected = model(standing, visibility, read);
                                for needs in roles {
                                    asked += 1;
                                    let action = if read { Action::Read(needs) } else { Action::Act(needs) };
                                    let at = format!("{standing:?} {visibility:?} {action:?}");
                                    match (decide(&Facts { visibility, standing, action }), expected) {
                                        (Verdict::Allow(role), Some(e)) if e >= needs => {
                                            assert_eq!(role, e, "allowed at another role than its standing gives: {at}");
                                            allowed += 1;
                                        }
                                        (Verdict::Allow(role), _) => panic!("allowed {role:?}, more than {expected:?}: {at}"),
                                        (Verdict::Refuse(r), Some(e)) if e >= needs => panic!("{r:?}, though its standing gives {e:?}: {at}"),
                                        (Verdict::Refuse(r), _) => assert_eq!(r.sign_in, !standing.signed, "a refusal asks to sign in exactly the unsigned: {at}"),
                                        (Verdict::Ask(ask), _) => panic!("asked {ask:?}: only a dangerous action asks: {at}"),
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(asked, 17 * 4 * 3 * 128 * 3 * 2 * 4, "every standing, visibility, purpose and need was asked");
        assert!(allowed > 0 && allowed < asked, "some allowed and some refused: {allowed} of {asked}");
        assert_eq!(wakes_asked, 17 * 4 * 3 * 128 * 3, "every standing and visibility was asked whether it wakes");
        assert!(woke > 0 && woke < wakes_asked, "some woke and some did not: {woke} of {wakes_asked}");
        // the cases the model is for, by name
        let decided = |visibility, standing, action| decide(&Facts { visibility, standing, action });
        let as_agent = |member, cap| Standing { member, signed: true, cap: Some(cap), ..Standing::default() };
        let empty = Cap { agent: None, owner: None };
        let viewer_cap = Cap { agent: None, owner: Some(Viewer) };
        let editor_cap = Cap { agent: None, owner: Some(Editor) };
        assert!(matches!(decided(V::Members, as_agent(Some(Editor), empty), Action::Act(Viewer)), Verdict::Refuse(_)), "an empty cap lends an editor's agent nothing");
        assert!(matches!(decided(V::Members, as_agent(Some(Editor), viewer_cap), Action::Act(Editor)), Verdict::Refuse(_)), "a viewer's cap is no editor's");
        assert_eq!(decided(V::Members, as_agent(Some(Editor), viewer_cap), Action::Read(Viewer)), Verdict::Allow(Viewer));
        assert_eq!(decided(V::Members, as_agent(Some(Editor), editor_cap), Action::Act(Editor)), Verdict::Allow(Editor));
        assert_eq!(decided(V::Members, as_agent(Some(Owner), Cap { agent: None, owner: Some(Owner) }), Action::Act(Editor)), Verdict::Allow(Editor), "an agent's role stops at editor");
        let person = |member| Standing { member, signed: true, ..Standing::default() };
        assert_eq!(decided(V::Members, person(Some(Viewer)), Action::Read(Viewer)), Verdict::Allow(Viewer));
        assert_eq!(decided(V::Members, person(Some(Editor)), Action::Act(Editor)), Verdict::Allow(Editor));
        assert_eq!(decided(V::Members, person(Some(Owner)), Action::Act(Owner)), Verdict::Allow(Owner));
        assert_eq!(decided(V::Public, person(None), Action::Read(Public)), Verdict::Allow(Public));
        assert!(matches!(decided(V::Members, person(None), Action::Read(Public)), Verdict::Refuse(_)), "a stranger reaches no members-only fragment");
    }

    // Goal: a deployment that shares nothing beyond its members (a private
    // home, FIN-1254 gap 6) serves every fragment as members only, whatever
    // its owner set, refuses link and public at its making and after, and
    // makes a new app members only; unset, nothing changes.
    #[test]
    fn a_home_shares_nothing_beyond_its_members() {
        const ALL: [Visibility; 3] = [V::Members, V::Link, V::Public];
        // valid: unset, blank and `members`
        assert_eq!(Shareable::parse(None), Ok(Shareable::AsSet));
        assert_eq!(Shareable::parse(Some("  ")), Ok(Shareable::AsSet));
        assert_eq!(Shareable::parse(Some(" members ")), Ok(Shareable::MembersOnly));
        assert_eq!(Shareable::default(), Shareable::AsSet, "a deployment that names none shares as each owner sets it");
        for s in [Shareable::AsSet, Shareable::MembersOnly] {
            assert_eq!(Shareable::parse(s.var()), Ok(s), "{s:?} reads back as a fleet writes it");
        }
        // invalid: any other word is a broken deploy, said with its value
        for bad in ["link", "public", "Members", "on", "members,link"] {
            let e = Shareable::parse(Some(bad)).expect_err(bad);
            assert!(e.contains("FRAGMENT_SHARING") && e.contains(bad), "{e}");
        }
        for v in ALL {
            // unset: each is served and set as its owner says
            assert_eq!(Shareable::AsSet.served(v), v);
            assert!(Shareable::AsSet.allows(v));
            // members only: served as members, and only members is set
            assert_eq!(Shareable::MembersOnly.served(v), V::Members, "{v:?} is served as members only");
            assert_eq!(Shareable::MembersOnly.allows(v), v == V::Members, "{v:?}");
            for s in [Shareable::AsSet, Shareable::MembersOnly] {
                assert!(s.allows(s.served(v)), "{s:?} serves only what it allows");
            }
        }
        // a new app, whose template's default is its link, is members only
        assert_eq!(Visibility::made_from(Some("todo")), V::Link);
        assert_eq!(Shareable::MembersOnly.served(Visibility::made_from(Some("todo"))), V::Members);
        assert_eq!(Shareable::AsSet.served(Visibility::made_from(None)), V::Link, "unset, a new app is still its link's");
        // an app set to link or public before: no outsider reaches it, by
        // its link or as anyone, and its members still do
        let home = Shareable::MembersOnly;
        for set in [V::Link, V::Public] {
            let served = home.served(set);
            assert_eq!(allowed(served, st(None, true, false), Action::Read(Public)), None, "{set:?}: its link opens nothing");
            assert_eq!(allowed(served, st(None, true, true), Action::Read(Viewer)), None, "{set:?}: nor for someone signed in");
            assert_eq!(allowed(served, st(None, false, false), Action::Read(Public)), None, "{set:?}: no one is let in as anyone");
            assert_eq!(allowed(served, st(Some(Viewer), false, true), Action::Read(Viewer)), Some(Viewer), "{set:?}: a member still reads it");
            assert_eq!(allowed(served, st(Some(Owner), false, true), Action::Act(Owner)), Some(Owner), "{set:?}: its owner still owns it");
            // and as each owner sets it, the same standing was let in
            assert!(allowed(Shareable::AsSet.served(set), st(None, true, false), Action::Read(Public)).is_some(), "{set:?} unset opens by its link");
        }
    }

    /// `may_use` (FIN-1277): a person's members-only app holds what they
    /// lent it on anyone's run, shared or not; their reach only while it
    /// is theirs alone, on their own run in person; an org's, a linked or
    /// public one, or an unmade connector, nothing.
    #[test]
    fn an_app_holds_what_its_owner_lent_it_for_everyone_it_is_shared_with() {
        let app = |person_owned, visibility, unmade| Hand::App(App { person_owned, visibility, unmade });
        let mine = app(true, V::Members, false);
        let reach = |in_person, alone| What::Reach { in_person, alone };
        // valid: what they lent it, whoever's run (a member's, an agent's
        // for someone else, a trigger's), shared or not; and their reach
        // on their own run in person, while it is theirs alone
        assert_eq!(may_use(mine, What::Lent), Ok(()));
        assert_eq!(may_use(mine, reach(true, true)), Ok(()));
        // invalid: their reach on anyone else's run (their agent's too),
        // or once it is not theirs alone (someone else in it, or their code)
        for (in_person, alone) in [(false, true), (true, false), (false, false)] {
            assert_eq!(may_use(mine, reach(in_person, alone)), Err(NotUsable::NotAlone), "{in_person} {alone}");
        }
        // the bound, the same for each use: no person, unmade, linked
        for what in [What::Lent, reach(true, true), reach(false, false)] {
            assert_eq!(may_use(app(false, V::Members, false), what), Err(NotUsable::NoPerson), "{what:?}");
            assert_eq!(may_use(app(true, V::Members, true), what), Err(NotUsable::Unmade), "{what:?}");
            for v in [V::Link, V::Public] {
                assert_eq!(may_use(app(true, v, false), what), Err(NotUsable::Linked), "{what:?} {v:?}");
            }
        }
        // each refusal says itself, in its own words
        let all = [NotUsable::NoPerson, NotUsable::Linked, NotUsable::Unmade, NotUsable::NotAlone, NotUsable::Unlent(Lent::Spend), NotUsable::Unlent(Lent::Accounts), NotUsable::Narrowed];
        let words: std::collections::BTreeSet<_> = all.iter().map(|n| n.message()).collect();
        assert_eq!(words.len(), all.len());
    }

    /// `may_use` (FIN-1277) for their agent: all they granted it on their
    /// own ask or no one's (an overnight job they set up: no one else's
    /// ask is open); on someone else's, only what its place lends, else a
    /// card; never a provider they narrowed it from (decision 44), nor
    /// reading as them. The lend is asked first: a card, then narrowing.
    #[test]
    fn an_agent_uses_what_its_owner_granted_it_and_on_another_ask_what_its_place_lends() {
        let agent = |lend, takes, narrowed| Hand::Agent(Agent { lend, takes, narrowed });
        let (spend_only, accounts_only) = (Lend { spend: true, accounts: false }, Lend { spend: false, accounts: true });
        for takes in [Lent::Spend, Lent::Accounts] {
            // valid: their own ask or no one's, and a place that lends it
            assert_eq!(may_use(agent(None, takes, false), What::Lent), Ok(()), "{takes:?}");
            assert_eq!(may_use(agent(Some(Lend::OWNER), takes, false), What::Lent), Ok(()), "{takes:?}");
            // invalid: a place that lends none of it asks them; narrowed away, refused
            assert_eq!(may_use(agent(Some(Lend::NONE), takes, false), What::Lent), Err(NotUsable::Unlent(takes)), "{takes:?}");
            assert_eq!(may_use(agent(None, takes, true), What::Lent), Err(NotUsable::Narrowed), "{takes:?}");
            // the card before the narrowing: the place's lend is asked first
            assert_eq!(may_use(agent(Some(Lend::NONE), takes, true), What::Lent), Err(NotUsable::Unlent(takes)), "{takes:?}");
            // never as them
            assert_eq!(may_use(agent(None, takes, false), What::Reach { in_person: true, alone: true }), Err(NotUsable::NotAlone), "{takes:?}");
        }
        // each kind lent on its own
        assert_eq!(may_use(agent(Some(spend_only), Lent::Spend, false), What::Lent), Ok(()));
        assert_eq!(may_use(agent(Some(spend_only), Lent::Accounts, false), What::Lent), Err(NotUsable::Unlent(Lent::Accounts)));
        assert_eq!(may_use(agent(Some(accounts_only), Lent::Accounts, false), What::Lent), Ok(()));
        assert_eq!(may_use(agent(Some(accounts_only), Lent::Spend, false), What::Lent), Err(NotUsable::Unlent(Lent::Spend)));
    }
}
