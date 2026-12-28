//! The payer rule: a table of the cases people meet, every cause a small
//! world builds checked against the rule's invariants, and the old call
//! sites' own derivations (as master `18ddfd510` wrote them, each beside
//! its path) checked against the rule across that world, with the one
//! outcome the rule changes named.

use super::*;
use crate::npub;

/// The world: two people (one spelled both ways), an agent of each, a
/// fragment's own key, and an org.
struct World {
    ana: String,
    ana_hex: String,
    ben: String,
    juniper: String,
    fred: String,
    key: String,
    org: String,
}

fn world() -> World {
    let ana_hex = "aa".repeat(32);
    World {
        ana: npub::identity_of(&ana_hex),
        ana_hex,
        ben: npub::identity_of(&"bb".repeat(32)),
        juniper: npub::identity_of(&"cc".repeat(32)),
        fred: npub::identity_of(&"dd".repeat(32)),
        key: "ee".repeat(32),
        org: format!("{ORG_LEDGER_PREFIX}org-0123456789abcdef"),
    }
}

/// An agent as a signer is: its id, its owner, and the `for` it names
/// (raw: its owner, or another by a mandate).
#[derive(Clone, Copy)]
struct Agent<'a> {
    id: &'a str,
    owner: &'a str,
    acting_for: Option<&'a str>,
}

impl<'a> Agent<'a> {
    /// `Signed::other_asker` (cell/src/routed.rs).
    fn other(self) -> Option<&'a str> {
        self.acting_for.filter(|a| !owner_is(a, self.owner))
    }

    fn spender(self) -> Spender<'a> {
        Spender::Agent { id: self.id, owner: self.owner, other: self.other() }
    }
}

/// A signer, or no one.
#[derive(Clone, Copy)]
enum Signer<'a> {
    Person(&'a str),
    Agent(Agent<'a>),
}

impl<'a> Signer<'a> {
    fn spender(self) -> Spender<'a> {
        match self {
            Signer::Person(p) => Spender::Person(p),
            Signer::Agent(a) => a.spender(),
        }
    }
}

fn agents(w: &World) -> Vec<Agent<'_>> {
    let mut out = vec![];
    for (id, owner, other) in [(&w.juniper, &w.ana, &w.ben), (&w.fred, &w.ben, &w.ana)] {
        let owner_hex = if owner == &w.ana { w.ana_hex.as_str() } else { owner.as_str() };
        for acting_for in [None, Some(owner.as_str()), Some(owner_hex), Some(other.as_str())] {
            out.push(Agent { id, owner, acting_for });
        }
    }
    out
}

fn signers(w: &World) -> Vec<Signer<'_>> {
    let mut out: Vec<Signer<'_>> = [&w.ana, &w.ana_hex, &w.ben, &w.key].into_iter().map(|p| Signer::Person(p)).collect();
    out.extend(agents(w).into_iter().map(Signer::Agent));
    out
}

/// Fragments owned by each: Ana (both spellings), Ben, and the org.
fn owners(w: &World) -> [&str; 4] {
    [&w.ana, &w.ana_hex, &w.ben, &w.org]
}

fn within(owner: &str) -> Within<'_> {
    Within { fragment: "notes--x1", owner }
}

fn bill(payer: &str, spend: Spend, agent: Option<&str>, fragment: Option<&str>, cap: Cap) -> Bill {
    Bill { payer: payer.to_string(), spend, agent: agent.map(str::to_string), fragment: fragment.map(str::to_string), cap }
}

fn owners_cap(owner: &str) -> Cap {
    Cap::Owners { owner: owner.to_string(), fragment: "notes--x1".to_string() }
}

