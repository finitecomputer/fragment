//! MCP clients' OAuth 2.1, as the platform's authorization server holds
//! them to it (docs/api.md, "Connecting an MCP client"): pure rules, no
//! storage. A client (claude.ai, ChatGPT, any MCP client) registers itself
//! (RFC 7591), sends its person to `/oauth/authorize` with a PKCE challenge
//! (RFC 7636, `S256` only), and trades the code it is sent back for a
//! token (`/oauth/token`). The token is a key's: the person's yes adds a
//! key to their identity, labelled with the client's name, read-only
//! unless they let it change things, and the token reaches `/mcp` alone
//! (the platform's MCP server, its one resource: RFC 8707, RFC 9728).
//!
//! Every client is public (`token_endpoint_auth_method` `none`): nothing it
//! holds is secret but its tokens, so a code is bound to its client, its
//! redirect URI and its challenge, and spent once. A refresh token is
//! replaced at each use (RFC 9700, 2.2.2).

use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

/// The MCP server's path on the platform's origin, the one resource a
/// token reaches.
pub const MCP_PATH: &str = "/mcp";
/// How long a code waits for its token.
pub const CODE_TTL_MS: i64 = 10 * 60 * 1000;
/// How long an access token reaches `/mcp`: its client refreshes it.
pub const ACCESS_TTL_MS: i64 = 60 * 60 * 1000;
/// How long a refresh token waits for its use: a connection unused this
/// long asks its person again.
pub const REFRESH_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// A registration's body, at most.
pub const REGISTRATION_MAX_BYTES: usize = 8 * 1024;
/// A token request's body, at most.
pub const TOKEN_ASK_MAX_BYTES: usize = 4 * 1024;
/// A client's name, at most: what the person's Settings and mail call it.
pub const CLIENT_NAME_MAX_CHARS: usize = 64;
/// A registration's redirect URIs, at most.
pub const REDIRECT_URIS_MAX: usize = 8;
/// A redirect URI, at most.
pub const REDIRECT_URI_MAX_BYTES: usize = 512;
/// A client's `state`, at most, passed back as it came.
pub const STATE_MAX_BYTES: usize = 512;
/// Registrations the platform keeps, at most: a client registers at each
/// connect (claude.ai does), and one no one says yes to goes after
/// `UNUSED_CLIENT_MS`.
pub const CLIENTS_MAX: u64 = 100_000;
/// How long a registration no one has said yes to is kept.
pub const UNUSED_CLIENT_MS: i64 = 24 * 60 * 60 * 1000;
/// A client id, a code or a token: 32 random bytes, hex.
pub const TOKEN_HEX_LEN: usize = 64;

/// What the platform names a client that names itself nothing.
pub const UNNAMED: &str = "An MCP client";

/// An OAuth error answer (RFC 6749, 5.2; RFC 7591, 3.2.2): its code and
/// why, in words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refused {
    pub error: &'static str,
    pub error_description: String,
}

impl Refused {
    pub fn new(error: &'static str, why: impl Into<String>) -> Refused {
        Refused { error, error_description: why.into() }
    }
}

/// A registration, checked: the client's name and where it may be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    pub name: String,
    pub redirect_uris: Vec<String>,
}

/// A registration as a client sends it; what else it says is ignored.
#[derive(Deserialize)]
struct Registering {
    client_name: Option<String>,
    redirect_uris: Option<Vec<String>>,
    token_endpoint_auth_method: Option<String>,
    grant_types: Option<Vec<String>>,
    response_types: Option<Vec<String>>,
}

