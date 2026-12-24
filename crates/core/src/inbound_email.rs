//! Inbound mail for fragments. The envelope selects the fragment. Neither
//! a verified sender nor possession of a forwarding address grants a role.
//! The receiving fragment decides what it can accept and do with a message.

use fragment_proto::{limits, valid_fragment_name, GmailConfirmation};

use crate::blob::sha256_hex;
use crate::mail::valid_address;
use crate::mime::{clip_utf8, extract_first_email, ParsedEmail};

/// Maximum allowed length for a forwarding alias metadata field.
pub const FORWARDING_ALIAS_MAX_BYTES: usize = 320;

/// RFC 5321 §4.5.3.1.1 maximum length of an SMTP local-part (before `@`).
pub const SMTP_LOCAL_PART_MAX_BYTES: usize = 64;

/// Length of a rotatable forwarding token in lowercase base32 (`a-z2-7`):
/// 20 chars = 100 bits of cryptographic entropy, leaving up to 43 chars for
/// `<prefix><fragment>` within the 64-byte SMTP local-part limit.
pub const FORWARDING_TOKEN_LEN: usize = 20;

/// Encodes 13 random bytes into a 20-character lowercase base32 (`a-z2-7`)
/// token with 100 bits of entropy.
pub fn encode_forwarding_token(random: &[u8; 13]) -> String {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut out = String::with_capacity(FORWARDING_TOKEN_LEN);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for &b in random {
        buf = (buf << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 && out.len() < FORWARDING_TOKEN_LEN {
            bits -= 5;
            let idx = ((buf >> bits) & 0x1f) as usize;
            out.push(ALPHABET[idx] as char);
        }
    }
    out
}

/// Whether the clean team address `<prefix><fragment>` fits within the 64-byte
/// SMTP local-part limit.
pub fn clean_address_fits(fragment: &str, prefix: Option<&str>) -> bool {
    let p = prefix.unwrap_or("");
    p.len().saturating_add(fragment.len()) <= SMTP_LOCAL_PART_MAX_BYTES
}

/// Whether a rotatable forwarding address `<prefix><fragment>+<token>` fits
/// within the 64-byte SMTP local-part limit.
pub fn forwarding_address_fits(fragment: &str, prefix: Option<&str>) -> bool {
    let p = prefix.unwrap_or("");
    p.len().saturating_add(fragment.len()).saturating_add(1).saturating_add(FORWARDING_TOKEN_LEN) <= SMTP_LOCAL_PART_MAX_BYTES
}

/// Parsed destination of an inbound email recipient.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipient {
    pub fragment: String,
    pub token: Option<String>,
}

/// Validates an inbound email domain (e.g. `finite.place`, `finite.build`,
/// `fragment.localhost`): lowercase DNS name with at least one dot.
pub fn valid_domain(domain: &str) -> bool {
    let d = domain.trim();
    if d.is_empty() || d.len() > 253 || !d.contains('.') || d.starts_with('.') || d.ends_with('.') {
        return false;
    }
    d.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

/// Validates an optional local-part prefix for preview/branch email routing
/// (e.g. `p5.` or `p5--`).
pub fn valid_prefix(prefix: &str) -> bool {
    !prefix.is_empty()
        && prefix.len() <= 32
        && prefix.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.' | b'_'))
        && !prefix.contains('+')
        && !prefix.starts_with('.')
}

/// Formats the clean team address and optional rotatable forwarding address for
/// `fragment` on `domain`, omitting any forwarding address whose local-part
/// would exceed the 64-byte SMTP limit.
pub fn format_addresses(fragment: &str, domain: &str, prefix: Option<&str>, token: Option<&str>) -> (String, Option<String>) {
    let p = prefix.unwrap_or("");
    let clean = format!("{p}{fragment}@{domain}");
    let forwarding = token.and_then(|t| {
        let local = format!("{p}{fragment}+{t}");
        (local.len() <= SMTP_LOCAL_PART_MAX_BYTES).then(|| format!("{local}@{domain}"))
    });
    (clean, forwarding)
}

/// Parses an SMTP envelope recipient (`to`) against this deployment's inbound
/// email `domain`, optional local-part `prefix`, and optional `branch_suffix`
/// (`--<branch>`).
pub fn parse_recipient(to: &str, domain: &str, prefix: Option<&str>, branch_suffix: Option<&str>) -> Option<Recipient> {
    let cleaned = to.trim().trim_start_matches('<').trim_end_matches('>').trim().to_ascii_lowercase();
    let (local, host) = cleaned.split_once('@')?;
    if host != domain.to_ascii_lowercase() || local.is_empty() {
        return None;
    }
    let after_prefix = match prefix {
        Some(p) if !p.is_empty() => local.strip_prefix(&p.to_ascii_lowercase())?,
        _ => local,
    };
    let (target_part, token) = match after_prefix.split_once('+') {
        Some((base, tok)) => {
            if tok.is_empty() || tok.len() > 128 || !tok.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
                return None;
            }
            (base, Some(tok.to_string()))
        }
        None => (after_prefix, None),
    };
    let fragment = if valid_fragment_name(target_part) {
        target_part.to_string()
    } else {
        let suffix = branch_suffix?;
        let base = target_part.strip_suffix(&suffix.to_ascii_lowercase())?;
        if valid_fragment_name(base) {
            base.to_string()
        } else {
            return None;
        }
    };
    Some(Recipient { fragment, token })
}

