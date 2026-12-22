import { icon } from "./icons.js";
import { active, createRestartFollow, FAILED, READ_FAILED } from "./restart-follow.js";
export const PHASE = { asleep: "Asleep", starting: "Starting", awake: "Awake", sleeping: "Going to sleep", wont_wake: "Won't start" };
// Settings' State: its phase, but a restart's save is Saving, not Going to
// sleep (Paul on #1053), while a restart this page asked for is followed
// (`restarting`: restart-follow.js's `active`, never a failure kept on
// screen); any other sleep, or one asked elsewhere, is going to sleep
export function stateSaid(c, restarting) {
  return c.phase === "sleeping" && restarting ? "Saving" : PHASE[c.phase] ?? c.phase;
}

// A notice's countdown (`until`, FIN-458) in words at `now`: the server's
// words, then how long until its time, in whole minutes up; the last
// minute, under a minute.
export function untilSaid(u, now) {
  const left = u.at - now;
  if (left <= 60_000) return `${u.said} in under a minute.`;
  const minutes = Math.ceil(left / 60_000);
  if (minutes <= 60) return `${u.said} in ${minutes} min.`;
  const h = Math.floor(minutes / 60);
  return `${u.said} in ${h} h${minutes % 60 ? ` ${minutes % 60} min` : ""}.`;
}

// A platform path's image (a notice's `image`) on `img`: read as the shell
// reads the API, with its header (the session's cookie alone is no caller
// for `/api/…`), and shown from its bytes; one that won't load goes.
// Bytes as its notices say them (fragment_core's `notice::size`): GB to a
// tenth, under one in whole MB (at least 1).
export function storageSize(n) {
  if (n >= 1e9) {
    const tenths = Math.round((n * 10) / 1e9);
    return `${Math.floor(tenths / 10)}.${tenths % 10} GB`;
  }
  return `${Math.max(1, Math.round(n / 1e6))} MB`;
}

// The kinds Storage names, in its words (proto's `StorageKind`).
export const STORAGE_KINDS = { projects: "Projects", downloads: "Downloads", browser: "Browser data", agents: "Agents", caches: "Caches" };

// Settings → Computer → Storage (docs/computers.md, "Room to restore"), as
// its owner's view last said it: what takes its disk (`used`: all of
// `/data` as its summary read it, else what its save keeps at full size),
// the room left before it may not start again from that save, each kind's
// share (what the kinds leave out of `used` as Other), its biggest files,
// and when it was measured. Null before its first read after a save; what
// a view carries that is not as its wire says is left out.
export function storageParts(c) {
  const d = c?.disk;
  const bytes = (n) => typeof n === "number" && Number.isFinite(n) && n >= 0;
  if (!d || !bytes(d.data) || !bytes(d.room)) return null;
  const sizes = c.sizes && typeof c.sizes === "object" ? c.sizes : {};
  const list = (l) => (Array.isArray(l) ? l : []);
  const kinds = list(sizes.kinds).filter((k) => Object.hasOwn(STORAGE_KINDS, k?.kind) && bytes(k.bytes) && k.bytes > 0).map((k) => ({ kind: k.kind, label: STORAGE_KINDS[k.kind], bytes: k.bytes }));
  const listed = kinds.reduce((a, k) => a + k.bytes, 0);
  const whole = bytes(sizes.total) ? sizes.total : d.data;
  const other = whole - listed;
  if (other >= 1e6) kinds.push({ kind: "other", label: "Other", bytes: other });
  const files = list(sizes.files).filter((f) => typeof f?.path === "string" && f.path && bytes(f.bytes)).slice(0, 5).map((f) => {
    const at = f.path.lastIndexOf("/");
    return { path: f.path, name: f.path.slice(at + 1), folder: at > 0 ? f.path.slice(0, at) : "", bytes: f.bytes };
  });
  return { used: Math.max(whole, listed), left: d.room, full: d.room === 0, filling: !!d.filling, kinds, files, at: Number.isFinite(sizes.at) ? sizes.at : d.at };
}

export function platformImage(img, path) {
  img.dataset.src = path;
  if (!globalThis.location || typeof fetch !== "function") return;
  fetch(path, { headers: { "x-fragment-shell": "1" }, credentials: "same-origin" })
    .then((r) => (r.ok ? r.blob() : Promise.reject(new Error(String(r.status)))))
    .then((b) => {
      img.onload = () => URL.revokeObjectURL(img.src);
      img.src = URL.createObjectURL(b);
    })
    .catch(() => img.remove?.());
}

