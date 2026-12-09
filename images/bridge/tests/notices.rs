//! Following by notices (FIN-1133): the platform tells the computer which
//! chat has news (`GET /api/computer/notices`, `posted`), and the bridge
//! reads that chat from its cursor; each time the socket opens, a sweep
//! reads every chat once. Method: the fake fragment API, whose notices
//! follow the cell's wake rule (`outbox_record`), and the `script` runtime,
//! as tests/bridge.rs.

mod support;

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use fragment_bridge::records;
use support::fake::{person, Chan, Fake, World};

const WAIT: u64 = 8_000;

fn turn_of(agent: &str, chat: &str, seq: u64) -> String {
    records::turn_id(&format!("{agent}--k3x9"), chat, "chat", seq)
}

fn seq(r: &Value) -> u64 {
    r["seq"].as_u64().expect("a record's seq")
}

fn replies(w: &World, chat: &str) -> Vec<Value> {
    w.bodies(chat, "chat", "reply")
}

fn ends_of(w: &World, chat: &str, turn: &str) -> Vec<Value> {
    w.bodies(chat, "work", "turn.end").into_iter().filter(|e| e["turn"] == turn).collect()
}

/// The agents' fragments listed (`GET /api/fragments`), failed or not.
fn listings(w: &World) -> usize {
    w.calls.iter().filter(|c| *c == "GET /api/fragments").count()
}

/// The bridge is following: the notices socket open, and `channels` read
/// since.
async fn following(fake: &Fake, channels: usize) {
    fake.until(WAIT, "the bridge to follow its channels", |w| w.follows() >= channels).await;
}

/// Goal (FIN-1133): an agent in more chats than a bridge before notices
/// followed (200, a socket each) hears a message in one it never touched:
/// each chat is read once by the start's sweep, and again only at its
/// notice; no `__live` socket opens. Method: 300 chats that list before
/// the agent's own fragment and one after it, none spoken in; a message in
/// the last once the bridge has subscribed to 200 of them. A bridge before
/// notices follows the first 200 listed, and never answers it.
#[tokio::test]
async fn an_agent_in_more_than_200_chats_hears_one_it_never_touched() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let old: Vec<String> = (0..300).map(|i| fake.chat(&format!("a-old-{i:03}"), &["juniper"])).collect();
    let last = fake.chat("z-last", &["juniper"]);
    let dir = support::dir("notices-past-200");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    let subscribed = |w: &World| w.fragments.values().filter(|f| !f.subscriptions.is_empty()).count();
    fake.until(WAIT * 2, "200 chats subscribed", |w| subscribed(w) >= 200).await;
    tokio::time::sleep(Duration::from_millis(1_000)).await;
    let said = fake.say(&last, &person("paul"), json!({ "text": "hello from the last chat" }));
    fake.until(WAIT, "its reply in the chat it never touched", |w| replies(w, &last).len() == 1).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    fake.with(|w| {
        assert_eq!(replies(w, &last)[0]["turn"], turn_of("juniper", &last, seq(&said)));
        assert_eq!(w.live_opens, 0, "no `__live` socket");
        assert_eq!(subscribed(w), 302, "every chat, and its tasks, subscribed");
        let reads: Vec<usize> = old.iter().map(|c| w.reads_of(c, "chat")).collect();
        assert!(reads.iter().all(|n| *n == 1), "each other chat read once, by the sweep: {reads:?}");
    });
    bridge.stop().await;
}

/// Goal (FIN-1133): an agent assigned to the computer while it is awake
/// is followed at once: the platform says the computer's view changed,
/// and the bridge reads it then, and at no other time. Method: a bridge
/// up; no read of its view for 3 s; a chat with maple, then maple
/// assigned (a `computer` notice), and a message to it. A bridge that read
/// its view once a minute answered only after that minute.
#[tokio::test]
async fn an_agent_assigned_while_awake_is_followed_at_its_notice() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    fake.chat("talk", &["juniper"]);
    let dir = support::dir("notices-view-assigned");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    let reads = |w: &World| w.calls.iter().filter(|c| *c == "GET /api/computer").count();
    tokio::time::sleep(Duration::from_millis(1_000)).await;
    let before = fake.with(|w| reads(w));
    tokio::time::sleep(Duration::from_millis(3_000)).await;
    fake.with(|w| assert_eq!(reads(w), before, "no read of its view while nothing changed"));
    let grove = fake.chat("grove", &["maple"]);
    fake.add_agent("maple");
    let said = fake.say(&grove, &person("paul"), json!({ "text": "hello maple" }));
    fake.until(WAIT, "maple's reply", |w| replies(w, &grove).len() == 1).await;
    fake.with(|w| {
        assert_eq!(replies(w, &grove)[0]["turn"], turn_of("maple", &grove, seq(&said)));
        assert_eq!(reads(w), before + 1, "its view read once, at its notice");
    });
    bridge.stop().await;
}

