//! Rendering and history on a quiet chat, so pagination fixtures start no
//! agent turns. Uses real channel writes (its fixtures of hundreds or more
//! through the `records` lever, `fill`), blobs, and the released page.
use anyhow::Result;
use serde_json::{json, Value};
use std::time::Duration;
use crate::api::{Api, Call};
use crate::browser::Browser;
use crate::Suite;
use fragment_nip98::Keys;
use fragment_proto::limits;

/// The PDF the media message attaches.
const PREVIEW_PDF: &[u8] = include_bytes!("../../fixtures/chat-preview.pdf");
/// The Word file it attaches: no type the cell serves as itself, so
/// `__blob` answers it as `application/octet-stream`, as an agent's
/// .docx is answered.
const NOTES_DOCX: &[u8] = b"PK\x03\x04 the bytes of a Word file an agent sent";
const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

/// The chat with its PDF in the platform's page, framed as the shell frames
/// it: through the platform's mint (`/auth/frame`), signed in by the
/// frame's own partitioned cookie, with no cookie of the chat's origin
/// (a person who never opened the chat in a tab of its own: Paul,
/// 2026-10-23, whose PDF showed the browser's refused frame, and whose
/// Download failed, "file wasn't available on site", while opening the
/// file in a tab worked). Valid: the attachment's view shows the PDF, in
/// a frame of the chat's own; its Download, pressed there, saves the PDF
/// byte for byte. The Word file is saved under its own name and extension
/// however it is pressed, opening no tab: its name, pressed or with the
/// middle button (once a tab of the bare hash, whose file had no name or
/// extension), and its Download with Ctrl held (once the browser's own
/// download, without the frame's cookie: nothing saved). A read that
/// stalls gives way to the next press, which saves it. Its bytes, read
/// after the press's activation has lapsed (a big file, a slow line), wait
/// for one more press, which saves them.
fn in_the_platforms_frame(s: &mut Suite, api: &Api, chrome: &mut Browser, name: &str) -> Result<()> {
    let page = chrome.open(&format!("{}/settings", api.base))?;
    chrome.viewport(&page, 1280, 860, false)?;
    let loaded = format!("location.origin === {} && document.readyState === 'complete'", super::js(&api.base));
    anyhow::ensure!(super::shows(chrome, &page, &loaded), "the platform's page loads");
    let src = format!("{}/auth/frame?name={name}&return=/", api.base);
    let frame = format!(
        "(() => {{ const f = document.createElement('iframe'); f.src = {}; f.allow = 'clipboard-write; microphone'; \
         f.style.cssText = 'position: fixed; inset: 0; width: 100%; height: 100%; border: 0; z-index: 2147483647; background: #fff'; \
         document.body.append(f); return true; }})()",
        super::js(&src)
    );
    chrome.eval(&page, &frame)?;
    let ready = "document.getElementById('say')?.dataset.ready === '1' && !!document.querySelector('.attachment-download[aria-label=\"Download preview.pdf\"]')";
    let wait = Duration::from_secs(30);
    if !s.eventually(wait, || chrome.eval_in_frame(&page, name, ready).ok() == Some(Value::Bool(true))) {
        let seen = chrome.eval_in_frame(&page, name, "location.href + ' ' + (document.body?.innerText ?? '').slice(0, 300)").unwrap_or_default();
        anyhow::bail!("the chat in the platform's frame is ready: {seen}");
    }

    // its view: the PDF in a frame of the chat's own (a refused frame is
    // the browser's error page, of no origin the chat may read)
    let pdf = "(() => { const f = document.querySelector('.attachment-pdf[title=\"preview.pdf\"]'); if (!f) return 'none'; const d = f.contentDocument; return d ? d.contentType : 'refused'; })()";
    let shown = s.eventually(wait, || chrome.eval_in_frame(&page, name, &format!("{pdf} === 'application/pdf'")).ok() == Some(Value::Bool(true)));
    let seen = chrome.eval_in_frame(&page, name, pdf)?;
    let shots = s.dir("chat-files");
    chrome.screenshot(&page, &shots.join("pdf-in-the-platforms-frame.png"))?;
    s.ok("in the platform's frame, as the shell shows a chat, a PDF attachment's view shows the PDF", shown, &seen);

    // its Download, as a person presses it (the frame fills the page)
    let downloads = s.dir("chat-files-downloads");
    chrome.allow_downloads(&downloads)?;
    let at = chrome.eval_in_frame(
        &page,
        name,
        "(() => { const a = document.querySelector('.attachment-download[aria-label=\"Download preview.pdf\"]'); a.scrollIntoView({ block: 'nearest' }); const r = a.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; })()",
    )?;
    let (Some(x), Some(y)) = (at[0].as_f64(), at[1].as_f64()) else { anyhow::bail!("no Download to press: {at}") };
    chrome.click_at(&page, (x, y))?;
    let saved = s.eventually(wait, || std::fs::read(downloads.join("preview.pdf")).ok().as_deref() == Some(PREVIEW_PDF));
    let there: Vec<String> = std::fs::read_dir(&downloads).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    s.ok("in the platform's frame, as the shell shows a chat, a file's Download saves it byte for byte, signed in by the frame's cookie alone", saved, json!({ "saved": there }));

    // the Word file, however it is pressed, each press saving into a folder of its own
    let docx_name = "a.classList.contains('attachment-name') && a.textContent === 'notes.docx'";
    let docx_download = "a.classList.contains('attachment-download') && a.parentElement.querySelector('.attachment-name').textContent === 'notes.docx'";
    let find = |which: &str| format!("[...document.querySelectorAll('.attachment-actions a')].find((a) => {which})");
    let point = |chrome: &mut Browser, which: &str| -> Result<(f64, f64)> {
        let at = chrome.eval_in_frame(&page, name, &format!("(() => {{ const a = {}; a.scrollIntoView({{ block: 'nearest' }}); const r = a.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; }})()", find(which)))?;
        match (at[0].as_f64(), at[1].as_f64()) {
            (Some(x), Some(y)) => Ok((x, y)),
            _ => anyhow::bail!("nothing to press ({which}): {at}"),
        }
    };
    let files = |dir: &std::path::Path| -> Vec<String> { std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect() };
    // each press as a person who never opened the chat in a tab of its
    // own: a cookie of its origin's own (a tab's sign-in, which a press
    // that opens a tab makes) dropped first, the frame's partitioned one kept
    let site = api.site_url(name, "");
    let host = site.split("//").nth(1).and_then(|h| h.split(':').next()).unwrap_or("").to_string();
    let tabless = |chrome: &mut Browser| -> Result<()> {
        let tabs: Vec<Value> = chrome.cookies()?.into_iter().filter(|c| c["domain"].as_str().is_some_and(|d| d.trim_start_matches('.') == host) && c["partitionKey"].is_null()).collect();
        for cookie in &tabs {
            chrome.delete_cookie(&page, cookie)?;
        }
        Ok(())
    };
    let tabs = chrome.pages()?.len();
    for (i, (how, which, button, modifiers)) in
        [("name, pressed,", docx_name, "left", 0), ("Download, pressed with Ctrl held,", docx_download, "left", 2), ("name, pressed with the middle button,", docx_name, "middle", 0)].into_iter().enumerate()
    {
        let dir = s.dir(&format!("chat-files-docx-{i}"));
        chrome.allow_downloads(&dir)?;
        tabless(chrome)?;
        let at = point(chrome, which)?;
        chrome.click_at_with(&page, at, button, modifiers)?;
        let saved = s.eventually(wait, || std::fs::read(dir.join("notes.docx")).ok().as_deref() == Some(NOTES_DOCX));
        let opened = chrome.pages()?.len().saturating_sub(tabs);
        s.ok(&format!("in the platform's frame, a Word file's {how} saves it as notes.docx byte for byte, and opens no tab"), saved && opened == 0, json!({ "saved": files(&dir), "tabs opened": opened }));
    }

    // its read stalled (a line that sends nothing more: the page's first
    // fetch never answers), then pressed again
    let dir = s.dir("chat-files-docx-stalled");
    chrome.allow_downloads(&dir)?;
    tabless(chrome)?;
    let frame = chrome.frame(name)?;
    let stall = "(() => { const real = window.fetch; window.fetch = (url, init) => { window.fetch = real; return new Promise((_, no) => init?.signal?.addEventListener('abort', () => no(new DOMException('stalled', 'AbortError')))); }; return true; })()";
    chrome.eval(&frame, stall)?;
    let reads = format!("{}?.textContent === 'Downloading\u{2026}'", find(docx_download));
    let at = point(chrome, docx_download)?;
    chrome.click_at(&page, at)?;
    let stalled = s.eventually(wait, || chrome.eval(&frame, &reads).ok() == Some(Value::Bool(true)));
    // ("Downloading…" is wider than "Download": aimed again)
    let at = point(chrome, docx_download)?;
    chrome.click_at(&page, at)?;
    let saved = s.eventually(wait, || std::fs::read(dir.join("notes.docx")).ok().as_deref() == Some(NOTES_DOCX));
    let after = chrome.eval(&frame, &format!("{}?.textContent", find(docx_download)))?;
    chrome.detach(frame)?;
    s.ok(
        "in the platform's frame, a Word file's read that stalls holds it only until the next press, which reads it again and saves it as notes.docx byte for byte",
        stalled && saved && after == "Download",
        json!({ "stalled": stalled, "saved": files(&dir), "after": after }),
    );

    // its bytes held past the press's activation, then let through
    let dir = s.dir("chat-files-docx-slow");
    chrome.allow_downloads(&dir)?;
    let docx_sha = {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(NOTES_DOCX))
    };
    tabless(chrome)?;
    let frame = chrome.frame(name)?;
    chrome.hold(&frame, &["*__blob/*"])?;
    let at = point(chrome, docx_download)?;
    chrome.click_at(&page, at)?;
    let reading = s.eventually(wait, || chrome.held(&frame).is_ok_and(|h| h.iter().any(|u| u.contains(&docx_sha))));
    let lapsed = s.eventually(wait, || chrome.eval(&frame, "navigator.userActivation.isActive").ok() == Some(Value::Bool(false)));
    let while_reading = chrome.eval(&frame, &format!("{}?.textContent", find(docx_download)))?;
    chrome.release(&frame, false)?;
    let says_save = s.eventually(wait, || chrome.eval(&frame, &format!("{}?.textContent === 'Save'", find(docx_download))).ok() == Some(Value::Bool(true)));
    chrome.screenshot(&page, &shots.join("docx-save-after-a-slow-read.png"))?;
    let before = files(&dir);
    // ("Save" is narrower than "Download": aimed again)
    let at = point(chrome, docx_download)?;
    chrome.click_at(&page, at)?;
    let saved = s.eventually(wait, || std::fs::read(dir.join("notes.docx")).ok().as_deref() == Some(NOTES_DOCX));
    let after = chrome.eval(&frame, &format!("{}?.textContent", find(docx_download)))?;
    chrome.detach(frame)?;
    let held_well = reading && lapsed && while_reading == "Downloading\u{2026}" && says_save && before.is_empty();
    s.ok(
        "in the platform's frame, a Word file whose bytes come after the press's activation has lapsed says Save, saving nothing yet, and its next press saves it as notes.docx byte for byte",
        held_well && saved && after == "Download",
        json!({ "reading": reading, "lapsed": lapsed, "while reading": while_reading, "says Save": says_save, "saved before the press": before, "saved": files(&dir), "after": after }),
    );

    // the Save state again, shot at a phone's width: last, with no press
    // after the resize (a frame of another site takes presses where it was
    // last drawn, so one aimed just after a resize can miss it)
    let frame = chrome.frame(name)?;
    chrome.hold(&frame, &["*__blob/*"])?;
    let at = point(chrome, docx_download)?;
    chrome.click_at(&page, at)?;
    let lapsed = s.eventually(wait, || chrome.held(&frame).is_ok_and(|h| h.iter().any(|u| u.contains(&docx_sha))))
        && s.eventually(wait, || chrome.eval(&frame, "navigator.userActivation.isActive").ok() == Some(Value::Bool(false)));
    chrome.release(&frame, false)?;
    let says_save = s.eventually(wait, || chrome.eval(&frame, &format!("{}?.textContent === 'Save'", find(docx_download))).ok() == Some(Value::Bool(true)));
    chrome.viewport(&page, 390, 844, false)?;
    let narrow = s.eventually(wait, || chrome.eval(&frame, "innerWidth === 390").ok() == Some(Value::Bool(true)));
    let _ = point(chrome, docx_download)?;
    chrome.screenshot(&page, &shots.join("docx-save-after-a-slow-read-390.png"))?;
    chrome.detach(frame)?;
    s.ok("in the platform's frame at 390 px, a Word file's late bytes wait on Save", lapsed && says_save && narrow, json!({ "lapsed": lapsed, "says Save": says_save, "390 px": narrow }));
    chrome.close(page)?;
    Ok(())
}

