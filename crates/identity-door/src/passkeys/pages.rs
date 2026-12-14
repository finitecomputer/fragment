//! The passkey door's pages: sign in, enroll from an invite, add a
//! passkey, save new backup words or (the home's owner) invite, list and
//! remove the home's people, and recover a lost passkey by the backup key. Each is one small HTML page and the door's own script
//! (door.js, with BIP-39's list before it, backup.rs), from the door's own
//! origin, nothing loaded from anywhere else; every value in them is
//! escaped.

/// The door's script: BIP-39's English list as `WORDS`, then door.js.
pub const SCRIPT: &str = concat!("\"use strict\";\nconst WORDS = `\n", include_str!("bip39-english.txt"), "`.trim().split(\"\\n\");\n", include_str!("door.js"));

// `[hidden]` first: a form's `display:grid` would otherwise show what
// the page hides
const STYLE: &str = "[hidden]{display:none!important}body{font:16px/1.5 system-ui,sans-serif;margin:0;background:#fafaf9;color:#1c1917}\
main{max-width:26rem;margin:12vh auto;padding:0 16px}h1{font-size:1.4rem;margin:0 0 1rem}\
form{display:grid;gap:.6rem;margin:0 0 1.6rem}input{font:inherit;padding:.55rem .7rem;border:1px solid #d6d3d1;border-radius:8px}\
button{font:inherit;padding:.6rem;border:0;border-radius:8px;background:#1c1917;color:#fafaf9;cursor:pointer}\
button:disabled{opacity:.5}.bad{color:#b91c1c}textarea{font:inherit;padding:.55rem .7rem;border:1px solid #d6d3d1;border-radius:8px}\
ol.words{columns:2;font:600 1rem/1.8 ui-monospace,monospace;padding-left:2rem;margin:0 0 1rem}h2{font-size:1.1rem;margin:1.6rem 0 .5rem}\
ul.people{list-style:none;padding:0;margin:0 0 1.6rem}ul.people li{display:flex;justify-content:space-between;align-items:center;gap:.6rem;padding:.45rem 0;border-bottom:1px solid #d6d3d1;overflow-wrap:anywhere}\
ul.people button{padding:.3rem .8rem;flex:none}\
@media (prefers-color-scheme:dark){body{background:#1c1917;color:#f5f5f4}input,textarea{background:#292524;color:inherit;border-color:#44403c}\
button{background:#f5f5f4;color:#1c1917}ul.people li{border-color:#44403c}}";

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

fn page(title: &str, data: &[(&str, &str)], body: &str) -> String {
    let attrs: String = data.iter().map(|(k, v)| format!(" data-{k}=\"{}\"", esc(v))).collect();
    format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<title>{t}</title><style>{STYLE}</style><main{attrs}><h1>{t}</h1>{body}<p id=\"said\" role=\"status\"></p></main><script src=\"{base}/passkeys.js\"></script></html>",
        t = esc(title),
        base = esc(data.iter().find(|(k, _)| *k == "base").map(|(_, v)| *v).unwrap_or("")),
    )
}

/// The sign-in: an email, then that account's passkey.
pub fn signin(base: &str, sealed: &str, hint: Option<&str>) -> String {
    let hint = esc(hint.unwrap_or(""));
    page(
        "Sign in",
        &[("base", base), ("state", sealed)],
        &format!(
            "<form id=\"signin\"><input name=\"email\" type=\"email\" autocomplete=\"username webauthn\" placeholder=\"Email\" value=\"{hint}\" required>\
<button>Sign in with your passkey</button></form><p><a href=\"{b}/passkeys\">Add a passkey on another device</a></p>\
<p><a id=\"lost\" href=\"{b}/passkeys/recover\">Lost your passkey?</a></p>",
            b = esc(base)
        ),
    )
}

/// Backup words, new: shown, then typed back (door.js `newWords`).
const WORDS_SECTION: &str = "<section id=\"words\" hidden><h2>Your backup words</h2>\
<p>Write these 12 words down, in order, and keep them somewhere safe. They are the only way back in if you lose your passkey. \
Lose both, and nobody can get into this account, not even the people who run this home.</p><ol id=\"shown\" class=\"words\"></ol>\
<form id=\"keep\"><textarea name=\"words\" rows=\"3\" autocomplete=\"off\" autocapitalize=\"none\" spellcheck=\"false\" placeholder=\"Type the 12 words back\" required></textarea>\
<button>I saved them</button></form></section>";