/// Goal (FIN-1133): a read of the view that fails is asked again on a
/// backoff, so a change told once is not lost to it. Method: the next two
/// reads of the view (and listings) answer 503; maple assigned.
#[tokio::test]
async fn a_failed_view_read_is_asked_again() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    fake.chat("talk", &["juniper"]);
    let dir = support::dir("notices-view-failed");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    let grove = fake.chat("grove", &["maple"]);
    fake.with(|w| w.fail_computer_reads = 2);
    fake.add_agent("maple");
    fake.say(&grove, &person("paul"), json!({ "text": "hello maple" }));
    fake.until(WAIT, "maple's reply, its view read again", |w| replies(w, &grove).len() == 1).await;
    fake.with(|w| assert_eq!(w.fail_computer_reads, 0, "both failed reads were asked"));
    bridge.stop().await;
}

/// Goal (FIN-1133): an agent assigned whose `agent.json` did not read at
/// its notice is read again on a backoff, not left out until the view
/// changes once more. Method: the next two reads of any `agent.json`
/// answer 503 (the computer's two agents', each read again); maple
/// assigned and spoken to.
#[tokio::test]
async fn an_agent_whose_file_did_not_read_is_read_again() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    fake.chat("talk", &["juniper"]);
    let dir = support::dir("notices-view-unread");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    let grove = fake.chat("grove", &["maple"]);
    fake.with(|w| w.fail_agent_json = 2);
    fake.add_agent("maple");
    fake.say(&grove, &person("paul"), json!({ "text": "hello maple" }));
    fake.until(WAIT, "maple's reply, its file read again", |w| replies(w, &grove).len() == 1).await;
    fake.with(|w| assert_eq!(w.fail_agent_json, 0, "both failed reads were asked"));
    bridge.stop().await;
}

/// Goal (FIN-1133): a view the platform served short of its credentials
/// (`partial`) is read again on a backoff until it is whole, and no more
/// after. Method: the next two reads of the view say `partial`; maple
/// assigned; the view's reads counted.
#[tokio::test]
async fn a_partial_view_is_read_again_until_whole() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    fake.chat("talk", &["juniper"]);
    let dir = support::dir("notices-view-partial");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    let reads = |w: &World| w.calls.iter().filter(|c| *c == "GET /api/computer").count();
    tokio::time::sleep(Duration::from_millis(1_000)).await;
    let before = fake.with(|w| reads(w));
    fake.with(|w| w.partial_views = 2);
    fake.add_agent("maple");
    fake.until(WAIT, "two partial reads and a whole one", |w| w.partial_views == 0 && reads(w) == before + 3).await;
    tokio::time::sleep(Duration::from_millis(3_000)).await;
    fake.with(|w| assert_eq!(reads(w), before + 3, "no read once it was whole"));
    bridge.stop().await;
}

/// Goal (FIN-1133, a rollback): against a cell before the view's notices
/// (its notices socket says nothing of the view), a bridge reads its view
/// once a ping's interval passes with nothing said, and on the sweep's
/// beat after, so an agent assigned is still followed. Method: the fake's
/// socket says no `computer`; pings every 2 s; maple assigned and spoken
/// to as soon as the socket opened.
#[tokio::test]
async fn a_cell_before_view_notices_has_its_view_read_on_a_beat() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    fake.chat("talk", &["juniper"]);
    fake.with(|w| w.notices_say_no_view = true);
    let dir = support::dir("notices-view-older");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.keepalive_ping = Duration::from_millis(2_000);
    let bridge = support::start(cfg, support::script());
    following(&fake, 2).await;
    let grove = fake.chat("grove", &["maple"]);
    fake.add_agent("maple");
    fake.say(&grove, &person("paul"), json!({ "text": "hello maple" }));
    fake.until(WAIT, "maple's reply, its view read on the older cell's beat", |w| replies(w, &grove).len() == 1).await;
    bridge.stop().await;
}

