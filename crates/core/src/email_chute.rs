//! Brain-specific wiki validation, capture identifiers, asset paths and
//! Markdown. Shared mail delivery and sender evidence live in inbound_email.

use fragment_proto::limits;

use crate::inbound_email::{ReceivedEmail, Source};
use crate::mime::clip_utf8;

/// Reserved wiki names that cannot receive email captures (matches `templates/brain/app.mjs`).
const RESERVED_WIKIS: [&str; 2] = ["site", "applib"];

/// Validates a brain wiki segment name (`^[a-z0-9][a-z0-9_-]{0,63}$`, not `site`
/// or `applib`, no `.conflict-`).
pub fn valid_wiki(wiki: &str) -> bool {
    if wiki.is_empty() || wiki.len() > 64 || RESERVED_WIKIS.contains(&wiki) || wiki.contains(".conflict-") {
        return false;
    }
    let bytes = wiki.as_bytes();
    let first_ok = bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit();
    first_ok && bytes.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-')
}

/// Preserve the brain's existing capture IDs and retry behavior.
pub fn external_id(email: &ReceivedEmail) -> String {
    let dedup_hash = &email.fingerprint;
    let slug = slug_of(&email.parsed.subject, 48);
    if slug.is_empty() {
        format!("email-{}", &dedup_hash[..16])
    } else {
        format!("email-{slug}-{}", &dedup_hash[..16])
    }
}

/// Builds an immutable, collision-free asset path under `<wiki>/raw/assets/`.
pub fn asset_path(wiki: &str, date: &str, filename: &str, sha256: &str, ext: &str) -> String {
    asset_path_with_hash_len(wiki, date, filename, sha256, ext, 12)
}

/// Builds a disambiguated asset path with a longer hash prefix when the
/// default 12-char path already exists with different bytes.
pub fn asset_path_disambiguated(wiki: &str, date: &str, filename: &str, sha256: &str, ext: &str) -> String {
    asset_path_with_hash_len(wiki, date, filename, sha256, ext, 24)
}

fn asset_path_with_hash_len(wiki: &str, date: &str, filename: &str, sha256: &str, ext: &str, hash_len: usize) -> String {
    let stem = filename.rsplit_once('.').map(|(s, _)| s).unwrap_or(filename);
    let slug = {
        let s = slug_of(stem, 40);
        if s.is_empty() { "attachment".to_string() } else { s }
    };
    let prefix = &sha256[..hash_len.min(sha256.len())];
    format!("{wiki}/raw/assets/{date}-{slug}-{prefix}.{ext}")
}

