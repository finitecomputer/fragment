//! A reply's audience and thread come from the received message alone.
//! Keep these beside the message so a draft can supply only the plain text.
use fragment_proto::{AgentMail, AgentMailSettings, AgentMailState, AgentReplyMode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::inbound_email::{ReceivedEmail, Source};
use crate::{mail, mime};

#[derive(Serialize, Deserialize)]
pub struct Letter {
    pub mail: AgentMail,
    parent: Option<String>,
    references: Vec<String>,
}

impl Letter {
    pub fn received(input: ReceivedEmail, address: String, id: String, now: i64) -> Result<Self, &'static str> {
        let Source::Direct { sender } = input.source else {
            return Err("use the agent's own address");
        };
        if sender.eq_ignore_ascii_case(&address) || !mail::valid_address(&sender) {
            return Err("invalid sender for agent mail");
        }
        let p = input.parsed;
        let mut cc = Vec::new();
        for raw in p.to.iter().chain(&p.cc) {
            let recipient = mime::extract_first_email(raw).ok_or("cannot identify a reply-all recipient")?;
            if recipient != sender && !recipient.eq_ignore_ascii_case(&address) && !cc.contains(&recipient) {
                cc.push(recipient);
                // Cloudflare Email Sending counts To, Cc and Bcc together.
                if cc.len() + 1 > 50 {
                    return Err("too many recipients to reply to everyone");
                }
            }
        }

        let attachments = p
            .inline_attachments
            .into_iter()
            .map(|a| a.filename)
            .chain(p.binary_attachments.into_iter().map(|a| a.filename))
            .chain(p.skipped_attachments.into_iter().map(|a| a.filename))
            .collect();
        let text = if p.body_plain.is_empty() { p.body_markdown } else { p.body_plain };
        if text.len() > fragment_proto::limits::EMAIL_MARKDOWN_MAX_BYTES {
            return Err("email text exceeds the mailbox size limit");
        }
        let subject = if p.subject.is_empty() { "(no subject)".into() } else { p.subject };
        let mail = AgentMail {
            id,
            address,
            sender,
            cc,
            subject,
            text,
            attachments,
            received_at: now,
            state: AgentMailState::Received,
            draft: None,
            sent_at: None,
        };
        // Never reflect raw MIME headers. Only individual bare ids can go
        // inside the angle brackets of References and In-Reply-To.
        let valid = |s: &String| s.is_ascii() && mail::valid_address(s);
        let parent = p.message_id.filter(valid);
        let references = p.references.into_iter().filter(valid).collect();
        Ok(Self { mail, parent, references })
    }

    /// Evaluate the envelope used by reply(), including the original sender.
    /// An inbound sender grant never implies permission to send to that person.
    pub fn may_auto_reply(&self, settings: &AgentMailSettings) -> bool {
        settings.enabled
            && match settings.reply_mode.unwrap_or_default() {
                AgentReplyMode::Ask => false,
                AgentReplyMode::Trusted => std::iter::once(&self.mail.sender)
                    .chain(&self.mail.cc)
                    .all(|address| crate::inbound_email::sender_matches_allowlist(address, &settings.trusted_recipients)),
                AgentReplyMode::Anyone => true,
            }
    }

    pub fn reply(&self, text: &str) -> Result<Value, String> {
        if text.trim().is_empty() || text.len() > mail::TEXT_MAX_BYTES {
            return Err(format!("a reply needs text, at most {} bytes", mail::TEXT_MAX_BYTES));
        }
        let m = &self.mail;
        let mut headers = json!({"Auto-Submitted": "auto-replied"});
        if let Some(parent) = &self.parent {
            headers["In-Reply-To"] = json!(format!("<{parent}>"));
            headers["References"] = json!(self
                .references
                .iter()
                .filter(|id| *id != parent)
                .chain(std::iter::once(parent))
                .map(|id| format!("<{id}>"))
                .collect::<Vec<_>>()
                .join(" "));
        }
        let subject = if m.subject.get(..3).is_some_and(|prefix| prefix.eq_ignore_ascii_case("re:")) {
            m.subject.clone()
        } else {
            format!("Re: {}", m.subject)
        };
        let mut message = json!({"from": m.address, "to": m.sender, "subject": subject, "text": text, "headers": headers});
        if !m.cc.is_empty() {
            message["cc"] = json!(m.cc);
        }
        Ok(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbound_email::{prepare, Address, Delivery};

    fn received(headers: &str) -> Letter {
        let raw = format!(
            "Authentication-Results: mx; dmarc=pass header.from=example.com\r\nFrom: Sam <sam@example.com>\r\n{headers}\r\n\r\nForwarded message\r\nTo: private@example.com"
        );
        let Delivery::Message(m) = prepare(raw.as_bytes(), "sam@example.com", "agent@site.test", Address::Direct, 0).unwrap() else {
            panic!()
        };
        Letter::received(*m, "agent@site.test".into(), "opaque".into(), 1).unwrap()
    }

    #[test]
    fn reply_all_keeps_the_thread_and_excludes_self_duplicates_bcc_and_quoted_addresses() {
        let letter = received("To: Lee <Lee@example.com>, SAM@example.com\r\nCc: AGENT@site.test, lee@example.com, bob@example.com\r\nBcc: hidden@example.com\r\nSubject: Re: Plans\r\nMessage-ID: <p@example.com>\r\nReferences: <a@example.com> <p@example.com>");
        let saved = serde_json::to_string(&letter).unwrap();
        let again: Letter = serde_json::from_str(&saved).unwrap();
        assert_eq!(
            again.reply("Yes").unwrap(),
            json!({
                "from": "agent@site.test", "to": "sam@example.com", "cc": ["lee@example.com", "bob@example.com"],
                "subject": "Re: Plans", "text": "Yes",
                "headers": {"In-Reply-To": "<p@example.com>", "References": "<a@example.com> <p@example.com>", "Auto-Submitted": "auto-replied"}
            })
        );
    }

    #[test]
    fn auto_reply_needs_the_entire_audience_and_a_separate_opt_in() {
        let mut settings: fragment_proto::AgentMailSettings =
            serde_json::from_value(json!({"enabled": true, "allowedSenders": ["@example.com", "@studio.test"]})).unwrap();
        let letter = received("To: agent@site.test, jane@studio.test\r\nCc: guest@outside.test");
        let mut value = json!(settings);
        assert_eq!(settings.reply_mode, None);
        assert!(!letter.may_auto_reply(&settings));
        value["replyMode"] = json!("trusted");
        value["trustedRecipients"] = json!(["sam@example.com", "@studio.test"]);
        settings = serde_json::from_value(value.clone()).unwrap();
        assert!(!letter.may_auto_reply(&settings));
        settings.trusted_recipients.push("guest@outside.test".into());
        assert!(letter.may_auto_reply(&settings));
        settings.trusted_recipients.remove(0);
        assert!(!letter.may_auto_reply(&settings));
        value["replyMode"] = json!("anyone");
        settings = serde_json::from_value(value.clone()).unwrap();
        assert!(letter.may_auto_reply(&settings));
        settings.enabled = false;
        assert!(!letter.may_auto_reply(&settings));
        value["replyMode"] = json!("sometimes");
        assert!(serde_json::from_value::<fragment_proto::AgentMailSettings>(value).is_err());
    }

    #[test]
    fn a_forward_replies_only_to_the_forwarder_and_reflects_no_malformed_id() {
        let letter = received("Subject: Fwd: Plans\r\nTo: agent@site.test\r\nMessage-ID: <bad><id@example.com>");
        let sent = letter.reply("Done").unwrap();
        assert_eq!(sent["to"], "sam@example.com");
        assert!(sent.get("cc").is_none());
        assert_eq!(sent["headers"], json!({"Auto-Submitted":"auto-replied"}));
        assert!(letter.reply(" ").is_err());
        assert!(letter.reply(&"x".repeat(mail::TEXT_MAX_BYTES + 1)).is_err());
    }
}