#[test]
fn the_cases_people_meet() {
    let w = world();
    let (ana, ben, juniper, fred) = (w.ana.as_str(), w.ben.as_str(), w.juniper.as_str(), w.fred.as_str());
    let juniper_as_herself = Spender::Agent { id: juniper, owner: ana, other: None };
    let juniper_for_ben = Spender::Agent { id: juniper, owner: ana, other: Some(ben) };
    let fred_as_himself = Spender::Agent { id: fred, owner: ben, other: None };
    let cases = [
        // an agent's call with no fragment named bills its owner, uncapped
        (Cause::Call { by: juniper_as_herself, within: None }, bill(ana, Spend::AgentTurn, Some(juniper), None, Cap::Unheld)),
        // in its owner's fragment: counted there, passing the cap
        (Cause::Call { by: juniper_as_herself, within: Some(within(ana)) }, bill(ana, Spend::AgentTurn, Some(juniper), Some("notes--x1"), Cap::Unheld)),
        // its owner spelled as a key is its owner
        (Cause::Call { by: juniper_as_herself, within: Some(within(&w.ana_hex)) }, bill(ana, Spend::AgentTurn, Some(juniper), Some("notes--x1"), Cap::Unheld)),
        // acting for another there (a mandate): its owner pays, under the cap
        (Cause::Call { by: juniper_for_ben, within: Some(within(ana)) }, bill(ana, Spend::AgentTurn, Some(juniper), Some("notes--x1"), Cap::Payers)),
        // in another's fragment: its owner pays, and that owner's cap is asked
        (Cause::Call { by: fred_as_himself, within: Some(within(ana)) }, bill(ben, Spend::AgentTurn, Some(fred), None, owners_cap(ana))),
        // in an org's: the agent's owner pays (decision 67), the org's cap asked
        (Cause::Call { by: fred_as_himself, within: Some(within(&w.org)) }, bill(ben, Spend::AgentTurn, Some(fred), None, owners_cap(&w.org))),
        // a person's own call
        (Cause::Call { by: Spender::Person(ben), within: None }, bill(ben, Spend::AgentTurn, None, None, Cap::Unheld)),
        // a job's step by its owner, by their agent, by another's agent, by another
        (Cause::Work { by: Hand::Spender(Spender::Person(ana)), within: within(ana) }, bill(ana, Spend::AiStep, None, Some("notes--x1"), Cap::Unheld)),
        (Cause::Work { by: Hand::Spender(juniper_as_herself), within: within(ana) }, bill(ana, Spend::AiStep, Some(juniper), Some("notes--x1"), Cap::Unheld)),
        (Cause::Work { by: Hand::Spender(juniper_for_ben), within: within(ana) }, bill(ana, Spend::AiStep, Some(juniper), Some("notes--x1"), Cap::Payers)),
        (Cause::Work { by: Hand::Spender(fred_as_himself), within: within(ana) }, bill(ana, Spend::AiStep, Some(fred), Some("notes--x1"), Cap::Payers)),
        (Cause::Work { by: Hand::Spender(Spender::Person(ben)), within: within(ana) }, bill(ana, Spend::AiStep, None, Some("notes--x1"), Cap::Payers)),
        // by the fragment's own key (a cron's, an inbox's), by no one, by its app
        (Cause::Work { by: Hand::Spender(Spender::Person(&w.key)), within: within(ana) }, bill(ana, Spend::AiStep, None, Some("notes--x1"), Cap::Payers)),
        (Cause::Work { by: Hand::Anyone, within: within(ana) }, bill(ana, Spend::AiStep, None, Some("notes--x1"), Cap::Payers)),
        (Cause::Work { by: Hand::App, within: within(ana) }, bill(ana, Spend::AiStep, None, Some("notes--x1"), Cap::Unheld)),
        // an org's fragment: the org pays, every hand capped, naming the
        // agent that started it (an app's step is its app's)
        (Cause::Work { by: Hand::Spender(fred_as_himself), within: within(&w.org) }, bill(&w.org, Spend::AiStep, Some(fred), Some("notes--x1"), Cap::Payers)),
        (Cause::Work { by: Hand::App, within: within(&w.org) }, bill(&w.org, Spend::AiStep, None, Some("notes--x1"), Cap::Payers)),
        // hosting bills the owner, a person or an org; a computer its person
        (Cause::Hosting { owner: &w.org }, bill(&w.org, Spend::Write, None, None, Cap::Unheld)),
        (Cause::Hosting { owner: ana }, bill(ana, Spend::Write, None, None, Cap::Unheld)),
        (Cause::Computer { owner: ben }, bill(ben, Spend::Wake, None, None, Cap::Unheld)),
        // a making bills its new owner, a person or an org
        (Cause::Making { owner: &w.org }, bill(&w.org, Spend::Create, None, None, Cap::Unheld)),
        (Cause::Making { owner: ben }, bill(ben, Spend::Create, None, None, Cap::Unheld)),
    ];
    for (cause, want) in cases {
        assert_eq!(payer(&cause), want, "{cause:?}");
        // the same cause again is the same answer: the rule keeps nothing
        assert_eq!(payer(&cause), want, "{cause:?} again");
    }
}