/// Goal (FIN-1133, #1772's case): a chat whose reads fail during the
/// start's sweep is read again after a backoff and answered, and keeps no
/// other chat waiting. Method: twenty chats, the first's next two reads
/// answering 503; a message in the last, then in the first.
#[tokio::test]
async fn a_chat_whose_read_fails_keeps_no_other_waiting() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chats: Vec<String> = (0..20).map(|i| fake.chat(&format!("c-{i:02}"), &["juniper"])).collect();
    fake.with(|w| w.fail_reads_of.insert(chats[0].clone(), 2));
    let dir = support::dir("notices-failed-read");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    // its tasks and the nineteen that read
    following(&fake, 20).await;
    let t = Instant::now();
    fake.say(&chats[19], &person("paul"), json!({ "text": "hello last" }));
    fake.until(WAIT, "the last chat's reply", |w| replies(w, &chats[19]).len() == 1).await;
    assert!(t.elapsed() < Duration::from_secs(2), "not held behind the failing chat: {:?}", t.elapsed());
    fake.say(&chats[0], &person("paul"), json!({ "text": "hello first" }));
    fake.until(WAIT, "the failing chat's reply, read again", |w| replies(w, &chats[0]).len() == 1).await;
    fake.with(|w| assert_eq!(w.fail_reads_of[&chats[0]], 0, "both failed reads were asked"));
    bridge.stop().await;
}

/// Goal (FIN-1133, #1772's case): after a restart, a turn recovered from
/// the state takes its Stop through a notice, and a chat spoken in while
/// the bridge was down is answered by the start's sweep. Method: a card
/// open in one chat and a turn queued behind it; the bridge stops; a new
/// chat, spoken in; the bridge starts again.
#[tokio::test]
async fn a_restart_hears_its_recovered_turn_and_a_new_chat() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let busy = fake.chat("z-busy", &["juniper"]);
    let dir = support::dir("notices-restart");
    let state_dir = dir.join("bridge");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let bridge = support::start(cfg.clone(), support::script());
    following(&fake, 2).await;
    fake.say(&busy, &person("paul"), json!({ "text": "approve this" }));
    fake.until(WAIT, "the open card", |w| !w.bodies(&busy, "work", "turn.prompt").is_empty()).await;
    let queued = turn_of("juniper", &busy, seq(&fake.say(&busy, &person("paul"), json!({ "text": "steer-me please" }))));
    support::until(WAIT, "the queued turn kept", || fragment_bridge::store::load(&state_dir).is_ok_and(|s| s.turns.contains_key(&queued))).await;
    bridge.stop().await;
    fake.until(WAIT, "its notices socket closed", |w| w.notices_open == 0).await;

    let first = fake.chat("a-first", &["juniper"]);
    fake.say(&first, &person("paul"), json!({ "text": "hello while you were away" }));
    let bridge = support::start(cfg, support::script());
    fake.until(WAIT, "the recovered turn running", |w| w.drafts.iter().any(|d| d.2 == queued && d.3.as_deref() == Some("waiting to be steered…"))).await;
    fake.say(&busy, &person("paul"), json!({ "kind": "stop", "turn": queued }));
    fake.until(WAIT, "the recovered turn stopped", |w| ends_of(w, &busy, &queued).iter().any(|e| e["outcome"] == "stopped")).await;
    fake.until(WAIT, "the new chat answered", |w| replies(w, &first).len() == 1).await;
    fake.with(|w| assert_eq!(w.live_opens, 0, "no `__live` socket"));
    bridge.stop().await;
}

