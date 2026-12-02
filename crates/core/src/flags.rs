//! Feature flags (FIN-940): one way to ship a merged feature dark and turn
//! it on for a deployment, or only for some people or orgs, without a code
//! change. A deployment's config names the flags that are on (`flags`,
//! xtask/src/deploy.rs), rendered as the cell's `FRAGMENT_FLAGS`; a local
//! stack (dev, the e2e, a self-hosted one) is handed the same JSON. Every
//! place a flag decides asks `Flags::on`, and a flag that is off for them
//! runs none of its feature's code.
//!
//! Why the deployment's config and not Cloudflare Flagship (FIN-940's
//! candidate, read 2026-12-02): Flagship is a binding with async calls
//! only, from JavaScript only (its Rust SDK calls its HTTP API), not
//! documented in a Durable Object, where most of our decisions sit; its
//! flags live only on Cloudflare, so a self-hosted or local stack would
//! need this stand-in all the same; and its beta names no price. This is
//! that stand-in alone, behind the one function a later move to Flagship
//! would change.
//!
//! A flag is turned on or off by changing its deployment's config and
//! deploying it: one deploy, with no code change, and the config's history
//! says who changed it. Operators read every flag, as their deployment has
//! it, in /admin (`GET /api/admin/flags`).
//!
//! A flag goes when its feature is settled: its variant here, its checks
//! and its config entries in the same change. A config that names a flag
//! this release doesn't know is refused, at the deploy and as a cell
//! starts, so an entry left behind is seen, never silently ignored.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

/// Every flag this release knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Flag {
    /// FIN-729 (#1537): a new agent gets a computer of its own, a $200
    /// seat's awake time is one pooled bound across its computers.
    ComputerPerAgent,
}

impl Flag {
    /// Every flag, in the order operators see them.
    pub const ALL: [Flag; 1] = [Flag::ComputerPerAgent];

    /// Its name in a config and in /admin.
    pub fn name(self) -> &'static str {
        match self {
            Flag::ComputerPerAgent => "computer_per_agent",
        }
    }

    /// The flag `name` names, if this release knows it.
    pub fn parse(name: &str) -> Option<Flag> {
        Flag::ALL.into_iter().find(|f| f.name() == name)
    }
}

/// The most people and orgs one flag may name: the config's variable is
/// at most 5 KB (a Worker's), and a feature for more of them is on for
/// everyone.
pub const NAMED_MAX: usize = 50;

/// Whom a flag is on for: everyone, or the people and orgs it names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope {
    pub everyone: bool,
    /// People, each by their identity (an npub).
    pub people: BTreeSet<String>,
    /// Orgs, each by its id (`org::valid_org_id`).
    pub orgs: BTreeSet<String>,
}

/// Who a flag is asked about: the deployment as a whole, or a person, and
/// the org they act in when the caller knows it. A flag on for some people
/// or orgs is off for the deployment as a whole.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct For<'a> {
    pub person: Option<&'a str>,
    pub org: Option<&'a str>,
}

impl<'a> For<'a> {
    /// The deployment as a whole: on only where a flag is on for everyone.
    pub const DEPLOYMENT: For<'static> = For { person: None, org: None };

    /// A person, by their identity.
    pub fn person(person: &'a str) -> For<'a> {
        For { person: Some(person), org: None }
    }
}

/// A deployment's flags: those on, and for whom. Any flag not named is
/// off for everyone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Flags {
    on: BTreeMap<Flag, Scope>,
}

impl Flags {
    /// None on: a deployment whose config names no flags.
    pub fn none() -> Flags {
        Flags::default()
    }

    /// Flags as a config names them: a JSON object of flag names, each
    /// `true` (on for everyone), `false` (off), or `{people?, orgs?}` (on
    /// for those alone, at most `NAMED_MAX` of them). A name this release
    /// doesn't know, any other value, a person who isn't an identity or an
    /// org id that isn't one is refused, naming it.
    pub fn parse(json: &str) -> Result<Flags, String> {
        let value: Value = serde_json::from_str(json).map_err(|e| format!("flags are a JSON object: {e}"))?;
        let Value::Object(entries) = value else { return Err("flags are a JSON object of flag names".into()) };
        let mut on = BTreeMap::new();
        for (name, v) in entries {
            let known = || Flag::ALL.map(Flag::name).join(", ");
            let flag = Flag::parse(&name).ok_or_else(|| format!("no flag {name:?}: this release knows {}", known()))?;
            let scope = match v {
                Value::Bool(false) => continue,
                Value::Bool(true) => Scope { everyone: true, ..Scope::default() },
                Value::Object(o) => scope_of(&name, o)?,
                _ => return Err(format!("flag {name}: true, false or {{\"people\", \"orgs\"}}")),
            };
            on.insert(flag, scope);
        }
        Ok(Flags { on })
    }

    /// Whether `flag` is on for `who`: on for everyone, or for the person,
    /// or the org they act in, it names.
    pub fn on(&self, flag: Flag, who: For<'_>) -> bool {
        let Some(scope) = self.on.get(&flag) else { return false };
        scope.everyone || who.person.is_some_and(|p| scope.people.contains(p)) || who.org.is_some_and(|o| scope.orgs.contains(o))
    }

    /// The flags on for `who`, in `Flag::ALL`'s order: what a person's
    /// own pages are told (`GET /api/seat`'s `flags`), so a page asks the
    /// one function too.
    pub fn on_for(&self, who: For<'_>) -> Vec<Flag> {
        Flag::ALL.into_iter().filter(|f| self.on(*f, who)).collect()
    }