/// A registration's body, read and checked: a public client, sent back
/// only to https or to this computer, asking only for codes.
pub fn registration(body: &[u8]) -> Result<Registration, Refused> {
    let bad = |why: String| Refused::new("invalid_client_metadata", why);
    if body.len() > REGISTRATION_MAX_BYTES {
        return Err(bad(format!("a registration is at most {REGISTRATION_MAX_BYTES} bytes")));
    }
    let r: Registering = serde_json::from_slice(body).map_err(|e| bad(format!("a registration is a JSON object: {e}")))?;
    if r.token_endpoint_auth_method.as_deref().is_some_and(|m| m != "none") {
        return Err(bad("every client here is public: token_endpoint_auth_method is none".into()));
    }
    if r.grant_types.iter().flatten().any(|g| g != "authorization_code" && g != "refresh_token") {
        return Err(bad("grant_types are authorization_code and refresh_token".into()));
    }
    if r.response_types.iter().flatten().any(|t| t != "code") {
        return Err(bad("response_types is code".into()));
    }
    let uris = r.redirect_uris.unwrap_or_default();
    if uris.is_empty() || uris.len() > REDIRECT_URIS_MAX {
        return Err(Refused::new("invalid_redirect_uri", format!("a client names 1 to {REDIRECT_URIS_MAX} redirect URIs")));
    }
    if let Some(u) = uris.iter().find(|u| !redirect_ok(u)) {
        return Err(Refused::new("invalid_redirect_uri", format!("{u:?} is no redirect URI here: https, or http to this computer (localhost, 127.0.0.1 or [::1]), with no fragment, at most {REDIRECT_URI_MAX_BYTES} bytes")));
    }
    let name: String = r.client_name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(UNNAMED).chars().filter(|c| !c.is_control()).take(CLIENT_NAME_MAX_CHARS).collect();
    Ok(Registration { name, redirect_uris: uris })
}

/// Whether `uri` may be a redirect URI: https to a host, or http to this
/// computer (RFC 8252, 7.3: a desktop client listens on a port of its
/// own); no userinfo and no fragment.
pub fn redirect_ok(uri: &str) -> bool {
    if uri.len() > REDIRECT_URI_MAX_BYTES {
        return false;
    }
    let Ok(u) = Url::parse(uri) else { return false };
    let plain = u.username().is_empty() && u.password().is_none() && u.fragment().is_none() && u.host_str().is_some_and(|h| !h.is_empty());
    plain && (u.scheme() == "https" || (u.scheme() == "http" && loopback(&u)))
}