/// Normalizes and validates owner-configured extra allowed senders: either an
/// exact email (`alice@hrf.org`) or a domain (`@hrf.org`).
pub fn normalize_allowed_senders(raw: &[String]) -> Result<Vec<String>, String> {
    if raw.len() > limits::EMAIL_ALLOWED_SENDERS_MAX {
        return Err(format!("at most {} allowed senders/domains per address", limits::EMAIL_ALLOWED_SENDERS_MAX));
    }
    let mut out = Vec::with_capacity(raw.len());
    for entry in raw {
        let s = entry.trim().to_ascii_lowercase();
        if s.is_empty() {
            continue;
        }
        if let Some(dom) = s.strip_prefix('@') {
            if !valid_domain(dom) {
                return Err(format!("invalid allowed domain {entry:?}: use @example.org"));
            }
        } else if !valid_address(&s) {
            return Err(format!("invalid allowed sender {entry:?}: use an email address (alice@example.org) or domain (@example.org)"));
        }
        if !out.contains(&s) {
            out.push(s);
        }
    }
    if out.len() > limits::EMAIL_ALLOWED_SENDERS_MAX {
        return Err(format!("at most {} allowed senders/domains per address", limits::EMAIL_ALLOWED_SENDERS_MAX));
    }
    Ok(out)
}

/// Whether `sender_email` (lowercased) matches any entry in `allowlist`.
pub fn sender_matches_allowlist(sender_email: &str, allowlist: &[String]) -> bool {
    let sender = sender_email.trim().to_ascii_lowercase();
    if !valid_address(&sender) {
        return false;
    }
    allowlist.iter().any(|rule| {
        if rule.starts_with('@') {
            sender.ends_with(rule.as_str())
        } else {
            sender == *rule
        }
    })
}