    /// Each flag this release knows, and whom it is on for (off: the empty
    /// scope), in `Flag::ALL`'s order: what operators read.
    pub fn every(&self) -> Vec<(Flag, Scope)> {
        Flag::ALL.into_iter().map(|f| (f, self.on.get(&f).cloned().unwrap_or_default())).collect()
    }
}

/// A flag on for some: its people and orgs, checked.
fn scope_of(name: &str, o: serde_json::Map<String, Value>) -> Result<Scope, String> {
    let mut scope = Scope::default();
    for (key, list) in o {
        let Value::Array(items) = list else { return Err(format!("flag {name}: {key} is a list")) };
        let names = items.iter().map(|i| i.as_str().map(str::to_string).ok_or_else(|| format!("flag {name}: {key} lists strings"))).collect::<Result<Vec<_>, _>>()?;
        match key.as_str() {
            "people" => match names.iter().find(|p| !crate::npub::is_identity(p)) {
                Some(p) => return Err(format!("flag {name}: {p:?} is no person's identity (an npub)")),
                None => scope.people.extend(names),
            },
            "orgs" => match names.iter().find(|o| !crate::org::valid_org_id(o)) {
                Some(o) => return Err(format!("flag {name}: {o:?} is no org's id")),
                None => scope.orgs.extend(names),
            },
            other => return Err(format!("flag {name}: {other:?} is neither people nor orgs")),
        }
    }
    if scope.people.len() + scope.orgs.len() > NAMED_MAX {
        return Err(format!("flag {name} names more than {NAMED_MAX} people and orgs: turn it on for everyone"));
    }
    Ok(scope)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ana() -> String {
        crate::npub::encode(&"a".repeat(64))
    }

    /// Goal: a flag named true is on for everyone, as the deployment and
    /// for any person; a flag named nowhere, or false, is off for all.
    #[test]
    fn a_flag_is_on_for_everyone_or_off() {
        let ana = ana();
        let on = Flags::parse(r#"{"computer_per_agent": true}"#).expect("valid");
        assert!(on.on(Flag::ComputerPerAgent, For::DEPLOYMENT));
        assert!(on.on(Flag::ComputerPerAgent, For::person(&ana)));
        for off in [Flags::none(), Flags::parse("{}").expect("valid"), Flags::parse(r#"{"computer_per_agent": false}"#).expect("valid")] {
            assert!(!off.on(Flag::ComputerPerAgent, For::DEPLOYMENT));
            assert!(!off.on(Flag::ComputerPerAgent, For { person: Some(&ana), org: Some("org-0123456789abcdef") }));
        }
    }

    /// Goal: a flag on for some is on for the person or org it names and
    /// no one else, and off for the deployment as a whole.
    #[test]
    fn a_flag_on_for_some_is_on_for_them_alone() {
        let (ana, org) = (ana(), "org-0123456789abcdef");
        let some = Flags::parse(&format!(r#"{{"computer_per_agent": {{"people": ["{ana}"], "orgs": ["{org}"]}}}}"#)).expect("valid");
        assert!(some.on(Flag::ComputerPerAgent, For::person(&ana)));
        assert!(some.on(Flag::ComputerPerAgent, For { person: Some("npub1other"), org: Some(org) }));
        assert!(!some.on(Flag::ComputerPerAgent, For::person("npub1other")));
        assert!(!some.on(Flag::ComputerPerAgent, For::DEPLOYMENT));
        assert_eq!(some.on_for(For::person(&ana)), vec![Flag::ComputerPerAgent]);
        assert!(some.on_for(For::person("npub1other")).is_empty());
        assert_eq!(some.every(), vec![(Flag::ComputerPerAgent, Scope { everyone: false, people: [ana.clone()].into(), orgs: [org.to_string()].into() })]);
        assert_eq!(Flags::none().every(), vec![(Flag::ComputerPerAgent, Scope::default())], "every flag is listed, off ones too");
    }

    /// Invalid: a flag this release doesn't know (one left behind after its
    /// removal), a value that is neither, a person or org that isn't one,
    /// an unknown key, and more named than `NAMED_MAX`.
    #[test]
    fn a_config_this_release_cannot_read_is_refused() {
        let refused = |json: &str, says: &str| {
            let e = Flags::parse(json).expect_err(json);
            assert!(e.contains(says), "{json}: {e}");
        };
        refused(r#"{"computer_per_agnet": true}"#, "no flag \"computer_per_agnet\"");
        refused(r#"{"computer_per_agent": "on"}"#, "true, false");
        refused(r#"{"computer_per_agent": {"people": ["ana"]}}"#, "no person's identity");
        refused(r#"{"computer_per_agent": {"orgs": ["acme"]}}"#, "no org's id");
        refused(r#"{"computer_per_agent": {"teams": []}}"#, "neither people nor orgs");
        refused(r#"{"computer_per_agent": {"people": "x"}}"#, "is a list");
        refused("[]", "JSON object");
        refused("{", "JSON object");
        let many = (0..=NAMED_MAX).map(|i| format!("\"org-{i:016x}\"")).collect::<Vec<_>>().join(",");
        refused(&format!(r#"{{"computer_per_agent": {{"orgs": [{many}]}}}}"#), "more than");
    }

    /// Every name parses back to its flag, and names are unique.
    #[test]
    fn every_flag_is_named_once() {
        let names: BTreeSet<&str> = Flag::ALL.iter().map(|f| f.name()).collect();
        assert_eq!(names.len(), Flag::ALL.len());
        assert!(Flag::ALL.iter().all(|f| Flag::parse(f.name()) == Some(*f)));
    }
}