// `computer`: the person's own computer (none before it is made);
// `computers`: every computer of theirs, their own first, then each
// agent's own (a computer per agent, FIN-1223); `wakeTargets`: those a
// sign of use wakes.
export function createComputer({ api, el, seg, named, section, line, actionLine, computer, computers = () => (computer() ? [computer()] : []), wakeTargets = () => (computer() ? [computer()] : []), notices, computerFailed, setupPending, made, computerIs, openScreen, markOffer, reads, load, signInHref, openPage, openNoticeLink = () => false, onRender = () => {}, focusedNotice = () => null, clearFocusedNotice = () => {}, dock = () => null, agentChat = () => null, tellDock = () => {}, timers = globalThis, now = () => Date.now() }) {
  // ---- the computers: each awake while the person uses its agent, and
  // their updates ----
  // The person's own computer (`agent` none), made once (making it again is
  // the same one: docs/api.md); or an agent's own, by its agent fragment's
  // name, one making at a time: a name deleted and made again is another
  // agent, with another computer (Codex, FIN-1223), so none is kept.
  const making = new Map();
  function computerOf(agent = null) {
    if (!making.has(agent)) {
      const m = api("POST", "/api/computers", agent ? { agent } : {}).then((c) => { made(c); return c; });
      const done = () => making.get(agent) === m && making.delete(agent);
      m.then(() => agent && done(), done);
      making.set(agent, m);
    }
    return making.get(agent);
  }
  // a computer of theirs, as last read
  const viewOf = (id) => computers().find((c) => c.computer === id) ?? null;
  // The pre-wake races the computer's start against what the person is
  // about to ask of it. Each sign that they mean to use their agent (a
  // chat picked, shell.js `pickChat`, from an alert with the shell open or
  // the launcher's results too; the launcher opened in the shell,
  // launcher.js `openedByPerson`) is their own
  // wake (`POST …/wake`), held the idle wait as every wake is
  // (docs/computers.md, "It stays awake"). A page left open, or loaded
  // again, asks nothing, so it sleeps; nor does a page's own ask (a
  // framed page's, or its presence). Their agent's
  // desktop is woken by its own port. One ask a minute at most: the wait
  // is twenty, so signs closer than that are one sign.
  // A computer that won't start is not woken by the person's presence: its
  // starts kept failing, so the next is theirs to ask for (Restart, in its
  // notice), never one every visit pays for unasked. While the first run
  // makes the agent, its computer starts once it is in its chat (the
  // platform's `joined`), with the agent assigned, not before. What it
  // wakes is the computer the person is about to use (`wakeTargets`: the
  // open chat's agents'), each on its own minute.
  const PREWAKE_AGAIN_MS = 60_000;
  const woke = new Map();
  function prewake() {
    if (setupPending() || document.hidden) return;
    for (const c of wakeTargets()) {
      if (c.phase === "wont_wake" || now() - (woke.get(c.computer) ?? -Infinity) < PREWAKE_AGAIN_MS) continue;
      woke.set(c.computer, now());
      api("POST", `/api/computers/${seg(c.computer)}/wake`, {}).then(computerIs).catch(() => {});
    }
  }
  // ---- what the person is told (FIN-458, `GET /api/notices`): each
  // notice in the server's own words, the most pressing first, drawn the
  // same way whatever its kind, with its actions. Each owner tells this
  // page's list socket when its notices change, and the page reads them
  // again (shell.js `load`). Beside them, the page's own rows: a deploy, a
  // read that failed, a restart under way. ----
  // A restart the person asked for in this page (a notice's Restart, or
  // Settings'), followed until the computer says it is done
  // (restart-follow.js: its states and their ways out), shown where its
  // notice was as the phase the computer reports; past `SLOW_MS` a line
  // says a big one takes minutes. Hidden, the page reads nothing.
  const SLOW_MS = 30_000;
  // each computer's restart, followed on its own
  const follows = new Map();
  function followOf(id) {
    if (!follows.has(id)) {
      follows.set(id, createRestartFollow({
        read: () => api("GET", `/api/computers/${seg(id)}`),
        ask: (asked) => api("POST", `/api/computers/${seg(id)}/restart`, { generation: asked }),
        view: () => viewOf(id),
        // a view unchanged draws only the restart's line (its slow line comes)
        take: (v) => (v?.computer && JSON.stringify(v) !== JSON.stringify(viewOf(id)) ? computerIs(v) : renderComputer()),
        changed: () => renderComputer(),
        hidden: () => document.hidden,
      }));
    }
    return follows.get(id);
  }
  // the computers whose restart is followed now
  const restarting = () => [...follows].filter(([, f]) => f.op()).map(([id]) => id);
  const followVisibility = () => { for (const f of follows.values()) f.visibility(); };
  document.addEventListener("visibilitychange", followVisibility);
  // the computers whose restart the last drawing showed: one gone since is done
  let drewRestart = new Set();
  // what the restart is doing, as the computer last said
  function restartStep(c, op) {
    if (c?.phase === "sleeping") return "Saving…";
    if (c?.phase === "starting") return "Starting…";
    // a start of the restart's that failed, tried again after a pause
    if (c?.phase === "asleep" && c.generation > op.asked) return "Starting again…";
    return "Restarting…";
  }
  // A notice's action that restarts a computer of theirs is its restart,
  // followed (its progress is the page's own row, not a notice's): the one
  // route the band knows, never a kind. The computer it restarts, else none.
  const restarts = (a) => computers().find((c) => a.post === `/api/computers/${seg(c.computer)}/restart`)?.computer ?? null;
  // Each computer's section in Settings as last built, by its computer: its
  // State's words, and its Restart's buttons, painted again as the computer
  // changes (`paintSettings`); its buttons only when the restart's step
  // changed, so a Restart now asked stays until pressed or cancelled.
  const cards = new Map();
  const shownCards = () => [...cards.values()].filter((k) => k.section?.isConnected);
  // a button with its icon before its words; `words`, the span its words
  // are in (a named one: renderNames rewrites only its text)
  const iconed = (name, words, cls = "quiet") => {
    const b = el("button", `${cls} with-icon`);
    b.type = "button";
    b.append(icon(name), typeof words === "string" ? el("span", null, words) : words);
    return b;
  };
  // the notices whose last action failed, by id: why (`said`: the server's
  // own words for its refusal, Paul 2026-11-09, else the page's for a call
  // that never reached it), whether the server refused it, and the notice's
  // title and level. Said under its words until it is acted on again; a
  // refusal outlives its notice (an invite taken back meanwhile), a line of
  // its own until dismissed (`refusalRow`); a call that never reached the
  // server goes with its notice, the read saying what is true now
  const failed = new Map();
  // the notices with an action under way, by id to that action's key: every
  // action of each is off until that action's read is done, whatever draws it
  // meanwhile, and only the pressed action shows busy
  const pending = new Map();
  const answerKey = (a) => `post ${a.post} ${JSON.stringify(a.body ?? {})}`;
  // While a notice must be answered (`drawAsked`), the page's own keys take
  // nothing (its shortcuts open the launcher, toggle the desktop): a key in
  // the cover acts on it and stops there; any other is taken here first.
  document.addEventListener(
    "keydown",
    (e) => {
      const cover = document.getElementById("must-answer");
      if (!cover?.open || cover.contains(e.target)) return;
      e.stopImmediatePropagation();
      e.preventDefault();
    },
    true,
  );
  // A dialog the page opens while a notice must be answered (a frame's ask
  // to add an agent, an answer's continuation) waits under the cover: the
  // cover is shown again over it, the top of the page's top layer, so it
  // keeps the keys, and the other is the page's once the cover goes.
  const raised = new MutationObserver((changes) => {
    const cover = document.getElementById("must-answer");
    if (cover?.open && changes.some((c) => c.target !== cover && c.target.open)) {
      cover.close();
      reshow(cover);
      focusChosen(cover, false);
    }
  });
  raised.observe(document, { subtree: true, attributes: true, attributeFilter: ["open"] });
  // The answer that has the cover's focus, by what it does (`dataset.answer`;
  // the page's own buttons by their `action`), as the person moves it: kept
  // through a redraw of the same notice, a rename of it, while it is off,
  // and over a dialog opened meanwhile. The cover never gives an answer the
  // focus the person didn't: shown, and when theirs is gone, the focus is
  // the cover's own, where Enter answers nothing.
  let chosen = null;
  const keyOf = (b) => b.dataset.action ?? b.dataset.answer ?? null;
  document.getElementById("must-answer")?.addEventListener("focusin", (e) => (chosen = keyOf(e.target)));
  // The cover shown (again), the person's answer kept: `showModal` focuses
  // its first button, which `focusin` would take for their choice.
  function reshow(cover) {
    const kept = chosen;
    cover.showModal();
    chosen = kept;
  }
  function focusChosen(cover, fresh) {
    const kept = chosen && [...cover.querySelectorAll("button, a")].find((b) => keyOf(b) === chosen);
    if (kept) {
      if (!kept.disabled) kept.focus();
    } else if (fresh || chosen || !cover.contains(document.activeElement)) {
      chosen = null;
      cover.focus();
    }
  }
  // Each notice's secret field (`n.field`: a Vault ask's), by the notice's
  // id and what its action that takes it posts (a Vault ask's, the secret
  // its card showed held): one input for as long as that card shows, moved
  // into each redraw of its row, so what the person pasted survives a
  // redraw (a countdown's minute) and goes only with that card's action.
  // A card that says something new (a secret set meanwhile: its grant
  // changed) is a new, empty field, never the paste meant for the last.
  // Masked, never read but by that action, and gone with its card.
  const fields = new Map();
  const fieldKey = (n) => `${n.id}\n${JSON.stringify((n.actions ?? []).find((x) => x.field)?.body ?? null)}`;
  let autoFocused = null;
  function fieldOf(n) {
    let input = fields.get(fieldKey(n));
    if (!input) {
      input = el("input", "notice-field");
      Object.assign(input, { type: "password", value: "", autocomplete: "off", spellcheck: false, placeholder: n.field.placeholder ?? "" });
      input.setAttribute("aria-label", n.title);
      input.dataset.lpignore = "true";
      fields.set(fieldKey(n), input);
    }
    input.disabled = pending.has(n.id);
    // Enter is the action that takes it (Save, Replace) where that is the
    // card's main one: beside Allow, a Replace is a press of its own
    input.onkeydown = (e) => {
      const main = (n.actions ?? [])[0];
      const a = e.key === "Enter" && main?.field ? main : null;
      if (!a) return;
      e.preventDefault();
      act(n, a);
    };
    return input;
  }
  // the countdowns as last drawn, each its line and its time (`countdown`)
  let counting = [];
  let tick = null;
  // A notice, as the server said it: its title, its words, its countdown,
  // the platform's own words small, and its actions, the first the main one.
  function noticeRow(n) {
    const row = el("div", n.level === "warn" ? "computer-notice warn" : "computer-notice");
    if (focusedNotice() === n.id) row.classList.add("focused");
    row.dataset.kind = n.kind;
    row.dataset.id = n.id;
    const copy = el("div", "notice-copy");
    const actions = el("div", "notice-actions");
    copy.append(el("strong", null, n.title));
    if (n.text) copy.append(el("p", null, n.text));
    if (n.until) {
      const line = el("p", null, untilSaid(n.until, now()));
      counting.push({ u: n.until, line });
      copy.append(line);
    }
    if (n.detail) copy.append(el("p", "notice-detail", n.detail));
    if (n.field) {
      // the band has no eye to hide it again: a field revealed while docked
      // returns to the band masked, keeping whatever was typed into it
      const input = fieldOf(n);
      input.type = "password";
      copy.append(input);
    }
    // why its last action failed, drawn as a failure under its field (what
    // a Save refused: a Vault ask's paste), else under its words: never a
    // line like its own, which a person reads past (2026-12-04: a Vault
    // refused a paste on production, and no error was seen)
    if (failed.has(n.id)) copy.append(el("p", "notice-failed", failed.get(n.id).said));
    // one about an agent whose chat isn't open (`agentChat`: none when it
    // is, or the agent isn't the person's): a way there, where it docks
    const toChat = n.agent && !n.mustAnswer ? agentChat(n.agent) : null;
    if (toChat) {
      const go = named(el("button", "notice-open-chat"), n.agent, (t) => `Open ${t}'s chat →`);
      go.type = "button";
      go.dataset.openChat = n.agent;
      go.onclick = () => toChat();
      copy.append(go);
    }
    (n.actions ?? []).forEach((a, i) => actions.append(actionOf(n, a, i === 0)));
    if (n.dismissible) {
      const d = el("button", null, "Dismiss");
      d.type = "button";
      d.dataset.answer = "dismiss";
      d.disabled = pending.has(n.id);
      d.onclick = () => dismissBanner(n);
      actions.append(d);
    }
    // its picture (an agent's), a platform path; one that won't load goes
    if (n.image) {
      const pic = el("img", "notice-image");
      pic.alt = "";
      platformImage(pic, n.image);
      row.append(pic);
    }
    row.append(copy, actions);
    return row;
  }
  function actionOf(n, a, main) {
    if (a.open) {
      const link = el("a", main ? "primary" : null, a.label);
      link.href = a.open;
      // a page of the platform's own opens here (`/move`), any other apart
      const here = globalThis.location?.origin;
      let external = !here;
      if (here) {
        try {
          external = new URL(a.open, here).origin !== here;
        } catch {
          external = false;
        }
      }
      // in another site's page, a page where a grant is pressed opens in
      // this home's own tab (embedded.js `framedNotice`)
      if (a.ownTab) external = true;
      if (external) {
        link.target = "_blank";
        link.rel = "noopener";
      }
      link.onclick = (e) => {
        if (!a.ownTab && openNoticeLink(a.open)) e.preventDefault();
      };
      link.dataset.answer = `open ${a.open}`;
      return link;
    }
    const b = el("button", main ? "primary" : null, a.label);
    b.type = "button";
    // what it does, whatever its label says (the cover keeps the focus by it)
    b.dataset.answer = answerKey(a);
    b.disabled = pending.has(n.id);
    b.onclick = () => act(n, a);
    return b;
  }
  // A refusal whose notice the read after it no longer has: the notice's
  // title and the server's words, until dismissed (OK asks nothing).
  function refusalRow(id, f) {
    const row = el("div", f.level === "warn" ? "computer-notice warn" : "computer-notice");
    row.dataset.kind = "refused";
    row.dataset.id = id;
    const copy = el("div", "notice-copy");
    const actions = el("div", "notice-actions");
    copy.append(el("strong", null, f.title), el("p", null, f.said));
    const ok = el("button", "primary", "OK");
    ok.type = "button";
    ok.onclick = () => {
      failed.delete(id);
      renderComputer();
    };
    actions.append(ok);
    row.append(copy, actions);
    return row;
  }
  async function dismissBanner(n) {
    if (pending.has(n.id)) return;
    pending.set(n.id, "dismiss");
    failed.delete(n.id);
    renderComputer();
    try {
      await api("POST", "/api/notices/dismiss", { id: n.id });
    } catch (e) {
      const refused = !!e?.status;
      failed.set(n.id, { said: refused ? e.message : "Couldn't dismiss. Try again.", refused, title: n.title, level: n.level });
    }
    await load(true).catch(() => {});
    pending.delete(n.id);
    renderComputer();
  }
  // An action: its route posted with its body, then the notices read again,
  // one more read in the page's sequence (`load`: the newest wins), which
  // decides what shows whatever the post answered. Its notice's actions are
  // off meanwhile (`pending`). Failed, the notice says why (`failed`), its
  // buttons back to tap again. Its answer may name a page to open (Paul,
  // 2026-11-09: an invite's app, a checkout), opened once that read has it.
  async function act(n, a) {
    // the start the server named, so a stale row's press restarts nothing newer
    const restarted = restarts(a);
    if (restarted) { restartComputer(a.body?.generation, restarted); return true; }
    if (pending.has(n.id)) return false;
    // an action that takes its notice's field sends what it holds as `value`
    // (a client of before posts none, and the server refuses the empty)
    const input = a.field ? fields.get(fieldKey(n)) : null;
    if (a.field && !input?.value.trim()) {
      failed.set(n.id, { said: "Paste it first.", refused: false, title: n.title, level: n.level });
      renderComputer();
      input?.focus();
      return false;
    }
    const fromDock = dockedId === n.id ? dockedFrame : null;
    pending.set(n.id, answerKey(a));
    failed.delete(n.id);
    renderComputer();
    let answer = null;
    let ok = true;
    try {
      answer = await api("POST", a.post, input ? { ...(a.body ?? {}), value: input.value } : (a.body ?? {}));
      // taken: no copy of it stays in the page
      if (input) input.value = "";
    } catch (e) {
      ok = false;
      const refused = !!e?.status;
      failed.set(n.id, { said: refused ? e.message : "Couldn't do that. Try again.", refused, title: n.title, level: n.level });
    }
    // as a change told this page: only the cards whose rows it touched read again
    // its main answer, or another with words of its own (Replace beside
    // Allow), taken, from the docked card: said there a moment, in the
    // server's words (`done`), as the read after it takes the card away
    // (kept across a brief frame resize while POST is out; the DONE_MS expiry
    // clock starts only if the confirmation is waiting for dock space)
    if (fromDock && !failed.has(n.id) && (a === (n.actions ?? [])[0] || a.done)) {
      doneSaid = { id: n.id, frame: fromDock, said: a.done ?? "Done", deferredAt: null };
    }
    await load(true).catch(() => {});
    pending.delete(n.id);
    if (focusedNotice() === n.id && !failed.has(n.id) && !(notices() ?? []).some((x) => x.id === n.id)) {
      autoFocused = null;
      clearFocusedNotice(true);
    }
    // drawn again whatever the read came to (failed: as the last read said)
    renderComputer();
    if (typeof answer?.open === "string") openPage(answer.open);
    return ok;
  }
  // The countdowns, live: each line said again as its minute changes (in
  // place: a button under the person's finger stays), and the band drawn
  // again as the first ends, so an idle page drops a notice whose time
  // passed. One timer at a time.
  function countdown() {
    if (tick !== null) timers.clearTimeout(tick);
    tick = null;
    const t = now();
    if (counting.some((c) => c.u.at <= t)) return renderComputer();
    for (const c of counting) c.line.textContent = untilSaid(c.u, t);
    const next = counting.map((c) => {
      const left = c.u.at - t;
      return left > 60_000 ? left - (Math.ceil(left / 60_000) - 1) * 60_000 : left;
    });
    if (next.length) tick = timers.setTimeout(countdown, Math.min(...next));
  }
  // the page's own rows: signed out, a deploy, a read that failed, a restart under way
  // (`id`, its computer's)
  function pageRow(kind, id = null) {
    const row = el("div", "computer-notice");
    row.dataset.kind = kind;
    const copy = el("div", "notice-copy");
    const actions = el("div", "notice-actions");
    const button = (label, action, onclick) => {
      const b = el("button", "primary", label);
      b.type = "button";
      b.dataset.action = action;
      b.onclick = onclick;
      actions.append(b);
    };
    if (kind === "restart") {
      const op = followOf(id).op();
      row.dataset.computer = id;
      // an agent's own computer is named by its agent
      const whose = (said, alone) => {
        const agent = viewOf(id)?.agentsOwn ? viewOf(id).agents?.[0]?.fragment : null;
        return agent ? named(el("strong"), agent, (t) => said(`${t}'s computer`)) : el("strong", null, alone);
      };
      if (op.state === FAILED) {
        row.classList.add("warn");
        copy.append(whose((c) => `${c} didn't restart`, "Your computer didn't restart"), el("p", null, op.error));
        button("Try again", "restart", () => restartComputer(undefined, id));
      } else if (op.state === READ_FAILED) {
        // a read that failed: no news of the restart, which may go on
        copy.append(el("strong", null, "Couldn't check on the restart"), el("p", "notice-detail", op.error));
        button("Check again", "restart-read", () => followOf(id).readAgain());
      } else {
        const step = restartStep(viewOf(id), op);
        copy.append(whose((c) => `Restarting ${c}`, "Restarting your computer"));
        if (Date.now() - op.at >= SLOW_MS) copy.append(el("p", null, step === "Saving…" ? "A big save can take a few minutes." : "A big restore can take a few minutes."));
        const status = el("span", "restart-status", step);
        status.setAttribute("role", "status");
        actions.append(status);
      }
    } else if (kind === "signed-out") {
      copy.append(el("strong", null, "You're signed out"), el("p", null, "Sign in to pick up where you left off."));
      const go = el("a", "primary", "Sign in");
      go.dataset.action = "sign-in";
      go.href = signInHref();
      // back to the page they are on by then
      go.onclick = () => { go.href = signInHref(); };
      actions.append(go);
    } else if (kind === "deploying") {
      copy.append(el("strong", null, "Updating — back in a moment"));
    } else {
      copy.append(el("strong", null, computerFailed() || reads().noticesFailed ? "Couldn't refresh your computer" : "Couldn't refresh your apps"));
      const again = el("button", "primary", "Try again");
      again.type = "button";
      again.dataset.action = "refresh";
      again.onclick = () => readAgain(again);
      actions.append(again);
    }
    row.append(copy, actions);
    return row;
  }
  // ---- a notice about one of the person's agents (`n.agent`: a Vault
  // ask's), docked in that agent's open chat, above where the person types
  // to it (FIN-1056). Drawn here, on the platform's page, over the chat's
  // frame, where the chat keeps room for it (its `dock-at`: shell.js
  // `dock`; told how tall with `tellDock`), never in the frame, so no
  // chat's code ever has its field. One at a time: another waits in the
  // band, as each does while no chat of its agent is open, or the open
  // chat said no room (a page from before). It rises in once, folds away
  // once answered or gone, and a Save or Allow from it says so a moment. ----
  const DOCK_GAP = 8;
  const DOCK_MIN_WIDTH = 280;
  const DONE_MS = 2600;
  const LEAVE_MS = 200;
  let dockedId = null;
  let dockedFrame = null;
  let doneSaid = null;
  let doneShowing = false;
  let doneTimer = null;
  let leaveTimer = null;
  const dockBox = () => document.getElementById("ask-dock");
  // the room inside the open chat's frame above its composer, or null when
  // what the chat reported is too narrow or runs outside the frame (a chat
  // page can be edited by its agent, so it must never clip or hide the card)
  function dockRoom(d) {
    if (!d) return null;
    const f = d.frame.getBoundingClientRect();
    const { left, width, bottom } = d.at;
    if (!Number.isFinite(f.width) || !Number.isFinite(f.height)) return null;
    if (width < DOCK_MIN_WIDTH || f.width < DOCK_MIN_WIDTH) return null;
    if (left < 0 || left + width > f.width) return null;
    if (bottom < 0 || bottom + DOCK_GAP >= f.height) return null;
    return { f, left, width, bottom, avail: f.height - bottom - DOCK_GAP };
  }
  function liveDone(d) {
    if (!doneSaid) return null;
    if (!d || d.frame !== doneSaid.frame || (doneSaid.deferredAt !== null && now() - doneSaid.deferredAt > DONE_MS)) {
      doneSaid = null;
      return null;
    }
    return doneSaid;
  }
  function dockedOf(told) {
    const d = dock();
    const pendingDone = liveDone(d);
    if (!dockRoom(d)) return null;
    // a card whose answer is still in flight, or whose confirmation is
    // showing (or waiting for its chat's room after a resize), holds its slot
    // in this chat until it finishes; another ask for the same agent waits in
    // the band until then
    const holding = (dockedFrame === d.frame && (doneShowing || (dockedId !== null && pending.has(dockedId)))) || pendingDone !== null;
    if (holding) {
      const keepId = dockedId ?? pendingDone?.id ?? null;
      return keepId !== null ? (told.find((n) => n.id === keepId && n.agent && !n.mustAnswer && d.agents.includes(n.agent)) ?? null) : null;
    }
    return told.find((n) => n.agent && !n.mustAnswer && d.agents.includes(n.agent)) ?? null;
  }
  function positionDock(box, room) {
    const holder = box.offsetParent ?? box.parentElement;
    const m = holder.getBoundingClientRect();
    box.style.left = `${room.f.left - m.left + room.left}px`;
    box.style.width = `${room.width}px`;
    box.style.bottom = `${m.bottom - room.f.bottom + room.bottom + DOCK_GAP}px`;
  }
  // its place over the frame, as the chat said; if the frame resized too
  // small for the card (or grew big enough for one waiting in the band),
  // redraw so it moves between dock and band
  function placeDock() {
    const box = dockBox();
    const d = dock();
    if (!box || !d) return;
    const room = dockRoom(d);
    if (box.hidden) {
      const pendingDone = liveDone(d);
      if (room && (dockedOf(notices() ?? []) || (pendingDone && !pending.has(pendingDone.id)))) renderComputer();
      return;
    }
    if (!room || Math.ceil(box.offsetHeight) > room.avail) {
      renderComputer();
      return;
    }
    positionDock(box, room);
  }
  // the chat's room as tall as what shows (0: none), and a chat it left none
  function sayDockHeight() {
    const box = dockBox();
    const d = dock();
    const room = box && !box.hidden ? dockRoom(d) : null;
    const height = room ? Math.ceil(box.offsetHeight) : 0;
    if (room && height > room.avail) {
      renderComputer();
      return;
    }
    const frame = room ? d.frame : null;
    if (dockedFrame && dockedFrame !== frame) tellDock(dockedFrame, 0);
    dockedFrame = frame;
    if (frame) tellDock(frame, height + DOCK_GAP);
  }
  const dockSized = typeof ResizeObserver === "function" ? new ResizeObserver(() => sayDockHeight()) : null;
  function maskedField(n) {
    const input = fieldOf(n);
    const wrap = el("div", "ask-field");
    const shown = input.type === "text";
    const eye = el("button", "ask-eye");
    eye.type = "button";
    eye.title = shown ? "Hide it" : "Show it";
    eye.setAttribute("aria-label", eye.title);
    eye.setAttribute("aria-pressed", String(shown));
    eye.disabled = pending.has(n.id);
    eye.append(icon(shown ? "eyeOff" : "eye"));
    eye.onclick = () => {
      input.type = input.type === "password" ? "text" : "password";
      renderComputer();
      input.focus();
    };
    wrap.append(input, eye);
    return wrap;
  }
  // the card: who asks for what and why, its time, its field, where it
  // goes (the server's words), and its answers, the main one last
  function askCard(n) {
    const card = el("div", "ask-card");
    card.dataset.id = n.id;
    card.dataset.kind = n.kind;
    card.setAttribute("role", "group");
    card.setAttribute("aria-label", n.title);
    const head = el("div", "ask-head");
    const mark = el("span", "ask-mark");
    // a secret's field is locked; any other card is its agent's word
    mark.append(icon(n.field ? "lock" : "agent"));
    const words = el("div", "ask-words");
    words.append(el("strong", null, n.title));
    if (n.text) words.append(el("p", null, n.text));
    head.append(mark, words);
    if (n.until) {
      const line = el("span", "ask-until", untilSaid(n.until, now()));
      counting.push({ u: n.until, line });
      head.append(line);
    }
    card.append(head);
    if (n.field) card.append(maskedField(n));
    if (n.detail) card.append(el("p", "ask-detail", n.detail));
    if (failed.has(n.id)) card.append(el("p", "ask-failed", failed.get(n.id).said));
    const actions = el("div", "ask-actions");
    (n.actions ?? []).forEach((a, i) => {
      const b = actionOf(n, a, i === 0);
      if (pending.get(n.id) === b.dataset.answer) b.classList.add("busy");
      actions.append(b);
    });
    card.append(actions);
    return card;
  }
  function showDone(box, room, said) {
    const done = el("div", "ask-done");
    const ok = el("span", "ask-ok");
    ok.append(icon("check"));
    done.append(ok, el("span", null, said));
    box.replaceChildren(done);
    box.hidden = false;
    positionDock(box, room);
    if (Math.ceil(box.offsetHeight) > room.avail) {
      clearDock();
      return false;
    }
    doneShowing = true;
    sayDockHeight();
    doneTimer = timers.setTimeout(() => {
      done.classList.add("leaving");
      leaveTimer = timers.setTimeout(() => {
        doneShowing = false;
        doneTimer = leaveTimer = null;
        renderComputer();
      }, LEAVE_MS);
    }, DONE_MS);
    return true;
  }
  function drawDock(n) {
    const box = dockBox();
    if (!box) return null;
    if (dockSized && !box.dataset.watched) {
      box.dataset.watched = "1";
      dockSized.observe(box);
    }
    const d = dock();
    const room = dockRoom(d);
    const pendingDone = liveDone(d);
    if (n) {
      const beforeCount = counting.length;
      const card = askCard(n);
      const wasHidden = box.hidden;
      box.replaceChildren(card);
      box.hidden = false;
      if (room) positionDock(box, room);
      const height = Math.ceil(box.offsetHeight);
      if (!room || height > room.avail) {
        // the card won't fit whole inside the frame above the composer:
        // leave it for the band instead of letting it clip
        counting.length = beforeCount;
        dockedId = null;
        if (!pendingDone || pendingDone.id !== n.id) doneSaid = null;
        clearDock();
        return null;
      }
      timers.clearTimeout(doneTimer);
      timers.clearTimeout(leaveTimer);
      doneTimer = leaveTimer = null;
      doneShowing = false;
      // drawn again before a read without it (the chat's room resized, an
      // older read come late): what its answer said is kept for when it goes
      if (doneSaid?.id !== n.id) doneSaid = null;
      if (wasHidden || n.id !== dockedId) card.classList.add("rising");
      dockedId = n.id;
      sayDockHeight();
      return card;
    }
    if (dockedId !== null) {
      // gone from a read while its own answer is still under way (the
      // change told this page before the answer came back): kept, busy, as
      // it was, until that answer says whether it was taken
      if (pending.has(dockedId) && room && d.frame === dockedFrame && Math.ceil(box.offsetHeight) <= room.avail) {
        positionDock(box, room);
        return null;
      }
      const was = dockedId;
      dockedId = null;
      if (pendingDone?.id === was && room && d.frame === dockedFrame) {
        // answered here: a line says so, then goes, letting any next ask
        // waiting in the band rise into its place
        doneSaid = null;
        showDone(box, room, pendingDone.said);
      } else {
        if (pendingDone?.id !== was || d?.frame !== pendingDone.frame) doneSaid = null;
        else if (!pending.has(pendingDone.id)) pendingDone.deferredAt ??= now();
        if (room && d.frame === dockedFrame) {
          // gone otherwise (declined, expired, answered elsewhere): it folds away
          box.firstElementChild?.classList.add("leaving");
          leaveTimer = timers.setTimeout(clearDock, LEAVE_MS);
        } else {
          // chat closed, switched, or room no longer fits: clear at once
          clearDock();
        }
      }
      return null;
    }
    // saved from the dock, then briefly hidden by a frame resize while POST
    // was in flight: show the confirmation once this chat's room fits again
    if (pendingDone && !pending.has(pendingDone.id)) {
      if (room) {
        doneSaid = null;
        showDone(box, room, pendingDone.said);
        return null;
      }
      pendingDone.deferredAt ??= now();
    }
    // nothing to show, and nothing leaving (or the chat a confirmation was
    // drawn over closed / no longer fits): none there, and its room closed
    if ((doneTimer === null && leaveTimer === null) || !room || d.frame !== dockedFrame || Math.ceil(box.offsetHeight) > room.avail) clearDock();
    else positionDock(box, room);
    return null;
  }
  function clearDock() {
    timers.clearTimeout(doneTimer);
    timers.clearTimeout(leaveTimer);
    doneTimer = leaveTimer = null;
    doneShowing = false;
    const box = dockBox();
    if (!box) return;
    box.replaceChildren();
    box.hidden = true;
    sayDockHeight();
  }
  // a read that failed (a blip, a 5xx) says so first, over what the last
  // read said, with Try again; a confirmed deploy waits by itself
  function renderComputer() {
    // a view taken from elsewhere (the list's read) may say it is done
    for (const f of follows.values()) f.check();
    const now_ = restarting();
    for (const id of drewRestart) if (!now_.includes(id)) redrawSection(id);
    drewRestart = new Set(now_);
    const box = document.getElementById("computer-notices");
    const t = now();
    const all = notices() ?? [];

    // a notice a restart answers waits while it runs; one whose time passed is gone
    const told = all.filter((n) => !(n.until && n.until.at <= t) && !(n.actions ?? []).some((a) => now_.includes(restarts(a))));
    // a failure whose notice is not drawn (the read has it no more, or its
    // time passed): a refusal stays, a line of its own; a call that never
    // reached the server goes with it
    const gone = [...failed].filter(([id]) => !told.some((n) => n.id === id));
    for (const [id, f] of gone) if (!f.refused) failed.delete(id);
    counting = [];
    // a read that failed, its notices' too: what the last said stays, under its line
    const own = reads().signedOut ? ["signed-out"] : reads().updating ? ["deploying"] : computerFailed() || reads().listFailed || reads().noticesFailed ? ["refresh"] : [];
    const refusals = gone.filter(([, f]) => f.refused).map(([id, f]) => refusalRow(id, f));
    // a field whose notice is not drawn goes, with whatever it held
    for (const key of fields.keys()) if (!told.some((n) => n.field && fieldKey(n) === key)) fields.delete(key);
    // the field the person is typing in keeps their focus through the redraw
    const typing = [...fields.values()].find((i) => i === document.activeElement);
    const wasDockedId = dockedId;
    let docked = dockedOf(told);
    const card = drawDock(docked);
    if (!card) docked = null;
    const rising = docked && docked.id !== wasDockedId;
    // Quiet notices live in the notifications inbox only; docked asks live over their agent's chat.
    const rows = [...own.map((k) => pageRow(k)), ...now_.map((id) => pageRow("restart", id)), ...told.filter((n) => !n.mustAnswer && !n.quiet && n !== docked).map(noticeRow), ...refusals];
    box.replaceChildren(...rows);
    const want = focusedNotice();
    if (typing) {
      typing.focus();
    } else if (want && autoFocused !== want) {
      const target = [...rows, ...(card ? [card] : [])].find((r) => r.dataset.id === want);
      if (target) {
        autoFocused = want;
        target.scrollIntoView?.({ block: "nearest" });
        // its field, else its first answer: in another site's frame a
        // Vault ask's Open is a link to the home's own tab (embedded.js)
        const hit = target.querySelector("input") ?? target.querySelectorAll("a, button")[0];
        hit?.focus?.();
      }
    } else if (rising && card && (!document.activeElement || document.activeElement === document.body)) {
      // a card that rises while nothing has the focus takes it (never from
      // the chat's composer, a frame with the focus)
      card.querySelector("input")?.focus?.();
    }
    // gone only from notices read as they are (a failed read shows none)
    if (want && !own.length && !pending.has(want) && !told.some((n) => n.id === want)) {
      autoFocused = null;
      clearFocusedNotice(false);
    }
    box.hidden = !rows.length;
    drawAsked(told.find((n) => n.mustAnswer && !answeredHere(n)), own);
    countdown();
    paintSettings();
    onRender();
  }
  // On the platform's page one of its answers opens (the move's `/move`),
  // a notice that must be answered is answered there: its cover stands
  // aside while that page shows, and is back on any other.
  function answeredHere(n) {
    const here = globalThis.location;
    if (!here) return false;
    return (n.actions ?? []).some((a) => {
      // a link out to the home's own tab (embedded.js) is answered there
      if (!a.open || a.ownTab) return false;
      const to = new URL(a.open, here.href);
      return to.origin === here.origin && to.pathname === here.pathname;
    });
  }
  // One that must be answered (`mustAnswer`) shows alone, over everything,
  // a guest's welcome too (`#must-answer`, a modal dialog: the page behind
  // takes nothing), drawn as its row is, until the read after an answer of
  // it has it no more: the first in the list first (its owner's oldest).
  // Escape, or a browser that shuts it anyway, leaves it as it was. The
  // page's own rows (`own`: a read that failed, with Try again; a deploy)
  // are drawn over it too, as the band behind it can't be reached.
  function drawAsked(n, own) {
    const cover = document.getElementById("must-answer");
    if (!cover) return;
    if (!n) {
      delete cover.dataset.id;
      chosen = null;
      cover.replaceChildren();
      if (cover.open) cover.close();
      return;
    }
    const fresh = cover.dataset.id !== n.id;
    if (fresh) chosen = null;
    cover.dataset.id = n.id;
    // shown, the cover's own focus (its first answer's otherwise)
    cover.tabIndex = -1;
    cover.autofocus = true;
    cover.oncancel = (e) => e.preventDefault();
    cover.onkeydown = (e) => e.stopPropagation();
    cover.onclose = () => {
      if (cover.dataset.id && !cover.open) {
        reshow(cover);
        focusChosen(cover, false);
      }
    };
    cover.setAttribute("aria-label", n.title);
    cover.replaceChildren(...own.map((k) => pageRow(k)), noticeRow(n));
    if (!cover.open) reshow(cover);
    focusChosen(cover, fresh);
  }
  // The restart, done: awake on a newer start, or a newer start that won't
  // (its notice then says so, with Try again). That computer's section in
  // Settings, shown, is drawn again in place (its version, the latest),
  // under its heading, which settings' links name: nothing else read
  // again, nothing moved.
  function redrawSection(id) {
    const old = cards.get(id)?.section;
    const c = viewOf(id);
    if (!old?.isConnected || !c) return;
    const fresh = computerSection(c);
    old.replaceChildren(old.querySelector(":scope > h2"), ...[...fresh.children].slice(1));
    cards.get(id).section = old;
  }
  // Try again: the list and the computer read again (`load`, which goes on
  // with what the failure put off). The list's read failing too, the line
  // stays, to try again.
  async function readAgain(button) {
    button.disabled = true;
    reads().since = null;
    reads().wait = 3000;
    await load().catch(() => {});
    button.disabled = false;
  }
  // Restart: the computer saves if it can, then starts fresh from its newest
  // good save. It names the start the person saw (`asked`: a notice's own,
  // else the view's), so pressed twice (or in two tabs, or on a stale row)
  // it restarts once. Its progress shows where its notice was (`followOf`),
  // and so does its ask's failure, with Try again. `id`: the computer's (none:
  // their own).
  function restartComputer(asked, id = computer()?.computer) {
    if (id) followOf(id).press(asked);
  }

  // A computer's section in Settings: their own ("Computer"; `c` none
  // before it is read or made), or an agent's own, named by its agent.
  function computerSection(c) {
    // the version it runs (asleep: the one it starts on), and the latest when
    // it runs an older one (docs/computers.md, "What its owner is told")
    const behind = !!(c?.version && c.latest && c.version !== c.latest);
    const card = c ? { id: c.computer, section: null, state: null, asks: null, said: null, painted: null, storage: null, storageDrawn: null } : null;
    // an agent's own computer runs that agent alone (docs/computers.md)
    const alone = c?.agentsOwn ? (c.agents ?? [])[0]?.fragment ?? null : null;
    const computer = section(
      "Computer",
      ...(c
        ? [
            stateLine(c, card),
            line("Version", c.version ?? c.latest ?? c.image),
            storageBlock(c, card),
            ...(behind
              ? [
                  line("Latest version", c.latest),
                  // its update waits for room (docs/computers.md, "An image's
                  // share of the disk"): no restart offered to get it
                  el("p", "muted", c.roomFirst ? "Make room first to get the latest version: ask your agent to move big files to storage." : `Restart to get the latest version.${c.alwaysOn ? "" : ` It also updates by itself the next time ${alone ? "it" : "your computer"} sleeps.`}`),
                ]
              : []),
            ...(c.why ? [el("p", "settings-warning", c.why)] : []),
          ]
        : // never read: a failed read is not "none" (shown again once one answers: `load`)
          [el("p", "muted", computerFailed() ? "Couldn't load your computer." : "Your computer starts with your first agent.")]),
    );
    if (alone) {
      named(computer.querySelector(":scope > h2"), alone, (t) => `${t}'s computer`);
      computer.dataset.computer = c.computer;
      computer.append(el("p", "muted", "It runs this agent alone, and sleeps whenever it is idle."));
    }
    // a row of Computer: its label, a short line under it, and its buttons
    // on the right
    const row = (key, sub, ...buttons) => {
      const line = el("div", "settings-line settings-line-with-action");
      const info = el("div", "settings-info");
      info.append(el("span", "settings-key", key), el("span", "settings-value settings-sub", sub));
      const control = el("div", "settings-control");
      control.append(...buttons);
      line.append(info, control);
      return line;
    };
    // each of its agents' own desktop, where its runtime offers one
    // (`markOffer`: agent-runtimes.js), and the line gone with the last
    const screens = [];
    for (const a of c ? c.agents ?? [] : []) {
      const screen = iconed("screen", named(el("span"), a.fragment, (t) => `Open ${t}'s screen`));
      screen.dataset.screenFor = a.fragment;
      screen.onclick = () => openScreen(a.fragment);
      screens.push(markOffer(screen, a.fragment, "screen"));
    }
    if (screens.length) {
      const shown = row("Screens", "Watch your agent work on its own desktop, and take over.", ...screens);
      shown.dataset.offers = "";
      shown.hidden = screens.every((s) => s.hidden);
      computer.append(shown);
    }
    // the way back to working when something is wrong with it: asked once
    // more before it cuts what its agents are doing
    if (c) {
      const asks = el("span", "settings-actions");
      const restartRow = row("Restart", alone ? "Saves its computer if it can, then starts it fresh from that save. Anything it is doing stops." : "Saves your computer if it can, then starts it fresh from that save. Anything its agents are doing stops.", asks);
      // why its ask failed, under its words (never beside its button, which
      // would squeeze them)
      const said = el("p", "form-error");
      restartRow.querySelector(".settings-info").append(said);
      Object.assign(card, { asks, said });
      paintAsks(card);
      computer.append(restartRow);
      card.section = computer;
      cards.set(card.id, card);
    }
    return computer;
  }
  // Storage: a bar of what takes its disk by kind, the room left, the
  // biggest files; asleep, awake or not waking alike (its view keeps it)
  // (drawn again by `paintSettings` once a view that says otherwise lands)
  function storageBlock(c, card) {
    const parts = storageParts(c);
    card.storageDrawn = storageKey(c);
    card.storage = parts ? storageDrawn(c, parts) : storageUnread(c);
    return card.storage;
  }
  // what its Storage is drawn from: its parts, whether it is awake (its
  // Delete buttons), and what it keeps
  function storageKey(c) {
    return JSON.stringify([storageParts(c), c?.phase === "awake", c?.kept?.text ?? null]);
  }
  // before its disk's first read: that it isn't measured yet, and what it
  // keeps all the same (a count needs no read of its disk: Codex on #1631)
  function storageUnread(c) {
    const block = line("Storage", "Measured after your computer next saves.");
    const kept = keptLine(c);
    if (kept) block.append(kept);
    return block;
  }
  // what it keeps in the platform's bucket and a month of it, in the
  // server's words (`kept`, from its daily count); none before its first
  function keptLine(c) {
    return typeof c?.kept?.text === "string" ? el("span", "storage-kept", `Kept: ${c.kept.text}`) : null;
  }
  function storageDrawn(c, parts) {
    const block = el("div", "settings-line storage");
    block.dataset.storage = "";
    const head = el("div", "storage-head");
    const left = parts.full ? "Full" : `${storageSize(parts.left)} left`;
    head.append(el("span", "settings-key", "Storage"), el("span", parts.filling || parts.full ? "storage-left storage-low" : "storage-left", left));
    const whole = parts.used + parts.left || 1;
    const bar = el("div", "storage-bar");
    bar.setAttribute("role", "img");
    bar.setAttribute("aria-label", `${storageSize(parts.used)} used, ${parts.full ? "full" : `${storageSize(parts.left)} left`}`);
    const legend = el("div", "storage-legend");
    for (const k of parts.kinds) {
      const piece = el("span", `storage-piece storage-${k.kind}`);
      piece.style.width = `${(100 * k.bytes) / whole}%`;
      bar.append(piece);
      const key = el("span", `storage-kind storage-${k.kind}`);
      key.dataset.kind = k.kind;
      key.append(el("span", "storage-name", k.label), el("span", "storage-size", storageSize(k.bytes)));
      legend.append(key);
    }
    block.append(head, bar, legend);
    if (parts.files.length) {
      const files = el("div", "storage-files");
      files.append(el("span", "storage-files-title", "Biggest files"));
      for (const f of parts.files) {
        const row = el("div", "storage-file");
        row.dataset.path = f.path;
        const name = el("span", "storage-file-name", f.name);
        name.title = f.path;
        row.append(name, el("span", "storage-file-folder", f.folder), el("span", "storage-size", storageSize(f.bytes)));
        // Delete: a file of its work, awake alone (the platform removes it
        // in its container, no agent asked), asked once
        // never one whose path holds a `?`: GNU lists a newline as one, so it
        // may name another file (Codex on #1429)
        if (c.phase === "awake" && f.path.startsWith("work/") && !f.path.includes("?")) row.append(deleteControl(c, f));
        files.append(row);
      }
      block.append(files);
    }
    const when = new Date(parts.at).toLocaleString([], { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
    block.append(el("span", "storage-at", `Measured ${when}`));
    const kept = keptLine(c);
    if (kept) block.append(kept);
    return block;
  }
  function deleteControl(c, f) {
    const box = el("span", "storage-file-actions");
    const ask = el("button", "quiet", "Delete");
    ask.type = "button";
    ask.dataset.action = "storage-delete";
    ask.onclick = () => {
      const cancel = el("button", "quiet", "Cancel");
      cancel.type = "button";
      cancel.onclick = () => box.replaceChildren(ask);
      const sure = el("button", "danger", "Delete");
      sure.type = "button";
      sure.dataset.action = "storage-delete-sure";
      sure.onclick = () => {
        sure.disabled = cancel.disabled = true;
        sure.textContent = "Deleting…";
        // its view, its Storage drawn again from it (`paintSettings`)
        api("POST", `/api/computers/${seg(c.computer)}/files/delete`, { path: f.path })
          .then((v) => {
            computerIs(v);
            // its view unchanged (its read after the delete did not answer in
            // time): still drawn here, so said here (Codex on #1429)
            if (box.isConnected) box.replaceChildren(el("span", "muted", "Deleted"));
          })
          .catch((e) => box.replaceChildren(ask, el("span", "form-error", `Couldn't delete it: ${e?.message ?? e}`)));
      };
      box.replaceChildren(cancel, sure);
    };
    box.append(ask);
    return box;
  }
  function stateLine(c, card) {
    const l = line("State", stateSaid(c, active(followOf(c.computer).op())));
    card.state = l.querySelector(".settings-value");
    return l;
  }
  function paintSettings() {
    for (const card of shownCards()) {
      const c = viewOf(card.id);
      if (!c) continue;
      if (card.state?.isConnected) card.state.textContent = stateSaid(c, active(followOf(card.id).op()));
      if (card.asks?.isConnected && restartSaid(card.id) !== card.painted) paintAsks(card);
      // its Storage, as the view that landed says it (Codex on #1428)
      if (card.storage?.isConnected && storageKey(c) !== card.storageDrawn) card.storage.replaceWith(storageBlock(c, card));
    }
  }
  // what a section's Restart says now: nothing but its button, the
  // restart's step, or why its ask failed
  function restartSaid(id) {
    const op = followOf(id).op();
    return !op ? "" : op.state === FAILED || op.state === READ_FAILED ? `${op.state}: ${op.error}` : restartStep(viewOf(id), op);
  }
  function paintAsks(card) {
    const { asks, id } = card;
    const follow = followOf(id);
    const step = restartSaid(id);
    const op = follow.op();
    card.painted = step;
    card.said.textContent = op?.state === FAILED ? `It didn't restart: ${op.error}` : op?.state === READ_FAILED ? `Couldn't check on the restart: ${op.error}` : "";
    card.said.hidden = !card.said.textContent;
    if (op?.state === READ_FAILED) {
      const check = iconed("reload", "Check again");
      check.dataset.action = "restart-read";
      check.onclick = () => follow.readAgain();
      asks.replaceChildren(check);
      return;
    }
    if (op && op.state !== FAILED) {
      const status = el("span", "restart-status", step);
      status.setAttribute("role", "status");
      asks.replaceChildren(status);
      return;
    }
    const go = iconed("reload", op ? "Try again" : "Restart computer");
    go.dataset.action = "restart-ask";
    go.onclick = () => {
      const sure = iconed("reload", "Restart now");
      sure.dataset.action = "restart";
      sure.onclick = () => restartComputer(undefined, id);
      const cancel = el("button", "quiet", "Cancel");
      cancel.type = "button";
      cancel.onclick = () => asks.replaceChildren(go);
      asks.replaceChildren(cancel, sure);
    };
    asks.replaceChildren(go);
  }
  // The inbox's way to a notice where it is drawn: its row in the band, or
  // its card docked over its agent's chat (`askCard`, by its notice id),
  // its field focused (a Vault ask's masked input), else its first answer.
  function focusNotice(id) {
    const band = document.getElementById("computer-notices");
    const dock = dockBox();
    const rows = [...(band?.children ?? []), ...(dock && !dock.hidden ? dock.children : [])];
    const row = rows.find((r) => r.dataset?.id === id);
    if (!row) return false;
    row.scrollIntoView?.({ behavior: "smooth", block: "nearest" });
    (row.querySelector("input") ?? row.querySelector("button, a"))?.focus?.();
    return true;
  }
  return {
    computerOf, prewake, renderComputer, restartComputer, computerSection, placeDock, act, focusNotice, readAgain,
    noticeError: (id) => failed.get(id)?.said ?? "",
    noticePending: (id) => pending.has(id),
    dispose: () => {
      document.removeEventListener("visibilitychange", followVisibility);
      if (tick !== null) timers.clearTimeout(tick);
      dockSized?.disconnect();
      timers.clearTimeout(doneTimer);
      timers.clearTimeout(leaveTimer);
      raised.disconnect();
      for (const f of follows.values()) f.dispose();
    },
  };
}