/// Validates and extracts the authenticated sender email using ONLY the
/// topmost `Authentication-Results` header (added by our receiving edge MTA,
/// e.g. Cloudflare Email Routing). Fails closed when positive, aligned
/// authentication is absent or failing.
fn authenticated_sender(envelope_from: &str, header_from: Option<&str>, auth_results: &[String]) -> Result<String, &'static str> {
    let env_addr = extract_first_email(envelope_from);
    let hdr_addr = header_from.and_then(extract_first_email);

    // Only trust the topmost Authentication-Results header (first in header
    // order, prepended by our receiving edge MTA). Lower headers may be forged
    // by the sender or intermediate relays.
    let Some(top_auth) = auth_results.first().map(|s| s.trim()).filter(|s| !s.is_empty()) else {
        return Err("missing sender authentication results");
    };
    let parsed_auth = parse_top_auth_results(top_auth);

    if parsed_auth.dmarc_fail {
        return Err("sender failed DMARC authentication");
    }

    // Determine claimed sender and verify aligned authentication.
    match (env_addr, hdr_addr) {
        (Some(env), Some(hdr)) => {
            let hdr_domain = email_domain(&hdr).ok_or("invalid From header address")?;
            if parsed_auth.dmarc_pass {
                if let Some(ref dmarc_from) = parsed_auth.dmarc_header_from {
                    if !domains_aligned(hdr_domain, dmarc_from) {
                        return Err("DMARC header.from does not align with From header");
                    }
                }
                return Ok(hdr);
            }
            if parsed_auth.dkim_pass_domains.iter().any(|d| domains_aligned(hdr_domain, d)) {
                return Ok(hdr);
            }
            if env == hdr && parsed_auth.spf_pass {
                return Ok(env);
            }
            Err("sender failed aligned SPF/DKIM/DMARC authentication")
        }
        (Some(env), None) => {
            if parsed_auth.spf_pass {
                Ok(env)
            } else {
                Err("sender failed SPF authentication")
            }
        }
        (None, Some(hdr)) => {
            let hdr_domain = email_domain(&hdr).ok_or("invalid From header address")?;
            if parsed_auth.dmarc_pass {
                if let Some(ref dmarc_from) = parsed_auth.dmarc_header_from {
                    if !domains_aligned(hdr_domain, dmarc_from) {
                        return Err("DMARC header.from does not align with From header");
                    }
                }
                return Ok(hdr);
            }
            if parsed_auth.dkim_pass_domains.iter().any(|d| domains_aligned(hdr_domain, d)) {
                return Ok(hdr);
            }
            Err("sender failed aligned DKIM/DMARC authentication")
        }
        (None, None) => Err("missing or invalid sender email address"),
    }
}

#[derive(Default)]
struct TopAuthResults {
    spf_pass: bool,
    dmarc_pass: bool,
    dmarc_fail: bool,
    dmarc_header_from: Option<String>,
    dkim_pass_domains: Vec<String>,
}

fn parse_top_auth_results(header: &str) -> TopAuthResults {
    let mut out = TopAuthResults::default();
    let cleaned = strip_rfc8601_comments(header);
    // RFC 8601: `authserv-id ; resinfo ; resinfo ...` — skip the authserv-id
    // segment before the first `;`.
    let mut parts = cleaned.split(';');
    let _authserv_id = parts.next();
    for raw_clause in parts {
        let clause = raw_clause.trim().to_ascii_lowercase();
        if clause.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = clause.split_whitespace().collect();
        let Some(&first) = tokens.first() else { continue };
        if first == "spf=pass" {
            out.spf_pass = true;
        } else if first == "dmarc=pass" {
            out.dmarc_pass = true;
            if let Some(d) = extract_auth_prop(&tokens[1..], "header.from=") {
                out.dmarc_header_from = Some(d);
            }
        } else if first == "dmarc=fail" {
            out.dmarc_fail = true;
        } else if first == "dkim=pass" {
            if let Some(d) = extract_auth_prop(&tokens[1..], "header.d=") {
                out.dkim_pass_domains.push(d);
            }
        }
    }
    out
}

fn strip_rfc8601_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut depth = 0usize;
    for ch in input.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

fn extract_auth_prop(tokens: &[&str], prefix: &str) -> Option<String> {
    for tok in tokens {
        if let Some(val) = tok.strip_prefix(prefix) {
            let trimmed = val.trim_matches(|c| matches!(c, '"' | '\'' | '<' | '>' | ';' | ','));
            let domain = trimmed.strip_prefix('@').unwrap_or(trimmed);
            if valid_domain(domain) {
                return Some(domain.to_string());
            }
        }
    }
    None
}

fn email_domain(addr: &str) -> Option<&str> {
    let (_, dom) = addr.rsplit_once('@')?;
    valid_domain(dom).then_some(dom)
}

/// Checks whether a signing/DMARC domain (`auth_domain`) aligns with the
/// claimed RFC 5322 `From:` domain (`from_domain`): exact match or `auth_domain`
/// is a valid multi-label parent/subdomain match (`sub.example.org` <-> `example.org`).
fn domains_aligned(from_domain: &str, auth_domain: &str) -> bool {
    if !valid_domain(from_domain) || !valid_domain(auth_domain) {
        return false;
    }
    if from_domain == auth_domain {
        return true;
    }
    // Relaxed alignment: e.g. `mail.hrf.org` signed by `hrf.org` (or vice versa
    // only when `from_domain` is a subdomain of `auth_domain`). Never let a
    // third-party subdomain sign for the apex, only exact or apex signing for subdomain.
    from_domain.ends_with(&format!(".{auth_domain}"))
}

