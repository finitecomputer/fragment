//! `fragment.json`, read at a pin. The cell takes from it what code and
//! serving need: the operations and the page metadata. Access control is
//! not in git (docs/MODEL.md: membership is live cell state), so
//! `visibility`, `editors`, and `viewers` are reported as ignored.
//!
//! Its shape is `fragment_proto::manifest`'s types, which the wire
//! publishes: `parse` reads them, then holds what a type can't say (bounds,
//! names, what refers to what) and fills in each default.

use std::collections::BTreeMap;

use fragment_proto::manifest::{DeclaredChannel, DeclaredFiles, DeclaredInbox, DeclaredListed, DeclaredMeta, DeclaredOperation, DeclaredTrigger, FragmentJson};
use fragment_proto::{
    limits, valid_channel_name, valid_listed_field, valid_listed_kind, valid_op_name, valid_template_name, ChannelDecl, FragmentKind, ListedDecl, OpDecl,
    OpKind, Role, TriggerDecl, TriggerOn, BUILTIN_CHANNELS, RESERVED_OP_NAMES,
};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Meta {
    /// The title a template's fragment starts with, and a page's Open
    /// Graph title until its face names one (docs/api.md, "An agent's
    /// name and picture"): never its face itself.
    pub title: Option<String>,
    pub description: Option<String>,
    pub image: Option<String>,
}

/// `files` (FIN-372): the platform's files view (`__files`) as the
/// fragment's own page, and what it opens first and says of it. A
/// template's layer over the one view, declared, so the view knows no
/// template.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct FilesDecl {
    /// Its page (`/`) is the files view.
    #[serde(default)]
    pub page: bool,
    /// The file it opens first, over the view's own choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
    /// A query of its own the view asks for a status line: its answer's
    /// `line` (text) and `busy` (whether work is under way).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// It opens on its graph of links (pages and the links between them)
    /// when no file is named, over `home` and the view's own choice.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub graph: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Manifest {
    pub operations: BTreeMap<String, OpDecl>,
    /// App channels (the built-ins, `events` and `ops`, are not listed).
    pub channels: BTreeMap<String, ChannelDecl>,
    pub meta: Option<Meta>,
    pub triggers: Vec<TriggerDecl>,
    /// What it is (`kind`; `None`: an app, or its template's kind).
    pub kind: Option<FragmentKind>,
    /// The blessed template whose code it runs (`template`, decision 40):
    /// the platform's release serves it, and the fragment's own manifest
    /// names only its face (`on_template`).
    pub template: Option<String>,
    /// How its inbox knows a delivery (`inbox`): by one of its secrets, not
    /// by its inbox token; and what it says back.
    pub inbox: Option<InboxDecl>,
    /// Its page as the platform's files view, and that view's layer (`files`).
    pub files: Option<FilesDecl>,
    /// The site's paths kept for good (`immutable`: file trigger patterns,
    /// under `site/`): a bundler's output folder (`assets/**`), whose names
    /// change with their bytes. Nothing else of a site is (site.rs
    /// `declared_immutable`).
    pub immutable: Vec<String>,
    /// Top-level keys that no longer do anything here.
    pub ignored: Vec<&'static str>,
}

/// `inbox`: how its inbox knows a delivery, by one of its secrets, and
/// the inbox token, which its editors read, admits nothing; and, with
/// `answer`, what it says back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxDecl {
    pub check: InboxCheck,
    /// A query of its own (`answer`), asked with each delivery once it is
    /// stored, as its triggers are (`{channel, record}`): its result is
    /// the delivery's answer (crate::inbox::answer).
    pub answer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InboxCheck {
    /// `{header, secret}`: `header` holds the fragment's secret `secret`
    /// (Telegram's `x-telegram-bot-api-secret-token`).
    /// `header` is lower case: `^[a-z0-9][a-z0-9-]{0,63}$`, none of `RESERVED_INBOX_HEADERS`.
    Header { header: String, secret: String },
    /// `{hmac: {…}}`: a signature over its body (crate::inbox).
    Hmac(crate::inbox::HmacDecl),
}

impl InboxCheck {
    /// The name of the secret it checks by.
    pub fn secret(&self) -> &str {
        match self {
            InboxCheck::Header { secret, .. } => secret,
            InboxCheck::Hmac(h) => &h.secret,
        }
    }
}

/// Headers an inbox is never told to read a secret from: the platform's
/// own and a browser's.
const RESERVED_INBOX_HEADERS: [&str; 4] = ["cookie", "host", "authorization", "content-type"];

/// Whether `header` is one an inbox may read its secret from: lower case,
/// never the platform's own (`x-fragment-…`, every header its objects
/// trust) or a browser's. The router passes these on to an inbox, and no
/// other.
pub fn inbox_header_ok(header: &str) -> bool {
    (1..=64).contains(&header.len())
        && header.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !header.starts_with('-')
        && !header.starts_with("x-fragment-")
        && !RESERVED_INBOX_HEADERS.contains(&header)
}

/// `inbox`'s own rules; `parse` checks that `answer` is a query of its own.
fn inbox(d: DeclaredInbox) -> Result<InboxDecl, String> {
    let check = match d.hmac {
        Some(_) if d.header.is_some() || d.secret.is_some() => return Err("inbox is {header, secret} or {hmac}, not both".into()),
        Some(h) => InboxCheck::Hmac(crate::inbox::HmacDecl::declared(h)?),
        None => {
            let header = d.header.unwrap_or_default();
            if !inbox_header_ok(&header) {
                return Err(format!("inbox.header is a lower-case header name, not the platform's or a browser's ({header:?})"));
            }
            let secret = d.secret.unwrap_or_default();
            if !fragment_proto::valid_secret_name(&secret) {
                return Err(format!("inbox.secret names one of its secrets (^[A-Z][A-Z0-9_]*$), not {secret:?}"));
            }
            InboxCheck::Header { header, secret }
        }
    };
    Ok(InboxDecl { check, answer: d.answer })
}

impl InboxDecl {
    /// As the cell stores it (its `inbox_secret` meta): `<header> <SECRET>`
    /// for a header and no answer, as every release has; else its JSON,
    /// which the release before can't read, so Fragment step 9 makes this
    /// release forward only (docs/MODEL.md).
    pub fn stored(&self) -> String {
        let mut v = match (&self.check, &self.answer) {
            (InboxCheck::Header { header, secret }, None) => return format!("{header} {secret}"),
            (InboxCheck::Header { header, secret }, Some(_)) => serde_json::json!({ "header": header, "secret": secret }),
            (InboxCheck::Hmac(h), _) => serde_json::json!({ "hmac": h.to_json() }),
        };
        if let Some(op) = &self.answer {
            v["answer"] = op.as_str().into();
        }
        v.to_string()
    }

    /// What `stored` wrote, read back.
    pub fn from_stored(text: &str) -> Result<InboxDecl, String> {
        if text.starts_with('{') {
            // read as `parse` reads one, through its one decoder of these types
            let v: Value = serde_json::from_str(text).map_err(|e| format!("its stored inbox is not an inbox: {e}"))?;
            let d: DeclaredInbox = serde_path_to_error::deserialize(&v).map_err(|e| format!("its stored inbox is not an inbox: {e}"))?;
            return inbox(d);
        }
        let (header, secret) = text.split_once(' ').ok_or_else(|| format!("its stored inbox {text:?} is not `<header> <SECRET>`"))?;
        Ok(InboxDecl { check: InboxCheck::Header { header: header.into(), secret: secret.into() }, answer: None })
    }
}

impl Manifest {
    /// What it is: its own `kind`, else an app.
    pub fn kind(&self) -> FragmentKind {
        self.kind.unwrap_or_default()
    }

    /// Its title, if its `meta` names one: a default, taken by a face
    /// that has none.
    pub fn title(&self) -> Option<&str> {
        self.meta.as_ref().and_then(|m| m.title.as_deref())
    }
}

/// A fragment on a blessed template (`own`, its own `fragment.json`, which
/// names `template`) as it runs: the template's manifest (`blessed`, from
/// the platform's release), with the fragment's own face, its `meta`, over
/// the template's. Its own manifest declares nothing else: code it changes
/// is its own, so it forks (decision 40) rather than overriding.
pub fn on_template(own: &Manifest, blessed: &Manifest) -> Result<Manifest, String> {
    let name = own.template.as_deref().ok_or("on_template is for a fragment that names a template")?;
    let declared: Vec<&str> = [
        ("operations", !own.operations.is_empty()),
        ("channels", !own.channels.is_empty()),
        ("triggers", !own.triggers.is_empty()),
        ("inbox", own.inbox.is_some()),
        ("files", own.files.is_some()),
        ("immutable", !own.immutable.is_empty()),
    ]
    .into_iter()
    .filter_map(|(k, set)| set.then_some(k))
    .collect();
    if !declared.is_empty() {
        return Err(format!("a fragment on the {name} template declares only its meta, not {}: fork it to change its code", declared.join(", ")));
    }
    if blessed.template.is_some() {
        return Err(format!("the {name} template names a template itself"));
    }
    if let Some(k) = own.kind {
        if k != blessed.kind() {
            return Err(format!("the {name} template's fragments are of kind {}, not {}", blessed.kind().as_str(), k.as_str()));
        }
    }
    let mut m = blessed.clone();
    m.template = own.template.clone();
    m.kind = Some(blessed.kind());
    m.ignored = own.ignored.clone();
    if let Some(mine) = &own.meta {
        let theirs = blessed.meta.clone().unwrap_or_default();
        m.meta = Some(Meta {
            title: mine.title.clone().or(theirs.title),
            description: mine.description.clone().or(theirs.description),
            image: mine.image.clone().or(theirs.image),
        });
    }
    Ok(m)
}

const ACCESS_KEYS: [&str; 3] = ["visibility", "editors", "viewers"];

/// `meta`'s text at `key`: at most `max` characters.
fn text(key: &str, v: Option<String>, max: usize) -> Result<Option<String>, String> {
    match v {
        Some(s) if s.chars().count() > max => Err(format!("meta.{key} is longer than {max} characters")),
        v => Ok(v),
    }
}

/// An operation's `description`: plain text of 1 to
/// `limits::OP_DESCRIPTION_MAX_CHARS` characters (an agent reads it to
/// choose the operation), with no control characters but line breaks and
/// tabs. One that says nothing (only whitespace) is refused, not dropped:
/// the author meant to say something.
fn description(name: &str, v: Option<String>) -> Result<Option<String>, String> {
    let max = limits::OP_DESCRIPTION_MAX_CHARS;
    let Some(text) = v else { return Ok(None) };
    let chars = text.chars().count();
    if text.trim().is_empty() {
        return Err(format!("operations.{name}.description is empty: say what the operation does, or leave it out"));
    }
    if chars > max {
        return Err(format!("operations.{name}.description is {chars} characters, over {max}"));
    }
    if let Some(c) = text.chars().find(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) {
        return Err(format!("operations.{name}.description is plain text: it holds the control character {c:?}"));
    }
    assert!((1..=max).contains(&chars), "a kept description is within its bounds");
    Ok(Some(text))
}

fn operation(name: &str, d: DeclaredOperation) -> Result<OpDecl, String> {
    let kind = d.kind;
    let role = d.role.unwrap_or(match kind {
        OpKind::Query => Role::Viewer,
        OpKind::Mutation | OpKind::Job => Role::Editor,
    });
    let input = declared_schema(name, "input", d.input)?;
    // what it answers (MCP's `outputSchema`): a job's call answers its run,
    // the platform's, so only a query or a mutation answers what its code returns
    let output = declared_schema(name, "output", d.output)?;
    if output.is_some() && kind == OpKind::Job {
        return Err(format!("operations.{name}.output is a query's or a mutation's: a job's call answers its run, not what its code returns"));
    }
    let ephemeral = match d.ephemeral {
        None | Some(false) => false,
        Some(true) if kind == OpKind::Mutation => true,
        Some(true) => return Err(format!("operations.{name}.ephemeral is for a mutation: it keeps no ledger row")),
    };
    let description = description(name, d.description)?;
    Ok(OpDecl { kind, role, input, output, ephemeral, description })
}

