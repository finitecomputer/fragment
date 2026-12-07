//! Pure, zero-dependency RFC 5322 + MIME parser and HTML-to-Markdown converter
//! for inbound Brain Email Chute messages (FIN-1123).
//!
//! Bounded in recursion depth, part count, header size, and attachment sizes so
//! untrusted email bytes can never exhaust Wasm memory or CPU.

use base64::Engine as _;
use fragment_proto::limits;

const MAX_MIME_DEPTH: usize = 8;
const MAX_MIME_PARTS: usize = 64;
const MAX_HEADER_BYTES: usize = 128 * 1024;
const MAX_HTML_INPUT_BYTES: usize = 512 * 1024;

/// Dangerous extensions that are never stored even if a sender lies about MIME type.
const BLOCKED_EXTENSIONS: &[&str] = &[
    "exe", "dll", "so", "dylib", "com", "bat", "cmd", "ps1", "vbs", "vbe", "js", "jse", "mjs",
    "cjs", "ts", "sh", "bash", "zsh", "csh", "ksh", "scr", "pif", "msi", "msp", "mst", "dmg",
    "pkg", "app", "deb", "rpm", "apk", "jar", "war", "ear", "class", "py", "pyc", "rb", "pl",
    "php", "asp", "aspx", "jsp", "html", "htm", "xhtml", "shtml", "svg", "svgz", "xml", "xsl",
    "xslt", "zip", "tar", "gz", "tgz", "bz2", "xz", "7z", "rar", "iso", "img", "cab", "lnk",
    "hta", "reg", "inf", "wasm",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineTextAttachment {
    pub filename: String,
    pub content_type: String,
    pub extension: String,
    pub text: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinaryAttachment {
    pub filename: String,
    pub content_type: &'static str,
    pub extension: &'static str,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedAttachment {
    pub filename: String,
    pub content_type: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedEmail {
    pub subject: String,
    pub from_raw: String,
    pub from_address: Option<String>,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub date_raw: Option<String>,
    pub occurred_at: Option<String>,
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub authentication_results: Vec<String>,
    pub body_markdown: String,
    pub body_plain: String,
    pub inline_attachments: Vec<InlineTextAttachment>,
    pub binary_attachments: Vec<BinaryAttachment>,
    pub skipped_attachments: Vec<SkippedAttachment>,
}

struct PartCollector {
    plain_bodies: Vec<String>,
    html_bodies: Vec<String>,
    inline_attachments: Vec<InlineTextAttachment>,
    binary_attachments: Vec<BinaryAttachment>,
    skipped_attachments: Vec<SkippedAttachment>,
    binary_total_bytes: usize,
    parts_seen: usize,
}

impl PartCollector {
    fn new() -> Self {
        Self {
            plain_bodies: Vec::new(),
            html_bodies: Vec::new(),
            inline_attachments: Vec::new(),
            binary_attachments: Vec::new(),
            skipped_attachments: Vec::new(),
            binary_total_bytes: 0,
            parts_seen: 0,
        }
    }
}

/// Parses a raw RFC 5322 / MIME email into structured headers, normalized body,
/// inline text attachments (`.txt`, `.md`, `.vtt`), and safe binary attachments
/// (PDF, PNG, JPEG, WebP, GIF).
pub fn parse_email(raw: &[u8]) -> Result<ParsedEmail, &'static str> {
    if raw.is_empty() {
        return Err("empty email message");
    }
    if raw.len() > limits::INBOUND_EMAIL_MAX_BYTES {
        return Err("email exceeds maximum allowed size");
    }
    let (header_bytes, body_bytes) = split_headers_body(raw);
    let headers = parse_headers(header_bytes);

    let subject = header_first(&headers, "subject")
        .map(|s| clean_single_line(&decode_rfc2047(s)))
        .unwrap_or_default();
    let from_raw = header_first(&headers, "from")
        .map(|s| clean_single_line(&decode_rfc2047(s)))
        .unwrap_or_default();
    let from_address = extract_first_email(&from_raw);
    let to = header_all(&headers, "to")
        .into_iter()
        .flat_map(split_address_list)
        .map(|s| clean_single_line(&decode_rfc2047(&s)))
        .filter(|s| !s.is_empty())
        .take(32)
        .collect();
    let cc = header_all(&headers, "cc")
        .into_iter()
        .flat_map(split_address_list)
        .map(|s| clean_single_line(&decode_rfc2047(&s)))
        .filter(|s| !s.is_empty())
        .take(32)
        .collect();
    let date_raw = header_first(&headers, "date").map(clean_single_line).filter(|s| !s.is_empty());
    let occurred_at = date_raw.as_deref().and_then(parse_rfc2822_date);
    let message_id = header_first(&headers, "message-id").and_then(clean_message_id);
    let in_reply_to = header_first(&headers, "in-reply-to").and_then(clean_message_id);
    let references = header_all(&headers, "references")
        .into_iter()
        .flat_map(|v| v.split_whitespace().map(str::to_string).collect::<Vec<_>>())
        .filter_map(|tok| clean_message_id(&tok))
        .take(32)
        .collect();
    let authentication_results = header_all(&headers, "authentication-results")
        .into_iter()
        .map(clean_single_line)
        .filter(|s| !s.is_empty())
        .collect();

    let mut collector = PartCollector::new();
    walk_entity(&headers, body_bytes, 0, &mut collector);

    let body_plain = join_non_empty(&collector.plain_bodies);
    let body_markdown = if !body_plain.is_empty() {
        normalize_text(&body_plain)
    } else if !collector.html_bodies.is_empty() {
        let joined_html = join_non_empty(&collector.html_bodies);
        html_to_markdown(&joined_html)
    } else {
        String::new()
    };

    Ok(ParsedEmail {
        subject,
        from_raw,
        from_address,
        to,
        cc,
        date_raw,
        occurred_at,
        message_id,
        in_reply_to,
        references,
        authentication_results,
        body_markdown,
        body_plain,
        inline_attachments: collector.inline_attachments,
        binary_attachments: collector.binary_attachments,
        skipped_attachments: collector.skipped_attachments,
    })
}

fn split_headers_body(raw: &[u8]) -> (&[u8], &[u8]) {
    let scan_end = raw.len().min(MAX_HEADER_BYTES);
    let mut i = 0;
    while i < scan_end {
        if i + 3 < raw.len() && &raw[i..i + 4] == b"\r\n\r\n" {
            return (&raw[..i], &raw[i + 4..]);
        }
        if i + 1 < raw.len() && &raw[i..i + 2] == b"\n\n" {
            return (&raw[..i], &raw[i + 2..]);
        }
        i += 1;
    }
    // Check if the message starts immediately with a blank line (empty headers).
    if raw.starts_with(b"\r\n") {
        return (&[], &raw[2..]);
    }
    if raw.starts_with(b"\n") {
        return (&[], &raw[1..]);
    }
    (&raw[..scan_end], &[])
}

fn parse_headers(bytes: &[u8]) -> Vec<(String, String)> {
    let text = decode_latin1_or_utf8(bytes, None);
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            break;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some((_, val)) = out.last_mut() {
                val.push(' ');
                val.push_str(line.trim());
            }
            continue;
        }
        if let Some((name, val)) = line.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            if !name.is_empty() {
                out.push((name, val.trim().to_string()));
            }
        }
    }
    out
}

