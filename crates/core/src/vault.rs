//! A person's Vault (FIN-466; docs/secrets.md, "A person's Vault"): the
//! rules a secret is held to as it is put. The cell's `Vault` object
//! seals what passes and answers its agents' swaps; this decides, purely,
//! what a secret may be.
//!
//! A secret is a value, the hosts it may go to, where it goes on a
//! request (`Placing`), and the agents and apps that may use it (an app
//! under the name its code fills, `AppUse`). Only its person sets one, so
//! only they say where its value goes: with a value, or keeping the one it
//! holds where that value means the same (`kept`).
//!
//! An org is an owner too, so it keeps a Vault of its own (FIN-1299), held
//! to the same rules (`Whose::Org`): its admins put its secrets, each for
//! the org's people its admin names (`people`, npubs), whose agents use it
//! as they use their own person's (`grants`). A name both Vaults hold for
//! an agent is its person's own (`pick`, `beside`).

use std::collections::BTreeMap;

use fragment_proto::notice::{Notice, NoticeAction, NoticeField, NoticeLevel, Until};
use fragment_proto::vault::{AnswerAsk, AppUse, AskSecret, ConnectionRef, Lives, Place, PutSecret, Secret};

use crate::catalog::{self, Catalog, Half, Placement};

/// The most secrets one person keeps.
pub const SECRETS_MAX: usize = 64;
/// The most hosts one secret may go to.
pub const HOSTS_MAX: usize = fragment_proto::limits::SECRET_HOSTS_MAX;
/// The most agents one secret is bound to: a computer's agents, at most.
pub const AGENTS_MAX: usize = 16;
/// The most apps one secret is bound to.
pub const APPS_MAX: usize = 16;
/// The most people one org's secret names: as many as an org seats.
pub const PEOPLE_MAX: usize = crate::org::SEATS_PER_ORG_MAX as usize;
/// A filled value, at most: an own key's bound (`own_signin`).
pub const VALUE_MAX_BYTES: usize = crate::own_signin::OWN_KEY_MAX_BYTES;

/// What a signing secret's value is.
pub const NOSTR_KEY: &str = "a Nostr secret key, as 64 lower-case hex";

/// Where a secret goes on a request, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placing {
    /// Its value, where a catalog's credential may go (`catalog::Placement`).
    Fill(Placement),
    /// A NIP-98 signature over the request, made with it (a Nostr key),
    /// in `Authorization: Nostr …`; the key never leaves the Vault.
    Nip98,
}

impl Placing {
    /// Where the swap puts what the Vault answers: a fill's own place, or
    /// a signature's header, the event in place of `{}`.
    pub fn placement(&self) -> Placement {
        match self {
            Placing::Fill(p) => p.clone(),
            Placing::Nip98 => Placement::Header { name: "authorization".into(), format: "Nostr {}".into() },
        }
    }
}

/// A secret as the swap plans it beside the catalog's providers
/// (`Catalog::with`): an own key's row of its own, its hosts and its one
/// place, no environment variable.
pub fn row(name: &str, hosts: Vec<String>, placement: Placement) -> catalog::Provider {
    catalog::Provider {
        name: name.to_string(),
        kind: catalog::Kind::Own,
        hosts,
        placements: vec![placement],
        env: vec![],
        price: None,
        charges: vec![],
        calls_an_hour: None,
        oauth: None,
        connection_oauth: None,
        accounts_max: None,
        account_host: None,
        client_auth: catalog::ClientAuth::Post,
        models: None,
        note: None,
        title: None,
        scope_names: Default::default(),
        deny: vec![],
    }
}

/// A secret that passed, in the form the Vault stores: its hosts, agents
/// and apps sorted and each once, its place as given (its default spelled
/// out), and an optional connected account (`connection`). `renew`, the
/// agents or apps of an edit it grants as they are now (`PutSecret::renew`),
/// sorted and each once: never stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub hosts: Vec<String>,
    pub place: Place,
    pub placing: Placing,
    pub agents: Vec<String>,
    pub apps: Vec<AppUse>,
    pub people: Vec<String>,
    pub connection: Option<ConnectionRef>,
    pub renew: Vec<String>,
}

/// Whose Vault a secret is put in: a person's, for the agents and apps of
/// theirs it names; or an org's (FIN-1299), for the people of it it names,
/// each by their npub, whose agents use it while they are in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose {
    Person,
    Org,
}

/// Why a secret is refused, typed; each says what to do instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultError {
    Name(String),
    Value(String),
    Hosts(String),
    Place(String),
    Agents(String),
    Apps(String),
    People(String),
    Connection(String),
    /// An agent's ask, or its person's answer to one.
    Ask(String),
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VaultError::Name(why) => write!(f, "a secret's name: {why}"),
            VaultError::Value(why) => write!(f, "a secret's value: {why}"),
            VaultError::Hosts(why) => write!(f, "a secret's hosts: {why}"),
            VaultError::Place(why) => write!(f, "where a secret goes: {why}"),
            VaultError::Agents(why) => write!(f, "a secret's agents: {why}"),
            VaultError::Apps(why) => write!(f, "a secret's apps: {why}"),
            VaultError::People(why) => write!(f, "a secret's people: {why}"),
            VaultError::Connection(why) => write!(f, "a secret's connection: {why}"),
            VaultError::Ask(why) => write!(f, "an ask: {why}"),
        }
    }
}

impl std::error::Error for VaultError {}

/// Whether `name` has a secret's name's form: a catalog name's (1 to 32 of
/// a-z, 0-9 and -). Checked before a name goes anywhere, a Vault's route
/// above all: no dot, slash or percent sign gets there to choose another.
pub fn name_form(name: &str) -> Result<(), VaultError> {
    match catalog::valid_name(name) {
        true => Ok(()),
        false => Err(VaultError::Name(format!("{name:?} is not one: 1 to 32 of a-z, 0-9 and -, not starting or ending with -"))),
    }
}

/// Whether `name` may name a secret: its form (`name_form`), and no key
/// the deployment's catalog offers (a key's placeholder, `fck_`, names one
/// or the other). A connection's name may be a secret's too: its
/// placeholder is `fcx_`, so a secret named before the deployment offered
/// a connection of that name stays its person's (`Catalog::named`).
pub fn name_ok(name: &str, catalog: &Catalog) -> Result<(), VaultError> {
    name_form(name)?;
    if catalog.named(name, false).is_some() {
        return Err(VaultError::Name(format!("{name:?} is a key this deployment offers: name it otherwise")));
    }
    Ok(())
}

/// The place `place` names, checked: none of its fields, the default
/// (`Authorization: Bearer {}`); otherwise exactly one of a header (with
/// its format, `{}` alone if none), a query parameter, a half of basic
/// auth, or a signature.
pub fn placing(place: &Place) -> Result<(Placing, Place), VaultError> {
    let refused = || VaultError::Place("one of {\"header\", \"format\"?}, {\"query\"}, {\"basic\": \"user\"|\"password\"} or {\"sign\": \"nip98\"}".into());
    let placing = match (&place.header, &place.format, &place.query, place.basic.as_deref(), place.sign.as_deref()) {
        (None, None, None, None, None) => Placing::Fill(Placement::Header { name: "authorization".into(), format: "Bearer {}".into() }),
        (Some(name), format, None, None, None) => Placing::Fill(Placement::Header { name: name.clone(), format: format.clone().unwrap_or_else(|| "{}".into()) }),
        (None, None, Some(name), None, None) => Placing::Fill(Placement::Query { name: name.clone() }),
        (None, None, None, Some("user"), None) => Placing::Fill(Placement::Basic { half: Half::User }),
        (None, None, None, Some("password"), None) => Placing::Fill(Placement::Basic { half: Half::Password }),
        (None, None, None, None, Some("nip98")) => Placing::Nip98,
        _ => return Err(refused()),
    };
    if let Placing::Fill(p) = &placing {
        catalog::placement_ok(p).map_err(VaultError::Place)?;
    }
    // as stored and answered: the default spelled out
    let stored = match &placing {
        Placing::Fill(Placement::Header { name, format }) => Place { header: Some(name.clone()), format: Some(format.clone()), ..Place::default() },
        _ => place.clone(),
    };
    Ok((placing, stored))
}

/// Whether `host` is one a secret may go to: an exact public DNS name
/// (`api.example.com`), lower case, with no port, path or wildcard; never
/// an address, a single label, or the platform's own `.internal` names,
/// which the computer's egress answers itself. On a fleet that lets jobs
/// reach its own network (`local`: dev and the e2e, `FRAGMENT_EGRESS_LOCAL`),
/// also an address or name there, its fakes', as an app's own secret may
/// name one (`secrets::may_fill`); never an `.internal` one.
pub fn host_ok(host: &str, local: bool) -> bool {
    let Ok(h) = crate::secrets::secret_host(host) else { return false };
    if h != host || h.ends_with(".internal") {
        return false;
    }
    if local && url::Url::parse(&format!("http://{h}/")).is_ok_and(|u| crate::egress::local(&u)) {
        return true;
    }
    let tld_numeric = h.rsplit('.').next().is_some_and(|tld| tld.bytes().all(|b| b.is_ascii_digit()));
    catalog::valid_host(&h) && !tld_numeric && h != "localhost"
}

/// A value as it is kept: its ends' ASCII whitespace trimmed (a paste's
/// stray space or line end). `check` holds this to the rules, and the
/// Vault seals this.
pub fn trimmed(value: &str) -> &str {
    value.trim_matches(|c: char| c.is_ascii_whitespace())
}

/// Whether `value`, trimmed, may fill a request at `placement`: 1 to
/// `VALUE_MAX_BYTES` of plain ASCII's printing characters, a space among
/// them only where its place carries one as it is (a header, or a half of
/// basic auth, never a query parameter). A refusal says what kind of
/// character broke the rule and after which, never the value: a paste from
/// a message app may carry one its person can't see.
fn fill_value(value: &str, placement: &Placement) -> Result<(), VaultError> {
    if value.is_empty() {
        return Err(VaultError::Value("it is empty: paste the whole secret".into()));
    }
    let spaced = !matches!(placement, Placement::Query { .. });
    // what a character is first, so a value past the bound is plain ASCII,
    // its bytes its characters
    let Some((at, c)) = value.chars().enumerate().find(|&(_, c)| !(c.is_ascii_graphic() || (c == ' ' && spaced))) else {
        return match value.len() > VALUE_MAX_BYTES {
            true => Err(VaultError::Value(format!("it is longer than {VALUE_MAX_BYTES} characters: paste the secret alone"))),
            false => Ok(()),
        };
    };
    // trimmed, a value never starts with a space; it may with another kind
    let place = match at {
        0 => "at its start".to_string(),
        n => format!("after the {} character", ordinal(n)),
    };
    Err(VaultError::Value(match unprintable(c) {
        None => format!("it has a space {place}, and a value sent in a query parameter can't hold one: paste it again without it"),
        Some((kind, why)) => format!("it has {kind} {place}{why}: paste it again without it"),
    }))
}

/// What kind of character `c` is, outside plain ASCII's printing ones, in
/// words, with why a paste may hold it; none for a plain space.
fn unprintable(c: char) -> Option<(&'static str, &'static str)> {
    Some(match c {
        ' ' => return None,
        '\0'..='\x1f' | '\x7f'..='\u{9f}' => ("a control character", " (a tab or a line break, say)"),
        // format characters (Unicode's Cf) and fillers that draw as nothing
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}' => {
            ("an invisible character", " (often added when copying from a message app)")
        }
        c if c.is_whitespace() => ("a space that isn't a plain one", " (often added when copying from a message app)"),
        _ => ("a character outside plain ASCII", " (a curly quote, a long dash or an accented letter, say)"),
    })
}

/// `n` as an ordinal number: 1st, 2nd, 3rd, 4th, 11th, 21st, 112th.
fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// `put`, under `name`, checked against the rules above; `held`, the
/// secret already kept under `name`, if one is; `local`, whether its hosts
/// may be its fleet's own (`host_ok`). A put with no value keeps the one
/// held (`kept`); one with a value is checked as it is kept, `trimmed`. A
/// put with `connection` lends a connected account to `apps` using the
/// provider catalog's hosts and placements, with no sealed value.
pub fn check(name: &str, put: &PutSecret, held: Option<&Secret>, catalog: &Catalog, local: bool) -> Result<Checked, VaultError> {
    check_for(Whose::Person, name, put, held, catalog, local)
}

/// `check`, for `whose` Vault: a person's names 1 to `AGENTS_MAX` of their
/// agents or an app of theirs, and no people; an org's names none of
/// either, and 0 to `PEOPLE_MAX` of its people, each an npub (none: it is
/// for no one yet). Who is in the org is the registry's to say, at the put
/// and at each use: never this. A connected account is a person's to lend
/// to their apps; an org's Vault keeps pasted keys alone.
pub fn check_for(whose: Whose, name: &str, put: &PutSecret, held: Option<&Secret>, catalog: &Catalog, local: bool) -> Result<Checked, VaultError> {
    name_ok(name, catalog)?;
    if let Some(conn) = &put.connection {
        if whose == Whose::Org {
            return Err(VaultError::Connection("a connected account is a person's to lend to their apps: an org's Vault keeps pasted keys for its people".into()));
        }
        let people = people(whose, put)?;
        if held.is_some_and(|h| h.connection.is_none()) {
            return Err(VaultError::Connection(format!("{name} is a saved secret: remove it first to use this name for a connected account")));
        }
        if put.value.is_some() {
            return Err(VaultError::Value("a connected account has no pasted value: omit value".into()));
        }
        if !put.hosts.is_empty() {
            return Err(VaultError::Hosts("a connected account uses its provider's hosts: omit hosts".into()));
        }
        if put.place != Place::default() {
            return Err(VaultError::Place("a connected account uses its provider's placement: omit place".into()));
        }
        if !put.agents.is_empty() {
            return Err(VaultError::Agents("a connected account in your vault is lent to apps: manage agent access in Settings → Connections".into()));
        }
        let provider = catalog.named(&conn.provider, true).ok_or_else(|| {
            VaultError::Connection(format!("{:?} is not a connected-account provider this deployment offers", conn.provider))
        })?;
        if provider.several() {
            let Some(account) = conn.account.as_deref() else {
                return Err(VaultError::Connection(format!("{} takes several accounts: name the connected account id to lend", conn.provider)));
            };
            if !crate::connection_accounts::valid_account_id(account) {
                return Err(VaultError::Connection("an account is its id, as GET /api/connections lists it".into()));
            }
        } else if conn.account.is_some() {
            return Err(VaultError::Connection(format!("{} connects one account here: omit account", conn.provider)));
        }
        if put.apps.is_empty() {
            return Err(VaultError::Apps("name at least one app of yours (apps) to lend this connected account to".into()));
        }
        let default_placing = Placing::Fill(Placement::Header { name: "authorization".into(), format: "Bearer {}".into() });
        let checked_apps = apps(&put.apps, &default_placing)?;
        if !put.renew.is_empty() && put.held.is_none() {
            return Err(VaultError::Agents("renew is for an edit naming the revision it read (held): set again without it, every app named is granted as it is now".into()));
        }
        if let Some(bad) = put.renew.iter().find(|a| !checked_apps.iter().any(|u| &u.app == *a)) {
            return Err(VaultError::Apps(format!("{bad:?} is renewed but not one of the apps it names")));
        }
        let mut renew = put.renew.clone();
        renew.sort();
        renew.dedup();
        return Ok(Checked {
            hosts: vec![],
            place: Place::default(),
            placing: default_placing,
            agents: vec![],
            apps: checked_apps,
            people,
            connection: Some(conn.clone()),
            renew,
        });
    }
    if held.is_some_and(|h| h.connection.is_some()) {
        return Err(VaultError::Connection(match put.value.is_some() {
            false => format!("{name} lends a connected account: include connection to edit it, or remove it first"),
            true => format!("{name} lends a connected account: remove it first to save a secret under this name"),
        }));
    }
    let (placing, place) = placing(&put.place)?;
    match (&placing, put.value.as_deref().map(trimmed)) {
        (_, None) => kept(name, held.map(|h| &h.place), &placing)?,
        (Placing::Fill(placement), Some(value)) => fill_value(value, placement)?,
        (Placing::Nip98, Some(value)) => {
            // a key on the curve too: the cell's to check, where its signer is
            if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                return Err(VaultError::Value(NOSTR_KEY.into()));
            }
        }
    }
    if put.hosts.len() > HOSTS_MAX {
        return Err(VaultError::Hosts(format!("at most {HOSTS_MAX}, not {}", put.hosts.len())));
    }
    if let Some(bad) = put.hosts.iter().find(|h| !host_ok(h, local)) {
        return Err(VaultError::Hosts(format!("{bad:?} is not one: an exact public DNS name, lower case, with no scheme, port, path or wildcard")));
    }
    let mut hosts = put.hosts.clone();
    hosts.sort();
    hosts.dedup();
    let people = people(whose, put)?;
    if whose == Whose::Org && (!put.agents.is_empty() || !put.apps.is_empty() || !put.renew.is_empty()) {
        return Err(VaultError::Agents("an org's secret is for its people (people, each by their npub): their agents use it, so it names no agent or app".into()));
    }
    if whose == Whose::Person && (put.agents.len() > AGENTS_MAX || (put.agents.is_empty() && put.apps.is_empty())) {
        return Err(VaultError::Agents(format!("name 1 to {AGENTS_MAX} of your agents, each by its fragment's name, or an app of yours (apps)")));
    }
    if let Some(bad) = put.agents.iter().find(|a| !fragment_proto::valid_fragment_name(a)) {
        return Err(VaultError::Agents(format!("{bad:?} is not an agent's fragment name (label--suffix)")));
    }
    let mut agents = put.agents.clone();
    agents.sort();
    agents.dedup();
    let checked_apps = apps(&put.apps, &placing)?;
    if !put.renew.is_empty() && put.held.is_none() {
        return Err(VaultError::Agents("renew is for an edit naming the revision it read (held): set again without it, every agent named is granted as it is now".into()));
    }
    if let Some(bad) = put.renew.iter().find(|a| !agents.contains(a) && !checked_apps.iter().any(|u| &u.app == *a)) {
        return Err(VaultError::Agents(format!("{bad:?} is renewed but not one of the agents or apps it names")));
    }
    let mut renew = put.renew.clone();
    renew.sort();
    renew.dedup();
    Ok(Checked { hosts, place, apps: checked_apps, placing, agents, people, connection: None, renew })
}