/// A schema an operation declares (`input`, `output`): a JSON Schema
/// object inside the subset one validator enforces (crate::schema).
fn declared_schema(name: &str, key: &str, v: Option<Value>) -> Result<Option<Value>, String> {
    match v {
        None => Ok(None),
        Some(schema @ Value::Object(_)) => {
            crate::schema::check(&schema).map_err(|e| format!("operations.{name}.{key}{e}"))?;
            Ok(Some(schema))
        }
        Some(_) => Err(format!("operations.{name}.{key} must be a JSON Schema object")),
    }
}

/// One entry of `channels`: who reads it (default `viewer`), who may post
/// to it (no one by default), whether a poster must be signed in, which
/// kind of member posts (`"from": "person" | "agent"`, as a channel
/// trigger's `from`), and which of its records its members' lists show
/// (`listed`). Whoever may post may read what they posted: a `post`
/// weaker than `read` is refused.
fn channel(name: &str, d: DeclaredChannel) -> Result<ChannelDecl, String> {
    let read = d.read.unwrap_or(Role::Viewer);
    let post = d.post;
    if let Some(post) = post.filter(|p| *p < read) {
        return Err(format!(
            "channels.{name}.post ({}) is looser than its read ({}): whoever may post to a channel may read it",
            post.as_str(),
            read.as_str()
        ));
    }
    let signed_in = match d.signed_in {
        None | Some(false) => false,
        Some(true) if post.is_some() => true,
        Some(true) => return Err(format!("channels.{name}.signedIn is about who may post: give it a post role")),
    };
    if d.from.is_some() && post.is_none() {
        return Err(format!("channels.{name}.from is about who may post: give it a post role"));
    }
    let listed = d.listed.map(|l| listed(name, l)).transpose()?;
    let newest = match d.newest {
        None => vec![],
        Some(v) => {
            let kinds = names(&format!("channels.{name}.newest"), v, limits::NEWEST_KINDS_MAX, valid_listed_kind, KIND_SHAPE)?;
            if kinds.is_empty() {
                return Err(format!("channels.{name}.newest names the kinds of record it keeps each poster's newest of: at least one"));
            }
            kinds
        }
    };
    Ok(ChannelDecl { read, post, signed_in, from: d.from, listed, newest })
}

const KIND_SHAPE: &str = "kind (^[A-Za-z0-9._-]{1,64}$)";

/// A list of names at `at`: at most `max`, each `valid`, none twice.
fn names(at: &str, list: Vec<String>, max: usize, valid: fn(&str) -> bool, shape: &str) -> Result<Vec<String>, String> {
    if list.len() > max {
        return Err(format!("{at} names {}: at most {max}", list.len()));
    }
    let mut out: Vec<String> = Vec::with_capacity(list.len());
    for text in list {
        if !valid(&text) {
            return Err(format!("{at} has {text:?}, which is no {shape}"));
        }
        if out.contains(&text) {
            return Err(format!("{at} names {text:?} twice"));
        }
        out.push(text);
    }
    assert!(out.len() <= max, "names are within their bound");
    Ok(out)
}

/// A channel's `listed`: `{"kinds": [...], "fields": [...]}`, its kinds 1
/// to `LISTED_KINDS_MAX` and its fields at most `LISTED_FIELDS_MAX`, each
/// named once. The platform never reads what a kind means; these bounds
/// keep what every member's row carries small.
fn listed(name: &str, d: DeclaredListed) -> Result<ListedDecl, String> {
    let at = format!("channels.{name}.listed");
    let kinds = names(&format!("{at}.kinds"), d.kinds, limits::LISTED_KINDS_MAX, valid_listed_kind, KIND_SHAPE)?;
    if kinds.is_empty() {
        return Err(format!("{at}.kinds names the kinds of record its members' lists show: at least one"));
    }
    let fields = names(&format!("{at}.fields"), d.fields.unwrap_or_default(), limits::LISTED_FIELDS_MAX, valid_listed_field, "field (^[A-Za-z][A-Za-z0-9_]{0,31}$, not kind)")?;
    Ok(ListedDecl { kinds, fields })
}

/// One entry of `triggers`: `{"cron" | "channel" | "files": …, "run": op}`
/// or `{"installed" | "woke": true, "run": op}`, a channel's with an optional
/// `"from": "person" | "agent"` (only records a member of that kind posted
/// start runs) and `"kinds": [...]` (only records of those kinds: a body's
/// `kind`, named as a channel's `listed` names them).
fn trigger(i: usize, d: DeclaredTrigger, m: &Manifest) -> Result<TriggerDecl, String> {
    let at = format!("triggers[{i}]");
    let flag = |k: &str, v: Option<bool>| match v {
        None => Ok(false),
        Some(true) => Ok(true),
        Some(false) => Err(format!("{at}.{k} must be true")),
    };
    let (installed, woke) = (flag("installed", d.installed)?, flag("woke", d.woke)?);
    let on = match (d.cron, d.channel, d.files, installed, woke) {
        (None, None, None, true, false) => TriggerOn::Installed(true),
        (None, None, None, false, true) => TriggerOn::Woke(true),
        (Some(c), None, None, false, false) => {
            crate::cron::Cron::parse(&c).map_err(|e| format!("{at}.cron: {e}"))?;
            TriggerOn::Cron(c)
        }
        (None, Some(c), None, false, false) => {
            if c != "inbox" && !m.channels.contains_key(&c) {
                return Err(format!("{at}.channel must be inbox or a channel this fragment.json declares, not {c:?}"));
            }
            TriggerOn::Channel(c)
        }
        (None, None, Some(f), false, false) => {
            if !crate::glob::valid(&f) {
                return Err(format!("{at}.files must be a relative path pattern (* ** ?), not {f:?}"));
            }
            TriggerOn::Files(f)
        }
        _ => return Err(format!("{at} needs exactly one of cron, channel, files, installed, woke")),
    };
    let run = d.run;
    let decl = m.operations.get(&run).ok_or_else(|| format!("{at}.run names no declared operation: {run:?}"))?;
    if decl.kind == OpKind::Query {
        return Err(format!("{at}.run: {run} is a query; a trigger runs a mutation or a job"));
    }
    // A triggered run acts as the fragment itself, with an editor's reach.
    if decl.role > Role::Editor {
        return Err(format!("{at}.run: {run} needs the owner role; a trigger acts as an editor"));
    }
    if d.from.is_some() && !matches!(on, TriggerOn::Channel(_)) {
        return Err(format!("{at}.from is a channel trigger's: who posted the record"));
    }
    let kinds = match d.kinds {
        None => vec![],
        Some(_) if !matches!(on, TriggerOn::Channel(_)) => return Err(format!("{at}.kinds is a channel trigger's: the kinds of record it starts runs for")),
        Some(v) => {
            let kinds = names(&format!("{at}.kinds"), v, limits::TRIGGER_KINDS_MAX, valid_listed_kind, KIND_SHAPE)?;
            if kinds.is_empty() {
                return Err(format!("{at}.kinds names the kinds of record it starts runs for: at least one"));
            }
            kinds
        }
    };
    Ok(TriggerDecl { on, run, from: d.from, kinds })
}

/// `files: {page?, home?, status?, graph?}` (`FilesDecl`): `page` and
/// `graph` true or false; `home` a content path (not the fragment's
/// machinery, nor its site); `status` a query it declares, since the view
/// asks it on every visit.
fn files(d: DeclaredFiles, m: &Manifest) -> Result<FilesDecl, String> {
    let home = match d.home {
        None => None,
        Some(p) if fragment_proto::valid_repo_path(&p) && !crate::site::is_machinery(&p) && !p.starts_with("site/") => Some(p),
        Some(_) => return Err("files.home must be a content path: not fragment.json, app.mjs, applib/ or site/".into()),
    };
    let status = match d.status {
        None => None,
        Some(op) => match m.operations.get(&op) {
            Some(d) if d.kind == OpKind::Query => Some(op),
            Some(_) => return Err(format!("files.status: {op} is not a query; the view asks it on every visit, so it must change nothing")),
            None => return Err(format!("files.status names no declared operation: {op:?}")),
        },
    };
    Ok(FilesDecl { page: d.page.unwrap_or(false), home, status, graph: d.graph.unwrap_or(false) })
}

/// What `fragment.json` wrote is, value by value, the JSON its type reads:
/// serde's derive also reads a struct from a sequence (by its fields'
/// order), and a role or a kind (a unit variant, `"query"`) from a one-key
/// object (`{"query": null}`), neither of which the published schema
/// admits. Read off the type's own writing of what it read (`typed`), so
/// it names no field.
fn as_written(written: &Value, typed: &Value, at: &str) -> Result<(), String> {
    let inner = |key: &str| if at.is_empty() { key.to_string() } else { format!("{at}.{key}") };
    match (typed, written) {
        (Value::Object(t), Value::Object(w)) => t.iter().try_for_each(|(k, tv)| w.get(k).map_or(Ok(()), |wv| as_written(wv, tv, &inner(k)))),
        (Value::Array(t), Value::Array(w)) => t.iter().zip(w).enumerate().try_for_each(|(i, (tv, wv))| as_written(wv, tv, &format!("{at}[{i}]"))),
        (Value::String(_), Value::String(_)) | (Value::Bool(_), Value::Bool(_)) | (Value::Number(_), Value::Number(_)) | (Value::Null, _) => Ok(()),
        (Value::Object(_), _) => Err(format!("{at} must be an object")),
        (Value::Array(_), _) => Err(format!("{at} must be an array")),
        (Value::String(_), _) => Err(format!("{at} must be a string")),
        (Value::Bool(_), _) => Err(format!("{at} must be true or false")),
        (Value::Number(_), _) => Err(format!("{at} must be a number")),
    }
}

/// `fragment.json`'s bytes, read as `FragmentJson` (the wire's), then held
/// to what its type can't say and each default filled in. A key given
/// twice is its last (read as a JSON value first, as JSON readers take
/// it); a key left out or `null` is absent.
pub fn parse(bytes: &[u8]) -> Result<Manifest, String> {
    if bytes.len() > limits::MANIFEST_MAX_BYTES {
        return Err(format!("fragment.json is over {} bytes", limits::MANIFEST_MAX_BYTES));
    }
    let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("fragment.json is not JSON: {e}"))?;
    let obj = v.as_object().ok_or("fragment.json must be an object")?;
    let ignored = ACCESS_KEYS.into_iter().filter(|k| obj.contains_key(*k)).collect();
    let written: FragmentJson = serde_path_to_error::deserialize(&v).map_err(|e| format!("{}: {}", e.path(), e.inner()))?;
    // serde's derive also reads a struct from an array and a variant from an object; the schema says neither.
    // Written as bytes, as the cell answers these types: their Serialize is in the cell once (about 11 KB)
    let back: Value = serde_json::from_slice(&serde_json::to_vec(&written).expect("a read fragment.json writes")).expect("and reads back");
    as_written(&v, &back, "")?;
    resolve(written, ignored)
}

