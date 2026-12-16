//! A fake fragment API for the bridge's tests, in process: the routes the
//! bridge calls (src/api.rs), with the platform's semantics where the bridge
//! depends on them: channels with seq, idempotent posts by id (409 for
//! another body), wake subscriptions and the notices they send (the
//! cell's `outbox_record` rule), members, `GET /api/computer`, the
//! keepalive and notices sockets, blobs, and a fragment's files. `__live`
//! too (drafts fanned out on it, paging from a cursor), which a bridge
//! before notices followed by: counted, so a test says none opens. Levers
//! drop every socket (a deploy), take the API down, fail posts, fail reads
//! of the computer and of an agent's list, and break a fragment's channels.
//!
//! A request acts as the agent its `x-fragment-agent` names (the intercept's
//! job, faked): one not assigned to the computer is refused. Each agent has
//! a key (`key` in its view) that signs its door's tickets (`Fake::ticket`,
//! as its owner's Settings get one); `POST /api/computer/door` redeems a
//! link's, and a relayed record is taken only signed by the door key it
//! registered, as the platform's rule is (fragment_core::door).

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use hyper::body::Incoming;
use hyper::{Method, Request, Response, StatusCode};
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;

use fragment_bridge::net::{self, Body};

#[derive(Debug, Clone)]
pub struct Member {
    pub principal: String,
    pub role: String,
    pub kind: String,
    pub added_at: i64,
    /// On a connector bound as this agent's door, the door, as the
    /// platform's list says it on the bound agent's row.
    pub door: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Chan {
    pub post: Option<String>,
    pub records: Vec<Value>,
    pub ids: HashMap<String, (u64, Value)>,
}

#[derive(Debug, Clone, Default)]
pub struct Frag {
    /// What it is (`chat`, `agent`, `skills`, …), as its list says.
    pub kind: String,
    /// Its title, as its list says (an agent fragment's: its label,
    /// capitalized, as the shell titles one by the agent's name).
    pub title: String,
    pub members: Vec<Member>,
    pub channels: BTreeMap<String, Chan>,
    pub subscriptions: Vec<Value>,
    pub blobs: HashMap<String, (String, Bytes)>,
    pub files: BTreeMap<String, Bytes>,
    pub commits: Vec<Value>,
    /// Read by anyone signed in, as a public chat is: a non-member's reads
    /// answer, anything else it asks (a wake subscription among them) is
    /// refused 403, and its listing names it not.
    pub public: bool,
}

struct LiveSock {
    id: u64,
    fragment: String,
    principal: String,
    tx: mpsc::UnboundedSender<Message>,
    live: Vec<String>,
}

#[derive(Default)]
pub struct World {
    pub computer: Value,
    pub fragments: BTreeMap<String, Frag>,
    pub names: BTreeMap<String, String>,
    /// Drafts as they came: (fragment, principal, turn, text).
    pub drafts: Vec<(String, String, String, Option<String>)>,
    /// Keepalive sockets open now, and each open (true) and close (false).
    pub keepalive_open: u32,
    pub keepalive_log: Vec<bool>,
    /// Notices sockets open now (one at most: a new one closes the one
    /// before, as the platform's does), and how many opened in all.
    pub notices_open: u32,
    pub notices_opens: u32,
    /// While set, `GET /api/computer/notices` is not a route, as on a
    /// platform before it (401: it names no agent).
    pub refuse_notices: bool,
    /// Each read of a page of records as the bridge catches a channel up
    /// (`CATCHUP_PAGE_RECORDS`): the agent's identity, the fragment, the
    /// channel; and where in it the notices socket open now opened.
    pub reads: Vec<(String, String, String)>,
    reads_at_open: usize,
    /// Each notice sent: the agent's identity, the fragment, the channel,
    /// the seq.
    pub notices_sent: Vec<(String, String, String, u64)>,
    /// `{"type":"computer"}` frames sent (`view_changed`).
    pub views_told: u32,
    /// While set, the notices socket says nothing of the view, as it opens
    /// or as it changes: a cell before the view's notices (a rollback).
    pub notices_say_no_view: bool,
    /// The next this many reads of the view say `partial`, as one the
    /// platform served while its owner's Vault did not answer.
    pub partial_views: u32,
    /// The next this many catch-up reads of each fragment named here
    /// answer 503.
    pub fail_reads_of: BTreeMap<String, u32>,
    /// Each listing of an agent's fragments (`GET /api/fragments`) is
    /// answered this much later: a slow platform.
    pub list_delay_ms: u64,
    /// Each look at a fragment's channels (`GET …/channels`) is answered
    /// this much later: a slow platform.
    pub channels_delay_ms: u64,
    /// Catch-up reads of each fragment named here wait until it is let go
    /// (removed): a read under way while notices come.
    pub hold_reads_of: BTreeSet<String>,
    /// Catch-up reads waiting at `hold_reads_of` now.
    pub reads_held: u32,
    /// Listings of each fragment's files (`GET …/files`) named here wait
    /// until it is let go (removed): a start whose read of one agent's
    /// files is slow.
    pub hold_files_of: BTreeSet<String>,
    /// Listings waiting at `hold_files_of` now.
    pub files_held: u32,
    /// `__live` sockets asked for (a bridge before notices).
    pub live_opens: u32,
    /// Every request, as `METHOD path`.
    pub calls: Vec<String>,
    /// Every request as an agent: `METHOD path`, its query, the agent it
    /// names, and whether it carried an authorization of its own (the
    /// intercept signs; the guest never does).
    pub requests: Vec<(String, String, Option<String>, bool)>,
    /// Records and drafts in the order they happened: `record <fragment>
    /// <channel> <seq>`, `draft <fragment> <turn> text|null`.
    pub log: Vec<String>,
    /// While down every request is 503 and every upgrade refused.
    pub down: bool,
    /// Each blob read answers this late (a slow download).
    pub blob_get_delay_ms: u64,
    pub fail_posts: u32,
    /// A blob upload past this many bytes is refused 413, as a computer's
    /// egress that reads a body whole refuses one past 32 MiB.
    pub blob_put_max: Option<usize>,
    /// The next posts on this channel (any fragment's) that would append a
    /// record: refused 503 before it is appended (`false`), or appended
    /// and answered 503, the answer lost (`true`). A retry of one appended
    /// is a replay, as ever.
    pub fail_channel: Option<(String, u32, bool)>,
    /// The next this many `GET /api/computer` and `GET /api/fragments`
    /// answer 503, as a platform that failed one read does.
    pub fail_computer_reads: u32,
    pub fail_lists: u32,
    /// The next this many reads of any fragment's members answer 503.
    pub fail_members: u32,
    /// The next this many reads of each fragment's members named here
    /// answer 503.
    pub fail_members_of: BTreeMap<String, u32>,
    /// The next this many reads of any agent's `agent.json` answer 503.
    pub fail_agent_json: u32,
    /// The next this many listings of a fragment's files (`GET files`),
    /// by fragment, answer 503.
    pub fail_files: BTreeMap<String, u32>,
    /// The next this many reads of a page of 100 records (a note's, or a
    /// late card answer's) answer 503, as a deploying platform does.
    pub fail_history_reads: u32,
    /// While set, every post of a card's closure (`turn.prompt.closed`)
    /// answers 503, as a deploying platform does; counted.
    pub fail_closures: bool,
    pub refused_closures: u32,
    /// Fragments whose `GET …/channels` answers 500, every time.
    pub broken: Vec<String>,
    /// The next this many asks of a channel's `held` answer 503.
    pub fail_held: u32,
    /// The next this many tries of relayed posts on this channel, a replay
    /// or another body under one's id among them: appended once and
    /// answered 503, as a platform that took a message and went down
    /// before its poster heard, past its every try.
    pub lose_relayed: Option<(String, u32)>,
    /// Each post to a `work` channel (a claim, among others) is answered
    /// this much later: a claim held in flight.
    pub work_post_delay_ms: u64,
    /// Each read of a fragment's names (`__people`) is answered this much
    /// later: a slow platform.
    pub people_delay_ms: u64,
    /// Each read of a page of `RECAP_PAGE_RECORDS` records (a recap's read
    /// of its chat) is answered this much later.
    pub recap_page_delay_ms: u64,
    /// Each post to a `chat` channel (a reply, among others) is answered
    /// this much later: a fragment's lane of posts held.
    pub chat_post_delay_ms: u64,
    /// Every call is answered at least this much later: the platform's
    /// hop from a computer, which the fake on this host otherwise hides.
    pub hop_ms: u64,
    /// Notices sent while no notices socket was open, said as the next
    /// opens, after its `computer`, one per chat (the cell's `Unheard`).
    unheard: Vec<((String, String, String), String)>,
    /// While set, those are dropped, as a cell before it did.
    pub drop_unheard: bool,
    /// Records per `__live` page (the platform's is 1000).
    pub page: usize,
    /// Each agent's door, by its fragment: the nonce of the link ticket its
    /// owner was given last, and the door key its computer registered.
    pub door_tickets: BTreeMap<String, String>,
    /// The XFTP relay, as the platform's (`GET /api/computer/relay`): each
    /// host it carries on 443 and the local address it stands for; any
    /// other is 403. Each relay's `host up down` once it closes.
    pub relay_to: BTreeMap<String, std::net::SocketAddr>,
    pub relayed: Vec<String>,
    /// Bytes every relay carried so far, up (from the computer) and down,
    /// as they pass: a relay the core keeps open is counted too.
    pub relay_up: u64,
    pub relay_down: u64,
    /// `GET /api/computer` reads that said the image does SimpleX
    /// (`?simplex=1`), and those that did not.
    pub simplex_said: u32,
    pub simplex_unsaid: u32,
    pub doors: BTreeMap<String, String>,
    /// Each move's stage the platform answers (`GET /api/migrations/stages/
    /// {stage}/zip`, by ranges): the agent it is bound to, and its zip. A
    /// stage not here is not importing (409), another agent's is 403.
    pub stages: BTreeMap<String, (String, Bytes)>,
    /// Range reads of stages, as they came: (stage, from, to).
    pub stage_reads: Vec<(String, u64, u64)>,
    /// Each stage read answers this late (a slow platform).
    pub stage_read_ms: u64,
    /// The stage its import ends the moment a turn is claimed on any
    /// chat's `work` (an agent saying `done` as it gets its routine): its
    /// reads refused from then on, as the platform's are after `done`.
    pub done_on_claim: Option<String>,
    /// The fragments an agent made for its owner (`POST /api/fragments?for=`),
    /// by name, in order.
    pub made: Vec<String>,
    /// While set, making one is 503, as a platform that refused it for now.
    pub refuse_makes: bool,
    live: Vec<LiveSock>,
    keepalives: Vec<(u64, mpsc::UnboundedSender<Message>)>,
    /// Keepalives whose platform side a deploy cut (`cut_keepalives`):
    /// counted closed, their sockets left open and silent.
    keepalives_cut: Vec<(u64, mpsc::UnboundedSender<Message>)>,
    notices: Vec<(u64, mpsc::UnboundedSender<Message>)>,
    /// Notices sockets whose platform side a deploy cut (`cut_notices`):
    /// told nothing, answering nothing.
    notices_cut: Vec<(u64, mpsc::UnboundedSender<Message>)>,
    next_sock: u64,
    clock: i64,
}

impl World {
    fn agent_identity(&self, agent: &str) -> Option<String> {
        self.computer["agents"].as_array()?.iter().find(|a| a["fragment"] == agent).and_then(|a| a["identity"].as_str()).map(str::to_string)
    }