/// Detects an authenticated Gmail forwarding confirmation email sent to a
/// fragment's rotatable forwarding address so it can be captured privately for
/// the owner before reaching a consumer.
fn detect_gmail_confirmation(envelope_from: &str, parsed: &ParsedEmail, now_ms: i64) -> Option<GmailConfirmation> {
    // Require positive, aligned Google authentication before classifying as a
    // Gmail forwarding confirmation so arbitrary external senders cannot spoof
    // a phishing link into the owner's verification banner.
    let auth_sender = authenticated_sender(envelope_from, parsed.from_address.as_deref(), &parsed.authentication_results).ok()?;
    let is_google_forwarding_sender = auth_sender == "forwarding-noreply@google.com"
        || (auth_sender == "mail-noreply@google.com" && parsed.subject.to_ascii_lowercase().contains("forwarding confirmation"));
    if !is_google_forwarding_sender {
        return None;
    }

    let search_text = if !parsed.body_plain.is_empty() {
        &parsed.body_plain
    } else {
        &parsed.body_markdown
    };

    let confirmation_url = extract_gmail_confirmation_url(search_text);
    let confirmation_code = extract_gmail_confirmation_code(search_text);
    if confirmation_url.is_none() && confirmation_code.is_none() {
        return None;
    }
    let (excerpt, _) = clip_utf8(search_text.trim(), 500);

    Some(GmailConfirmation {
        from: auth_sender,
        subject: if parsed.subject.is_empty() { "Gmail Forwarding Confirmation".into() } else { parsed.subject.clone() },
        confirmation_url,
        confirmation_code,
        body_excerpt: excerpt,
        received_at: now_ms,
        expires_at: now_ms.saturating_add(limits::EMAIL_GMAIL_CONFIRMATION_TTL_MS),
    })
}

fn extract_gmail_confirmation_url(text: &str) -> Option<String> {
    for tok in text.split_whitespace() {
        let trimmed = tok.trim_matches(|c| matches!(c, '<' | '>' | '(' | ')' | '[' | ']' | ',' | '.' | ';' | '"' | '\''));
        if !trimmed.starts_with("https://") {
            continue;
        }
        let Ok(url) = url::Url::parse(trimmed) else { continue };
        let Some(host) = url.host_str() else { continue };
        let host_l = host.to_ascii_lowercase();
        let allowed_host = matches!(
            host_l.as_str(),
            "mail-settings.google.com" | "isolated.mail.google.com" | "mail.google.com"
        );
        if allowed_host && url.path().starts_with("/mail/vf-") {
            return Some(trimmed.to_string());
        }
    }
    None
}

fn extract_gmail_confirmation_code(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    for marker in ["confirmation code:", "confirmation code"] {
        if let Some(pos) = lower.find(marker) {
            let after = &text[pos + marker.len()..];
            for tok in after.split_whitespace().take(4) {
                let digits = tok.trim_matches(|c: char| !c.is_ascii_alphanumeric());
                if digits.len() >= 6 && digits.len() <= 16 && digits.bytes().all(|b| b.is_ascii_digit()) {
                    return Some(digits.to_string());
                }
            }
        }
    }
    None
}

/// Authentication evidence for the recipient's own permission check.
/// Forwarding proves only possession of the address, never the sender's identity.
#[derive(Debug, PartialEq, Eq)]
pub enum Source {
    Direct { sender: String },
    Forwarded,
}

/// The only input to a consumer. No raw transport payload or forwarding
/// credential is needed to save a message or follow its thread.
#[derive(Debug)]
pub struct ReceivedEmail {
    pub source: Source,
    pub envelope_from: String,
    pub envelope_to: String,
    pub parsed: ParsedEmail,
    /// Stable across retries. The recipient chooses its own deduplication scope.
    pub fingerprint: String,
}

/// A forwarding setup message stays private to the owner.
#[derive(Debug)]
pub enum Delivery {
    Message(Box<ReceivedEmail>),
    Confirmation(GmailConfirmation),
}

pub enum Address<'a> {
    Direct,
    Forwarding { token: &'a str, expected: &'a [u8] },
}