/// Goal (FIN-1133, #1772's case): a start's listing that answers late keeps
/// no chat from its news: a chat spoken in and one joined meanwhile are
/// both answered before it answers (a notice names the one; the `joined`
/// on its `tasks`, read at once, names the other). Method: a life that
/// followed its chat; the next start's listing answers 10 s late.
#[tokio::test]
async fn a_slow_listing_keeps_no_chat_waiting() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let talk = fake.chat("talk", &["juniper"]);
    let dir = support::dir("notices-slow-listing");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let bridge = support::start(cfg.clone(), support::script());
    following(&fake, 2).await;
    bridge.stop().await;
    fake.until(WAIT, "its notices socket closed", |w| w.notices_open == 0).await;

    fake.with(|w| w.list_delay_ms = 10_000);
    let t = Instant::now();
    let bridge = support::start(cfg, support::script());
    fake.until(WAIT, "the notices socket open", |w| w.notices_open == 1).await;
    fake.say(&talk, &person("paul"), json!({ "text": "hello while it lists" }));
    let next = fake.chat("next", &[]);
    fake.join(&next, "juniper");
    fake.say(&next, &person("paul"), json!({ "text": "hello in the new chat" }));
    fake.until(WAIT, "both answered", |w| replies(w, &talk).len() == 1 && replies(w, &next).len() == 1).await;
    assert!(t.elapsed() < Duration::from_secs(10), "before the listing answered: {:?}", t.elapsed());
    bridge.stop().await;
}

/// Goal (FIN-1133): a chat an agent joins is followed by the name its
/// `joined` says, with no listing of its fragments.
#[tokio::test]
async fn a_join_is_followed_without_a_listing() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    fake.chat("talk", &["juniper"]);
    let dir = support::dir("notices-join");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let listed = fake.with(|w| listings(w));
    let next = fake.chat("next", &[]);
    fake.join(&next, "juniper");
    fake.say(&next, &person("paul"), json!({ "text": "hello in the new chat" }));
    fake.until(WAIT, "its reply there", |w| replies(w, &next).len() == 1).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    fake.with(|w| assert_eq!(listings(w), listed, "no listing"));
    bridge.stop().await;
}

/// A burst's notices (`a_burst_of_notices_is_two_reads`): each record moves
/// the engine's cursor, its state synced to disk each time, so a slow disk
/// takes seconds for a thousand.
const BURST: u32 = 100;
// fewer than a page, so each read of the burst is one page asked (a read
// asks for the next page whenever one comes back full): the fake counts pages
const _: () = assert!(BURST < fragment_bridge::limits::CATCHUP_PAGE_RECORDS);

/// Goal (FIN-1133): notices that come while a chat is read fold into one
/// read after it, however many come: a burst of records, each with its
/// notice, is two reads, and the chat's next message one more. Method,
/// with no clock: the chat's reads held; the burst's first record, whose
/// notice starts a read, which waits at the hold; the rest of the burst,
/// then a record in a second chat. The bridge takes notices in the order
/// its one socket brings them, so once that second chat is read, every
/// notice of the burst was taken while the first read waited. Then the
/// hold let go. Records of a kind no turn starts at. Before, the test
/// counted a thousand records' reads after a fixed wait: a full page is
/// two pages asked, so a fast machine counted three, and a slow one passed
/// only because it was still feeding the records to its engine.
#[tokio::test]
async fn a_burst_of_notices_is_two_reads() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let talk = fake.chat("talk", &["juniper"]);
    let mark = fake.chat("mark", &["juniper"]);
    let dir = support::dir("notices-burst");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 3).await;
    let (before, marked) = fake.with(|w| (w.reads_of(&talk, "chat"), w.reads_of(&mark, "chat")));
    fake.with(|w| {
        w.hold_reads_of.insert(talk.clone());
        w.append(&talk, "chat", &person("paul"), json!({ "kind": "note", "n": 0 }));
    });
    fake.until(WAIT, "the burst's first read held", |w| w.reads_held == 1).await;
    fake.with(|w| {
        for n in 1..BURST {
            w.append(&talk, "chat", &person("paul"), json!({ "kind": "note", "n": n }));
        }
        w.append(&mark, "chat", &person("paul"), json!({ "kind": "note" }));
    });
    fake.until(WAIT, "the second chat read, after every notice of the burst", |w| w.reads_of(&mark, "chat") > marked).await;
    let held = fake.with(|w| (w.reads_held, w.reads_of(&talk, "chat")));
    assert_eq!(held, (1, before), "the burst's first read still held, and no other");
    fake.with(|w| w.hold_reads_of.remove(&talk));
    fake.until(WAIT, "the first read and the one the burst owes", |w| w.reads_of(&talk, "chat") >= before + 2).await;
    // and it reads on as ever: the next message is read after any read
    // still owed (a chat's reads are one at a time, in order)
    fake.say(&talk, &person("paul"), json!({ "text": "still there?" }));
    fake.until(WAIT, "its reply", |w| replies(w, &talk).len() == 1).await;
    let reads = fake.with(|w| w.reads_of(&talk, "chat")) - before;
    assert_eq!(reads, 3, "{BURST} notices are two reads, and the next message one more");
    bridge.stop().await;
}