    fn agent_owner(&self, agent: &str) -> Option<String> {
        self.computer["agents"].as_array()?.iter().find(|a| a["fragment"] == agent).and_then(|a| a["owner"].as_str()).map(str::to_string)
    }

    /// The role `me` holds in `f`, acting for `person` when it names one: its
    /// own membership, else that person's, held at most at editor (the
    /// platform's cap for an agent acting for someone).
    fn role_in(f: &Frag, me: &str, person: Option<&str>) -> Option<String> {
        let own = f.members.iter().find(|m| m.principal == me).map(|m| m.role.clone());
        own.or_else(|| person.and_then(|p| f.members.iter().find(|m| m.principal == p)).map(|_| "editor".to_string()))
    }

    fn now(&mut self) -> i64 {
        // A clock that always moves, so `at` orders records.
        let wall = i64::try_from(fragment_bridge::log::now_ms()).expect("ms");
        self.clock = (self.clock + 1).max(wall);
        self.clock
    }

    /// Appends a record and sends it to every socket live on its channel.
    pub fn append(&mut self, fragment: &str, channel: &str, principal: &str, body: Value) -> Value {
        self.append_aged(fragment, channel, principal, body, 0)
    }

    /// `append`, its time `ago_ms` before now: a message that waited (an
    /// outage's backlog).
    pub fn append_aged(&mut self, fragment: &str, channel: &str, principal: &str, body: Value, ago_ms: i64) -> Value {
        self.append_by(fragment, channel, principal, None, body, ago_ms)
    }

    /// `append_aged`, stamped as the platform stamps who wrote it
    /// (`author`: docs/chat-records.md, "Who wrote a record").
    pub fn append_by(&mut self, fragment: &str, channel: &str, principal: &str, author: Option<&str>, body: Value, ago_ms: i64) -> Value {
        let at = self.now() - ago_ms;
        let f = self.fragments.get_mut(fragment).expect("a fragment of the fake");
        let c = f.channels.get_mut(channel).expect("a channel of the fragment");
        let seq = c.records.len() as u64 + 1;
        let mut record = json!({ "channel": channel, "seq": seq, "at": at, "principal": principal, "kind": "message", "body": body });
        if let Some(author) = author {
            record["author"] = json!(author);
        }
        c.records.push(record.clone());
        self.log.push(format!("record {fragment} {channel} {seq}"));
        let mut frame = record.clone();
        frame["type"] = json!("record");
        for s in self.live.iter().filter(|s| s.fragment == fragment && s.live.iter().any(|l| l == channel)) {
            let _ = s.tx.send(Message::text(frame.to_string()));
        }
        // each wake subscription to it tells the computer, as the cell's
        // `outbox_record` does, but a subscriber's own words: not those on
        // its `tasks`, nor those its door relays
        let relayed = record["body"].get("relayed").is_some();
        let subs: Vec<String> = f.subscriptions.iter().filter(|s| s["channel"] == channel && s["wake"] == json!(true)).filter_map(|s| s["principal"].as_str()).filter(|p| *p != principal || channel == "tasks" || relayed).map(str::to_string).collect();
        for agent in subs {
            let notice = json!({ "type": "posted", "agent": agent, "fragment": fragment, "channel": channel, "seq": seq });
            for (_, tx) in &self.notices {
                let _ = tx.send(Message::text(notice.to_string()));
            }
            if self.notices.is_empty() && !self.drop_unheard {
                let chat = (agent.clone(), fragment.to_string(), channel.to_string());
                self.unheard.retain(|(c, _)| *c != chat);
                self.unheard.push((chat, notice.to_string()));
            }
            self.notices_sent.push((agent, fragment.to_string(), channel.to_string(), seq));
        }
        record
    }

    /// The computer's view changed (an agent assigned or unassigned, its
    /// seat, an agent's `agent.json`): each notices socket open is told so,
    /// as the cell's Computer tells its guest (`view_changed`); counted.
    pub fn view_changed(&mut self) {
        if self.notices_say_no_view {
            return;
        }
        for (_, tx) in &self.notices {
            let _ = tx.send(Message::text(json!({ "type": "computer" }).to_string()));
        }
        self.views_told += 1;
    }

    /// Writes `path` of `fragment`, as a commit lands: an `agent.json` of
    /// an agent the computer runs changes its view (`view_changed`), as the
    /// cell's agent fragment tells its computer.
    pub fn put_file(&mut self, fragment: &str, path: &str, bytes: Bytes) {
        self.fragments.get_mut(fragment).expect("a fragment").files.insert(path.to_string(), bytes);
        let runs = self.computer["agents"].as_array().is_some_and(|l| l.iter().any(|a| a["fragment"] == fragment));
        if path == "agent.json" && runs {
            self.view_changed();
        }
    }

    pub fn records(&self, fragment: &str, channel: &str) -> Vec<Value> {
        self.fragments.get(fragment).and_then(|f| f.channels.get(channel)).map(|c| c.records.clone()).unwrap_or_default()
    }