fn loopback(u: &Url) -> bool {
    matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

/// Whether `asked` is one of a client's `registered` redirect URIs: the
/// same string, or, to this computer over http, the same but for its port
/// (RFC 8252, 7.3).
pub fn redirect_matches(registered: &[String], asked: &str) -> bool {
    if registered.iter().any(|r| r == asked) {
        return true;
    }
    let Ok(a) = Url::parse(asked) else { return false };
    if !(a.scheme() == "http" && loopback(&a)) || a.fragment().is_some() {
        return false;
    }
    registered.iter().filter_map(|r| Url::parse(r).ok()).any(|r| r.scheme() == "http" && r.host_str() == a.host_str() && r.path() == a.path() && r.query() == a.query())
}

/// Whether a PKCE challenge is `S256`'s: 43 characters of unpadded
/// base64url (a SHA-256).
pub fn challenge_ok(challenge: &str) -> bool {
    challenge.len() == 43 && challenge.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Whether `verifier` is the one `challenge` was made from (RFC 7636,
/// 4.6): 43 to 128 unreserved characters whose SHA-256, base64url, is it.
pub fn verifier_matches(verifier: &str, challenge: &str) -> bool {
    let unreserved = |b: u8| b.is_ascii_alphanumeric() || b"-._~".contains(&b);
    if !(43..=128).contains(&verifier.len()) || !verifier.bytes().all(unreserved) {
        return false;
    }
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) == challenge
}

/// Whether `id` is one the platform made: a client id, a code or a token.
pub fn token_ok(id: &str) -> bool {
    id.len() == TOKEN_HEX_LEN && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// An authorization request (`GET /oauth/authorize`), as asked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Authorize {
    pub client_id: String,
    pub redirect_uri: String,
    pub state: Option<String>,
    pub challenge: String,
    response_type: String,
    method: String,
    resource: Option<String>,
}

/// Why an authorization request is refused, and where the refusal goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthorizeRefused {
    /// Its client or redirect URI cannot be trusted with an answer: a page
    /// says so, and nothing goes back to the client.
    Page(String),
    /// Back to its redirect URI, as RFC 6749 (4.1.2.1) says.
    Client(Refused),
}

impl Authorize {
    /// The request its query asks: each field once (a second is ignored).
    pub fn of<'a>(pairs: impl Iterator<Item = (std::borrow::Cow<'a, str>, std::borrow::Cow<'a, str>)>) -> Authorize {
        let mut a = Authorize::default();
        for (k, v) in pairs {
            let v = v.into_owned();
            match k.as_ref() {
                "client_id" if a.client_id.is_empty() => a.client_id = v,
                "redirect_uri" if a.redirect_uri.is_empty() => a.redirect_uri = v,
                "state" if a.state.is_none() => a.state = Some(v),
                "code_challenge" if a.challenge.is_empty() => a.challenge = v,
                "code_challenge_method" if a.method.is_empty() => a.method = v,
                "response_type" if a.response_type.is_empty() => a.response_type = v,
                "resource" if a.resource.is_none() => a.resource = Some(v),
                _ => {}
            }
        }
        a
    }

    /// Its client id and redirect URI, before the client's registration is
    /// read: well formed, or a page.
    pub fn named(&self) -> Result<(), AuthorizeRefused> {
        if !token_ok(&self.client_id) {
            return Err(AuthorizeRefused::Page("This link names no client this platform registered. Connect again from the app that sent you.".into()));
        }
        if !redirect_ok(&self.redirect_uri) {
            return Err(AuthorizeRefused::Page("This link would send you somewhere no client may be sent. Connect again from the app that sent you.".into()));
        }
        Ok(())
    }

    /// The rest, once its redirect URI is its client's: a code asked for,
    /// with an `S256` challenge, for `resource` (the platform's `/mcp`)
    /// when it names one. A refusal goes back to the client.
    pub fn checked(&self, resource: &str) -> Result<(), AuthorizeRefused> {
        let back = |error: &'static str, why: &str| Err(AuthorizeRefused::Client(Refused::new(error, why)));
        if self.response_type != "code" {
            return back("unsupported_response_type", "response_type is code");
        }
        if self.method != "S256" || !challenge_ok(&self.challenge) {
            return back("invalid_request", "a code_challenge, S256 (PKCE), is required");
        }
        if self.state.as_ref().is_some_and(|s| s.len() > STATE_MAX_BYTES) {
            return back("invalid_request", "state is at most 512 bytes");
        }
        if self.resource.as_deref().is_some_and(|r| r.trim_end_matches('/') != resource) {
            return back("invalid_target", "the one resource here is the platform's MCP server");
        }
        Ok(())
    }

    /// Where its person is sent with the client's answer: its redirect URI
    /// with `code` (or the refusal), its `state`, and `iss` the platform
    /// (RFC 9207), each added to the query it had.
    pub fn back(&self, issuer: &str, answer: Result<&str, &Refused>) -> String {
        let mut to = Url::parse(&self.redirect_uri).expect("a redirect URI that was checked parses");
        {
            let mut q = to.query_pairs_mut();
            match answer {
                Ok(code) => {
                    q.append_pair("code", code);
                }
                Err(r) => {
                    q.append_pair("error", r.error).append_pair("error_description", &r.error_description);
                }
            }
            if let Some(state) = &self.state {
                q.append_pair("state", state);
            }
            q.append_pair("iss", issuer);
        }
        to.into()
    }
}

/// A token request (`POST /oauth/token`), read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "grant", rename_all = "camelCase")]
pub enum TokenAsk {
    /// A code and the verifier its challenge was made from.
    Code { code: String, verifier: String, client_id: String, redirect_uri: String },
    /// A refresh token, replaced as it is spent.
    Refresh { refresh: String, client_id: String },
}

/// A token request's form (`application/x-www-form-urlencoded`), read: a
/// code's or a refresh's, each with what it needs; `resource`, where
/// named, the platform's `/mcp`.
pub fn token_ask(form: &[u8], resource: &str) -> Result<TokenAsk, Refused> {
    if form.len() > TOKEN_ASK_MAX_BYTES {
        return Err(Refused::new("invalid_request", format!("a token request is at most {TOKEN_ASK_MAX_BYTES} bytes")));
    }
    let mut fields = std::collections::BTreeMap::new();
    for (k, v) in url::form_urlencoded::parse(form) {
        if fields.insert(k.into_owned(), v.into_owned()).is_some() {
            return Err(Refused::new("invalid_request", "each field once"));
        }
    }
    let mut take = |k: &str| fields.remove(k).filter(|v| !v.is_empty());
    let client_id = take("client_id").ok_or_else(|| Refused::new("invalid_client", "a public client names its client_id"))?;
    if !token_ok(&client_id) {
        return Err(Refused::new("invalid_client", "no client this platform registered"));
    }
    if take("resource").is_some_and(|r| r.trim_end_matches('/') != resource) {
        return Err(Refused::new("invalid_target", "the one resource here is the platform's MCP server"));
    }
    let missing = |what: &str| Refused::new("invalid_request", format!("{what} is required"));
    match take("grant_type").as_deref() {
        Some("authorization_code") => {
            let code = take("code").ok_or_else(|| missing("code"))?;
            let verifier = take("code_verifier").ok_or_else(|| missing("code_verifier (PKCE)"))?;
            let redirect_uri = take("redirect_uri").ok_or_else(|| missing("redirect_uri"))?;
            Ok(TokenAsk::Code { code, verifier, client_id, redirect_uri })
        }
        Some("refresh_token") => Ok(TokenAsk::Refresh { refresh: take("refresh_token").ok_or_else(|| missing("refresh_token"))?, client_id }),
        _ => Err(Refused::new("unsupported_grant_type", "grant_type is authorization_code or refresh_token")),
    }
}