/// Goal (FIN-1133): two agents of one computer in one chat are told each
/// other's words (the cell's wake rule passes over a subscriber's own words
/// alone, not every agent of the poster's computer), so one's hand-off
/// reaches the other; neither is told of its own. Method: a person asks
/// juniper to ask rowan; juniper's reply names rowan, who answers it.
#[tokio::test]
async fn agents_of_one_computer_are_told_each_others_words() {
    let fake = Fake::start("127.0.0.1:0", &["juniper", "rowan"]).await;
    let group = fake.chat("group", &["juniper", "rowan"]);
    let dir = support::dir("notices-two-agents");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 4).await;
    fake.say(&group, &person("paul"), json!({ "text": "juniper, ask @rowan too", "to": ["npub1juniper"] }));
    fake.until(WAIT, "juniper's hand-off, and rowan's answer to it", |w| replies(w, &group).len() == 2).await;
    fake.with(|w| {
        let by = |principal: &str| -> Vec<u64> { w.records(&group, "chat").iter().filter(|r| r["principal"] == principal && r["body"].get("turn").is_some()).map(seq).collect() };
        let told = |agent: &str, s: u64| w.notices_sent.iter().any(|(a, f, c, n)| a == agent && *f == group && c == "chat" && *n == s);
        let (juniper, rowan) = (by("npub1juniper"), by("npub1rowan"));
        assert_eq!((juniper.len(), rowan.len()), (1, 1), "juniper hands off, rowan answers");
        assert!(told("npub1rowan", juniper[0]) && !told("npub1juniper", juniper[0]), "juniper's words told to rowan alone");
        assert!(told("npub1juniper", rowan[0]) && !told("npub1rowan", rowan[0]), "rowan's told to juniper alone");
    });
    bridge.stop().await;
}

/// Goal (FIN-1133): a notices socket a deploy cut silently (no close
/// reaches the bridge, its pings unanswered) is opened again after twice
/// its ping with nothing heard, and the sweep as it opens reads what was
/// said meanwhile. Method: pings every 200 ms; the socket cut; a message.
#[tokio::test]
async fn a_silent_notices_socket_is_opened_again_and_swept() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let talk = fake.chat("talk", &["juniper"]);
    let dir = support::dir("notices-cut");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.keepalive_ping = Duration::from_millis(200);
    let bridge = support::start(cfg, support::script());
    following(&fake, 2).await;
    fake.cut_notices();
    fake.say(&talk, &person("paul"), json!({ "text": "hello through the cut" }));
    fake.until(WAIT, "its reply, read by the sweep", |w| replies(w, &talk).len() == 1).await;
    fake.with(|w| assert_eq!(w.notices_opens, 2, "opened again once"));
    bridge.stop().await;
}

/// Goal (FIN-1133): a chat its agent was removed from is asked of once
/// more, at the next sweep, where the bridge finds the agent gone, and by
/// no sweep after: the bridge keeps no chat it no longer follows. Method:
/// the agent removed from one of two chats, then two sweeps (the notices
/// socket cut twice).
#[tokio::test]
async fn a_chat_its_agent_left_is_read_by_no_later_sweep() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let talk = fake.chat("talk", &["juniper"]);
    let grove = fake.chat("grove", &["juniper"]);
    let dir = support::dir("notices-left");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.keepalive_ping = Duration::from_millis(200);
    let bridge = support::start(cfg, support::script());
    following(&fake, 3).await;
    fake.with(|w| w.fragments.get_mut(&grove).expect("a chat").members.retain(|m| m.principal != "npub1juniper"));
    let asked = |w: &World| w.calls.iter().filter(|c| c.contains(&format!("/api/f/{grove}/"))).count();
    let before = fake.with(|w| asked(w));
    fake.cut_notices();
    fake.until(WAIT, "the next sweep, grove asked of", |w| w.notices_opens == 2 && w.reads_of(&talk, "chat") == 2 && asked(w) > before).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let after = fake.with(|w| asked(w));
    fake.cut_notices();
    fake.until(WAIT, "the sweep after", |w| w.notices_opens == 3 && w.reads_of(&talk, "chat") == 3).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    fake.with(|w| assert_eq!(asked(w), after, "grove asked of by no later sweep: {:?}", &w.calls[w.calls.len().saturating_sub(20)..]));
    bridge.stop().await;
}