    /// The bodies on a channel whose `kind` is `kind` (`"reply"`: a body
    /// with a `turn` and no kind).
    pub fn bodies(&self, fragment: &str, channel: &str, kind: &str) -> Vec<Value> {
        self.records(fragment, channel)
            .into_iter()
            .map(|r| r["body"].clone())
            .filter(|b| match kind {
                "reply" => b.get("kind").is_none() && b.get("turn").is_some(),
                k => b["kind"] == k,
            })
            .collect()
    }

    /// The channels the bridge follows now: those it read, each once at
    /// least, since the notices socket open now opened (none while none is).
    pub fn follows(&self) -> usize {
        if self.notices_open == 0 {
            return 0;
        }
        self.reads[self.reads_at_open..].iter().collect::<std::collections::BTreeSet<_>>().len()
    }

    /// `follows`, or an older bridge's `__live` sockets open now: an older
    /// image's, which follows by them.
    pub fn followed_either(&self) -> usize {
        self.follows().max(self.live.len())
    }

    /// How many times the bridge read `fragment`'s `channel` to catch it up.
    pub fn reads_of(&self, fragment: &str, channel: &str) -> usize {
        self.reads.iter().filter(|(_, f, c)| f == fragment && c == channel).count()
    }
}

pub struct Fake {
    pub addr: SocketAddr,
    pub world: Arc<Mutex<World>>,
    stop: watch::Sender<bool>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
    }
}

/// An agent's own fragment: its owner paul, the agent an editor of it,
/// and its `tasks`.
fn agent_fragment(identity: &str) -> Frag {
    let label = identity.trim_start_matches("npub1");
    let title = label.get(..1).map(|c| c.to_uppercase() + &label[1..]).unwrap_or_default();
    let mut f = Frag { kind: "agent".into(), title, ..Frag::default() };
    f.members.push(Member { principal: "npub1paul".into(), role: "owner".into(), kind: "person".into(), added_at: 1, door: None });
    f.members.push(Member { principal: identity.into(), role: "editor".into(), kind: "agent".into(), added_at: 2, door: None });
    f.channels.insert("tasks".into(), Chan { post: Some("editor".into()), ..Chan::default() });
    f
}

/// A person, by name: `npub1<name>`, an npub in shape.
pub fn person(name: &str) -> String {
    format!("npub1{name}")
}

/// The key agent `label`'s fragment signs as: its secret is the SHA-256 of
/// its label (a test's; the platform's are its own).
pub fn agent_key(label: &str) -> k256::schnorr::SigningKey {
    let secret = <sha2::Sha256 as sha2::Digest>::digest(format!("fake agent {label}").as_bytes());
    k256::schnorr::SigningKey::from_bytes(&secret).expect("a key")
}

/// Agent `label` as the computer's view names it.
fn agent_view(label: &str) -> Value {
    let key = fragment_bridge::records::hex(&agent_key(label).verifying_key().to_bytes());
    json!({ "fragment": format!("{label}--k3x9"), "identity": format!("npub1{label}"), "name": label, "owner": "npub1paul", "key": key })
}