/// The people a put names, checked for `whose` Vault: none in a person's
/// (their own agents are named one by one); in an org's, at most
/// `PEOPLE_MAX`, each an npub, sorted and each once.
fn people(whose: Whose, put: &PutSecret) -> Result<Vec<String>, VaultError> {
    if whose == Whose::Person && !put.people.is_empty() {
        return Err(VaultError::People("a person's own secret is for the agents and apps it names: people are an org's to name".into()));
    }
    if put.people.len() > PEOPLE_MAX {
        return Err(VaultError::People(format!("at most {PEOPLE_MAX}, not {}", put.people.len())));
    }
    if let Some(bad) = put.people.iter().find(|p| !crate::npub::is_identity(p)) {
        return Err(VaultError::People(format!("{:?} is not a person's npub", bad.chars().take(64).collect::<String>())));
    }
    let mut people = put.people.clone();
    people.sort();
    people.dedup();
    Ok(people)
}

/// The name an org's Vault goes by (FIN-1299): its id's, which no person's
/// identity ever is, and no org's after it ever takes.
pub fn org_vault(org: &str) -> String {
    assert!(crate::org::valid_org_id(org), "an org's Vault is named by its id");
    format!("org:{org}")
}

/// How an agent of `person`'s, acting as `life`, may use a secret: one
/// naming `person` among its people (an org's: FIN-1299) is theirs, every
/// agent of theirs, with no life of its own (an npub never changes); one
/// naming the agent is its life's (`life_use`); any other, none. Its
/// person's narrowing and someone else's ask are `permit::may_use`'s, asked
/// by their computer as it swaps, the same for both.
pub fn grants(agents: &[String], lives: &Lives, people: &[String], agent: &str, life: &str, person: &str) -> LifeUse {
    if people.iter().any(|p| p == person) {
        return LifeUse::Its;
    }
    if !agents.iter().any(|a| a == agent) {
        return LifeUse::Not;
    }
    life_use(&lives.agents, agent, life)
}

/// One Vault's answer for one secret an agent's request names: filled, or
/// refused, saying whether the Vault grants it to the agent toward some
/// host (`granted`: named for it, in its life, and not parked).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fill<T, E> {
    Filled(T),
    Refused { granted: bool, why: E },
}

/// The one answer for a secret an agent's request names, from its person's
/// Vault (`mine`) and, if they are in an org, the org's (`org`), asked side
/// by side (FIN-1299). Their own wins where it grants the agent, wherever
/// the request goes; else the org's where it grants them; else their own
/// refusal. So a name both keep is the person's to say, as the view lists
/// it (`beside`).
pub fn pick<T, E>(mine: Fill<T, E>, org: Option<Fill<T, E>>) -> Result<T, E> {
    match (mine, org) {
        (Fill::Filled(t), _) => Ok(t),
        (Fill::Refused { granted: true, why }, _) => Err(why),
        (_, Some(Fill::Filled(t))) => Ok(t),
        (_, Some(Fill::Refused { granted: true, why })) => Err(why),
        (Fill::Refused { why, .. }, _) => Err(why),
    }
}

/// The org's secrets a computer's agents may use beside their person's own
/// (`mine`; each `(agent, secret, hosts)`, as each Vault lists them):
/// each of `org` (in its order) that no secret of the same name the agent
/// may use of its person's shadows (`pick`), while every host the two go
/// to stays within `VAULT_HOSTS_MAX`, which a computer's egress catches
/// whole (`computer::egress`). A secret whose hosts would go past is left
/// out for every agent, so a start never asks for more than fits; how many
/// were, beside.
pub fn beside(mine: &[(String, String, Vec<String>)], org: Vec<(String, String, Vec<String>)>) -> (Vec<(String, String, Vec<String>)>, usize) {
    use crate::computer::egress::VAULT_HOSTS_MAX;
    let mut hosts: std::collections::BTreeSet<String> = mine.iter().flat_map(|(_, _, h)| h.iter().cloned()).collect();
    let (mut kept, mut left) = (vec![], std::collections::BTreeSet::new());
    for (agent, name, to) in org {
        if mine.iter().any(|(a, n, _)| *a == agent && *n == name) {
            continue;
        }
        let after: std::collections::BTreeSet<String> = hosts.iter().chain(&to).cloned().collect();
        if left.contains(&name) || after.len() > VAULT_HOSTS_MAX {
            left.insert(name);
            continue;
        }
        hosts = after;
        kept.push((agent, name, to));
    }
    assert!(kept.is_empty() || hosts.len() <= VAULT_HOSTS_MAX, "the org's secrets take no host past the room");
    (kept, left.len())
}

/// The apps a put binds, checked: at most `APPS_MAX`, each an app's
/// fragment name once, under a name of a secret's in its code; sorted. A
/// key that signs is bound to none: an app's code places a value itself,
/// and a signing key's never leaves the Vault.
fn apps(given: &[AppUse], placing: &Placing) -> Result<Vec<AppUse>, VaultError> {
    if given.len() > APPS_MAX {
        return Err(VaultError::Apps(format!("at most {APPS_MAX}, not {}", given.len())));
    }
    if !given.is_empty() && *placing == Placing::Nip98 {
        return Err(VaultError::Apps("a Nostr key that signs is its agents' alone: an app's code places a value, and this one never leaves your vault".into()));
    }
    if let Some(bad) = given.iter().find(|a| !fragment_proto::valid_fragment_name(&a.app)) {
        return Err(VaultError::Apps(format!("{:?} is not an app's fragment name (label--suffix)", bad.app)));
    }
    if let Some(bad) = given.iter().find(|a| !fragment_proto::valid_secret_name(&a.key)) {
        return Err(VaultError::Apps(format!("{:?} is not a name an app's code fills (^[A-Z][A-Z0-9_]{{0,63}}$)", bad.key)));
    }
    let mut apps = given.to_vec();
    apps.sort();
    apps.dedup();
    if let Some(twice) = apps.windows(2).find(|w| w[0].app == w[1].app) {
        return Err(VaultError::Apps(format!("{} is named twice: an app fills a secret by one name", twice[0].app)));
    }
    Ok(apps)
}

/// `held`'s apps (a secret placed as `place`) with `app` lent it under
/// `key`, in place of any name it had for that app: checked as a put's
/// apps are (`apps`), so a lend is held to the same rules.
pub fn lend(held: &[AppUse], place: &Place, app: &str, key: &str) -> Result<Vec<AppUse>, VaultError> {
    let (placing, _) = placing(place).map_err(|_| VaultError::Place("this secret's place is no longer one: set it again with its value".into()))?;
    let mut apps: Vec<AppUse> = held.iter().filter(|a| a.app != app).cloned().collect();
    apps.push(AppUse { app: app.to_string(), key: key.to_string() });
    self::apps(&apps, &placing)
}

/// How a life may use a secret granted to its fragment's name (FIN-678;
/// Paul, 2026-12-01: what is bound to a fragment or agent is bound to its
/// life, its npub, not its name). The name is its person's word for it;
/// the life is who uses it, as a membership names an identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifeUse {
    /// The life it was granted in.
    Its,
    /// Granted before lives were kept: bound to this life, the first that
    /// uses it, as it does (the life that held the name then, as master's
    /// release gave it). A life of the name's that ends first marks it as
    /// that life's (`ended`), so none made after binds it.
    Binds,
    /// Another life of the name (one made again since), or a name no
    /// fragment held as it was granted: none until its person sets it again.
    Not,
}

/// How `life` (an agent's identity, an app's npub) may use the grant to
/// `name` that `lives` records: `Lives::agents` for an agent's use,
/// `Lives::apps` for an app's, each grant's own, so a lend to an app never
/// renews an agent's grant of the same name.
pub fn life_use(lives: &BTreeMap<String, Option<String>>, name: &str, life: &str) -> LifeUse {
    match lives.get(name) {
        None => LifeUse::Binds,
        Some(Some(granted)) if granted == life => LifeUse::Its,
        Some(_) => LifeUse::Not,
    }
}

/// A life of `name` ended (`life`, its key): each grant to the name a
/// secret holds from before lives were kept (`agents`, `apps`, its
/// `lives`) is marked as that life's, so no life made after binds it
/// (Codex on #1548: a replacement's first use bound one). A grant already
/// bound keeps its life. Whether anything was marked.
pub fn ended(agents: &[String], apps: &[AppUse], lives: &mut Lives, name: &str, life: &str) -> bool {
    let mut marked = false;
    if agents.iter().any(|a| a == name) && !lives.agents.contains_key(name) {
        lives.agents.insert(name.to_string(), Some(life.to_string()));
        marked = true;
    }
    if apps.iter().any(|a| a.app == name) && !lives.apps.contains_key(name) {
        lives.apps.insert(name.to_string(), Some(life.to_string()));
        marked = true;
    }
    marked
}

/// The fragments a secret grants from before lives were kept (each name
/// its `agents` or `apps` grant that `lives` names no life for), each
/// once: what `bind_all` needs the life of.
pub fn unbound<'a>(agents: &'a [String], apps: &'a [AppUse], lives: &Lives) -> Vec<&'a str> {
    let agents = agents.iter().map(String::as_str).filter(|a| !lives.agents.contains_key(*a));
    let apps = apps.iter().map(|a| a.app.as_str()).filter(|a| !lives.apps.contains_key(*a));
    let mut names: Vec<&str> = agents.chain(apps).collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// Each grant of a secret from before lives were kept bound to the life
/// holding its name now (`now`, the fragments' word), as its first use
/// would have bound it (`LifeUse::Binds`), so no use binds one after
/// (FIN-1176). A name no fragment holds now is bound to none, and used by
/// none, as one granted while no fragment held it is: the life it was
/// granted to ended. A name `now` does not answer stays as it was; a grant
/// bound already keeps its life. Whether anything was bound.
pub fn bind_all(agents: &[String], apps: &[AppUse], lives: &mut Lives, now: &BTreeMap<String, Option<String>>) -> bool {
    let bind = |granted: &mut dyn Iterator<Item = &String>, held: &mut BTreeMap<String, Option<String>>| {
        let mut bound = false;
        for name in granted {
            if let (false, Some(life)) = (held.contains_key(name), now.get(name)) {
                held.insert(name.clone(), life.clone());
                bound = true;
            }
        }
        bound
    };
    let agents_bound = bind(&mut agents.iter(), &mut lives.agents);
    let apps_bound = bind(&mut apps.iter().map(|a| &a.app), &mut lives.apps);
    agents_bound || apps_bound
}

impl Checked {
    /// The fragments it grants: its agents, then its apps.
    pub fn named(&self) -> (Vec<&str>, Vec<&str>) {
        (self.agents.iter().map(String::as_str).collect(), self.apps.iter().map(|a| a.app.as_str()).collect())
    }
}

/// The secret of `held` (each a secret's name and its apps) that binds
/// `app`'s `key`, other than `name`'s: an app's key is filled by one secret
/// of its person's, so a put that would bind a second is refused.
pub fn binds_already<'a>(name: &str, apps: &[AppUse], held: impl IntoIterator<Item = (&'a str, &'a [AppUse])>) -> Option<(&'a str, AppUse)> {
    held.into_iter().filter(|(other, _)| *other != name).find_map(|(other, theirs)| apps.iter().find(|a| theirs.contains(a)).map(|a| (other, a.clone())))
}

/// Whether a secret going to `hosts` keeps its person's Vault within
/// `egress::VAULT_HOSTS_MAX` distinct hosts, the catalog's counted like any
/// other (a computer registers each Vault host as its own, so a catalog's
/// change never moves a Vault over its share: `computer::egress`).
/// `others`: the hosts the Vault's other secrets go to; `held`: every host
/// it goes to now, this secret's too. A Vault over the cap from before it
/// is refused only a host it does not go to yet, so each secret may still
/// be set again as it is, and fewer hosts are always fine.
pub fn room(hosts: &[String], others: &[String], held: &[String]) -> Result<(), VaultError> {
    use crate::computer::egress::VAULT_HOSTS_MAX;
    let after: std::collections::BTreeSet<&String> = others.iter().chain(hosts).collect();
    let new = hosts.iter().any(|h| !held.contains(h));
    if after.len() <= VAULT_HOSTS_MAX || !new {
        return Ok(());
    }
    Err(VaultError::Hosts(format!(
        "your vault sends secrets to at most {VAULT_HOSTS_MAX} hosts, and this would make {}: take a host off another secret, or remove one, first",
        after.len()
    )))
}

/// May `name`, set again with no value, keep the one it holds (placed as
/// `held`) and go as `placing` says? Only a secret it holds, and only as
/// the same kind of place: a fill's value is printable ASCII
/// (`fill_value`), a signature's a Nostr key, so going between the two
/// needs a value of the other's rules. A held value passed these rules as
/// it was put, so it is never opened to be checked again: one with a space
/// inside, moved from a header to a query parameter, goes there encoded
/// (`swap::Plan::apply`).
fn kept(name: &str, held: Option<&Place>, placing: &Placing) -> Result<(), VaultError> {
    let held = held.ok_or_else(|| VaultError::Value(format!("{name} is no secret of yours yet: a new one needs its value")))?;
    // a stored place that reads as none is no value to keep: set it whole
    let was = self::placing(held).map_err(|_| VaultError::Value(format!("{name}'s place is no longer one: set it again with its value")))?.0;
    match (was, placing) {
        (Placing::Fill(_), Placing::Fill(_)) | (Placing::Nip98, Placing::Nip98) => Ok(()),
        (Placing::Nip98, Placing::Fill(_)) => Err(VaultError::Value(format!("{name} is a Nostr key that signs: to fill a request instead, set it again with a value"))),
        (Placing::Fill(_), Placing::Nip98) => Err(VaultError::Value(format!("{name} fills a request: to sign instead, set it again with a Nostr key"))),
    }
}

/// How long an ask waits on its person's card.
pub const ASK_TTL_MS: i64 = 10 * 60_000;
/// How long an ask that ended is still read by its agent (a CLI that
/// polled late learns how it ended), then forgotten.
pub const ASK_KEPT_MS: i64 = 60 * 60_000;
/// The most asks waiting on one person at once.
pub const ASKS_MAX: usize = 8;
/// The most asks one person's Vault keeps, waiting or ended (an ask made
/// again ends the one before it, kept an hour): past it, another waits.
pub const ASKS_KEPT_MAX: usize = 64;
/// An ask's reason, at most, in characters.
pub const WHY_MAX_CHARS: usize = 200;

/// May an agent ask its person for `ask`? Its name a secret's (`name_ok`),
/// its reason one short line, its hosts a secret's (`host_ok`, at most
/// `HOSTS_MAX`). Whether its person keeps one of that name is not asked
/// here: the agent learns nothing of secrets it is not given, and its card
/// tells its person (`ask_notice`).
pub fn ask_ok(ask: &AskSecret, catalog: &Catalog, local: bool) -> Result<(), VaultError> {
    name_ok(&ask.name, catalog)?;
    let why = ask.why.trim();
    if why.is_empty() || ask.why.chars().count() > WHY_MAX_CHARS || ask.why.chars().any(char::is_control) {
        return Err(VaultError::Ask(format!("say why in one line of 1 to {WHY_MAX_CHARS} characters")));
    }
    if ask.hosts.len() > HOSTS_MAX {
        return Err(VaultError::Hosts(format!("at most {HOSTS_MAX}, not {}", ask.hosts.len())));
    }
    if let Some(bad) = ask.hosts.iter().find(|h| !host_ok(h, local)) {
        return Err(VaultError::Hosts(format!("{bad:?} is not one: an exact public DNS name, lower case, with no scheme, port, path or wildcard")));
    }
    Ok(())
}