/// Goal (FIN-1133 review): a read owed to one agent's chat outlives
/// another agent of the computer joining it. Method: juniper's read held
/// (a writer its view never named, asked for slowly), and meanwhile a
/// second message for juniper and rowan joined; juniper answers it.
#[tokio::test]
async fn a_join_keeps_the_read_another_agent_owes_the_chat() {
    let fake = Fake::start("127.0.0.1:0", &["juniper", "rowan"]).await;
    let talk = fake.chat("talk", &["juniper"]);
    let dir = support::dir("notices-join-owed");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 3).await;
    let people = |w: &World| w.calls.iter().filter(|c| c.ends_with(&format!("/f/{talk}/__people"))).count();
    let before = fake.with(|w| {
        w.people_delay_ms = 2_000;
        people(w)
    });
    fake.say(&talk, &person("ivy"), json!({ "text": "hello from someone new" }));
    fake.until(WAIT, "juniper's read held, asking who wrote", |w| people(w) > before).await;
    let second = fake.say(&talk, &person("paul"), json!({ "text": "and again", "to": ["npub1juniper"] }));
    fake.join(&talk, "rowan");
    let turn = turn_of("juniper", &talk, seq(&second));
    fake.until(WAIT, "juniper's answer to the second", |w| replies(w, &talk).iter().any(|r| r["turn"] == turn.as_str())).await;
    bridge.stop().await;
}

/// Goal (FIN-1133 review): a chat its agent was removed from while the
/// notices socket stays open (no sweep comes) is asked of once more at the
/// next listing, where the bridge finds the agent gone (the engine lets
/// its turns there go), and by no listing after. Method: listings every
/// 500 ms; the agent removed from one of two chats, as the platform
/// removes a member (its wake subscription dropped).
#[tokio::test]
async fn a_chat_its_agent_left_is_found_gone_at_the_next_listing() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    fake.chat("talk", &["juniper"]);
    let grove = fake.chat("grove", &["juniper"]);
    let dir = support::dir("notices-left-listing");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.list_every = Duration::from_millis(500);
    let bridge = support::start(cfg, support::script());
    following(&fake, 3).await;
    let asked = |w: &World| w.calls.iter().filter(|c| c.contains(&format!("/api/f/{grove}/"))).count();
    let before = fake.with(|w| {
        let f = w.fragments.get_mut(&grove).expect("a chat");
        f.members.retain(|m| m.principal != "npub1juniper");
        f.subscriptions.clear();
        asked(w)
    });
    fake.until(WAIT, "grove asked of at a listing", |w| asked(w) > before).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let after = fake.with(|w| asked(w));
    tokio::time::sleep(Duration::from_millis(2_000)).await;
    fake.with(|w| {
        assert_eq!(asked(w), after, "grove asked of by no listing after");
        assert_eq!(w.notices_opens, 1, "no sweep: one notices socket");
    });
    bridge.stop().await;
}

/// Goal (FIN-1133 review): a public chat its agent left, read by anyone,
/// is looked at again at the next listing, never read with the members
/// from before: no message there starts a turn of the agent's. Method: a
/// public chat the agent is removed from, its wake subscription gone with
/// it, then a message mentioning it; listings every 500 ms. A reader that
/// only read again would feed that message as the agent's to answer.
#[tokio::test]
async fn a_public_chat_its_agent_left_starts_no_turn_there() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    fake.chat("talk", &["juniper"]);
    let grove = fake.chat("grove", &["juniper"]);
    fake.with(|w| w.fragments.get_mut(&grove).expect("a chat").public = true);
    let dir = support::dir("notices-left-public");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.list_every = Duration::from_millis(500);
    let bridge = support::start(cfg, support::script());
    following(&fake, 3).await;
    let before = fake.with(|w| {
        let f = w.fragments.get_mut(&grove).expect("a chat");
        f.members.retain(|m| m.principal != "npub1juniper");
        f.subscriptions.clear();
        listings(w)
    });
    fake.say(&grove, &person("paul"), json!({ "text": "@juniper are you still here?" }));
    fake.until(WAIT, "two listings since", |w| listings(w) >= before + 2).await;
    tokio::time::sleep(Duration::from_millis(1_000)).await;
    fake.with(|w| {
        let claimed = format!("POST /api/f/{grove}/channels/work");
        assert!(!w.calls.contains(&claimed), "no turn claimed in a chat it left: {:?}", w.calls.iter().filter(|c| c.contains(&grove)).collect::<Vec<_>>());
        assert!(replies(w, &grove).is_empty(), "no reply there");
        // why: looked at again, its wake subscription refused a non-member
        assert!(w.calls.contains(&format!("POST /api/f/{grove}/subscriptions")), "grove looked at again");
    });
    bridge.stop().await;
}