fn slug_of(s: &str, max_len: usize) -> String {
    let mut out = String::new();
    let mut last_dash = true;
    for ch in s.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= max_len {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Metadata attached to a saved binary asset for rendering into the email note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedAsset {
    pub filename: String,
    pub path: String,
    pub relative_resource: String,
    pub content_type: String,
    pub size: u64,
    pub sha256: String,
}

/// Renders a prepared message and its saved assets for `brain.ingest`.
pub fn render_email_markdown(email: &ReceivedEmail, forwarding_alias: Option<&str>, saved_assets: &[SavedAsset]) -> String {
    let parsed = &email.parsed;
    let via_forwarding = email.source == Source::Forwarded;
    let mut md = String::new();
    let heading = if parsed.subject.is_empty() { "(No subject)" } else { &parsed.subject };
    md.push_str("# ");
    md.push_str(heading);
    md.push_str("\n\n");

    let from_shown = if !parsed.from_raw.is_empty() { parsed.from_raw.as_str() } else { &email.envelope_from };
    md.push_str("- **From:** ");
    md.push_str(from_shown);
    md.push('\n');
    if !parsed.to.is_empty() {
        md.push_str("- **To:** ");
        md.push_str(&parsed.to.join(", "));
        md.push('\n');
    } else if via_forwarding {
        md.push_str("- **To:** ");
        md.push_str(forwarding_alias.unwrap_or("(forwarding address)"));
        md.push('\n');
    } else if !email.envelope_to.is_empty() {
        md.push_str("- **To:** ");
        md.push_str(&email.envelope_to);
        md.push('\n');
    }
    if !parsed.cc.is_empty() {
        md.push_str("- **Cc:** ");
        md.push_str(&parsed.cc.join(", "));
        md.push('\n');
    }
    if let Some(date) = parsed.occurred_at.as_deref().or(parsed.date_raw.as_deref()) {
        md.push_str("- **Date:** ");
        md.push_str(date);
        md.push('\n');
    }
    if let Some(mid) = &parsed.message_id {
        md.push_str("- **Message-ID:** `");
        md.push_str(mid);
        md.push_str("`\n");
    }
    if let Some(reply_to) = &parsed.in_reply_to {
        md.push_str("- **In-Reply-To:** `");
        md.push_str(reply_to);
        md.push_str("`\n");
    }
    if !parsed.references.is_empty() {
        md.push_str("- **References:** ");
        let refs: Vec<String> = parsed.references.iter().map(|r| format!("`{r}`")).collect();
        md.push_str(&refs.join(" "));
        md.push('\n');
    }
    if via_forwarding {
        md.push_str("- **Delivery:** forwarding address");
        if let Some(alias) = forwarding_alias {
            md.push_str(" (alias: ");
            md.push_str(alias);
            md.push(')');
        }
        md.push('\n');
    }
    md.push('\n');

    if !parsed.body_markdown.is_empty() {
        md.push_str(&parsed.body_markdown);
        md.push('\n');
    } else {
        md.push_str("_(No message body)_\n");
    }

    if !parsed.inline_attachments.is_empty() {
        md.push_str("\n## Inline Attachments\n");
        for att in &parsed.inline_attachments {
            let att_text = &att.text;
            md.push_str("\n### `");
            md.push_str(&att.filename);
            md.push_str("`\n\n");
            if att.extension == "vtt" {
                md.push_str("```vtt\n");
                md.push_str(att_text);
                if !att_text.ends_with('\n') {
                    md.push('\n');
                }
                md.push_str("```\n");
            } else if att.extension == "md" || att.extension == "markdown" {
                md.push_str(att_text);
                md.push('\n');
            } else {
                md.push_str("```text\n");
                md.push_str(att_text);
                if !att_text.ends_with('\n') {
                    md.push('\n');
                }
                md.push_str("```\n");
            }
            if att.truncated {
                md.push_str("\n_(Attachment truncated at size limit.)_\n");
            }
        }
    }

    if !saved_assets.is_empty() || !parsed.skipped_attachments.is_empty() {
        md.push_str("\n## Attachments\n\n");
        for asset in saved_assets {
            md.push_str(&format!(
                "- [[{}|{}]] (`{}`, {} bytes, `sha256:{}` — resource `{}`)\n",
                asset.path, asset.filename, asset.content_type, asset.size, asset.sha256, asset.relative_resource
            ));
        }
        for skipped in &parsed.skipped_attachments {
            md.push_str(&format!("- Skipped `{}` (`{}`): {}\n", skipped.filename, skipped.content_type, skipped.reason));
        }
    }

    let (clipped, was_clipped) = clip_utf8(&md, limits::EMAIL_MARKDOWN_MAX_BYTES - 64);
    if was_clipped {
        format!("{clipped}\n\n_(Message truncated at size limit.)_\n")
    } else {
        clipped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbound_email::{prepare, Address, Delivery};

    #[test]
    fn redacts_forwarding_token_from_rendered_markdown_and_headers() {
        let tok = "abcdefghij2345678901";
        let raw = format!(
            "From: external@org.example\r\n\
             To: brain--a1b2+{tok}@finite.place\r\n\
             Cc: other@org.example, brain--a1b2+{tok}@finite.place\r\n\
             Subject: Forwarded to brain--a1b2+{tok}@finite.place\r\n\r\n\
             Body mentioning {tok} directly.\r\n"
        );
        let env_to = format!("brain--a1b2+{tok}@finite.place");
        let Delivery::Message(mail) = prepare(raw.as_bytes(), "external@org.example", &env_to, Address::Forwarding { token: tok, expected: tok.as_bytes() }, 0).unwrap() else {
            panic!("expected forwarded mail");
        };
        let md = render_email_markdown(&mail, Some("comms@hrf.org"), &[]);
        assert!(!external_id(&mail).contains(tok));
        assert!(!md.contains(tok), "secret token leaked into markdown: {md}");
        assert!(md.contains("[redacted]"));
    }
}