/// Whether `id` has a Vault ask id's form: 32 lower-case hex characters.
pub fn ask_id_ok(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The platform-origin URL where the person can open a Vault ask directly
/// (`/vault/ask/{id}`), reachable from any chat bridge (Telegram, SimpleX).
pub fn ask_url(platform: &str, id: &str) -> String {
    format!("{}/vault/ask/{id}", platform.trim_end_matches('/'))
}

fn join_unique(base: &[String], extra: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(base.len() + extra.len());
    out.extend(base.iter().cloned());
    out.extend(extra.iter().cloned());
    out.sort();
    out.dedup();
    out
}

/// The hosts an answer to `ask` puts its secret toward: the ones asked,
/// and, for one `held` already (an Allow), its own beside them. The Vault
/// holds them to its cap (`room`) as the ask is made, so its person never
/// answers a card whose answer would be refused.
pub fn ask_hosts(ask: &AskSecret, held: Option<&Secret>) -> Vec<String> {
    join_unique(held.map(|h| h.hosts.as_slice()).unwrap_or_default(), &ask.hosts)
}

/// Whether `person`'s org's Vault answers their agent's `ask` at once
/// (FIN-1299), with no card. Its secret of the name asked (in `org`, the
/// org's secrets) grants the agent (`grants`: its person named), goes
/// somewhere, and goes every host asked (none asked: wherever it goes).
/// And it is sure to be in each of their computers' views: every host
/// their own Vault's secrets (`mine`) and the org's naming them go to fits
/// in the hosts a computer catches, so `beside` keeps it whichever of
/// their agents a computer runs. Never one they keep themselves (theirs to
/// answer, a card as before), nor a Replace (its value was refused: one
/// their person pastes takes its place).
pub fn org_answers(ask: &AskSecret, mine: &[Secret], org: &[Secret], agent: &str, life: &str, person: &str) -> bool {
    use crate::computer::egress::VAULT_HOSTS_MAX;
    let theirs = |s: &&Secret| grants(&s.agents, &s.lives, &s.people, agent, life, person) != LifeUse::Not;
    if ask.replace || mine.iter().any(|s| s.name == ask.name) {
        return false;
    }
    let Some(held) = org.iter().filter(theirs).find(|s| s.name == ask.name) else { return false };
    if held.hosts.is_empty() || !ask.hosts.iter().all(|h| held.hosts.contains(h)) {
        return false;
    }
    let hosts: std::collections::BTreeSet<&String> = mine.iter().chain(org.iter().filter(theirs)).flat_map(|s| &s.hosts).collect();
    hosts.len() <= VAULT_HOSTS_MAX
}

/// What `agent`'s ask puts in its person's Vault as they answer it:
/// - when `held` is `None`: a new secret with the pasted value (neither
///   `allow` nor `replace`), toward the hosts asked, in the default place,
///   for `agent` alone;
/// - when `held` is `Some(h)`: an Allow (`allow: true`, no value) keeping
///   the existing sealed value, place and lent apps, adding `agent`, and
///   unioning any asked hosts (checked against `HOSTS_MAX` and `AGENTS_MAX`);
///   or a Replace (`replace: true`, the value pasted, FIN-1144): the same,
///   with that value in place of the sealed one.
///
/// An ask overwrites an existing secret's value only by its person's
/// Replace, and never drops lent apps.
pub fn answered(ask: &AskSecret, agent: &str, held: Option<&Secret>, answer: &AnswerAsk) -> Result<PutSecret, VaultError> {
    match held {
        None => {
            if answer.allow || answer.replace {
                return Err(VaultError::Ask(format!("{} is not in your vault yet: paste its value to save it", ask.name)));
            }
            let value = answer.value.as_deref().map(str::trim).filter(|v| !v.is_empty()).ok_or_else(|| VaultError::Ask("paste the secret first".into()))?;
            let hosts = ask_hosts(ask, None);
            Ok(PutSecret { value: Some(value.to_string()), hosts, place: Place::default(), agents: vec![agent.to_string()], apps: vec![], people: vec![], connection: None, held: None, renew: vec![] })
        }
        Some(h) if h.connection.is_some() => {
            Err(VaultError::Ask(format!("{} lends a connected account, not a pasted secret: choose another name", ask.name)))
        }
        Some(h) => {
            let value = match (answer.allow, answer.replace, answer.value.as_deref()) {
                (true, true, _) => return Err(VaultError::Ask("Allow keeps the saved value and Replace swaps it: answer one".into())),
                (true, false, None) => None,
                (true, false, Some(_)) => return Err(VaultError::Ask("Allow keeps the saved secret: it takes no value".into())),
                (false, true, Some(v)) if !trimmed(v).is_empty() => Some(v.to_string()),
                (false, true, _) => return Err(VaultError::Ask("paste the new value first".into())),
                (false, false, _) => return Err(VaultError::Ask(format!("you already keep {}: allow it to keep its saved value, or replace it", ask.name))),
            };
            let hosts = ask_hosts(ask, Some(h));
            if hosts.len() > HOSTS_MAX {
                return Err(VaultError::Hosts(format!("at most {HOSTS_MAX}, not {}", hosts.len())));
            }
            let agents = join_unique(&h.agents, &[agent.to_string()]);
            if agents.len() > AGENTS_MAX {
                return Err(VaultError::Agents(format!("at most {AGENTS_MAX}, not {}", agents.len())));
            }
            Ok(PutSecret { value, hosts, place: h.place.clone(), agents, apps: h.apps.clone(), people: vec![], connection: None, held: None, renew: vec![] })
        }
    }
}

/// The lives `held` records for those of `agents` and `apps` it already
/// grants: each keeps the life it was granted (FIN-678), and a name granted
/// before lives were kept stays without one (it binds as it did). A name
/// `held` does not grant has none here: its caller names its life.
pub fn kept_lives(held: Option<&Secret>, agents: &[String], apps: &[AppUse]) -> Lives {
    let mut kept = Lives::default();
    let Some(h) = held else { return kept };
    for a in agents.iter().filter(|a| h.agents.contains(a)) {
        if let Some(life) = h.lives.agents.get(a) {
            kept.agents.insert(a.clone(), life.clone());
        }
    }
    for u in apps.iter().filter(|u| h.apps.iter().any(|x| x.app == u.app)) {
        if let Some(life) = h.lives.apps.get(&u.app) {
            kept.apps.insert(u.app.clone(), life.clone());
        }
    }
    kept
}

/// The lives an ask's answer (`answered`'s `put`) grants: the asking
/// `agent` the life it asked as (`life`, its identity then), and each other
/// name the secret already grants the life it was granted, so an Allow
/// adds this agent and never renews a grant to a fragment made again since.
pub fn answer_lives(held: Option<&Secret>, put: &PutSecret, agent: &str, life: &str) -> Lives {
    let mut lives = kept_lives(held, &put.agents, &put.apps);
    lives.agents.insert(agent.to_string(), Some(life.to_string()));
    lives
}

/// The agents and apps an edit of `held` (`checked`) grants as they are
/// now: each `held` does not grant yet, and each agent or app it renews.
fn granted_now<'a>(held: Option<&Secret>, checked: &'a Checked) -> (Vec<&'a str>, Vec<&'a str>) {
    let agents = checked.agents.iter().filter(|a| checked.renew.contains(a) || !held.is_some_and(|h| h.agents.contains(a)));
    let apps = checked.apps.iter().filter(|u| checked.renew.contains(&u.app) || !held.is_some_and(|h| h.apps.iter().any(|x| x.app == u.app)));
    (agents.map(String::as_str).collect(), apps.map(|u| u.app.as_str()).collect())
}

/// The fragments whose lives an edit of `held` (`checked`) asks for: those
/// it grants as they are now (`edit_lives`).
pub fn edit_asks<'a>(held: Option<&Secret>, checked: &'a Checked) -> Vec<&'a str> {
    let (agents, apps) = granted_now(held, checked);
    agents.into_iter().chain(apps).collect()
}

/// The lives an edit of a kept secret grants (Settings: one naming the
/// revision it read): each agent and app `held` already grants keeps its
/// life (`kept_lives`), so a fragment made again since stays without it;
/// each it adds, and each agent it renews (its person turning it on
/// again), the life `now` names for it (its fragment's now, `edit_asks`).
pub fn edit_lives(held: Option<&Secret>, checked: &Checked, now: &BTreeMap<String, Option<String>>) -> Lives {
    let mut lives = kept_lives(held, &checked.agents, &checked.apps);
    let (agents, apps) = granted_now(held, checked);
    for a in agents {
        lives.agents.insert(a.to_string(), now.get(a).cloned().flatten());
    }
    for u in apps {
        lives.apps.insert(u.to_string(), now.get(u).cloned().flatten());
    }
    lives
}

/// An ask on its person's card (`GET /api/notices`): `agent_fragment` is the
/// asking agent's fragment name, `agent` is what its person calls it (its
/// title, else its label), `picture` its face, and `held` is the secret
/// currently kept under `ask.name` beside its revision (`"none"` if none).
/// - a new secret (`None`): the masked field, Save (carrying `{ held }`),
///   and Decline;
/// - one already kept (`Some`): the masked field, Allow (carrying `{
///   allow: true, held }`), Replace (the field's value, `{ replace: true,
///   held }`, FIN-1144) and Decline, saying what an Allow adds (this agent,
///   new hosts); asked to replace it (`ask.replace`), the field, Replace and
///   Decline, saying what a Replace swaps and adds. Decline alone when
///   either would pass the secret's limits.
pub fn ask_notice(
    id: &str,
    ask: &AskSecret,
    agent_fragment: &str,
    agent: &str,
    picture: Option<String>,
    expires_at: i64,
    held: (Option<&Secret>, &str),
) -> Notice {
    let route = format!("/api/vault/asks/{id}");
    let decline = NoticeAction::post("Decline", format!("{route}/decline"), serde_json::json!({}));
    let (title, detail, field, actions) = match held {
        (None, revision) => {
            let goes = match ask.hosts.is_empty() {
                true => format!("It goes nowhere until you say where, and {agent} never sees it."),
                false => format!("Only {} would receive it. {agent} gets a stand-in to send there, never the secret itself.", ask.hosts.join(", ")),
            };
            (
                format!("{agent} asks for {}", ask.name),
                goes,
                Some(NoticeField { placeholder: "Paste it here".into() }),
                vec![NoticeAction::post_field("Save to Vault", route, serde_json::json!({ "held": revision })).done(format!("{} saved to your Vault", ask.name)).grants(), decline],
            )
        }
        (Some(secret), _) if secret.connection.is_some() => {
            let title = format!("{agent} asks for {}", ask.name);
            let detail = format!("You already use {} in your Vault to lend a connected account to apps, not a pasted secret: decline this ask, or ask {agent} to use another name.", ask.name);
            (title, detail, None, vec![decline])
        }
        (Some(secret), revision) => {
            let shares = !secret.agents.iter().any(|a| a == agent_fragment);
            let hosts = join_unique(&secret.hosts, &ask.hosts);
            let new_hosts: Vec<&str> = hosts.iter().filter(|h| !secret.hosts.contains(h)).map(String::as_str).collect();
            let title = match ask.replace {
                true => format!("{agent} asks you to replace {}", ask.name),
                false => format!("{agent} asks to use {}", ask.name),
            };
            let kept = match secret.hosts.is_empty() {
                true => format!("You already keep {}, parked: sent nowhere yet.", ask.name),
                false => format!("You already keep {} for {}.", ask.name, secret.hosts.join(", ")),
            };
            if hosts.len() > HOSTS_MAX || secret.agents.len() + usize::from(shares) > AGENTS_MAX {
                let doing = if ask.replace { "Replacing it here" } else { "Allowing this" };
                let detail = format!("{kept} {doing} would pass its limit of {HOSTS_MAX} hosts and {AGENTS_MAX} agents: decline it, or change {} in Settings → Secrets.", ask.name);
                (title, detail, None, vec![decline])
            } else {
                let mut grants = Vec::new();
                if shares {
                    grants.push(format!("shares it with {agent}"));
                }
                if !new_hosts.is_empty() {
                    grants.push(format!("sends it to {} too", new_hosts.join(", ")));
                }
                let other_agents = secret.agents.iter().any(|a| a != agent_fragment);
                let has_apps = !secret.apps.is_empty();
                let others = match (!new_hosts.is_empty(), other_agents, has_apps) {
                    (true, true, true) => " Your other agents and apps that use it can send there too.",
                    (true, true, false) => " Your other agents that use it can send there too.",
                    (true, false, true) => " Your apps that use it can send there too.",
                    _ => "",
                };
                let field = Some(NoticeField { placeholder: "Paste a new value".into() });
                let replace = NoticeAction::post_field("Replace", route.clone(), serde_json::json!({ "replace": true, "held": revision })).done(format!("{} replaced in your Vault", ask.name)).grants();
                if ask.replace {
                    let swaps = match grants.is_empty() {
                        true => "Replacing it swaps its saved value.".to_string(),
                        false => format!("Replacing it swaps its saved value, {}.", grants.join(" and ")),
                    };
                    let users = match (other_agents, has_apps) {
                        (true, true) => " Your other agents and apps that use it get the new value too.",
                        (true, false) => " Your other agents that use it get the new value too.",
                        (false, true) => " Your apps that use it get the new value too.",
                        (false, false) => "",
                    };
                    let detail = format!("{kept} {swaps}{users}{others} {agent} gets a stand-in, never the secret itself.");
                    (title, detail, field, vec![replace, decline])
                } else {
                    let does = match grants.is_empty() {
                        true => "Allowing changes nothing saved.".to_string(),
                        false => format!("Allowing {}.", grants.join(" and ")),
                    };
                    let detail = format!("{kept} {does}{others} {agent} gets a stand-in, never the secret itself. To change its value, paste a new one and press Replace.");
                    let allow = NoticeAction::post("Allow", route, serde_json::json!({ "allow": true, "held": revision })).done(format!("{} allowed", ask.name)).grants();
                    (title, detail, field, vec![allow, replace, decline])
                }
            }
        }
    };
    Notice {
        id: format!("vault_ask:{id}"),
        kind: "vault_ask".into(),
        level: NoticeLevel::Info,
        title,
        text: Some(ask.why.trim().to_string()),
        detail: Some(detail),
        until: Some(Until { at: expires_at, said: "Expires".into() }),
        actions,
        must_answer: false,
        image: picture,
        field,
        // the card shows beside that agent's chat (FIN-1056)
        agent: Some(agent_fragment.to_string()),
        quiet: false,
        read: false,
        dismissible: false,
        at: None,
    }
}