/// Goal (FIN-1133 review): a listing's first looks at many chats hold up
/// no read of a chat followed: they wait on a pool of their own. Method: an
/// agent followed in one chat; 120 chats it joins, found at the next
/// listing, each look at them answered 400 ms late; a message in the chat
/// followed while they are looked at. Sharing the reads' 8 permits, it
/// would wait about 6 s behind them.
#[tokio::test]
async fn first_looks_at_many_chats_hold_up_no_read() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let talk = fake.chat("talk", &["juniper"]);
    let dir = support::dir("notices-looks-apart");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.list_every = Duration::from_millis(500);
    let bridge = support::start(cfg, support::script());
    following(&fake, 2).await;
    fake.with(|w| w.channels_delay_ms = 400);
    let new: Vec<String> = (0..120).map(|i| fake.chat(&format!("n-{i:03}"), &["juniper"])).collect();
    let looked = |w: &World| new.iter().filter(|c| w.calls.contains(&format!("GET /api/f/{c}/channels"))).count();
    fake.until(WAIT, "the new chats looked at", |w| looked(w) >= 8).await;
    let t = Instant::now();
    fake.say(&talk, &person("paul"), json!({ "text": "hello while it looks" }));
    fake.until(WAIT, "its reply", |w| replies(w, &talk).len() == 1).await;
    assert!(t.elapsed() < Duration::from_secs(2), "not held behind the looks: {:?}", t.elapsed());
    fake.with(|w| assert!(looked(w) < new.len(), "still looking as it answered"));
    bridge.stop().await;
}

/// Goal (FIN-1133 review): a fragment with no chat the agent may post in
/// is looked at again at each listing, so one that gains a chat is
/// followed: its wake subscription made, its messages answered. Method:
/// listings every 500 ms; a fragment of the agent's whose `chat` is made
/// after the bridge first looked at it.
#[tokio::test]
async fn a_fragment_that_gains_a_chat_is_followed_at_the_next_listing() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let app = fake.chat("app", &["juniper"]);
    fake.with(|w| {
        w.fragments.get_mut(&app).expect("a fragment").channels.remove("chat");
    });
    let dir = support::dir("notices-gains-chat");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.list_every = Duration::from_millis(500);
    let bridge = support::start(cfg, support::script());
    let looked = format!("GET /api/f/{app}/channels");
    fake.until(WAIT, "the fragment looked at", |w| w.calls.contains(&looked)).await;
    fake.with(|w| {
        w.fragments.get_mut(&app).expect("a fragment").channels.insert("chat".into(), Chan { post: Some("viewer".into()), ..Chan::default() });
    });
    fake.until(WAIT, "its wake subscription made", |w| !w.fragments[&app].subscriptions.is_empty()).await;
    fake.say(&app, &person("paul"), json!({ "text": "hello in its new chat" }));
    fake.until(WAIT, "its reply", |w| replies(w, &app).len() == 1).await;
    bridge.stop().await;
}

/// Goal (FIN-1133 review): while an agent's listing fails, one listing is
/// under way at a time, asked again on its backoff (0.5-1.5 s, then 1-3 s,
/// then 2-6 s), however many listing times pass. Method: every listing
/// failing, listings due every 200 ms; listings asked in 4 s counted.
#[tokio::test]
async fn a_failing_listing_is_one_at_a_time() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    fake.with(|w| w.fail_lists = 1_000);
    let dir = support::dir("notices-listing-outage");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.list_every = Duration::from_millis(200);
    let bridge = support::start(cfg, support::script());
    following(&fake, 1).await;
    let before = fake.with(|w| listings(w));
    tokio::time::sleep(Duration::from_millis(4_000)).await;
    let asked = fake.with(|w| listings(w)) - before;
    assert!(asked <= 4, "{asked} listings asked in 4 s: one at a time, on its backoff");
    bridge.stop().await;
}