/// The asks a bill makes of the ledgers: its own (`may_spend`'s fragment)
/// and another owner's (`fragment_open`).
#[test]
fn a_bill_asks_whose_cap_holds_it() {
    let w = world();
    let mine = payer(&Cause::Work { by: Hand::Anyone, within: within(&w.ana) });
    assert_eq!((mine.capped(), mine.open()), (Some("notes--x1"), None));
    let theirs = payer(&Cause::Call { by: Spender::Person(&w.ben), within: Some(within(&w.ana)) });
    assert_eq!((theirs.capped(), theirs.open()), (None, Some((w.ana.as_str(), "notes--x1"))));
    let own = payer(&Cause::Call { by: Spender::Person(&w.ana), within: Some(within(&w.ana)) });
    assert_eq!((own.capped(), own.open()), (None, None));
}

/// Every cause the world builds keeps the rule's promises.
#[test]
fn every_cause_keeps_its_promises() {
    let w = world();
    let mut causes = vec![];
    for s in signers(&w) {
        causes.push(Cause::Call { by: s.spender(), within: None });
        for owner in owners(&w) {
            causes.push(Cause::Call { by: s.spender(), within: Some(within(owner)) });
            causes.push(Cause::Work { by: Hand::Spender(s.spender()), within: within(owner) });
        }
    }
    for owner in owners(&w) {
        causes.extend([Cause::Work { by: Hand::Anyone, within: within(owner) }, Cause::Work { by: Hand::App, within: within(owner) }, Cause::Hosting { owner }, Cause::Making { owner }]);
    }
    causes.extend([&w.ana, &w.ben].map(|owner| Cause::Computer { owner }));
    assert!(causes.len() > 100, "the world builds every shape: {}", causes.len());
    for cause in &causes {
        let b = payer(cause);
        // an agent's call never bills an org (decision 67), nor names one
        if let Cause::Call { by: Spender::Agent { id, owner, .. }, .. } = cause {
            assert!(!is_org(&b.payer), "{cause:?}");
            assert_eq!(b.payer, *owner, "{cause:?}");
            assert_eq!(b.agent.as_deref(), Some(*id), "{cause:?}");
        }
        // nor does any call, or any computer
        if matches!(cause, Cause::Call { .. } | Cause::Computer { .. }) {
            assert!(!is_org(&b.payer), "{cause:?}");
        }
        // an org is asked no agent's turn and no wake, and in its fragment
        // no hand passes its cap
        if is_org(&b.payer) {
            assert!(matches!(b.spend, Spend::AiStep | Spend::Write | Spend::Create), "{cause:?}");
            if b.fragment.is_some() {
                assert_eq!(b.cap, Cap::Payers, "{cause:?}");
            }
        }
        // the spend is its cause's
        let spend = match cause {
            Cause::Call { .. } => Spend::AgentTurn,
            Cause::Work { .. } => Spend::AiStep,
            Cause::Hosting { .. } => Spend::Write,
            Cause::Making { .. } => Spend::Create,
            Cause::Computer { .. } => Spend::Wake,
        };
        assert_eq!(b.spend, spend, "{cause:?}");
        // a fragment's work is its owner's to pay, on its own ledger, naming
        // the agent that started it
        if let Cause::Work { by, within } = cause {
            assert_eq!(b.payer, within.owner, "{cause:?}");
            assert_eq!(b.agent.as_deref(), agent_of(*by), "{cause:?}");
            assert_eq!(b.fragment.as_deref(), Some(within.fragment), "{cause:?}");
            assert_eq!(b.open(), None, "{cause:?}");
        }
        // a spend in another's fragment counts in none of the payer's
        if let Some((owner, fragment)) = b.open() {
            assert!(!owner_is(&b.payer, owner), "{cause:?}");
            assert_eq!(fragment, "notes--x1");
            assert_eq!(b.fragment, None, "{cause:?}");
        }
        // passing the cap in a fragment is the owner's own hand alone
        if b.fragment.is_some() && b.cap == Cap::Unheld {
            let by = match *cause {
                Cause::Call { by, .. } => Hand::Spender(by),
                Cause::Work { by, .. } => by,
                Cause::Hosting { .. } | Cause::Making { .. } | Cause::Computer { .. } => unreachable!("no fragment"),
            };
            let in_person = matches!(by, Hand::Spender(Spender::Person(p)) if owner_is(p, &b.payer));
            let their_agent = matches!(by, Hand::Spender(Spender::Agent { owner, other: None, .. }) if owner_is(owner, &b.payer));
            assert!(in_person || their_agent || by == Hand::App, "{cause:?}");
        }
    }
}