/// A token answer (RFC 6749, 5.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub token_type: String,
    /// Seconds.
    pub expires_in: i64,
    pub refresh_token: String,
}

impl Tokens {
    pub fn bearer(access: String, refresh: String) -> Tokens {
        Tokens { access_token: access, token_type: "Bearer".into(), expires_in: ACCESS_TTL_MS / 1000, refresh_token: refresh }
    }
}

/// The MCP server's protected resource metadata (RFC 9728).
#[derive(Debug, Serialize)]
pub struct ResourceMetadata {
    pub resource: String,
    pub authorization_servers: [String; 1],
    pub bearer_methods_supported: [&'static str; 1],
    pub resource_name: &'static str,
}

/// The authorization server's metadata (RFC 8414).
#[derive(Debug, Serialize)]
pub struct ServerMetadata {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub registration_endpoint: String,
    pub response_types_supported: [&'static str; 1],
    pub grant_types_supported: [&'static str; 2],
    pub code_challenge_methods_supported: [&'static str; 1],
    pub token_endpoint_auth_methods_supported: [&'static str; 1],
    pub authorization_response_iss_parameter_supported: bool,
}

/// The platform's metadata, `platform` its origin (no trailing slash): the
/// issuer and the resource's authorization server alike.
pub fn metadata(platform: &str) -> (ResourceMetadata, ServerMetadata) {
    assert!(!platform.ends_with('/'), "an origin, with no trailing slash");
    let resource = ResourceMetadata { resource: format!("{platform}{MCP_PATH}"), authorization_servers: [platform.to_string()], bearer_methods_supported: ["header"], resource_name: crate::mail::PRODUCT };
    let server = ServerMetadata {
        issuer: platform.to_string(),
        authorization_endpoint: format!("{platform}/oauth/authorize"),
        token_endpoint: format!("{platform}/oauth/token"),
        registration_endpoint: format!("{platform}/oauth/register"),
        response_types_supported: ["code"],
        grant_types_supported: ["authorization_code", "refresh_token"],
        code_challenge_methods_supported: ["S256"],
        token_endpoint_auth_methods_supported: ["none"],
        authorization_response_iss_parameter_supported: true,
    };
    (resource, server)
}

/// Where a client finds the MCP server's metadata: the `WWW-Authenticate`
/// of a 401 (RFC 9728, 5.1), `invalid` when a token came and is no good.
pub fn challenge(platform: &str, invalid: bool) -> String {
    let error = if invalid { ", error=\"invalid_token\"" } else { "" };
    format!("Bearer resource_metadata=\"{platform}/.well-known/oauth-protected-resource{MCP_PATH}\"{error}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: a registration is a public client's, sent back only to https
    /// or to this computer, named (or named for it), and anything else is
    /// refused with the code RFC 7591 says.
    #[test]
    fn a_registration_is_a_public_clients_sent_back_only_where_it_may_be() {
        let reg = |v: &str| registration(v.as_bytes());
        let claude = reg(r#"{"client_name":"Claude","redirect_uris":["https://claude.ai/api/mcp/auth_callback"],"grant_types":["authorization_code","refresh_token"],"token_endpoint_auth_method":"none","scope":"x"}"#);
        assert_eq!(claude, Ok(Registration { name: "Claude".into(), redirect_uris: vec!["https://claude.ai/api/mcp/auth_callback".into()] }));
        assert_eq!(reg(r#"{"redirect_uris":["http://localhost:6274/oauth/callback"]}"#).map(|r| r.name), Ok(UNNAMED.into()), "a client that names itself nothing");
        assert_eq!(reg(&format!(r#"{{"client_name":"{}\u0007","redirect_uris":["https://a.example/cb"]}}"#, "x".repeat(99))).map(|r| r.name.chars().count()), Ok(CLIENT_NAME_MAX_CHARS));
        let error = |v: &str| reg(v).map_err(|r| r.error);
        assert_eq!(error(r#"{"redirect_uris":["https://a.example/cb"],"token_endpoint_auth_method":"client_secret_basic"}"#), Err("invalid_client_metadata"));
        assert_eq!(error(r#"{"redirect_uris":["https://a.example/cb"],"grant_types":["client_credentials"]}"#), Err("invalid_client_metadata"));
        assert_eq!(error(r#"{"redirect_uris":["https://a.example/cb"],"response_types":["token"]}"#), Err("invalid_client_metadata"));
        assert_eq!(error(r#"{"client_name":"x"}"#), Err("invalid_redirect_uri"));
        assert_eq!(error(r#"{"redirect_uris":[]}"#), Err("invalid_redirect_uri"));
        for bad in ["http://evil.example/cb", "https://a.example/cb#x", "https://u:p@a.example/cb", "javascript:alert(1)", "cursor://cb"] {
            assert_eq!(error(&format!(r#"{{"redirect_uris":["{bad}"]}}"#)), Err("invalid_redirect_uri"), "{bad}");
        }
        assert_eq!(error("[1]"), Err("invalid_client_metadata"));
        assert_eq!(error(&format!(r#"{{"client_name":"{}","redirect_uris":["https://a.example/cb"]}}"#, "x".repeat(REGISTRATION_MAX_BYTES))), Err("invalid_client_metadata"));
    }

    /// Goal: a redirect URI asked is one registered, exactly, or to this
    /// computer on another port (RFC 8252); nothing else.
    #[test]
    fn a_redirect_is_one_registered_or_this_computers_on_another_port() {
        let reg = vec!["https://claude.ai/api/mcp/auth_callback".to_string(), "http://127.0.0.1:3118/callback".to_string()];
        assert!(redirect_matches(&reg, "https://claude.ai/api/mcp/auth_callback"));
        assert!(redirect_matches(&reg, "http://127.0.0.1:50211/callback"), "a desktop client's own port");
        assert!(!redirect_matches(&reg, "https://claude.ai/api/mcp/auth_callback/"));
        assert!(!redirect_matches(&reg, "http://127.0.0.1:50211/other"));
        assert!(!redirect_matches(&reg, "http://localhost:3118/callback"), "another host");
        assert!(!redirect_matches(&reg, "https://claude.ai.evil.example/api/mcp/auth_callback"));
    }

    /// Goal: PKCE is S256's, checked against RFC 7636's own example.
    #[test]
    fn a_verifier_matches_its_challenge_as_rfc_7636_says() {
        let (verifier, challenge) = ("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk", "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert!(challenge_ok(challenge) && verifier_matches(verifier, challenge));
        assert!(!verifier_matches("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXK", challenge));
        assert!(!verifier_matches("short", challenge));
        assert!(!challenge_ok("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-c") && !challenge_ok(&format!("{challenge}=")));
    }

    /// Goal: an authorization request whose client or redirect URI is no
    /// good is a page; anything else wrong goes back to the client, with
    /// its state and the issuer; a good one asks a code for the platform's
    /// `/mcp`.
    #[test]
    fn an_authorization_request_is_refused_where_rfc_6749_says() {
        let id = "a".repeat(64);
        let q = |extra: &str| format!("client_id={id}&redirect_uri=https%3A%2F%2Fclaude.ai%2Fcb%3Fx%3D1&response_type=code&code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256&state=s1{extra}");
        let of = |q: &str| Authorize::of(url::form_urlencoded::parse(q.as_bytes()));
        let resource = "https://finite.example/mcp";
        let good = of(&q("&resource=https%3A%2F%2Ffinite.example%2Fmcp"));
        assert_eq!((good.named(), good.checked(resource)), (Ok(()), Ok(())));
        assert_eq!(of(&q("")).checked(resource), Ok(()), "naming no resource");
        assert!(matches!(of("redirect_uri=https%3A%2F%2Fa.example%2Fcb").named(), Err(AuthorizeRefused::Page(_))));
        assert!(matches!(of(&format!("client_id={id}&redirect_uri=http%3A%2F%2Fevil.example%2Fcb")).named(), Err(AuthorizeRefused::Page(_))));
        let refused = |a: Authorize| match a.checked(resource) {
            Err(AuthorizeRefused::Client(r)) => r.error,
            other => panic!("{other:?}"),
        };
        assert_eq!(refused(of(&q("&resource=https%3A%2F%2Fother.example%2Fmcp"))), "invalid_target");
        assert_eq!(refused(of(&q("").replace("S256", "plain"))), "invalid_request");
        assert_eq!(refused(of(&q("").replace("response_type=code", "response_type=token"))), "unsupported_response_type");
        assert_eq!(good.back("https://finite.example", Ok("c0de")), "https://claude.ai/cb?x=1&code=c0de&state=s1&iss=https%3A%2F%2Ffinite.example");
        let denied = Refused::new("access_denied", "no");
        assert_eq!(good.back("https://finite.example", Err(&denied)), "https://claude.ai/cb?x=1&error=access_denied&error_description=no&state=s1&iss=https%3A%2F%2Ffinite.example");
    }

    /// Goal: a token request is a code's, with its verifier and redirect
    /// URI, or a refresh's, each from a client the platform registered;
    /// anything else is refused with RFC 6749's code.
    #[test]
    fn a_token_request_is_a_codes_or_a_refreshs() {
        let id = "b".repeat(64);
        let resource = "https://finite.example/mcp";
        let ask = |f: String| token_ask(f.as_bytes(), resource);
        let code = ask(format!("grant_type=authorization_code&code=c&code_verifier=v&redirect_uri=https%3A%2F%2Fa.example%2Fcb&client_id={id}&resource=https%3A%2F%2Ffinite.example%2Fmcp"));
        assert_eq!(code, Ok(TokenAsk::Code { code: "c".into(), verifier: "v".into(), client_id: id.clone(), redirect_uri: "https://a.example/cb".into() }));
        assert_eq!(ask(format!("grant_type=refresh_token&refresh_token=r&client_id={id}")), Ok(TokenAsk::Refresh { refresh: "r".into(), client_id: id.clone() }));
        let error = |f: String| ask(f).map_err(|r| r.error);
        assert_eq!(error("grant_type=refresh_token&refresh_token=r".into()), Err("invalid_client"));
        assert_eq!(error(format!("grant_type=client_credentials&client_id={id}")), Err("unsupported_grant_type"));
        assert_eq!(error(format!("grant_type=authorization_code&code=c&client_id={id}&redirect_uri=x")), Err("invalid_request"), "no verifier");
        assert_eq!(error(format!("grant_type=refresh_token&refresh_token=r&client_id={id}&resource=https%3A%2F%2Fx.example%2Fmcp")), Err("invalid_target"));
        assert_eq!(error(format!("grant_type=refresh_token&refresh_token=r&refresh_token=s&client_id={id}")), Err("invalid_request"));
    }

    /// Goal: the metadata names the platform as the issuer and the
    /// resource's one authorization server, with codes, S256 and public
    /// clients alone; a 401 says where it is.
    #[test]
    fn the_metadata_names_the_platform_and_its_one_resource() {
        let (resource, server) = metadata("https://finite.example");
        assert_eq!((resource.resource.as_str(), &resource.authorization_servers[0]), ("https://finite.example/mcp", &server.issuer));
        assert_eq!(server.token_endpoint, "https://finite.example/oauth/token");
        let json = serde_json::to_value(&server).unwrap();
        assert_eq!(json["code_challenge_methods_supported"], serde_json::json!(["S256"]));
        assert_eq!(json["authorization_response_iss_parameter_supported"], true);
        assert_eq!(challenge("https://finite.example", true), "Bearer resource_metadata=\"https://finite.example/.well-known/oauth-protected-resource/mcp\", error=\"invalid_token\"");
        let t = serde_json::to_value(Tokens::bearer("a".into(), "r".into())).unwrap();
        assert_eq!((t["token_type"].as_str(), t["expires_in"].as_i64()), (Some("Bearer"), Some(3600)));
    }
}