fn header_first<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

fn header_all<'a>(headers: &'a [(String, String)], name: &str) -> Vec<&'a str> {
    headers.iter().filter(|(k, _)| k == name).map(|(_, v)| v.as_str()).collect()
}

struct ContentType {
    essence: String,
    params: Vec<(String, String)>,
}

impl ContentType {
    fn param(&self, key: &str) -> Option<&str> {
        self.params.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
    }
}

fn parse_header_params(raw: &str) -> (String, Vec<(String, String)>) {
    let mut parts = split_semicolon_params(raw);
    let first = parts.first().map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
    let mut params = Vec::new();
    for p in parts.drain(..).skip(1) {
        if let Some((k, v)) = p.split_once('=') {
            let key = k.trim().to_ascii_lowercase();
            let val = unquote_param(v.trim());
            if !key.is_empty() {
                params.push((key, val));
            }
        }
    }
    (first, params)
}

fn split_semicolon_params(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    for ch in s.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && in_quotes {
            cur.push(ch);
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
            cur.push(ch);
            continue;
        }
        if ch == ';' && !in_quotes {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    out.push(cur);
    out
}

fn unquote_param(s: &str) -> String {
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        let inner = &s[1..s.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut esc = false;
        for ch in inner.chars() {
            if esc {
                out.push(ch);
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else {
                out.push(ch);
            }
        }
        out
    } else {
        s.to_string()
    }
}

fn parse_content_type(raw: Option<&str>) -> ContentType {
    match raw {
        Some(v) if !v.trim().is_empty() => {
            let (essence, params) = parse_header_params(v);
            ContentType { essence: if essence.is_empty() { "text/plain".into() } else { essence }, params }
        }
        _ => ContentType { essence: "text/plain".into(), params: Vec::new() },
    }
}

fn extract_filename(ct: &ContentType, cd_params: &[(String, String)]) -> Option<String> {
    // Prefer RFC 2231 `filename*`, then `filename`, then `Content-Type` `name*` / `name`.
    for (params, star, plain) in [(cd_params, "filename*", "filename"), (ct.params.as_slice(), "name*", "name")] {
        if let Some((_, v)) = params.iter().find(|(k, _)| k.eq_ignore_ascii_case(star)) {
            let decoded = decode_rfc2231(v);
            let clean = sanitize_filename(&decoded);
            if !clean.is_empty() {
                return Some(clean);
            }
        }
        if let Some((_, v)) = params.iter().find(|(k, _)| k.eq_ignore_ascii_case(plain)) {
            let decoded = decode_rfc2047(v);
            let clean = sanitize_filename(&decoded);
            if !clean.is_empty() {
                return Some(clean);
            }
        }
    }
    None
}

fn decode_rfc2231(v: &str) -> String {
    // Format: charset'lang'percent-encoded
    let encoded = match v.splitn(3, '\'').collect::<Vec<_>>().as_slice() {
        [_, _, rest] => *rest,
        _ => v,
    };
    let mut bytes = Vec::with_capacity(encoded.len());
    let b = encoded.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(hi), Some(lo)) = (hex_val(b[i + 1]), hex_val(b[i + 2])) {
                bytes.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        bytes.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    cleaned.trim().trim_start_matches('.').chars().take(128).collect()
}

fn walk_entity(headers: &[(String, String)], body: &[u8], depth: usize, out: &mut PartCollector) {
    if depth > MAX_MIME_DEPTH || out.parts_seen >= MAX_MIME_PARTS {
        return;
    }
    out.parts_seen += 1;

    let ct = parse_content_type(header_first(headers, "content-type"));
    if ct.essence.starts_with("multipart/") {
        if let Some(boundary) = ct.param("boundary") {
            let budget = MAX_MIME_PARTS.saturating_sub(out.parts_seen);
            if budget == 0 {
                return;
            }
            let parts = split_multipart(body, boundary, budget);
            if ct.essence == "multipart/alternative" {
                let mut alt = PartCollector::new();
                alt.parts_seen = out.parts_seen;
                alt.binary_total_bytes = out.binary_total_bytes;
                for part in parts {
                    if alt.parts_seen >= MAX_MIME_PARTS {
                        break;
                    }
                    let (ph, pb) = split_headers_body(part);
                    let parsed_h = parse_headers(ph);
                    walk_entity(&parsed_h, pb, depth + 1, &mut alt);
                }
                out.parts_seen = alt.parts_seen;
                out.binary_total_bytes = alt.binary_total_bytes;
                // Prefer text/plain over text/html within multipart/alternative.
                if !alt.plain_bodies.is_empty() {
                    out.plain_bodies.extend(alt.plain_bodies);
                } else {
                    out.html_bodies.extend(alt.html_bodies);
                }
                out.inline_attachments.extend(alt.inline_attachments);
                out.binary_attachments.extend(alt.binary_attachments);
                out.skipped_attachments.extend(alt.skipped_attachments);
                return;
            }
            for part in parts {
                if out.parts_seen >= MAX_MIME_PARTS {
                    break;
                }
                let (ph, pb) = split_headers_body(part);
                let parsed_h = parse_headers(ph);
                walk_entity(&parsed_h, pb, depth + 1, out);
            }
            return;
        }
    }

    let encoding = header_first(headers, "content-transfer-encoding")
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let decoded = decode_transfer_encoding(body, &encoding);

    let (cd_type, cd_params) = header_first(headers, "content-disposition")
        .map(parse_header_params)
        .unwrap_or_else(|| (String::new(), Vec::new()));
    let filename = extract_filename(&ct, &cd_params);
    let is_attachment = cd_type == "attachment" || filename.is_some();
    let ext = filename.as_deref().and_then(file_extension);

    // Inline text attachments: .txt, .md, .vtt (including WebVTT transcripts!)
    if is_attachment && is_inline_text_attachment(&ct.essence, ext.as_deref()) {
        let name = filename.unwrap_or_else(|| format!("attachment.{}", ext.as_deref().unwrap_or("txt")));
        let extension = ext.unwrap_or_else(|| match ct.essence.as_str() {
            "text/vtt" => "vtt".into(),
            "text/markdown" | "text/x-markdown" => "md".into(),
            _ => "txt".into(),
        });
        let raw_text = decode_latin1_or_utf8(&decoded, ct.param("charset"));
        let normalized = normalize_text(&raw_text);
        let (text, truncated) = clip_utf8(&normalized, limits::EMAIL_INLINE_TEXT_MAX_BYTES);
        if !text.trim().is_empty() {
            out.inline_attachments.push(InlineTextAttachment {
                filename: name,
                content_type: ct.essence,
                extension,
                text,
                truncated,
            });
        }
        return;
    }

    // Main text/plain or text/html body part (not an attachment).
    if !is_attachment && ct.essence == "text/plain" {
        let text = decode_latin1_or_utf8(&decoded, ct.param("charset"));
        if !text.trim().is_empty() {
            out.plain_bodies.push(text);
        }
        return;
    }
    if !is_attachment && ct.essence == "text/html" {
        let slice = &decoded[..decoded.len().min(MAX_HTML_INPUT_BYTES)];
        let text = decode_latin1_or_utf8(slice, ct.param("charset"));
        if !text.trim().is_empty() {
            out.html_bodies.push(text);
        }
        return;
    }

    // Ignore cryptographic signature parts (e.g. PGP/S-MIME signatures) quietly.
    if matches!(ct.essence.as_str(), "application/pgp-signature" | "application/pkcs7-signature" | "application/x-pkcs7-signature") {
        return;
    }

    // Binary or other attachment: validate against safe passive allowlist + magic bytes.
    let display_name = filename.unwrap_or_else(|| format!("attachment.{}", default_ext_for_mime(&ct.essence)));
    if let Some(ref e) = ext {
        if BLOCKED_EXTENSIONS.contains(&e.as_str()) {
            out.skipped_attachments.push(SkippedAttachment {
                filename: display_name,
                content_type: ct.essence,
                reason: "blocked file type".into(),
            });
            return;
        }
    }

    let Some((safe_mime, safe_ext)) = classify_safe_binary(&ct.essence, ext.as_deref(), &decoded) else {
        if is_attachment || !ct.essence.starts_with("text/") {
            out.skipped_attachments.push(SkippedAttachment {
                filename: display_name,
                content_type: ct.essence,
                reason: "unsupported or unverified file type".into(),
            });
        }
        return;
    };

    if out.binary_attachments.len() >= limits::EMAIL_ATTACHMENTS_MAX {
        out.skipped_attachments.push(SkippedAttachment {
            filename: display_name,
            content_type: safe_mime.into(),
            reason: format!("exceeded max {} attachments per email", limits::EMAIL_ATTACHMENTS_MAX),
        });
        return;
    }
    if decoded.len() > limits::EMAIL_ATTACHMENT_MAX_BYTES {
        out.skipped_attachments.push(SkippedAttachment {
            filename: display_name,
            content_type: safe_mime.into(),
            reason: format!("attachment ({} bytes) exceeds {} byte limit", decoded.len(), limits::EMAIL_ATTACHMENT_MAX_BYTES),
        });
        return;
    }
    if out.binary_total_bytes.saturating_add(decoded.len()) > limits::EMAIL_ATTACHMENTS_TOTAL_MAX_BYTES {
        out.skipped_attachments.push(SkippedAttachment {
            filename: display_name,
            content_type: safe_mime.into(),
            reason: format!("total attachments exceed {} byte per-email cap", limits::EMAIL_ATTACHMENTS_TOTAL_MAX_BYTES),
        });
        return;
    }

    out.binary_total_bytes += decoded.len();
    out.binary_attachments.push(BinaryAttachment {
        filename: display_name,
        content_type: safe_mime,
        extension: safe_ext,
        bytes: decoded,
    });
}

fn is_inline_text_attachment(mime: &str, ext: Option<&str>) -> bool {
    if matches!(ext, Some("txt" | "md" | "markdown" | "vtt")) {
        return !matches!(ext, Some(e) if BLOCKED_EXTENSIONS.contains(&e));
    }
    matches!(mime, "text/vtt" | "text/markdown" | "text/x-markdown")
        || (mime == "text/plain" && ext.is_none())
}

fn classify_safe_binary(declared_mime: &str, ext: Option<&str>, bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    // Always verify actual magic bytes so executables or scripts disguised as
    // PDF/images are rejected.
    let magic = detect_magic(bytes)?;
    // Ensure declared MIME (if specific) doesn't contradict magic (allow octet-stream/generic).
    let declared_ok = declared_mime == magic.0
        || declared_mime == "application/octet-stream"
        || declared_mime.is_empty()
        || (declared_mime == "image/jpg" && magic.0 == "image/jpeg");
    if !declared_ok {
        return None;
    }
    // If an extension is present, ensure it matches the detected safe type.
    if let Some(ext) = ext {
        let ext_ok = match magic.0 {
            "application/pdf" => ext == "pdf",
            "image/png" => ext == "png",
            "image/jpeg" => matches!(ext, "jpg" | "jpeg"),
            "image/webp" => ext == "webp",
            "image/gif" => ext == "gif",
            _ => false,
        };
        if !ext_ok {
            return None;
        }
    }
    Some(magic)
}

fn detect_magic(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(b"%PDF-") {
        return Some(("application/pdf", "pdf"));
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(("image/png", "png"));
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(("image/jpeg", "jpg"));
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(("image/gif", "gif"));
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(("image/webp", "webp"));
    }
    None
}

fn default_ext_for_mime(mime: &str) -> &'static str {
    match mime {
        "application/pdf" => "pdf",
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "bin",
    }
}

fn file_extension(filename: &str) -> Option<String> {
    let (_, ext) = filename.rsplit_once('.')?;
    let ext = ext.trim().to_ascii_lowercase();
    (!ext.is_empty() && ext.len() <= 16 && ext.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(ext)
}

fn split_multipart<'a>(body: &'a [u8], boundary: &str, max_parts: usize) -> Vec<&'a [u8]> {
    if boundary.is_empty() || boundary.len() > 200 || max_parts == 0 {
        return Vec::new();
    }
    let delim = format!("--{boundary}");
    let delim_bytes = delim.as_bytes();
    let mut parts = Vec::with_capacity(max_parts.min(16));
    let mut current_part_start: Option<usize> = None;
    let mut i = 0;

    while i + delim_bytes.len() <= body.len() {
        let at_line_start = i == 0 || body[i - 1] == b'\n';
        if at_line_start && &body[i..i + delim_bytes.len()] == delim_bytes {
            let after = i + delim_bytes.len();
            let is_close = after + 1 < body.len() && &body[after..after + 2] == b"--";
            let is_line_end = is_close
                || after == body.len()
                || body[after] == b'\r'
                || body[after] == b'\n'
                || body[after] == b' '
                || body[after] == b'\t';
            if is_line_end {
                if let Some(start) = current_part_start.take() {
                    let mut end = i;
                    if end >= 2 && &body[end - 2..end] == b"\r\n" {
                        end -= 2;
                    } else if end >= 1 && body[end - 1] == b'\n' {
                        end -= 1;
                    }
                    if start <= end {
                        parts.push(&body[start..end]);
                        if parts.len() >= max_parts {
                            break;
                        }
                    }
                }
                if is_close {
                    break;
                }
                let mut start = after;
                while start < body.len() && (body[start] == b' ' || body[start] == b'\t') {
                    start += 1;
                }
                if start + 1 < body.len() && &body[start..start + 2] == b"\r\n" {
                    start += 2;
                } else if start < body.len() && body[start] == b'\n' {
                    start += 1;
                }
                current_part_start = Some(start);
                i = start;
                continue;
            }
        }
        // Jump straight to the next newline when not already at one, avoiding
        // byte-by-byte scanning across large binary parts.
        if let Some(nl) = body[i..].iter().position(|&b| b == b'\n') {
            i += nl + 1;
        } else {
            break;
        }
    }
    parts
}