/// Goal (FIN-1133; docs/technical-debt-ledger.md): on a platform that
/// refuses the notices socket (one before it: a rolled-back cell answers
/// 401), every chat is read every `NOTICES_REFUSED_SWEEP_MS` instead, so a
/// message is answered within it; no `__live` socket opens. Method: the
/// route refused from the start; a message once the start's sweep read.
#[tokio::test]
async fn a_refused_notices_socket_has_every_chat_read_every_30_s() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let talk = fake.chat("talk", &["juniper"]);
    fake.with(|w| w.refuse_notices = true);
    let dir = support::dir("notices-refused");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    fake.until(WAIT, "the start's sweep", |w| w.reads_of(&talk, "chat") == 1).await;
    let t = Instant::now();
    fake.say(&talk, &person("paul"), json!({ "text": "hello without notices" }));
    let within = fragment_bridge::limits::NOTICES_REFUSED_SWEEP_MS + WAIT;
    fake.until(within, "its reply, read by the next sweep", |w| replies(w, &talk).len() == 1).await;
    eprintln!("refused notices: a message to its reply in {} ms", t.elapsed().as_millis());
    fake.with(|w| assert_eq!((w.notices_opens, w.live_opens), (0, 0), "no notices socket, nor `__live`"));
    bridge.stop().await;
}

/// Goal (FIN-1203): the message that wakes a busy computer is read first,
/// not at its turn among every chat its agents follow: the platform holds
/// a wake's notice its socket was not open to hear, and says it as the
/// socket opens. Method: two agents in 40 chats each, every one
/// subscribed by a first life; asleep, a message in one; a new life, the
/// platform 200 ms away (a hop more than the woken chat's look and read
/// for any other chat's listing). The woken chat is the first chat read
/// (each agent's own `tasks` is read before any); a cell before it
/// (`drop_unheard`) has it read after other chats, at its turn in the
/// sweep, and answered all the same.
#[tokio::test]
async fn a_wakes_notice_has_its_chat_read_first() {
    let agents = ["aspen", "juniper"];
    let fake = Fake::start("127.0.0.1:0", &agents).await;
    for a in agents {
        for i in 0..40 {
            fake.chat(&format!("{a}-chat-{i:02}"), &[a]);
        }
    }
    let woken = fake.chat("m-woken", &["juniper"]);
    let dir = support::dir("notices-wake-first");
    let subscribed = |w: &World| w.fragments.values().filter(|f| !f.subscriptions.is_empty()).count();
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    fake.until(WAIT * 2, "every chat, and each tasks, subscribed", |w| subscribed(w) == 81 + 2).await;
    bridge.stop().await;
    fake.until(WAIT, "its notices socket closed", |w| w.notices_open == 0).await;
    fake.with(|w| w.hop_ms = 200);
    for (wake, drop_unheard) in [(1, false), (2, true)] {
        fake.with(|w| w.drop_unheard = drop_unheard);
        let said = fake.say(&woken, &person("paul"), json!({ "text": format!("wake {wake}") }));
        let from = fake.with(|w| w.reads.len());
        let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
        fake.until(WAIT * 4, "the woken chat's reply", |w| replies(w, &woken).len() == wake).await;
        fake.with(|w| {
            let chats: Vec<&str> = w.reads[from..].iter().filter(|(_, _, c)| c == "chat").map(|(_, f, _)| f.as_str()).collect();
            let first = chats.iter().position(|f| *f == woken).expect("the woken chat read");
            assert_eq!(replies(w, &woken)[wake - 1]["turn"], turn_of("juniper", &woken, seq(&said)));
            match drop_unheard {
                false => assert_eq!(first, 0, "held, its notice has it read first: {:?}", &chats[..4]),
                true => assert!(first > 0, "dropped, it is read at its turn in the sweep: {:?}", &chats[..4]),
            }
        });
        bridge.stop().await;
        fake.until(WAIT, "its notices socket closed", |w| w.notices_open == 0).await;
    }
}
