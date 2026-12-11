//! The wake notices a computer's guest had no notices socket open to hear
//! (docs/computers.md, `GET /api/computer/notices`): the record that woke
//! a computer asleep is posted before its guest is up. Held, they are said
//! as its running start's socket opens, after its `computer`, so its
//! bridge reads the chat that woke it at once, not after every chat its
//! agents follow (FIN-1203: 9 to 11 s behind 200 chats, the platform
//! 100 ms away, against 1.4 s held). A hint, never a delivery: the bridge
//! still reads every chat once at each opening, so one lost costs only
//! that wait.

/// Chats held at once: past it, the oldest goes first. More than a
/// computer's agents' chats have news in one wake's few seconds; each
/// frame is a few hundred bytes.
pub const UNHEARD_MAX: usize = 64;

/// Notices held, the newest last, one per agent's chat: the bridge reads
/// a chat from its cursor, so a second notice of it says nothing more.
#[derive(Default, Debug)]
pub struct Unheard {
    held: Vec<(Chat, String)>,
}

/// An agent (its identity, as the notice names it) and its fragment's channel.
#[derive(PartialEq, Eq, Debug)]
struct Chat {
    agent: String,
    fragment: String,
    channel: String,
}

impl Unheard {
    /// Holds `frame`, the notice of `channel` of `fragment` for `agent`:
    /// an older one of the same chat is dropped, and past `UNHEARD_MAX`
    /// the oldest.
    pub fn hold(&mut self, agent: &str, fragment: &str, channel: &str, frame: &str) {
        let chat = Chat { agent: agent.to_string(), fragment: fragment.to_string(), channel: channel.to_string() };
        self.held.retain(|(c, _)| *c != chat);
        if self.held.len() == UNHEARD_MAX {
            self.held.remove(0);
        }
        self.held.push((chat, frame.to_string()));
        debug_assert!(self.held.len() <= UNHEARD_MAX);
    }

    /// Every notice held, oldest first, each with its agent: none is held
    /// after. The caller says only those of an agent its computer still runs.
    pub fn take(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.held).into_iter().map(|(c, frame)| (c.agent, frame)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(fragment: &str, seq: u64) -> String {
        format!(r#"{{"type":"posted","agent":"npub1a","fragment":"{fragment}","channel":"chat","seq":{seq}}}"#)
    }

    #[test]
    fn held_notices_are_taken_once_in_their_order() {
        let mut u = Unheard::default();
        u.hold("npub1a", "talk", "chat", &frame("talk", 1));
        u.hold("npub1b", "talk", "chat", &frame("talk", 1));
        u.hold("npub1a", "npub1a-home", "tasks", &frame("npub1a-home", 4));
        let taken = u.take();
        assert_eq!(taken.iter().map(|(a, _)| a.as_str()).collect::<Vec<_>>(), ["npub1a", "npub1b", "npub1a"]);
        assert_eq!(taken[0].1, frame("talk", 1));
        assert!(u.take().is_empty(), "taken, none is held");
    }

    #[test]
    fn a_chat_is_held_once_by_its_newest_notice() {
        let mut u = Unheard::default();
        u.hold("npub1a", "talk", "chat", &frame("talk", 1));
        u.hold("npub1a", "other", "chat", &frame("other", 1));
        u.hold("npub1a", "talk", "chat", &frame("talk", 2));
        assert_eq!(u.take(), [("npub1a".to_string(), frame("other", 1)), ("npub1a".to_string(), frame("talk", 2))]);
    }

    #[test]
    fn past_its_bound_the_oldest_goes() {
        let mut u = Unheard::default();
        for i in 0..UNHEARD_MAX + 3 {
            let chat = format!("chat-{i}");
            u.hold("npub1a", &chat, "chat", &frame(&chat, 1));
        }
        let taken = u.take();
        assert_eq!(taken.len(), UNHEARD_MAX);
        assert_eq!(taken[0].1, frame("chat-3", 1));
        assert_eq!(taken[UNHEARD_MAX - 1].1, frame(&format!("chat-{}", UNHEARD_MAX + 2), 1));
    }
}