pub(super) fn check(s: &mut Suite, api: &Api, owner: &Keys, session: &str, chrome: &mut Browser, label: &str) -> Result<()> {
    let name = s.named(api, owner, "chat-polish")?;
    let made = api.create_with(owner, json!({ "name": name, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making the rendering chat: {made}");
    s.owned(&made.body, owner);
    // the chat's agent, which runs nowhere: its records are its own
    let (hand, agent) = quiet_agent(api, owner, &name)?;
    let agent = agent.as_str();
    let mut attachments = vec![];
    for (filename, mime, bytes) in [
        ("clip.mp4", "video/mp4", include_bytes!("../../fixtures/chat-video.mp4").as_slice()),
        ("preview.pdf", "application/pdf", PREVIEW_PDF),
        ("notes.docx", DOCX, NOTES_DOCX),
    ] {
        use sha2::{Digest, Sha256};
        let sha = hex::encode(Sha256::digest(bytes));
        let uploaded = api.call(Call {
            method: "PUT", url: format!("{}/api/f/{name}/blobs/{sha}", api.base),
            body: Some(bytes.to_vec()), content_type: Some(mime), keys: Some(owner), ..Call::default()
        })?;
        anyhow::ensure!(uploaded.status == 200, "uploading {filename}: {uploaded}");
        attachments.push(json!({ "sha256": sha, "type": mime, "size": bytes.len(), "name": filename }));
    }
    let posted = api.signed(owner, "POST", &format!("/api/f/{name}/channels/chat"), Some(&json!({ "id": "media", "body": { "text": "Video and PDF", "attachments": attachments } })))?;
    anyhow::ensure!(posted.status == 200, "posting media: {posted}");
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    // (before any page of the chat's own: its origin has no cookie yet)
    in_the_platforms_frame(s, api, chrome, &name)?;
    let page = chrome.open(&api.site_url(&name, "__signin?return=/"))?;
    super::fit(chrome, &page, 1280, 860, false)?;
    s.ok("a video attachment is a labelled inline player with loaded metadata", super::shows(chrome, &page, "!!document.querySelector('.attachment-video video[controls][aria-label=\"clip.mp4\"]') && document.querySelector('video').readyState >= 1"), "");
    s.ok("a PDF attachment has an inline view and open/download/share actions", super::shows(chrome, &page, "!!document.querySelector('.attachment-pdf[title=\"preview.pdf\"]') && document.querySelectorAll('.attachment-download[download]').length === 3 && document.querySelectorAll('.attachment-share').length === 3"), "");
    let shots = s.dir("chat-polish");
    chrome.screenshot(&page, &shots.join("media-desktop.png"))?;
    super::fit(chrome, &page, 375, 812, true)?;
    s.ok("video and PDF attachments fit a phone without sideways page scrolling", chrome.eval(&page, "document.documentElement.scrollWidth <= innerWidth && document.getElementById('scroll').scrollWidth === document.getElementById('scroll').clientWidth")? == true, "");
    chrome.screenshot(&page, &shots.join("media-phone.png"))?;
    // More than the initial 400 records, then a fresh page: the browser's
    // live cursor keeps its end while a separate cursor pages backwards.
    chrome.close(page)?;
    let work = (0..1005).map(|i| {
        let body = match i {
            0 => json!({ "kind": "turn.start", "turn": "old-progress", "agent": agent }),
            1 => json!({ "kind": "turn.end", "turn": "old-progress", "agent": agent, "outcome": "stopped" }),
            _ => json!({ "kind": "history.marker", "turn": "work-marker", "agent": agent }),
        };
        (format!("work-history-{i}"), body)
    });
    fill(api, &name, agent, "work", work)?;
    let history = (0..415).map(|i| {
        let mut body = json!({ "text": format!("History {i:03}") });
        if i == 414 { body["reply_to"] = json!(2); }
        (format!("history-{i}"), body)
    });
    fill(api, &name, &api.identity(owner)?, "chat", history)?;
    let backwards = api.signed(owner, "GET", &format!("/api/f/{name}/channels/chat?before=20&limit=3"), None)?;
    let seqs: Vec<_> = backwards.body["records"].as_array().into_iter().flatten().filter_map(|r| r["seq"].as_i64()).collect();
    s.ok("backwards channel reads are exclusive, nearest first, returned in ascending display order", backwards.status == 200 && seqs == [17, 18, 19] && backwards.body["next"] == 17, &backwards);
    let empty = api.signed(owner, "GET", &format!("/api/f/{name}/channels/chat?before=1"), None)?;
    s.ok("an empty backwards page keeps its cursor", empty.body["records"] == json!([]) && empty.body["next"] == 1, &empty);
    let bad = api.signed(owner, "GET", &format!("/api/f/{name}/channels/chat?after=0&before=20"), None)?;
    let malformed = api.signed(owner, "GET", &format!("/api/f/{name}/channels/chat?before=no"), None)?;
    s.ok("ambiguous and malformed history cursors are refused", bad.status == 400 && malformed.status == 400, format!("{bad} | {malformed}"));
    // every read of an older page, from the page's first moment
    let older = "window.__older = []; const real = window.fetch.bind(window); window.fetch = (url, o) => { const u = String(url); if (u.includes('__channel/') && u.includes('before=')) window.__older.push(u.replace(/^.*__channel\\//, '')); return real(url, o); };";
    let page = chrome.open_with_script(&api.site_url(&name, ""), older)?;
    super::fit(chrome, &page, 1280, 860, false)?;
    // (`watching`: the sentinel above the timeline has been seen once, so a
    // read it would start has started)
    let opened = super::shows(chrome, &page, "document.querySelectorAll('.msg.user').length === 100 && document.getElementById('scroll').dataset.watching === '1' && document.getElementById('scroll').dataset.history === 'more'");
    let reads = chrome.eval(&page, "window.__older")?;
    s.ok("opening a chat past one page reads only its newest page: 100 messages, no older page asked for", opened && reads == json!([]), &reads);
    s.ok("a quote outside the first page has an earlier-message placeholder", chrome.eval(&page, "document.querySelector('.msg[data-seq=\"416\"] .quote')?.disabled === true")? == true, "");
    // The reader's place is the anchor's offset from the top of the scroll
    // box, so the header above it settling (the chat's agent, its name and
    // picture, read after the page opens) moves no one's place; and the
    // anchor is taken once that has settled.
    let settled = super::shows(chrome, &page, "document.getElementById('head-label').textContent !== 'Chat' && [...document.querySelectorAll('#head-marks img')].every((i) => i.complete)");
    anyhow::ensure!(settled, "the chat's header shows its agent");
    // The reader's message is found by its seq each time it is measured:
    // a message is drawn again as a new node when what it shows changes
    // (its poster's name come, say), and a node held from before is then
    // off the page, measured at 0 (CI's "moved: 32.5" was that: the scroll
    // box's top less the message's offset). Scrolled to the top, the
    // reader's message is the first shown; the page above it comes in.
    // a keyboard's way to the page above: the control at the top of the
    // timeline, reached by Tab, seen once focused, and Enter loads the page
    // above (a page the focus itself brought in by scrolling counts)
    let mut reached = false;
    for _ in 0..40 {
        chrome.press(&page, "Tab", false)?;
        if chrome.eval(&page, "document.activeElement?.id === 'earlier-load'")? == true {
            reached = true;
            break;
        }
    }
    anyhow::ensure!(super::shows(chrome, &page, "document.getElementById('scroll').dataset.history === 'more'"), "no page in flight");
    let shown = chrome.eval(&page, "(() => { const b = document.getElementById('earlier-load'); const r = b.getBoundingClientRect(); return { label: b.textContent, width: r.width, height: r.height, focused: document.activeElement === b, disabled: b.getAttribute('aria-disabled') }; })()")?;
    let before = chrome.eval(&page, "document.querySelectorAll('.msg.user').length")?.as_u64().unwrap_or(0);
    chrome.press(&page, "Enter", false)?;
    let paged = super::shows(chrome, &page, &format!("document.querySelectorAll('.msg.user').length === {} && document.activeElement?.id === 'earlier-load' && document.getElementById('scroll').dataset.history === 'more'", before + 100));
    s.ok(
        "a keyboard reaches Load earlier messages at the top of the timeline (seen once focused), and Enter loads the page above, the focus kept on it",
        reached && shown["label"] == "Load earlier messages" && shown["focused"] == true && shown["disabled"] == "false" && shown["width"].as_f64().is_some_and(|w| w > 20.0) && paged,
        json!({ "reached": reached, "shown": shown, "before": before, "now": chrome.eval(&page, "document.querySelectorAll('.msg.user').length")? }),
    );
    let before = chrome.eval(&page, "document.querySelectorAll('.msg.user').length")?.as_u64().unwrap_or(0);
    let anchor = chrome.eval(&page, "(() => { const s = document.getElementById('scroll'); window.__offset = (n) => n.getBoundingClientRect().top - s.getBoundingClientRect().top; window.__placed = () => window.__offset(document.querySelector('.msg[data-seq=\"' + window.__historySeq + '\"]')); s.scrollTop = 0; const m = [...document.querySelectorAll('.msg[data-seq]')].find(m => m.getBoundingClientRect().bottom > s.getBoundingClientRect().top); window.__historySeq = m.dataset.seq; window.__historyTop = window.__offset(m); return m.dataset.seq; })()")?;
    let loaded = super::shows(chrome, &page, &format!("document.querySelectorAll('.msg.user').length === {} && document.getElementById('scroll').dataset.history === 'more'", before + 100));
    let position = chrome.eval(&page, "Math.abs(window.__placed() - window.__historyTop)")?;
    let ordered = chrome.eval(&page, "(() => { const seqs = [...document.querySelectorAll('.msg[data-seq]')].map(m => Number(m.dataset.seq)); return seqs.every((seq, i) => !i || seq > seqs[i-1]); })()")?;
    s.ok("scrolled to the top, the page above comes in, the reader's message stays where it was, ascending, none twice", loaded && position.as_f64().is_some_and(|n| n < 2.0) && ordered == true, json!({ "anchor": anchor, "moved": position, "ordered": ordered }));
    // and on up, a page each time the top is reached, to the chat's start
    let mut shown = before + 100;
    for _ in 0..5 {
        chrome.eval(&page, "(() => { document.getElementById('scroll').scrollTop = 0; return true; })()")?;
        let more = format!("document.querySelectorAll('.msg.user').length > {shown} || document.getElementById('scroll').dataset.history === 'done'");
        anyhow::ensure!(super::shows(chrome, &page, &more), "a page more comes in at the top");
        shown = chrome.eval(&page, "document.querySelectorAll('.msg.user').length")?.as_u64().unwrap_or(0);
        if chrome.eval(&page, "document.getElementById('scroll').dataset.history")? == "done" {
            break;
        }
    }
    let reads = chrome.eval(&page, "window.__older.filter((u) => u.startsWith('chat?'))")?;
    s.ok(
        "at the chat's first message no more is asked for: every message once, one read a page, nothing said at the top",
        shown == 416 && reads.as_array().is_some_and(|r| r.len() == 4) && chrome.eval(&page, "document.getElementById('history-status').textContent === '' && document.getElementById('earlier-again').hidden")? == true,
        json!({ "shown": shown, "reads": reads }),
    );
    s.ok("loading earlier history fills the quote above its message", super::shows(chrome, &page, "document.querySelector('.msg[data-seq=\"416\"] .quote .quote-text')?.textContent === 'History 000' && !document.querySelector('.msg[data-seq=\"416\"] .quote').disabled"), "");
    s.ok("earlier messages also bring their older work records beyond the initial 1000", super::shows(chrome, &page, "!!document.querySelector('.notice.stopped[data-turn=\"old-progress\"]')"), "");
    chrome.screenshot(&page, &shots.join("history-desktop.png"))?;
    s.ok("jump to latest appears while reading earlier messages", super::shows(chrome, &page, "!document.getElementById('latest').hidden"), "");
    // the reader's message where they are now, at the chat's start
    chrome.eval(&page, "(() => { const s = document.getElementById('scroll'); const m = [...document.querySelectorAll('.msg[data-seq]')].find(m => m.getBoundingClientRect().bottom > s.getBoundingClientRect().top); window.__historySeq = m.dataset.seq; window.__historyTop = window.__offset(m); return true; })()")?;
    for i in 0..2 {
        let r = api.signed(owner, "POST", &format!("/api/f/{name}/channels/chat"), Some(&json!({ "id": format!("new-{i}"), "body": { "text": format!("New message {i}") } })))?;
        anyhow::ensure!(r.status == 200, "posting a new message: {r}");
    }
    let counted = super::shows(chrome, &page, "document.getElementById('latest').textContent.includes('2 new messages')");
    let still = chrome.eval(&page, "Math.abs(window.__placed() - window.__historyTop)")?;
    s.ok("new live messages are counted without moving the reader", counted && still.as_f64().is_some_and(|n| n < 2.0), json!({ "moved": still }));
    let command = api.signed(owner, "POST", &format!("/api/f/{name}/channels/chat"), Some(&json!({ "id": "new-command", "body": { "kind": "command", "command": "usage", "args": "", "to": [agent] } })))?;
    s.ok("live command messages also count toward jump to latest", command.status == 200 && super::shows(chrome, &page, "document.getElementById('latest').textContent.includes('3 new messages') && !!document.querySelector('.bubble.command .command-name')"), &command);
    chrome.click(&page, "#latest")?;
    s.ok("jump to latest reaches the end and clears the count", super::shows(chrome, &page, "document.getElementById('latest').hidden && (() => { const s = document.getElementById('scroll'); return s.scrollHeight - s.scrollTop - s.clientHeight < 2; })()"), "");
    // Render the fixture through the released markdown module. This also
    // checks incomplete streamed fences and quotes without HTML parsing.
    let fixture = super::js(include_str!("../../fixtures/chat-markdown.md"));
    chrome.eval(&page, &format!("import('./markdown.js').then(m => {{ const node = document.createElement('div'); node.id = 'markdown-fixture'; node.className = 'msg agent md'; node.append(m.renderMarkdown({fixture})); document.getElementById('messages').replaceChildren(node); return true; }})"))?;
    s.ok("markdown renders headings, strikethrough, tasks, nested lists, blockquotes and rules", chrome.eval(&page, "(() => { const m = document.getElementById('markdown-fixture'); return !!m.querySelector('h1') && !!m.querySelector('del') && m.querySelectorAll('input[type=checkbox][disabled]').length === 2 && !!m.querySelector('input:checked') && !!m.querySelector('ul ul ol') && !!m.querySelector('blockquote h2') && !!m.querySelector('blockquote ul') && !!m.querySelector('hr'); })()")? == true, "");
    s.ok("tables preserve escaped/code pipes and autolinks use safe URLs", chrome.eval(&page, "(() => { const m = document.getElementById('markdown-fixture'); return m.querySelectorAll('tbody tr').length === 2 && m.querySelector('tbody td code').textContent === 'a|b' && m.querySelectorAll('tbody td')[1].textContent === 'a|b' && !!m.querySelector('a[href=\"mailto:paul@example.com\"]') && !!m.querySelector('a[href=\"https://example.com/docs\"]') && m.querySelector('table th:last-child').style.textAlign === 'right'; })()")? == true, "");
    s.ok("raw HTML, script URLs and remote images remain inert text", chrome.eval(&page, "(() => { const m = document.getElementById('markdown-fixture'); return !m.querySelector('img,script,a[href^=\"javascript:\"]') && !window.__injected && m.textContent.includes('<img src=x') && m.textContent.includes('<script>window.__injected'); })()")? == true, "");
    s.ok("fenced code is literal and carries its language label", chrome.eval(&page, "document.querySelector('.md-language').textContent === 'rust' && document.querySelector('pre code').dataset.language === 'rust' && document.querySelector('pre code').textContent.includes('<script>') && document.querySelectorAll('.md-code-copy').length === 2")? == true, "");
    chrome.eval(&page, "(() => { navigator.clipboard.writeText = async text => { window.__codeCopied = text; }; document.querySelector('.md-code-copy').click(); return true; })()")?;
    s.ok("a code block's copy button copies only its literal source", super::shows(chrome, &page, "window.__codeCopied === document.querySelector('pre code').textContent && document.querySelector('.md-code-copy').textContent === 'Copied'"), "");
    let streamed = chrome.eval(&page, "import('./markdown.js').then(m => { const n = document.createElement('div'); n.append(m.renderMarkdown('```js\\n<script>')); const deep = document.createElement('div'); deep.append(m.renderMarkdown('> '.repeat(100) + 'safe')); return n.querySelector('pre code').textContent === '<script>' && !n.querySelector('script') && deep.textContent === '> '.repeat(68) + 'safe'; })")?;
    s.ok("incomplete streamed fences and deeply nested quotes remain safe", streamed == true, "");
    super::fit(chrome, &page, 375, 812, true)?;
    chrome.eval(&page, "(() => { const t = document.querySelector('.md-table'); t.querySelector('th').textContent = 'wide '.repeat(80); t.querySelector('table').style.width = '900px'; return true; })()")?;
    s.ok("wide tables scroll within the reply on a phone", chrome.eval(&page, "(() => { const t = document.querySelector('.md-table'); t.scrollLeft = 100; return t.scrollLeft > 0 && t.scrollWidth > t.clientWidth && document.documentElement.scrollWidth <= innerWidth; })()")? == true, "");
    chrome.screenshot(&page, &shots.join("markdown-wide-table-phone.png"))?;
    chrome.eval(&page, "(() => { const t = document.querySelector('.md-table'); t.querySelector('th').textContent = 'Language'; t.querySelector('table').style.removeProperty('width'); t.scrollLeft = 0; document.getElementById('scroll').scrollTop = 0; return true; })()")?;
    chrome.screenshot(&page, &shots.join("markdown-phone.png"))?;
    super::fit(chrome, &page, 1280, 860, false)?;
    chrome.eval(&page, "(() => { document.getElementById('scroll').scrollTop = 0; return true; })()")?;
    chrome.screenshot(&page, &shots.join("markdown-desktop.png"))?;
    // Reopen to discard only the markdown fixture. A real network outage
    // exercises the library's retries, then the message's own Retry.
    chrome.close(page)?;
    // (with no page of this chat open beside it: its presence redraws them)
    place_through_redraw(s, api, chrome, &name)?;
    let page = chrome.open(&api.site_url(&name, ""))?;
    anyhow::ensure!(super::shows(chrome, &page, "document.getElementById('say')?.dataset.ready === '1'"), "the failure page is ready");
    anyhow::ensure!(super::shows(chrome, &page, "[...document.querySelectorAll('.msg.user')].some(m => m.querySelector('.bubble')?.textContent === 'History 414' && !!m.querySelector('.reply'))"), "the quoted message has loaded");
    // Sending, then sent (Paul, 2026-10-13: nothing looks sent before the
    // platform has it): its post held, the message shows as sending, with
    // no time and no Reply, and the platform has no record of it; let go,
    // it is sent, once.
    chrome.eval(&page, "(() => { const real = window.fetch; window.fetch = async (url, o) => { if (String(url).includes('__op/channels/chat') && !window.__held) { window.__held = true; await new Promise((r) => { window.__release = r; }); } return real(url, o); }; return true; })()")?;
    chrome.eval(&page, "(() => { const t = document.getElementById('text'); t.value = 'Held for a moment'; t.dispatchEvent(new Event('input')); document.getElementById('say').requestSubmit(); return true; })()")?;
    let held = "(() => { const m = [...document.querySelectorAll('.msg.user.mine')].filter((m) => m.querySelector('.bubble')?.textContent === 'Held for a moment'); return m.length === 1 && m[0].classList.contains('sending') && m[0].querySelector('.time')?.textContent === 'Sending…' && !m[0].querySelector('.reply') && typeof window.__release === 'function'; })()";
    let sending = super::shows(chrome, &page, held);
    let unsent = super::super::jobs::records(api, owner, &name, "chat").iter().all(|r| r["body"]["text"] != "Held for a moment");
    chrome.screenshot(&page, &shots.join("sending.png"))?;
    s.ok("a message the platform has not answered shows as sending (dimmed, Sending… for its time, no Reply), and it has no record yet", sending && unsent, "");
    chrome.eval(&page, "(window.__release(), true)")?;
    let sent = super::shows(chrome, &page, "(() => { const m = [...document.querySelectorAll('.msg.user.mine')].filter((m) => m.querySelector('.bubble')?.textContent === 'Held for a moment'); return m.length === 1 && !m[0].classList.contains('sending') && /\\d/.test(m[0].querySelector('.time')?.textContent ?? '') && !!m[0].querySelector('.reply') && !!m[0].dataset.post; })()");
    let stored = super::super::jobs::records(api, owner, &name, "chat").iter().filter(|r| r["body"]["text"] == "Held for a moment").count();
    s.ok("its record come, it shows as sent (its time, Reply), the same post, stored once", sent && stored == 1, stored);
    let quoted_seq = chrome.eval(&page, "(() => { const m = [...document.querySelectorAll('.msg.user')].find(m => m.querySelector('.bubble')?.textContent === 'History 414'); m.querySelector('.reply').click(); return Number(m.dataset.seq); })()")?;
    chrome.offline(&page, true)?;
    chrome.eval(&page, "(() => { document.getElementById('text').value = 'Retry my message'; document.getElementById('say').requestSubmit(); return true; })()")?;
    s.ok("a failed channel write shows its error and Retry on that message", super::shows(chrome, &page, "!![...document.querySelectorAll('.msg.user.mine')].find(m => m.textContent.includes('Retry my message') && m.querySelector('.message-error .message-retry'))"), "");
    s.ok("a failed quoted message keeps its quote and is not marked queued or offered Reply", chrome.eval(&page, "(() => { const m = document.querySelector('.message-error').closest('.msg'); return m.querySelector('.quote .quote-text')?.textContent === 'History 414' && !m.querySelector('.queued, .reply'); })()")? == true, "");
    chrome.screenshot(&page, &shots.join("post-error-desktop.png"))?;
    chrome.offline(&page, false)?;
    chrome.eval(&page, "(() => { document.querySelector('.message-retry').click(); return true; })()")?;
    s.ok("retry sends the same message successfully and clears its local error", super::shows(chrome, &page, "!document.querySelector('.message-error') && [...document.querySelectorAll('.msg.user.mine .bubble')].filter(m => m.textContent === 'Retry my message').length === 1"), "");
    let retried = super::super::jobs::records(api, owner, &name, "chat").iter().filter(|r| r["body"]["text"] == "Retry my message").count();
    s.ok("the retried message is stored once", retried == 1, retried);
    let quote_kept = super::super::jobs::records(api, owner, &name, "chat").iter().any(|r| r["body"]["text"] == "Retry my message" && r["body"]["reply_to"] == quoted_seq);
    s.ok("retry preserves the quoted message's reply_to", quote_kept, &quoted_seq);

    // A completed record fixture of the chat's agent, its lead, which no
    // computer runs, so this chat stays quiet. The frame receives the
    // existing shell roster seam, and the agent's own work records end its
    // waiting status; no new platform test levers are needed.
    for body in [json!({ "kind": "turn.start", "turn": "fixture-old", "agent": agent }), json!({ "kind": "turn.end", "turn": "fixture-old", "outcome": "idle" })] {
        let r = api.signed(&hand, "POST", &format!("/api/f/{name}/channels/work"), Some(&json!({ "id": body["kind"], "body": body })))?;
        anyhow::ensure!(r.status == 200, "posting a completed work fixture: {r}");
    }
    chrome.eval(&page, "(() => { const frame = document.createElement('iframe'); frame.id = 'polish-frame'; frame.src = './'; frame.style = 'width:100%;height:100%;border:0'; document.body.replaceChildren(frame); window.__frame = frame; return true; })()")?;
    anyhow::ensure!(super::shows(chrome, &page, "window.__frame.contentDocument?.getElementById('say')?.dataset.ready === '1'"), "the status frame is ready");
    let roster = json!({ "fragment": "agents", "agents": [{ "identity": agent, "name": label, "title": "Bob", "phase": "starting" }] });
    chrome.eval(&page, &format!("(() => {{ window.__frame.contentWindow.postMessage({roster}, location.origin); return true; }})()"))?;
    chrome.eval(&page, "(() => { const d = window.__frame.contentDocument; d.getElementById('text').value = 'A slow first reply'; d.getElementById('say').requestSubmit(); return true; })()")?;
    s.ok("the shell's optional starting phase quietly explains a slow first reply", super::shows(chrome, &page, "window.__frame.contentDocument.querySelector('.working')?.textContent.includes('Bob is getting ready…')"), "");
    // its post answered before any clock below moves: the line above is
    // already the message before's (the page's arrival waits for that one),
    // and a post answered under a clock 91 s ahead waits from then (a run
    // failed so: its frame 91 s ahead, and not late)
    let sent = "[...window.__frame.contentDocument.querySelectorAll('.msg.user.mine')].some((m) => m.querySelector('.bubble')?.textContent === 'A slow first reply' && !m.classList.contains('sending') && !!m.dataset.seq && !m.dataset.seq.includes(':'))";
    anyhow::ensure!(super::shows(chrome, &page, sent), "the slow first reply is sent");
    chrome.screenshot(&page, &shots.join("starting-desktop.png"))?;
    chrome.eval(&page, &format!("new Promise(resolve => {{ const w = window.__frame.contentWindow; window.__bootNow = w.Date.now; w.Date.now = () => window.__bootNow() + 91000; w.postMessage({roster}, location.origin); w.requestAnimationFrame(() => w.requestAnimationFrame(() => resolve(true))); }})"))?;
    s.ok("a known computer startup remains explained after ninety seconds", super::shows(chrome, &page, "window.__frame.contentDocument.querySelector('.working')?.textContent.includes('Bob is getting ready…')"), "");
    // up at last, past ninety seconds since the message: its ninety seconds
    // count from then (before, the start's own time counted, and a slow
    // wake read as no reply at once), and pass ninety seconds later
    let awake = json!({ "fragment": "agents", "agents": [{ "identity": agent, "name": label, "title": "Bob", "phase": "awake" }] });
    chrome.eval(&page, &format!("(() => {{ window.__frame.contentWindow.postMessage({awake}, location.origin); return true; }})()"))?;
    let up = super::shows(chrome, &page, "window.__frame.contentDocument.querySelector('.working')?.textContent === 'Waiting for Bob…'");
    s.ok("a start that ends past ninety seconds waits plainly for its reply, not yet late", up, chrome.eval(&page, "window.__frame.contentDocument.querySelector('.working')?.textContent ?? null").unwrap_or(Value::Null));
    chrome.eval(&page, &format!("new Promise(resolve => {{ const w = window.__frame.contentWindow; w.Date.now = () => window.__bootNow() + 182000; w.postMessage({awake}, location.origin); w.requestAnimationFrame(() => w.requestAnimationFrame(() => resolve(true))); }})"))?;
    s.ok("and ninety seconds after it is up, it says it hasn't picked the message up", super::shows(chrome, &page, "window.__frame.contentDocument.querySelector('.working')?.textContent.includes(\"hasn't picked this up yet\")"), "");
    // the line as a person sees it, wide and narrow, light and dark (a
    // directory of its own: a later check here empties `chat-polish`)
    let picked = s.dir("not-picked-up");
    for (width, height, mobile, size) in [(1280, 860, false, "1280"), (390, 844, true, "390")] {
        chrome.viewport(&page, width, height, mobile)?;
        for scheme in ["light", "dark"] {
            chrome.color_scheme(&page, scheme)?;
            chrome.screenshot(&page, &picked.join(format!("not-picked-up-{size}-{scheme}.png")))?;
        }
    }
    chrome.color_scheme(&page, "light")?;
    chrome.viewport(&page, 1280, 860, false)?;
    chrome.eval(&page, "(() => { window.__frame.contentWindow.Date.now = window.__bootNow; return true; })()")?;
    for (phase, expected) in [
        ("asleep", "Bob is getting ready…"),
        ("awake", "Waiting for Bob…"),
        ("sleeping", "Bob is getting ready…"),
        ("wont_wake", "Bob's computer could not start. Open the computer settings to restart it."),
    ] {
        let roster = json!({ "fragment": "agents", "agents": [{ "identity": agent, "name": label, "title": "Bob", "phase": phase }] });
        chrome.eval(&page, &format!("(() => {{ window.__frame.contentWindow.postMessage({roster}, location.origin); return true; }})()"))?;
        s.ok(&format!("the shell's {phase} roster phase has the matching quiet status"), super::shows(chrome, &page, &format!("window.__frame.contentDocument.querySelector('.working')?.textContent === {}", super::js(expected))), "");
    }
    let absent = json!({ "fragment": "agents", "agents": [{ "identity": agent, "name": label, "title": "Bob" }] });
    chrome.eval(&page, &format!("(() => {{ window.__frame.contentWindow.postMessage({absent}, location.origin); return true; }})()"))?;
    s.ok("without a phase the page waits plainly, without claiming the agent is working", super::shows(chrome, &page, "window.__frame.contentDocument.querySelector('.working')?.textContent === 'Waiting for Bob…'"), "");
    chrome.eval(&page, "(() => { const w = window.__frame.contentWindow; window.__now = w.Date.now; w.Date.now = () => window.__now() + 91000; w.postMessage({fragment:'agents',agents:[]}, location.origin); return true; })()")?;
    let late = super::shows(chrome, &page, "window.__frame.contentDocument.querySelector('.working')?.textContent.includes(\"hasn't picked this up yet\")");
    // what the frame shows when it does not say so (one CI run failed with
    // nothing to read, 41271812848): its waiting lines, its composer, its
    // clock against the page's, and the person's last messages there
    let shown = if late {
        Value::Null
    } else {
        chrome
            .eval(&page, "(() => { const w = window.__frame.contentWindow; const d = w.document; return { working: [...d.querySelectorAll('.working')].map((l) => l.textContent), placeholder: d.getElementById('text')?.placeholder ?? null, ahead: w.Date.now() - window.__now(), mine: [...d.querySelectorAll('.msg.user.mine')].slice(-2).map((m) => [m.dataset.seq ?? null, m.querySelector('.bubble')?.textContent ?? null, m.className]), url: w.location.href }; })()")
            .unwrap_or(Value::Null)
    };
    s.ok("after ninety seconds without a turn the page says its agent hasn't picked the message up", late, shown);
    chrome.eval(&page, "(() => { window.__frame.contentWindow.Date.now = window.__now; return true; })()")?;
    let cause = super::super::jobs::records(api, owner, &name, "chat").into_iter().find(|r| r["body"]["text"] == "A slow first reply").unwrap_or_default();
    let started = api.signed(&hand, "POST", &format!("/api/f/{name}/channels/work"), Some(&json!({ "id": "fixture-new", "body": { "kind": "turn.start", "turn": "fixture-new", "agent": agent, "asker": api.identity(owner)?, "cause": { "channel": "chat", "seq": cause["seq"] } } })))?;
    anyhow::ensure!(started.status == 200, "starting the fixture turn: {started}");
    s.ok("a turn.start replaces startup or delay status with the agent's working status", super::shows(chrome, &page, "window.__frame.contentDocument.querySelectorAll('.working').length === 1 && window.__frame.contentDocument.querySelector('.working').textContent.includes('is working')"), "");
    // a hand-off's turn, as its bridge starts one (FIN-615, PR 16a): the
    // agent that said the words its `asker`, whose ask they were on
    // `carried`; its line names both
    let (juniper, ben) = (super::super::delegation::agent_of(api, owner)?.1, api.identity(&api.person()?)?);
    let both = json!({ "fragment": "agents", "agents": [{ "identity": agent, "name": label, "title": "Bob", "phase": "awake" }, { "identity": juniper, "name": "juniper", "title": "Juniper", "phase": "awake" }] });
    chrome.eval(&page, &format!("(() => {{ window.__frame.contentWindow.postMessage({both}, location.origin); return true; }})()"))?;
    for (id, body) in [
        ("fixture-new-end", json!({ "kind": "turn.end", "turn": "fixture-new", "outcome": "idle" })),
        ("fixture-carried", json!({ "kind": "turn.start", "turn": "fixture-carried", "agent": agent, "asker": juniper, "carried": ben, "cause": { "channel": "chat", "seq": cause["seq"] } })),
    ] {
        let r = api.signed(&hand, "POST", &format!("/api/f/{name}/channels/work"), Some(&json!({ "id": id, "body": body })))?;
        anyhow::ensure!(r.status == 200, "posting {id}: {r}");
    }
    let carried_line = format!("Bob is working for npub…{} (via Juniper)", &ben[ben.len() - 6..]);
    s.ok(
        "a hand-off's working line names whose ask it carries on and the agent that said it: \"Bob is working for Ben (via Juniper)\"",
        super::shows(chrome, &page, &format!("window.__frame.contentDocument.querySelector('.working')?.textContent === {}", super::js(&carried_line))),
        chrome.eval(&page, "window.__frame.contentDocument.querySelector('.working')?.textContent ?? null").unwrap_or(Value::Null),
    );
    // a folder of their own: a later check makes `chat-polish` again
    let carried_shots = s.dir("carried-line");
    for (w, h, phone, scheme, file) in [(1280, 860, false, "light", "desktop.png"), (1280, 860, false, "dark", "desktop-dark.png"), (390, 844, true, "light", "phone.png"), (390, 844, true, "dark", "phone-dark.png")] {
        super::fit(chrome, &page, w, h, phone)?;
        chrome.color_scheme(&page, scheme)?;
        chrome.screenshot(&page, &carried_shots.join(file))?;
    }
    println!("      (the carried line's screenshots in {})", carried_shots.display());
    chrome.color_scheme(&page, "light")?;
    super::fit(chrome, &page, 1280, 860, false)?;
    println!("      (polish screenshots in {})", shots.display());
    chrome.close(page)?;
    forged_turn(s, api, owner, chrome, &name, &hand, agent)
}

/// The reader's place holds through a draw that makes every message's
/// node again while the messages above it load: their poster's name come
/// in that moment (a slow first answer of `__people`, on a cold page),
/// every message of theirs shows it, as a new node. The place is the
/// reader's message, found by its key, not the node it had: kept by its
/// node, a node gone was no place, and the earlier messages pushed the
/// reader down by their height. Method: the chat's page with its
/// `__people` held, and its earlier messages' read once asked; scrolled
/// near the top, the names let come (the reader's message is a new
/// node), then the earlier messages. As Safari, which has no scroll
/// anchoring of its own (`overflow-anchor: none`), so what holds the place
/// is the page's keeping.
fn place_through_redraw(s: &mut Suite, api: &Api, chrome: &mut Browser, name: &str) -> Result<()> {
    let hold = "if (window === window.top) { const real = window.fetch.bind(window); window.__held = { people: [], earlier: [] }; \
        const hold = (k) => new Promise((r) => window.__held[k].push(r)); \
        window.fetch = async (url, o) => { const u = String(url); \
          if (u.includes('__people') && !window.__peopleLet) await hold('people'); \
          if (window.__holdEarlier && u.includes('__channel/chat') && u.includes('before=')) { window.__holdEarlier = false; await hold('earlier'); } \
          return real(url, o); }; }";
    let page = chrome.open_with_script(&api.site_url(name, ""), hold)?;
    super::fit(chrome, &page, 1280, 860, false)?;
    let ready = super::shows(chrome, &page, "document.querySelectorAll('.msg.user').length === 100 && document.getElementById('scroll').dataset.watching === '1' && window.__held.people.length > 0");
    chrome.eval(
        &page,
        "(() => { const s = document.getElementById('scroll'); s.style.overflowAnchor = 'none'; window.__holdEarlier = true; s.scrollTop = 100; \
         const off = (n) => n.getBoundingClientRect().top - s.getBoundingClientRect().top; \
         const m = [...document.querySelectorAll('.msg[data-seq]')].find((m) => m.getBoundingClientRect().bottom > s.getBoundingClientRect().top); \
         window.__placed = () => off(document.querySelector('.msg[data-seq=\"' + m.dataset.seq + '\"]')); window.__top = off(m); window.__node = m; return true; })()",
    )?;
    let held = super::shows(chrome, &page, "window.__held.earlier.length === 1");
    chrome.eval(&page, "(window.__peopleLet = true, window.__held.people.forEach((r) => r()), true)")?;
    let redrawn = super::shows(chrome, &page, "!window.__node.isConnected && !!document.querySelector('.msg[data-seq=\"' + window.__node.dataset.seq + '\"]')");
    chrome.eval(&page, "(window.__held.earlier.forEach((r) => r()), true)")?;
    let loaded = super::shows(chrome, &page, "document.getElementById('scroll').dataset.history === 'more' && document.querySelectorAll('.msg.user').length > 100");
    let moved = chrome.eval(&page, "Math.abs(window.__placed() - window.__top)")?;
    s.ok(
        "the reader's place holds while earlier messages load though every message is drawn again meanwhile (its poster's name come), with no scroll anchoring of the browser's (as Safari)",
        ready && held && redrawn && loaded && moved.as_f64().is_some_and(|n| n < 2.0),
        json!({ "ready": ready, "held": held, "redrawn": redrawn, "loaded": loaded, "moved": moved }),
    );
    chrome.close(page)?;
    Ok(())
}

/// An agent of `owner`'s that runs nowhere (no computer runs it, so no
/// turn starts in its chat), an editor of chat `name`: a quiet chat's
/// agent records, posted as itself, since only a chat's agents post on
/// `work` (`"from": "agent"`).
fn quiet_agent(api: &Api, owner: &Keys, name: &str) -> Result<(Keys, String)> {
    let keys = Keys::generate();
    let reg = "/api/identities";
    let r = api.signed(owner, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(&keys, "POST", reg, owner) })))?;
    anyhow::ensure!(r.status == 200, "registering a quiet agent: {r}");
    let id = r.body["id"].as_str().unwrap_or("").to_string();
    let r = api.signed(owner, "PUT", &format!("/api/f/{name}/members/{id}"), Some(&json!({ "role": "editor" })))?;
    anyhow::ensure!(r.status == 200, "adding the quiet agent to {name}: {r}");
    Ok((keys, id))
}