impl Fake {
    /// A fake with `agents` (`label`s: `<label>-k3x9`, `npub1<label>`, owned by
    /// paul) on one computer, listening on `bind` (`127.0.0.1:0` for tests;
    /// `0.0.0.0:0` for a container to reach).
    pub async fn start(bind: &str, agents: &[&str]) -> Fake {
        let agents: Vec<Value> = agents.iter().map(|l| agent_view(l)).collect();
        let mut world = World { computer: json!({ "computer": "computer:00aa", "owner": "npub1paul", "image": "test", "agents": agents, "models": super::model::ids() }), page: 1000, ..World::default() };
        world.names.insert("npub1paul".into(), "paul".into());
        world.names.insert("npub1skyler".into(), "skyler".into());
        for a in world.computer["agents"].as_array().cloned().unwrap_or_default() {
            world.fragments.insert(a["fragment"].as_str().unwrap().to_string(), agent_fragment(a["identity"].as_str().unwrap()));
        }
        let world = Arc::new(Mutex::new(world));
        let listener = tokio::net::TcpListener::bind(bind).await.expect("the fake listens");
        let addr = listener.local_addr().expect("an address");
        let (stop, stop_rx) = watch::channel(false);
        let w = world.clone();
        let handler = move |req: Request<Incoming>, _peer: SocketAddr| {
            let w = w.clone();
            async move { handle(req, w).await }
        };
        tokio::spawn(net::serve(listener, handler, stop_rx));
        Fake { addr, world, stop }
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn with<T>(&self, f: impl FnOnce(&mut World) -> T) -> T {
        f(&mut self.world.lock().expect("the world"))
    }

    /// A ticket for `act` (`link`, `unlink`, `adopt`) on agent `label`, as its
    /// owner's Settings get one: signed by the agent's key, for this
    /// computer, for ten minutes. A link's is the one a door key redeems
    /// next; an unlink's closes the agent's door at once.
    pub fn ticket(&self, label: &str, act: &str) -> Value {
        use fragment_bridge::simplex::door::Ticket;
        let agent = format!("{label}--k3x9");
        let now = i64::try_from(fragment_bridge::log::now_ms()).expect("ms");
        let n = self.with(|w| w.now());
        let nonce = fragment_bridge::records::hex(&<sha2::Sha256 as sha2::Digest>::digest(format!("{agent} {act} {n}").as_bytes()))[..32].to_string();
        let mut t = Ticket { door: "simplex".into(), act: act.into(), agent: agent.clone(), computer: "computer:00aa".into(), nonce: nonce.clone(), exp: now + 600_000, sig: String::new() };
        let sig = agent_key(label).sign_raw(&t.digest(), &[0u8; 32]).expect("signed");
        t.sig = fragment_bridge::records::hex(&sig.to_bytes());
        self.with(|w| {
            // a way back opens it again, as a link does
            if act == "link" || act == "adopt" || act == "back" {
                w.door_tickets.insert(agent, nonce);
            } else if act != "handover" {
                // a handover leaves it open: the platform closes it once the
                // door holds the link
                w.door_tickets.remove(&agent);
                w.doors.remove(&agent);
            }
        });
        serde_json::to_value(t).expect("a ticket")
    }

    /// A chat `<label>-k3x9` with paul and `agents` (labels, in the order
    /// added: the first is the lead).
    pub fn chat(&self, label: &str, agents: &[&str]) -> String {
        self.chat_named(&format!("{label}--k3x9"), agents)
    }

    /// A chat named `name` in full, with paul and `agents`, as `chat`.
    pub fn chat_named(&self, name: &str, agents: &[&str]) -> String {
        let name = name.to_string();
        self.with(|w| {
            let mut f = Frag { kind: "chat".into(), ..Frag::default() };
            f.members.push(Member { principal: "npub1paul".into(), role: "owner".into(), kind: "person".into(), added_at: 1, door: None });
            for (i, a) in agents.iter().enumerate() {
                f.members.push(Member { principal: format!("npub1{a}"), role: "editor".into(), kind: "agent".into(), added_at: 10 + i as i64, door: None });
            }
            f.channels.insert("chat".into(), Chan { post: Some("viewer".into()), ..Chan::default() });
            f.channels.insert("work".into(), Chan { post: Some("editor".into()), ..Chan::default() });
            w.fragments.insert(name.clone(), f);
        });
        name
    }

    /// A connector `<label>--k3x9` of paul's, bound as agent `agent`'s
    /// `door` door, as the platform binds one (docs/api.md, "An agent's
    /// doors"): the agent a viewer of its chat, which takes its posts on
    /// `chat` and `work`, its row of the members saying the door (`None`:
    /// as a platform before it says nothing). Its own key, which its
    /// records relaying paul are by, is none of its members: say,
    /// `npub1<label>`.
    pub fn connector(&self, label: &str, agent: &str, door: Option<&str>) -> String {
        let name = format!("{label}--k3x9");
        self.with(|w| {
            let at = w.now();
            let mut f = Frag { kind: "chat".into(), ..Frag::default() };
            f.members.push(Member { principal: "npub1paul".into(), role: "owner".into(), kind: "person".into(), added_at: 1, door: None });
            f.members.push(Member { principal: format!("npub1{agent}"), role: "viewer".into(), kind: "agent".into(), added_at: at, door: door.map(str::to_string) });
            f.channels.insert("chat".into(), Chan { post: Some("viewer".into()), ..Chan::default() });
            f.channels.insert("work".into(), Chan { post: Some("viewer".into()), ..Chan::default() });
            w.fragments.insert(name.clone(), f);
        });
        name
    }

    /// paul's skills fragment `<label>-k3x9` (the blessed `skills`
    /// template's: its agents reach it acting for paul), holding `files`.
    pub fn skills(&self, label: &str, files: &[(&str, &str)]) -> String {
        let name = format!("{label}--k3x9");
        self.with(|w| {
            let mut f = Frag { kind: "skills".into(), ..Frag::default() };
            f.members.push(Member { principal: "npub1paul".into(), role: "owner".into(), kind: "person".into(), added_at: 1, door: None });
            for (path, text) in files {
                f.files.insert(path.to_string(), Bytes::from(text.to_string()));
            }
            w.fragments.insert(name.clone(), f);
        });
        name
    }

    /// Assigns the agent `label` to the computer while it runs (its
    /// fragment `<label>-k3x9`, identity `npub1<label>`), as its owner's
    /// `PUT /api/computers/{id}/agents/{fragment}` does.
    pub fn add_agent(&self, label: &str) {
        self.with(|w| {
            let (fragment, identity) = (format!("{label}--k3x9"), format!("npub1{label}"));
            w.fragments.insert(fragment, agent_fragment(&identity));
            w.computer["agents"].as_array_mut().expect("the computer's agents").push(agent_view(label));
            w.view_changed();
        });
    }

    /// `add_agent`, its `agent.json` already `agent_json` when the computer
    /// lists it: its runtime is read with it, never before it.
    pub fn add_agent_with(&self, label: &str, agent_json: &str) {
        self.with(|w| {
            let (fragment, identity) = (format!("{label}--k3x9"), format!("npub1{label}"));
            let mut f = agent_fragment(&identity);
            f.files.insert("agent.json".into(), bytes::Bytes::from(agent_json.to_string()));
            w.fragments.insert(fragment, f);
            w.computer["agents"].as_array_mut().expect("the computer's agents").push(agent_view(label));
            w.view_changed();
        });
    }

    /// Unassigns the agent `label` from the computer.
    pub fn remove_agent(&self, label: &str) {
        let fragment = format!("{label}--k3x9");
        self.with(|w| {
            w.computer["agents"].as_array_mut().expect("the computer's agents").retain(|a| a["fragment"] != fragment.as_str());
            w.view_changed();
        });
    }

    /// Adds the agent `label` to `fragment` as an editor, and posts `joined`
    /// on its own `tasks`, as the platform does for an agent added to a
    /// fragment (docs/computers.md).
    pub fn join(&self, fragment: &str, label: &str) {
        self.with(|w| {
            let at = w.now();
            w.fragments.get_mut(fragment).expect("a fragment").members.push(Member { principal: format!("npub1{label}"), role: "editor".into(), kind: "agent".into(), added_at: at, door: None });
            w.append(&format!("{label}--k3x9"), "tasks", "npub1paul", json!({ "kind": "joined", "fragment": fragment }));
        });
    }

    pub fn add_member(&self, fragment: &str, principal: &str, role: &str) {
        self.with(|w| {
            let at = w.now();
            w.fragments.get_mut(fragment).expect("a fragment").members.push(Member { principal: principal.into(), role: role.into(), kind: "person".into(), added_at: at, door: None });
        });
    }

    /// `principal` says `body` in `fragment`'s `chat`.
    pub fn say(&self, fragment: &str, principal: &str, body: Value) -> Value {
        self.with(|w| w.append(fragment, "chat", principal, body))
    }

    /// `say`, as an open hosted door's own release code publishes it: the
    /// platform stamps it the door's (`author: door`).
    pub fn say_as_door(&self, fragment: &str, principal: &str, body: Value) -> Value {
        self.with(|w| w.append_by(fragment, "chat", principal, Some("door"), body, 0))
    }

    /// `say`, as said `ago` before now: one that waited.
    pub fn say_aged(&self, fragment: &str, principal: &str, body: Value, ago: std::time::Duration) -> Value {
        let ago = i64::try_from(ago.as_millis()).expect("an age");
        self.with(|w| w.append_aged(fragment, "chat", principal, body, ago))
    }

    /// Closes every live, keepalive and notices socket, as a deploy does.
    pub fn drop_sockets(&self) {
        self.with(|w| {
            for s in w.live.drain(..) {
                let _ = s.tx.send(Message::Close(None));
            }
            for (_, k) in w.keepalives.drain(..) {
                let _ = k.send(Message::Close(None));
            }
            for (_, n) in w.notices.drain(..) {
                let _ = n.send(Message::Close(None));
            }
        });
    }

    /// Cuts the platform's side of the notices socket as a deploy does, with
    /// no close reaching the bridge: it is told nothing from then on, and
    /// answers nothing, not even a ping.
    pub fn cut_notices(&self) {
        self.with(|w| {
            let cut = std::mem::take(&mut w.notices);
            w.notices_open -= cut.len() as u32;
            w.notices_cut.extend(cut);
        });
    }

    /// Cuts the platform's side of every keepalive as a deploy does, with no
    /// close reaching the bridge (#557): each is counted closed here, and its
    /// socket stays open, answering nothing, not even a ping.
    pub fn cut_keepalives(&self) {
        self.with(|w| {
            for cut in std::mem::take(&mut w.keepalives) {
                w.keepalives_cut.push(cut);
                w.keepalive_open -= 1;
                w.keepalive_log.push(false);
            }
        });
    }

    /// Polls until `cond` holds, or panics naming `what` after `ms`.
    pub async fn until(&self, ms: u64, what: &str, cond: impl Fn(&World) -> bool) {
        let started = Instant::now();
        // bounded by `ms`
        loop {
            if cond(&self.world.lock().expect("the world")) {
                return;
            }
            if started.elapsed() > Duration::from_millis(ms) {
                let w = self.world.lock().expect("the world");
                let dump: Vec<String> = w.fragments.iter().flat_map(|(n, f)| f.channels.iter().map(move |(c, ch)| format!("{n}/{c}: {}", Value::Array(ch.records.iter().map(|r| r["body"].clone()).collect())))).collect();
                panic!("waited {ms} ms for {what}; the fake holds:\n{}\ndrafts: {:?}\nkeepalive: {:?}", dump.join("\n"), w.drafts, w.keepalive_log);
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }
}

fn answer(status: StatusCode, v: Value) -> Response<Body> {
    net::json_answer(status, &v)
}

fn refuse(status: StatusCode, message: &str) -> Response<Body> {
    let error = match status.as_u16() {
        401 => "unauthenticated",
        403 => "forbidden",
        404 => "not_found",
        409 => "conflict",
        429 => "rate_limited",
        _ => "unavailable",
    };
    net::refusal(status, error, message)
}

fn query(q: &str, key: &str) -> Vec<String> {
    q.split('&').filter_map(|kv| kv.split_once('=')).filter(|(k, _)| *k == key).map(|(_, v)| decode(v)).collect()
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(x) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(x);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn handle(mut req: Request<Incoming>, world: Arc<Mutex<World>>) -> Response<Body> {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let q = req.uri().query().unwrap_or("").to_string();
    let agent = req.headers().get("x-fragment-agent").and_then(|v| v.to_str().ok()).map(str::to_string);
    let delay_ms = {
        let mut w = world.lock().expect("the world");
        w.calls.push(format!("{method} {path}"));
        if w.down {
            return refuse(StatusCode::SERVICE_UNAVAILABLE, "the fake is down");
        }
        w.hop_ms
            + match method {
                Method::POST if path.ends_with("/channels/work") => w.work_post_delay_ms,
                Method::POST if path.ends_with("/channels/chat") => w.chat_post_delay_ms,
                Method::GET if path.ends_with("/__people") => w.people_delay_ms,
                Method::GET if path.contains("/blobs/") => w.blob_get_delay_ms,
                Method::GET if path.contains("/channels/") && query(&q, "limit") == [fragment_bridge::limits::RECAP_PAGE_RECORDS.to_string()] => w.recap_page_delay_ms,
                Method::GET if path == "/api/fragments" => w.list_delay_ms,
                Method::GET if path.ends_with("/channels") => w.channels_delay_ms,
                _ => 0,
            }
    };
    if delay_ms > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
    }
    if method == Method::GET && path.contains("/channels/") && query(&q, "limit") == [fragment_bridge::limits::CATCHUP_PAGE_RECORDS.to_string()] {
        let held = |w: &World| w.hold_reads_of.iter().any(|f| path.starts_with(&format!("/api/f/{f}/")));
        let waits = {
            let mut w = world.lock().expect("the world");
            let waits = held(&w);
            w.reads_held += u32::from(waits);
            waits
        };
        // bounded by the test, which lets each held fragment go
        while held(&world.lock().expect("the world")) {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        world.lock().expect("the world").reads_held -= u32::from(waits);
    }
    if method == Method::GET {
        let held = |w: &World| w.hold_files_of.iter().any(|f| path == format!("/api/f/{f}/files"));
        let waits = {
            let mut w = world.lock().expect("the world");
            let waits = held(&w);
            w.files_held += u32::from(waits);
            waits
        };
        // bounded by the test, which lets each held fragment go
        while held(&world.lock().expect("the world")) {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        world.lock().expect("the world").files_held -= u32::from(waits);
    }
    let parts: Vec<String> = path.trim_start_matches('/').split('/').map(str::to_string).collect();
    let p: Vec<&str> = parts.iter().map(String::as_str).collect();

    // The computer's own routes take no agent.
    match (method.clone(), p.as_slice()) {
        (Method::GET, ["api", "computer"]) => {
            let mut w = world.lock().unwrap();
            if query(&q, "simplex") == ["1"] {
                w.simplex_said += 1;
            } else {
                w.simplex_unsaid += 1;
            }
            if w.fail_computer_reads > 0 {
                w.fail_computer_reads -= 1;
                return refuse(StatusCode::SERVICE_UNAVAILABLE, "a failed read, as asked");
            }
            let mut view = w.computer.clone();
            if w.partial_views > 0 {
                w.partial_views -= 1;
                view["partial"] = json!(true);
            }
            return answer(StatusCode::OK, view);
        }
        (Method::POST, ["api", "computer", "door"]) => {
            let body = req.into_body().collect().await.map(|b| b.to_bytes()).unwrap_or_default();
            let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let (agent, nonce, key) = (v["agent"].as_str().unwrap_or(""), v["nonce"].as_str().unwrap_or(""), v["key"].as_str().unwrap_or(""));
            let mut w = world.lock().unwrap();
            if v["door"] != "simplex" || key.len() != 64 || w.door_tickets.get(agent).map(String::as_str) != Some(nonce) || nonce.is_empty() {
                return refuse(StatusCode::FORBIDDEN, "that ticket is not the link its owner started last");
            }
            w.door_tickets.remove(agent);
            w.doors.insert(agent.to_string(), key.to_string());
            return answer(StatusCode::OK, json!({ "door": "simplex", "key": key }));
        }
        (Method::GET, ["api", "migrations", "stages", stage, "zip"]) => {
            let range = req.headers().get("range").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("bytes=")?.split_once('-')).and_then(|(a, b)| Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?)));
            let late = world.lock().unwrap().stage_read_ms;
            tokio::time::sleep(std::time::Duration::from_millis(late)).await;
            let mut w = world.lock().unwrap();
            let Some((bound, zip)) = w.stages.get(*stage).cloned() else { return refuse(StatusCode::CONFLICT, "that stage is not importing") };
            if agent.as_deref() != Some(bound.as_str()) {
                return refuse(StatusCode::FORBIDDEN, "only the agent the move is bound to reads its stage");
            }
            let Some((from, to)) = range.filter(|(a, b)| a <= b && (*b as usize) < zip.len()) else { return net::respond(StatusCode::OK, "application/zip", zip) };
            w.stage_reads.push((stage.to_string(), from, to));
            let mut r = net::respond(StatusCode::PARTIAL_CONTENT, "application/zip", zip.slice(from as usize..=to as usize));
            r.headers_mut().insert("content-range", format!("bytes {from}-{to}/{}", zip.len()).parse().unwrap());
            return r;
        }
        (Method::GET, ["api", "computer", "relay"]) => {
            let host = query(&q, "host").into_iter().next().unwrap_or_default();
            let to = {
                let w = world.lock().unwrap();
                w.relay_to.get(&host).copied().filter(|_| query(&q, "port") == ["443"])
            };
            let Some(to) = to else { return refuse(StatusCode::FORBIDDEN, "not relayed") };
            let Some((response, socket)) = net::accept_ws(&mut req) else { return refuse(StatusCode::BAD_REQUEST, "a socket") };
            let world = world.clone();
            tokio::spawn(async move {
                let Some(ws) = socket.await else { return };
                let Ok(mut tcp) = tokio::net::TcpStream::connect(to).await else { return };
                let (mut rd, mut wr) = tcp.split();
                let (mut sink, mut stream) = ws.split();
                let mut buf = vec![0u8; 16 * 1024];
                let (mut up, mut down) = (0usize, 0usize);
                loop {
                    tokio::select! {
                        n = tokio::io::AsyncReadExt::read(&mut rd, &mut buf) => match n {
                            Ok(0) | Err(_) => { let _ = sink.send(Message::Close(None)).await; break; }
                            Ok(n) => { down += n; world.lock().unwrap().relay_down += n as u64; if sink.send(Message::Binary(buf[..n].to_vec().into())).await.is_err() { break; } }
                        },
                        m = stream.next() => match m {
                            Some(Ok(Message::Binary(b))) => { up += b.len(); world.lock().unwrap().relay_up += b.len() as u64; if tokio::io::AsyncWriteExt::write_all(&mut wr, &b).await.is_err() { break; } }
                            Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                            _ => {}
                        },
                    }
                }
                world.lock().unwrap().relayed.push(format!("{host} {up} {down}"));
            });
            return response;
        }
        (Method::GET, ["api", "computer", "notices"]) if !world.lock().unwrap().refuse_notices => {
            let Some((response, socket)) = net::accept_ws(&mut req) else { return refuse(StatusCode::BAD_REQUEST, "a socket") };
            let world = world.clone();
            tokio::spawn(async move {
                let Some(ws) = socket.await else { return };
                let (tx, mut rx) = mpsc::unbounded_channel();
                let id = {
                    let mut w = world.lock().unwrap();
                    w.next_sock += 1;
                    let id = w.next_sock;
                    // one at a time, as the platform's: the one before is closed
                    for (_, before) in w.notices.drain(..) {
                        let _ = before.send(Message::Close(None));
                    }
                    // it opens saying the view changed, as the cell's does
                    if !w.notices_say_no_view {
                        let _ = tx.send(Message::text(json!({ "type": "computer" }).to_string()));
                    }
                    for (_, notice) in std::mem::take(&mut w.unheard) {
                        let _ = tx.send(Message::text(notice));
                    }
                    w.notices.push((id, tx));
                    w.notices_open = 1;
                    w.notices_opens += 1;
                    w.reads_at_open = w.reads.len();
                    id
                };
                let (mut sink, mut stream) = ws.split();
                loop {
                    tokio::select! {
                        m = rx.recv() => match m {
                            Some(m) => { let close = matches!(m, Message::Close(_)); let _ = sink.send(m).await; if close { break; } }
                            None => break,
                        },
                        m = stream.next() => match m {
                            Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                            // a ping is answered, as the Computer DO answers it; a cut one's is not
                            Some(Ok(Message::Text(t))) => {
                                let cut = world.lock().unwrap().notices_cut.iter().any(|(i, _)| *i == id);
                                if !cut && serde_json::from_str::<Value>(&t).is_ok_and(|v| v["type"] == "ping") {
                                    let _ = sink.send(Message::text(json!({ "type": "pong" }).to_string())).await;
                                }
                            }
                            _ => {}
                        },
                    }
                }
                let mut w = world.lock().unwrap();
                w.notices_cut.retain(|(i, _)| *i != id);
                if w.notices.iter().any(|(i, _)| *i == id) {
                    w.notices.retain(|(i, _)| *i != id);
                    w.notices_open = 0;
                }
            });
            return response;
        }
        (Method::GET, ["api", "computer", "keepalive"]) => {
            let Some((response, socket)) = net::accept_ws(&mut req) else { return refuse(StatusCode::BAD_REQUEST, "a socket") };
            let world = world.clone();
            tokio::spawn(async move {
                let Some(ws) = socket.await else { return };
                let (tx, mut rx) = mpsc::unbounded_channel();
                let id = {
                    let mut w = world.lock().unwrap();
                    w.next_sock += 1;
                    let id = w.next_sock;
                    w.keepalives.push((id, tx));
                    w.keepalive_open += 1;
                    w.keepalive_log.push(true);
                    id
                };
                let (mut sink, mut stream) = ws.split();
                loop {
                    tokio::select! {
                        m = rx.recv() => match m {
                            Some(m) => { let close = matches!(m, Message::Close(_)); let _ = sink.send(m).await; if close { break; } }
                            None => break,
                        },
                        m = stream.next() => match m {
                            Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                            // a ping is answered, as the Computer DO answers it; a cut one's is not
                            Some(Ok(Message::Text(t))) => {
                                let cut = world.lock().unwrap().keepalives_cut.iter().any(|(i, _)| *i == id);
                                if !cut && serde_json::from_str::<Value>(&t).is_ok_and(|v| v["type"] == "ping") {
                                    let _ = sink.send(Message::text(json!({ "type": "pong" }).to_string())).await;
                                }
                            }
                            _ => {}
                        },
                    }
                }
                let mut w = world.lock().unwrap();
                // a cut one was counted closed as it was cut
                if let Some(at) = w.keepalives_cut.iter().position(|(i, _)| *i == id) {
                    w.keepalives_cut.remove(at);
                    return;
                }
                w.keepalives.retain(|(i, _)| *i != id);
                w.keepalive_open -= 1;
                w.keepalive_log.push(false);
            });
            return response;
        }
        _ => {}
    }

    let Some(agent) = agent else { return refuse(StatusCode::UNAUTHORIZED, "a request acts as one of the computer's agents") };
    let Some(me) = world.lock().unwrap().agent_identity(&agent) else { return refuse(StatusCode::FORBIDDEN, "not an agent of this computer") };
    let signed = req.headers().contains_key("authorization");
    world.lock().unwrap().requests.push((format!("{method} {path}"), q.clone(), Some(agent.clone()), signed));
    // `for`: the agent acts for its owner (the platform's: only its owner)
    let acting_for = query(&q, "for").into_iter().next();
    if let Some(who) = &acting_for {
        if world.lock().unwrap().agent_owner(&agent).as_deref() != Some(who.as_str()) {
            return refuse(StatusCode::FORBIDDEN, "an agent acts for its owner");
        }
    }

    if p.first() == Some(&"f") && p.len() >= 3 {
        let fragment = p[1].to_string();
        let member = world.lock().unwrap().fragments.get(&fragment).is_some_and(|f| World::role_in(f, &me, acting_for.as_deref()).is_some());
        if !member {
            return refuse(StatusCode::FORBIDDEN, "not a member");
        }
        return match p[2] {
            "__live" => {
                world.lock().unwrap().live_opens += 1;
                live(&mut req, world, fragment, me)
            }
            "__people" => {
                let w = world.lock().unwrap();
                let mut profiles = serde_json::Map::new();
                for id in query(&q, "id") {
                    if let Some(u) = w.names.get(&id) {
                        profiles.insert(id.clone(), json!({ "kind": "person", "email": u }));
                    }
                    // an agent of the fake's (`npub1<label>`, its fragment `<label>--k3x9`):
                    // its label as `name`, its fragment's title as it shows
                    let label = id.trim_start_matches("npub1");
                    if let Some(f) = w.fragments.get(&format!("{label}--k3x9")).filter(|f| f.kind == "agent") {
                        profiles.insert(id.clone(), json!({ "kind": "agent", "name": label, "fragment": format!("{label}--k3x9"), "title": f.title }));
                    }
                }
                answer(StatusCode::OK, json!({ "profiles": profiles }))
            }
            _ => refuse(StatusCode::NOT_FOUND, "no such fragment route"),
        };
    }

    // a chat an agent makes for its owner, as the platform makes one: theirs,
    // the agent its maker and an editor, told so on its own `tasks`
    if p.as_slice() == ["api", "fragments"] && method == Method::POST {
        let body = req.into_body().collect().await.map(|b| b.to_bytes()).unwrap_or_default();
        let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let (Some(owner), Some(name), Some("chat")) = (acting_for.clone(), v["name"].as_str(), v["template"].as_str()) else {
            return refuse(StatusCode::BAD_REQUEST, "a chat made by its name for the agent's owner");
        };
        let mut w = world.lock().unwrap();
        if w.refuse_makes {
            return refuse(StatusCode::SERVICE_UNAVAILABLE, "a making refused, as asked");
        }
        if w.fragments.contains_key(name) {
            return refuse(StatusCode::CONFLICT, "that name is taken");
        }
        let at = w.now();
        let mut f = Frag { kind: "chat".into(), title: v["title"].as_str().unwrap_or("").to_string(), ..Frag::default() };
        f.members.push(Member { principal: owner.clone(), role: "owner".into(), kind: "person".into(), added_at: at, door: None });
        f.members.push(Member { principal: me.clone(), role: "editor".into(), kind: "agent".into(), added_at: at, door: None });
        f.channels.insert("chat".into(), Chan { post: Some("viewer".into()), ..Chan::default() });
        f.channels.insert("work".into(), Chan { post: Some("editor".into()), ..Chan::default() });
        w.fragments.insert(name.to_string(), f);
        w.made.push(name.to_string());
        w.append(&agent, "tasks", &me, json!({ "kind": "joined", "fragment": name }));
        // the platform's `Created`, whole (the CLI reads it so)
        let made = json!({ "name": name, "owner": owner, "npub": format!("npub1{}", name.replace('-', "")), "visibility": "members", "viewToken": "", "inboxToken": "", "repo": "", "canonical": format!("http://{name}.fake") });
        return answer(StatusCode::OK, made);
    }
    if p.as_slice() == ["api", "fragments"] {
        let mut w = world.lock().unwrap();
        if w.fail_lists > 0 {
            w.fail_lists -= 1;
            return refuse(StatusCode::SERVICE_UNAVAILABLE, "a failed list, as asked");
        }
        // an agent's list `for` someone marks what that someone owns
        // (`owned`), as the platform's does: Hermes finds its owner's
        // skills fragment by it
        let owns = |f: &Frag| acting_for.as_deref().is_some_and(|p| f.members.iter().any(|m| m.principal == p && m.role == "owner"));
        let list: Vec<Value> = w
            .fragments
            .iter()
            .filter_map(|(n, f)| World::role_in(f, &me, acting_for.as_deref()).map(|role| json!({ "name": n, "role": role, "kind": f.kind, "owned": owns(f), "title": f.title })))
            .collect();
        return answer(StatusCode::OK, json!({ "fragments": list }));
    }
    if p.len() < 4 || p[0] != "api" || p[1] != "f" {
        return refuse(StatusCode::NOT_FOUND, "no such route");
    }
    let fragment = p[2].to_string();
    // `bytes=<from>-`, the one form the bridge asks (a blob's resumed download)
    let from = req.headers().get("range").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("bytes=")?.strip_suffix('-')?.parse::<usize>().ok());
    let body = req.into_body().collect().await.map(|b| b.to_bytes()).unwrap_or_default();
    let mut w = world.lock().unwrap();
    // an agent saying `done` as its turn is claimed (`done_on_claim`)
    if method == Method::POST && p[3..] == ["channels", "work"] && serde_json::from_slice::<Value>(&body).is_ok_and(|v| v["body"]["kind"] == "turn.start") {
        if let Some(stage) = w.done_on_claim.take() {
            w.stages.remove(&stage);
        }
    }
    let Some(f) = w.fragments.get(&fragment) else { return refuse(StatusCode::NOT_FOUND, "no such fragment") };
    let Some(role) = World::role_in(f, &me, acting_for.as_deref()).or_else(|| (f.public && method == Method::GET).then(|| "public".to_string())) else { return refuse(StatusCode::FORBIDDEN, "not a member") };
    match (method, &p[3..]) {
        // what a status says of it that the image reads: its title (an
        // agent's name: hermes-boot's Bot Mode identity)
        (Method::GET, ["status"]) => answer(StatusCode::OK, json!({ "name": fragment, "kind": f.kind, "title": f.title })),
        (Method::GET, ["channels"]) if w.broken.contains(&fragment) => refuse(StatusCode::INTERNAL_SERVER_ERROR, "a broken fragment, as asked"),
        (Method::GET, ["channels"]) => {
            let list: Vec<Value> = f.channels.iter().map(|(n, c)| json!({ "name": n, "read": "viewer", "post": c.post, "seq": c.records.len() })).collect();
            answer(StatusCode::OK, json!({ "channels": list }))
        }
        // a member added (`fragment ask` adds the agent it asks), as the
        // platform adds one: an agent of the computer is told so on its own
        // `tasks` (`joined`), so its bridge follows the chat at once
        (Method::PUT, ["members", who]) if matches!(role.as_str(), "editor" | "owner") => {
            let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let (who, added) = (who.to_string(), v["role"].as_str().unwrap_or("viewer").to_string());
            let agent_fragment = w.computer["agents"].as_array().and_then(|l| l.iter().find(|a| a["identity"] == who.as_str())).and_then(|a| a["fragment"].as_str()).map(str::to_string);
            let at = w.now();
            let f = w.fragments.get_mut(&fragment).unwrap();
            if !f.members.iter().any(|m| m.principal == who) {
                f.members.push(Member { principal: who.clone(), role: added.clone(), kind: if agent_fragment.is_some() { "agent" } else { "person" }.into(), added_at: at, door: None });
                if let Some(a) = agent_fragment {
                    w.append(&a, "tasks", &who, json!({ "kind": "joined", "fragment": fragment }));
                }
            }
            answer(StatusCode::OK, json!({ "principal": who, "role": added }))
        }
        (Method::GET, ["members"]) if w.fail_members > 0 || w.fail_members_of.get(&fragment).is_some_and(|n| *n > 0) => {
            match w.fail_members_of.get_mut(&fragment).filter(|n| **n > 0) {
                Some(n) => *n -= 1,
                None => w.fail_members -= 1,
            }
            answer(StatusCode::SERVICE_UNAVAILABLE, json!({ "error": "unavailable", "message": "the fake's members, refused" }))
        }
        (Method::GET, ["members"]) => {
            let list: Vec<Value> = f.members.iter().map(|m| json!({ "principal": m.principal, "role": m.role, "kind": m.kind, "addedAt": m.added_at, "addedBy": "npub1paul", "door": m.door })).collect();
            answer(StatusCode::OK, json!({ "members": list }))
        }
        (Method::GET, ["subscriptions"]) => {
            let mine: Vec<Value> = f.subscriptions.iter().filter(|s| s["principal"] == me).cloned().collect();
            answer(StatusCode::OK, json!({ "subscriptions": mine }))
        }
        (Method::POST, ["subscriptions"]) => {
            let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let channel = v["channel"].as_str().unwrap_or("").to_string();
            if v["wake"] != json!(true) || !f.channels.contains_key(&channel) {
                return refuse(StatusCode::BAD_REQUEST, "{channel, wake: true}");
            }
            let id = f.subscriptions.len() + 1;
            let s = json!({ "id": id, "principal": me, "channel": channel, "wake": true });
            w.fragments.get_mut(&fragment).unwrap().subscriptions.push(s.clone());
            answer(StatusCode::OK, s)
        }
        (Method::POST, ["channels", _, "held"]) if w.fail_held > 0 => {
            w.fail_held -= 1;
            refuse(StatusCode::SERVICE_UNAVAILABLE, "deploying")
        }
        // which of the ids asked it holds as posts (the platform answers of
        // the asker's own alone; the fake's posts are its agents')
        (Method::POST, ["channels", channel, "held"]) => {
            let Some(c) = f.channels.get(*channel) else { return refuse(StatusCode::NOT_FOUND, "no such channel") };
            let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let held: Vec<Value> = v["ids"].as_array().into_iter().flatten().filter(|id| id.as_str().is_some_and(|id| c.ids.contains_key(id))).cloned().collect();
            answer(StatusCode::OK, json!({ "held": held }))
        }
        (Method::GET, ["channels", _]) if w.fail_reads_of.get(&fragment).is_some_and(|n| *n > 0) && query(&q, "limit") == [fragment_bridge::limits::CATCHUP_PAGE_RECORDS.to_string()] => {
            *w.fail_reads_of.get_mut(&fragment).expect("counted") -= 1;
            refuse(StatusCode::SERVICE_UNAVAILABLE, "deploying")
        }
        (Method::GET, ["channels", _]) if w.fail_history_reads > 0 && query(&q, "limit").first().is_some_and(|l| *l == "100") => {
            w.fail_history_reads -= 1;
            refuse(StatusCode::SERVICE_UNAVAILABLE, "deploying")
        }
        (Method::GET, ["channels", channel]) => {
            let Some(c) = f.channels.get(*channel) else { return refuse(StatusCode::NOT_FOUND, "no such channel") };
            let after: u64 = query(&q, "after").first().and_then(|a| a.parse().ok()).unwrap_or(0);
            let limit: usize = query(&q, "limit").first().and_then(|a| a.parse().ok()).unwrap_or(1000).min(1000);
            // at most `limit` records, and past the first at most the
            // platform's bytes of bodies (`CHANNEL_HTTP_PAGE_MAX_BYTES`)
            let rest: Vec<&Value> = c.records.iter().filter(|r| r["seq"].as_u64().unwrap_or(0) > after).collect();
            let (mut page, mut bytes) = (Vec::new(), 0);
            for r in rest.iter().take(limit) {
                let size = r["body"].to_string().len();
                if !page.is_empty() && bytes + size > fragment_bridge::limits::CHANNEL_PAGE_MAX_BYTES {
                    break;
                }
                bytes += size;
                page.push((*r).clone());
            }
            let more = rest.len() > page.len();
            if limit == fragment_bridge::limits::CATCHUP_PAGE_RECORDS as usize {
                let read = (me.clone(), fragment.clone(), channel.to_string());
                w.reads.push(read);
            }
            let next = page.last().and_then(|r| r["seq"].as_u64()).unwrap_or(after);
            answer(StatusCode::OK, json!({ "channel": channel, "records": page, "next": next, "more": more }))
        }
        (Method::POST, ["channels", channel]) => {
            let channel = channel.to_string();
            let Some(c) = f.channels.get(&channel) else { return refuse(StatusCode::NOT_FOUND, "no such channel") };
            if c.post.is_none() {
                return refuse(StatusCode::FORBIDDEN, "this channel takes no posts");
            }
            if c.post.as_deref() == Some("editor") && !matches!(role.as_str(), "editor" | "owner") {
                return refuse(StatusCode::FORBIDDEN, "editors post here");
            }
            let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let (Some(id), body) = (v["id"].as_str().map(str::to_string), v["body"].clone()) else { return refuse(StatusCode::BAD_REQUEST, "{id, body}") };

            // the platform's rule: a record that relays is its agent's door's alone
            if let Some(r) = body.get("relayed") {
                use fragment_bridge::simplex::door;
                let key = w.doors.get(&agent).cloned().unwrap_or_default();
                let digest = door::record_digest("simplex", &fragment, &channel, &id, &body);
                if r["agent"] != agent.as_str() || !door::verify(&key, &digest, r["sig"].as_str().unwrap_or("")) {
                    return refuse(StatusCode::FORBIDDEN, "a relayed record is signed by its agent's door");
                }
            }
            if body.get("relayed").is_some() && w.lose_relayed.as_ref().is_some_and(|(on, n)| *on == channel && *n > 0) {
                let taken = c.ids.contains_key(&id);
                if let Some((_, n)) = &mut w.lose_relayed {
                    *n -= 1;
                }
                if !taken {
                    let record = w.append(&fragment, &channel, &me, body.clone());
                    let seq = record["seq"].as_u64().unwrap();
                    w.fragments.get_mut(&fragment).unwrap().channels.get_mut(&channel).unwrap().ids.insert(id, (seq, body));
                }
                return refuse(StatusCode::SERVICE_UNAVAILABLE, "taken, and its answer lost, as asked");
            }
            if let Some((seq, old)) = c.ids.get(&id) {
                if *old == body {
                    let record = c.records[(*seq - 1) as usize].clone();
                    return answer(StatusCode::OK, json!({ "record": record, "replayed": true }));
                }
                return refuse(StatusCode::CONFLICT, "that id was posted with another body");
            }
            if w.fail_closures && body["kind"] == "turn.prompt.closed" {
                w.refused_closures += 1;
                return refuse(StatusCode::SERVICE_UNAVAILABLE, "deploying");
            }
            if w.fail_posts > 0 {
                w.fail_posts -= 1;
                return refuse(StatusCode::SERVICE_UNAVAILABLE, "a failed post, as asked");
            }
            let lost = match &mut w.fail_channel {
                Some((c, n, after)) if *c == channel && *n > 0 => {
                    *n -= 1;
                    Some(*after)
                }
                _ => None,
            };
            if lost == Some(false) {
                return refuse(StatusCode::SERVICE_UNAVAILABLE, "a failed post on this channel, as asked");
            }
            let record = w.append(&fragment, &channel, &me, body.clone());
            let seq = record["seq"].as_u64().unwrap();
            w.fragments.get_mut(&fragment).unwrap().channels.get_mut(&channel).unwrap().ids.insert(id, (seq, body));
            if lost == Some(true) {
                return refuse(StatusCode::SERVICE_UNAVAILABLE, "appended, and the answer lost, as asked");
            }
            answer(StatusCode::OK, json!({ "record": record, "replayed": false }))
        }
        (Method::PUT, ["channels", channel, "draft"]) => {
            let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let turn = v["turn"].as_str().unwrap_or("").to_string();
            let text = v["text"].as_str().map(str::to_string);
            w.drafts.push((fragment.clone(), me.clone(), turn.clone(), text.clone()));
            w.log.push(format!("draft {fragment} {turn} {}", if text.is_some() { "text" } else { "null" }));
            let at = w.now();
            let frame = json!({ "type": "draft", "channel": channel, "principal": me, "turn": turn, "text": text, "at": at });
            for s in w.live.iter().filter(|s| s.fragment == fragment && s.live.iter().any(|l| l == *channel)) {
                let _ = s.tx.send(Message::text(frame.to_string()));
            }
            answer(StatusCode::OK, json!({ "ok": true }))
        }
        (Method::PUT, ["blobs", _]) if w.blob_put_max.is_some_and(|max| body.len() > max) => refuse(StatusCode::PAYLOAD_TOO_LARGE, "past what the egress reads"),
        (Method::PUT, ["blobs", sha]) => {
            let got = fragment_bridge::records::hex(&<sha2::Sha256 as sha2::Digest>::digest(&body));
            if got != *sha {
                return refuse(StatusCode::BAD_REQUEST, "the bytes are not their hash");
            }
            let size = body.len();
            w.fragments.get_mut(&fragment).unwrap().blobs.insert(sha.to_string(), ("application/octet-stream".into(), body));
            answer(StatusCode::OK, json!({ "ok": true, "sha": sha, "size": size, "stored": true }))
        }
        (Method::GET, ["blobs", sha]) => match (f.blobs.get(*sha), from) {
            (Some((ty, bytes)), Some(from)) if from > 0 && from < bytes.len() => {
                let mut r = net::respond(StatusCode::PARTIAL_CONTENT, ty, bytes.slice(from..));
                r.headers_mut().insert("content-range", format!("bytes {from}-{}/{}", bytes.len() - 1, bytes.len()).parse().unwrap());
                r
            }
            (Some((ty, bytes)), _) => net::respond(StatusCode::OK, ty, bytes.clone()),
            (None, _) => refuse(StatusCode::NOT_FOUND, "no such blob"),
        },
        (Method::GET, ["files"]) if w.fail_files.get(&fragment).is_some_and(|n| *n > 0) => {
            *w.fail_files.get_mut(&fragment).expect("counted") -= 1;
            refuse(StatusCode::SERVICE_UNAVAILABLE, "deploying")
        }
        (Method::GET, ["files"]) => {
            // a file's version moves with its bytes, as a commit's does
            let version = |b: &Bytes| format!("c{}", &fragment_bridge::records::hex(&<sha2::Sha256 as sha2::Digest>::digest(b))[..12]);
            let list: Vec<Value> = f.files.iter().map(|(p, b)| json!({ "path": p, "size": b.len(), "mode": "100644", "lastCommitSha": version(b), "machinery": false })).collect();
            answer(StatusCode::OK, json!({ "ref": "main", "files": list }))
        }
        (Method::GET, ["file"]) => {
            let path = query(&q, "path").into_iter().next().unwrap_or_default();
            if path == "agent.json" && w.fail_agent_json > 0 {
                w.fail_agent_json -= 1;
                return refuse(StatusCode::SERVICE_UNAVAILABLE, "deploying");
            }
            let f = &w.fragments[&fragment];
            match f.files.get(&path) {
                Some(b) => net::respond(StatusCode::OK, "application/octet-stream", b.clone()),
                None => refuse(StatusCode::NOT_FOUND, "no such file"),
            }
        }
        (Method::POST, ["files"]) => {
            let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let files = w.fragments.get_mut(&fragment).unwrap();
            for c in v["files"].as_array().cloned().unwrap_or_default() {
                let path = c["path"].as_str().unwrap_or("").to_string();
                if c["delete"] == json!(true) {
                    files.files.remove(&path);
                } else if let Some(t) = c["text"].as_str() {
                    files.files.insert(path, Bytes::from(t.to_string()));
                } else if let Some(b) = c["base64"].as_str() {
                    use base64::Engine;
                    files.files.insert(path, Bytes::from(base64::engine::general_purpose::STANDARD.decode(b).unwrap_or_default()));
                }
            }
            files.commits.push(v);
            answer(StatusCode::OK, json!({ "commit": format!("c{}", files.commits.len()) }))
        }
        _ => refuse(StatusCode::NOT_FOUND, "no such route"),
    }
}

/// `__live`: hello, subscribe paging from a cursor (`World::page` a page),
/// then live records and drafts; ping → pong.
fn live(req: &mut Request<Incoming>, world: Arc<Mutex<World>>, fragment: String, principal: String) -> Response<Body> {
    let Some((response, socket)) = net::accept_ws(req) else { return refuse(StatusCode::BAD_REQUEST, "a socket") };
    tokio::spawn(async move {
        let Some(ws) = socket.await else { return };
        let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
        let id = {
            let mut w = world.lock().unwrap();
            w.next_sock += 1;
            let id = w.next_sock;
            w.live.push(LiveSock { id, fragment: fragment.clone(), principal: principal.clone(), tx: tx.clone(), live: Vec::new() });
            id
        };
        let (mut sink, mut stream) = ws.split();
        let _ = sink.send(Message::text(json!({ "type": "hello", "id": format!("s{id}"), "principal": principal, "role": "editor", "presence": [] }).to_string())).await;
        loop {
            tokio::select! {
                m = rx.recv() => match m {
                    Some(m) => { let close = matches!(m, Message::Close(_)); if sink.send(m).await.is_err() || close { break; } }
                    None => break,
                },
                m = stream.next() => {
                    let Some(Ok(Message::Text(t))) = m else {
                        if matches!(m, Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_)))) { continue; }
                        break;
                    };
                    let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
                    match v["type"].as_str() {
                        Some("ping") => { let _ = tx.send(Message::text(json!({ "type": "pong" }).to_string())); }
                        Some("subscribe") => {
                            let channel = v["channel"].as_str().unwrap_or("").to_string();
                            let after = v["after"].as_u64().unwrap_or(0);
                            let mut w = world.lock().unwrap();
                            let page = w.page;
                            let records = w.records(&fragment, &channel);
                            let rest: Vec<Value> = records.into_iter().filter(|r| r["seq"].as_u64().unwrap_or(0) > after).collect();
                            let more = rest.len() > page;
                            let mut next = after;
                            for r in rest.iter().take(page) {
                                let mut frame = r.clone();
                                frame["type"] = json!("record");
                                next = r["seq"].as_u64().unwrap();
                                let _ = tx.send(Message::text(frame.to_string()));
                            }
                            if !more {
                                if let Some(s) = w.live.iter_mut().find(|s| s.id == id) {
                                    s.live.push(channel.clone());
                                }
                            }
                            let _ = tx.send(Message::text(json!({ "type": "subscribed", "channel": channel, "next": next, "more": more }).to_string()));
                        }
                        _ => { let _ = tx.send(Message::text(json!({ "type": "error", "message": "unknown frame" }).to_string())); }
                    }
                }
            }
        }
        world.lock().unwrap().live.retain(|s| s.id != id);
    });
    response
}