#[test]
#[should_panic(expected = "never an org")]
fn an_agent_owned_by_an_org_is_a_contradiction() {
    let w = world();
    payer(&Cause::Call { by: Spender::Agent { id: &w.juniper, owner: &w.org, other: None }, within: None });
}

#[test]
#[should_panic(expected = "a computer is a person's")]
fn a_computer_owned_by_an_org_is_a_contradiction() {
    let w = world();
    payer(&Cause::Computer { owner: &w.org });
}

/// The old call sites, each its own derivation, as master `6901e74bc`
/// wrote them: what each asked of which ledger, and what it billed.
mod old {
    use crate::ledger::Spend;
    use crate::permit;

    /// What a spend asked and billed: the payer, the agent its row names,
    /// the payer's own fragment it counted in, the fragment named in the
    /// payer's `may_spend`, the owner and fragment asked `fragment_open`,
    /// and the spend asked.
    pub type Asked = (String, Option<String>, Option<String>, Option<String>, Option<(String, String)>, Spend);

    /// cell/src/models.rs `InFragment`.
    pub struct InFragment<'a> {
        pub name: &'a str,
        pub owner: &'a str,
        pub by_owner: bool,
    }

    /// cell/src/pipe.rs `gate`, and the bill models.rs `gate` made of it.
    pub fn pipe(payer: &str, agent: Option<&str>, fragment: Option<&InFragment<'_>>) -> Asked {
        let own = fragment.filter(|f| permit::owner_is(payer, f.owner));
        let capped = own.filter(|f| !f.by_owner).map(|f| f.name.to_string());
        let open = fragment.filter(|f| !permit::owner_is(payer, f.owner) && !f.by_owner).map(|f| (f.owner.to_string(), f.name.to_string()));
        (payer.to_string(), agent.map(str::to_string), own.map(|f| f.name.to_string()), capped, open, Spend::AgentTurn)
    }

    /// cell/src/models.rs `caller`: an agent's call on the model route, a
    /// decision, embeddings (its owner pays; `fragment` one it is in).
    pub fn model_route(agent: &str, owner: &str, acting_for: Option<&str>, fragment: Option<(&str, &str)>) -> Asked {
        let fragment = fragment.map(|(name, whose)| {
            let for_owner = acting_for.is_none_or(|asker| permit::owner_is(asker, owner));
            let by_owner = permit::owner_is(whose, owner) && for_owner;
            InFragment { name, owner: whose, by_owner }
        });
        pipe(owner, Some(agent), fragment.as_ref())
    }

    /// cell/src/searchable.rs `asker` and `By::asker`: who pays (`None`:
    /// no one, an anonymous reader) and the agent asking.
    pub fn asker(by: Option<super::Signer<'_>>, app: bool, owner: &str) -> (Option<String>, Option<String>) {
        if app {
            return (Some(owner.to_string()), None);
        }
        match by {
            None => (None, None),
            Some(super::Signer::Agent(a)) => (Some(a.owner.to_string()), Some(a.id.to_string())),
            Some(super::Signer::Person(p)) => (Some(p.to_string()), None),
        }
    }

    /// cell/src/searchable.rs `search_write`: a source's embeddings, paid
    /// by the fragment's owner.
    pub fn search_write(by: Option<super::Signer<'_>>, app: bool, name: &str, owner: &str) -> Asked {
        let (payer, agent) = asker(by, app, owner);
        let acts_for_another = !app && matches!(by, Some(super::Signer::Agent(a)) if a.acting_for.is_some_and(|f| !permit::owner_is(f, owner)));
        let by_owner = payer.as_deref().is_some_and(|p| permit::owner_is(p, owner)) && !acts_for_another;
        pipe(owner, agent.as_deref(), Some(&InFragment { name, owner, by_owner }))
    }

    /// cell/src/searchable.rs `search_embed_question`: a question's
    /// embedding, paid by its asker; none for an anonymous reader.
    pub fn search_question(by: Option<super::Signer<'_>>, app: bool, name: &str, owner: &str) -> Option<Asked> {
        let (payer, agent) = asker(by, app, owner);
        let payer = payer?;
        let fragment = InFragment { name, owner, by_owner: permit::owner_is(&payer, owner) };
        Some(pipe(&payer, agent.as_deref(), Some(&fragment)))
    }

    /// cell/src/across.rs: a question asked across fragments.
    pub fn across(by: super::Signer<'_>) -> Asked {
        match by {
            super::Signer::Person(p) => pipe(p, None, None),
            super::Signer::Agent(a) => pipe(a.owner, Some(a.id), None),
        }
    }

    /// cell/src/ai.rs `paying` and `gate`: a job's step, run by
    /// `principal` (an agent member's owner beside it, when one), asked for
    /// someone else (`asker`, `runs.asker`), on the owner's ledger.
    pub fn job_step(principal: &str, agent_owner: Option<&str>, asker: Option<&str>, name: &str, owner: &str) -> Asked {
        let by_owner = asker.is_none() && (permit::owner_is(principal, owner) || agent_owner.is_some_and(|o| permit::owner_is(o, owner)));
        let agent = (agent_owner.is_some() && crate::npub::is_identity(principal)).then(|| principal.to_string());
        let capped = !by_owner;
        (owner.to_string(), agent, Some(name.to_string()), capped.then(|| name.to_string()), None, Spend::AiStep)
    }

    /// cell/src/icon.rs `spends_as_owner` and `icon_make`'s ask.
    pub fn icon(by: Option<super::Signer<'_>>, name: &str, owner: &str) -> Asked {
        let theirs = match by {
            Some(super::Signer::Agent(a)) => a.other().is_none(),
            _ => true,
        };
        let is_owner = |who: Option<&str>| who.is_some_and(|w| permit::owner_is(w, owner));
        let (principal, agent_owner) = match by {
            None => (None, None),
            Some(super::Signer::Person(p)) => (Some(p), None),
            Some(super::Signer::Agent(a)) => (Some(a.id), Some(a.owner)),
        };
        let by_owner = theirs && (is_owner(principal) || is_owner(agent_owner));
        // the icon's rows name no agent, and its fragment is its own
        (owner.to_string(), None, Some(name.to_string()), (!by_owner).then(|| name.to_string()), None, Spend::AiStep)
    }

    /// cell/src/computer/egress.rs: an operator key's call, its agent's owner paying.
    pub fn operator_key(agent: &str, owner: &str) -> Asked {
        pipe(owner, Some(agent), None)
    }

    /// cell/src/lib.rs `payer_of`: whose ledger a signer reads.
    pub fn ledger_of(by: super::Signer<'_>) -> String {
        match by {
            super::Signer::Person(p) => p.to_string(),
            super::Signer::Agent(a) => a.owner.to_string(),
        }
    }
}