/// The provider must supply its own topmost Authentication-Results header.
pub fn prepare(raw: &[u8], from: &str, to: &str, address: Address<'_>, now: i64) -> Result<Delivery, &'static str> {
    let verified_token = match address {
        Address::Direct => None,
        Address::Forwarding { token, expected } => {
            if token.is_empty() || !crate::levers::constant_time_eq(token.as_bytes(), expected) {
                return Err("invalid or revoked forwarding address");
            }
            Some(token)
        }
    };
    let mut parsed = crate::mime::parse_email(raw)?;
    let source = match verified_token {
        Some(_) => {
            if let Some(confirmation) = detect_gmail_confirmation(from, &parsed, now) {
                return Ok(Delivery::Confirmation(confirmation));
            }
            Source::Forwarded
        }
        None => Source::Direct {
            sender: authenticated_sender(from, parsed.from_address.as_deref(), &parsed.authentication_results)?,
        },
    };
    // Preserve the existing fallback hash even when the message mentions the
    // forwarding address. No consumer needs the raw authentication headers.
    let fingerprint = fingerprint(&parsed, from);
    parsed.authentication_results.clear();
    let mut mail = ReceivedEmail { source, envelope_from: from.into(), envelope_to: to.into(), parsed, fingerprint };
    if let Some(token) = verified_token {
        mail.redact(token);
    }
    Ok(Delivery::Message(Box::new(mail)))
}

impl ReceivedEmail {
    // Redact before any consumer derives titles, paths, or search entries.
    fn redact(&mut self, token: &str) {
        let clean = |s: &mut String| redact_forwarding_secret(s, token);
        clean(&mut self.envelope_from);
        clean(&mut self.envelope_to);
        let p = &mut self.parsed;
        clean(&mut p.subject);
        clean(&mut p.from_raw);
        clean(&mut p.body_markdown);
        clean(&mut p.body_plain);
        for field in [&mut p.from_address, &mut p.date_raw, &mut p.message_id, &mut p.in_reply_to].into_iter().flatten() {
            clean(field);
        }
        for field in p.to.iter_mut().chain(&mut p.cc).chain(&mut p.references) {
            clean(field);
        }
        for att in &mut p.inline_attachments {
            clean(&mut att.filename);
            clean(&mut att.content_type);
            clean(&mut att.text);
        }
        for att in &mut p.binary_attachments {
            clean(&mut att.filename);
        }
        for att in &mut p.skipped_attachments {
            clean(&mut att.filename);
            clean(&mut att.content_type);
            clean(&mut att.reason);
        }
    }
}

fn redact_forwarding_secret(text: &mut String, token: &str) {
    if token.is_empty() {
        return;
    }
    let needle = token.to_ascii_lowercase();
    let lower = text.to_ascii_lowercase();
    if !lower.contains(&needle) {
        return;
    }
    // Note: `to_ascii_lowercase()` preserves byte lengths for all UTF-8 chars,
    // so byte indices in `lower` are exact byte indices in `text`.
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    while let Some(rel) = lower[cursor..].find(&needle) {
        let start = cursor + rel;
        out.push_str(&text[cursor..start]);
        out.push_str("[redacted]");
        cursor = start + needle.len();
    }
    out.push_str(&text[cursor..]);
    *text = out;
}

/// The Message-ID or a canonical fallback including attachment contents.
fn fingerprint(parsed: &ParsedEmail, envelope_from: &str) -> String {
    match parsed.message_id.as_deref() {
        Some(mid) => sha256_hex(format!("mid:{mid}").as_bytes()),
        None => {
            let mut fallback = format!(
                "no-mid\0{}\0{}\0{}\0{}",
                parsed.from_address.as_deref().unwrap_or(envelope_from),
                parsed.date_raw.as_deref().unwrap_or(""),
                parsed.subject,
                parsed.body_markdown
            );
            for att in &parsed.inline_attachments {
                fallback.push('\0');
                fallback.push_str("inline:");
                fallback.push_str(&att.filename);
                fallback.push(':');
                fallback.push_str(&sha256_hex(att.text.as_bytes()));
            }
            for att in &parsed.binary_attachments {
                fallback.push('\0');
                fallback.push_str("bin:");
                fallback.push_str(&att.filename);
                fallback.push(':');
                fallback.push_str(&sha256_hex(&att.bytes));
            }
            sha256_hex(fallback.as_bytes())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mime::parse_email;

    #[test]
    fn parses_clean_and_forwarding_recipients_with_optional_prefix_and_branch() {
        assert_eq!(
            parse_recipient("grants--k3x9@finite.place", "finite.place", None, None),
            Some(Recipient { fragment: "grants--k3x9".into(), token: None })
        );
        assert_eq!(
            parse_recipient("Grants--K3X9+9f4a2c8b@FINITE.PLACE", "finite.place", None, None),
            Some(Recipient { fragment: "grants--k3x9".into(), token: Some("9f4a2c8b".into()) })
        );
        // Branch suffix fallback when no prefix is configured.
        assert_eq!(
            parse_recipient("grants--k3x9--preview+tok123@finite.build", "finite.build", None, Some("--preview")),
            Some(Recipient { fragment: "grants--k3x9".into(), token: Some("tok123".into()) })
        );
        // Optional prefix configured for a preview branch.
        assert_eq!(
            parse_recipient("p5.grants--k3x9+abc@finite.build", "finite.build", Some("p5."), None),
            Some(Recipient { fragment: "grants--k3x9".into(), token: Some("abc".into()) })
        );
        assert_eq!(parse_recipient("grants--k3x9@finite.build", "finite.build", Some("p5."), None), None);
        // Wrong domain or invalid fragment name rejected.
        assert_eq!(parse_recipient("grants--k3x9@other.com", "finite.place", None, None), None);
        assert_eq!(parse_recipient("not-a-fragment@finite.place", "finite.place", None, None), None);
        assert_eq!(parse_recipient("grants--k3x9+@finite.place", "finite.place", None, None), None);
    }

    #[test]
    fn allowlist_validates_and_matches_emails_and_domains() {
        let list = normalize_allowed_senders(&["Alice@HRF.org".into(), "@Partners.org".into(), "alice@hrf.org".into()]).unwrap();
        assert_eq!(list, vec!["alice@hrf.org", "@partners.org"]);
        assert!(sender_matches_allowlist("alice@hrf.org", &list));
        assert!(sender_matches_allowlist("bob@partners.org", &list));
        assert!(!sender_matches_allowlist("bob@evilpartners.org", &list));
        assert!(!sender_matches_allowlist("bob@hrf.org", &list));
        assert!(normalize_allowed_senders(&["@notadomain".into()]).is_err());
        assert!(normalize_allowed_senders(&["bad address".into()]).is_err());
    }

    #[test]
    fn authenticated_sender_requires_topmost_aligned_auth_and_blocks_spoofing() {
        // Fails closed when no Authentication-Results header is present.
        assert!(authenticated_sender("alice@hrf.org", Some("Alice <alice@hrf.org>"), &[]).is_err());
        // Aligned SPF pass with matching envelope & From succeeds.
        assert_eq!(
            authenticated_sender(
                "alice@hrf.org",
                Some("Alice <alice@hrf.org>"),
                &["mx.cloudflare.net; spf=pass smtp.mailfrom=alice@hrf.org".into()],
            ),
            Ok("alice@hrf.org".into())
        );
        // Spoofed MIME From with SPF pass on attacker's envelope fails.
        assert!(authenticated_sender(
            "attacker@evil.com",
            Some("alice@hrf.org"),
            &["mx.cloudflare.net; spf=pass smtp.mailfrom=attacker@evil.com".into()],
        )
        .is_err());
        // DKIM pass signed by an UNALIGNED domain fails!
        assert!(authenticated_sender(
            "srs0=abc@mail.evil.com",
            Some("alice@hrf.org"),
            &["mx.cloudflare.net; dkim=pass header.d=evil.com".into()],
        )
        .is_err());
        // Forged lower Authentication-Results header is ignored when topmost has no pass.
        assert!(authenticated_sender(
            "alice@hrf.org",
            Some("alice@hrf.org"),
            &[
                "mx.cloudflare.net; spf=softfail; dkim=none".into(),
                "forged.attacker; dmarc=pass; dkim=pass header.d=hrf.org".into(),
            ],
        )
        .is_err());
        // SRS/VERP bounce with aligned DKIM pass trusts MIME From.
        assert_eq!(
            authenticated_sender(
                "srs0=abc@mail.hrf.org",
                Some("alice@hrf.org"),
                &["mx.cloudflare.net; dkim=pass header.d=hrf.org".into()],
            ),
            Ok("alice@hrf.org".into())
        );
        // Subdomain From signed by organizational apex domain aligns.
        assert_eq!(
            authenticated_sender(
                "bounce@mail.hrf.org",
                Some("alice@sub.hrf.org"),
                &["mx.cloudflare.net; dkim=pass header.d=hrf.org".into()],
            ),
            Ok("alice@sub.hrf.org".into())
        );
        // Explicit DMARC fail is always rejected even with passing DKIM/SPF.
        assert!(authenticated_sender(
            "alice@hrf.org",
            Some("alice@hrf.org"),
            &["mx.cloudflare.net; spf=pass; dmarc=fail".into()],
        )
        .is_err());
    }

    #[test]
    fn detects_gmail_forwarding_confirmation_only_when_google_authenticated() {
        let raw = concat!(
            "Authentication-Results: mx.cloudflare.net; spf=pass; dkim=pass header.d=google.com; dmarc=pass header.from=google.com\r\n",
            "From: Gmail Team <forwarding-noreply@google.com>\r\n",
            "To: grants--k3x9+secret123@finite.place\r\n",
            "Subject: Gmail Forwarding Confirmation - Receive Mail from grants-brain@hrf.org\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n\r\n",
            "grants-brain@hrf.org has requested to automatically forward mail to your email address.\r\n",
            "Confirmation code: 84920137\r\n\r\n",
            "Please click the link below to confirm the request:\r\n",
            "https://mail-settings.google.com/mail/vf-%5Babc123%5D-xyz\r\n"
        );
        let Delivery::Confirmation(conf) = prepare(raw.as_bytes(), "forwarding-noreply@google.com", "grants--k3x9+secret123@finite.place", Address::Forwarding { token: "secret123", expected: b"secret123" }, 1_700_000_000_000).unwrap() else {
            panic!("a forwarding confirmation must not reach a message consumer");
        };
        assert_eq!(conf.from, "forwarding-noreply@google.com");
        assert_eq!(conf.confirmation_code.as_deref(), Some("84920137"));
        assert_eq!(conf.confirmation_url.as_deref(), Some("https://mail-settings.google.com/mail/vf-%5Babc123%5D-xyz"));
        assert_eq!(conf.expires_at, 1_700_000_000_000 + limits::EMAIL_GMAIL_CONFIRMATION_TTL_MS);

        // Unauthenticated spoof of forwarding-noreply@google.com is NOT accepted.
        let spoof = raw.strip_prefix("Authentication-Results: mx.cloudflare.net; spf=pass; dkim=pass header.d=google.com; dmarc=pass header.from=google.com\r\n").unwrap();
        let parsed_spoof = parse_email(spoof.as_bytes()).unwrap();
        assert!(detect_gmail_confirmation("forwarding-noreply@google.com", &parsed_spoof, 1_700_000_000_000).is_none());

        // Non-verification Google URLs (e.g. docs.google.com) are not accepted as confirmation URLs.
        let phishing_link = raw.replace("https://mail-settings.google.com/mail/vf-%5Babc123%5D-xyz", "https://docs.google.com/forms/evil");
        let parsed_phish = parse_email(phishing_link.as_bytes()).unwrap();
        let conf_phish = detect_gmail_confirmation("forwarding-noreply@google.com", &parsed_phish, 1_700_000_000_000).unwrap();
        assert_eq!(conf_phish.confirmation_url, None);

        // Normal external sender is not a Gmail confirmation.
        let normal = parse_email(b"From: donor@example.org\r\nSubject: Hello\r\n\r\nHi there").unwrap();
        assert!(detect_gmail_confirmation("donor@example.org", &normal, 1_700_000_000_000).is_none());
    }

    #[test]
    fn a_direct_message_carries_sender_evidence_and_thread_headers_without_a_wiki() {
        let from = "author@example.org";
        let raw = concat!(
            "From: author@example.org\r\nTo: Someone <other@example.org>\r\n",
            "Cc: team@example.org\r\nMessage-ID: <two@example.org>\r\n",
            "In-Reply-To: <one@example.org>\r\nReferences: <one@example.org>\r\n\r\nHello"
        );
        let to = "recipient--abcd@example.org";
        assert!(matches!(prepare(raw.as_bytes(), from, to, Address::Direct, 0), Err("missing sender authentication results")));
        let raw = format!("Authentication-Results: mx.example.org; spf=pass\r\n{raw}");
        let Delivery::Message(mail) = prepare(raw.as_bytes(), from, to, Address::Direct, 0).unwrap() else {
            panic!("expected a message");
        };
        assert_eq!(mail.source, Source::Direct { sender: from.into() });
        assert_eq!(mail.envelope_to, to);
        assert_eq!(mail.parsed.cc, ["team@example.org"]);
        assert_eq!(mail.parsed.in_reply_to.as_deref(), Some("one@example.org"));
        assert_eq!(mail.parsed.references, ["one@example.org"]);
        assert_eq!(mail.fingerprint, sha256_hex(b"mid:two@example.org"));
    }

    #[test]
    fn a_forwarded_message_has_no_authenticated_sender_or_visible_token() {
        let token = "abcdefghijklmnopqrstuvwxyz";
        let to = format!("target--abcd+{token}@example.org");
        let raw = format!(
            "From: somebody@example.org\r\nTo: {to}\r\nSubject: {token}\r\n\
             Content-Type: multipart/mixed; boundary=x\r\n\r\n\
             --x\r\nContent-Type: text/plain\r\n\r\n{to}\r\n\
             --x\r\nContent-Type: text/plain\r\nContent-Disposition: attachment; filename=\"{token}.txt\"\r\n\r\n{token}\r\n--x--\r\n"
        );
        let revoked = Address::Forwarding { token, expected: b"rotated" };
        assert!(matches!(prepare(raw.as_bytes(), "list@example.org", &to, revoked, 0), Err("invalid or revoked forwarding address")));
        let address = Address::Forwarding { token, expected: token.as_bytes() };
        let Delivery::Message(mail) = prepare(raw.as_bytes(), "list@example.org", &to, address, 0).unwrap() else {
            panic!("expected a message");
        };
        assert_eq!(mail.source, Source::Forwarded);
        assert_eq!(mail.parsed.inline_attachments.len(), 1);
        assert!(!format!("{mail:?}").contains(token));
    }

    #[test]
    fn fallback_dedup_hash_includes_attachments_when_message_id_missing() {
        use base64::Engine as _;
        let make = |pdf: &[u8]| {
            let b64 = base64::engine::general_purpose::STANDARD.encode(pdf);
            let raw = format!(
                "From: a@example.org\r\nTo: b@example.org\r\nSubject: Report\r\nDate: Mon, 07 Dec 2026 12:00:00 +0000\r\nContent-Type: multipart/mixed; boundary=\"x\"\r\n\r\n\
                 --x\r\nContent-Type: text/plain\r\n\r\nAttached.\r\n\
                 --x\r\nContent-Type: application/pdf\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"doc.pdf\"\r\n\r\n{b64}\r\n--x--\r\n"
            );
            parse_email(raw.as_bytes()).unwrap()
        };
        let p1 = make(b"%PDF-1.7\nfirst document\n%%EOF\n");
        let p2 = make(b"%PDF-1.7\nsecond document\n%%EOF\n");
        assert_ne!(fingerprint(&p1, "a@example.org"), fingerprint(&p2, "a@example.org"));
    }

    #[test]
    fn forwarding_token_encoding_and_smtp_local_part_bounds() {
        let tok = encode_forwarding_token(&[0xab; 13]);
        assert_eq!(tok.len(), FORWARDING_TOKEN_LEN);
        assert!(tok.bytes().all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b)));
        assert!(forwarding_address_fits("grants--k3x9", None));
        let long_name = format!("{}--abcd", "a".repeat(57)); // 63 bytes
        assert!(clean_address_fits(&long_name, None));
        assert!(!forwarding_address_fits(&long_name, None));
        let (_, fwd) = format_addresses(&long_name, "finite.place", None, Some(&tok));
        assert!(fwd.is_none());
    }
}