fn decode_transfer_encoding(body: &[u8], encoding: &str) -> Vec<u8> {
    match encoding {
        "base64" => {
            let compact: Vec<u8> = body.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
            base64::engine::general_purpose::STANDARD
                .decode(&compact)
                .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(compact.trim_ascii_end()))
                .unwrap_or_else(|_| body.to_vec())
        }
        "quoted-printable" => decode_quoted_printable(body, false),
        _ => body.to_vec(),
    }
}

fn decode_quoted_printable(input: &[u8], underscore_space: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        let b = input[i];
        if b == b'=' {
            if i + 2 < input.len() && input[i + 1] == b'\r' && input[i + 2] == b'\n' {
                i += 3;
                continue;
            }
            if i + 1 < input.len() && input[i + 1] == b'\n' {
                i += 2;
                continue;
            }
            if i + 2 < input.len() {
                if let (Some(hi), Some(lo)) = (hex_val(input[i + 1]), hex_val(input[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                    continue;
                }
            }
        }
        if underscore_space && b == b'_' {
            out.push(b' ');
        } else {
            out.push(b);
        }
        i += 1;
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_latin1_or_utf8(bytes: &[u8], charset: Option<&str>) -> String {
    let cs = charset.map(|s| s.trim().to_ascii_lowercase());
    if matches!(cs.as_deref(), Some("iso-8859-1" | "latin1" | "latin-1" | "windows-1252" | "cp1252")) {
        return bytes.iter().map(|&b| b as char).collect();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Decodes RFC 2047 encoded-words (`=?UTF-8?B?...?=` and `=?UTF-8?Q?...?=`).
pub fn decode_rfc2047(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    let mut last_was_encoded = false;
    while let Some(start) = rest.find("=?") {
        let prefix = &rest[..start];
        if !(last_was_encoded && prefix.chars().all(char::is_whitespace)) {
            out.push_str(prefix);
        }
        let after_start = &rest[start + 2..];
        let Some(end) = find_encoded_word_end(after_start) else {
            out.push_str("=?");
            rest = after_start;
            last_was_encoded = false;
            continue;
        };
        let word = &after_start[..end];
        if let Some(decoded) = decode_single_encoded_word(word) {
            out.push_str(&decoded);
            last_was_encoded = true;
        } else {
            out.push_str("=?");
            out.push_str(word);
            out.push_str("?=");
            last_was_encoded = false;
        }
        rest = &after_start[end + 2..];
    }
    out.push_str(rest);
    out
}

fn find_encoded_word_end(s: &str) -> Option<usize> {
    // Format: charset?encoding?text?= (no spaces inside encoded-word)
    let q1 = s.find('?')?;
    let q2 = s[q1 + 1..].find('?')? + q1 + 1;
    let end = s[q2 + 1..].find("?=")? + q2 + 1;
    let candidate = &s[..end];
    if candidate.contains(char::is_whitespace) {
        return None;
    }
    Some(end)
}

fn decode_single_encoded_word(word: &str) -> Option<String> {
    let mut parts = word.splitn(3, '?');
    let charset = parts.next()?;
    let enc = parts.next()?;
    let payload = parts.next()?;
    let bytes = match enc.to_ascii_uppercase().as_str() {
        "B" => base64::engine::general_purpose::STANDARD
            .decode(payload.as_bytes())
            .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(payload.as_bytes()))
            .ok()?,
        "Q" => decode_quoted_printable(payload.as_bytes(), true),
        _ => return None,
    };
    Some(decode_latin1_or_utf8(&bytes, Some(charset)))
}

fn clean_single_line(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn clean_message_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let inner = if let (Some(l), Some(r)) = (trimmed.find('<'), trimmed.rfind('>')) {
        if l < r { &trimmed[l + 1..r] } else { trimmed }
    } else {
        trimmed
    };
    let clean: String = inner.chars().filter(|c| !c.is_control() && !c.is_whitespace()).collect();
    (!clean.is_empty()).then_some(clean)
}

fn split_address_list(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut angle = 0usize;
    for ch in s.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                cur.push(ch);
            }
            '<' if !in_quotes => {
                angle += 1;
                cur.push(ch);
            }
            '>' if !in_quotes && angle > 0 => {
                angle -= 1;
                cur.push(ch);
            }
            ',' if !in_quotes && angle == 0 => {
                let t = cur.trim();
                if !t.is_empty() {
                    out.push(t.to_string());
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    let t = cur.trim();
    if !t.is_empty() {
        out.push(t.to_string());
    }
    out
}

/// Extracts the first plain email address (lowercased) from a mailbox header
/// like `Alice Smith <Alice@Example.COM>` or `alice@example.com`.
pub fn extract_first_email(raw: &str) -> Option<String> {
    let first = split_address_list(raw).into_iter().next().unwrap_or_else(|| raw.to_string());
    if let (Some(l), Some(r)) = (first.rfind('<'), first.rfind('>')) {
        if l < r {
            let candidate = first[l + 1..r].trim().to_ascii_lowercase();
            if crate::mail::valid_address(&candidate) {
                return Some(candidate);
            }
        }
    }
    for tok in first.split_whitespace() {
        let candidate = tok.trim_matches(|c| matches!(c, '<' | '>' | ',' | ';' | '"' | '\'' | '(' | ')')).to_ascii_lowercase();
        if crate::mail::valid_address(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn join_non_empty(parts: &[String]) -> String {
    parts.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n\n")
}

fn normalize_text(text: &str) -> String {
    let unified = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(unified.len());
    let mut blanks = 0usize;
    for line in unified.split('\n') {
        let cleaned: String = line.chars().filter(|&c| c == '\t' || !c.is_control()).collect();
        let trimmed = cleaned.trim_end();
        if trimmed.is_empty() {
            blanks += 1;
            if blanks <= 2 && !out.is_empty() {
                out.push('\n');
            }
        } else {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            blanks = 0;
            out.push_str(trimmed);
            out.push('\n');
        }
    }
    out.trim().to_string()
}

pub(crate) fn clip_utf8(text: &str, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text.to_string(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_string(), true)
}

/// Converts HTML email content into clean, readable Markdown, stripping active
/// tags (`<script>`, `<style>`, `<head>`) and unsafe link schemes.
pub fn html_to_markdown(html: &str) -> String {
    let mut out = String::with_capacity(html.len().min(65536));
    let bytes = html.as_bytes();
    let mut i = 0;
    let mut skip_tag: Option<&'static str> = None;
    let mut in_pre = false;
    let mut link_stack: Vec<(Option<String>, usize)> = Vec::new();
    let mut quote_depth = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            // HTML comment: <!-- ... -->
            if html[i..].starts_with("<!--") {
                if let Some(end) = html[i + 4..].find("-->") {
                    i += 4 + end + 3;
                    continue;
                }
                break;
            }
            if let Some(rel_end) = html[i + 1..].find('>') {
                let tag_raw = &html[i + 1..i + 1 + rel_end];
                i += rel_end + 2;

                let trimmed = tag_raw.trim();
                let is_closing = trimmed.starts_with('/');
                let name_part = trimmed.trim_start_matches('/').trim_end_matches('/').trim();
                let tag_name = name_part
                    .split(|c: char| c.is_whitespace() || c == '/')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();

                if let Some(skip) = skip_tag {
                    if is_closing && tag_name == skip {
                        skip_tag = None;
                    }
                    continue;
                }
                if !is_closing && matches!(tag_name.as_str(), "script" | "style" | "head" | "noscript" | "iframe" | "title") {
                    if !trimmed.ends_with('/') {
                        skip_tag = Some(match tag_name.as_str() {
                            "script" => "script",
                            "style" => "style",
                            "head" => "head",
                            "noscript" => "noscript",
                            "iframe" => "iframe",
                            _ => "title",
                        });
                    }
                    continue;
                }

                match (is_closing, tag_name.as_str()) {
                    (false, "br") => out.push('\n'),
                    (false, "hr") => {
                        ensure_blank_line(&mut out);
                        out.push_str("---\n\n");
                    }
                    (false, "p" | "div" | "section" | "article" | "header" | "footer" | "table") => {
                        ensure_newline(&mut out);
                    }
                    (true, "p" | "div" | "section" | "article" | "table") => {
                        ensure_blank_line(&mut out);
                    }
                    (false, "tr") => ensure_newline(&mut out),
                    (true, "td" | "th") => out.push_str(" | "),
                    (false, "h1" | "h2" | "h3" | "h4" | "h5" | "h6") => {
                        ensure_blank_line(&mut out);
                        let lvl = tag_name.as_bytes()[1].saturating_sub(b'0') as usize;
                        for _ in 0..lvl.clamp(1, 6) {
                            out.push('#');
                        }
                        out.push(' ');
                    }
                    (true, "h1" | "h2" | "h3" | "h4" | "h5" | "h6") => ensure_blank_line(&mut out),
                    (false, "li") => {
                        ensure_newline(&mut out);
                        for _ in 0..quote_depth {
                            out.push_str("> ");
                        }
                        out.push_str("- ");
                    }
                    (true, "li" | "ul" | "ol") => ensure_newline(&mut out),
                    (false, "blockquote") => {
                        ensure_blank_line(&mut out);
                        quote_depth = (quote_depth + 1).min(4);
                        for _ in 0..quote_depth {
                            out.push_str("> ");
                        }
                    }
                    (true, "blockquote") => {
                        quote_depth = quote_depth.saturating_sub(1);
                        ensure_blank_line(&mut out);
                    }
                    (false, "pre") => {
                        ensure_blank_line(&mut out);
                        out.push_str("```\n");
                        in_pre = true;
                    }
                    (true, "pre") => {
                        ensure_newline(&mut out);
                        out.push_str("```\n\n");
                        in_pre = false;
                    }
                    (false, "code") if !in_pre => out.push('`'),
                    (true, "code") if !in_pre => out.push('`'),
                    (false, "strong" | "b") | (true, "strong" | "b") => out.push_str("**"),
                    (false, "em" | "i") | (true, "em" | "i") => out.push('*'),
                    (false, "a") => {
                        let href = extract_attr(tag_raw, "href").filter(|u| is_safe_link_url(u));
                        let start_len = out.len();
                        if href.is_some() {
                            out.push('[');
                        }
                        link_stack.push((href, start_len));
                    }
                    (true, "a") => {
                        if let Some((Some(href), start_len)) = link_stack.pop() {
                            let label = out[start_len + 1..].trim().to_string();
                            if label.is_empty() || label == href {
                                out.truncate(start_len);
                                out.push_str(&href);
                            } else {
                                out.push_str("](");
                                out.push_str(&href);
                                out.push(')');
                            }
                        }
                    }
                    _ => {}
                }
                continue;
            }
            // Unclosed `<` with no matching `>`: consume the literal `<` so we
            // always advance on a valid UTF-8 boundary and never spin.
            if skip_tag.is_none() {
                out.push('<');
            }
            i += 1;
            continue;
        }
        if skip_tag.is_some() {
            // Jump directly to the next ASCII `<` (always a UTF-8 char boundary),
            // or terminate if no more tags exist.
            match html[i..].find('<') {
                Some(rel) if rel > 0 => i += rel,
                Some(_) => i += 1,
                None => break,
            }
            continue;
        }
        let next_tag = html[i..].find('<').map(|p| i + p).unwrap_or(bytes.len());
        if next_tag == i {
            // Defensive guard: never spin even if `<` were unexpectedly at `i`.
            let step = html[i..].chars().next().map_or(1, char::len_utf8);
            i += step;
            continue;
        }
        let text = decode_html_entities(&html[i..next_tag]);
        if in_pre {
            out.push_str(&text);
        } else {
            // Collapse runs of HTML whitespace to single spaces.
            let mut prev_space = out.ends_with([' ', '\n', '\t']) || out.is_empty();
            for ch in text.chars() {
                if ch.is_whitespace() {
                    if !prev_space {
                        out.push(' ');
                        prev_space = true;
                    }
                } else {
                    out.push(ch);
                    prev_space = false;
                }
            }
        }
        i = next_tag;
    }

    normalize_text(&out)
}

fn ensure_newline(out: &mut String) {
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

fn ensure_blank_line(out: &mut String) {
    if out.is_empty() {
        return;
    }
    if out.ends_with("\n\n") {
        return;
    }
    if out.ends_with('\n') {
        out.push('\n');
    } else {
        out.push_str("\n\n");
    }
}

fn extract_attr(tag: &str, attr: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle = format!("{attr}=");
    let pos = lower.find(&needle)?;
    let rest = tag[pos + needle.len()..].trim_start();
    let val = if let Some(after) = rest.strip_prefix('"') {
        after.split('"').next()?
    } else if let Some(after) = rest.strip_prefix('\'') {
        after.split('\'').next()?
    } else {
        rest.split_whitespace().next()?
    };
    let decoded = decode_html_entities(val).trim().to_string();
    (!decoded.is_empty()).then_some(decoded)
}

fn is_safe_link_url(u: &str) -> bool {
    let lower = u.trim().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")
}

fn decode_html_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';').filter(|&p| p <= 12) else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" | "#x27" | "#X27" => Some('\''),
            "nbsp" => Some(' '),
            "ndash" => Some('\u{2013}'),
            "mdash" => Some('\u{2014}'),
            "hellip" => Some('\u{2026}'),
            "lsquo" => Some('\u{2018}'),
            "rsquo" => Some('\u{2019}'),
            "ldquo" => Some('\u{201c}'),
            "rdquo" => Some('\u{201d}'),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16).ok().and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => entity[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match decoded {
            Some(ch) => out.push(ch),
            None => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

/// Parses an RFC 2822 email `Date` header into an ISO-8601 UTC timestamp
/// (`YYYY-MM-DDTHH:MM:SSZ`). Returns `None` on malformed dates.
pub fn parse_rfc2822_date(raw: &str) -> Option<String> {
    // Strip optional "(UTC)" / "(PST)" parenthetical comments.
    let mut cleaned = String::with_capacity(raw.len());
    let mut paren = 0usize;
    for ch in raw.chars() {
        match ch {
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            _ if paren == 0 => cleaned.push(ch),
            _ => {}
        }
    }
    // Strip optional day-of-week prefix ("Mon, ").
    let body = match cleaned.split_once(',') {
        Some((_, rest)) => rest.trim(),
        None => cleaned.trim(),
    };
    let tokens: Vec<&str> = body.split_whitespace().collect();
    if tokens.len() < 4 {
        return None;
    }
    let day: u32 = tokens[0].parse().ok()?;
    let month: u32 = match tokens[1].to_ascii_lowercase().as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        "dec" => 12,
        _ => return None,
    };
    let mut year: i64 = tokens[2].parse().ok()?;
    if (0..100).contains(&year) {
        year += if year >= 70 { 1900 } else { 2000 };
    }
    if !(1970..=9999).contains(&year) || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    let time_parts: Vec<&str> = tokens[3].split(':').collect();
    if time_parts.len() < 2 || time_parts.len() > 3 {
        return None;
    }
    let hour: u32 = time_parts[0].parse().ok()?;
    let min: u32 = time_parts[1].parse().ok()?;
    let sec: u32 = if time_parts.len() == 3 { time_parts[2].parse().ok()? } else { 0 };
    if hour > 23 || min > 59 || sec > 60 {
        return None;
    }
    let sec = sec.min(59);
    let tz_offset_min: i64 = match tokens.get(4).copied() {
        None => 0,
        Some(tz) => parse_tz_offset_minutes(tz).unwrap_or(0),
    };
    let days = days_from_civil(year, month, day);
    let local_secs = days * 86_400 + i64::from(hour) * 3600 + i64::from(min) * 60 + i64::from(sec);
    let utc_secs = local_secs - tz_offset_min * 60;
    if utc_secs < 0 {
        return None;
    }
    let utc_days = utc_secs.div_euclid(86_400);
    let rem = utc_secs.rem_euclid(86_400);
    let (uy, um, ud) = civil_from_days(utc_days);
    let uh = rem / 3600;
    let umin = (rem % 3600) / 60;
    let usec = rem % 60;
    Some(format!("{uy:04}-{um:02}-{ud:02}T{uh:02}:{umin:02}:{usec:02}Z"))
}

fn parse_tz_offset_minutes(tz: &str) -> Option<i64> {
    if tz.len() == 5 && (tz.starts_with('+') || tz.starts_with('-')) {
        let sign: i64 = if tz.starts_with('-') { -1 } else { 1 };
        let hh: i64 = tz[1..3].parse().ok()?;
        let mm: i64 = tz[3..5].parse().ok()?;
        if hh <= 23 && mm <= 59 {
            return Some(sign * (hh * 60 + mm));
        }
    }
    Some(match tz.to_ascii_uppercase().as_str() {
        "UTC" | "GMT" | "UT" | "Z" => 0,
        "EDT" => -240,
        "EST" | "CDT" => -300,
        "CST" | "MDT" => -360,
        "MST" | "PDT" => -420,
        "PST" => -480,
        _ => return None,
    })
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(y) => 29,
        2 => 28,
        _ => 0,
    }
}

// Howard Hinnant's civil-from-days / days-from-civil algorithms (1970-01-01 = 0).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(m);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_and_rfc2047_headers() {
        let raw = concat!(
            "From: =?UTF-8?B?QWxpY2UgU21pdGg=?= <Alice@HRF.org>\r\n",
            "To: grants--k3x9@finite.place\r\n",
            "Cc: bob@hrf.org, Carol <carol@hrf.org>\r\n",
            "Subject: =?UTF-8?Q?Q4_Grant_Review_=E2=80=94_Update?=\r\n",
            "Date: Mon, 7 Dec 2026 09:15:30 -0600\r\n",
            "Message-ID: <msg-123@hrf.org>\r\n",
            "In-Reply-To: <msg-100@hrf.org>\r\n",
            "References: <msg-099@hrf.org> <msg-100@hrf.org>\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n",
            "\r\n",
            "Hello team,\r\n\r\nHere are the Q4 grant notes.\r\n"
        );
        let parsed = parse_email(raw.as_bytes()).unwrap();
        assert_eq!(parsed.subject, "Q4 Grant Review — Update");
        assert_eq!(parsed.from_address.as_deref(), Some("alice@hrf.org"));
        assert_eq!(parsed.to, vec!["grants--k3x9@finite.place"]);
        assert_eq!(parsed.cc.len(), 2);
        assert_eq!(parsed.occurred_at.as_deref(), Some("2026-12-07T15:15:30Z"));
        assert_eq!(parsed.message_id.as_deref(), Some("msg-123@hrf.org"));
        assert_eq!(parsed.in_reply_to.as_deref(), Some("msg-100@hrf.org"));
        assert_eq!(parsed.references, vec!["msg-099@hrf.org", "msg-100@hrf.org"]);
        assert!(parsed.body_markdown.contains("Here are the Q4 grant notes."));
    }

    #[test]
    fn prefers_text_plain_over_html_and_falls_back_to_html() {
        let alt = concat!(
            "From: alice@example.com\r\n",
            "Subject: Alt test\r\n",
            "Content-Type: multipart/alternative; boundary=\"b1\"\r\n",
            "\r\n",
            "--b1\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n\r\n",
            "Plain wins here.\r\n",
            "--b1\r\n",
            "Content-Type: text/html; charset=utf-8\r\n\r\n",
            "<h1>HTML fallback</h1><p>Ignored when plain exists.</p>\r\n",
            "--b1--\r\n"
        );
        let parsed = parse_email(alt.as_bytes()).unwrap();
        assert_eq!(parsed.body_markdown, "Plain wins here.");

        let html_only = concat!(
            "From: alice@example.com\r\n",
            "Subject: HTML only\r\n",
            "Content-Type: text/html; charset=utf-8\r\n\r\n",
            "<html><head><style>body{color:red}</style><script>alert(1)</script></head>",
            "<body><h2>Summary</h2><p>Read <a href=\"https://example.com/doc\">the doc</a> and ",
            "<a href=\"javascript:evil()\">click</a>.</p><ul><li>One</li><li>Two &amp; Three</li></ul></body></html>"
        );
        let parsed_html = parse_email(html_only.as_bytes()).unwrap();
        assert!(parsed_html.body_markdown.contains("## Summary"), "{}", parsed_html.body_markdown);
        assert!(parsed_html.body_markdown.contains("[the doc](https://example.com/doc)"));
        assert!(!parsed_html.body_markdown.contains("alert(1)"));
        assert!(!parsed_html.body_markdown.contains("javascript:"));
        assert!(parsed_html.body_markdown.contains("- Two & Three"));
    }

    #[test]
    fn handles_vtt_inline_pdf_png_binary_and_blocks_executables() {
        let pdf_b64 = base64::engine::general_purpose::STANDARD.encode(b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\n");
        let png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
        let png_b64 = base64::engine::general_purpose::STANDARD.encode(png_bytes);
        let fake_png_b64 = base64::engine::general_purpose::STANDARD.encode(b"MZ\x90\x00not-a-png");
        let sh_b64 = base64::engine::general_purpose::STANDARD.encode(b"#!/bin/sh\nrm -rf /\n");

        let raw = format!(
            "From: alice@hrf.org\r\n\
             Subject: Call recording & attachments\r\n\
             Content-Type: multipart/mixed; boundary=\"mix\"\r\n\
             \r\n\
             --mix\r\n\
             Content-Type: text/plain; charset=utf-8\r\n\r\n\
             Notes from today's donor call.\r\n\
             --mix\r\n\
             Content-Type: text/vtt; charset=utf-8\r\n\
             Content-Disposition: attachment; filename=\"donor-call.vtt\"\r\n\r\n\
             WEBVTT\r\n\r\n00:00:01.000 --> 00:00:04.000\r\nAlice: Welcome everyone.\r\n\
             --mix\r\n\
             Content-Type: application/pdf\r\n\
             Content-Transfer-Encoding: base64\r\n\
             Content-Disposition: attachment; filename=\"proposal.pdf\"\r\n\r\n\
             {pdf_b64}\r\n\
             --mix\r\n\
             Content-Type: image/png\r\n\
             Content-Transfer-Encoding: base64\r\n\
             Content-Disposition: attachment; filename=\"chart.png\"\r\n\r\n\
             {png_b64}\r\n\
             --mix\r\n\
             Content-Type: image/png\r\n\
             Content-Transfer-Encoding: base64\r\n\
             Content-Disposition: attachment; filename=\"disguised.png\"\r\n\r\n\
             {fake_png_b64}\r\n\
             --mix\r\n\
             Content-Type: application/x-sh\r\n\
             Content-Transfer-Encoding: base64\r\n\
             Content-Disposition: attachment; filename=\"run.sh\"\r\n\r\n\
             {sh_b64}\r\n\
             --mix--\r\n"
        );
        let parsed = parse_email(raw.as_bytes()).unwrap();
        assert_eq!(parsed.inline_attachments.len(), 1);
        assert_eq!(parsed.inline_attachments[0].filename, "donor-call.vtt");
        assert_eq!(parsed.inline_attachments[0].extension, "vtt");
        assert!(parsed.inline_attachments[0].text.contains("Alice: Welcome everyone."));

        assert_eq!(parsed.binary_attachments.len(), 2);
        assert_eq!(parsed.binary_attachments[0].filename, "proposal.pdf");
        assert_eq!(parsed.binary_attachments[0].content_type, "application/pdf");
        assert_eq!(parsed.binary_attachments[1].filename, "chart.png");
        assert_eq!(parsed.binary_attachments[1].content_type, "image/png");

        assert_eq!(parsed.skipped_attachments.len(), 2);
        assert!(parsed.skipped_attachments.iter().any(|s| s.filename == "disguised.png"));
        assert!(parsed.skipped_attachments.iter().any(|s| s.filename == "run.sh"));
    }

    #[test]
    fn html_to_markdown_handles_unclosed_tags_and_multibyte_utf8_in_script() {
        let malformed = "<p>Hello 🌍</p><script>const café = '🚀日本語'; if (a < b) { alert('x'); }</script><style>/* 日本語 */ body { color: red; }</style><div unclosed";
        let md = html_to_markdown(malformed);
        assert!(md.contains("Hello 🌍"), "md was: {md:?}");
        assert!(!md.contains("alert"), "script body leaked: {md:?}");
        assert!(!md.contains("color: red"), "style body leaked: {md:?}");

        let bare = "a < b and trailing <";
        let md2 = html_to_markdown(bare);
        assert!(md2.contains("a < b"), "md2 was: {md2:?}");
    }

    #[test]
    fn split_multipart_respects_part_budget_during_scan() {
        let mut raw = String::from(
            "From: a@example.org\r\nTo: b@example.org\r\nSubject: Many\r\nContent-Type: multipart/mixed; boundary=\"bnd\"\r\n\r\n",
        );
        for i in 0..500 {
            raw.push_str(&format!(
                "--bnd\r\nContent-Type: text/plain\r\n\r\npart {i}\r\n"
            ));
        }
        raw.push_str("--bnd--\r\n");
        let body = split_headers_body(raw.as_bytes()).1;
        let parts = split_multipart(body, "bnd", 10);
        assert_eq!(parts.len(), 10);
        let parsed = parse_email(raw.as_bytes()).unwrap();
        assert!(parsed.body_markdown.contains("part 0"));
        assert!(!parsed.body_markdown.contains("part 499"));
    }
}
