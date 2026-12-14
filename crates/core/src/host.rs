//! Where an agent runs (docs/MODEL.md, "Where each fact lives"): one of its
//! owner's computers, which runs an image's runtime, or the platform,
//! which runs its own (docs/cloudflare-v1.md, decision 15). Its agent
//! fragment keeps it (`host`); a record for the agent goes to that
//! fragment, which hands the turn to its host, the one place the two
//! differ.

use fragment_proto::computer::valid_computer_id;

/// The platform's text as a host.
pub const PLATFORM: &str = "platform";

/// An agent's host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Host {
    /// One of its owner's computers, by its id (`computer:<24 hex>`).
    Computer(String),
    /// The platform: its runtime object (cell/src/finite_agent.rs).
    Platform,
}

impl Host {
    /// A host from its text, as `text` writes it: none for any other.
    pub fn parse(text: &str) -> Option<Host> {
        match text {
            PLATFORM => Some(Host::Platform),
            id if valid_computer_id(id) => Some(Host::Computer(id.to_string())),
            _ => None,
        }
    }

    /// Its text, as its agent fragment keeps it.
    pub fn text(&self) -> &str {
        match self {
            Host::Computer(id) => id,
            Host::Platform => PLATFORM,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: a host reads back as it was written, and no other text is one
    /// (a computer's id is `computer:` and 24 hex, so none is `platform`).
    #[test]
    fn a_host_reads_back_as_written_and_nothing_else_is_one() {
        let computer = format!("computer:{}", "ab".repeat(12));
        for host in [Host::Computer(computer.clone()), Host::Platform] {
            assert_eq!(Host::parse(host.text()), Some(host.clone()));
        }
        assert_eq!(Host::parse(&computer), Some(Host::Computer(computer)));
        for other in ["", "Platform", "platform ", "computer:", "computer:abc", "finite:juniper--x1"] {
            assert_eq!(Host::parse(other), None, "{other:?}");
        }
    }
}