fn resolve(w: FragmentJson, ignored: Vec<&'static str>) -> Result<Manifest, String> {
    let mut m = Manifest { ignored, ..Manifest::default() };
    let ops = w.operations.unwrap_or_default();
    if ops.len() > limits::OPERATIONS_MAX {
        return Err(format!("at most {} operations", limits::OPERATIONS_MAX));
    }
    for (name, decl) in ops {
        if !valid_op_name(&name) {
            return Err(format!("operation name {name:?} must match ^[a-z][a-z0-9_]{{0,63}}$"));
        }
        if RESERVED_OP_NAMES.contains(&name.as_str()) {
            return Err(format!("operation name {name:?} is reserved (the App class's own handlers)"));
        }
        let decl = operation(&name, decl)?;
        m.operations.insert(name, decl);
    }
    let chs = w.channels.unwrap_or_default();
    if chs.len() > limits::CHANNELS_MAX {
        return Err(format!("at most {} channels", limits::CHANNELS_MAX));
    }
    for (name, decl) in chs {
        if !valid_channel_name(&name) || BUILTIN_CHANNELS.contains(&name.as_str()) {
            return Err(format!("channel name {name:?} must match ^[a-z][a-z0-9_-]{{0,63}}$ and not be events or ops"));
        }
        let decl = channel(&name, decl)?;
        m.channels.insert(name, decl);
    }
    if let Some(DeclaredMeta { title, description, image }) = w.meta {
        m.meta = Some(Meta {
            // a default, never a refusal: one past its limit, or no
            // text, names nothing (a face is set by its route)
            title: match title {
                Some(Value::String(t)) if t.chars().count() <= limits::TITLE_MAX_CHARS => Some(t),
                _ => None,
            },
            description: text("description", description, 400)?,
            image: text("image", image, 500)?,
        })
    }
    let triggers = w.triggers.unwrap_or_default();
    if triggers.len() > limits::TRIGGERS_MAX {
        return Err(format!("at most {} triggers", limits::TRIGGERS_MAX));
    }
    for (i, t) in triggers.into_iter().enumerate() {
        let t = trigger(i, t, &m)?;
        m.triggers.push(t);
    }
    if let Some(k) = w.kind {
        m.kind = Some(FragmentKind::parse(&k).ok_or_else(|| format!("kind is app, chat, agent, brain or skills, not {k:?}"))?);
    }
    match w.template {
        None => {}
        Some(t) if valid_template_name(&t) => m.template = Some(t),
        Some(_) => return Err("template names a blessed template (^[a-z][a-z0-9-]{0,31}$)".into()),
    }
    if let Some(d) = w.inbox {
        let i = inbox(d)?;
        // asked as its triggered runs are: as the fragment, an editor
        if let Some(op) = &i.answer {
            match m.operations.get(op) {
                Some(d) if d.kind == OpKind::Query && d.role <= Role::Editor => {}
                Some(_) => return Err(format!("inbox.answer: {op} is not a query an editor may ask; the inbox asks it as the fragment, an editor")),
                None => return Err(format!("inbox.answer names no declared operation: {op:?}")),
            }
        }
        m.inbox = Some(i);
    }
    if let Some(d) = w.files {
        m.files = Some(files(d, &m)?);
    }
    let immutable = w.immutable.unwrap_or_default();
    if immutable.len() > limits::IMMUTABLE_MAX {
        return Err(format!("immutable names at most {} paths", limits::IMMUTABLE_MAX));
    }
    for p in immutable {
        m.immutable.push(immutable_path(&p)?.to_string());
    }
    Ok(m)
}

/// `m` as `fragment.json` writes it, every default filled in (a role, a
/// channel's read, a flag's `false`, its kind): what
/// `GET /api/f/{name}/manifest/live` answers. A manifest `parse` read
/// reads back as itself, if the defaults said keep it within
/// `limits::MANIFEST_MAX_BYTES`; one assembled from what live runs need
/// not (without `app.mjs`, `files.status` and `inbox.answer` name queries
/// it doesn't run). A list whose empty form `parse` refuses (`newest`, a
/// trigger's `kinds`) is left out when empty.
pub fn written(m: &Manifest) -> FragmentJson {
    let operation = |d: &OpDecl| DeclaredOperation {
        kind: d.kind,
        role: Some(d.role),
        input: d.input.clone(),
        output: d.output.clone(),
        ephemeral: Some(d.ephemeral),
        description: d.description.clone(),
    };
    let channel = |d: &ChannelDecl| DeclaredChannel {
        read: Some(d.read),
        post: d.post,
        signed_in: Some(d.signed_in),
        from: d.from,
        listed: d.listed.as_ref().map(|l| DeclaredListed { kinds: l.kinds.clone(), fields: Some(l.fields.clone()) }),
        newest: (!d.newest.is_empty()).then(|| d.newest.clone()),
    };
    let trigger = |t: &TriggerDecl| {
        let mut d = DeclaredTrigger { cron: None, channel: None, files: None, installed: None, woke: None, run: t.run.clone(), from: t.from, kinds: (!t.kinds.is_empty()).then(|| t.kinds.clone()) };
        match &t.on {
            TriggerOn::Cron(c) => d.cron = Some(c.clone()),
            TriggerOn::Channel(c) => d.channel = Some(c.clone()),
            TriggerOn::Files(f) => d.files = Some(f.clone()),
            TriggerOn::Installed(_) => d.installed = Some(true),
            TriggerOn::Woke(_) => d.woke = Some(true),
        }
        d
    };
    let inbox = |i: &InboxDecl| match &i.check {
        InboxCheck::Header { header, secret } => DeclaredInbox { header: Some(header.clone()), secret: Some(secret.clone()), hmac: None, answer: i.answer.clone() },
        InboxCheck::Hmac(h) => DeclaredInbox { header: None, secret: None, hmac: Some(h.written()), answer: i.answer.clone() },
    };
    FragmentJson {
        operations: Some(m.operations.iter().map(|(n, d)| (n.clone(), operation(d))).collect()),
        channels: Some(m.channels.iter().map(|(n, d)| (n.clone(), channel(d))).collect()),
        meta: m.meta.as_ref().map(|x| DeclaredMeta { title: x.title.clone().map(Value::String), description: x.description.clone(), image: x.image.clone() }),
        triggers: Some(m.triggers.iter().map(trigger).collect()),
        kind: Some(m.kind().as_str().to_string()),
        template: m.template.clone(),
        inbox: m.inbox.as_ref().map(inbox),
        files: m.files.as_ref().map(|f| DeclaredFiles { page: Some(f.page), home: f.home.clone(), status: f.status.clone(), graph: Some(f.graph) }),
        immutable: Some(m.immutable.clone()),
    }
}