/// An invite's page: save the account's backup words, then make its first
/// passkey; the account is made with both, or not at all.
pub fn enroll(base: &str, invite: &str, email: &str) -> String {
    page(
        "Make your account",
        &[("base", base), ("invite", invite)],
        &format!(
            "<p>For {}.</p>{WORDS_SECTION}<form id=\"enroll\" hidden><button>Make a passkey</button></form>\
<section id=\"made\" hidden><p><a>Continue</a></p></section>",
            esc(email)
        ),
    )
}

/// A lost passkey: the account's email and backup words make a new one,
/// which replaces the others.
pub fn recover(base: &str) -> String {
    page(
        "Lost your passkey?",
        &[("base", base)],
        "<p>Your backup words make a new passkey on this device. Your other passkeys stop working.</p>\
<form id=\"recover\"><input name=\"email\" type=\"email\" autocomplete=\"username\" placeholder=\"Email\" required>\
<textarea name=\"words\" rows=\"3\" autocomplete=\"off\" autocapitalize=\"none\" spellcheck=\"false\" placeholder=\"Your 12 backup words\" required></textarea>\
<button>Make a new passkey</button></form><section id=\"made\" hidden><p><a>Continue</a></p></section>",
    )
}

/// Another passkey, or new backup words, each approved by one of the
/// account's own.
pub fn manage(base: &str) -> String {
    page(
        "Passkeys",
        &[("base", base)],
        &format!(
            "<form id=\"add\"><input name=\"email\" type=\"email\" autocomplete=\"username webauthn\" placeholder=\"Email\" required>\
<button>Add a passkey (use one you have first)</button></form>\
<h2>Backup words</h2><p>New words replace your old ones, which stop working.</p>\
<form id=\"replace\"><input name=\"email\" type=\"email\" autocomplete=\"username webauthn\" placeholder=\"Email\" required>\
<button>Make new backup words</button></form>{WORDS_SECTION}\
<h2>Invite someone</h2><p>Only this home's owner invites people to it, with one of the owner's passkeys. \
The link makes one account, for that email, and works for a day.</p>\
<form id=\"invite\"><input name=\"email\" type=\"email\" autocomplete=\"username webauthn\" placeholder=\"Your email\" required>\
<input name=\"invitee\" type=\"email\" autocomplete=\"off\" placeholder=\"Their email\" required>\
<button>Make an invite link</button></form><input id=\"link\" readonly hidden aria-label=\"The invite link\">\
<h2>People in this home</h2><p>Only this home's owner sees who is here, and removes someone, each with one of the owner's passkeys. \
Someone removed can no longer sign in here.</p>\
<form id=\"people\"><input name=\"email\" type=\"email\" autocomplete=\"username webauthn\" placeholder=\"Your email\" required>\
<button>Show the people here</button></form><ul id=\"listed\" class=\"people\" hidden></ul>"
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // Goal: every value a page carries is escaped; the script is the
    // door's own, from its base.
    #[test]
    fn pages_escape_what_they_carry() {
        let p = signin("/__door", "a\"b<c", Some("x\"><script>"));
        assert!(p.contains("data-state=\"a&quot;b&lt;c\"") && !p.contains("<script>alert") && !p.contains("x\"><script>"));
        assert!(p.contains("<script src=\"/__door/passkeys.js\"></script>"));
        assert_eq!(p.matches("<script").count(), 1, "one script, the door's own");
        let e = enroll("/__door", "tok", "a<b@example.com");
        assert!(e.contains("a&lt;b@example.com") && e.contains("data-invite=\"tok\""));
        assert!(!p.contains("http") && !e.contains("http") && !manage("/__door").contains("http") && !recover("/__door").contains("http"), "nothing loaded from elsewhere");
        assert!(p.contains("href=\"/__door/passkeys/recover\""), "the sign-in says where a lost passkey goes");
        let m = manage("/__door");
        assert!(m.contains("<form id=\"invite\">") && m.contains("name=\"invitee\"") && m.contains("id=\"link\" readonly hidden"), "the owner's invite, its link hidden until made");
        assert!(m.contains("<form id=\"people\">") && m.contains("<ul id=\"listed\" class=\"people\" hidden></ul>"), "the home's people, hidden until the owner's passkey shows them");
        assert!(SCRIPT.starts_with("\"use strict\";\nconst WORDS = `\nabandon\n") && SCRIPT.contains("zoo\n`.trim()"), "the list, before the script");
    }
}