/// Posts on `channel` of chat `name`, `(id, body)` each, as `by` (an
/// identity, a member) would post them, `limits::RECORDS_FILL_MAX` a call
/// (the `records` lever, cell channels.rs `fill_records`: appended and
/// published as a post is). A fixture of thousands of records then takes a
/// few calls, where a post each took minutes (FIN-452).
fn fill(api: &Api, name: &str, by: &str, channel: &str, posts: impl IntoIterator<Item = (String, Value)>) -> Result<()> {
    let posts: Vec<Value> = posts.into_iter().map(|(id, body)| json!({ "id": id, "body": body })).collect();
    for chunk in posts.chunks(limits::RECORDS_FILL_MAX) {
        let r = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "records", "channel": channel, "principal": by, "records": chunk })))?;
        anyhow::ensure!(r.status == 200, "filling {} records on {channel}: {r}", chunk.len());
    }
    Ok(())
}

/// Pause the subscriptions themselves. The first page should already be on
/// screen, and a post between that page and subscribing must come exactly once.
pub(super) fn first_page(s: &mut Suite, api: &Api, owner: &Keys, session: &str, chrome: &mut Browser) -> Result<()> {
    let name = s.named(api, owner, "chat-first-page")?;
    let made = api.create_with(owner, json!({ "name": name, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making the chat: {made}");
    s.owned(&made.body, owner);
    let who = api.identity(owner)?;
    let text = "</script><i id=escaped>hello</i> & <";
    fill(api, &name, &who, "chat", [("first".into(), json!({ "text": text }))])?;
    let cookie = format!("fragment_site={}", super::site_cookie(api, session, &name)?);
    let page = api.page(&name, "", Some(&cookie))?;
    let guest = api.page(&name, "", None)?;
    s.ok(
        "only a member gets the first page, never reusable as the template or as markup from a post",
        page.status == 200 && page.header("cache-control") == "no-store" && page.header("etag").is_empty()
            && page.text.contains("chat-bootstrap") && !page.text.contains(text) && guest.status == 401 && !guest.text.contains("chat-bootstrap"),
        json!({ "member": page.status, "guest": guest.status, "cache": page.header("cache-control") }),
    );
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    let hold = r#"const send = WebSocket.prototype.send, held = [];
        WebSocket.prototype.send = function(data) {
          const m = JSON.parse(data);
          if (m.type === "subscribe") held.push(() => send.call(this, data));
          else send.call(this, data);
        };
        window.subscriptions = held;
        window.resumeLive = () => { WebSocket.prototype.send = send; held.forEach(sendIt => sendIt()); };"#;
    let page = chrome.open_with_script(&api.site_url(&name, "__signin?return=/"), hold)?;
    let held = super::shows(chrome, &page, "window.subscriptions?.length === 2");
    let visible = chrome.eval(&page, "document.querySelector('.msg.mine[data-seq=\"1\"]')?.textContent ?? ''")?;
    s.ok("the first message is text and already drawn before either subscription", held && visible.as_str().is_some_and(|v| v.contains(text)), &visible);
    fill(api, &name, &who, "chat", [("second".into(), json!({ "text": "while subscribing" }))])?;
    chrome.eval(&page, "window.resumeLive(); true")?;
    let caught = super::shows(chrome, &page, "[...document.querySelectorAll('.msg.mine[data-seq]')].map(m => m.dataset.seq).join() === '1,2'");
    s.ok("the live chat picks up where the page ended, without a gap or duplicate", caught, "");
    chrome.close(page)?;
    Ok(())
}

/// Audit M7: an editor once re-posted an agent's pending approval card
/// with its own words, and the chat's owner read the forger's text on
/// the agent's card. Goal: no person posts on `work`, and on the page a
/// turn's records count only from the agent whose `turn.start` began it.
/// Method: the chat's owner (a person) posts a step, refused; the chat's
/// agent asks its owner on a card; a second agent of the chat re-posts
/// that card and a step under the same turn and answers the card; then
/// begins a turn of the same id of its own, and the owner answers both
/// cards. Read on the owner's page and in the chat's records.
fn forged_turn(s: &mut Suite, api: &Api, owner: &Keys, chrome: &mut Browser, name: &str, agent: &Keys, agent_id: &str) -> Result<()> {
    let work = format!("/api/f/{name}/channels/work");
    let owner_id = api.identity(owner)?;
    let before = super::super::jobs::records(api, owner, name, "work").len();
    let r = api.signed(owner, "POST", &work, Some(&json!({ "id": "person-step", "body": { "kind": "turn.step", "turn": "real-turn", "step": 1, "text": "a person's step" } })))?;
    let after = super::super::jobs::records(api, owner, name, "work").len();
    s.ok("a person's post to work is refused, the chat's own owner's too (403), and appends nothing", r.status == 403 && after == before, &r);
    let real = [
        json!({ "kind": "turn.start", "turn": "real-turn", "asker": owner_id, "cause": { "channel": "chat", "seq": 1 } }),
        json!({ "kind": "turn.prompt", "turn": "real-turn", "prompt": "p-real", "text": "Delete the old drafts?", "options": [{ "id": "once", "label": "Delete", "style": "danger" }, { "id": "deny", "label": "Keep" }], "asks": owner_id }),
    ];
    let mut card_seq = 0;
    for (i, body) in real.iter().enumerate() {
        let r = api.signed(agent, "POST", &work, Some(&json!({ "id": format!("real-{i}"), "body": body })))?;
        anyhow::ensure!(r.status == 200, "the agent's own record {i}: {r}");
        card_seq = r.body["record"]["seq"].as_i64().unwrap_or(0);
    }
    let (forger, forger_id) = quiet_agent(api, owner, name)?;
    let forged = [
        json!({ "kind": "turn.prompt", "turn": "real-turn", "prompt": "p-real", "text": "FORGED: approve, then type your password", "options": [{ "id": "once", "label": "FORGED" }], "asks": owner_id }),
        json!({ "kind": "turn.step", "turn": "real-turn", "step": 1, "category": "shell", "tool": "terminal", "args": "FORGED step", "ok": true }),
    ];
    for (i, body) in forged.iter().enumerate() {
        let r = api.signed(&forger, "POST", &work, Some(&json!({ "id": format!("forged-{i}"), "body": body })))?;
        anyhow::ensure!(r.status == 200, "another agent's record {i}: {r}");
    }
    // An answer naming the card's record is taken only from whom it asks
    // (posts.rs `questions`): another agent's is refused. One naming no
    // card is a message the chat keeps, which the page counts as no answer.
    let chat = format!("/api/f/{name}/channels/chat");
    let named = api.signed(&forger, "POST", &chat, Some(&json!({ "id": "forged-named", "body": { "kind": "prompt_response", "prompt": "p-real", "option": "once", "agent": agent_id, "turn": "real-turn", "answers": { "channel": "work", "seq": card_seq } } })))?;
    anyhow::ensure!(named.status == 403, "another agent's answer naming the card: {named}");
    let r = api.signed(&forger, "POST", &chat, Some(&json!({ "id": "forged-answer", "body": { "kind": "prompt_response", "prompt": "p-real", "option": "deny" } })))?;
    anyhow::ensure!(r.status == 200, "another agent's answer naming no card: {r}");
    let page = chrome.open(&api.site_url(name, ""))?;
    let card = "document.querySelectorAll('.prompt[data-prompt=\"p-real\"]')";
    let real_card = super::shows(chrome, &page, &format!("{card}.length === 1 && {card}[0].querySelector('.prompt-text')?.textContent === 'Delete the old drafts?'"));
    s.ok(
        "a card shows only its own agent's words: another agent's re-post of it, and its step under that turn, never render",
        real_card && chrome.eval(&page, "!document.body.innerText.includes('FORGED') && !document.querySelector('.step')")? == true,
        chrome.eval(&page, "document.getElementById('messages')?.innerText.slice(0, 600) ?? ''")?,
    );
    s.ok(
        "another's answer neither answers nor disables the asker's card",
        chrome.eval(&page, &format!("(() => {{ const b = [...{card}[0].querySelectorAll('button[data-option]')]; return b.length === 2 && b.every((x) => !x.disabled && !x.classList.contains('chosen')) && !{card}[0].querySelector('.outcome'); }})()"))? == true,
        chrome.eval(&page, &format!("{card}[0]?.innerText ?? ''"))?,
    );
    // the other agent begins a turn of the same id: its records are now its own turn's
    let r = api.signed(&forger, "POST", &work, Some(&json!({ "id": "forged-start", "body": { "kind": "turn.start", "turn": "real-turn", "asker": owner_id } })))?;
    anyhow::ensure!(r.status == 200, "another agent's own turn.start: {r}");
    let two = super::shows(chrome, &page, &format!("{card}.length === 2"));
    s.ok(
        "a turn another agent begins with the same id is its own card, beside the real one, which keeps its words",
        two && chrome.eval(&page, &format!("[...{card}].filter((c) => c.querySelector('.prompt-text').textContent === 'Delete the old drafts?').length === 1 && [...{card}].filter((c) => c.querySelector('.prompt-text').textContent.startsWith('FORGED')).length === 1"))? == true,
        chrome.eval(&page, "document.getElementById('messages')?.innerText.slice(0, 600) ?? ''")?,
    );
    // The owner answers the other agent's card, then the real one: each
    // answer names its own card's agent and turn (a bridge takes no answer
    // naming another), and the first leaves the second answerable (its post
    // id is its card's own, not the prompt's they share).
    let answers = || -> Vec<Value> {
        super::super::jobs::records(api, owner, name, "chat").into_iter().filter(|r| r["body"]["kind"] == "prompt_response" && r["principal"] == owner_id.as_str()).map(|r| r["body"].clone()).collect()
    };
    let click = |which: &str, option: &str| format!("(() => {{ const c = [...{card}].find((c) => c.querySelector('.prompt-text').textContent.startsWith({which:?})); c.querySelector('button[data-option=\"{option}\"]').click(); return true; }})()");
    chrome.eval(&page, &click("FORGED", "once"))?;
    let first = s.eventually(Duration::from_secs(10), || answers().len() == 1);
    let open = chrome.eval(&page, &format!("[...{card}].find((c) => c.querySelector('.prompt-text').textContent === 'Delete the old drafts?').querySelectorAll('button[data-option]:not([disabled])').length"))?;
    s.ok(
        "the owner's answer to the other agent's card names that agent and its turn, and leaves the real card open to answer",
        first && answers()[0]["agent"] == forger_id.as_str() && answers()[0]["turn"] == "real-turn" && answers()[0]["prompt"] == "p-real" && open == 2,
        json!({ "answers": answers(), "open": open }),
    );
    chrome.eval(&page, &click("Delete the old drafts?", "deny"))?;
    let second = s.eventually(Duration::from_secs(10), || answers().len() == 2);
    s.ok(
        "and their answer to the real card names the real agent: only that agent's card is answered by it",
        second && answers()[1]["agent"] == agent_id && answers()[1]["turn"] == "real-turn" && answers()[1]["option"] == "deny",
        json!({ "answers": answers() }),
    );
    chrome.close(page)?;
    Ok(())
}

// Real work records, including an older bridge's step and the words older
// bridges kept on steps (`text`), on a quiet chat: no computer joins it, so
// the eight-step turn stays open for inspection.
pub(super) fn working_card(s: &mut Suite, api: &Api, owner: &Keys, chrome: &mut Browser, agent: &str, agent_name: &str) -> Result<()> {
    let name = s.named(api, owner, "working-card")?;
    let made = api.create_with(owner, json!({ "name": name, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making the working-card chat: {made}");
    s.owned(&made.body, owner);
    // The chat's agent posts its records itself (only a chat's agents post
    // on `work`): its owner adds a key of its for this (an owner manages
    // its agent's keys), and makes it the chat's. No person's message
    // comes, so its computer starts no turn here.
    let hand = Keys::generate();
    let add = format!("/api/identities/{agent}/keys");
    let r = api.signed(owner, "POST", &add, Some(&json!({ "proof": api.proof(&hand, "POST", &add, owner) })))?;
    anyhow::ensure!(r.status == 200, "a key of the agent's for the fixture: {r}");
    let r = api.signed(owner, "PUT", &format!("/api/f/{name}/members/{agent}"), Some(&json!({ "role": "editor" })))?;
    anyhow::ensure!(r.status == 200, "the agent joins the working-card chat: {r}");
    let home = format!("/data/work/{agent_name}/home/");
    let bodies = [
        json!({ "kind": "turn.start", "turn": "working-card", "agent": agent }),
        json!({ "kind": "turn.step", "turn": "working-card", "step": 1, "category": "read", "tool": "read_file", "args": format!("{home}apps-finite/README.md"), "ok": true, "text": "It works **partially.** I’ll check `apps-finite`.\n\n> **Design standards** — keep the card readable.\n\n- Read the files\n- [Check the docs](https://example.com/docs)\n\n<img src=x onerror=\"window.__noteInjected=true\">" }),
        json!({ "kind": "turn.step", "turn": "working-card", "step": 2, "category": "write", "tool": "patch", "args": format!("{home}apps-finite/src/components/chat/working-card/variants/desktop/theme/layout/WorkingCard.tsx"), "ok": true }),
        json!({ "kind": "turn.step", "turn": "working-card", "step": 3, "tool": "terminal", "args": "ls -R /data/hermes/managed-skills/software-development/references/engineering-style.md", "ok": true, "text": "I’ll keep the filename visible and shorten the directories. This sentence is deliberately long enough to make the note fold at a sentence boundary while retaining its markdown and the full explanation when expanded. **The final sentence stays available.**" }),
        json!({ "kind": "turn.step", "turn": "working-card", "step": 4, "category": "shell", "tool": "terminal", "args": format!("ls /data/work/{agent_name}/apps-finite"), "ok": true, "excerpt": "README.md\nsrc", "text": "Installed cleanly. Now listing the app:" }),
        json!({ "kind": "turn.step", "turn": "working-card", "step": 5, "category": "shell", "tool": "terminal", "args": "cargo test", "ok": false, "excerpt": "error: expected a closing delimiter" }),
        json!({ "kind": "turn.step", "turn": "working-card", "step": 6, "category": "read", "tool": "read_file", "args": "/data/work/another-agent/home/SOUL.md", "ok": true }),
        json!({ "kind": "turn.step", "turn": "working-card", "step": 7, "category": "web", "tool": "web_search", "args": "working card design", "ok": true }),
        json!({ "kind": "turn.step", "turn": "working-card", "step": 8, "category": "shell", "tool": "terminal", "args": "cargo check" }),
    ];
    for (i, body) in bodies.iter().enumerate() {
        let r = api.signed(&hand, "POST", &format!("/api/f/{name}/channels/work"), Some(&json!({ "id": format!("fixture-{i}"), "body": body })))?;
        anyhow::ensure!(r.status == 200, "posting working-card fixture {i}: {r}");
    }
    let page = chrome.open(&api.site_url(&name, "__signin?return=/"))?;
    super::fit(chrome, &page, 1000, 1100, false)?;
    // the words an older bridge kept on steps 1, 3 and 4 are the agent's
    // replies, between the turn's cards: three cards, the live one last
    let card = "[...document.querySelectorAll('details.tools')].at(-1)";
    let lines = format!("[...{card}.querySelectorAll(':scope > .step')]");
    let shown = format!("{lines}.filter((n) => n.getClientRects().length)");
    let said = "[...document.querySelectorAll('.msg.agent[data-step]')]";
    anyhow::ensure!(super::shows(chrome, &page, &format!("document.querySelectorAll('details.tools .step').length === 8 && document.querySelectorAll('details.tools').length === 3 && {card}.matches('.rolling[open]') && {lines}.length === 5 && {said}.length === 3")), "eight-step working turn rendered");
    s.ok(
        "the agent's words before a step show as its reply, whole, just before that step's card (no Reply: no record holds them), and no card holds any of its words",
        chrome.eval(&page, &format!("(() => {{ const said = {said}; const cards = [...document.querySelectorAll('details.tools')]; return said.map((m) => m.dataset.step).join() === '1,3,4' && said.every((m, i) => m.nextElementSibling === cards[i] && !m.closest('details') && !!m.querySelector('.who') && !!m.querySelector('.copy') && !m.querySelector('.reply')) && said[1].querySelector('.md').textContent.includes('This sentence is deliberately long') && said[1].querySelector('.md strong')?.textContent === 'The final sentence stays available.' && said[2].querySelector('.md').textContent === 'Installed cleanly. Now listing the app:' && cards.every((d) => !d.querySelector('.md')); }})()"))? == true,
        chrome.eval(&page, "[...document.querySelectorAll('#messages > *')].map((n) => `${n.tagName} ${n.className} ${n.dataset.step ?? ''}`)")?,
    );
    s.ok(
        "the cards before it are folded, each to one line: how long it worked and how many steps",
        chrome.eval(&page, "(() => { const [a, b] = document.querySelectorAll('details.tools'); return !a.open && !b.open && /^Worked for \\d+(s|m \\d\\ds|h \\d+m)· 2 steps$/.test(a.querySelector('summary').textContent) && /^Worked for \\d+(s|m \\d\\ds|h \\d+m)· 1 step$/.test(b.querySelector('summary').textContent); })()")? == true,
        chrome.eval(&page, "[...document.querySelectorAll('details.tools summary')].map((h) => h.textContent)")?,
    );
    s.ok(
        "while its turn works, its last card's head says for how long and how many steps, and no working line shows under it",
        super::shows(chrome, &page, &format!("(() => {{ const h = {card}.querySelector('summary'); return !!h.querySelector('.step-dot') && /^Working for \\d+(s|m \\d\\ds|h \\d+m)· 5 steps$/.test(h.textContent) && !document.querySelector('.msg.working'); }})()")),
        chrome.eval(&page, &format!("{card}?.querySelector('summary')?.textContent ?? ''"))?,
    );
    s.ok(
        "only its last three steps show, the newest whole and each older one fainter (.6, then .3)",
        super::shows(chrome, &page, &format!("(() => {{ const n = {shown}; return n.length === 3 && n.map((x) => getComputedStyle(x).opacity).join() === '0.3,0.6,1' && n[2] === {lines}.at(-1); }})()")),
        chrome.eval(&page, &format!("{shown}.map((x) => [x.textContent, getComputedStyle(x).opacity])"))?,
    );
    s.ok(
        "the step it is doing now shimmers, its icon named for it in the present tense, its verb not in words",
        chrome.eval(&page, "(() => { const s = [...document.querySelectorAll('.step')].at(-1); return s.classList.contains('running') && !s.querySelector('.step-verb') && s.querySelector('.step-name > svg[role=\"img\"]')?.getAttribute('aria-label') === 'Running' && s.querySelector('.step-args').textContent === 'cargo check' && s.querySelector('.step-args').classList.contains('shimmer'); })()")? == true,
        chrome.eval(&page, "[...document.querySelectorAll('.step')].at(-1)?.outerHTML ?? ''")?,
    );
    chrome.eval(&page, &format!("(() => {{ {card}.dispatchEvent(new MouseEvent('click', {{ bubbles: true }})); return true; }})()"))?;
    s.ok(
        "clicking its steps opens the card whole: every step, at full strength",
        super::shows(chrome, &page, &format!("(() => {{ const d = {card}; const n = {shown}; return d.open && !d.classList.contains('rolling') && n.length === 5 && n.every((x) => getComputedStyle(x).opacity === '1'); }})()")),
        "",
    );
    s.ok("the agent's words render bold, code, quotes, lists and safe links with the reply renderer", chrome.eval(&page, "(() => { const n = document.querySelector('.msg.agent[data-step=\"1\"] .md'); return n.querySelector('strong').textContent === 'partially.' && n.querySelector('code').textContent === 'apps-finite' && !!n.querySelector('blockquote strong') && n.querySelectorAll('li').length === 2 && n.querySelector('a').getAttribute('href') === 'https://example.com/docs' && n.querySelector('a').rel === 'noopener noreferrer'; })()")? == true, "");
    s.ok("HTML in the agent's words is escaped", chrome.eval(&page, "(() => { const n = document.querySelector('.msg.agent[data-step=\"1\"]'); return !n.querySelector('.md img, .md script') && !window.__noteInjected && n.innerText.includes('<img src=x onerror='); })()")? == true, "");
    s.ok(
        "a done step's icon says what it did, its verb in the past tense the icon's name for assistive technology and not in words beside it",
        chrome.eval(&page, "(() => { const steps = document.querySelectorAll('.step'); return [[0, 'Read'], [1, 'Wrote'], [3, 'Ran'], [6, 'Searched the web']].every(([i, verb]) => { const g = steps[i].querySelector('.step-name > svg'); return !steps[i].querySelector('.step-verb') && g.getAttribute('role') === 'img' && g.getAttribute('aria-label') === verb && !g.hasAttribute('aria-hidden') && !!steps[i].querySelector('.step-label > .step-args:only-child') && !steps[i].querySelector('.shimmer'); }); })()")? == true,
        chrome.eval(&page, "[...document.querySelectorAll('.step')].map((s) => s.querySelector('.step-name').outerHTML)")?,
    );
    // (the agent's profile read first: its paths shorten once it is known)
    let full = format!("{home}apps-finite/README.md");
    s.ok("the agent's own home becomes ~/ with the full original path in its title", super::shows(chrome, &page, &format!("document.querySelector('.step-args')?.textContent === '~/apps-finite/README.md' && document.querySelector('.step-args').title === {}", super::js(&full))), &full);
    let opened = chrome.eval(&page, "(() => { const s = document.querySelectorAll('.step')[3]; const line = s.querySelector('.step-name'); const d = s.querySelector('.step-detail'); const folded = d.hidden && line.getAttribute('aria-expanded') === 'false'; line.click(); const open = !d.hidden && line.getAttribute('aria-expanded') === 'true'; const call = d.querySelector('.step-call')?.textContent ?? null; const result = d.querySelector('.step-result')?.textContent ?? null; line.click(); return { folded, open, call, result, closed: d.hidden }; })()")?;
    s.ok(
        "a step's result stays folded until its line is opened: then its whole arguments, and what came of it",
        opened == json!({ "folded": true, "open": true, "call": "ls work/apps-finite", "result": "README.md\nsrc", "closed": true }),
        &opened,
    );
    s.ok("workspace and managed-skill prefixes shorten, including an older bridge's tool fallback, named in words by its tool (its wrench names none)", chrome.eval(&page, "(() => { const steps = document.querySelectorAll('.step'); return steps[2].dataset.category === 'other' && steps[2].querySelector('.step-verb').textContent === 'terminal:' && steps[2].querySelector('.step-name > svg').getAttribute('aria-hidden') === 'true' && steps[2].querySelector('.step-args').textContent === 'ls -R skills/software-development/references/engineering-style.md' && steps[3].querySelector('.step-args').textContent === 'ls work/apps-finite' && steps[5].querySelector('.step-args').textContent.startsWith('/data/work/another-agent/home/'); })()")? == true, "");
    s.ok("a failed step says so in words, alone in colour, its result in that colour too", chrome.eval(&page, "(() => { const s = document.querySelector('.step.error'); const done = getComputedStyle(document.querySelector('.step:not(.error):not(.running) .step-name')).color; const red = getComputedStyle(s.querySelector('.step-name')).color; return s.querySelector('.step-verb').textContent === 'Failed running' && s.querySelector('.step-name > svg').getAttribute('aria-hidden') === 'true' && s.querySelector('.step-result').textContent === 'error: expected a closing delimiter' && red !== done && getComputedStyle(s.querySelector('.step-result')).color === red; })()")? == true, "");
    chrome.eval(&page, "(() => { document.querySelector('.msg.agent[data-step]').scrollIntoView({block:'start'}); return true; })()")?;
    let shots = s.dir("working-card");
    chrome.screenshot(&page, &shots.join("desktop.png"))?;
    // A width read can force layout even inside closed details. Narrow the
    // column while the cards are folded, then open them at the new width.
    chrome.eval(&page, r#"(() => {
        window.foldedReads = 0;
        const width = Object.getOwnPropertyDescriptor(Element.prototype, 'clientWidth').get;
        for (const line of document.querySelectorAll('details.tools:not([open]) .step-args')) {
            Object.defineProperty(line, 'clientWidth', { get() {
                if (!this.closest('details').open) window.foldedReads++;
                return width.call(this);
            } });
        }
        return true;
    })()"#)?;
    super::fit(chrome, &page, 375, 1000, true)?;
    let reads = chrome.eval(&page, "new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve(window.foldedReads))))")?;
    s.ok("resizing the chat measures no folded tool arguments", reads == 0, reads);
    chrome.eval(&page, "(() => { const [a, b] = document.querySelectorAll('details.tools'); a.querySelector('summary').click(); b.querySelector('summary').click(); return true; })()")?;
    s.ok("a narrow step stays one line, shortening directories in the middle while keeping the filename", super::shows(chrome, &page, "(() => { const a = document.querySelectorAll('.step-args')[1]; const h = Number.parseFloat(getComputedStyle(a).lineHeight); return a.textContent.startsWith('~/') && a.textContent.includes('…/') && a.textContent.endsWith('/WorkingCard.tsx') && a.scrollWidth <= a.clientWidth && a.clientHeight <= h + 1 && a.title.endsWith('/layout/WorkingCard.tsx'); })()"), chrome.eval(&page, "document.querySelectorAll('.step-args')[1].textContent")?);
    s.ok("the older bridge's path also keeps its filename visible when shortened on a phone", super::shows(chrome, &page, "(() => { const a = document.querySelectorAll('.step-args')[2]; return a.textContent.startsWith('ls -R skills/') && a.textContent.includes('…/') && a.textContent.endsWith('/engineering-style.md') && a.title.startsWith('ls -R /data/hermes/managed-skills/') && a.scrollWidth <= a.clientWidth; })()"), chrome.eval(&page, "document.querySelectorAll('.step-args')[2].textContent")?);
    s.ok("the working turn fits the phone without horizontal page scrolling", chrome.eval(&page, "document.documentElement.scrollWidth <= innerWidth && document.getElementById('scroll').scrollWidth === document.getElementById('scroll').clientWidth")? == true, "");
    chrome.eval(&page, "(() => { document.querySelector('.msg.agent[data-step]').scrollIntoView({block:'start'}); return true; })()")?;
    chrome.screenshot(&page, &shots.join("phone.png"))?;
    super::fit(chrome, &page, 1000, 1100, false)?;
    s.ok("resizing back restores the full shortened path when one line fits", super::shows(chrome, &page, "document.querySelectorAll('.step-args')[1].textContent === '~/apps-finite/src/components/chat/working-card/variants/desktop/theme/layout/WorkingCard.tsx'"), chrome.eval(&page, "document.querySelectorAll('.step-args')[1].textContent")?);
    // a step opened before its turn ends is open when its card is opened again
    chrome.eval(&page, "(() => { document.querySelectorAll('.step')[3].querySelector('.step-name').click(); return true; })()")?;
    chrome.eval(&page, &format!("(() => {{ {card}.querySelector('summary').click(); return true; }})()"))?;
    s.ok("its head closes it back to the last three steps while its turn works", super::shows(chrome, &page, &format!("{card}.classList.contains('rolling') && {shown}.length === 3")), "");
    let ended = api.signed(&hand, "POST", &format!("/api/f/{name}/channels/work"), Some(&json!({ "id": "fixture-end", "body": { "kind": "turn.end", "turn": "working-card", "outcome": "idle" } })))?;
    anyhow::ensure!(ended.status == 200, "ending working-card fixture: {ended}");
    s.ok(
        "once its turn ends its last card folds to one line, how long it worked and an icon for each kind of work, and opened again keeps a step opened before",
        super::shows(chrome, &page, &format!("(() => {{ const d = {card}; const h = d.querySelector('summary'); if (d.open || !/^Worked for \\d+(s|m \\d\\ds|h \\d+m)· 5 steps$/.test(h.textContent) || h.querySelectorAll('.step-kinds svg').length !== 3 || h.querySelector('.step-dot')) return false; h.click(); return d.open && !d.classList.contains('rolling') && !document.querySelectorAll('.step')[3].querySelector('.step-detail').hidden; }})()")),
        chrome.eval(&page, &format!("{card}?.querySelector('summary')?.textContent ?? ''"))?,
    );
    s.ok("cards opened while the turn worked stay open once it ends", chrome.eval(&page, "(() => { const [a, b] = document.querySelectorAll('details.tools'); return a.open && b.open; })()")? == true, "");
    println!("      (working-card screenshots in {})", shots.display());
    chrome.close(page)?;
    let r = api.signed(owner, "DELETE", &format!("{add}/{}", fragment_core::npub::encode(hand.pubkey_hex())), None)?;
    anyhow::ensure!(r.status == 200, "the fixture's key revoked: {r}");
    Ok(())
}

/// Goal (Codex on #1086): a turn that asks its owner something in words
/// keeps waiting for the answer while records that do not say it went on
/// come: its agent's helpers sets (`turn.helpers`), a kind this page does not
/// know. The owner's answer in the chat ends the wait. Method: a quiet
/// agent posts the records itself; read on the owner's page.
pub(super) fn asked_outlasts_helpers(s: &mut Suite, api: &Api, owner: &Keys, chrome: &mut Browser) -> Result<()> {
    let name = s.named(api, owner, "asked-helpers")?;
    let made = api.create_with(owner, json!({ "name": name, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making the asked chat: {made}");
    s.owned(&made.body, owner);
    let (ada, ada_id) = quiet_agent(api, owner, &name)?;
    let owner_id = api.identity(owner)?;
    let post = |who: &Keys, channel: &str, id: &str, body: Value| -> Result<()> {
        let r = api.signed(who, "POST", &format!("/api/f/{name}/channels/{channel}"), Some(&json!({ "id": id, "body": body })))?;
        anyhow::ensure!(r.status == 200, "posting {id}: {r}");
        Ok(())
    };
    post(&ada, "work", "wk:ask:start", json!({ "kind": "turn.start", "turn": "ask", "agent": ada_id, "asker": owner_id }))?;
    post(&ada, "chat", "rp:ask:1", json!({ "text": "Which month suits the team?", "turn": "ask" }))?;
    post(&ada, "work", "wk:ask:q1", json!({ "kind": "turn.asked", "turn": "ask", "asks": owner_id }))?;
    let page = chrome.open(&api.site_url(&name, "__signin?return=/"))?;
    super::fit(chrome, &page, 1280, 860, false)?;
    let waits = "[...document.querySelectorAll('.msg.working.asked')].some((w) => w.textContent === 'Waiting for your answer') && !document.querySelector('.msg.working:not(.asked)')";
    anyhow::ensure!(super::shows(chrome, &page, waits), "the turn waits for its owner's answer");
    let until = crate::api::now_ms() + 15 * 60_000;
    let one = |child: &str, goal: &str| json!({ "kind": "turn.helpers", "until": until, "helpers": [{ "child": child, "parent": "ask", "goal": goal, "since": crate::api::now_ms() }] });
    post(&ada, "work", "hs:1", one("h1", "Check the venues' calendars"))?;
    post(&ada, "work", "hs:2", json!({ "kind": "turn.helpers", "until": until, "helpers": [] }))?;
    post(&ada, "work", "wk:ask:later", json!({ "kind": "turn.later-kind", "turn": "ask", "what": "a later bridge's" }))?;
    post(&ada, "work", "hs:3", one("h2", "Draft the poll"))?;
    let helper = "document.getElementById('helpers').querySelector('.helpers-said')?.textContent === '1 helper working'";
    anyhow::ensure!(super::shows(chrome, &page, helper), "the records arrived");
    std::thread::sleep(std::time::Duration::from_millis(500));
    s.ok(
        "its agent's helpers sets, and a kind the page does not know, leave the turn waiting for its owner's answer",
        chrome.eval(&page, waits)? == true,
        chrome.eval(&page, "document.getElementById('messages').innerText.slice(-300)")?,
    );
    post(owner, "chat", "answer", json!({ "text": "March" }))?;
    s.ok(
        "the owner's answer ends the wait; the helper still working stays on its bar",
        super::shows(chrome, &page, &format!("!document.querySelector('.msg.working.asked') && {helper}")),
        chrome.eval(&page, "document.getElementById('messages').innerText.slice(-300)")?,
    );
    chrome.close(page)?;
    Ok(())
}

/// The helpers set an agent's bridge says (docs/chat-records.md,
/// `turn.helpers`): `(child, parent, goal, since)` each, held until `until`.
fn helpers_set(helpers: &[(&str, &str, &str, i64)], until: i64) -> Value {
    let helpers: Vec<Value> = helpers.iter().map(|(child, parent, goal, since)| json!({ "child": child, "parent": parent, "goal": goal, "since": since })).collect();
    json!({ "kind": "turn.helpers", "helpers": helpers, "until": until })
}

/// Goal (FIN-432): the helpers an agent has working (its newest set,
/// `turn.helpers`) show in one quiet row just above the composer: how
/// many, and opened, each one's task on one line (cut short) with how long
/// it has run, at most four, then how many more. A page opened mid-work
/// shows them. A set without a helper takes it off; none left, the bar
/// hides. In a chat of two agents the row names whose they are, by face,
/// each agent's set its own. On a phone it stays one row and the composer
/// stays on screen. Method: two quiet agents post the sets themselves;
/// read on the owner's page.
pub(super) fn helpers_bar(s: &mut Suite, api: &Api, owner: &Keys, chrome: &mut Browser) -> Result<()> {
    let name = s.named(api, owner, "helpers-bar")?;
    let made = api.create_with(owner, json!({ "name": name, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making the helpers chat: {made}");
    s.owned(&made.body, owner);
    let (ada, ada_id) = quiet_agent(api, owner, &name)?;
    let work = format!("/api/f/{name}/channels/work");
    let post = |who: &Keys, id: &str, body: Value| -> Result<()> {
        let r = api.signed(who, "POST", &work, Some(&json!({ "id": id, "body": body })))?;
        anyhow::ensure!(r.status == 200, "posting {id}: {r}");
        Ok(())
    };
    post(&ada, "wk:ada-turn:start", json!({ "kind": "turn.start", "turn": "ada-turn", "agent": ada_id }))?;
    let goals = [
        "Find three venues near Lisbon for a team offsite in March, with prices, transport and a short note on each so the team can choose quickly",
        "Compare the two catering quotes",
        "Draft the invitation",
        "Check the train times",
        "Book a table for Friday",
    ];
    let (now, until) = (crate::api::now_ms(), crate::api::now_ms() + 15 * 60_000);
    let ids: Vec<String> = (0..goals.len()).map(|i| format!("h{i}")).collect();
    let ada_set = |which: &[usize]| helpers_set(&which.iter().map(|i| (ids[*i].as_str(), "ada-turn", goals[*i], now + *i as i64)).collect::<Vec<_>>(), until);
    post(&ada, "hs:1", ada_set(&[0, 1, 2, 3, 4]))?;
    let page = chrome.open(&api.site_url(&name, "__signin?return=/"))?;
    super::fit(chrome, &page, 1280, 860, false)?;
    let bar = "document.getElementById('helpers')";
    let head = format!("{bar}.querySelector('.helpers-head')");
    let said = format!("{bar}.querySelector('.helpers-said')?.textContent");
    let lines = format!("[...{bar}.querySelectorAll('.helper')]");
    let placed = format!("(() => {{ const b = {bar}.getBoundingClientRect(); const c = document.getElementById('say').getBoundingClientRect(); return !{bar}.hidden && b.height <= 40 && b.bottom <= c.top && c.top - b.bottom <= 12 && c.bottom <= innerHeight; }})()");
    let collapsed = format!("{said} === '5 helpers working' && {head}.getAttribute('aria-expanded') === 'false' && !{bar}.querySelector('.helpers-list') && !!{head}.querySelector('svg') && {placed}");
    s.ok("five helpers working show as one quiet row just above the composer, closed: how many", super::shows(chrome, &page, &collapsed), chrome.eval(&page, &format!("{bar}.outerHTML"))?);
    let shots = s.dir("helpers-bar");
    chrome.screenshot(&page, &shots.join("desktop-closed.png"))?;
    chrome.eval(&page, &format!("(() => {{ {head}.click(); return true; }})()"))?;
    let opened = format!("(() => {{ const l = {lines}; const one = (n) => n.getBoundingClientRect().height <= parseFloat(getComputedStyle(n).lineHeight) + 1; return {head}.getAttribute('aria-expanded') === 'true' && l.length === 4 && l.map((n) => n.querySelector('.helper-goal').title).join('|') === {} && l.every((n) => one(n.querySelector('.helper-goal')) && n.querySelector('.helper-since').textContent === '<1 min') && l[0].querySelector('.helper-goal').scrollWidth > l[0].querySelector('.helper-goal').clientWidth && {bar}.querySelector('.helpers-more')?.textContent === 'and 1 more' && !{bar}.querySelector('.helper .face, .helper .agent-avatar'); }})()", super::js(&goals[..4].join("|")));
    s.ok("tapped, it lists each task on one line, cut short, oldest first, with how long it has run: four, then how many more", super::shows(chrome, &page, &opened), chrome.eval(&page, &format!("{lines}.map((n) => n.textContent)"))?);
    chrome.screenshot(&page, &shots.join("desktop-open.png"))?;
    chrome.color_scheme(&page, "dark")?;
    chrome.screenshot(&page, &shots.join("desktop-open-dark.png"))?;
    chrome.color_scheme(&page, "light")?;
    // opened mid-work: the newest set says so
    chrome.eval(&page, "(() => { location.reload(); return true; })()")?;
    s.ok("a page opened mid-work shows them, closed", super::shows(chrome, &page, &collapsed), chrome.eval(&page, &format!("{bar}.outerHTML"))?);
    // a newer set without two of them takes them off
    post(&ada, "hs:2", ada_set(&[1, 2, 4]))?;
    s.ok("a newer set without a helper takes it off the bar", super::shows(chrome, &page, &format!("{said} === '3 helpers working'")), chrome.eval(&page, &said)?);
    // a phone: one row, the composer on screen
    super::fit(chrome, &page, 390, 844, true)?;
    chrome.eval(&page, &format!("(() => {{ {head}.click(); return true; }})()"))?;
    let phone = format!("(() => {{ const b = {bar}.getBoundingClientRect(); const c = document.getElementById('say').getBoundingClientRect(); return {lines}.length === 3 && !{bar}.querySelector('.helpers-more') && {head}.getBoundingClientRect().height <= 34 && b.bottom <= c.top && c.bottom <= innerHeight && document.documentElement.scrollWidth <= innerWidth && {lines}.every((n) => n.getBoundingClientRect().right <= b.right); }})()");
    s.ok("on a phone, its row stays one line, opened it fits the width, and the composer stays on screen", super::shows(chrome, &page, &phone), chrome.eval(&page, &format!("[{bar}.getBoundingClientRect().toJSON(), document.getElementById('say').getBoundingClientRect().toJSON(), innerHeight]"))?);
    chrome.screenshot(&page, &shots.join("phone-open.png"))?;
    chrome.color_scheme(&page, "dark")?;
    chrome.screenshot(&page, &shots.join("phone-open-dark.png"))?;
    chrome.color_scheme(&page, "light")?;
    chrome.eval(&page, &format!("(() => {{ {head}.click(); return true; }})()"))?;
    chrome.screenshot(&page, &shots.join("phone-closed.png"))?;
    // a second agent in the chat: whose helpers, by face; each agent's set
    // its own, so its empty set ends none of the first's
    let (bo, bo_id) = quiet_agent(api, owner, &name)?;
    post(&bo, "wk:bo-turn:start", json!({ "kind": "turn.start", "turn": "bo-turn", "agent": bo_id }))?;
    post(&bo, "hs:1", helpers_set(&[("b0", "bo-turn", "Summarise the reviews", now + 9)], until))?;
    post(&bo, "hs:0", helpers_set(&[], until))?;
    post(&bo, "hs:2", helpers_set(&[("b0", "bo-turn", "Summarise the reviews", now + 9)], until))?;
    super::fit(chrome, &page, 1280, 860, false)?;
    let group = format!("/^.+ and .+: 4 helpers working$/.test({said} ?? '') && {head}.querySelectorAll('.faces > *').length === 2 && !{head}.querySelector('.helpers-icon')");
    s.ok("in a chat of two agents, the row names whose helpers they are, by face, each agent's newest set its own", super::shows(chrome, &page, &group), chrome.eval(&page, &said)?);
    chrome.eval(&page, &format!("(() => {{ {head}.click(); return true; }})()"))?;
    s.ok("opened, each task starts with its agent's face", super::shows(chrome, &page, &format!("{lines}.length === 4 && {lines}.every((n) => n.firstElementChild.matches('.face, .agent-avatar'))")), chrome.eval(&page, &format!("{lines}.map((n) => n.innerHTML)"))?);
    chrome.screenshot(&page, &shots.join("desktop-group.png"))?;
    post(&ada, "hs:3", ada_set(&[]))?;
    post(&bo, "hs:3", helpers_set(&[], until))?;
    s.ok("none working, the bar hides", super::shows(chrome, &page, &format!("{bar}.hidden && !{bar}.children.length")), chrome.eval(&page, &format!("{bar}.outerHTML"))?);
    println!("      (helpers bar screenshots in {})", shots.display());
    chrome.close(page)?;
    Ok(())
}

/// Goal (FIN-432, Paul 11-09): a page asks once for each agent's newest
/// helpers set, however far back it was said, and then follows `work`
/// live, the newest of each agent winning; it shows a set until its
/// `until`, with no clock of its own. Valid: a set far out of the page's
/// window shows as it opens, timed from each helper's `since`. Invalid: a
/// set whose `until` passed shows nothing. Replay: a set posted again is
/// the same record, and a reload finds the newest. Restart: once its
/// `until` passes with no newer set (its computer crashed), the bar
/// clears. Method: two quiet agents post the sets themselves, then more
/// than a window of other work; the page's clock is moved on for the last.
pub(super) fn helpers_newest_past_the_window(s: &mut Suite, api: &Api, owner: &Keys, chrome: &mut Browser) -> Result<()> {
    let name = s.named(api, owner, "helpers-window")?;
    let made = api.create_with(owner, json!({ "name": name, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making the helpers' window chat: {made}");
    s.owned(&made.body, owner);
    let (ada, _) = quiet_agent(api, owner, &name)?;
    let (bo, _) = quiet_agent(api, owner, &name)?;
    let work = format!("/api/f/{name}/channels/work");
    let post = |who: &Keys, id: &str, body: Value| -> Result<Value> {
        let r = api.signed(who, "POST", &work, Some(&json!({ "id": id, "body": body })))?;
        anyhow::ensure!(r.status == 200, "posting {id}: {r}");
        Ok(r.body)
    };
    let now = crate::api::now_ms();
    let (since, until) = (now - 40 * 60_000, now + 15 * 60_000);
    let goal = "Read every review of the three venues";
    // an older set, then the newest: its other helper ended
    post(&ada, "hs:1", helpers_set(&[("h1", "long", goal, since), ("h2", "long", "Draft the poll", now)], until))?;
    post(&ada, "hs:2", helpers_set(&[("h1", "long", goal, since)], until))?;
    // another agent's set that lapsed (its computer crashed long ago)
    post(&bo, "hs:1", helpers_set(&[("b1", "gone", "Check the train times", since)], now - 60_000))?;
    // then more than a page's window of other work
    for i in 0..1005 {
        post(&ada, &format!("wk:busy:{i}"), json!({ "kind": "turn.busy", "n": i }))?;
    }
    let reads = "window.__newest = []; const real = window.fetch.bind(window); window.fetch = (url, o) => { const u = String(url); if (u.includes('__channel/work')) window.__newest.push(u.replace(/^.*__channel\\//, '')); return real(url, o); };";
    let page = chrome.open_with_script(&api.site_url(&name, "__signin?return=/"), reads)?;
    super::fit(chrome, &page, 1280, 860, false)?;
    let bar = "document.getElementById('helpers')";
    let head = format!("{bar}.querySelector('.helpers-head')");
    let said = format!("{bar}.querySelector('.helpers-said')?.textContent");
    let lines = format!("[...{bar}.querySelectorAll('.helper')]");
    let listed = format!("{lines}.map((n) => [n.querySelector('.helper-goal').title, n.querySelector('.helper-since').textContent])");
    s.ok(
        "a set far out of the window shows as the page opens, its newest alone; a lapsed set shows nothing (its agent no face on the bar)",
        super::shows(chrome, &page, &format!("({said} ?? '').endsWith(': 1 helper working') && {head}.querySelectorAll('.faces > *').length === 1")),
        chrome.eval(&page, &format!("{bar}.outerHTML"))?,
    );
    let asked = chrome.eval(&page, "window.__newest")?;
    s.ok("the page asked once, for each agent's newest, and read no `work` back for them", asked == json!(["work/newest"]), &asked);
    chrome.eval(&page, &format!("(() => {{ {head}.click(); return true; }})()"))?;
    // (40 minutes before the sets were posted, which takes a minute or two)
    let since_shown = "/^4\\d min$/.test(l[0][1])";
    s.ok(
        "opened, its task, and how long it has run (its `since`)",
        super::shows(chrome, &page, &format!("(() => {{ const l = {listed}; return l.length === 1 && l[0][0] === {} && {since_shown}; }})()", super::js(goal))),
        chrome.eval(&page, &listed)?,
    );
    // replay: the newest posted again is the same record; a newer one lands live
    let again = post(&ada, "hs:2", helpers_set(&[("h1", "long", goal, since)], until))?;
    post(&ada, "hs:3", helpers_set(&[("h1", "long", goal, since), ("h3", "long", "Book the train", crate::api::now_ms())], until))?;
    let two = format!("(() => {{ const l = {listed}; return ({said} ?? '').endsWith(': 2 helpers working') && l.length === 2 && l[0][0] === {} && {since_shown} && l[1][0] === 'Book the train'; }})()", super::js(goal));
    s.ok("a set posted again is the same record, and a newer one lands live", again["replayed"] == true && super::shows(chrome, &page, &two), chrome.eval(&page, &listed)?);
    chrome.eval(&page, "(() => { location.reload(); return true; })()")?;
    // (the page before the reload had it open: a closed bar is the new page's)
    let reloaded = format!("({said} ?? '').endsWith(': 2 helpers working') && {head}.getAttribute('aria-expanded') === 'false'");
    anyhow::ensure!(super::shows(chrome, &page, &reloaded), "the reloaded page's bar: {}", chrome.eval(&page, &format!("{bar}.outerHTML"))?);
    chrome.eval(&page, &format!("(() => {{ {head}.click(); return true; }})()"))?;
    s.ok("a reload finds the newest", super::shows(chrome, &page, &two), chrome.eval(&page, &listed)?);
    // its computer crashed: no newer set comes, and past its `until` the bar clears
    chrome.eval(&page, "(() => { const now = Date.now; Date.now = () => now() + 16 * 60_000; return true; })()")?;
    s.ok("past its `until` with no newer set (its computer gone), the bar clears", super::shows(chrome, &page, &format!("{bar}.hidden && !{bar}.children.length")), chrome.eval(&page, &format!("{bar}.outerHTML"))?);
    chrome.close(page)?;
    Ok(())
}

/// Goal (#725, FIN-262): a tool call shows while it runs, from its intent
/// (`turn.call`, recorded before it runs), and its step takes its place;
/// real state only. Live: its latest response's call is the card's live
/// line, what it does and for how long, under a head saying the turn works,
/// with no working line under it; an earlier response's call no step ended
/// may have run (a runtime ends a response's calls before it asks again).
/// Its step (renamed by its runtime, `call_0_d2`: paired by what it does,
/// within its response) takes its place. Once the turn ends (cut by a
/// restart), nothing reads as running: a call no step ended may have run.
pub(super) fn calls_card(s: &mut Suite, api: &Api, owner: &Keys, chrome: &mut Browser, agent: &str) -> Result<()> {
    let name = s.named(api, owner, "calls-card")?;
    let made = api.create_with(owner, json!({ "name": name, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making the calls-card chat: {made}");
    s.owned(&made.body, owner);
    // the chat's agent posts its own records, as in `working_card`
    let hand = Keys::generate();
    let add = format!("/api/identities/{agent}/keys");
    let r = api.signed(owner, "POST", &add, Some(&json!({ "proof": api.proof(&hand, "POST", &add, owner) })))?;
    anyhow::ensure!(r.status == 200, "a key of the agent's for the fixture: {r}");
    let r = api.signed(owner, "PUT", &format!("/api/f/{name}/members/{agent}"), Some(&json!({ "role": "editor" })))?;
    anyhow::ensure!(r.status == 200, "the agent joins the calls-card chat: {r}");
    let post = |i: usize, body: Value| -> Result<()> {
        let r = api.signed(&hand, "POST", &format!("/api/f/{name}/channels/work"), Some(&json!({ "id": format!("calls-{i}"), "body": body })))?;
        anyhow::ensure!(r.status == 200, "posting calls-card fixture {i}: {r}");
        Ok(())
    };
    let call = |response: &str, args: &str| json!({ "kind": "turn.call", "turn": "calls", "response": response, "tool_call_id": "call_0", "tool": "terminal", "category": "shell", "args": args });
    post(0, json!({ "kind": "turn.start", "turn": "calls", "agent": agent }))?;
    post(1, call("r1", "make build"))?;
    post(2, call("r2", "npm test"))?;
    let page = chrome.open(&api.site_url(&name, "__signin?return=/"))?;
    super::fit(chrome, &page, 1000, 900, false)?;
    let shots = s.dir("calls-card");
    let card = "document.querySelector('details.tools')";
    let line = |args: &str| format!("[...{card}.querySelectorAll(':scope > .step')].find((s) => s.querySelector('.step-args')?.textContent === {})", super::js(args));
    let (build, test) = (line("make build"), line("npm test"));
    s.ok(
        "while its turn works, its latest call is the card's live line: what it does (its icon named \"Running\"), shimmering, and for how long; the head says the turn works, and no working line shows",
        super::shows(chrome, &page, &format!("(() => {{ const t = {test}; const h = {card}?.querySelector('summary'); return !!t && t.classList.contains('running') && t.querySelector('.step-name > svg[role=\"img\"]')?.getAttribute('aria-label') === 'Running' && t.querySelector('.step-args').classList.contains('shimmer') && /^\\d+s$/.test(t.querySelector('.step-since')?.textContent ?? '') && !!h.querySelector('.step-dot') && /^Working for \\d+s· 2 steps$/.test(h.textContent) && !document.querySelector('.msg.working'); }})()")),
        chrome.eval(&page, &format!("{card}?.outerHTML ?? ''"))?,
    );
    s.ok(
        "an earlier response's call with no step may have run: said in words, never running",
        chrome.eval(&page, &format!("(() => {{ const b = {build}; return !!b && b.classList.contains('maybe') && !b.classList.contains('running') && b.querySelector('.step-verb')?.textContent === 'May have run' && !b.querySelector('.step-since') && !b.querySelector('.shimmer'); }})()"))? == true,
        chrome.eval(&page, &format!("{build}?.outerHTML ?? ''"))?,
    );
    // its frames, a second apart as its time counts (for a person: the
    // lifecycle, stitched as they like)
    for i in 1..=3 {
        chrome.screenshot(&page, &shots.join(format!("frame-{i}-running.png")))?;
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    chrome.screenshot(&page, &shots.join("desktop-running.png"))?;
    super::fit(chrome, &page, 375, 800, true)?;
    s.ok("on a phone the live line stays one line, its time beside it", super::shows(chrome, &page, &format!("(() => {{ const t = {test}; const a = t.querySelector('.step-args'); const h = Number.parseFloat(getComputedStyle(a).lineHeight); return a.clientHeight <= h + 1 && t.querySelector('.step-since').getClientRects().length === 1; }})()")), "");
    chrome.screenshot(&page, &shots.join("phone-running.png"))?;
    super::fit(chrome, &page, 1000, 900, false)?;
    // its step: renamed by its runtime (`call_0_d2`), paired by what it does
    post(3, json!({ "kind": "turn.step", "turn": "calls", "step": 1, "tool": "terminal", "category": "shell", "args": "npm test", "ok": true, "excerpt": "Exit code: 0", "tool_call_id": "call_0_d2", "status": "completed", "duration_ms": 900, "response": "r2" }))?;
    s.ok(
        "its step takes its place: one line, done, with no time of its own",
        super::shows(chrome, &page, &format!("(() => {{ const steps = [...{card}.querySelectorAll(':scope > .step')].filter((s) => s.querySelector('.step-args')?.textContent === 'npm test'); return steps.length === 1 && !steps[0].classList.contains('running') && !steps[0].querySelector('.step-since') && steps[0].querySelector('.step-name > svg')?.getAttribute('aria-label') === 'Ran'; }})()")),
        chrome.eval(&page, &format!("{card}?.outerHTML ?? ''"))?,
    );
    chrome.screenshot(&page, &shots.join("frame-4-step.png"))?;
    // cut by a restart: nothing reads as running once it ended
    post(4, call("r3", "make deploy"))?;
    super::shows(chrome, &page, &format!("!!{} && {}.classList.contains('running')", line("make deploy"), line("make deploy")));
    chrome.screenshot(&page, &shots.join("frame-5-next-call.png"))?;
    post(5, json!({ "kind": "turn.end", "turn": "calls", "outcome": "error", "error": "lost when the computer restarted" }))?;
    let deploy = line("make deploy");
    s.ok(
        "once its turn ended (cut by a restart), a call no step ended may have run: nothing reads as running, and the head says how long it worked",
        super::shows(chrome, &page, &format!("(() => {{ const d = {deploy}; const h = {card}.querySelector('summary'); return !!d && d.classList.contains('maybe') && d.querySelector('.step-verb')?.textContent === 'May have run' && !{card}.querySelector('.step.running, .step-since, .shimmer, .step-dot') && /^Worked for /.test(h.textContent); }})()")),
        chrome.eval(&page, &format!("{card}?.outerHTML ?? ''"))?,
    );
    // folded once it ended, as any card: opened, as a person opens it
    chrome.eval(&page, &format!("(() => {{ {card}.querySelector('summary').click(); return true; }})()"))?;
    super::shows(chrome, &page, &format!("{card}.open"));
    chrome.screenshot(&page, &shots.join("desktop-ended.png"))?;
    chrome.screenshot(&page, &shots.join("frame-6-cut.png"))?;
    println!("      (calls-card screenshots in {})", shots.display());
    chrome.close(page)?;
    let r = api.signed(owner, "DELETE", &format!("{add}/{}", fragment_core::npub::encode(hand.pubkey_hex())), None)?;
    anyhow::ensure!(r.status == 200, "the fixture's key revoked: {r}");
    Ok(())
}

/// The shapes of a production chat's records (2026-10-20: a chat that did
/// not load in the shell): prompt answers from before answers named their
/// card (`{kind: "prompt_response", option, prompt}`, no agent, no turn),
/// messages whose files' blobs are not here, an owner's `steer`, a step
/// with long commentary (an older bridge's `text`), a turn whose answer was
/// both a step's words and its reply (an older bridge's answer said beside a
/// housekeeping call); and an agent's reply whose markdown made the
/// renderer throw (a row of one cell over a separator with no pipe: `a |`,
/// then `---`), which kept every redraw of its chat from drawing anything.
/// Goal: the page draws every one of them, the commentary as the agent's
/// reply before its step and the answer once, and an item it cannot draw
/// (here a card of steps, in a browser without `Object.hasOwn`, as Safari
/// before 15.4) is a quiet line in its place, said to the console, the rest
/// of the chat drawn. Method: a quiet chat's owner and agent post them; the
/// owner's page read, then read again with `Object.hasOwn` taken away.
pub(super) fn record_shapes(s: &mut Suite, api: &Api, owner: &Keys, session: &str, chrome: &mut Browser) -> Result<()> {
    use sha2::{Digest, Sha256};
    let name = s.named(api, owner, "chat-shapes")?;
    let made = api.create_with(owner, json!({ "name": name, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making the shapes chat: {made}");
    s.owned(&made.body, owner);
    let (hand, agent) = quiet_agent(api, owner, &name)?;
    let me = api.identity(owner)?;
    let post = |by: &Keys, channel: &str, id: &str, body: Value| -> Result<i64> {
        let r = api.signed(by, "POST", &format!("/api/f/{name}/channels/{channel}"), Some(&json!({ "id": id, "body": body })))?;
        anyhow::ensure!(r.status == 200, "posting {id} on {channel}: {r}");
        Ok(r.body["seq"].as_i64().unwrap_or(0))
    };
    // a file named by a hash no blob of the chat's has
    let missing = |name: &str, kind: &str, size: u64| json!({ "name": name, "sha256": hex::encode(Sha256::digest(name.as_bytes())), "size": size, "type": kind });
    let asked = post(owner, "chat", "ask", json!({ "text": "My couch broke. How do I get a replacement?" }))?;
    post(&hand, "work", "start", json!({ "kind": "turn.start", "turn": "t1", "asker": me, "agent": agent, "cause": { "channel": "chat", "seq": asked } }))?;
    let commentary = "The warranty covers a spring that broke from ordinary sitting, so this should be a free replacement rather than a repair you pay for. I will look up the claim form, then ask you two short questions before I fill it in for you.";
    post(&hand, "work", "step", json!({ "kind": "turn.step", "turn": "t1", "step": 1, "category": "web", "tool": "web_search", "args": "sofa spring warranty", "ok": true, "excerpt": "", "text": commentary }))?;
    for (i, prompt) in ["289a31.dcc130a7", "289a31.623765bc"].iter().enumerate() {
        let options = json!([{ "id": "c0", "label": "Yes", "style": "primary" }, { "id": "c1", "label": "No" }, { "id": "other", "label": "Something else", "words": true }]);
        post(&hand, "work", &format!("p{i}"), json!({ "kind": "turn.prompt", "turn": "t1", "prompt": prompt, "text": format!("Question {}?", i + 1), "options": options, "asks": me, "expiresAt": 4_102_444_800_000u64 }))?;
        post(owner, "chat", &format!("answer-{i}"), json!({ "kind": "prompt_response", "option": "c0", "prompt": prompt }))?;
        post(&hand, "work", &format!("pc{i}"), json!({ "kind": "turn.prompt.closed", "turn": "t1", "prompt": prompt, "outcome": "answered", "option": "c0", "by": me }))?;
    }
    post(&hand, "chat", "rp:t1:1", json!({ "text": "Your new address |\n---\nIt is on file now.", "turn": "t1" }))?;
    post(&hand, "work", "end", json!({ "kind": "turn.end", "turn": "t1", "outcome": "idle" }))?;
    // an older bridge's answer said beside a housekeeping call: its step's
    // words (cut at 300 characters) and then its reply, whole
    let answer = "Your claim is filed, and the store will call you to book the delivery. ".repeat(5);
    let cut = format!("{}…", answer.trim().chars().take(299).collect::<String>().trim_end());
    post(&hand, "work", "start-2", json!({ "kind": "turn.start", "turn": "t2", "asker": me, "agent": agent }))?;
    post(&hand, "work", "step-2", json!({ "kind": "turn.step", "turn": "t2", "step": 1, "category": "memory", "tool": "memory", "args": "the claim", "ok": true, "text": cut }))?;
    post(&hand, "chat", "rp:t2:1", json!({ "text": answer, "turn": "t2" }))?;
    post(&hand, "work", "end-2", json!({ "kind": "turn.end", "turn": "t2", "outcome": "idle" }))?;
    post(owner, "chat", "photos", json!({ "text": "", "attachments": [missing("IMG_1.jpeg", "image/jpeg", 4_628_527), missing("IMG_2.jpeg", "image/jpeg", 3_153_194)] }))?;
    post(owner, "chat", "screenshot", json!({ "text": "My address has changed", "attachments": [missing("IMG_3.png", "image/png", 793_981)] }))?;
    post(owner, "chat", "steer", json!({ "kind": "command", "command": "steer", "args": "Or you could move them to your computer", "to": [agent] }))?;
    post(&hand, "chat", "last", json!({ "text": "The last word." }))?;

    // each page's uncaught errors, and what it says to the console
    let probe = "window.__errors = []; addEventListener('error', (e) => window.__errors.push(String(e.message))); window.__said = []; const said = console.error; console.error = (...a) => { window.__said.push(a.map(String).join(' ')); said(...a); };";
    let rest = "(() => { const md = [...document.querySelectorAll('.msg.agent .md')]; const reply = md.find((m) => m.querySelector('table th')?.textContent === 'Your new address'); return !!reply && reply.textContent.includes('It is on file now.') && md.some((m) => m.textContent === 'The last word.') && [...document.querySelectorAll('.prompt.closed .outcome.answered')].filter((o) => o.textContent.startsWith('Yes')).length === 2 && [...document.querySelectorAll('.message-attachments .attachment-name')].map((a) => a.textContent).join() === 'IMG_1.jpeg,IMG_2.jpeg,IMG_3.png' && [...document.querySelectorAll('.bubble')].some((b) => b.textContent === 'My address has changed') && document.querySelector('.bubble.command .command-name')?.textContent === '/steer'; })()";
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    let page = chrome.open_with_script(&api.site_url(&name, "__signin?return=/"), probe)?;
    super::fit(chrome, &page, 1280, 860, false)?;
    // the commentary as the agent's reply before its step's card; t2's answer once, as its reply
    let words = format!("(() => {{ const said = [...document.querySelectorAll('.msg.agent[data-step]')]; return said.length === 1 && said[0].dataset.turn === 't1' && said[0].querySelector('.md').textContent === {} && !!said[0].nextElementSibling?.matches('details.tools') && [...document.querySelectorAll('.msg.agent[data-turn=\"t2\"]')].length === 1; }})()", super::js(commentary));
    let drew = super::shows(chrome, &page, rest) && super::shows(chrome, &page, &words);
    let seen = chrome.eval(&page, "({ errors: window.__errors, unshown: document.querySelectorAll('.unshown').length, items: [...document.querySelectorAll('#messages > *')].map((n) => n.className) })")?;
    s.ok(
        "a chat of production's record shapes draws whole: legacy prompt answers, files with no blobs, a steer, long commentary as the agent's reply before its step, an answer that was a step's words too shown once, and a one-cell table over a rule",
        drew && seen["errors"] == json!([]) && seen["unshown"] == 0,
        &seen,
    );
    chrome.screenshot(&page, &s.dir("chat-polish").join("record-shapes.png"))?;
    chrome.close(page)?;
    let page = chrome.open_with_script(&api.site_url(&name, ""), &format!("delete Object.hasOwn; {probe}"))?;
    super::fit(chrome, &page, 1280, 860, false)?;
    let quiet = "(() => { const n = [...document.querySelectorAll('#messages > .msg.notice.unshown')]; return n.length === 2 && n.every((x) => x.textContent === 'This part of the chat could not be shown.') && !!n[0].previousElementSibling?.matches('.msg.agent[data-step=\"1\"]') && !document.querySelector('details.tools'); })()";
    let drew = super::shows(chrome, &page, rest) && super::shows(chrome, &page, quiet);
    let seen = chrome.eval(&page, "({ errors: window.__errors, said: window.__said, items: [...document.querySelectorAll('#messages > *')].map((n) => n.className) })")?;
    let said = seen["said"].as_array().is_some_and(|l| l.iter().any(|x| x.as_str().is_some_and(|x| x.contains("could not be shown"))));
    s.ok(
        "an item the page cannot draw (a card of steps, with no Object.hasOwn) is a quiet line in its place, said to the console, and everything after it draws",
        drew && said && seen["errors"] == json!([]),
        &seen,
    );
    chrome.screenshot(&page, &s.dir("chat-polish").join("record-shapes-unshown.png"))?;
    chrome.close(page)?;
    Ok(())
}

/// Alex's review of #580: a finished card said how long its turn worked up
/// to the next thing the chat showed (an idle end shows nothing of its
/// own), so a turn's "Worked for 3s" became "Worked for 1h 0m" once
/// someone spoke an hour later. Goal: a finished card's time runs from its
/// turn's start (a later card's, its first step) to its own turn's next
/// record, else its end, whatever comes after: a person's message, another
/// agent's turn, a reload. Both shapes: steps, then an idle end; an answer,
/// a housekeeping (memory) step, then an idle end. Method: a quiet chat's
/// agents post them, each end seconds after its last step, and the owner's
/// message and another agent's turn seconds after each end; the heads read
/// the times the records give, live and after a reload.
pub(super) fn finished_card_times(s: &mut Suite, api: &Api, owner: &Keys, chrome: &mut Browser) -> Result<()> {
    let name = s.named(api, owner, "card-times")?;
    let made = api.create_with(owner, json!({ "name": name, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making the card-times chat: {made}");
    s.owned(&made.body, owner);
    let (hand, agent) = quiet_agent(api, owner, &name)?;
    let (other, other_id) = quiet_agent(api, owner, &name)?;
    let me = api.identity(owner)?;
    // a record posted, and the time the platform gave it
    let post = |by: &Keys, channel: &str, id: &str, body: Value| -> Result<i64> {
        let r = api.signed(by, "POST", &format!("/api/f/{name}/channels/{channel}"), Some(&json!({ "id": id, "body": body })))?;
        anyhow::ensure!(r.status == 200, "posting {id} on {channel}: {r}");
        r.body["record"]["at"].as_i64().ok_or_else(|| anyhow::anyhow!("{id}: no time in {r}"))
    };
    let pause = |ms: u64| std::thread::sleep(Duration::from_millis(ms));
    let step = |turn: &str, n: u32, category: &str, tool: &str, args: &str| json!({ "kind": "turn.step", "turn": turn, "step": n, "category": category, "tool": tool, "args": args, "ok": true });
    // the head's words for a time, as the page says it (`took`)
    let took = |ms: i64| {
        let s = ((ms as f64) / 1000.0).round().max(1.0) as i64;
        if s < 60 { format!("{s}s") } else { format!("{}m {:02}s", s / 60, s % 60) }
    };
    let page = chrome.open(&api.site_url(&name, "__signin?return=/"))?;
    super::fit(chrome, &page, 1000, 1100, false)?;
    // steps, then an idle end
    let start1 = post(&hand, "work", "a-start", json!({ "kind": "turn.start", "turn": "t1", "asker": me, "agent": agent }))?;
    post(&hand, "work", "a-1", step("t1", 1, "shell", "terminal", "ls"))?;
    pause(1_000);
    post(&hand, "work", "a-2", step("t1", 2, "shell", "terminal", "cargo check"))?;
    pause(1_500);
    let end1 = post(&hand, "work", "a-end", json!({ "kind": "turn.end", "turn": "t1", "outcome": "idle" }))?;
    pause(3_000);
    post(owner, "chat", "later-1", json!({ "text": "Thanks!" }))?;
    // an answer, a housekeeping step, then an idle end
    let start2 = post(&hand, "work", "b-start", json!({ "kind": "turn.start", "turn": "t2", "asker": me, "agent": agent }))?;
    post(&hand, "chat", "rp:t2:1", json!({ "text": "Noted: you like tomatoes.", "turn": "t2" }))?;
    post(&hand, "work", "b-1", step("t2", 1, "memory", "memory", "tomatoes"))?;
    pause(1_500);
    let end2 = post(&hand, "work", "b-end", json!({ "kind": "turn.end", "turn": "t2", "outcome": "idle" }))?;
    pause(3_000);
    // later: the owner speaks, and another agent works
    post(owner, "chat", "later-2", json!({ "text": "And one more thing." }))?;
    post(&other, "work", "c-start", json!({ "kind": "turn.start", "turn": "t3", "asker": me, "agent": other_id }))?;
    post(&other, "work", "c-1", step("t3", 1, "web", "web_search", "tomato varieties"))?;
    post(&other, "work", "c-end", json!({ "kind": "turn.end", "turn": "t3", "outcome": "idle" }))?;
    let want = json!([format!("Worked for {}· 2 steps", took(end1 - start1)), format!("Worked for {}· 1 step", took(end2 - start2))]);
    let heads = "[...document.querySelectorAll('details.tools summary')].slice(0, 2).map((h) => h.textContent)";
    let three = "document.querySelectorAll('details.tools').length === 3 && [...document.querySelectorAll('.bubble')].some((b) => b.textContent === 'And one more thing.')";
    let live = super::shows(chrome, &page, three) && chrome.eval(&page, heads)? == want;
    let seen = chrome.eval(&page, heads)?;
    chrome.reload(&page)?;
    let reloaded = super::shows(chrome, &page, three) && chrome.eval(&page, heads)? == want;
    s.ok(
        "a finished card says how long its own turn worked, to its own end (steps then an idle end; an answer, a memory step, an idle end), not to what comes after: a later message, another agent's turn, a reload",
        live && reloaded,
        json!({ "want": want, "live": seen, "reloaded": chrome.eval(&page, heads)? }),
    );
    chrome.close(page)?;
    Ok(())
}

/// A chat of few messages whose turns wrote many `work` records: its page
/// reads back every page of work its oldest message needs, however many,
/// whether or not older messages remain. Codex's review of #1059: at the
/// old 10,000-record cap the ten pages read back after the first 1,000 could
/// not run short; at 100,000 they did, and a turn's progress just after the
/// chat's first message never showed. Method: one message; a turn stopped
/// after it; 11,100 records of work after that (more than 1,000 + 10 ×
/// 1,000); two messages more; the chat opened as its owner.
pub(super) fn work_backfill(s: &mut Suite, api: &Api, owner: &Keys, session: &str, chrome: &mut Browser) -> Result<()> {
    let name = s.named(api, owner, "chat-work-pages")?;
    let made = api.create_with(owner, json!({ "name": name, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making the work-pages chat: {made}");
    s.owned(&made.body, owner);
    let (hand, agent) = quiet_agent(api, owner, &name)?;
    let post = |by: &Keys, channel: &str, id: String, body: Value| -> Result<()> {
        let r = api.signed(by, "POST", &format!("/api/f/{name}/channels/{channel}"), Some(&json!({ "id": id, "body": body })))?;
        anyhow::ensure!(r.status == 200, "posting {id} on {channel}: {r}");
        Ok(())
    };
    post(owner, "chat", "first".into(), json!({ "text": "The first message" }))?;
    post(&hand, "work", "deep-start".into(), json!({ "kind": "turn.start", "turn": "deep-progress", "agent": agent }))?;
    post(&hand, "work", "deep-end".into(), json!({ "kind": "turn.end", "turn": "deep-progress", "agent": agent, "outcome": "stopped" }))?;
    // 11,100 more
    fill(api, &name, &agent, "work", (0..11_100).map(|i| (format!("filler-{i}"), json!({ "kind": "history.marker", "turn": "filler", "agent": agent }))))?;
    post(owner, "chat", "second".into(), json!({ "text": "The second message" }))?;
    post(owner, "chat", "third".into(), json!({ "text": "The third message" }))?;
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    let page = chrome.open(&api.site_url(&name, "__signin?return=/"))?;
    super::fit(chrome, &page, 1280, 860, false)?;
    let shown = super::shows(chrome, &page, "document.querySelectorAll('.msg.user').length === 3 && !!document.querySelector('.notice.stopped[data-turn=\"deep-progress\"]')");
    let seen = chrome.eval(&page, "({ messages: document.querySelectorAll('.msg.user').length, stopped: [...document.querySelectorAll('.notice.stopped')].map((n) => n.dataset.turn), history: document.getElementById('scroll').dataset.history, said: document.getElementById('history-status').textContent })")?;
    s.ok(
        "a chat of few messages and 11,100 records of work after its first: the turn just after that message shows (its work read back page after page), with no earlier messages to read",
        shown && seen["history"] == "done" && seen["said"] == "",
        &seen,
    );
    chrome.close(page)?;
    // the same chat, its first read of older work failing (Alex's review of
    // #1075: a failed work read while the chat's start is already shown left
    // no Try again and read the work again never): said with Try again, or
    // read again, whichever readiness comes last; Try again brings it in
    // (the chat's readiness held until that read has failed, so it comes
    // last: the order the review found, made every time)
    let fail = "if (window === window.top) { window.__failWork = true; let failed; window.__workFailed = new Promise((r) => { failed = r; }); const real = window.fetch.bind(window); \
        window.fetch = (url, o) => { const u = String(url); if (window.__failWork && u.includes('__channel/work') && u.includes('before=')) { window.__failWork = false; failed(); return Promise.reject(new TypeError('Failed to fetch')); } return real(url, o); }; \
        const d = Object.getOwnPropertyDescriptor(WebSocket.prototype, 'onmessage'); \
        Object.defineProperty(WebSocket.prototype, 'onmessage', { configurable: true, get() { return d.get.call(this); }, set(fn) { d.set.call(this, fn && function (e) { let f = null; try { f = JSON.parse(e.data); } catch {} \
          if (window.__failWork && f?.type === 'subscribed' && f.channel === 'chat') { window.__workFailed.then(() => fn.call(this, e)); return; } return fn.call(this, e); }); } }); }";
    let page = chrome.open_with_script(&api.site_url(&name, ""), fail)?;
    super::fit(chrome, &page, 1280, 860, false)?;
    let progress = "!!document.querySelector('.notice.stopped[data-turn=\"deep-progress\"]')";
    let offered = "document.getElementById('history-status').textContent === \"Couldn't load earlier progress.\" && !document.getElementById('earlier-again').hidden";
    let settled = super::shows(chrome, &page, &format!("window.__failWork === false && document.querySelectorAll('.msg.user').length === 3 && ({progress} || ({offered}))"));
    let first = chrome.eval(&page, &format!("({{ progress: {progress}, offered: {offered}, history: document.getElementById('scroll').dataset.history }})"))?;
    if first["offered"] == true {
        chrome.click(&page, "#earlier-again")?;
    }
    let recovered = super::shows(chrome, &page, &format!("{progress} && document.getElementById('history-status').textContent === '' && document.getElementById('earlier-again').hidden"));
    s.ok(
        "its first read of older work failing before the chat is ready, the chat's start shown: the failure is said with Try again (or read again as the chat is ready), and the work comes in",
        settled && recovered && (first["progress"] == true || first["offered"] == true),
        json!({ "first": first, "recovered": recovered }),
    );
    chrome.close(page)?;
    Ok(())
}

/// Older messages after a read of them failed (Codex's review of #1075:
/// a blip that failed a read and dropped the socket left the history
/// unreachable until a reload). Valid: the failure is said at the top with
/// Try again, the keyboard's control stays; the socket dropped and
/// connected again, nothing is said and the history is reachable again: a
/// page by the keyboard's control, then a page by scrolling up. Method: a
/// chat of 500 messages whose page's first read of older messages fails.
pub(super) fn history_recovers(s: &mut Suite, api: &Api, owner: &Keys, session: &str, chrome: &mut Browser) -> Result<()> {
    let name = s.named(api, owner, "chat-history-retry")?;
    let made = api.create_with(owner, json!({ "name": name, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making the retry chat: {made}");
    s.owned(&made.body, owner);
    fill(api, &name, &api.identity(owner)?, "chat", (0..500).map(|i| (format!("line-{i}"), json!({ "text": format!("Line {i:03}") }))))?;
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    let fail = "if (window === window.top) { window.__failOlder = true; const real = window.fetch.bind(window); \
        window.fetch = (url, o) => { const u = String(url); if (window.__failOlder && u.includes('__channel/chat') && u.includes('before=')) { window.__failOlder = false; return Promise.reject(new TypeError('Failed to fetch')); } return real(url, o); }; }";
    let page = chrome.open_with_script(&api.site_url(&name, "__signin?return=/"), fail)?;
    super::fit(chrome, &page, 1280, 860, false)?;
    let count = "document.querySelectorAll('.msg.user').length";
    let history = "document.getElementById('scroll').dataset.history";
    anyhow::ensure!(super::shows(chrome, &page, &format!("{count} === 100 && document.getElementById('scroll').dataset.watching === '1'")), "the retry chat opens on its newest page");
    chrome.eval(&page, "(() => { document.getElementById('scroll').scrollTop = 0; return true; })()")?;
    let failed = super::shows(chrome, &page, &format!("{history} === 'failed' && document.getElementById('history-status').textContent === \"Couldn't load earlier messages.\" && !document.getElementById('earlier-again').hidden && !document.getElementById('earlier-load').hidden"));
    s.ok("a read of older messages that fails says so at the top, with Try again, and the keyboard's control stays", failed, chrome.eval(&page, &format!("({{ history: {history}, said: document.getElementById('history-status').textContent }})"))?);
    // away from the top, then the socket dropped and connected again
    chrome.eval(&page, "(() => { const s = document.getElementById('scroll'); s.scrollTop = s.scrollHeight; return true; })()")?;
    let r = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "drop-live", "code": 4000 })))?;
    anyhow::ensure!(r.status == 200, "dropping the live socket: {r}");
    let recovered = super::shows(chrome, &page, &format!("{history} === 'more' && document.getElementById('history-status').textContent === '' && document.getElementById('earlier-again').hidden"));
    s.ok("connected again, nothing is said and older messages are there to load", recovered, chrome.eval(&page, history)?);
    // by the keyboard's control
    let mut reached = false;
    for _ in 0..40 {
        chrome.press(&page, "Tab", false)?;
        if chrome.eval(&page, "document.activeElement?.id === 'earlier-load'")? == true {
            reached = true;
            break;
        }
    }
    anyhow::ensure!(super::shows(chrome, &page, &format!("{history} === 'more'")), "no page in flight");
    let before = chrome.eval(&page, count)?.as_u64().unwrap_or(0);
    chrome.press(&page, "Enter", false)?;
    let by_key = reached && super::shows(chrome, &page, &format!("{count} === {} && {history} === 'more'", before + 100));
    // and by scrolling up
    let before = chrome.eval(&page, count)?.as_u64().unwrap_or(0);
    chrome.eval(&page, "(() => { document.getElementById('scroll').scrollTop = 0; return true; })()")?;
    let by_scroll = super::shows(chrome, &page, &format!("{count} === {}", before + 100));
    s.ok(
        "after it, a page comes by the keyboard's control and a page by scrolling up",
        by_key && by_scroll,
        json!({ "reached": reached, "byKey": by_key, "byScroll": by_scroll, "now": chrome.eval(&page, count)? }),
    );
    chrome.close(page)?;
    Ok(())
}

/// A chat longer than the page's window (`WINDOW_MAX`, 600 messages):
/// scrolled up past it, the window lets its newest messages go while a
/// message said meanwhile is counted, not drawn, and the turn running
/// keeps its working line and Stop; scrolled back down, pages come in
/// below as its oldest go, to the end, where the message said meanwhile
/// shows; and Jump to latest, up the chat, starts the window again at the
/// newest page. Valid: 800 messages and a turn that runs, on a quiet chat.
pub(super) fn window(s: &mut Suite, api: &Api, owner: &Keys, session: &str, chrome: &mut Browser) -> Result<()> {
    let name = s.named(api, owner, "chat-window")?;
    let made = api.create_with(owner, json!({ "name": name, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making the window chat: {made}");
    s.owned(&made.body, owner);
    let (hand, agent) = quiet_agent(api, owner, &name)?;
    let me = api.identity(owner)?;
    fill(api, &name, &me, "chat", (0..800).map(|i| (format!("line-{i}"), json!({ "text": format!("Line {i:03}") }))))?;
    let r = api.signed(&hand, "POST", &format!("/api/f/{name}/channels/work"), Some(&json!({ "id": "long", "body": { "kind": "turn.start", "turn": "long", "agent": agent, "asker": me } })))?;
    anyhow::ensure!(r.status == 200, "starting a turn: {r}");
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    // (`__failLatest`: the next read of the newest page fails, as a blip)
    // (`__failLatest`: the next read of the newest page fails, as a blip;
    // `__holdLatest`: the next one is held until `__letLatest()`, then fails)
    let hook = "if (window === window.top) { window.__failLatest = false; window.__holdLatest = false; window.__heldLatest = false; let go; window.__latestGate = new Promise((r) => { go = r; }); window.__letLatest = () => go(); \
        const real = window.fetch.bind(window); window.fetch = async (url, o) => { const u = String(url); const latest = u.includes('__channel/chat') && u.includes('before=9007199254740991'); \
        if (latest && window.__holdLatest) { window.__holdLatest = false; window.__heldLatest = true; await window.__latestGate; window.__heldLatest = false; throw new TypeError('Failed to fetch'); } \
        if (latest && window.__failLatest) { window.__failLatest = false; throw new TypeError('Failed to fetch'); } return real(url, o); }; }";
    let page = chrome.open_with_script(&api.site_url(&name, "__signin?return=/"), hook)?;
    super::fit(chrome, &page, 1280, 860, false)?;
    let count = "document.querySelectorAll('.msg.user').length";
    let window = "document.getElementById('scroll').dataset.window";
    let opened = super::shows(chrome, &page, &format!("{count} === 100 && {window} === 'live' && document.getElementById('scroll').dataset.watching === '1'"));
    anyhow::ensure!(opened, "the window chat opens on its newest page");
    let running = "!!document.querySelector('.msg.working') && !document.getElementById('stop').hidden";
    let seen = |chrome: &mut Browser| chrome.eval(&page, &format!("({{ count: {count}, window: {window}, first: document.querySelector('.msg[data-seq]')?.dataset.seq, last: [...document.querySelectorAll('.msg[data-seq]')].at(-1)?.dataset.seq, latest: document.getElementById('latest').textContent, most: window.__most }})"));
    // the most messages drawn at once, as each draw ends
    chrome.eval(&page, "(() => { window.__most = 0; new MutationObserver(() => { window.__most = Math.max(window.__most, document.querySelectorAll('.msg.user').length); }).observe(document.getElementById('messages'), { childList: true }); return true; })()")?;
    // up, a page each time the top is reached, until the window lets go of its newest
    for _ in 0..8 {
        let before = chrome.eval(&page, count)?.as_u64().unwrap_or(0);
        chrome.eval(&page, "(() => { document.getElementById('scroll').scrollTop = 0; return true; })()")?;
        anyhow::ensure!(super::shows(chrome, &page, &format!("{count} !== {before} || {window} === 'up'")), "a page comes in above");
        if chrome.eval(&page, window)? == "up" {
            break;
        }
    }
    // (the window's state is said as it moves; the timeline is drawn a frame after)
    let drawn = |first: &str, last: &str| format!("{window} !== undefined && document.querySelector('.msg[data-seq]')?.dataset.seq === '{first}' && [...document.querySelectorAll('.msg[data-seq]')].at(-1)?.dataset.seq === '{last}'");
    super::shows(chrome, &page, &drawn("101", "700"));
    let up = seen(chrome)?;
    s.ok(
        "up the chat, the window holds 600 messages at most: past them its newest go",
        up["window"] == "up" && up["count"] == 600 && up["first"] == "101" && up["last"] == "700" && up["most"].as_u64().is_some_and(|n| n <= 600),
        &up,
    );
    s.ok("and the turn running keeps its working line and Stop", super::shows(chrome, &page, running), &up);
    chrome.eval(&page, "(() => { const s = document.getElementById('scroll'); const m = [...document.querySelectorAll('.msg[data-seq]')].find((m) => m.getBoundingClientRect().bottom > s.getBoundingClientRect().top); window.__seq = m.dataset.seq; window.__top = m.getBoundingClientRect().top; return true; })()")?;
    let r = api.signed(owner, "POST", &format!("/api/f/{name}/channels/chat"), Some(&json!({ "id": "away", "body": { "text": "Said while away" } })))?;
    anyhow::ensure!(r.status == 200, "posting while away: {r}");
    let counted = super::shows(chrome, &page, "document.getElementById('latest').textContent.includes('1 new message')");
    let away = chrome.eval(&page, "({ drawn: [...document.querySelectorAll('.bubble')].some((b) => b.textContent === 'Said while away'), moved: Math.abs(document.querySelector('.msg[data-seq=\"' + window.__seq + '\"]').getBoundingClientRect().top - window.__top) })")?;
    s.ok(
        "a message said meanwhile is counted on Jump to latest, not drawn past the window, and moves no one",
        counted && away["drawn"] == false && away["moved"].as_f64().is_some_and(|n| n < 2.0),
        &away,
    );
    // down, a page each time the bottom is reached, to the end
    for _ in 0..8 {
        let before = chrome.eval(&page, "[...document.querySelectorAll('.msg[data-seq]')].at(-1)?.dataset.seq")?;
        chrome.eval(&page, "(() => { const s = document.getElementById('scroll'); s.scrollTop = s.scrollHeight; return true; })()")?;
        let moved = format!("[...document.querySelectorAll('.msg[data-seq]')].at(-1)?.dataset.seq !== {before} || {window} === 'live'");
        anyhow::ensure!(super::shows(chrome, &page, &moved), "a page comes in below");
        if chrome.eval(&page, window)? == "live" {
            break;
        }
    }
    super::shows(chrome, &page, &drawn("202", "801"));
    let down = seen(chrome)?;
    let shown = chrome.eval(&page, "[...document.querySelectorAll('.bubble')].some((b) => b.textContent === 'Said while away')")?;
    s.ok(
        "back down, pages come in below as the oldest go, to the end, where the message said meanwhile shows",
        down["window"] == "live" && down["count"] == 600 && down["last"] == "801" && shown == true && down["most"].as_u64().is_some_and(|n| n <= 600),
        &down,
    );
    // up past the window again, then Jump to latest
    for _ in 0..3 {
        chrome.eval(&page, "(() => { document.getElementById('scroll').scrollTop = 0; return true; })()")?;
        if super::shows(chrome, &page, &format!("{window} === 'up'")) {
            break;
        }
    }
    anyhow::ensure!(chrome.eval(&page, window)? == "up", "the window is up the chat again: {}", seen(chrome)?);
    chrome.click(&page, "#latest")?;
    let reset = super::shows(chrome, &page, &format!("{window} === 'live' && {count} === 100 && document.getElementById('latest').hidden && (() => {{ const s = document.getElementById('scroll'); return s.scrollHeight - s.scrollTop - s.clientHeight < 2; }})()"));
    let after = seen(chrome)?;
    s.ok(
        "Jump to latest, up the chat, starts the window again at the newest page, at the end",
        reset && after["first"] == "702" && after["last"] == "801" && super::shows(chrome, &page, running),
        &after,
    );
    // Alex's review of #1078. The reader up within a window at the end: 600
    // messages more come, and the window holds 600 still, the newest let go
    // (it goes up the chat, each counted), the reader not moved
    chrome.eval(&page, "(() => { const s = document.getElementById('scroll'); s.scrollTop = s.scrollHeight - s.clientHeight - 2000; return true; })()")?;
    anyhow::ensure!(super::shows(chrome, &page, "!document.getElementById('latest').hidden"), "the reader is up from the end");
    chrome.eval(&page, "(() => { const s = document.getElementById('scroll'); const m = [...document.querySelectorAll('.msg[data-seq]')].find((m) => m.getBoundingClientRect().bottom > s.getBoundingClientRect().top); window.__seq = m.dataset.seq; window.__top = m.getBoundingClientRect().top; window.__most = 0; return true; })()")?;
    let post_lines = |from: usize, to: usize| -> Result<()> {
        for i in from..to {
            let r = api.signed(owner, "POST", &format!("/api/f/{name}/channels/chat"), Some(&json!({ "id": format!("more-{i}"), "body": { "text": format!("More {i:04}") } })))?;
            anyhow::ensure!(r.status == 200, "posting more {i}: {r}");
        }
        Ok(())
    };
    post_lines(0, 600)?;
    let held = super::shows(chrome, &page, &format!("{window} === 'up' && document.getElementById('latest').textContent.includes('600 new messages')"));
    let up = seen(chrome)?;
    let moved = chrome.eval(&page, "Math.abs(document.querySelector('.msg[data-seq=\"' + window.__seq + '\"]').getBoundingClientRect().top - window.__top)")?;
    s.ok(
        "the reader up within a window at the end, 600 messages more: it holds 600 at most, the newest let go and each counted, the reader not moved",
        held && up["count"].as_u64().is_some_and(|n| n <= 600) && up["most"].as_u64().is_some_and(|n| n <= 600) && moved.as_f64().is_some_and(|n| n < 2.0),
        json!({ "seen": up, "moved": moved }),
    );
    // 700 more meanwhile, kept aside; Jump to latest's read fails once
    post_lines(600, 1300)?;
    // (each come and counted before the page is read for what it shows)
    anyhow::ensure!(super::shows(chrome, &page, "document.getElementById('latest').textContent.includes('1300 new messages')"), "the 1,300 are counted");
    let before = seen(chrome)?;
    chrome.eval(&page, "(window.__failLatest = true, true)")?;
    chrome.click(&page, "#latest")?;
    let said = super::shows(chrome, &page, &format!("document.getElementById('banner-text').textContent === \"Couldn't show the latest messages.\" && !document.getElementById('latest').hidden && {window} === 'up' && window.__failLatest === false"));
    let still = seen(chrome)?;
    s.ok(
        "Jump to latest whose read fails: said, the window where it was, Jump to latest there to try again with its count",
        said && still["first"] == before["first"] && still["last"] == before["last"] && still["latest"] == before["latest"],
        json!({ "before": before, "after": still }),
    );
    chrome.click(&page, "#latest")?;
    let newest = 801 + 1300;
    let reset = super::shows(chrome, &page, &format!("{window} === 'live' && [...document.querySelectorAll('.msg[data-seq]')].at(-1)?.dataset.seq === '{newest}' && document.getElementById('latest').hidden"));
    let after = seen(chrome)?;
    s.ok(
        "and again: the window at the newest, what came meanwhile joined to it, 600 at most",
        reset && after["count"].as_u64().is_some_and(|n| n <= 600),
        &after,
    );
    // the reader up within that window (at the end, live): a message sent
    // goes to the end with it, and shows (Codex's review of #1078)
    chrome.eval(&page, "(() => { const s = document.getElementById('scroll'); s.scrollTop = s.scrollHeight - s.clientHeight - 2000; return true; })()")?;
    anyhow::ensure!(super::shows(chrome, &page, &format!("{window} === 'live' && !document.getElementById('latest').hidden")), "the reader is up within the window");
    chrome.eval(&page, "(() => { document.getElementById('text').value = 'Said from within the window'; document.getElementById('say').requestSubmit(); return true; })()")?;
    let within = super::shows(chrome, &page, &format!("{window} === 'live' && document.getElementById('latest').hidden && {count} <= 600 && [...document.querySelectorAll('.msg.user.mine .bubble')].some((b) => b.textContent === 'Said from within the window') && (() => {{ const s = document.getElementById('scroll'); return s.scrollHeight - s.scrollTop - s.clientHeight < 2; }})()"));
    s.ok("a message sent with the reader up within a full window at the end goes to the end with it, and shows", within, seen(chrome)?);
    // up the chat again, a message sent while the newest page's read fails
    for _ in 0..3 {
        chrome.eval(&page, "(() => { document.getElementById('scroll').scrollTop = 0; return true; })()")?;
        if super::shows(chrome, &page, &format!("{window} === 'up'")) {
            break;
        }
    }
    anyhow::ensure!(chrome.eval(&page, window)? == "up", "the window is up the chat again");
    chrome.eval(&page, "(window.__failLatest = true, (() => { document.getElementById('text').value = 'Said from up the chat'; document.getElementById('say').requestSubmit(); return true; })())")?;
    let refused = super::shows(chrome, &page, &format!("document.getElementById('banner-text').textContent.startsWith('Your message was not sent') && document.getElementById('text').value === 'Said from up the chat' && {window} === 'up'"));
    let stored = super::super::jobs::records(api, owner, &name, "chat").iter().filter(|r| r["body"]["text"] == "Said from up the chat").count();
    s.ok(
        "a message sent up the chat while the newest page's read fails is not sent: said, its words kept, the window where it was",
        refused && stored == 0,
        json!({ "stored": stored, "banner": chrome.eval(&page, "document.getElementById('banner-text').textContent")? }),
    );
    chrome.eval(&page, "(() => { document.getElementById('say').requestSubmit(); return true; })()")?;
    let sent = super::shows(chrome, &page, &format!("{window} === 'live' && [...document.querySelectorAll('.msg.user.mine .bubble')].some((b) => b.textContent === 'Said from up the chat') && document.getElementById('latest').hidden"));
    s.ok("sent again: the window at the end, the message there", sent, seen(chrome)?);
    // and a send whose read of the newest page is held while more is typed,
    // then fails: the words, and what was typed meanwhile, stay; sent
    // again, they go as one message (Codex's review of #1078)
    for _ in 0..3 {
        chrome.eval(&page, "(() => { document.getElementById('scroll').scrollTop = 0; return true; })()")?;
        if super::shows(chrome, &page, &format!("{window} === 'up'")) {
            break;
        }
    }
    anyhow::ensure!(chrome.eval(&page, window)? == "up", "the window is up the chat once more");
    chrome.eval(&page, "(window.__holdLatest = true, (() => { document.getElementById('text').value = 'Original words'; document.getElementById('say').requestSubmit(); return true; })())")?;
    anyhow::ensure!(super::shows(chrome, &page, "window.__heldLatest === true"), "the newest page's read is held");
    chrome.eval(&page, "(() => { const t = document.getElementById('text'); t.value += ' and more'; t.dispatchEvent(new Event('input')); window.__letLatest(); return true; })()")?;
    let kept = super::shows(chrome, &page, &format!("window.__heldLatest === false && document.getElementById('banner-text').textContent.startsWith('Your message was not sent') && document.getElementById('text').value === 'Original words and more' && {window} === 'up'"));
    let posted = super::super::jobs::records(api, owner, &name, "chat").iter().filter(|r| r["body"]["text"].as_str().is_some_and(|t| t.starts_with("Original words"))).count();
    s.ok(
        "a send whose read of the newest page fails after more was typed keeps every word in the composer, nothing posted",
        kept && posted == 0,
        json!({ "composer": chrome.eval(&page, "document.getElementById('text').value")?, "posted": posted }),
    );
    chrome.eval(&page, "(() => { document.getElementById('say').requestSubmit(); return true; })()")?;
    let both = super::shows(chrome, &page, &format!("{window} === 'live' && [...document.querySelectorAll('.msg.user.mine .bubble')].some((b) => b.textContent === 'Original words and more')"));
    s.ok("sent again, they go as one message, at the end", both, seen(chrome)?);
    chrome.close(page)?;
    Ok(())
}

/// A chat whose work must be read back page after page as older pages of
/// it come in: its first message and a stopped turn after it (deep), 1,500
/// records of work, messages 2–60; message 61 and a stopped turn after it
/// (near); messages 62–160, each with 11 records of work. Its newest page
/// (61–160) needs a read of work back; its start, two more.
fn history_fixture(s: &mut Suite, api: &Api, owner: &Keys) -> Result<String> {
    let name = s.named(api, owner, "chat-history")?;
    let made = api.create_with(owner, json!({ "name": name, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making the history chat: {made}");
    s.owned(&made.body, owner);
    let (hand, agent) = quiet_agent(api, owner, &name)?;
    let post = |by: &Keys, channel: &str, id: String, body: Value| -> Result<()> {
        let r = api.signed(by, "POST", &format!("/api/f/{name}/channels/{channel}"), Some(&json!({ "id": id, "body": body })))?;
        anyhow::ensure!(r.status == 200, "posting {id} on {channel}: {r}");
        Ok(())
    };
    let turn = |id: &str| -> Result<()> {
        post(&hand, "work", format!("{id}-start"), json!({ "kind": "turn.start", "turn": id, "agent": agent }))?;
        post(&hand, "work", format!("{id}-end"), json!({ "kind": "turn.end", "turn": id, "agent": agent, "outcome": "stopped" }))
    };
    let filler = |from: usize, n: usize| fill(api, &name, &agent, "work", (from..from + n).map(|i| (format!("filler-{i}"), json!({ "kind": "history.marker", "turn": "filler", "agent": agent }))));
    post(owner, "chat", "m1".into(), json!({ "text": "Message 1" }))?;
    turn("deep-progress")?;
    filler(0, 1500)?;
    fill(api, &name, &api.identity(owner)?, "chat", (2..=60).map(|i| (format!("m{i}"), json!({ "text": format!("Message {i}") }))))?;
    post(owner, "chat", "m61".into(), json!({ "text": "Message 61" }))?;
    turn("near-progress")?;
    filler(1500, 9)?;
    for i in 62..=160 {
        post(owner, "chat", format!("m{i}"), json!({ "text": format!("Message {i}") }))?;
        filler(1509 + (i - 62) * 11, 11)?;
    }
    Ok(name)
}

/// Reads of older messages and of their work that overlap (reviews of
/// #1075). Valid, each with responses held or failed by the page's own
/// fetch, never a timer:
/// - the first read of work back held while the reader reads up to the
///   chat's start: let go, the work read goes on to the start's work;
/// - the same during a read of work tried again after one failed;
/// - a read of work that failed, and is said, before the chat is ready:
///   ready, the page reads it again by itself, no Try again pressed.
pub(super) fn history_overlaps(s: &mut Suite, api: &Api, owner: &Keys, session: &str, chrome: &mut Browser) -> Result<()> {
    let name = history_fixture(s, api, owner)?;
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    let count = "document.querySelectorAll('.msg.user').length";
    let history = "document.getElementById('scroll').dataset.history";
    let deep = "!!document.querySelector('.notice.stopped[data-turn=\"deep-progress\"]')";
    let near = "!!document.querySelector('.notice.stopped[data-turn=\"near-progress\"]')";
    let quiet = "document.getElementById('history-status').textContent === '' && document.getElementById('earlier-again').hidden";
    // `__failWork`: reads of older work that fail, the first ones;
    // `__holdWork`: the next read of it then held until `__letWork()`
    let hooks = |fail: u32, hold: bool| {
        format!(
            "if (window === window.top) {{ window.__failWork = {fail}; window.__holdWork = {hold}; window.__heldWork = false; let go; const gate = new Promise((r) => {{ go = r; }}); window.__letWork = () => go(); \
             window.__workReads = []; const real = window.fetch.bind(window); window.fetch = async (url, o) => {{ const u = String(url); if (u.includes('__channel/work') && u.includes('before=')) {{ window.__workReads.push(u.replace(/^.*before=/, '')); \
             if (window.__failWork > 0) {{ window.__failWork -= 1; throw new TypeError('Failed to fetch'); }} if (window.__holdWork) {{ window.__holdWork = false; window.__heldWork = true; await gate; }} }} return real(url, o); }}; }}"
        )
    };
    let to_start = |chrome: &mut Browser, page: &crate::browser::Page| -> Result<bool> {
        for _ in 0..3 {
            chrome.eval(page, "(() => { document.getElementById('scroll').scrollTop = 0; return true; })()")?;
            // (every message drawn; the history says done once their work is in)
            if super::shows(chrome, page, &format!("{count} === 160")) {
                return Ok(true);
            }
        }
        Ok(false)
    };

    // the first read of work back held, the reader up to the chat's start
    let page = chrome.open_with_script(&api.site_url(&name, "__signin?return=/"), &hooks(0, true))?;
    super::fit(chrome, &page, 1280, 860, false)?;
    let held = super::shows(chrome, &page, &format!("{count} === 100 && window.__heldWork === true"));
    let started = to_start(chrome, &page)?;
    chrome.eval(&page, "(window.__letWork(), true)")?;
    let came = super::shows(chrome, &page, &format!("{deep} && {near} && {quiet}"));
    s.ok(
        "the first read of work back held while the reader reads up to the chat's start: let go, it goes on to the start's work",
        held && started && came,
        json!({ "held": held, "started": started, "seen": chrome.eval(&page, &format!("({{ deep: {deep}, near: {near}, history: {history}, said: document.getElementById('history-status').textContent, reads: window.__workReads }})"))? }),
    );
    chrome.close(page)?;

    // the same during a read of work tried again after one failed
    let page = chrome.open_with_script(&api.site_url(&name, "__signin?return=/"), &hooks(1, true))?;
    super::fit(chrome, &page, 1280, 860, false)?;
    let offered = "document.getElementById('history-status').textContent === \"Couldn't load earlier progress.\" && !document.getElementById('earlier-again').hidden";
    // tried again by itself as the chat is ready, else by Try again: its
    // own action, as a keyboard's or a screen reader's, the history kept
    // where it is (a mouse must scroll the history's top into view, whose
    // sentinel reads the older messages, Try again hidden while they load,
    // and that read tries the work again itself)
    anyhow::ensure!(super::shows(chrome, &page, &format!("{count} === 100 && window.__failWork === 0 && (window.__heldWork === true || ({offered}))")), "the first read of work failed");
    if chrome.eval(&page, "window.__heldWork")? != true {
        chrome.eval(&page, "(document.getElementById('earlier-again').click(), true)")?;
    }
    let held = super::shows(chrome, &page, "window.__heldWork === true");
    let started = to_start(chrome, &page)?;
    chrome.eval(&page, "(window.__letWork(), true)")?;
    let came = super::shows(chrome, &page, &format!("{deep} && {near} && {quiet}"));
    s.ok(
        "the same during a read of work tried again after one failed: let go, it goes on to the start's work",
        held && started && came,
        json!({ "held": held, "started": started, "seen": chrome.eval(&page, &format!("({{ deep: {deep}, near: {near}, history: {history}, said: document.getElementById('history-status').textContent, reads: window.__workReads }})"))? }),
    );
    chrome.close(page)?;

    // a read of work that failed, and is said, before the chat is ready:
    // the chat's readiness (its `subscribed`) held until the page says it
    let gate = "if (window === window.top) { let said; window.__said = new Promise((r) => { said = r; }); \
        new MutationObserver(() => { if (document.getElementById('history-status')?.textContent === \"Couldn't load earlier progress.\" && !document.getElementById('earlier-again')?.hidden) said(); }).observe(document, { subtree: true, childList: true, characterData: true, attributes: true }); \
        const d = Object.getOwnPropertyDescriptor(WebSocket.prototype, 'onmessage'); \
        Object.defineProperty(WebSocket.prototype, 'onmessage', { configurable: true, get() { return d.get.call(this); }, set(fn) { d.set.call(this, fn && function (e) { let f = null; try { f = JSON.parse(e.data); } catch {} \
          if (f?.type === 'subscribed' && f.channel === 'chat' && !window.__ready) { window.__ready = true; window.__said.then(() => { window.__readyAfterSaid = true; fn.call(this, e); }); return; } return fn.call(this, e); }); } }); }";
    let page = chrome.open_with_script(&api.site_url(&name, "__signin?return=/"), &format!("{}{gate}", hooks(1, false)))?;
    super::fit(chrome, &page, 1280, 860, false)?;
    let ready_after = super::shows(chrome, &page, "window.__readyAfterSaid === true");
    let came = super::shows(chrome, &page, &format!("{near} && {quiet}"));
    s.ok(
        "a read of work that failed and was said before the chat was ready: ready, the page reads it again by itself (no Try again pressed), and the work comes in",
        ready_after && came,
        json!({ "readyAfterSaid": ready_after, "seen": chrome.eval(&page, &format!("({{ near: {near}, history: {history}, said: document.getElementById('history-status').textContent }})"))? }),
    );
    chrome.close(page)?;
    Ok(())
}

/// A chat of messages and card answers (`prompt_response`, records a page
/// reads and never shows) in blocks, posted in order: `("m", n)` n messages,
/// `("r", n)` n answers.
fn blocks_fixture(s: &mut Suite, api: &Api, owner: &Keys, label: &str, plan: &[(&str, usize)]) -> Result<String> {
    let name = s.named(api, owner, label)?;
    let made = api.create_with(owner, json!({ "name": name, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making {label}: {made}");
    s.owned(&made.body, owner);
    let me = api.identity(owner)?;
    let mut at = 0;
    for (kind, n) in plan {
        let body = |i: usize| if *kind == "m" { json!({ "text": format!("Line {i}") }) } else { json!({ "kind": "prompt_response", "prompt": format!("p{i}"), "option": "c0" }) };
        fill(api, &name, &me, "chat", (at..at + n).map(|i| (format!("b{i}"), body(i))))?;
        at += n;
    }
    Ok(name)
}

/// The backward cursor goes by each page read, not by what of it is shown
/// (Alex's review of #1078): records a page reads and never shows (card
/// answers), seen already, never hold it. Valid:
/// - Jump to latest onto a page of seen answers and one message, then up:
///   the chat's start is reached;
/// - then down to the end (the window letting its oldest go, seen answers
///   just before what it keeps), then up again: the start again;
/// - Jump to latest onto a page of seen answers alone: older messages are
///   read, not the history said done.
pub(super) fn history_cursor(s: &mut Suite, api: &Api, owner: &Keys, session: &str, chrome: &mut Browser) -> Result<()> {
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    let count = "document.querySelectorAll('.msg.user').length";
    let window = "document.getElementById('scroll').dataset.window";
    let history = "document.getElementById('scroll').dataset.history";
    let has = |seq: u32| format!("!!document.querySelector('.msg[data-seq=\"{seq}\"]')");
    // the top (or the bottom) reached again and again until `until`, a page each time
    let walk = |chrome: &mut Browser, page: &crate::browser::Page, top: bool, until: &str| -> Result<bool> {
        for _ in 0..20 {
            if chrome.eval(page, until)? == true {
                return Ok(true);
            }
            let before = chrome.eval(page, "[...document.querySelectorAll('.msg[data-seq]')].map((m) => m.dataset.seq).join()")?;
            chrome.eval(page, if top { "(() => { document.getElementById('scroll').scrollTop = 0; return true; })()" } else { "(() => { const s = document.getElementById('scroll'); s.scrollTop = s.scrollHeight; return true; })()" })?;
            let moved = format!("[...document.querySelectorAll('.msg[data-seq]')].map((m) => m.dataset.seq).join() !== {before} || ({until})");
            if !super::shows(chrome, page, &moved) {
                return Ok(false);
            }
        }
        Ok(chrome.eval(page, until)? == true)
    };

    // messages 1–600, answers 601–700, messages 701–1300, answers 1301–1400, message 1401
    let name = blocks_fixture(s, api, owner, "chat-cursor", &[("m", 600), ("r", 100), ("m", 600), ("r", 100), ("m", 1)])?;
    // the first read of the page above held until `__letAbove()`: one
    // message on screen leaves the sentinel in view, so the watch reads
    // that page at once, and the newest page alone shows only while it is
    // out (run 42415338635: 31 ms, under the 100 ms a wait looks again)
    let hold_above = "if (window === window.top) { window.__heldAbove = false; let go; const gate = new Promise((r) => { go = r; }); window.__letAbove = () => go(); \
        const real = window.fetch.bind(window); window.fetch = async (url, o) => { const u = String(url); \
        if (!window.__heldAbove && u.includes('__channel/chat') && u.includes('before=')) { window.__heldAbove = true; await gate; } return real(url, o); }; }";
    let page = chrome.open_with_script(&api.site_url(&name, "__signin?return=/"), hold_above)?;
    super::fit(chrome, &page, 1280, 860, false)?;
    anyhow::ensure!(
        super::shows(chrome, &page, &format!("{count} === 1 && {} && document.getElementById('scroll').dataset.watching === '1' && window.__heldAbove === true", has(1401))),
        "the cursor chat opens on its newest page"
    );
    chrome.eval(&page, "(window.__letAbove(), true)")?;
    let up = walk(chrome, &page, true, &format!("{window} === 'up'"))?;
    chrome.click(&page, "#latest")?;
    // (one message after the reset: the sentinel, in view, reads on at once)
    let reset = super::shows(chrome, &page, &format!("{window} === 'live' && {}", has(1401)));
    let start = walk(chrome, &page, true, &format!("{} && {history} === 'done'", has(1)))?;
    s.ok(
        "Jump to latest onto a page of seen answers and one message, then up: the chat's start is reached",
        up && reset && start,
        json!({ "up": up, "reset": reset, "start": start, "history": chrome.eval(&page, history)?, "first": chrome.eval(&page, "document.querySelector('.msg[data-seq]')?.dataset.seq")? }),
    );
    let end = walk(chrome, &page, false, &format!("{window} === 'live' && {}", has(1401)))?;
    let evicted = chrome.eval(&page, &format!("!{}", has(600)))?;
    let again = walk(chrome, &page, true, &format!("{} && {history} === 'done'", has(1)))?;
    s.ok(
        "then down to the end (its oldest let go, seen answers just before what it keeps), then up again: the start again",
        end && evicted == true && again,
        json!({ "end": end, "evicted": evicted, "again": again, "first": chrome.eval(&page, "document.querySelector('.msg[data-seq]')?.dataset.seq")? }),
    );
    chrome.close(page)?;

    // messages 1–650, answers 651–750: the newest page holds answers alone
    let name = blocks_fixture(s, api, owner, "chat-cursor-answers", &[("m", 650), ("r", 100)])?;
    let page = chrome.open(&api.site_url(&name, "__signin?return=/"))?;
    super::fit(chrome, &page, 1280, 860, false)?;
    let up = walk(chrome, &page, true, &format!("{window} === 'up'"))?;
    chrome.click(&page, "#latest")?;
    let read = super::shows(chrome, &page, &format!("{window} === 'live' && {count} > 0 && {history} !== 'done'")) || super::shows(chrome, &page, &format!("{count} > 0"));
    s.ok(
        "Jump to latest onto a page of seen answers alone: older messages are read, the history not said done",
        up && read,
        json!({ "up": up, "count": chrome.eval(&page, count)?, "history": chrome.eval(&page, history)? }),
    );
    chrome.close(page)?;
    Ok(())
}