/// An ask's card (`ask_notice`) for a client that draws no field and may
/// hide a card's words behind its main action (`GET /api/notices` without
/// `field=1`: iOS today): no field, and in place of Save or Allow, Open,
/// the ask's own page (`ask_url`), which draws the whole card. A grant is
/// never pressed from a card that may not show what it grants. Open is
/// where the grant is pressed, so it is marked as one (`grants`).
pub fn linked(mut notice: Notice, url: &str) -> Notice {
    let decline = notice.actions.pop();
    assert!(decline.as_ref().is_some_and(|d| d.label == "Decline"), "an ask's card ends with its Decline");
    notice.field = None;
    notice.actions = std::iter::once(NoticeAction::open("Open", url).grants()).chain(decline).collect();
    notice
}
#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Catalog {
        Catalog::parse(r#"[{"name": "openrouter", "kind": "own", "hosts": ["openrouter.ai"], "placements": [{"header": "authorization", "format": "Bearer {}"}], "env": ["OPENROUTER_API_KEY"]}]"#).expect("a catalog")
    }

    fn strings(l: &[&str]) -> Vec<String> {
        l.iter().map(|h| h.to_string()).collect()
    }

    #[test]
    fn a_vault_sends_to_at_most_eight_hosts() {
        use crate::computer::egress::VAULT_HOSTS_MAX;
        let eight: Vec<String> = (0..VAULT_HOSTS_MAX).map(|i| format!("h{i}.example.com")).collect();
        let ninth = strings(&["h8.example.com"]);
        // eight across its other secrets: a ninth host is refused, and says why
        let refused = room(&ninth, &eight, &eight).expect_err("a ninth host");
        assert!(refused.to_string().contains("at most 8 hosts") && refused.to_string().contains("would make 9"), "{refused}");
        // one it goes to already costs nothing more; a catalog's host counts as any other
        assert_eq!(room(&strings(&["h0.example.com", "h1.example.com"]), &eight, &eight), Ok(()));
        assert!(room(&strings(&["openrouter.ai"]), &eight, &eight).is_err(), "a catalog's host is one of the eight");
        // the secret that went to h7 moved to h8: still eight
        assert_eq!(room(&ninth, &eight[..7], &eight), Ok(()));
        // a Vault over the cap from before it: set again as it is, or with fewer, is fine
        let twelve: Vec<String> = (0..12).map(|i| format!("h{i}.example.com")).collect();
        assert_eq!(room(&twelve[..2], &twelve[2..], &twelve), Ok(()));
        assert_eq!(room(&twelve[..1], &twelve[2..], &twelve), Ok(()));
        assert!(room(&strings(&["new.example.com"]), &twelve[2..], &twelve).is_err(), "a host it does not go to yet");
    }

    fn put(value: &str, hosts: &[&str], place: Place, agents: &[&str]) -> PutSecret {
        PutSecret { value: Some(value.into()), hosts: hosts.iter().map(|h| h.to_string()).collect(), place, agents: agents.iter().map(|a| a.to_string()).collect(), apps: vec![], people: vec![], connection: None, held: None, renew: vec![] }
    }

    const AGENT: &str = "ada--k3x9";
    const NSEC: &str = "abababababababababababababababababababababababababababababababab";

    #[test]
    fn a_token_toward_a_host_by_default_goes_as_a_bearer_and_is_stored_so() {
        let c = check("linear", &put("lin_api_abc", &["api.linear.app", "api.linear.app"], Place::default(), &[AGENT, AGENT]), None, &catalog(), false).expect("valid");
        assert_eq!(c.hosts, ["api.linear.app"]);
        assert_eq!(c.agents, [AGENT]);
        assert_eq!(c.placing, Placing::Fill(Placement::Header { name: "authorization".into(), format: "Bearer {}".into() }));
        assert_eq!(c.place, Place { header: Some("authorization".into()), format: Some("Bearer {}".into()), ..Place::default() });
    }

    #[test]
    fn each_place_reads_as_the_catalog_s_and_a_signature_as_its_header() {
        let q = check("k", &put("v", &["a.example.com"], Place { query: Some("key".into()), ..Place::default() }, &[AGENT]), None, &catalog(), false).expect("query");
        assert_eq!(q.placing, Placing::Fill(Placement::Query { name: "key".into() }));
        let b = check("k", &put("v", &["a.example.com"], Place { basic: Some("password".into()), ..Place::default() }, &[AGENT]), None, &catalog(), false).expect("basic");
        assert_eq!(b.placing, Placing::Fill(Placement::Basic { half: Half::Password }));
        let h = check("k", &put("v", &["a.example.com"], Place { header: Some("x-api-key".into()), ..Place::default() }, &[AGENT]), None, &catalog(), false).expect("header");
        assert_eq!(h.placing, Placing::Fill(Placement::Header { name: "x-api-key".into(), format: "{}".into() }));
        let s = check("nostr-ada", &put(NSEC, &["finite.site"], Place { sign: Some("nip98".into()), ..Place::default() }, &[AGENT]), None, &catalog(), false).expect("sign");
        assert_eq!(s.placing, Placing::Nip98);
        assert_eq!(s.placing.placement(), Placement::Header { name: "authorization".into(), format: "Nostr {}".into() });
    }

    #[test]
    fn a_secret_with_no_hosts_is_parked_and_valid() {
        let c = check("telegram-ada", &put("123:abc", &[], Place::default(), &[AGENT]), None, &catalog(), false).expect("parked");
        assert!(c.hosts.is_empty());
    }

    #[test]
    fn names_a_key_uses_or_of_another_form_are_refused() {
        for name in ["openrouter", "", "Linear", "-x", "x-", "a_b", &"x".repeat(33)] {
            assert!(matches!(check(name, &put("v", &["a.example.com"], Place::default(), &[AGENT]), None, &catalog(), false), Err(VaultError::Name(_))), "{name:?}");
        }
    }

    /// A connection's name may name a secret (its placeholder is `fcx_`,
    /// the secret's `fck_`): one a person named before the deployment
    /// offered that connection is set again as it was; a key's name never.
    #[test]
    fn a_connections_name_may_name_a_secret_and_a_keys_never() {
        let c = Catalog::parse(r#"[{"name": "openrouter", "kind": "own", "hosts": ["openrouter.ai"], "placements": [{"header": "authorization", "format": "Bearer {}"}], "env": ["OPENROUTER_API_KEY"]},
            {"name": "linear", "kind": "connection", "hosts": ["api.linear.app"], "placements": [{"header": "authorization", "format": "Bearer {}"}], "env": ["LINEAR_OAUTH_ACCESS_TOKEN"]},
            {"name": "perplexity", "kind": "operator", "hosts": ["api.perplexity.ai"], "placements": [{"header": "authorization", "format": "Bearer {}"}], "env": ["PERPLEXITY_API_KEY"]}]"#).expect("a catalog");
        assert!(check("linear", &put("lin_api_abc", &["api.linear.app"], Place::default(), &[AGENT]), None, &c, false).is_ok());
        for key in ["openrouter", "perplexity"] {
            let refused = check(key, &put("v", &["a.example.com"], Place::default(), &[AGENT]), None, &c, false);
            assert!(matches!(&refused, Err(VaultError::Name(why)) if why.contains("is a key this deployment offers")), "{key}: {refused:?}");
        }
    }

    #[test]
    fn values_are_printable_tokens_or_a_nostr_key_as_hex() {
        for v in ["", "   ", "tab\tin", "é", &"x".repeat(VALUE_MAX_BYTES + 1)] {
            assert!(matches!(check("k", &put(v, &["a.example.com"], Place::default(), &[AGENT]), None, &catalog(), false), Err(VaultError::Value(_))), "{v:?}");
        }
        assert!(check("k", &put(&"x".repeat(VALUE_MAX_BYTES), &["a.example.com"], Place::default(), &[AGENT]), None, &catalog(), false).is_ok(), "at the bound");
        let sign = Place { sign: Some("nip98".into()), ..Place::default() };
        // not hex, upper case, short
        for v in ["nsec1abc", &NSEC.to_uppercase(), &NSEC[..62]] {
            assert!(matches!(check("k", &put(v, &["a.example.com"], sign.clone(), &[AGENT]), None, &catalog(), false), Err(VaultError::Value(_))), "{v:?}");
        }
    }

    fn query() -> Place {
        Place { query: Some("key".into()), ..Place::default() }
    }

    fn header(name: &str, format: &str) -> Place {
        Place { header: Some(name.into()), format: Some(format.into()), ..Place::default() }
    }

    fn basic(half: &str) -> Place {
        Place { basic: Some(half.into()), ..Place::default() }
    }

    /// Valid (FIN-1144): a paste's spaces and line ends at either end are
    /// no part of the value (`trimmed`, as it is checked and kept), a
    /// Nostr key's too; the bound is the trimmed value's.
    #[test]
    fn a_value_is_checked_and_kept_trimmed() {
        assert_eq!(trimmed("  lin_api_x\r\n"), "lin_api_x");
        assert_eq!(trimmed("\tab cd \n"), "ab cd", "inside, a space stays");
        assert_eq!(trimmed("\u{a0}x\u{200b}"), "\u{a0}x\u{200b}", "ASCII's whitespace alone: what else a paste holds is refused, not dropped");
        for place in [Place::default(), query(), basic("user")] {
            assert!(check("k", &put(" lin_api_x\n", &["a.example.com"], place.clone(), &[AGENT]), None, &catalog(), false).is_ok(), "{place:?}");
        }
        let wide = format!(" {} \n", "x".repeat(VALUE_MAX_BYTES));
        assert!(check("k", &put(&wide, &["a.example.com"], Place::default(), &[AGENT]), None, &catalog(), false).is_ok(), "the bound is the value's, its ends trimmed");
        let sign = Place { sign: Some("nip98".into()), ..Place::default() };
        assert!(check("k", &put(&format!(" {NSEC}\n"), &["finite.site"], sign, &[AGENT]), None, &catalog(), false).is_ok());
        // replay: the same put checks the same
        let p = put(" a b ", &["a.example.com"], Place::default(), &[AGENT]);
        assert_eq!(check("k", &p, None, &catalog(), false), check("k", &p, None, &catalog(), false));
    }

    /// Valid: a space inside a value is kept where its place carries one as
    /// it is: a header (the default, or one named with its format) and
    /// either half of basic auth. Invalid: in a query parameter, refused in
    /// words that say why and where, never the value.
    #[test]
    fn a_space_inside_goes_in_a_header_or_basic_auth_never_a_query() {
        let spaced = "Ab12 cd34";
        for place in [Place::default(), header("x-api-key", "{}"), header("authorization", "Token {}"), basic("user"), basic("password")] {
            assert!(check("k", &put(spaced, &["a.example.com"], place.clone(), &[AGENT]), None, &catalog(), false).is_ok(), "{place:?}");
        }
        let Err(VaultError::Value(why)) = check("k", &put(spaced, &["a.example.com"], query(), &[AGENT]), None, &catalog(), false) else { panic!("a space in a query") };
        assert_eq!(why, "it has a space after the 4th character, and a value sent in a query parameter can't hold one: paste it again without it");
    }

    /// Invalid: every other character outside plain ASCII's printing ones,
    /// refused by its kind and where it is (after how many characters),
    /// never echoing the value: an invisible or format one, a space that
    /// isn't plain, a control character, and any other outside ASCII.
    #[test]
    fn a_refused_value_says_what_kind_of_character_and_where_never_the_value() {
        let said = |v: &str, place: Place| match check("k", &put(v, &["a.example.com"], place, &[AGENT]), None, &catalog(), false) {
            Err(VaultError::Value(why)) => why,
            other => panic!("{v:?}: {other:?}"),
        };
        let cases = [
            ("ghp_AbCdEfGh\u{200b}IjKl", "it has an invisible character after the 12th character (often added when copying from a message app): paste it again without it"),
            ("\u{feff}ghp_AbCd", "it has an invisible character at its start (often added when copying from a message app): paste it again without it"),
            ("ghp_Ab\u{ad}Cd", "it has an invisible character after the 6th character (often added when copying from a message app): paste it again without it"),
            ("g\u{2060}h", "it has an invisible character after the 1st character (often added when copying from a message app): paste it again without it"),
            ("gh\u{a0}p", "it has a space that isn't a plain one after the 2nd character (often added when copying from a message app): paste it again without it"),
            ("ghp\tAb", "it has a control character after the 3rd character (a tab or a line break, say): paste it again without it"),
            ("ghp\nAb", "it has a control character after the 3rd character (a tab or a line break, say): paste it again without it"),
            ("ghp_AbCdEfGhIjK\u{2014}x", "it has a character outside plain ASCII after the 15th character (a curly quote, a long dash or an accented letter, say): paste it again without it"),
            ("ghp_AbCdEfGhIjKlMnOpQ\u{e9}", "it has a character outside plain ASCII after the 21st character (a curly quote, a long dash or an accented letter, say): paste it again without it"),
        ];
        for (v, want) in cases {
            for place in [Place::default(), query(), basic("password")] {
                let why = said(v, place);
                assert_eq!(why, want, "{v:?}");
                assert!(!why.contains("ghp") && !why.contains("Ab"), "never the value: {why}");
            }
        }
        // the first refused character is the one named
        assert!(said("ab\u{200b}c d", query()).starts_with("it has an invisible character after the 2nd"));
        assert!(said("ab cd\u{200b}", query()).starts_with("it has a space after the 2nd"));
        assert_eq!(said("", Place::default()), "it is empty: paste the whole secret");
        assert_eq!(said(&"x".repeat(VALUE_MAX_BYTES + 1), Place::default()), format!("it is longer than {VALUE_MAX_BYTES} characters: paste the secret alone"));
        // past the bound in bytes, not in characters: the character is named
        let wide = format!("{}\u{e9}", "x".repeat(VALUE_MAX_BYTES - 1));
        assert!(said(&wide, Place::default()).starts_with("it has a character outside plain ASCII after the 4095th character"));
        let shown = VaultError::Value(said("a\u{200b}", Place::default())).to_string();
        assert!(shown.starts_with("a secret's value: it has an invisible character after the 1st character"), "{shown}");
    }

    #[test]
    fn ordinals_read_as_said() {
        let got: Vec<String> = [1, 2, 3, 4, 10, 11, 12, 13, 21, 22, 23, 101, 111, 112, 4095].into_iter().map(ordinal).collect();
        assert_eq!(got, ["1st", "2nd", "3rd", "4th", "10th", "11th", "12th", "13th", "21st", "22nd", "23rd", "101st", "111th", "112th", "4095th"]);
    }

    #[test]
    fn hosts_are_exact_public_names_and_at_most_eight() {
        for h in ["1.2.3.4", "[::1]", "localhost", "api.fragment.internal", "fragment.internal", "*.example.com", "Example.com", "example.com:443", "https://example.com", "example", "example.com."] {
            assert!(matches!(check("k", &put("v", &[h], Place::default(), &[AGENT]), None, &catalog(), false), Err(VaultError::Hosts(_))), "{h:?}");
        }
        let nine: Vec<String> = (0..9).map(|i| format!("h{i}.example.com")).collect();
        let nine: Vec<&str> = nine.iter().map(String::as_str).collect();
        assert!(matches!(check("k", &put("v", &nine, Place::default(), &[AGENT]), None, &catalog(), false), Err(VaultError::Hosts(_))));
    }

    #[test]
    fn places_are_one_of_the_four_and_held_to_the_catalog_s_rules() {
        let two = Place { header: Some("authorization".into()), query: Some("key".into()), ..Place::default() };
        let format_alone = Place { format: Some("Bearer {}".into()), ..Place::default() };
        let hop = Place { header: Some("host".into()), ..Place::default() };
        let ours = Place { header: Some("x-fragment-agent".into()), ..Place::default() };
        let no_slot = Place { header: Some("authorization".into()), format: Some("Bearer".into()), ..Place::default() };
        let sign_and_header = Place { header: Some("authorization".into()), sign: Some("nip98".into()), ..Place::default() };
        let other_half = Place { basic: Some("both".into()), ..Place::default() };
        let other_sign = Place { sign: Some("nip46".into()), ..Place::default() };
        for p in [two, format_alone, hop, ours, no_slot, sign_and_header, other_half, other_sign] {
            assert!(matches!(check("k", &put(NSEC, &["a.example.com"], p.clone(), &[AGENT]), None, &catalog(), false), Err(VaultError::Place(_))), "{p:?}");
        }
    }

    #[test]
    fn a_secret_names_one_to_sixteen_agents_by_fragment_name() {
        assert!(matches!(check("k", &put("v", &["a.example.com"], Place::default(), &[]), None, &catalog(), false), Err(VaultError::Agents(_))));
        assert!(matches!(check("k", &put("v", &["a.example.com"], Place::default(), &["ada"]), None, &catalog(), false), Err(VaultError::Agents(_))));
        let many: Vec<String> = (0..17).map(|i| format!("a{i}--k3x9")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert!(matches!(check("k", &put("v", &["a.example.com"], Place::default(), &many), None, &catalog(), false), Err(VaultError::Agents(_))));
    }

    fn app(app: &str, key: &str) -> AppUse {
        AppUse { app: app.into(), key: key.into() }
    }

    fn with_apps(put: PutSecret, apps: &[AppUse]) -> PutSecret {
        PutSecret { apps: apps.to_vec(), ..put }
    }

    const APP: &str = "tg--k3x9";

    /// Goal: a secret is bound per app as per agent (FIN-615, PR 12), an app
    /// under the name its code fills. Method: an app alone, apps beside
    /// agents, repeats; then each way an app's binding is wrong.
    #[test]
    fn a_secret_may_name_apps_each_once_under_a_name_its_code_fills() {
        let alone = check("telegram-ada", &with_apps(put("123:abc", &["api.telegram.org"], Place::default(), &[]), &[app(APP, "TELEGRAM_BOT_TOKEN")]), None, &catalog(), false).expect("an app alone");
        assert_eq!((alone.agents.len(), alone.apps), (0, vec![app(APP, "TELEGRAM_BOT_TOKEN")]));
        let both = check("linear", &with_apps(put("lin", &["api.linear.app"], Place::default(), &[AGENT]), &[app("b--k3x9", "LINEAR"), app("a--k3x9", "LINEAR"), app("b--k3x9", "LINEAR")]), None, &catalog(), false).expect("apps beside an agent");
        assert_eq!(both.apps, vec![app("a--k3x9", "LINEAR"), app("b--k3x9", "LINEAR")], "sorted, each once");
        let bad = [
            vec![app("tg", "TOKEN")],
            vec![app(APP, "token")],
            vec![app(APP, "_TOKEN")],
            vec![app(APP, "TOKEN"), app(APP, "OTHER")],
            (0..=APPS_MAX).map(|i| app(&format!("a{i}--k3x9"), "TOKEN")).collect(),
        ];
        for apps in bad {
            let refused = check("k", &with_apps(put("v", &["a.example.com"], Place::default(), &[]), &apps), None, &catalog(), false);
            assert!(matches!(refused, Err(VaultError::Apps(_))), "{apps:?}: {refused:?}");
        }
        // a key that signs never leaves its Vault, so no app's code places it
        let signer = check("nostr-ada", &with_apps(put(NSEC, &["finite.site"], sign(), &[AGENT]), &[app(APP, "NOSTR")]), None, &catalog(), false);
        assert!(matches!(&signer, Err(VaultError::Apps(why)) if why.contains("never leaves")), "{signer:?}");
    }

    /// Goal: an app's key is filled by one secret of its person's. Method:
    /// another secret binding the same app's key, the same app under
    /// another key, and the secret itself set again.
    #[test]
    fn an_apps_key_is_bound_by_one_secret_alone() {
        let tg = [app(APP, "TELEGRAM_BOT_TOKEN")];
        let other = [app(APP, "OTHER"), app("b--k3x9", "TELEGRAM_BOT_TOKEN")];
        let held = [("telegram-ada", &tg[..]), ("other", &other[..])];
        assert_eq!(binds_already("telegram-new", &tg, held), Some(("telegram-ada", tg[0].clone())));
        assert_eq!(binds_already("telegram-ada", &tg, held), None, "the secret set again is not another");
        assert_eq!(binds_already("x", &[app(APP, "THIRD")], held), None);
    }

    /// Goal: a lend adds one app's name for a secret and nothing else, held
    /// to a put's rules. Method: a new app, the same app renamed, a signing
    /// key, a bad name.
    #[test]
    fn a_lend_names_one_app_once_and_is_held_to_a_puts_rules() {
        let bearer = Place { header: Some("authorization".into()), format: Some("Bearer {}".into()), ..Place::default() };
        let held = [app("b--k3x9", "OTHER")];
        assert_eq!(lend(&held, &bearer, APP, "TOKEN"), Ok(vec![app("b--k3x9", "OTHER"), app(APP, "TOKEN")]));
        assert_eq!(lend(&[app(APP, "OLD")], &bearer, APP, "NEW"), Ok(vec![app(APP, "NEW")]), "an app's name for it replaced, never two");
        assert!(matches!(lend(&[], &sign(), APP, "TOKEN"), Err(VaultError::Apps(_))), "a key that signs is lent to no app");
        assert!(matches!(lend(&[], &bearer, APP, "token"), Err(VaultError::Apps(_))));
    }

    /// Goal: a dev or e2e fleet's fakes may be a Vault secret's hosts, as an
    /// app's own secret's, and nowhere else; `.internal` never. Method: each
    /// host, local and not.
    #[test]
    fn a_local_fleet_takes_its_own_hosts_and_never_an_internal_one() {
        for h in ["127.0.0.1", "10.0.0.7", "localhost"] {
            assert!(host_ok(h, true), "{h}");
            assert!(!host_ok(h, false), "{h}");
        }
        for h in ["api.fragment.internal", "fragment.internal", "Localhost", "127.0.0.1:8080"] {
            assert!(!host_ok(h, true), "{h}");
        }
        assert!(host_ok("api.telegram.org", true) && host_ok("api.telegram.org", false));
    }

    /// Goal: rows and puts from before apps read as they did, and a secret
    /// with none writes none (the wire's lock: added, nothing an older client
    /// feels). Method: the old forms, decoded and encoded.
    #[test]
    fn a_secret_from_before_apps_reads_with_none_and_writes_none() {
        let row: fragment_proto::vault::Secret = serde_json::from_str(r#"{"name":"linear","hosts":["api.linear.app"],"place":{},"agents":["ada--k3x9"],"setAt":7}"#).expect("an older row");
        assert!(row.apps.is_empty());
        assert!(!serde_json::to_string(&row).expect("json").contains("apps"));
        let put: PutSecret = serde_json::from_str(r#"{"hosts":["api.telegram.org"],"agents":[],"apps":[{"app":"tg--k3x9","key":"TELEGRAM_BOT_TOKEN"}]}"#).expect("a put with apps");
        assert_eq!(put.apps, vec![app(APP, "TELEGRAM_BOT_TOKEN")]);
        assert!(serde_json::from_str::<PutSecret>(r#"{"hosts":[],"agents":[],"apps":[{"app":"tg--k3x9","key":"K","as":"x"}]}"#).is_err(), "an app's binding is its two fields");
    }

    /// Goal: a secret granted to an agent or app is used by the life it was
    /// granted in, never by a fragment made again under its name (FIN-678;
    /// Codex on #1548: a replacement agent inherited a Vault grant). A grant
    /// from before lives were kept binds to the first life that uses it,
    /// so no agent is cut off by the release. Method: each case of
    /// `life_use`, on lives as a put keeps them.
    #[test]
    fn a_grant_is_its_lifes_and_a_name_made_again_uses_none() {
        let (old, new) = ("npub1old", "npub1new");
        let lives: BTreeMap<String, Option<String>> = [(AGENT.to_string(), Some(old.to_string())), (APP.to_string(), None)].into();
        assert_eq!(life_use(&lives, AGENT, old), LifeUse::Its, "the live agent keeps using it");
        assert_eq!(life_use(&lives, AGENT, new), LifeUse::Not, "the agent made again under its name uses none of it");
        assert_eq!(life_use(&lives, APP, new), LifeUse::Not, "a name no fragment held as it was granted: none, whatever is made since");
        assert_eq!(life_use(&BTreeMap::new(), AGENT, new), LifeUse::Binds, "granted before lives were kept: the first life that uses it");
        let checked = check("linear", &with_apps(put("v", &["api.linear.app"], Place::default(), &[AGENT, "bo--k3x9"]), &[app(APP, "LINEAR"), app(AGENT, "LINEAR")]), None, &catalog(), false).expect("agents and apps");
        assert_eq!(checked.named(), (vec![AGENT, "bo--k3x9"], vec![AGENT, APP]), "its agents and its apps, each grant's own");
        // a name both an agent and an app: a lend renews the app's grant alone
        let mut both = fragment_proto::vault::Lives::default();
        both.agents.insert(AGENT.into(), Some(old.into()));
        both.apps.insert(AGENT.into(), Some(new.into()));
        assert_eq!(life_use(&both.agents, AGENT, new), LifeUse::Not, "the agent made again uses no agent grant a lend to its app renewed");
        assert_eq!(life_use(&both.apps, AGENT, new), LifeUse::Its);
    }

    /// Goal: a grant from before lives were kept stays usable by the life
    /// holding its name (no agent or app loses one with the release), and
    /// once a life of the name ends, it is that life's: the name made again
    /// binds none of it (Codex on #1548). A grant bound already keeps its
    /// life, and another name's is untouched. Method: `ended` on a secret
    /// from before lives, then `life_use` for the next life.
    #[test]
    fn a_grant_from_before_lives_is_its_ended_lifes_and_never_the_next() {
        let (old, new) = ("npub1old", "npub1new");
        let agents = vec![AGENT.to_string(), "bo--k3x9".to_string()];
        let apps = vec![app(APP, "LINEAR")];
        let mut lives = Lives::default();
        assert_eq!(life_use(&lives.agents, AGENT, old), LifeUse::Binds, "before any end: the life holding the name binds it");
        assert!(ended(&agents, &apps, &mut lives, AGENT, old));
        assert_eq!(life_use(&lives.agents, AGENT, new), LifeUse::Not, "the agent made again binds none of it");
        assert_eq!(life_use(&lives.agents, "bo--k3x9", new), LifeUse::Binds, "another agent's grant is untouched");
        assert!(ended(&agents, &apps, &mut lives, APP, old));
        assert_eq!(life_use(&lives.apps, APP, new), LifeUse::Not);
        lives.agents.insert("bo--k3x9".into(), Some(new.into()));
        assert!(!ended(&agents, &apps, &mut lives, "bo--k3x9", old), "a grant bound already keeps its life");
        assert_eq!(life_use(&lives.agents, "bo--k3x9", new), LifeUse::Its);
        assert!(!ended(&agents, &apps, &mut lives, "zed--k3x9", old), "a name it doesn't grant: nothing");
    }

    /// Goal: every grant from before lives were kept is bound once, as its
    /// first use would have bound it: to the life holding its name now, or
    /// to none where no fragment holds it (that life ended); a grant bound
    /// already keeps its life, and a name not answered stays unbound, for a
    /// later run. Asked again, nothing changes (replay). Method: `unbound`
    /// and `bind_all` on a secret from before lives, then `life_use`.
    #[test]
    fn grants_from_before_lives_are_bound_once_to_the_life_holding_each_name() {
        let (old, now_its) = ("npub1old", "npub1now");
        let agents = vec![AGENT.to_string(), "bo--k3x9".to_string(), "gone--k3x9".to_string(), "slow--k3x9".to_string()];
        let apps = vec![app(APP, "LINEAR"), app(AGENT, "LINEAR")];
        let mut lives = Lives::default();
        lives.agents.insert("bo--k3x9".into(), Some(old.into()));
        assert_eq!(unbound(&agents, &apps, &lives), vec![AGENT, "gone--k3x9", "slow--k3x9", APP], "each unbound name once, an agent's and an app's grant of one name together, in order");
        let now: BTreeMap<String, Option<String>> =
            [(AGENT.to_string(), Some(now_its.to_string())), (APP.to_string(), Some(now_its.to_string())), ("gone--k3x9".to_string(), None), ("bo--k3x9".to_string(), Some(now_its.to_string()))].into();
        assert!(bind_all(&agents, &apps, &mut lives, &now));
        assert_eq!(life_use(&lives.agents, AGENT, now_its), LifeUse::Its, "the life holding the name uses it, as it did");
        assert_eq!(life_use(&lives.apps, AGENT, now_its), LifeUse::Its, "an app's grant of the name too, its own");
        assert_eq!(life_use(&lives.apps, APP, now_its), LifeUse::Its);
        assert_eq!(life_use(&lives.agents, "gone--k3x9", now_its), LifeUse::Not, "no fragment holds it: none, whatever is made since");
        assert_eq!(life_use(&lives.agents, "bo--k3x9", old), LifeUse::Its, "a grant bound already keeps its life");
        assert_eq!(life_use(&lives.agents, "slow--k3x9", now_its), LifeUse::Binds, "a name not answered stays for a later run");
        assert_eq!(unbound(&agents, &apps, &lives), vec!["slow--k3x9"]);
        let kept = lives.clone();
        assert!(!bind_all(&agents, &apps, &mut lives, &now), "asked again: nothing to bind");
        assert_eq!(lives, kept);
    }

    /// Goal: a secret kept before lives reads with none, and one with lives
    /// writes them as `{name: npub | null}` (the wire's lock: added).
    #[test]
    fn a_secret_from_before_lives_reads_with_none_and_writes_them_since() {
        let row: fragment_proto::vault::Secret = serde_json::from_str(r#"{"name":"linear","hosts":["api.linear.app"],"place":{},"agents":["ada--k3x9"],"setAt":7}"#).expect("an older row");
        assert!(row.lives.is_empty());
        assert!(serde_json::to_string(&row).expect("json").contains(r#""lives":{}"#), "none, written as none");
        let lives = fragment_proto::vault::Lives { agents: [(AGENT.to_string(), Some("npub1old".to_string()))].into(), apps: [(APP.to_string(), None)].into() };
        let lived = fragment_proto::vault::Secret { lives, ..row };
        let text = serde_json::to_string(&lived).expect("json");
        assert!(text.contains(r#""lives":{"agents":{"ada--k3x9":"npub1old"},"apps":{"tg--k3x9":null}}"#), "{text}");
        assert_eq!(serde_json::from_str::<fragment_proto::vault::Secret>(&text).expect("read back"), lived);
    }

    fn keep(hosts: &[&str], place: Place, agents: &[&str]) -> PutSecret {
        PutSecret { value: None, ..put("unused", hosts, place, agents) }
    }

    fn sign() -> Place {
        Place { sign: Some("nip98".into()), ..Place::default() }
    }

    /// A Nostr key handed off parked (FIN-463 F11) is pointed at its host
    /// by its person with no value: kept, and still a signer.
    #[test]
    fn a_parked_key_set_again_with_no_value_keeps_it_toward_its_new_hosts() {
        let parked = check("nostr-ada--k3x9", &put(NSEC, &[], sign(), &[AGENT]), None, &catalog(), false).expect("parked");
        let parked_sec = held(&[], parked.place, &[AGENT]);
        let c = check("nostr-ada--k3x9", &keep(&["finite.site"], sign(), &[AGENT]), Some(&parked_sec), &catalog(), false).expect("kept");
        assert_eq!((c.hosts, c.placing), (vec!["finite.site".to_string()], Placing::Nip98));
        // a fill's value kept from one fill place to another
        let bearer = check("linear", &put("lin_api_abc", &["api.linear.app"], Place::default(), &[AGENT]), None, &catalog(), false).expect("bearer");
        let bearer_sec = held(&["api.linear.app"], bearer.place, &[AGENT]);
        let q = check("linear", &keep(&["api.linear.app"], Place { query: Some("key".into()), ..Place::default() }, &[AGENT, "bo--k3x9"]), Some(&bearer_sec), &catalog(), false).expect("query");
        assert_eq!((q.placing, q.agents), (Placing::Fill(Placement::Query { name: "key".into() }), vec![AGENT.to_string(), "bo--k3x9".to_string()]));
    }

    #[test]
    fn no_value_for_a_new_secret_or_across_sign_and_fill_is_refused() {
        let new = check("nostr-ada", &keep(&["finite.site"], sign(), &[AGENT]), None, &catalog(), false);
        assert!(matches!(&new, Err(VaultError::Value(why)) if why.contains("a new one needs its value")), "{new:?}");
        let signer = held(&[], sign(), &[AGENT]);
        let to_fill = check("nostr-ada", &keep(&["finite.site"], Place::default(), &[AGENT]), Some(&signer), &catalog(), false);
        assert!(matches!(&to_fill, Err(VaultError::Value(why)) if why.contains("Nostr key that signs")), "{to_fill:?}");
        let bearer = held(&["api.linear.app"], Place { header: Some("authorization".into()), format: Some("Bearer {}".into()), ..Place::default() }, &[AGENT]);
        let to_sign = check("linear", &keep(&["api.linear.app"], sign(), &[AGENT]), Some(&bearer), &catalog(), false);
        assert!(matches!(&to_sign, Err(VaultError::Value(why)) if why.contains("set it again with a Nostr key")), "{to_sign:?}");
        // a stored place that reads as none keeps nothing
        let two = held(&["api.linear.app"], Place { header: Some("authorization".into()), query: Some("key".into()), ..Place::default() }, &[AGENT]);
        assert!(matches!(check("linear", &keep(&["api.linear.app"], Place::default(), &[AGENT]), Some(&two), &catalog(), false), Err(VaultError::Value(_))));
    }

    /// With no value, everything else is checked as with one.
    #[test]
    fn no_value_is_no_pass_on_the_name_hosts_place_or_agents() {
        let signer = held(&[], sign(), &[AGENT]);
        let held = Some(&signer);
        assert!(matches!(check("openrouter", &keep(&["finite.site"], sign(), &[AGENT]), held, &catalog(), false), Err(VaultError::Name(_))));
        assert!(matches!(check("k", &keep(&["1.2.3.4"], sign(), &[AGENT]), held, &catalog(), false), Err(VaultError::Hosts(_))));
        assert!(matches!(check("k", &keep(&["finite.site"], Place { sign: Some("nip46".into()), ..Place::default() }, &[AGENT]), held, &catalog(), false), Err(VaultError::Place(_))));
        assert!(matches!(check("k", &keep(&["finite.site"], sign(), &[]), held, &catalog(), false), Err(VaultError::Agents(_))));
        assert!(matches!(check("k", &keep(&["finite.site"], sign(), &["ada"]), held, &catalog(), false), Err(VaultError::Agents(_))));
    }

    /// An older client's put, a value and all, reads as it did, and one
    /// with no value writes no `value` field at all.
    #[test]
    fn a_put_with_a_value_reads_as_before_and_one_without_names_none() {
        let old: PutSecret = serde_json::from_str(r#"{"value":"lin_api_abc","hosts":["api.linear.app"],"agents":["ada--k3x9"]}"#).expect("an older client's put");
        assert_eq!(old, put("lin_api_abc", &["api.linear.app"], Place::default(), &[AGENT]));
        let none: PutSecret = serde_json::from_str(r#"{"hosts":["finite.site"],"place":{"sign":"nip98"},"agents":["ada--k3x9"]}"#).expect("a put with no value");
        assert_eq!(none.value, None);
        assert!(!serde_json::to_string(&none).expect("json").contains("value"));
    }

    #[test]
    fn a_name_that_could_choose_another_route_is_no_name() {
        for bad in ["../delete/nostr", "%2e%2e/delete/nostr", "%2E%2E%2Fdelete%2Fnostr", "..%2fdelete%2fnostr", "nostr/x", "nostr/../delete", "..", ".", "a.b", "a%2fb", "a\\b", "a?b", "a#b", ""] {
            assert!(name_form(bad).is_err(), "{bad:?}");
        }
        assert_eq!(name_form("telegram-bot"), Ok(()));
    }
    fn ask(name: &str, why: &str, hosts: &[&str]) -> AskSecret {
        AskSecret { name: name.into(), why: why.into(), hosts: hosts.iter().map(|h| h.to_string()).collect(), replace: false }
    }

    /// `ask`, asking its person to replace the secret (`--replace`).
    fn replacing(name: &str, why: &str, hosts: &[&str]) -> AskSecret {
        AskSecret { replace: true, ..ask(name, why, hosts) }
    }

    /// Goal: an agent asks for a secret by a Vault name, in one short line,
    /// toward a secret's hosts. Method: each part valid, then each wrong.
    #[test]
    fn an_ask_names_a_secret_why_in_a_line_and_a_secrets_hosts() {
        assert!(ask_ok(&ask("github", "To push your shop's code", &["api.github.com"]), &catalog(), false).is_ok());
        assert!(ask_ok(&ask("github", "Kept for later", &[]), &catalog(), false).is_ok(), "no hosts: parked, as a put may be");
        for (bad, what) in [
            (ask("openrouter", "a key the deployment offers", &[]), "name"),
            (ask("GitHub", "x", &[]), "name"),
            (ask("github", "", &[]), "why"),
            (ask("github", "   ", &[]), "why"),
            (ask("github", &"x".repeat(WHY_MAX_CHARS + 1), &[]), "why"),
            (ask("github", "two\nlines", &[]), "why"),
            (ask("github", "x", &["https://api.github.com"]), "hosts"),
            (ask("github", "x", &["*.github.com"]), "hosts"),
            (ask("github", "x", &["api.fragment.internal"]), "hosts"),
            (ask("github", "x", &["a.example.com"; 9]), "hosts"),
        ] {
            assert!(ask_ok(&bad, &catalog(), false).is_err(), "{what}: {bad:?}");
        }
        assert!(ask_ok(&ask("github", &"é".repeat(WHY_MAX_CHARS), &[]), &catalog(), false).is_ok(), "counted in characters, not bytes");
    }

    #[test]
    fn an_ask_is_held_to_the_vaults_hosts_as_its_answer_would_be() {
        use crate::computer::egress::VAULT_HOSTS_MAX;
        let eight: Vec<String> = (0..VAULT_HOSTS_MAX).map(|i| format!("h{i}.example.com")).collect();
        // a new secret toward a ninth host: refused as the ask is made, in the cap's words
        let new = ask_hosts(&ask("ninth", "a ninth", &["h8.example.com"]), None);
        assert_eq!(new, strings(&["h8.example.com"]));
        let refused = room(&new, &eight, &eight).expect_err("a ninth host").to_string();
        assert!(refused.contains("at most 8 hosts") && refused.contains("would make 9"), "{refused}");
        // a catalog's host is one of the eight too
        assert!(room(&ask_hosts(&ask("router", "a catalog host", &["openrouter.ai"]), None), &eight, &eight).is_err());
        // one toward a host the Vault goes to already costs nothing
        assert_eq!(room(&ask_hosts(&ask("again", "same host", &["h0.example.com"]), None), &eight, &eight), Ok(()));
        // an Allow's hosts are the kept secret's and the asked ones together
        let kept = held(&["h7.example.com"], Place::default(), &["other"]);
        let allow = ask_hosts(&ask("site7", "and a ninth", &["h8.example.com"]), Some(&kept));
        assert_eq!(allow, strings(&["h7.example.com", "h8.example.com"]));
        assert!(room(&allow, &eight[..7], &eight).is_err(), "Allow adding a ninth host");
        assert_eq!(room(&ask_hosts(&ask("site7", "no new host", &[]), Some(&kept)), &eight[..7], &eight), Ok(()));
    }

    /// Goal: an ask's answer grants the asking agent the life it asked as,
    /// and every other name its secret grants keeps its own life: an app or
    /// agent made again since is never renewed by it; a name from before
    /// lives were kept stays without one.
    #[test]
    fn an_answer_grants_the_asker_its_life_and_keeps_the_rest() {
        let app = |a: &str| AppUse { app: a.into(), key: "KEY".into() };
        let mut h = held(&["h0.example.com"], Place::default(), &["old-agent", "legacy-agent"]);
        h.apps = vec![app("bot--1")];
        h.lives.agents.insert("old-agent".into(), Some("npub-old-agent-life".into()));
        h.lives.apps.insert("bot--1".into(), Some("npub-first-bot-life".into()));
        // an Allow: the asker added beside what the secret grants
        let put = PutSecret { value: None, hosts: vec![], place: Place::default(), agents: vec!["old-agent".into(), "legacy-agent".into(), "asker".into()], apps: vec![app("bot--1")], people: vec![], connection: None, held: None, renew: vec![] };
        let lives = answer_lives(Some(&h), &put, "asker", "npub-asker-life");
        assert_eq!(lives.agents.get("asker"), Some(&Some("npub-asker-life".into())));
        assert_eq!(lives.agents.get("old-agent"), Some(&Some("npub-old-agent-life".into())), "kept, whatever holds the name now");
        assert_eq!(lives.agents.get("legacy-agent"), None, "granted before lives: still without one");
        assert_eq!(lives.apps.get("bot--1"), Some(&Some("npub-first-bot-life".into())));
        // the asker already granted, as another life: the one it asked as
        h.lives.agents.insert("asker".into(), Some("npub-earlier-asker".into()));
        h.agents.push("asker".into());
        assert_eq!(answer_lives(Some(&h), &put, "asker", "npub-asker-life").agents.get("asker"), Some(&Some("npub-asker-life".into())));
        // a new secret: the asker alone
        let save = PutSecret { value: Some("v".into()), hosts: vec![], place: Place::default(), agents: vec!["asker".into()], apps: vec![], people: vec![], connection: None, held: None, renew: vec![] };
        let lives = answer_lives(None, &save, "asker", "npub-asker-life");
        assert_eq!((lives.agents.len(), lives.apps.len()), (1, 0));
        // kept_lives names nothing a secret does not grant
        assert!(kept_lives(Some(&h), &["someone-new".into()], &[app("other--2")]).agents.is_empty());
    }

    /// Goal: a Settings edit keeps each grant it leaves as it was (a
    /// fragment made again since stays without the secret), grants each
    /// name it adds the life that name holds now, and grants an agent it
    /// renews (its person turning it on again) the life it holds now; a
    /// renew outside an edit, or of an agent it does not name, is refused.
    #[test]
    fn an_edit_keeps_what_it_leaves_and_grants_what_it_adds_or_renews_now() {
        let app = |a: &str| AppUse { app: a.into(), key: "KEY".into() };
        let mut h = held(&["h0.example.com"], Place::default(), &["kept--k3x9", "remade--k3x9"]);
        h.apps = vec![app("bot--b4t2")];
        h.lives.agents.insert("kept--k3x9".into(), Some("npub-first-life".into()));
        h.lives.agents.insert("remade--k3x9".into(), Some("npub-old-life".into()));
        h.lives.apps.insert("bot--b4t2".into(), Some("npub-first-bot".into()));
        let edit = |renew: &[&str]| PutSecret {
            held: Some("rev1".into()),
            renew: renew.iter().map(|a| a.to_string()).collect(),
            apps: vec![app("bot--b4t2")],
            ..keep(&["h0.example.com"], Place::default(), &["kept--k3x9", "remade--k3x9", "added--k3x9"])
        };
        let checked = check("github", &edit(&[]), Some(&h), &catalog(), false).expect("an edit");
        assert_eq!(edit_asks(Some(&h), &checked), vec!["added--k3x9"], "only what it adds");
        let now: BTreeMap<String, Option<String>> = [("added--k3x9".to_string(), Some("npub-added-now".to_string()))].into();
        let lives = edit_lives(Some(&h), &checked, &now);
        assert_eq!(lives.agents.get("kept--k3x9"), Some(&Some("npub-first-life".into())), "kept, though a fragment of its name may be another now");
        assert_eq!(lives.agents.get("remade--k3x9"), Some(&Some("npub-old-life".into())), "made again since: still without it");
        assert_eq!(lives.agents.get("added--k3x9"), Some(&Some("npub-added-now".into())));
        assert_eq!(lives.apps.get("bot--b4t2"), Some(&Some("npub-first-bot".into())));
        // its person turns the agent made again since on: it, as it is now
        let renewed = check("github", &edit(&["remade--k3x9"]), Some(&h), &catalog(), false).expect("a renew");
        assert_eq!(edit_asks(Some(&h), &renewed), vec!["added--k3x9", "remade--k3x9"]);
        let now: BTreeMap<String, Option<String>> = [("added--k3x9".to_string(), Some("npub-added-now".to_string())), ("remade--k3x9".to_string(), Some("npub-new-life".to_string()))].into();
        let lives = edit_lives(Some(&h), &renewed, &now);
        assert_eq!(lives.agents.get("remade--k3x9"), Some(&Some("npub-new-life".into())));
        assert_eq!(lives.agents.get("kept--k3x9"), Some(&Some("npub-first-life".into())), "the others keep theirs");
        // a renew is an edit's, of an agent or app it names
        let outside = PutSecret { held: None, ..edit(&["remade--k3x9"]) };
        assert!(matches!(check("github", &outside, Some(&h), &catalog(), false), Err(VaultError::Agents(e)) if e.contains("held")));
        assert!(matches!(check("github", &edit(&["someone--k3x9"]), Some(&h), &catalog(), false), Err(VaultError::Agents(e)) if e.contains("not one of the agents")));
    }

    fn held(hosts: &[&str], place: Place, agents: &[&str]) -> Secret {
        Secret {
            name: "github".into(),
            hosts: hosts.iter().map(|h| h.to_string()).collect(),
            place,
            agents: agents.iter().map(|a| a.to_string()).collect(),
            apps: vec![],
            people: vec![], connection: None,
            lives: Default::default(),
            set_at: 1,
            revision: None,
        }
    }

    #[test]
    fn ask_id_and_url_follow_their_forms() {
        let id = "0123456789abcdef0123456789abcdef";
        assert!(ask_id_ok(id));
        for bad in ["", "0123", &"A".repeat(32), &"g".repeat(32), "../0123456789abcdef0123456789abc"] {
            assert!(!ask_id_ok(bad), "{bad:?}");
        }
        assert_eq!(ask_url("https://finite.chat/", id), format!("https://finite.chat/vault/ask/{id}"));
        assert_eq!(ask_url("https://finite.chat", id), format!("https://finite.chat/vault/ask/{id}"));
    }

    /// Goal: an answer makes a new secret for the asking agent alone when none
    /// is held, and an Allow for an existing secret keeps its sealed value,
    /// place and lent apps while adding the asking agent and unioning hosts.
    /// Method: new, shared to second agent (with lent apps preserved), widened
    /// with new host, and every invalid mix.
    #[test]
    fn an_answer_makes_a_new_secret_or_allows_an_existing_one_without_overwriting() {
        let new_ans = AnswerAsk { held: "none".into(), value: Some(" ghp_abc \n".into()), allow: false, replace: false };
        let new = answered(&ask("github", "push", &["uploads.github.com", "api.github.com"]), AGENT, None, &new_ans).expect("answered");
        assert_eq!(new, PutSecret { value: Some("ghp_abc".into()), hosts: vec!["api.github.com".into(), "uploads.github.com".into()], place: Place::default(), agents: vec![AGENT.into()], apps: vec![], people: vec![], connection: None, held: None, renew: vec![] }, "trimmed as a paste ends");
        assert!(check("github", &new, None, &catalog(), false).is_ok());

        for blank in [None, Some(String::new()), Some("  \n".into())] {
            let bad = AnswerAsk { held: "none".into(), value: blank.clone(), allow: false, replace: false };
            assert!(matches!(answered(&ask("github", "push", &[]), AGENT, None, &bad), Err(VaultError::Ask(_))), "{blank:?}");
        }
        assert!(matches!(
            answered(&ask("github", "push", &[]), AGENT, None, &AnswerAsk { held: "none".into(), value: None, allow: true, replace: false }),
            Err(VaultError::Ask(_))
        ), "cannot Allow when no secret exists");

        // existing secret: second agent allowed, keeping value, place and lent apps, adding agent & unioning hosts
        let custom_place = Place { header: Some("x-token".into()), format: Some("Token {}".into()), ..Place::default() };
        let lent = vec![AppUse { app: APP.into(), key: "BOT_TOKEN".into() }];
        let mut existing = held(&["api.github.com"], custom_place.clone(), &[AGENT]);
        existing.apps = lent.clone();
        let allow_ans = AnswerAsk { held: "rev1".into(), value: None, allow: true, replace: false };
        let shared = answered(&ask("github", "upload", &["uploads.github.com"]), "bea--k3x9", Some(&existing), &allow_ans).expect("allowed");
        assert_eq!(shared, PutSecret {
            value: None,
            hosts: vec!["api.github.com".into(), "uploads.github.com".into()],
            place: custom_place.clone(),
            agents: vec![AGENT.into(), "bea--k3x9".into()],
            apps: lent,
            people: vec![], connection: None,
            held: None,
            renew: vec![],
        });
        assert!(check("github", &shared, Some(&existing), &catalog(), false).is_ok());

        // existing secret: refuses overwrite (allow: false) or value on Allow
        assert!(matches!(
            answered(&ask("github", "rotate", &[]), AGENT, Some(&existing), &AnswerAsk { held: "rev1".into(), value: Some("new_val".into()), allow: false, replace: false }),
            Err(VaultError::Ask(_))
        ));
        assert!(matches!(
            answered(&ask("github", "share", &[]), "bea--k3x9", Some(&existing), &AnswerAsk { held: "rev1".into(), value: Some("new_val".into()), allow: true, replace: false }),
            Err(VaultError::Ask(_))
        ));
        // exceeding host cap on union is refused
        let eight = held(&["a.example.com", "b.example.com", "c.example.com", "d.example.com", "e.example.com", "f.example.com", "g.example.com", "h.example.com"], Place::default(), &[AGENT]);
        assert!(matches!(
            answered(&ask("github", "more", &["i.example.com"]), "bea--k3x9", Some(&eight), &allow_ans),
            Err(VaultError::Hosts(_))
        ));
    }

    /// Goal: the card says who asks, why, where it goes, and that the
    /// agent never sees it: Save + masked field for a new secret, and
    /// Allow + Decline (no field, carrying held revision) when the secret
    /// already exists (sharing to another agent, widening hosts, or
    /// changing nothing). Method: every card variant on the wire.
    #[test]
    fn the_card_says_who_why_where_and_carries_the_field_or_allow() {
        let id = "0123456789abcdef0123456789abcdef";
        let n = ask_notice(id, &ask("github", "To push your shop's code", &["api.github.com"]), AGENT, "Juniper", Some("/p".into()), 9, (None, "none"));
        assert_eq!(n.title, "Juniper asks for github");
        assert_eq!(n.text.as_deref(), Some("To push your shop's code"));
        assert_eq!(n.detail.as_deref(), Some("Only api.github.com would receive it. Juniper gets a stand-in to send there, never the secret itself."));
        assert_eq!(n.until, Some(Until { at: 9, said: "Expires".into() }));
        assert_eq!(n.actions[0].body, Some(serde_json::json!({ "held": "none" })));
        // its main answer, and what the page says once it is taken: the name
        assert_eq!((n.actions[0].label.as_str(), n.actions[0].done.as_deref()), ("Save to Vault", Some("github saved to your Vault")));
        assert!(n.actions[1].done.is_none(), "a Decline says nothing");
        assert!(n.field.is_some() && n.actions[0].field && n.actions[0].post.as_deref() == Some("/api/vault/asks/0123456789abcdef0123456789abcdef"));
        assert!(!n.actions[1].field && n.actions[1].post.as_deref() == Some("/api/vault/asks/0123456789abcdef0123456789abcdef/decline"));
        // the asking agent, so a client shows the card in its chat (FIN-1056)
        assert_eq!(n.agent.as_deref(), Some(AGENT));
        assert_eq!(serde_json::to_value(&n).unwrap()["agent"], serde_json::json!(AGENT), "on the wire as `agent`");

        let open = linked(n.clone(), "https://finite.chat/vault/ask/a1");
        assert!(open.field.is_none() && open.title == n.title && open.detail == n.detail && open.agent == n.agent, "{open:?}");
        assert_eq!(open.actions.iter().map(|a| (a.label.as_str(), a.open.as_deref(), a.post.is_some())).collect::<Vec<_>>(), [("Open", Some("https://finite.chat/vault/ask/a1"), false), ("Decline", None, true)]);
        // what lets the secret in, and the page where that is pressed, grant
        // (NoticeAction::grants: a client in another site's page takes them
        // in the platform's own tab alone); Decline grants nothing
        assert_eq!(n.actions.iter().map(|a| a.grants).collect::<Vec<_>>(), [true, false]);
        assert_eq!(open.actions.iter().map(|a| a.grants).collect::<Vec<_>>(), [true, false]);
        let parked = ask_notice(id, &ask("github", "Kept for later", &[]), AGENT, "Juniper", None, 9, (None, "none"));
        assert_eq!(parked.detail.as_deref(), Some("It goes nowhere until you say where, and Juniper never sees it."));

        // Another agent asking for an existing secret (same hosts): Allow,
        // Replace (the field's, FIN-1144) and Decline
        let existing = held(&["api.github.com"], Place::default(), &[AGENT]);
        let share = ask_notice(id, &ask("github", "Review PRs", &["api.github.com"]), "bea--k3x9", "Bea", None, 9, (Some(&existing), "rev1"));
        assert_eq!(share.title, "Bea asks to use github");
        assert_eq!(share.field.as_ref().map(|f| f.placeholder.as_str()), Some("Paste a new value"));
        assert_eq!(share.actions.iter().map(|a| a.label.as_str()).collect::<Vec<_>>(), ["Allow", "Replace", "Decline"]);
        assert_eq!(share.actions[0].done.as_deref(), Some("github allowed"));
        assert!(!share.actions[0].field);
        assert_eq!(share.actions[0].body, Some(serde_json::json!({ "allow": true, "held": "rev1" })));
        assert!(share.actions[1].field && share.actions[1].post == share.actions[0].post);
        assert_eq!(share.actions[1].body, Some(serde_json::json!({ "replace": true, "held": "rev1" })));
        assert_eq!(share.actions[1].done.as_deref(), Some("github replaced in your Vault"));
        assert!(!share.actions[2].field);
        assert_eq!(share.actions.iter().map(|a| a.grants).collect::<Vec<_>>(), [true, true, false], "Allow and Replace grant; Decline does not");
        assert_eq!(share.detail.as_deref(), Some("You already keep github for api.github.com. Allowing shares it with Bea. Bea gets a stand-in, never the secret itself. To change its value, paste a new one and press Replace."));

        // Another agent asking for an existing secret + new host: calls out new host & other agents
        let widen = ask_notice(id, &ask("github", "Upload release", &["uploads.github.com"]), "bea--k3x9", "Bea", None, 9, (Some(&existing), "rev1"));
        assert_eq!(widen.detail.as_deref(), Some("You already keep github for api.github.com. Allowing shares it with Bea and sends it to uploads.github.com too. Your other agents that use it can send there too. Bea gets a stand-in, never the secret itself. To change its value, paste a new one and press Replace."));

        // Widening hosts on a secret also lent to an app calls out apps too
        let mut lent_existing = existing.clone();
        lent_existing.apps.push(AppUse { app: APP.into(), key: "BOT_TOKEN".into() });
        let widen_lent = ask_notice(id, &ask("github", "Upload release", &["uploads.github.com"]), "bea--k3x9", "Bea", None, 9, (Some(&lent_existing), "rev1"));
        assert!(widen_lent.detail.as_deref().is_some_and(|d| d.contains("other agents and apps")), "{:?}", widen_lent.detail);

        // Same agent asking to widen hosts
        let same_widen = ask_notice(id, &ask("github", "Upload release", &["uploads.github.com"]), AGENT, "Juniper", None, 9, (Some(&existing), "rev1"));
        assert!(same_widen.detail.as_deref().is_some_and(|d| d.contains("Allowing sends it to uploads.github.com too.") && !d.contains("other agents")), "{:?}", same_widen.detail);
        assert_eq!(same_widen.actions[0].label, "Allow");

        // Same agent already has secret and host: Allow changes nothing
        let same_have = ask_notice(id, &ask("github", "Need token", &["api.github.com"]), AGENT, "Juniper", None, 9, (Some(&existing), "rev1"));
        assert!(same_have.field.is_some() && same_have.actions[0].label == "Allow" && same_have.actions[1].label == "Replace");
        assert!(same_have.detail.as_deref().is_some_and(|d| d.contains("Allowing changes nothing saved.")), "{:?}", same_have.detail);

        // Host cap exceeded: Decline alone
        let eight = held(&["a.example.com", "b.example.com", "c.example.com", "d.example.com", "e.example.com", "f.example.com", "g.example.com", "h.example.com"], Place::default(), &[AGENT]);
        let capped = ask_notice(id, &ask("github", "One more", &["i.example.com"]), "bea--k3x9", "Bea", None, 9, (Some(&eight), "rev8"));
        assert!(capped.field.is_none() && capped.actions.len() == 1 && capped.actions[0].label == "Decline");
        // a client that draws no field: Open and Decline, whatever the card's answers
        let open = linked(share.clone(), "https://finite.chat/vault/ask/a1");
        assert!(open.field.is_none());
        assert_eq!(open.actions.iter().map(|a| a.label.as_str()).collect::<Vec<_>>(), ["Open", "Decline"]);
    }

    /// Valid (FIN-1144): an agent asking its person to replace a secret
    /// they keep gets a card that leads with the masked field and Replace,
    /// beside Decline, saying what a Replace swaps and adds, and who else
    /// gets the new value. For a new name the ask is the same as any.
    /// Invalid: past the secret's limits, Decline alone. A client that
    /// draws no field is sent Open, as for any ask.
    #[test]
    fn asked_to_replace_a_kept_secret_the_card_leads_with_its_field_and_replace() {
        let id = "0123456789abcdef0123456789abcdef";
        let existing = held(&["api.cloudflare.com"], Place::default(), &[AGENT]);
        let n = ask_notice(id, &replacing("cloudflare", "The API refused the token you gave", &["api.cloudflare.com"]), AGENT, "Juniper", None, 9, (Some(&existing), "rev1"));
        assert_eq!(n.title, "Juniper asks you to replace cloudflare");
        assert_eq!(n.text.as_deref(), Some("The API refused the token you gave"));
        assert_eq!(n.field.as_ref().map(|f| f.placeholder.as_str()), Some("Paste a new value"));
        assert_eq!(n.actions.iter().map(|a| (a.label.as_str(), a.field)).collect::<Vec<_>>(), [("Replace", true), ("Decline", false)]);
        assert_eq!(n.actions[0].body, Some(serde_json::json!({ "replace": true, "held": "rev1" })));
        assert_eq!(n.actions[0].post.as_deref(), Some("/api/vault/asks/0123456789abcdef0123456789abcdef"));
        assert_eq!(n.actions[0].done.as_deref(), Some("cloudflare replaced in your Vault"));
        assert_eq!(n.detail.as_deref(), Some("You already keep cloudflare for api.cloudflare.com. Replacing it swaps its saved value. Juniper gets a stand-in, never the secret itself."));
        // another agent, a new host, a secret others use too: each said
        let mut shared = held(&["api.cloudflare.com"], Place::default(), &[AGENT, "cy--k3x9"]);
        shared.apps.push(AppUse { app: APP.into(), key: "CF_TOKEN".into() });
        let n = ask_notice(id, &replacing("cloudflare", "Refused", &["dash.cloudflare.com"]), "bea--k3x9", "Bea", None, 9, (Some(&shared), "rev2"));
        assert_eq!(
            n.detail.as_deref(),
            Some("You already keep cloudflare for api.cloudflare.com. Replacing it swaps its saved value, shares it with Bea and sends it to dash.cloudflare.com too. Your other agents and apps that use it get the new value too. Your other agents and apps that use it can send there too. Bea gets a stand-in, never the secret itself.")
        );
        // a new name: the new secret's card, as any ask's
        let fresh = ask_notice(id, &replacing("cloudflare", "Refused", &["api.cloudflare.com"]), AGENT, "Juniper", None, 9, (None, "none"));
        assert_eq!(fresh, ask_notice(id, &ask("cloudflare", "Refused", &["api.cloudflare.com"]), AGENT, "Juniper", None, 9, (None, "none")));
        // past its limits: Decline alone, in words of a Replace
        let eight = held(&["a.example.com", "b.example.com", "c.example.com", "d.example.com", "e.example.com", "f.example.com", "g.example.com", "h.example.com"], Place::default(), &[AGENT]);
        let capped = ask_notice(id, &replacing("cloudflare", "One more", &["i.example.com"]), AGENT, "Juniper", None, 9, (Some(&eight), "rev8"));
        assert!(capped.field.is_none() && capped.actions.len() == 1 && capped.actions[0].label == "Decline");
        assert!(capped.detail.as_deref().is_some_and(|d| d.contains("Replacing it here would pass its limit")), "{:?}", capped.detail);
        let open = linked(ask_notice(id, &replacing("cloudflare", "Refused", &[]), AGENT, "Juniper", None, 9, (Some(&existing), "rev1")), "https://finite.chat/vault/ask/a1");
        assert!(open.field.is_none());
        assert_eq!(open.actions.iter().map(|a| a.label.as_str()).collect::<Vec<_>>(), ["Open", "Decline"]);
    }

    /// Valid (FIN-1144): a Replace answer puts the value pasted in place of
    /// the sealed one, keeping the secret's place, hosts and lent apps,
    /// adding the asking agent and any asked host, as an Allow; and it is
    /// checked as that put is (the value rule's words). Invalid: a Replace
    /// with no value, one beside Allow, and one for a secret not kept.
    /// Replay: the same answer makes the same put.
    #[test]
    fn a_replace_swaps_the_value_and_keeps_the_rest() {
        let place = Place { header: Some("authorization".into()), format: Some("Bearer {}".into()), ..Place::default() };
        let lent = vec![AppUse { app: APP.into(), key: "CF_TOKEN".into() }];
        let mut existing = held(&["api.cloudflare.com"], place.clone(), &[AGENT]);
        existing.apps = lent.clone();
        let replace = |value: Option<&str>| AnswerAsk { held: "rev1".into(), value: value.map(str::to_string), allow: false, replace: true };
        let asked = replacing("cloudflare", "Refused", &["dash.cloudflare.com"]);
        let put = answered(&asked, "bea--k3x9", Some(&existing), &replace(Some(" cf_new token\n"))).expect("replaced");
        assert_eq!(
            put,
            PutSecret {
                value: Some(" cf_new token\n".into()),
                hosts: vec!["api.cloudflare.com".into(), "dash.cloudflare.com".into()],
                place: place.clone(),
                agents: vec![AGENT.into(), "bea--k3x9".into()],
                apps: lent,
                people: vec![], connection: None,
                held: None,
                renew: vec![],
            }
        );
        assert!(check("cloudflare", &put, None, &catalog(), false).is_ok(), "checked as its write is: trimmed, a space inside a header's value kept");
        assert_eq!(answered(&asked, "bea--k3x9", Some(&existing), &replace(Some(" cf_new token\n"))), Ok(put), "replay: the same put");
        // an Allow card's Replace (the agent didn't ask): the same answer
        assert!(answered(&ask("cloudflare", "Use it", &[]), AGENT, Some(&existing), &replace(Some("cf_new"))).is_ok_and(|p| p.value.as_deref() == Some("cf_new")));
        // checked as its write: the value rule's words, never the value
        let zwsp = answered(&asked, AGENT, Some(&existing), &replace(Some("cf_new\u{200b}"))).expect("its value is the put's to check");
        let Err(VaultError::Value(why)) = check("cloudflare", &zwsp, None, &catalog(), false) else { panic!("an invisible character") };
        assert!(why.starts_with("it has an invisible character after the 6th character") && !why.contains("cf_new"), "{why}");
        for value in [None, Some(""), Some(" \n")] {
            assert_eq!(answered(&asked, AGENT, Some(&existing), &replace(value)), Err(VaultError::Ask("paste the new value first".into())), "{value:?}");
        }
        let both = AnswerAsk { allow: true, ..replace(Some("cf_new")) };
        assert!(matches!(answered(&asked, AGENT, Some(&existing), &both), Err(VaultError::Ask(_))));
        assert!(matches!(answered(&asked, AGENT, None, &replace(Some("cf_new"))), Err(VaultError::Ask(_))), "no secret to replace: paste it to save it");
        // its limits are an Allow's
        let eight = held(&["a.example.com", "b.example.com", "c.example.com", "d.example.com", "e.example.com", "f.example.com", "g.example.com", "h.example.com"], Place::default(), &[AGENT]);
        assert!(matches!(answered(&replacing("cloudflare", "x", &["i.example.com"]), AGENT, Some(&eight), &replace(Some("v"))), Err(VaultError::Hosts(_))));
    }

    /// An org's secret (FIN-1299), checked as its admin puts it: for its
    /// people alone, each an npub, none at first; never an agent or app.
    /// A person's own names no people. Valid, invalid, and the bound.
    #[test]
    fn an_org_s_secret_is_for_its_people_and_a_person_s_for_their_agents() {
        let ada = crate::npub::identity_of(&"a".repeat(64));
        let bea = crate::npub::identity_of(&"b".repeat(64));
        let org = |people: &[&str], agents: &[&str]| PutSecret { people: strings(people), ..put("mc-key-1", &["us1.api.mailchimp.com"], Place::default(), agents) };
        let c = check_for(Whose::Org, "mailchimp", &org(&[&bea, &ada, &bea], &[]), None, &catalog(), false).expect("for two people");
        assert_eq!(c.people, [ada.clone(), bea.clone()].into_iter().collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>(), "sorted, each once");
        assert!(c.agents.is_empty() && c.apps.is_empty());
        assert!(check_for(Whose::Org, "mailchimp", &org(&[], &[]), None, &catalog(), false).is_ok(), "for no one yet");
        assert!(matches!(check_for(Whose::Org, "mailchimp", &org(&[&ada], &[AGENT]), None, &catalog(), false), Err(VaultError::Agents(_))), "an agent named");
        let lent = PutSecret { apps: vec![AppUse { app: "shop--k3x9".into(), key: "MC".into() }], ..org(&[&ada], &[]) };
        assert!(matches!(check_for(Whose::Org, "mailchimp", &lent, None, &catalog(), false), Err(VaultError::Agents(_))), "an app named");
        for bad in ["ada", "npub1nope", &"a".repeat(64)] {
            assert!(matches!(check_for(Whose::Org, "mailchimp", &org(&[bad], &[]), None, &catalog(), false), Err(VaultError::People(_))), "{bad:?} is no npub");
        }
        let many: Vec<String> = (0..=PEOPLE_MAX).map(|i| crate::npub::identity_of(&format!("{i:064x}"))).collect();
        let crowd = PutSecret { people: many.clone(), ..org(&[], &[]) };
        assert!(matches!(check_for(Whose::Org, "mailchimp", &crowd, None, &catalog(), false), Err(VaultError::People(_))), "past the bound");
        let full = PutSecret { people: many[..PEOPLE_MAX].to_vec(), ..org(&[], &[]) };
        assert!(check_for(Whose::Org, "mailchimp", &full, None, &catalog(), false).is_ok(), "at the bound");
        // a person's own: its agents as before, and no people
        assert!(matches!(check("mailchimp", &org(&[&ada], &[AGENT]), None, &catalog(), false), Err(VaultError::People(_))));
        assert!(matches!(check("mailchimp", &org(&[], &[]), None, &catalog(), false), Err(VaultError::Agents(_))));
        // the rest is the same rules: a name the catalog offers, a bad host
        assert!(matches!(check_for(Whose::Org, "openrouter", &org(&[&ada], &[]), None, &catalog(), false), Err(VaultError::Name(_))));
        let wild = PutSecret { hosts: strings(&["*.mailchimp.com"]), ..org(&[&ada], &[]) };
        assert!(matches!(check_for(Whose::Org, "mailchimp", &wild, None, &catalog(), false), Err(VaultError::Hosts(_))));
    }

    /// Whom a secret grants (`grants`): every agent of a person its people
    /// name, whatever its life; an agent it names, in its life alone; no
    /// one else, nor an agent of a person it does not name.
    #[test]
    fn a_secret_grants_the_agents_it_names_and_every_agent_of_its_people() {
        let lives = Lives { agents: [(AGENT.to_string(), Some("npub-ada-life".to_string()))].into(), apps: BTreeMap::new() };
        let people = strings(&["npub-person-a"]);
        assert_eq!(grants(&[], &Lives::default(), &people, "any--k3x9", "npub-any", "npub-person-a"), LifeUse::Its, "a person named: each of their agents");
        assert_eq!(grants(&[], &Lives::default(), &people, AGENT, "npub-ada-life", "npub-person-b"), LifeUse::Not, "another person's agent");
        assert_eq!(grants(&strings(&[AGENT]), &lives, &[], AGENT, "npub-ada-life", "npub-person-a"), LifeUse::Its);
        assert_eq!(grants(&strings(&[AGENT]), &lives, &[], AGENT, "npub-made-again", "npub-person-a"), LifeUse::Not, "made again since");
        assert_eq!(grants(&strings(&[AGENT]), &Lives::default(), &[], AGENT, "npub-first", "npub-person-a"), LifeUse::Binds, "from before lives");
        assert_eq!(grants(&strings(&[AGENT]), &lives, &[], "bo--k3x9", "npub-bo", "npub-person-a"), LifeUse::Not, "an agent it doesn't name");
    }

    /// A name both a person's Vault and their org's were asked for
    /// (`pick`): their own where it grants the agent, whatever it says;
    /// else the org's where it grants them; else their own refusal.
    #[test]
    fn a_person_s_own_secret_wins_over_their_org_s_of_the_same_name() {
        let filled = |v: &'static str| Fill::<&str, &str>::Filled(v);
        let refused = |granted, why: &'static str| Fill::<&str, &str>::Refused { granted, why };
        assert_eq!(pick(filled("mine"), Some(filled("org's"))), Ok("mine"), "both: their own");
        assert_eq!(pick(refused(true, "goes to another host"), Some(filled("org's"))), Err("goes to another host"), "their own, granted, refused: not the org's");
        assert_eq!(pick(refused(false, "none of theirs"), Some(filled("org's"))), Ok("org's"), "theirs grants it not: the org's");
        assert_eq!(pick(refused(false, "none of theirs"), Some(refused(true, "org's other host"))), Err("org's other host"));
        assert_eq!(pick(refused(false, "none of theirs"), Some(refused(false, "not given them"))), Err("none of theirs"));
        assert_eq!(pick(refused(false, "none of theirs"), None), Err("none of theirs"), "in no org");
        assert_eq!(pick(filled("mine"), None), Ok("mine"));
    }

    /// An org's secret answers a named person's agent's ask at once
    /// (`org_answers`): its name, going every host asked (none asked: where
    /// it goes); never for someone it doesn't name, a host it doesn't go
    /// to, one parked, a Replace, a name they keep themselves, nor one their
    /// computers might leave out for the hosts they catch.
    #[test]
    fn an_org_s_secret_answers_an_ask_of_a_person_it_names_toward_its_hosts() {
        use crate::computer::egress::VAULT_HOSTS_MAX;
        let github = Secret { people: strings(&["npub-person-a"]), ..held(&["api.github.com", "uploads.github.com"], Place::default(), &[]) };
        let org = vec![github.clone()];
        let answers = |a: &AskSecret, mine: &[Secret], org: &[Secret], person: &str| org_answers(a, mine, org, AGENT, "npub-ada-life", person);
        assert!(answers(&ask("github", "to open a pull request", &["api.github.com"]), &[], &org, "npub-person-a"), "named, a host it goes to");
        assert!(answers(&ask("github", "to open a pull request", &[]), &[], &org, "npub-person-a"), "none asked: where it goes");
        assert!(answers(&ask("github", "both", &["api.github.com", "uploads.github.com"]), &[], &org, "npub-person-a"));
        assert!(!answers(&ask("github", "to open a pull request", &["api.github.com"]), &[], &org, "npub-person-b"), "a person it doesn't name");
        assert!(!answers(&ask("github", "elsewhere", &["api.github.com", "evil.example.com"]), &[], &org, "npub-person-a"), "a host it doesn't go to");
        assert!(!answers(&ask("gitlab", "another name", &["api.github.com"]), &[], &org, "npub-person-a"));
        assert!(!answers(&replacing("github", "its value was refused", &["api.github.com"]), &[], &org, "npub-person-a"), "a Replace: their person pastes one");
        let parked = vec![Secret { hosts: vec![], ..github.clone() }];
        assert!(!answers(&ask("github", "anywhere", &[]), &[], &parked, "npub-person-a"), "parked: it goes nowhere");
        let own = Secret { name: "github".into(), ..held(&["api.github.com"], Place::default(), &["bo--k3x9"]) };
        assert!(!answers(&ask("github", "theirs", &["api.github.com"]), &[own], &org, "npub-person-a"), "a name they keep themselves: theirs to answer");
        // their own Vault's hosts and the org's naming them, past what a computer catches: their card
        let many = |n: usize, name: &str| Secret { name: name.into(), ..held(&(0..n).map(|i| format!("h{i}.{name}.example.com")).collect::<Vec<_>>().iter().map(String::as_str).collect::<Vec<_>>(), Place::default(), &["bo--k3x9"]) };
        let room = VAULT_HOSTS_MAX - github.hosts.len();
        assert!(answers(&ask("github", "fits", &[]), &[many(room, "mine")], &org, "npub-person-a"), "every host within what a computer catches");
        assert!(!answers(&ask("github", "past", &[]), &[many(room + 1, "mine")], &org, "npub-person-a"), "one host past it");
        let theirs_too = Secret { people: strings(&["npub-person-a"]), ..many(room + 1, "slack") };
        assert!(!answers(&ask("github", "past", &[]), &[], &[github.clone(), theirs_too], "npub-person-a"), "the org's other secrets naming them count too");
        let others = Secret { people: strings(&["npub-person-b"]), ..many(room + 1, "slack") };
        assert!(answers(&ask("github", "fits", &[]), &[], &[github.clone(), others], "npub-person-a"), "one naming someone else does not");
    }

    /// The org's secrets a computer lists beside its person's own
    /// (`beside`): one of the same name an agent may use of theirs is
    /// shadowed for that agent alone; the rest fit in the hosts a computer
    /// catches, and one that would go past is left out for every agent.
    #[test]
    fn an_org_s_secrets_go_beside_a_person_s_own_within_the_hosts_a_computer_catches() {
        use crate::computer::egress::VAULT_HOSTS_MAX;
        let row = |a: &str, n: &str, h: &[&str]| (a.to_string(), n.to_string(), strings(h));
        let mine = vec![row("ada--k3x9", "mailchimp", &["us1.api.mailchimp.com"]), row("ada--k3x9", "linear", &["api.linear.app"])];
        let org = vec![row("ada--k3x9", "mailchimp", &["us9.api.mailchimp.com"]), row("bo--k3x9", "mailchimp", &["us9.api.mailchimp.com"]), row("ada--k3x9", "slack-bot", &["slack.com"])];
        let (kept, left) = beside(&mine, org);
        assert_eq!(kept, vec![row("bo--k3x9", "mailchimp", &["us9.api.mailchimp.com"]), row("ada--k3x9", "slack-bot", &["slack.com"])], "ada's own mailchimp shadows the org's for ada alone");
        assert_eq!(left, 0);
        // the person's own take six hosts: an org secret of two more fits, one of three is left out for every agent
        let six: Vec<String> = (0..VAULT_HOSTS_MAX - 2).map(|i| format!("h{i}.example.com")).collect();
        let mine = vec![("ada--k3x9".to_string(), "own".to_string(), six)];
        let org = vec![row("ada--k3x9", "big", &["x.example.com", "y.example.com", "z.example.com"]), row("bo--k3x9", "big", &["x.example.com", "y.example.com", "z.example.com"]), row("ada--k3x9", "fits", &["x.example.com", "y.example.com"])];
        let (kept, left) = beside(&mine, org);
        assert_eq!(kept, vec![row("ada--k3x9", "fits", &["x.example.com", "y.example.com"])]);
        assert_eq!(left, 1, "one secret left out, for both agents");
    }

    fn conn_catalog() -> Catalog {
        Catalog::parse(
            r#"[
                {"name": "openrouter", "kind": "own", "hosts": ["openrouter.ai"], "placements": [{"header": "authorization", "format": "Bearer {}"}], "env": ["OPENROUTER_API_KEY"]},
                {"name": "linear", "kind": "connection", "hosts": ["api.linear.app"], "placements": [{"header": "authorization", "format": "Bearer {}"}], "env": ["LINEAR_TOKEN"]},
                {"name": "google", "kind": "connection", "hosts": ["gmail.googleapis.com"], "placements": [{"header": "authorization", "format": "Bearer {}"}], "env": ["GOOGLE_TOKEN"], "accounts_max": 5, "connection_oauth": {"authorize": "https://accounts.google.com/o/oauth2/v2/auth", "exchange": "https://oauth2.googleapis.com/token", "client_id": "cid", "access": {"read": {"scopes": ["https://www.googleapis.com/auth/gmail.readonly"]}}}}
            ]"#,
        )
        .expect("conn catalog")
    }

    fn put_conn(provider: &str, account: Option<&str>, apps: &[AppUse]) -> PutSecret {
        PutSecret {
            value: None,
            hosts: vec![],
            place: Place::default(),
            agents: vec![],
            apps: apps.to_vec(),
            people: vec![],
            connection: Some(ConnectionRef { provider: provider.into(), account: account.map(str::to_string) }),
            held: None,
            renew: vec![],
        }
    }

    /// A connected account is its person's to lend to their apps
    /// (FIN-1101); an org's Vault keeps pasted keys for its people alone
    /// (FIN-1299). So an org's put of one is refused, and a person's lend
    /// names no people.
    #[test]
    fn a_connected_account_is_a_person_s_lend_never_an_org_s_key() {
        let c = conn_catalog();
        let lend = put_conn("linear", None, &[app(APP, "LINEAR_TOKEN")]);
        assert!(check_for(Whose::Person, "linear-work", &lend, None, &c, false).is_ok(), "a person's lend");
        assert!(matches!(check_for(Whose::Org, "linear-work", &lend, None, &c, false), Err(VaultError::Connection(_))), "an org's");
        let ada = crate::npub::identity_of(&"a".repeat(64));
        let for_people = PutSecret { people: vec![ada.clone()], apps: vec![], ..put_conn("linear", None, &[]) };
        assert!(matches!(check_for(Whose::Org, "linear-work", &for_people, None, &c, false), Err(VaultError::Connection(_))), "an org's, for its people");
        let lent_to_people = PutSecret { people: vec![ada], ..lend };
        assert!(matches!(check_for(Whose::Person, "linear-work", &lent_to_people, None, &c, false), Err(VaultError::People(_))), "a person's naming people");
    }

    #[test]
    fn a_vault_connection_entry_validates_provider_account_apps_and_rejects_secret_fields() {
        let c = conn_catalog();
        let linear = check("linear-work", &put_conn("linear", None, &[app(APP, "LINEAR_TOKEN")]), None, &c, false).expect("single-account connection");
        assert_eq!(linear.connection, Some(ConnectionRef { provider: "linear".into(), account: None }));
        assert!(linear.hosts.is_empty() && linear.agents.is_empty());
        assert_eq!(linear.apps, vec![app(APP, "LINEAR_TOKEN")]);

        // multi-account requires explicit account id; single-account rejects it
        let google = check("google-work", &put_conn("google", Some("data_installation_1"), &[app(APP, "GOOGLE_TOKEN")]), None, &c, false).expect("multi-account connection");
        assert_eq!(google.connection.as_ref().and_then(|r| r.account.as_deref()), Some("data_installation_1"));
        assert!(matches!(check("google-work", &put_conn("google", None, &[app(APP, "GOOGLE_TOKEN")]), None, &c, false), Err(VaultError::Connection(_))));
        assert!(matches!(check("google-work", &put_conn("google", Some("../bad"), &[app(APP, "GOOGLE_TOKEN")]), None, &c, false), Err(VaultError::Connection(_))));
        assert!(matches!(check("linear-work", &put_conn("linear", Some("acct_1"), &[app(APP, "LINEAR_TOKEN")]), None, &c, false), Err(VaultError::Connection(_))));

        // non-connection or unknown provider refused
        assert!(matches!(check("or-work", &put_conn("openrouter", None, &[app(APP, "OR_KEY")]), None, &c, false), Err(VaultError::Connection(_))));
        assert!(matches!(check("nope", &put_conn("unknown", None, &[app(APP, "KEY")]), None, &c, false), Err(VaultError::Connection(_))));

        // refuses value, hosts, place, agents, empty apps
        let mut with_val = put_conn("linear", None, &[app(APP, "LINEAR_TOKEN")]);
        with_val.value = Some("tok".into());
        assert!(matches!(check("linear-work", &with_val, None, &c, false), Err(VaultError::Value(_))));

        let mut with_hosts = put_conn("linear", None, &[app(APP, "LINEAR_TOKEN")]);
        with_hosts.hosts = vec!["api.linear.app".into()];
        assert!(matches!(check("linear-work", &with_hosts, None, &c, false), Err(VaultError::Hosts(_))));

        let mut with_place = put_conn("linear", None, &[app(APP, "LINEAR_TOKEN")]);
        with_place.place = Place { query: Some("k".into()), ..Place::default() };
        assert!(matches!(check("linear-work", &with_place, None, &c, false), Err(VaultError::Place(_))));

        let mut with_agents = put_conn("linear", None, &[app(APP, "LINEAR_TOKEN")]);
        with_agents.agents = vec![AGENT.into()];
        assert!(matches!(check("linear-work", &with_agents, None, &c, false), Err(VaultError::Agents(_))));

        assert!(matches!(check("linear-work", &put_conn("linear", None, &[]), None, &c, false), Err(VaultError::Apps(_))));

        // refuses kind switches without deleting first
        let saved_secret = held(&["api.linear.app"], Place::default(), &[AGENT]);
        assert!(matches!(check("linear-work", &put_conn("linear", None, &[app(APP, "LINEAR_TOKEN")]), Some(&saved_secret), &c, false), Err(VaultError::Connection(_))));
        let mut saved_conn = held(&[], Place::default(), &[]);
        saved_conn.connection = Some(ConnectionRef { provider: "linear".into(), account: None });
        saved_conn.apps = vec![app(APP, "LINEAR_TOKEN")];
        assert!(matches!(check("linear-work", &keep(&["api.linear.app"], Place::default(), &[AGENT]), Some(&saved_conn), &c, false), Err(VaultError::Connection(_))));
        assert!(matches!(check("linear-work", &put("secret", &["api.linear.app"], Place::default(), &[AGENT]), Some(&saved_conn), &c, false), Err(VaultError::Connection(_))));

        // agent asks cannot Allow or Replace an existing connection entry
        let allow = AnswerAsk { held: "rev1".into(), value: None, allow: true, replace: false };
        assert!(matches!(answered(&ask("linear-work", "need it", &[]), AGENT, Some(&saved_conn), &allow), Err(VaultError::Ask(_))));
        let card = ask_notice("0123456789abcdef0123456789abcdef", &ask("linear-work", "need it", &[]), AGENT, "Ada", None, 9, (Some(&saved_conn), "rev1"));
        assert!(card.field.is_none() && card.actions.len() == 1 && card.actions[0].label == "Decline");

        // editing a connection entry preserves other app lives and renews only named app
        saved_conn.apps = vec![app("a--k3x9", "LINEAR_TOKEN"), app("b--k3x9", "LINEAR_TOKEN")];
        saved_conn.lives.apps.insert("a--k3x9".into(), Some("npub-a-old".into()));
        saved_conn.lives.apps.insert("b--k3x9".into(), Some("npub-b-old".into()));
        let mut edit = put_conn("linear", None, &[app("a--k3x9", "LINEAR_TOKEN"), app("b--k3x9", "LINEAR_TOKEN")]);
        edit.held = Some("rev1".into());
        edit.renew = vec!["a--k3x9".into()];
        let checked = check("linear-work", &edit, Some(&saved_conn), &c, false).expect("renew app");
        assert_eq!(edit_asks(Some(&saved_conn), &checked), vec!["a--k3x9"]);
        let now: BTreeMap<String, Option<String>> = [("a--k3x9".into(), Some("npub-a-new".into()))].into();
        let lives = edit_lives(Some(&saved_conn), &checked, &now);
        assert_eq!(lives.apps.get("a--k3x9"), Some(&Some("npub-a-new".into())));
        assert_eq!(lives.apps.get("b--k3x9"), Some(&Some("npub-b-old".into())));

        // a release from before connections reads such an entry as one
        // parked, for no agent: it fills nothing
        #[derive(serde::Deserialize)]
        struct LegacyBound {
            hosts: Vec<String>,
            agents: Vec<String>,
            apps: Vec<AppUse>,
        }
        let json = serde_json::to_string(&saved_conn).expect("serialize");
        let legacy: LegacyBound = serde_json::from_str(&json).expect("an older reader skips connection");
        assert!(legacy.hosts.is_empty() && legacy.agents.is_empty() && legacy.apps.len() == 2);
    }
}