fn asked(b: &Bill) -> old::Asked {
    (b.payer.clone(), b.agent.clone(), b.fragment.clone(), b.capped().map(str::to_string), b.open().map(|(o, f)| (o.to_string(), f.to_string())), b.spend)
}

/// The hand a search caller is: an app's, no one's, or a signer's.
fn hand(by: Option<Signer<'_>>, app: bool) -> Hand<'_> {
    match (app, by) {
        (true, _) => Hand::App,
        (false, None) => Hand::Anyone,
        (false, Some(s)) => Hand::Spender(s.spender()),
    }
}

/// Every old call site asks what the rule answers, across the world, save
/// what the rule changes, each named:
/// - a search question by an owner's agent acting for someone else, in its
///   owner's fragment, is held to its cap now, as that agent's model calls
///   and its writes there always were (the question's own derivation never
///   asked whom the agent acted for);
/// - the index's own embeddings (a write's, an app's question) are the
///   fragment's work, asked as an AI step: on a person's ledger the same
///   answer as an agent's turn (`a_persons_ledger_answers_a_turn_and_a_step_alike`),
///   and one an org's ledger takes, where a turn is refused (`persons_only`);
/// - and in an org's fragment its app is capped too (decision 68).
#[test]
fn the_old_call_sites_ask_what_the_rule_answers() {
    let w = world();
    let name = "notes--x1";
    let mut compared = 0;
    let mut changed = vec![];
    // the model route, a decision, embeddings, and an operator key's call
    for a in agents(&w) {
        assert_eq!(asked(&payer(&Cause::Call { by: a.spender(), within: None })), old::model_route(a.id, a.owner, a.acting_for, None));
        assert_eq!(asked(&payer(&Cause::Call { by: Spender::Agent { id: a.id, owner: a.owner, other: None }, within: None })), old::operator_key(a.id, a.owner));
        compared += 2;
        for owner in owners(&w) {
            let new = asked(&payer(&Cause::Call { by: a.spender(), within: Some(within(owner)) }));
            assert_eq!(new, old::model_route(a.id, a.owner, a.acting_for, Some((name, owner))), "{} for {:?} in {owner}'s", a.id, a.acting_for);
            compared += 1;
        }
    }
    let callers: Vec<Option<Signer<'_>>> = std::iter::once(None).chain(signers(&w).into_iter().map(Some)).collect();
    for &by in &callers {
        // a question across fragments, and whose ledger a signer reads
        if let Some(s) = by {
            assert_eq!(asked(&payer(&Cause::Call { by: s.spender(), within: None })), old::across(s));
            assert_eq!(payer(&Cause::Call { by: s.spender(), within: None }).payer, old::ledger_of(s));
            compared += 2;
        }
        for owner in owners(&w) {
            let org = is_org(owner);
            for app in [false, true] {
                // a source's embeddings: the fragment's own work
                let new = asked(&payer(&Cause::Work { by: hand(by, app), within: within(owner) }));
                let mut was = old::search_write(by, app, name, owner);
                // the fragment's own work, an AI step; an org's app capped
                was.5 = Spend::AiStep;
                if org && app {
                    was.3 = Some(name.to_string());
                }
                assert_eq!(new, was, "a write in {owner}'s, app {app}");
                compared += 1;
                // a question's: its asker's call, or an app's, the fragment's work
                let was = old::search_question(by, app, name, owner).map(|mut was| {
                    if app {
                        was.5 = Spend::AiStep;
                    }
                    if org && app {
                        was.3 = Some(name.to_string());
                    }
                    was
                });
                let new = match (app, by) {
                    (true, _) => Some(payer(&Cause::Work { by: Hand::App, within: within(owner) })),
                    (false, None) => None,
                    (false, Some(s)) => Some(payer(&Cause::Call { by: s.spender(), within: Some(within(owner)) })),
                }
                .map(|b| asked(&b));
                if new != was {
                    changed.push((by.map(|s| s.spender()), app, owner.to_string(), was, new));
                } else {
                    compared += 1;
                }
            }
            // a job's step, and an icon's making
            if let Some(s) = by {
                let (principal, agent_owner, asker) = match s {
                    Signer::Person(p) => (p, None, None),
                    Signer::Agent(a) => (a.id, Some(a.owner), a.other()),
                };
                let was = old::job_step(principal, agent_owner, asker, name, owner);
                assert_eq!(asked(&payer(&Cause::Work { by: Hand::Spender(s.spender()), within: within(owner) })), was, "a step by {principal} in {owner}'s");
                compared += 1;
            }
            let mut icon = asked(&payer(&Cause::Work { by: by.map_or(Hand::Anyone, |s| Hand::Spender(s.spender())), within: within(owner) }));
            // an icon's rows name no agent: the cell drops it
            icon.1 = None;
            assert_eq!(icon, old::icon(by, name, owner), "an icon in {owner}'s");
            compared += 1;
        }
    }
    assert!(compared > 300, "every site was compared across the world: {compared}");
    // the one change: an owner's agent asking for someone else, in its
    // owner's fragment (either spelling), is capped now, and nothing else
    assert!(!changed.is_empty());
    for (by, app, owner, was, new) in &changed {
        let Some(Spender::Agent { owner: its, other: Some(_), .. }) = by else { panic!("only a mandated agent's question changes: {by:?} {app} {owner}") };
        assert!(!app && owner_is(its, owner), "{by:?} in {owner}'s");
        let (was, new) = (was.as_ref().expect("it asked"), new.as_ref().expect("it asks"));
        assert_eq!(was.3, None, "it passed the cap");
        assert_eq!(new.3.as_deref(), Some(name), "it is capped");
        assert_eq!((&was.0, &was.1, &was.2, &was.4, &was.5), (&new.0, &new.1, &new.2, &new.4, &new.5), "nothing else changes");
    }
    assert_eq!(changed.len(), 3, "Juniper for Ben in Ana's (both spellings), Fred for Ana in Ben's: {changed:?}");
}