/// One of `immutable`'s paths: a pattern as a file trigger's is (`*`,
/// `**`, `?`, a trailing `/`), under `site/`, its first folder or file
/// named outright (`assets/**`, `fonts/inter.woff2`). A pattern that could
/// take the whole site (`**`, `*.js`) is refused: a file kept for good by
/// mistake keeps its old bytes in browsers for a year.
fn immutable_path(p: &str) -> Result<&str, String> {
    let first = p.split('/').next().unwrap_or("");
    let named = !first.is_empty() && !first.contains(['*', '?']) && first != "." && first != "..";
    if !crate::glob::valid(p) || !named || p.split('/').any(|s| s == "..") || p.starts_with("site/") {
        return Err(format!("immutable paths are under site/, each naming its first folder or file (\"assets/**\"), not {p:?}"));
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fragment_proto::IdentityKind;

    #[test]
    fn kinds_and_templates() {
        assert_eq!(parse(b"{}").unwrap().kind(), FragmentKind::App);
        assert_eq!(parse(br#"{"kind":"brain"}"#).unwrap().kind(), FragmentKind::Brain);
        assert_eq!(parse(br#"{"kind":"skills"}"#).unwrap().kind(), FragmentKind::Skills);
        assert_eq!(parse(br#"{"kind":"sessions"}"#).unwrap().kind(), FragmentKind::Sessions);
        assert!(parse(br#"{"kind":"bot"}"#).is_err());
        // a kind this build does not know is refused, with what it may be:
        // a list reads one as `Other` (proto), a manifest never, nor
        // `other`, the fallback's own name
        for k in ["site", "other", "App"] {
            let refused = parse(format!(r#"{{"kind":"{k}"}}"#).as_bytes()).unwrap_err();
            assert_eq!(refused, format!("kind is app, chat, agent, brain or skills, not {k:?}"));
        }
        assert!(parse(br#"{"template":"Chat"}"#).is_err());
        let blessed = parse(br#"{"kind":"chat","meta":{"title":"Chat","description":"d"},"channels":{"chat":{"read":"public","post":"viewer"}}}"#).unwrap();
        let own = parse(br#"{"template":"chat","meta":{"title":"Garden"}}"#).unwrap();
        let m = on_template(&own, &blessed).unwrap();
        assert_eq!((m.kind(), m.title(), m.template.as_deref()), (FragmentKind::Chat, Some("Garden"), Some("chat")));
        assert_eq!(m.meta.as_ref().and_then(|x| x.description.as_deref()), Some("d"), "the template's face fills what the fragment's leaves out");
        assert!(m.channels.contains_key("chat"), "the template's channels run");
        // its own code is a fork's, not an override
        let declares = parse(br#"{"template":"chat","channels":{"x":{"read":"viewer","post":"editor"}}}"#).unwrap();
        assert!(on_template(&declares, &blessed).unwrap_err().contains("fork it"));
        let wrong = parse(br#"{"template":"chat","kind":"agent"}"#).unwrap();
        assert!(on_template(&wrong, &blessed).is_err());
        assert!(on_template(&parse(b"{}").unwrap(), &blessed).is_err(), "only a fragment that names a template");
    }

    /// Goal: a face is its cell's, never its manifest's (the audit's
    /// move 4): a `meta.title` is a default a face with none takes, and a
    /// face never refuses an install. Valid: a title up to its limit.
    /// Invalid: one past it, or no text, names nothing and refuses
    /// nothing; a `meta.role` (a release before's) is no one's.
    #[test]
    fn a_manifests_title_is_a_default_and_refuses_nothing() {
        let most = "t".repeat(limits::TITLE_MAX_CHARS);
        assert_eq!(parse(format!(r#"{{"meta":{{"title":"{most}"}}}}"#).as_bytes()).unwrap().title(), Some(most.as_str()));
        assert_eq!(parse(format!(r#"{{"meta":{{"title":"{most}t","description":"d"}}}}"#).as_bytes()).unwrap().title(), None, "too long: no default");
        assert_eq!(parse(br#"{"meta":{"title":7}}"#).unwrap().title(), None, "no text: no default");
        let old = parse(format!(r#"{{"template":"agent","meta":{{"title":"Rowan","role":"{}"}}}}"#, "r".repeat(limits::ROLE_MAX_CHARS + 1)).as_bytes()).unwrap();
        assert_eq!(old.title(), Some("Rowan"), "a role, even past what a face takes, refuses nothing");
        assert_eq!(crate::face::role(Some("  ")), None, "a role of spaces is none: no blank tag");
        assert_eq!(crate::face::role(Some(" dev ")), Some("dev"));
    }

    /// Goal: an inbox names a header and one of its secrets, both of their
    /// shapes, and nothing else; a fragment on a template declares none.
    /// Telegram's is stored as every release before stored it.
    #[test]
    fn an_inbox_reads_a_secret_from_a_header() {
        let m = parse(br#"{"inbox":{"header":"x-telegram-bot-api-secret-token","secret":"TELEGRAM_WEBHOOK_SECRET"}}"#).unwrap();
        let telegram = InboxDecl { check: InboxCheck::Header { header: "x-telegram-bot-api-secret-token".into(), secret: "TELEGRAM_WEBHOOK_SECRET".into() }, answer: None };
        assert_eq!(m.inbox, Some(telegram.clone()));
        assert_eq!(telegram.stored(), "x-telegram-bot-api-secret-token TELEGRAM_WEBHOOK_SECRET", "its stored row, unchanged");
        assert_eq!(InboxDecl::from_stored(&telegram.stored()), Ok(telegram));
        assert_eq!(parse(b"{}").unwrap().inbox, None);
        for bad in [
            r#"{"inbox":"x"}"#,
            r#"{"inbox":{"header":"X-Secret","secret":"S"}}"#,
            r#"{"inbox":{"header":"x-fragment-inbox-token","secret":"S"}}"#,
            r#"{"inbox":{"header":"cookie","secret":"S"}}"#,
            r#"{"inbox":{"header":"authorization","secret":"S"}}"#,
            r#"{"inbox":{"header":"x secret","secret":"S"}}"#,
            r#"{"inbox":{"header":"x-secret","secret":"lower"}}"#,
            r#"{"inbox":{"header":"x-secret"}}"#,
            r#"{"inbox":{"header":"x-secret","secret":"S","also":1}}"#,
        ] {
            assert!(parse(bad.as_bytes()).is_err(), "{bad}");
        }
        let blessed = parse(br#"{"kind":"chat","inbox":{"header":"x-secret","secret":"S"}}"#).unwrap();
        assert_eq!(on_template(&parse(br#"{"template":"telegram"}"#).unwrap(), &blessed).unwrap().inbox, blessed.inbox, "a template's inbox is its fragments'");
        assert!(on_template(&parse(br#"{"template":"telegram","inbox":{"header":"x-other","secret":"T"}}"#).unwrap(), &blessed).unwrap_err().contains("inbox"));
    }

    /// Goal: an inbox checks an HMAC instead (crate::inbox), and may name
    /// a query of its own as its answer; each is refused at deploy unless
    /// of its shape, and stored as JSON a release before it reads as no
    /// header, so admits nothing (valid, invalid, restart: read back).
    #[test]
    fn an_inbox_checks_an_hmac_and_answers() {
        let slack = br#"{"operations":{"handshake":{"kind":"query"},"intake":{"kind":"job"}},
            "inbox":{"hmac":{"secret":"SLACK_SIGNING_SECRET","header":"x-slack-signature","prefix":"v0=",
              "signed":"v0:{x-slack-request-timestamp}:{body}","fresh":"x-slack-request-timestamp","within_s":300},"answer":"handshake"}}"#;
        let i = parse(slack).unwrap().inbox.unwrap();
        let InboxCheck::Hmac(h) = &i.check else { panic!("{i:?}") };
        assert_eq!((h.secret.as_str(), h.prefix.as_str(), h.fresh.clone()), ("SLACK_SIGNING_SECRET", "v0=", Some(("x-slack-request-timestamp".into(), 300))));
        assert_eq!(i.answer.as_deref(), Some("handshake"));
        let stored = i.stored();
        assert!(stored.starts_with('{') && stored.split_once(' ').is_none(), "no `<header> <SECRET>` for a release before it: {stored}");
        assert_eq!(InboxDecl::from_stored(&stored), Ok(i));
        let header = parse(br#"{"operations":{"hi":{"kind":"query"}},"inbox":{"header":"x-secret","secret":"S","answer":"hi"}}"#).unwrap().inbox.unwrap();
        assert!(header.stored().starts_with('{'), "an answer is stored as JSON");
        assert_eq!(InboxDecl::from_stored(&header.stored()), Ok(header));
        assert!(InboxDecl::from_stored("nospace").is_err() && InboxDecl::from_stored("{").is_err());
        for (bad, why) in [
            (r#"{"inbox":{"hmac":{"secret":"S","header":"x-sig","signed":"v0:{x-time}"}}}"#, "body"),
            (r#"{"inbox":{"hmac":{"secret":"S","header":"x-sig","signed":"{body}","algorithm":"sha1"}}}"#, "algorithm"),
            (r#"{"inbox":{"hmac":{"secret":"S","header":"x-sig","signed":"{body}","fresh":"x-time","within_s":300}}}"#, "{x-time}"),
            (r#"{"inbox":{"hmac":{"secret":"S","header":"x-sig","signed":"{x-before}:{x-time}:{x-after}:{body}","fresh":"x-time","within_s":300}}}"#, "one reading"),
            (r#"{"inbox":{"hmac":{"secret":"S","header":"x-sig","signed":"{x-time}.{body}","within_s":300}}}"#, "come together"),
            (r#"{"inbox":{"hmac":{"secret":"S","header":"x-sig","signed":"{body}"},"header":"x-sig","secret":"S"}}"#, "not both"),
            (r#"{"inbox":{"hmac":{"secret":"S","header":"x-sig","signed":"{body}"},"answer":"none"}}"#, "no declared"),
            (r#"{"operations":{"j":{"kind":"job"}},"inbox":{"header":"x-sig","secret":"S","answer":"j"}}"#, "not a query"),
            (r#"{"operations":{"q":{"kind":"query","role":"owner"}},"inbox":{"header":"x-sig","secret":"S","answer":"q"}}"#, "not a query an editor"),
            (r#"{"operations":{"q":{"kind":"query"}},"inbox":{"header":"x-sig","secret":"S","answer":1}}"#, "answer"),
            (r#"{"inbox":{"answer":"q"}}"#, "inbox.header"),
        ] {
            let e = parse(bad.as_bytes()).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
    }

    /// Goal: a row the release before can't read never reaches it
    /// (docs/MODEL.md: such a value makes its release forward only). Both
    /// new shapes, an HMAC and a header with an answer, are JSON that its
    /// reader (`split_once(' ')`) reads as no `<header> <SECRET>`, while
    /// Telegram's header-only row reads as it always has. An object that
    /// took Fragment step 9 is refused by the code of eight steps before
    /// it reads a row, so rollout's `eligible` never rolls back across it
    /// (the schema changed); rolled forward, the row reads as written
    /// (valid, rollback, restart). Method: each row written to this code's
    /// object as the cell writes it (`inbox_secret`); started by the code
    /// of eight steps; then by this code again.
    #[test]
    fn an_inbox_the_release_before_cannot_read_makes_it_forward_only() {
        use crate::migrate::{self, host::Lite, Db, Ran, SchemaError, FRAGMENT};
        // the release before's reader (cell/src/fragment.rs, 2c45cb5f7)
        let before_reads = |row: &str| row.split_once(' ').is_some_and(|(h, s)| inbox_header_ok(h) && fragment_proto::valid_secret_name(s));
        let telegram = InboxDecl { check: InboxCheck::Header { header: "x-telegram-bot-api-secret-token".into(), secret: "TELEGRAM_WEBHOOK_SECRET".into() }, answer: None };
        assert!(before_reads(&telegram.stored()) && InboxDecl::from_stored(&telegram.stored()) == Ok(telegram.clone()), "Telegram's row reads as it always has");
        let hmac = parse(br#"{"operations":{"hi":{"kind":"query"}},"inbox":{"hmac":{"secret":"S","header":"x-sig","prefix":"v0=",
            "signed":"v0 at {x-time}: {body}","fresh":"x-time","within_s":300},"answer":"hi"}}"#);
        let answered = parse(br#"{"operations":{"hi":{"kind":"query"}},"inbox":{"header":"x-secret","secret":"S","answer":"hi"}}"#);
        let (newest, before) = (FRAGMENT.steps.len() as u32, migrate::Class { steps: &FRAGMENT.steps[..8], ..FRAGMENT });
        for decl in [hmac, answered].map(|m| m.unwrap().inbox.unwrap()) {
            let row = decl.stored();
            assert!(!before_reads(&row), "the release before reads no header and secret in {row}");
            let db = Lite::new();
            assert_eq!(db.transaction(|db| migrate::migrate(db, &FRAGMENT, 0)), Ok(Ran::Made { version: newest }));
            db.exec(&format!("INSERT INTO meta (key, value) VALUES ('inbox_secret', '{}')", row.replace('\'', "''"))).expect("written as the cell writes it");
            let refused = db.transaction(|db| migrate::migrate(db, &before, 100));
            assert_eq!(refused, Err(SchemaError::Newer { class: "Fragment", held: newest, known: 8 }), "the release before refuses the object");
            assert_eq!(db.transaction(|db| migrate::migrate(db, &FRAGMENT, 200)), Ok(Ran::Current { version: newest }));
            let back = db.rows("SELECT value FROM meta WHERE key = 'inbox_secret'").expect("its row");
            assert_eq!(back[0]["value"].as_str().map(InboxDecl::from_stored), Some(Ok(decl)), "rolled forward, it reads as written");
        }
        assert!(newest >= 9 && FRAGMENT.steps[8].name == "inbox_forward_only", "the inbox's step is step 9");
    }

    #[test]
    fn operations_and_defaults() {
        let m = parse(br#"{"name":"t","visibility":"public","editors":[],"workflows":[],
            "operations":{"list":{"kind":"query"},"add":{"kind":"mutation","input":{"type":"object"}},
            "sign":{"kind":"mutation","role":"public"}},"meta":{"title":"T"}}"#)
        .unwrap();
        assert_eq!(m.operations["list"], OpDecl { kind: OpKind::Query, role: Role::Viewer, input: None, output: None, ephemeral: false, description: None });
        assert_eq!(m.operations["add"].role, Role::Editor);
        assert_eq!(m.operations["add"].input, Some(serde_json::json!({"type":"object"})));
        assert_eq!(m.operations["sign"].role, Role::Public);
        let ops = parse(br#"{"operations":{"frame":{"kind":"mutation","ephemeral":true},"add":{"kind":"mutation","ephemeral":false}}}"#).unwrap().operations;
        assert!(ops["frame"].ephemeral && !ops["add"].ephemeral, "a mutation may keep no ledger row");
        for bad in [&br#"{"operations":{"q":{"kind":"query","ephemeral":true}}}"#[..], br#"{"operations":{"j":{"kind":"job","ephemeral":true}}}"#, br#"{"operations":{"m":{"kind":"mutation","ephemeral":1}}}"#] {
            assert!(parse(bad).expect_err(&String::from_utf8_lossy(bad)).contains(".ephemeral"), "only a mutation is ephemeral, with a boolean");
        }
        assert_eq!(m.meta.unwrap().title.as_deref(), Some("T"));
        assert_eq!(m.ignored, vec!["visibility", "editors"]);
        assert_eq!(parse(b"{}").unwrap(), Manifest::default());
        let m = parse(br#"{"channels":{"chat":{},"news":{"read":"public"}}}"#).unwrap();
        assert_eq!(m.channels["chat"].read, Role::Viewer);
        assert_eq!(m.channels["news"].read, Role::Public);
        assert_eq!(m.channels["chat"].post, None, "a channel takes no posts unless it names who may");
        let m = parse(br#"{"operations":{"digest":{"kind":"job"},"save":{"kind":"mutation"}},"channels":{"chat":{}},
            "triggers":[{"cron":"0 9 * * *","run":"digest"},{"channel":"inbox","run":"save"},{"channel":"chat","run":"digest"},
            {"files":"notes/**","run":"digest"}]}"#)
        .unwrap();
        assert_eq!(m.operations["digest"], OpDecl { kind: OpKind::Job, role: Role::Editor, input: None, output: None, ephemeral: false, description: None });
        assert_eq!(m.triggers.len(), 4);
        assert_eq!(m.triggers[0], TriggerDecl { on: TriggerOn::Cron("0 9 * * *".into()), run: "digest".into(), from: None, kinds: vec![] });
        assert_eq!(m.triggers[1].on, TriggerOn::Channel("inbox".into()));
        assert_eq!(m.triggers[3].on, TriggerOn::Files("notes/**".into()));
        let back: TriggerDecl = serde_json::from_value(serde_json::to_value(&m.triggers[0]).unwrap()).unwrap();
        assert_eq!(back, m.triggers[0], "stored triggers read back");
    }

    /// Goal: an operation may declare what it answers (`output`, MCP's
    /// `outputSchema`) in the subset `input` takes, and status carries it
    /// as the manifest gave it. Method: a query's and a mutation's read
    /// back from the wire, and again (a replay changes nothing); one that
    /// declares none has none, absent from the wire; a job's, one that is
    /// no object, and one outside the subset are each refused, naming the
    /// operation and the key.
    #[test]
    fn output_schemas() {
        let list = serde_json::json!({"type":"object","required":["todos"],"properties":{"todos":{"type":"array","items":{"type":"object"}}}});
        let text = format!(r#"{{"operations":{{"list":{{"kind":"query","output":{list}}},
            "add":{{"kind":"mutation","output":{{"type":"object","properties":{{"id":{{"type":"integer"}}}}}}}},"plain":{{"kind":"query"}}}}}}"#);
        let m = parse(text.as_bytes()).unwrap();
        assert_eq!(m.operations["list"].output, Some(list));
        assert_eq!(m.operations["add"].output.as_ref().map(|o| o["properties"]["id"]["type"].clone()), Some(serde_json::json!("integer")));
        assert_eq!(m.operations["plain"].output, None, "an operation declaring none checks no answer");
        let wire = serde_json::to_value(&m.operations).unwrap();
        assert!(wire["plain"].get("output").is_none(), "none declared, none on the wire");
        let back: BTreeMap<String, OpDecl> = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(back, m.operations, "read back as declared");
        assert_eq!(serde_json::to_value(&back).unwrap(), wire, "and again");
        for (bad, says) in [
            (&br#"{"operations":{"j":{"kind":"job","output":{"type":"object"}}}}"#[..], "operations.j.output is a query's or a mutation's"),
            (br#"{"operations":{"q":{"kind":"query","output":"object"}}}"#, "operations.q.output must be a JSON Schema object"),
            (br#"{"operations":{"q":{"kind":"query","output":{"pattern":"^a"}}}}"#, "operations.q.output"),
            (br#"{"operations":{"q":{"kind":"query","outputSchema":{}}}}"#, "operations.q.outputSchema: unknown field `outputSchema`, expected one of `kind`, `role`, `input`, `output`, `ephemeral`, `description`"),
        ] {
            let why = parse(bad).expect_err(&String::from_utf8_lossy(bad));
            assert!(why.contains(says), "{why}");
        }
    }

    /// Goal: an operation may say what it does, in plain text within its
    /// bounds, and status carries it as the manifest gave it. Method: valid
    /// descriptions (the longest, counted in characters, not bytes; line
    /// breaks and tabs) read back from the wire as status serves them, and
    /// again (a replay changes nothing); one without says nothing of it; a
    /// blessed template's are its fragments'; each bad one is refused,
    /// naming the operation and why.
    #[test]
    fn an_operation_may_describe_itself() {
        use serde_json::json;
        let max = limits::OP_DESCRIPTION_MAX_CHARS;
        let longest = "é".repeat(max);
        let manifest = json!({ "operations": {
            "count": { "kind": "query", "description": "The cards punched so far: {n, holes}." },
            "press": { "kind": "mutation", "description": longest },
            "reset": { "kind": "mutation", "description": "Set every count to zero.\n\tThe tape keeps its records." },
            "pump": { "kind": "job" },
        } })
        .to_string();
        let m = parse(manifest.as_bytes()).unwrap();
        assert_eq!(m.operations["count"].description.as_deref(), Some("The cards punched so far: {n, holes}."));
        assert_eq!(m.operations["press"].description.as_ref().map(|d| d.chars().count()), Some(max), "the limit counts characters: {max} two-byte ones pass");
        assert!(m.operations["reset"].description.as_deref().is_some_and(|d| d.contains("\n\t")), "line breaks and tabs are plain text");
        assert_eq!(m.operations["pump"].description, None);
        assert_eq!(parse(manifest.as_bytes()).unwrap(), m, "the same manifest reads the same again");
        let wire = serde_json::to_value(&m.operations).unwrap();
        assert_eq!(wire["count"], json!({ "kind": "query", "role": "viewer", "description": "The cards punched so far: {n, holes}." }));
        assert!(wire["pump"].get("description").is_none(), "an operation without one says nothing of it: {}", wire["pump"]);
        let back: BTreeMap<String, OpDecl> = serde_json::from_value(wire).unwrap();
        assert_eq!(back, m.operations, "status's operations read back");
        let older: OpDecl = serde_json::from_value(json!({ "kind": "query", "role": "viewer" })).unwrap();
        assert_eq!(older.description, None, "a host from before descriptions reads as none");
        let blessed = parse(br#"{"kind":"brain","operations":{"zoom":{"kind":"query","description":"Expand part of the view."}}}"#).unwrap();
        let on = on_template(&parse(br#"{"template":"brain"}"#).unwrap(), &blessed).unwrap();
        assert_eq!(on.operations["zoom"].description.as_deref(), Some("Expand part of the view."), "a blessed template's descriptions are its fragments'");
        for (bad, says) in [
            (json!(""), "operations.q.description is empty"),
            (json!(" \n\t"), "operations.q.description is empty"),
            (json!("x".repeat(max + 1)), "operations.q.description is 1025 characters, over 1024"),
            (json!("é".repeat(max + 1)), "operations.q.description is 1025 characters, over 1024"),
            (json!("ring\u{7}"), "operations.q.description is plain text"),
            (json!("nul\u{0}"), "operations.q.description is plain text"),
            (json!(7), "operations.q.description: invalid type: integer `7`, expected a string"),
            (json!(["a"]), "operations.q.description: invalid type: sequence, expected a string"),
            (json!({ "en": "a" }), "operations.q.description: invalid type: map, expected a string"),
        ] {
            let manifest = json!({ "operations": { "q": { "kind": "query", "description": bad } } }).to_string();
            let why = parse(manifest.as_bytes()).expect_err(&manifest);
            assert!(why.contains(says), "{why}");
        }
        let why = parse(br#"{"operations":{"q":{"kind":"query","desc":"x"}}}"#).unwrap_err();
        assert!(why.contains("`description`"), "the unknown-key refusal names it: {why}");
        let none = parse(br#"{"operations":{"q":{"kind":"query","description":null}}}"#).unwrap();
        assert_eq!(none.operations["q"].description, None, "null is left out");
    }

    /// Goal: a channel trigger may start runs only for one kind of poster
    /// (a chat's push: its agents' replies). Method: `from` on a channel
    /// trigger, valid and not; on a cron or files trigger, refused.
    #[test]
    fn a_channel_trigger_may_name_its_posters() {
        let m = parse(br#"{"operations":{"n":{"kind":"job"}},"channels":{"chat":{"post":"viewer"}},"triggers":[{"channel":"chat","from":"agent","run":"n"},{"channel":"chat","run":"n"}]}"#).unwrap();
        assert_eq!(m.triggers[0], TriggerDecl { on: TriggerOn::Channel("chat".into()), run: "n".into(), from: Some(IdentityKind::Agent), kinds: vec![] });
        assert_eq!(m.triggers[1].from, None, "no from: every record");
        let wire = serde_json::to_value(&m.triggers[0]).unwrap();
        assert_eq!(wire, serde_json::json!({ "channel": "chat", "run": "n", "from": "agent" }));
        assert_eq!(serde_json::from_value::<TriggerDecl>(wire).unwrap(), m.triggers[0], "it reads back");
        assert!(!serde_json::to_string(&m.triggers[1]).unwrap().contains("from"), "a trigger without from says nothing of it");
        for (bad, says) in [
            (&br#"{"operations":{"n":{"kind":"job"}},"channels":{"chat":{}},"triggers":[{"channel":"chat","from":"robot","run":"n"}]}"#[..], "triggers[0].from: unknown variant `robot`, expected `person` or `agent`"),
            (br#"{"operations":{"n":{"kind":"job"}},"channels":{"chat":{}},"triggers":[{"channel":"chat","from":7,"run":"n"}]}"#, "triggers[0].from: invalid type: integer `7`, expected string or map"),
            (br#"{"operations":{"n":{"kind":"job"}},"triggers":[{"cron":"* * * * *","from":"agent","run":"n"}]}"#, "from is a channel trigger's"),
            (br#"{"operations":{"n":{"kind":"job"}},"triggers":[{"files":"a/**","from":"person","run":"n"}]}"#, "from is a channel trigger's"),
        ] {
            let e = parse(bad).expect_err(&String::from_utf8_lossy(bad));
            assert!(e.contains(says), "{e}");
        }
    }

    /// Goal (FIN-747): a channel trigger may start runs only for some kinds
    /// of record (a connector's mirror: its agent's questions on `work`,
    /// not each step of its turns). Method: `kinds` beside `from`, as it
    /// serializes and reads back; empty, too many, twice, misnamed, and on
    /// a trigger of another kind, refused at deploy.
    #[test]
    fn a_channel_trigger_may_name_its_kinds() {
        let m = parse(br#"{"operations":{"n":{"kind":"job"}},"channels":{"work":{"post":"viewer"}},"triggers":[{"channel":"work","from":"agent","kinds":["turn.prompt"],"run":"n"}]}"#).unwrap();
        assert_eq!(m.triggers[0], TriggerDecl { on: TriggerOn::Channel("work".into()), run: "n".into(), from: Some(IdentityKind::Agent), kinds: vec!["turn.prompt".into()] });
        let wire = serde_json::to_value(&m.triggers[0]).unwrap();
        assert_eq!(wire, serde_json::json!({ "channel": "work", "run": "n", "from": "agent", "kinds": ["turn.prompt"] }));
        assert_eq!(serde_json::from_value::<TriggerDecl>(wire).unwrap(), m.triggers[0], "it reads back");
        let nine: Vec<String> = (0..=limits::TRIGGER_KINDS_MAX).map(|i| format!("\"k{i}\"")).collect();
        let too_many = format!(r#"{{"operations":{{"n":{{"kind":"job"}}}},"channels":{{"work":{{}}}},"triggers":[{{"channel":"work","kinds":[{}],"run":"n"}}]}}"#, nine.join(","));
        for (bad, says) in [
            (&br#"{"operations":{"n":{"kind":"job"}},"channels":{"work":{}},"triggers":[{"channel":"work","kinds":[],"run":"n"}]}"#[..], "at least one"),
            (br#"{"operations":{"n":{"kind":"job"}},"channels":{"work":{}},"triggers":[{"channel":"work","kinds":["a","a"],"run":"n"}]}"#, "twice"),
            (br#"{"operations":{"n":{"kind":"job"}},"channels":{"work":{}},"triggers":[{"channel":"work","kinds":["no spaces"],"run":"n"}]}"#, "which is no kind"),
            (br#"{"operations":{"n":{"kind":"job"}},"channels":{"work":{}},"triggers":[{"channel":"work","kinds":"turn.prompt","run":"n"}]}"#, "triggers[0].kinds: invalid type: string \"turn.prompt\", expected a sequence"),
            (br#"{"operations":{"n":{"kind":"job"}},"triggers":[{"cron":"* * * * *","kinds":["x"],"run":"n"}]}"#, "kinds is a channel trigger's"),
            (br#"{"operations":{"n":{"kind":"job"}},"triggers":[{"installed":true,"kinds":["x"],"run":"n"}]}"#, "kinds is a channel trigger's"),
            (too_many.as_bytes(), &format!("at most {}", limits::TRIGGER_KINDS_MAX)),
        ] {
            let e = parse(bad).expect_err(&String::from_utf8_lossy(bad));
            assert!(e.contains(says), "{e}");
        }
    }

    /// Goal: an operation may run once after each install of new code (a
    /// brain re-reading what changed). Method: `"installed": true`, valid
    /// and stored as it serializes; any other value, or beside another
    /// kind, refused at deploy.
    #[test]
    fn an_installed_trigger_is_true_and_alone() {
        let m = parse(br#"{"operations":{"n":{"kind":"mutation"}},"triggers":[{"installed":true,"run":"n"}]}"#).unwrap();
        assert_eq!(m.triggers[0], TriggerDecl { on: TriggerOn::Installed(true), run: "n".into(), from: None, kinds: vec![] });
        let wire = serde_json::to_value(&m.triggers[0]).unwrap();
        assert_eq!(wire, serde_json::json!({ "installed": true, "run": "n" }));
        assert_eq!(serde_json::from_value::<TriggerDecl>(wire).unwrap(), m.triggers[0], "it reads back");
        for (bad, says) in [
            (&br#"{"operations":{"n":{"kind":"job"}},"triggers":[{"installed":false,"run":"n"}]}"#[..], "installed must be true"),
            (br#"{"operations":{"n":{"kind":"job"}},"triggers":[{"installed":"yes","run":"n"}]}"#, "triggers[0].installed: invalid type: string \"yes\", expected a boolean"),
            (br#"{"operations":{"n":{"kind":"job"}},"triggers":[{"installed":true,"cron":"* * * * *","run":"n"}]}"#, "exactly one of"),
            (br#"{"operations":{"n":{"kind":"job"}},"triggers":[{"installed":true,"from":"agent","run":"n"}]}"#, "from is a channel trigger's"),
            (br#"{"operations":{"n":{"kind":"query"}},"triggers":[{"installed":true,"run":"n"}]}"#, "is a query"),
            (br#"{"operations":{"n":{"kind":"job","role":"owner"}},"triggers":[{"installed":true,"run":"n"}]}"#, "a trigger acts as an editor"),
            (br#"{"operations":{"n":{"kind":"job"}},"triggers":[{"installed":true}]}"#, "triggers[0]: missing field `run`"),
        ] {
            let e = parse(bad).expect_err(&String::from_utf8_lossy(bad));
            assert!(e.contains(says), "{e}");
        }
    }

    /// Goal: a brain catches up when someone comes back to it (FIN-372),
    /// declared as installed is: `"woke": true`, valid alone, running a
    /// mutation or a job an editor may.
    #[test]
    fn a_woke_trigger_is_true_and_alone() {
        let m = parse(br#"{"operations":{"n":{"kind":"job"}},"triggers":[{"woke":true,"run":"n"}]}"#).unwrap();
        assert_eq!(m.triggers[0], TriggerDecl { on: TriggerOn::Woke(true), run: "n".into(), from: None, kinds: vec![] });
        let wire = serde_json::to_value(&m.triggers[0]).unwrap();
        assert_eq!(wire, serde_json::json!({ "woke": true, "run": "n" }));
        assert_eq!(serde_json::from_value::<TriggerDecl>(wire).unwrap(), m.triggers[0], "it reads back");
        for (bad, says) in [
            (&br#"{"operations":{"n":{"kind":"job"}},"triggers":[{"woke":false,"run":"n"}]}"#[..], "woke must be true"),
            (br#"{"operations":{"n":{"kind":"job"}},"triggers":[{"woke":true,"installed":true,"run":"n"}]}"#, "exactly one of"),
            (br#"{"operations":{"n":{"kind":"job"}},"triggers":[{"woke":true,"files":"a/**","run":"n"}]}"#, "exactly one of"),
            (br#"{"operations":{"n":{"kind":"query"}},"triggers":[{"woke":true,"run":"n"}]}"#, "is a query"),
            (br#"{"operations":{"n":{"kind":"job","role":"owner"}},"triggers":[{"woke":true,"run":"n"}]}"#, "a trigger acts as an editor"),
        ] {
            let e = parse(bad).expect_err(&String::from_utf8_lossy(bad));
            assert!(e.contains(says), "{e}");
        }
    }

    /// Goal: a template makes the files view its page, and says what it
    /// opens first and its status line, without the view knowing it
    /// (FIN-372); a fragment on a blessed template takes its template's.
    #[test]
    fn files_make_the_files_view_a_page() {
        let m = parse(br#"{"operations":{"st":{"kind":"query"}},"files":{"page":true,"home":"wiki/index.md","status":"st"}}"#).unwrap();
        assert_eq!(m.files, Some(FilesDecl { page: true, home: Some("wiki/index.md".into()), status: Some("st".into()), graph: false }));
        assert_eq!(serde_json::to_value(m.files.as_ref().unwrap()).unwrap(), serde_json::json!({ "page": true, "home": "wiki/index.md", "status": "st" }));
        let g = parse(br#"{"files":{"page":true,"graph":true}}"#).unwrap();
        assert_eq!(g.files, Some(FilesDecl { page: true, graph: true, ..FilesDecl::default() }), "it opens on its graph");
        assert_eq!(serde_json::to_value(g.files.as_ref().unwrap()).unwrap(), serde_json::json!({ "page": true, "graph": true }));
        assert!(!serde_json::from_value::<FilesDecl>(serde_json::json!({ "page": true })).unwrap().graph, "a stored decl from before reads as no graph");
        assert_eq!(parse(br#"{"files":{}}"#).unwrap().files, Some(FilesDecl::default()), "page is false unless said");
        assert_eq!(parse(b"{}").unwrap().files, None);
        for (bad, says) in [
            (&br#"{"files":true}"#[..], "files: invalid type: boolean `true`, expected struct DeclaredFiles"),
            (br#"{"files":{"page":"yes"}}"#, "files.page: invalid type: string \"yes\", expected a boolean"),
            (br#"{"files":{"graph":1}}"#, "files.graph: invalid type: integer `1`, expected a boolean"),
            (br#"{"files":{"search":true}}"#, "files.search: unknown field `search`, expected one of `page`, `home`, `status`, `graph`"),
            (br#"{"files":{"home":"app.mjs"}}"#, "files.home must be a content path"),
            (br#"{"files":{"home":"site/index.html"}}"#, "files.home must be a content path"),
            (br#"{"files":{"home":"../x.md"}}"#, "files.home must be a content path"),
            (br#"{"files":{"status":"nope"}}"#, "names no declared operation"),
            (br#"{"operations":{"j":{"kind":"job"}},"files":{"status":"j"}}"#, "is not a query"),
        ] {
            let e = parse(bad).expect_err(&String::from_utf8_lossy(bad));
            assert!(e.contains(says), "{e}");
        }
        let blessed = parse(br#"{"kind":"brain","operations":{"st":{"kind":"query"}},"files":{"page":true,"status":"st"}}"#).unwrap();
        let own = parse(br#"{"template":"brain","meta":{"title":"Garden"}}"#).unwrap();
        assert_eq!(on_template(&own, &blessed).unwrap().files, blessed.files, "the template's");
        let mine = parse(br#"{"template":"brain","files":{"page":false}}"#).unwrap();
        assert!(on_template(&mine, &blessed).unwrap_err().contains("not files"), "its own is the template's to say");
    }

    #[test]
    fn postable_channels() {
        let m = parse(br#"{"channels":{"chat":{"read":"public","post":"public"},"notes":{"post":"editor"},"desk":{"read":"editor","post":"owner"}}}"#).unwrap();
        assert_eq!(m.channels["chat"], ChannelDecl { read: Role::Public, post: Some(Role::Public), signed_in: false, from: None, listed: None, newest: vec![] }, "a post role as loose as read");
        assert_eq!(m.channels["notes"], ChannelDecl { read: Role::Viewer, post: Some(Role::Editor), signed_in: false, from: None, listed: None, newest: vec![] }, "read defaults to viewer beside a post role");
        let control = parse(br#"{"channels":{"control":{"post":"viewer","signedIn":true}}}"#).unwrap().channels["control"].clone();
        assert_eq!(control, ChannelDecl { read: Role::Viewer, post: Some(Role::Viewer), signed_in: true, from: None, listed: None, newest: vec![] }, "a post role for signed-in posters only");
        assert_eq!(m.channels["desk"].post, Some(Role::Owner), "a post role tighter than read");
        for (bad, says) in [
            (&br#"{"channels":{"chat":{"read":"viewer","post":"public"}}}"#[..], "channels.chat.post (public) is looser than its read (viewer)"),
            (br#"{"channels":{"chat":{"post":"public"}}}"#, "channels.chat.post (public) is looser than its read (viewer)"),
            (br#"{"channels":{"chat":{"read":"owner","post":"editor"}}}"#, "channels.chat.post (editor) is looser than its read (owner)"),
            (br#"{"channels":{"chat":{"post":"anyone"}}}"#, "channels.chat.post: unknown variant `anyone`, expected one of `public`, `viewer`, `editor`, `owner`"),
            (br#"{"channels":{"chat":{"post":true}}}"#, "channels.chat.post: invalid type: boolean `true`, expected string or map"),
            (br#"{"channels":{"chat":{"signedIn":true}}}"#, "channels.chat.signedIn is about who may post: give it a post role"),
            (br#"{"channels":{"chat":{"post":"viewer","signedIn":"yes"}}}"#, "channels.chat.signedIn: invalid type: string \"yes\", expected a boolean"),
        ] {
            let why = parse(bad).expect_err(&String::from_utf8_lossy(bad));
            assert!(why.contains(says), "{why}");
        }
    }

    #[test]
    fn a_channel_may_name_its_posters_kind() {
        let m = parse(br#"{"channels":{"work":{"read":"viewer","post":"editor","from":"agent"},"asks":{"post":"viewer","from":"person"},"chat":{"post":"viewer"}}}"#).unwrap();
        assert_eq!(m.channels["work"], ChannelDecl { read: Role::Viewer, post: Some(Role::Editor), signed_in: false, from: Some(IdentityKind::Agent), listed: None, newest: vec![] }, "its agent members post");
        assert_eq!(m.channels["asks"].from, Some(IdentityKind::Person), "its person members post");
        assert_eq!(m.channels["chat"].from, None, "no from: whoever holds the post role");
        let wire = serde_json::to_value(&m.channels["work"]).unwrap();
        assert_eq!(wire, serde_json::json!({ "read": "viewer", "post": "editor", "from": "agent" }));
        assert_eq!(serde_json::from_value::<ChannelDecl>(wire).unwrap(), m.channels["work"], "it reads back");
        assert!(!serde_json::to_string(&m.channels["chat"]).unwrap().contains("from"), "a channel without from says nothing of it");
        for (bad, says) in [
            (&br#"{"channels":{"work":{"post":"editor","from":"robot"}}}"#[..], "channels.work.from: unknown variant `robot`, expected `person` or `agent`"),
            (br#"{"channels":{"work":{"post":"editor","from":"Agent"}}}"#, "channels.work.from: unknown variant `Agent`, expected `person` or `agent`"),
            (br#"{"channels":{"work":{"post":"editor","from":7}}}"#, "channels.work.from: invalid type: integer `7`, expected string or map"),
            (br#"{"channels":{"work":{"post":"editor","from":["agent"]}}}"#, "channels.work.from: invalid type: sequence, expected string or map"),
            (br#"{"channels":{"work":{"from":"agent"}}}"#, "channels.work.from is about who may post: give it a post role"),
            (br#"{"channels":{"work":{"read":"editor","from":"person"}}}"#, "channels.work.from is about who may post"),
            (br#"{"channels":{"work":{"post":"editor","form":"agent"}}}"#, "channels.work.form: unknown field `form`, expected one of `read`, `post`, `signedIn`, `from`, `listed`, `newest`"),
        ] {
            let why = parse(bad).expect_err(&String::from_utf8_lossy(bad));
            assert!(why.contains(says), "{why}");
        }
    }

    /// A channel may list its records of some kinds on its members' rows
    /// (`listed`): valid declarations read back whole; every other shape,
    /// a name that is none, a repeat, or one past a bound is refused at
    /// deploy, saying which. Method: `parse`, as an install reads it.
    #[test]
    fn a_channel_may_list_its_records() {
        let m = parse(br#"{"channels":{"work":{"post":"editor","from":"agent","listed":{"kinds":["turn.start","turn.end"],"fields":["asks"]}},"wall":{"listed":{"kinds":["mood"]}}}}"#).unwrap();
        let work = m.channels["work"].listed.as_ref().expect("work lists");
        assert_eq!((work.kinds.as_slice(), work.fields.as_slice()), (&["turn.start".to_string(), "turn.end".to_string()][..], &["asks".to_string()][..]));
        assert_eq!(m.channels["wall"].listed, Some(ListedDecl { kinds: vec!["mood".into()], fields: vec![] }), "fields are optional; a listed channel need take no posts");
        let wire = serde_json::to_value(&m.channels["work"]).unwrap();
        assert_eq!(wire["listed"], serde_json::json!({ "kinds": ["turn.start", "turn.end"], "fields": ["asks"] }));
        let most = format!(
            r#"{{"channels":{{"c":{{"listed":{{"kinds":{},"fields":{}}}}}}}}}"#,
            serde_json::json!((0..limits::LISTED_KINDS_MAX).map(|i| format!("k{i}")).collect::<Vec<_>>()),
            serde_json::json!((0..limits::LISTED_FIELDS_MAX).map(|i| format!("f{i}")).collect::<Vec<_>>())
        );
        assert!(parse(most.as_bytes()).is_ok(), "as many kinds and fields as the bounds allow");
        let kinds_over = format!(r#"{{"channels":{{"c":{{"listed":{{"kinds":{}}}}}}}}}"#, serde_json::json!((0..=limits::LISTED_KINDS_MAX).map(|i| format!("k{i}")).collect::<Vec<_>>()));
        let fields_over = format!(r#"{{"channels":{{"c":{{"listed":{{"kinds":["k"],"fields":{}}}}}}}}}"#, serde_json::json!((0..=limits::LISTED_FIELDS_MAX).map(|i| format!("f{i}")).collect::<Vec<_>>()));
        let long_kind = format!(r#"{{"channels":{{"c":{{"listed":{{"kinds":["{}"]}}}}}}}}"#, "k".repeat(65));
        for (bad, says) in [
            (&br#"{"channels":{"c":{"listed":true}}}"#[..], "channels.c.listed: invalid type: boolean `true`, expected struct DeclaredListed"),
            (br#"{"channels":{"c":{"listed":{}}}}"#, "channels.c.listed: missing field `kinds`"),
            (br#"{"channels":{"c":{"listed":{"kinds":[]}}}}"#, "at least one"),
            (br#"{"channels":{"c":{"listed":{"kinds":"turn.start"}}}}"#, "channels.c.listed.kinds: invalid type: string \"turn.start\", expected a sequence"),
            (br#"{"channels":{"c":{"listed":{"kinds":[7]}}}}"#, "channels.c.listed.kinds[0]: invalid type: integer `7`, expected a string"),
            (br#"{"channels":{"c":{"listed":{"kinds":["turn start"]}}}}"#, "channels.c.listed.kinds has \"turn start\", which is no kind"),
            (br#"{"channels":{"c":{"listed":{"kinds":["a","a"]}}}}"#, "channels.c.listed.kinds names \"a\" twice"),
            (kinds_over.as_bytes(), "channels.c.listed.kinds names 9: at most 8"),
            (long_kind.as_bytes(), "which is no kind"),
            (br#"{"channels":{"c":{"listed":{"kinds":["a"],"fields":["kind"]}}}}"#, "channels.c.listed.fields has \"kind\", which is no field"),
            (br#"{"channels":{"c":{"listed":{"kinds":["a"],"fields":["a.b"]}}}}"#, "which is no field"),
            (br#"{"channels":{"c":{"listed":{"kinds":["a"],"fields":["x","x"]}}}}"#, "channels.c.listed.fields names \"x\" twice"),
            (br#"{"channels":{"c":{"listed":{"kinds":["a"],"fields":{"x":1}}}}}"#, "channels.c.listed.fields: invalid type: map, expected a sequence"),
            (fields_over.as_bytes(), "channels.c.listed.fields names 5: at most 4"),
            (br#"{"channels":{"c":{"listed":{"kinds":["a"],"field":["x"]}}}}"#, "channels.c.listed.field: unknown field `field`, expected `kinds` or `fields`"),
        ] {
            let why = parse(bad).expect_err(&String::from_utf8_lossy(bad));
            assert!(why.contains(says), "{why}");
        }
    }

    /// A channel may keep each poster's newest record of some kinds
    /// (`newest`): valid declarations read back whole, and say nothing when
    /// there are none; every other shape, a kind that is none, a repeat, or
    /// one past the bound is refused at deploy, saying which.
    #[test]
    fn a_channel_may_keep_its_posters_newest() {
        let m = parse(br#"{"channels":{"work":{"post":"editor","from":"agent","newest":["turn.helpers"]},"wall":{}}}"#).unwrap();
        assert_eq!(m.channels["work"].newest, vec!["turn.helpers".to_string()]);
        assert!(m.channels["wall"].newest.is_empty(), "none declared: none kept");
        assert_eq!(serde_json::to_value(&m.channels["work"]).unwrap()["newest"], serde_json::json!(["turn.helpers"]));
        assert!(serde_json::to_value(&m.channels["wall"]).unwrap().get("newest").is_none(), "none kept: none written");
        let most = format!(r#"{{"channels":{{"c":{{"newest":{}}}}}}}"#, serde_json::json!((0..limits::NEWEST_KINDS_MAX).map(|i| format!("k{i}")).collect::<Vec<_>>()));
        assert_eq!(parse(most.as_bytes()).unwrap().channels["c"].newest.len(), limits::NEWEST_KINDS_MAX, "as many kinds as the bound allows");
        let over = format!(r#"{{"channels":{{"c":{{"newest":{}}}}}}}"#, serde_json::json!((0..=limits::NEWEST_KINDS_MAX).map(|i| format!("k{i}")).collect::<Vec<_>>()));
        for (bad, says) in [
            (&br#"{"channels":{"c":{"newest":[]}}}"#[..], "channels.c.newest names the kinds of record it keeps each poster's newest of: at least one"),
            (br#"{"channels":{"c":{"newest":"turn.helpers"}}}"#, "channels.c.newest: invalid type: string \"turn.helpers\", expected a sequence"),
            (br#"{"channels":{"c":{"newest":[1]}}}"#, "channels.c.newest[0]: invalid type: integer `1`, expected a string"),
            (br#"{"channels":{"c":{"newest":["turn helpers"]}}}"#, "channels.c.newest has \"turn helpers\", which is no kind"),
            (br#"{"channels":{"c":{"newest":["a","a"]}}}"#, "channels.c.newest names \"a\" twice"),
            (over.as_bytes(), "channels.c.newest names 5: at most 4"),
        ] {
            let why = parse(bad).expect_err(&String::from_utf8_lossy(bad));
            assert!(why.contains(says), "{why}");
        }
    }

    /// Goal: an array where an object belongs is refused, as the published
    /// schema (an object) says. serde's derive would read each of these, a
    /// struct's fields by their order; `as_written` refuses them.
    #[test]
    fn an_array_where_an_object_belongs_is_refused() {
        for (bad, says) in [
            (&br#"{"files":[true]}"#[..], "files must be an object"),
            (br#"{"meta":["Garden","d","i"]}"#, "meta must be an object"),
            (br#"{"operations":{"a":["query"]}}"#, "operations.a must be an object"),
            (br#"{"channels":{"c":["viewer"]}}"#, "channels.c must be an object"),
            (br#"{"channels":{"c":{"listed":[["a"]]}}}"#, "channels.c.listed must be an object"),
            (br#"{"operations":{"q":{"kind":"query"}},"inbox":{"hmac":["S","x-sig",null,"{body}"],"answer":"q"}}"#, "inbox.hmac must be an object"),
        ] {
            assert_eq!(parse(bad).unwrap_err(), says, "{}", String::from_utf8_lossy(bad));
        }
        assert!(parse(br#"{"files":{"page":true},"meta":{"title":["a"]}}"#).is_ok(), "a value that is any JSON (meta.title) may be an array");
    }

    /// Goal: a role, a kind or a kind of member is a string, as the
    /// published schema says. serde's derive would read each of these, a
    /// unit variant written as a one-key object; `as_written` refuses them.
    #[test]
    fn a_variant_written_as_an_object_is_refused() {
        for (bad, says) in [
            (&br#"{"operations":{"a":{"kind":{"query":null}}}}"#[..], "operations.a.kind must be a string"),
            (br#"{"operations":{"a":{"kind":"query","role":{"public":null}}}}"#, "operations.a.role must be a string"),
            (br#"{"channels":{"c":{"read":{"viewer":null}}}}"#, "channels.c.read must be a string"),
            (br#"{"channels":{"c":{"post":"editor","from":{"agent":null}}}}"#, "channels.c.from must be a string"),
            (br#"{"operations":{"a":{"kind":"mutation"}},"channels":{"c":{"post":"viewer"}},"triggers":[{"channel":"c","from":{"person":null},"run":"a"}]}"#, "triggers[0].from must be a string"),
        ] {
            assert_eq!(parse(bad).unwrap_err(), says, "{}", String::from_utf8_lossy(bad));
        }
        assert!(parse(br#"{"operations":{"a":{"kind":"query","input":{"type":"object","properties":{"x":{"enum":[{"query":null}]}}}}}}"#).is_ok(), "an input schema is any JSON");
    }

    #[test]
    fn refusals() {
        for bad in [
            &br#"[]"#[..],
            br#"{"operations":{"Bad":{"kind":"query"}}}"#,
            br#"{"operations":{"x":{"kind":"task"}}}"#,
            br#"{"operations":{"x":{"kind":"job"}},"triggers":[{"cron":"* * * *","run":"x"}]}"#,
            br#"{"operations":{"x":{"kind":"query"}},"triggers":[{"cron":"* * * * *","run":"x"}]}"#,
            br#"{"operations":{"x":{"kind":"job","role":"owner"}},"triggers":[{"cron":"* * * * *","run":"x"}]}"#,
            br#"{"operations":{"x":{"kind":"job"}},"triggers":[{"channel":"events","run":"x"}]}"#,
            br#"{"operations":{"x":{"kind":"job"}},"triggers":[{"channel":"chat","run":"x"}]}"#,
            br#"{"operations":{"x":{"kind":"job"}},"triggers":[{"files":"/abs","run":"x"}]}"#,
            br#"{"operations":{"x":{"kind":"job"}},"triggers":[{"cron":"* * * * *","files":"a","run":"x"}]}"#,
            br#"{"operations":{"x":{"kind":"job"}},"triggers":[{"cron":"* * * * *","run":"y"}]}"#,
            br#"{"operations":{"x":{"kind":"job"}},"triggers":[{"cron":"* * * * *"}]}"#,
            br#"{"operations":{"x":{"kind":"job"}},"triggers":{"cron":"* * * * *","run":"x"}}"#,
            br#"{"operations":{"x":{"kind":"query","rol":"public"}}}"#,
            br#"{"operations":{"x":{"kind":"query","role":"admin"}}}"#,
            br#"{"operations":{"x":{"kind":"query","input":"string"}}}"#,
            br#"{"operations":{"x":{"kind":"query","input":{"pattern":"^a"}}}}"#,
            br#"{"channels":{"events":{}}}"#,
            br#"{"operations":{"fetch":{"kind":"query"}}}"#,
            br#"{"operations":{"constructor":{"kind":"mutation"}}}"#,
            br#"{"channels":{"Chat":{}}}"#,
            br#"{"channels":{"chat":{"write":"public"}}}"#,
        ] {
            assert!(parse(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
    }

    /// Goal (FIN-391): a site names what is kept for good, its bundler's
    /// output folder, and nothing can take the whole site. Valid: folders
    /// and files named outright. Invalid: a pattern from the root (`**`,
    /// `*.js`), a path out of `site/` or naming it, not a list of strings,
    /// past `IMMUTABLE_MAX`, and on a blessed template (its site is the
    /// release's).
    #[test]
    fn immutable_names_a_sites_long_lived_paths() {
        let m = parse(br#"{"immutable":["assets/**","fonts/inter.woff2","_app/immutable/"]}"#).unwrap();
        assert_eq!(m.immutable, ["assets/**", "fonts/inter.woff2", "_app/immutable/"]);
        assert!(parse(br#"{"immutable":[]}"#).unwrap().immutable.is_empty() && parse(b"{}").unwrap().immutable.is_empty());
        for bad in [r#""assets/**""#, r#"["**"]"#, r#"["*.js"]"#, r#"["?ssets/**"]"#, r#"["/assets/**"]"#, r#"["../assets/**"]"#, r#"["assets/../x"]"#, r#"["site/assets/**"]"#, r#"[""]"#, r#"[3]"#, r#"["assets//x"]"#] {
            let why = parse(format!(r#"{{"immutable":{bad}}}"#).as_bytes()).unwrap_err();
            assert!(why.starts_with("immutable"), "{bad}: {why}");
        }
        let most: Vec<String> = (0..=limits::IMMUTABLE_MAX).map(|i| format!("\"a{i}/**\"")).collect();
        assert!(parse(format!(r#"{{"immutable":[{}]}}"#, most[1..].join(",")).as_bytes()).is_ok(), "IMMUTABLE_MAX paths");
        assert!(parse(format!(r#"{{"immutable":[{}]}}"#, most.join(",")).as_bytes()).unwrap_err().contains("at most"));
        let blessed = parse(br#"{"kind":"chat","meta":{"title":"Chat"}}"#).unwrap();
        let own = parse(br#"{"template":"chat","immutable":["assets/**"]}"#).unwrap();
        assert!(on_template(&own, &blessed).unwrap_err().contains("immutable"));
    }
}

/// Goal: `fragment.json` read through `fragment_proto::manifest`'s types
/// (FIN-1306) takes what it took and refuses what it refused, each taken
/// one resolved to the very operations, channels, triggers, face, inbox
/// and files a deploy installs. Method: master's answers at 982477011
/// (tests/fixtures/manifest-golden.json), recorded there from
/// tests/fixtures/manifest-golden-cases.json: every template's
/// `fragment.json` as it was, and a table of each key's edge (null, a
/// wrong type, a default, a duplicate key, an unknown one, a bound), with
/// a few too big to list and the inbox as the cell stores it; refusals
/// compared as refusals (their words may name a path now). One change is
/// meant (FIN-1306, the wire's `Option`): a key given `null` is absent, so
/// a declaration master refused for one (`LOOSENED`) is now taken as that
/// file without it.
#[cfg(test)]
mod golden {
    use super::*;
    use serde_json::{json, Map};

    fn resolved(m: &Manifest) -> Value {
        json!({
            "operations": m.operations,
            "channels": m.channels,
            "meta": m.meta,
            "triggers": m.triggers,
            "kind": m.kind.map(FragmentKind::as_str),
            "template": m.template,
            "inbox": m.inbox.as_ref().map(InboxDecl::stored),
            "files": m.files,
            "immutable": m.immutable,
            "ignored": m.ignored,
        })
    }

    fn answer(r: Result<Value, String>) -> Value {
        r.unwrap_or_else(|why| json!({ "refused": why }))
    }

    /// The cases too big to list, and the inbox as the cell stores it.
    /// The manifests made here, too long to keep as text: each list at and
    /// past its most, and a file past its most bytes.
    fn generated() -> Vec<(&'static str, String)> {
        let many = |key: &str, n: usize, one: &dyn Fn(usize) -> String| -> String { format!("{{\"{key}\":{{{}}}}}", (0..n).map(one).collect::<Vec<_>>().join(",")) };
        let triggers = |n: usize| format!("{{\"operations\":{{\"a\":{{\"kind\":\"job\"}}}},\"triggers\":[{}]}}", vec![r#"{"installed":true,"run":"a"}"#; n].join(","));
        vec![
            ("operations at their most", many("operations", limits::OPERATIONS_MAX, &|i| format!("\"op{i}\":{{\"kind\":\"query\"}}"))),
            ("operations past their most", many("operations", limits::OPERATIONS_MAX + 1, &|i| format!("\"op{i}\":{{\"kind\":\"query\"}}"))),
            ("channels at their most", many("channels", limits::CHANNELS_MAX, &|i| format!("\"c{i}\":{{}}"))),
            ("channels past their most", many("channels", limits::CHANNELS_MAX + 1, &|i| format!("\"c{i}\":{{}}"))),
            ("triggers at their most", triggers(limits::TRIGGERS_MAX)),
            ("triggers past their most", triggers(limits::TRIGGERS_MAX + 1)),
            ("past its most bytes", format!("{{\"meta\":{{\"description\":\"d\"}},\"x\":\"{}\"}}", "x".repeat(limits::MANIFEST_MAX_BYTES))),
        ]
    }

    fn made() -> Vec<(String, Result<Value, String>)> {
        let mut out: Vec<(String, Result<Value, String>)> = generated().into_iter().map(|(k, text)| (k.to_string(), parse(text.as_bytes()).map(|m| resolved(&m)))).collect();
        let hmac = r#"{"secret":"SLACK_SIGNING_SECRET","header":"x-slack-signature","prefix":"v0=","signed":"v0:{x-slack-request-timestamp}:{body}","fresh":"x-slack-request-timestamp","within_s":300}"#;
        let stored = [
            "x-telegram-bot-api-secret-token TELEGRAM_SECRET".to_string(),
            r#"{"header":"x-token","secret":"S","answer":"list"}"#.to_string(),
            format!(r#"{{"hmac":{hmac}}}"#),
            format!(r#"{{"hmac":{hmac},"answer":"list"}}"#),
            r#"{"header":"x-token","secret":"S","answer":null}"#.to_string(),
            r#"{"header":"x-token"}"#.to_string(),
            "{".to_string(),
            "no-space".to_string(),
        ];
        for s in stored {
            out.push((format!("stored inbox {s}"), InboxDecl::from_stored(&s).map(|i| Value::String(i.stored()))));
        }
        out
    }

    fn now() -> Map<String, Value> {
        let cases: Map<String, Value> = serde_json::from_str(include_str!("../tests/fixtures/manifest-golden-cases.json")).unwrap();
        let mut now = Map::new();
        for (name, text) in &cases {
            now.insert(name.clone(), answer(parse(text.as_str().unwrap().as_bytes()).map(|m| resolved(&m))));
        }
        for (name, r) in made() {
            assert!(now.insert(name, answer(r)).is_none(), "each case is named once");
        }
        now
    }

    /// Master refused these for a `null`, which is now a key left out.
    const LOOSENED: [&str; 22] = [
        "case channel from null",
        "case channel listed fields null",
        "case channel listed null",
        "case channel newest null",
        "case channel post null",
        "case channel read null",
        "case channel signedIn null",
        "case description null",
        "case ephemeral null",
        "case files graph null",
        "case files home null",
        "case files page null",
        "case files status null",
        "case inbox answer null",
        "case inbox hmac prefix null",
        "case inbox hmac within alone null",
        "case input null",
        "case output null",
        "case role null",
        "case trigger from null",
        "case trigger kinds null",
        r#"stored inbox {"header":"x-token","secret":"S","answer":null}"#,
    ];

    /// `v` with every member given `null` left out.
    fn without_nulls(v: Value) -> Value {
        match v {
            Value::Object(o) => Value::Object(o.into_iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k, without_nulls(v))).collect()),
            Value::Array(a) => Value::Array(a.into_iter().map(without_nulls).collect()),
            v => v,
        }
    }

    fn refusals_as_refusals(v: &Value) -> Value {
        match v.get("refused") {
            Some(_) => json!("refused"),
            None => v.clone(),
        }
    }

    /// Goal: what `GET …/manifest/live` answers (`written`) is a
    /// `fragment.json` that reads back as what it describes, for every case
    /// taken (its kind said, and no key it ignored), and it says each
    /// default.
    #[test]
    fn a_written_manifest_reads_back_as_itself() {
        let cases: Map<String, Value> = serde_json::from_str(include_str!("../tests/fixtures/manifest-golden-cases.json")).unwrap();
        let mut taken = 0;
        let made = generated().into_iter().map(|(k, text)| (k.to_string(), Value::String(text)));
        for (name, text) in cases.iter().map(|(k, v)| (k.clone(), v.clone())).chain(made) {
            let Ok(m) = parse(text.as_str().unwrap().as_bytes()) else { continue };
            let text = serde_json::to_string(&written(&m)).unwrap();
            let back = parse(text.as_bytes()).unwrap_or_else(|e| panic!("{name}: {e}\n{text}"));
            assert_eq!(back, Manifest { kind: Some(m.kind()), ignored: vec![], ..m }, "{name}: {text}");
            taken += 1;
        }
        assert!(taken > 100, "{taken} read back");
        let m = parse(br#"{"operations":{"q":{"kind":"query"}},"channels":{"c":{}},"files":{}}"#).unwrap();
        assert_eq!(
            serde_json::to_value(written(&m)).unwrap(),
            json!({ "operations": { "q": { "kind": "query", "role": "viewer", "ephemeral": false } }, "channels": { "c": { "read": "viewer", "signedIn": false } },
                    "triggers": [], "kind": "app", "files": { "page": false, "graph": false }, "immutable": [] }),
            "each default said"
        );
    }

    #[test]
    fn todays_manifests_parse_as_they_did() {
        let was: Map<String, Value> = serde_json::from_str(include_str!("../tests/fixtures/manifest-golden.json")).unwrap();
        let now = now();
        assert_eq!(now.keys().collect::<Vec<_>>(), was.keys().collect::<Vec<_>>(), "the same cases");
        let cases: Map<String, Value> = serde_json::from_str(include_str!("../tests/fixtures/manifest-golden-cases.json")).unwrap();
        for name in LOOSENED {
            assert!(was[name].get("refused").is_some() && now[name].get("refused").is_none(), "{name}: master refused it, and it is taken now: {}", now[name]);
            let without = match name.strip_prefix("stored inbox ") {
                Some(stored) => InboxDecl::from_stored(&without_nulls(serde_json::from_str(stored).unwrap()).to_string()).map(|i| Value::String(i.stored())),
                None => parse(without_nulls(serde_json::from_str(cases[name].as_str().unwrap()).unwrap()).to_string().as_bytes()).map(|m| resolved(&m)),
            };
            assert_eq!(now[name], answer(without), "{name}: taken as if its null were left out");
        }
        let differ: Vec<String> = now
            .iter()
            .filter(|(name, _)| !LOOSENED.contains(&name.as_str()))
            .filter(|(name, v)| refusals_as_refusals(v) != refusals_as_refusals(&was[name.as_str()]))
            .map(|(name, v)| format!("{name}:\n  was {}\n  now {v}", was[name.as_str()]))
            .collect();
        assert!(differ.is_empty(), "{} of {} cases parse otherwise:\n{}", differ.len(), now.len(), differ.join("\n"));
        let taken = now.values().filter(|v| v.get("refused").is_none()).count();
        assert!(taken > 100 && now.len() - taken > 100, "both sides are covered ({taken} taken of {})", now.len());
    }
}
