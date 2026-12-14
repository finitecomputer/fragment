import { cloudBots } from "./cloud-bot.js";
import { cardsFor } from "./agent-settings.js";
import { billingSections, returnSaid, returning } from "./billing.js";
import { dataSection } from "./exports.js";
import { icon } from "./icons.js";
import { finiteRow } from "./phone.js";

export function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

export function section(title, ...children) {
  const s = el("section", "settings-section");
  s.append(el("h2", null, title), ...children);
  return s;
}
export function line(label, value, action) {
  const p = el(action ? "div" : "p", action ? "settings-line settings-line-with-action" : "settings-line");
  const key = el("span", "settings-key", label);
  const text = el("span", "settings-value", value);
  if (action) {
    const info = el("div", "settings-info");
    info.append(key, text);
    const control = el("div", "settings-control");
    control.append(action);
    p.append(info, control);
  } else p.append(key, text);
  return p;
}
export function actionLine(label, ...actions) {
  const row = el("div", "settings-line settings-action-line");
  const key = el("span", "settings-key");
  key.append(label);
  const control = el("div", "settings-control");
  control.append(...actions);
  row.append(key, control);
  return row;
}
// a sentence whose `quoted` parts are code
function say(text) {
  const p = el("p");
  text.split("`").forEach((part, i) => p.append(i % 2 ? el("code", null, part) : part));
  return p;
}

export function createSettings({ api, $, asks, account, navigation, notices, sections, agents, releaseInfo, allFragments, own, freeLabel, slug, labelOf, openChat, load, named, openApp, openFiles, openSkills, markOffer, theme }) {
  const { person, setPerson, isGuest, setGuest, setSeat, support, seatIs, switchForm, noSeatSaid } = account;
  const { at, path: SETTINGS, isOpen, enter, entered } = navigation;
  const { hideNotice, noticeCurrent, notice } = notices;
  const { computerSection, connectionsSection, secretsSection, secretsChanged, simplexSection, telegramSection, slackSection, readConnectors } = sections;
  const { getComputer, getAgents, faceControls, agentSettings, addAgentForm, renderAgentFaces, paintHomes } = agents;
  // ---- settings: the person's account, credit, computer and agents ----
  const usd = (micros) => (micros / 1_000_000).toLocaleString(undefined, { style: "currency", currency: "USD" });
  // The CLI's one-line install, for macOS and Linux, from the exact release
  // this platform names (its `/cli/`; cli/SKILL.md's line: `cargo xtask
  // check` holds the two to each other and to the release's assets), and a
  // coding agent's skill, in Claude Code's folder: behind settings'
  // "Install it yourself", for whoever wants them (a coding agent given the
  // prompt reads /llms.txt and installs it itself).
  const install = (origin) => `mkdir -p ~/.local/bin && curl -fsSL ${origin}/cli/fragment-$(uname -s)-$(uname -m).tar.gz | tar -xzf - -C ~/.local/bin`;
  const SKILL = "mkdir -p ~/.claude/skills/fragment && fragment skill > ~/.claude/skills/fragment/SKILL.md";
  // Finite's privacy policy and terms (`/privacy`, `/terms`), small and
  // muted, each in a tab of its own, at the end of Settings' Account (the
  // first run's footer, index.html, has About, Contact and these)
  function legalLinks() {
    const p = el("p", "muted legal-links");
    const pages = [["/privacy", "Privacy"], ["/terms", "Terms"]];
    pages.forEach(([href, text], i) => {
      const a = el("a", null, text);
      a.href = href;
      a.target = "_blank";
      a.rel = "noopener";
      p.append(...(i ? [" · ", a] : [a]));
    });
    return p;
  }
  // Light or dark on this device (`theme`: shell.js hands theme.js's
  // `themes`, `choice` and `choose`; FIN-652): the system's by default, or
  // the one the person picks, which the shell, its pages and each app's
  // frame follow at once. None handed, no line.
  const THEME_NAMES = { system: "System", light: "Light", dark: "Dark" };
  function themeLine() {
    if (!theme) return [];
    const pick = el("select", "settings-theme");
    pick.setAttribute("aria-label", "Theme");
    for (const t of theme.themes) {
      const o = el("option", null, THEME_NAMES[t]);
      o.value = t;
      pick.append(o);
    }
    pick.value = theme.choice();
    pick.onchange = () => theme.choose(pick.value);
    return [line("Theme", "Light or dark on this device", pick)];
  }
  // The release this page is (`releaseInfo().mine`, its commit linked on GitHub,
  // the repo being public), when it was deployed, and the version its
  // computer runs, small and muted at the end of Settings: what whoever
  // looks is looking at (Paul, 2026-10-24). None on an unfilled page.
  const COMMIT = /^[0-9a-f]{7,40}$/;
  function releaseLine(c) {
    if (!releaseInfo().mine) return [];
    const p = el("p", "muted settings-release");
    p.dataset.release = releaseInfo().mine;
    let id = releaseInfo().mine;
    if (COMMIT.test(id)) {
      id = el("a", null, releaseInfo().mine);
      id.href = `https://github.com/finitecomputer/fragment/commit/${releaseInfo().mine}`;
      id.target = "_blank";
      id.rel = "noopener";
    }
    p.append("Release ", id);
    if (releaseInfo().deployed) {
      const at = new Date(releaseInfo().deployed * 1000);
      const t = el("time", null, at.toLocaleString(undefined, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }));
      t.dateTime = at.toISOString();
      p.append(" · ", t);
    }
    const v = c?.version ?? c?.latest;
    if (v) p.append(` · Computer ${v}`);
    return [p];
  }
  function renderSettingsPage(page, sections) {
    const layout = el("div", "settings-layout");
    const nav = el("nav", "settings-nav");
    nav.setAttribute("aria-label", "Settings sections");
    nav.append(el("span", "settings-nav-title", "Settings"));
    const content = el("div", "settings-content");
    const intro = el("header", "settings-intro");
    intro.append(el("h1", null, "Settings"), el("p", null, isGuest() ? "Manage your account and billing." : "Manage your account, your computer, and the tools your agents use."));
    content.append(intro);
    const links = [];
    sections.forEach((section, index) => {
      const heading = section.querySelector(":scope > h2");
      if (heading) {
        if (!section.id) section.id = `settings-section-${index}`;
        heading.tabIndex = -1;
        const jump = el("button", "settings-nav-link", heading.textContent);
        jump.type = "button";
        // a hidden section (SimpleX on an image without it) hides its link too
        jump.dataset.section = section.id;
        jump.hidden = section.hidden;
        jump.onclick = () => {
          section.scrollIntoView({ behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth", block: "start" });
          heading.focus({ preventScroll: true });
        };
        nav.append(jump);
        links.push([section, jump]);
      }
      content.append(section);
    });
    layout.append(nav, content);
    page.replaceChildren(layout);
    page.onscroll = () => {
      const visible = links.filter(([section]) => !section.hidden);
      const top = page.getBoundingClientRect().top + page.clientTop + 130;
      const current = [...visible].reverse().find(([section]) => section.getBoundingClientRect().top <= top)?.[1] ?? visible[0]?.[1];
      if (current === nav.querySelector('[aria-current="location"]')) return;
      for (const [, button] of links) {
        if (button === current) button.setAttribute("aria-current", "location");
        else button.removeAttribute("aria-current");
      }
      if (current) {
        const button = current.getBoundingClientRect();
        const bounds = nav.getBoundingClientRect();
        if (button.left < bounds.left) nav.scrollLeft -= bounds.left - button.left;
        else if (button.right > bounds.right) nav.scrollLeft += button.right - bounds.right;
      }
    };
    page.onscroll();
  }
  // Each load of settings is an ask (asks.js `settings-load`), and only the
  // latest renders, while settings are shown: an older one that answers
  // last (an action's reload, a second press, Back) read older state, and is
  // dropped (#441). Each visit to settings, from another page (never a
  // reload of them), is an ask too (`settings`): an action's failure is said
  // only in the visit it was pressed in (#439).
  // A read of settings that failed on its way (no answer reached the page, or
  // a gateway's or a deploy's 502, 503, 504) is asked again by itself, calmly
  // (3 s doubling to 30 s, for READ_AGAIN_MS from the first such failure).
  // Until every one answers, settings say what could not be read; then they
  // are drawn again once, as an action's reload draws them. A failure that
  // would come again (a 4xx, a 500) is said as it is (#775: one seat read
  // that never reached the node left "Your seat could not be read" up for
  // good).
  const READ_AGAIN_MS = 8 * 60_000;
  const again = { since: null, wait: 3000, timer: null };
  const passing = (e) => !e?.status || [502, 503, 504].includes(e.status);
  const read = (path) => api("GET", path).then((value) => ({ path, value }), (error) => ({ path, error }));
  function readAgain(ticket, failed) {
    clearTimeout(again.timer);
    if (!failed.length) {
      again.since = null;
      again.wait = 3000;
      return;
    }
    if (!failed.every((r) => passing(r.error))) return;
    again.since ??= Date.now();
    if (Date.now() - again.since >= READ_AGAIN_MS) return;
    again.timer = setTimeout(async () => {
      const current = () => asks.current(ticket) && isOpen();
      if (!current()) return;
      const now = await Promise.all(failed.map((r) => read(r.path)));
      if (!current()) return;
      if (now.some((r) => r.error)) return readAgain(ticket, now.filter((r) => r.error));
      again.since = null;
      again.wait = 3000;
      reopenSettings();
    }, again.wait);
    again.wait = Math.min(again.wait * 2, 30_000);
  }
  // `failed`: what the action that asked for this load says once it renders
  // (a failure's notice, [title, text]).
  async function openSettings(push = true, failed = null) {
    const ticket = asks.ask("settings-load");
    const lost = () => !asks.current(ticket) || !isOpen();
    if (push) at(SETTINGS);
    // settings render with no notice: one of the page they came from stays
    // there, an action that worked takes its earlier failure's away, and
    // one that failed says so once this load renders, if nothing newer (a
    // load, a page, a notice) has come since it began
    const gen = hideNotice();
    const tell = () => {
      if (failed && noticeCurrent(gen)) notice(...failed);
    };
    if (!isOpen()) {
      asks.ask("settings");
      // a visit's reads are its own: asked again from its first failure
      clearTimeout(again.timer);
      again.since = null;
      again.wait = 3000;
    }
    enter();
    const page = $("settings-page");
    page.hidden = false;
    // in the loaded page's own layout, so nothing moves as it loads
    renderSettingsPage(page, [el("p", "muted settings-loading", "Loading…")]);
    entered();
    // a credit pack's Checkout returning, before the ledger is read (its
    // settlement every load awaits, said by the one that renders)
    const billingHelpers = { api, el, section, line, actionLine, usd, reopen: () => reopenSettings(), noSeatSaid, switchForm, support: support(), seatIs };
    const back = await returning(billingHelpers);
    if (lost()) return;
    // with them, the doors its Telegram reads (connections.js), so it is
    // drawn as it is, never a Set up beside a door not read yet
    const [reads] = await Promise.all([Promise.all([
      read("/api/ledger"),
      read("/api/seat"),
      read("/api/connections"),
      read("/api/ledger/uses"),
      read("/api/vault"),
    ]), readConnectors()]);
    if (lost()) return;
    const [ledger, mySeat, linked, uses, vault] = reads.map((r) => r.value ?? null);
    // what failed on its way is read again by itself once these render
    const settle = () => readAgain(ticket, reads.filter((r) => r.error));
    if (mySeat) setGuest(mySeat.guest);
    setSeat(mySeat?.seat ?? null);
    const emails = (person().subjects ?? []).map((x) => x.email).filter(Boolean);
    // who is signed in: their picture, changed from the picture itself (a
    // pencil over it on hover or focus, as an agent's: agent-settings.js),
    // their latest sign-in's email beside it, and signing out, and another
    // account: a seat may wait under another email
    const signout = el("form");
    signout.method = "post";
    signout.action = "/auth/logout";
    const out = el("button", "quiet", "Sign out");
    out.type = "submit";
    signout.append(out);
    const ways = el("span", "settings-actions");
    ways.append(signout, switchForm(SETTINGS));
    // a picture: PNG, JPEG, WebP or GIF, at most 256 KiB (PUT
    // /api/identities/me/picture); none, their email's first letter. The
    // file input stays in reach of the keyboard, unseen, its words the
    // label's name and its tooltip's.
    const words = person().picture ? "Change your picture" : "Add a picture";
    const picture = el("label", "picture profile-picture");
    picture.dataset.tooltip = words;
    const face = el("span", "profile-avatar", (person().email ?? "").trim().charAt(0).toUpperCase() || "?");
    if (person().picture) {
      const img = el("img");
      img.alt = "";
      img.src = person().picture;
      img.onerror = () => img.remove();
      face.append(img);
    }
    const file = el("input");
    file.type = "file";
    file.accept = "image/png,image/jpeg,image/webp,image/gif";
    const over = el("span", "profile-picture-over");
    over.append(icon("rename"));
    picture.append(face, over, el("span", "profile-picture-words", words), file);
    // what became of a picture chosen: saving it, or why it was not taken
    const said = el("p", "profile-said");
    said.setAttribute("role", "status");
    said.hidden = true;
    const email = el("span", "settings-value");
    email.append(person().email ? el("strong", null, person().email) : "—");
    const text = el("div", "profile-text");
    text.append(el("span", "settings-key", "Signed in as"), email, said);
    const info = el("div", "settings-info profile-info");
    info.append(picture, text);
    const control = el("div", "settings-control");
    control.append(ways);
    const who = el("div", "settings-line settings-line-with-action settings-who settings-stack profile");
    who.append(info, control);
    file.onchange = async () => {
      const f = file.files?.[0];
      if (!f) return;
      file.disabled = true;
      said.classList.remove("form-error");
      said.textContent = "Saving your picture…";
      said.hidden = false;
      try {
        await api("PUT", "/api/identities/me/picture", f, f.type);
      } catch (e) {
        said.classList.add("form-error");
        said.textContent = e.message || "That picture was not taken";
        file.disabled = false;
        file.value = "";
        return;
      }
      setPerson(await api("GET", "/api/identities/me"));
      reopenSettings();
    };
    const account = section("Account", who);
    // their sign-ins, when they linked several before linking went (off
    // until WorkOS offers an account picker: docs/api.md, Sign-in)
    if (emails.length > 1) account.append(line("Sign-ins", emails.join(", ")));
    // their old finite.computer agents, when they have any: the move's page
    // (FIN-463), where one said Never to is asked again (none, or no move
    // on this deployment: no line)
    const moves = api("GET", "/api/migrations/offers").then((v) => v.offers ?? [], () => []);
    // the person's seat, credit and org (billing.js), and why agents stop
    const billing = await billingSections(billingHelpers, ledger, mySeat, back);
    if ((await moves).length) {
      const open = el("button", null, "Open");
      open.type = "button";
      open.onclick = () => location.assign("/move");
      account.append(actionLine("Agent upgrades", open));
    }
    account.append(...themeLine(), ...finiteRow(actionLine), legalLinks());
    if (lost()) return;
    // a guest has no agents to stop, nor a computer, skills or connections
    // for them, nor apps to publish: a seat to get comes first, then who they
    // are, then everything that is theirs, to download (what is shared with
    // them, named); Your data is built only by a load that renders, as it
    // reads its export again while one builds
    if (isGuest()) {
      returnSaid(back);
      renderSettingsPage(page, [...billing, account, dataSection({ api, el, section, line, actionLine, isOpen: () => isOpen() }), ...releaseLine(null)]);
      settle();
      return tell();
    }
    const c = getComputer();
    const computer = computerSection(c);
    const drawn = agentsDrawn(linked);
    const agents = section("Agents", ...drawn.out);
    const connections = connectionsSection(linked, uses);
    const secrets = secretsSection ? secretsSection(vault) : null;
    const skills = skillsSection();
    if (lost()) return;
    drawnAgents = { section: agents, linked, roster: rosterOf(), cards: drawn.cards };
    returnSaid(back);
    renderSettingsPage(page, [account, ...billing, computer, agents, skills, connections, ...(secrets ? [secrets] : []), simplexSection(), telegramSection(), slackSection(), buildSection(), dataSection({ api, el, section, line, actionLine, isOpen: () => isOpen() }), ...releaseLine(c)]);
    renderAgentFaces();
    externalCards(agents);
    // a home read that answered while these were built shown now they are in
    paintHomes();
    settle();
    tell();
  }
  const bots = cloudBots({ api, el, line, actionLine, newExternal, load, openChat, isOpen, reopenSettings, allFragments, labelOf, own });
  // A connected bot must remain revocable even after its files change.
  // agent.json only determines which setup to offer while disconnected.
  let externalRead = 0;
  function candidates() {
    const hosted = new Set([...getAgents().values()].map((a) => a.fragment));
    return allFragments().filter((f) => own(f) && f.kind === "agent" && !hosted.has(f.name));
  }
  async function externalCards(section) {
    const read = ++externalRead;
    await Promise.all(candidates().map(async ({ name }) => {
      const current = () => read === externalRead && section.isConnected && isOpen() && candidates().some((f) => f.name === name);
      const path = "/api/f/" + encodeURIComponent(name);
      try {
        const info = await bots.read(name);
        if (!current()) return;
        let cloud = info.state === "connected";
        if (!cloud) {
          const spec = await api("GET", path + "/file?path=agent.json").catch((e) => {
            if (e.status !== 404) throw e;
          });
          cloud = spec?.connection === "cloud";
          if (!current() || spec?.runtime !== "external" || (!person()?.platformAgents && !cloud)) return;
        }
        const a = { fragment: name, identity: info.identity, cloud, info };
        const [card, said] = cardOf(a, [], true);
        section.querySelector("[data-no-agents]")?.remove();
        section.insertBefore(card, section.querySelector(".agent-add-open, .cloud-add"));
        card.after(said);
        renderAgentFaces();
      } catch {
        if (current()) section.append(el("p", "muted", "Couldn’t load the external agent. Reload to try again."));
      }
    }));
  }

  // Both the local relay and cloud setup begin with a detached agent.
  // Keep a completed create through a failed file, face or list request.
  // Retrying the form resumes that agent, even if its file is still missing.
  let creating;
  async function newExternal({ name, role, cloud = false }) {
    const owner = person().id;
    if (creating?.owner !== owner || creating.title !== name || creating.cloud !== cloud) {
      const label = freeLabel(slug(name));
      const { name: fragment } = await api("POST", "/api/fragments", { label, template: "agent", title: name });
      creating = { owner, fragment, title: name, cloud };
    }
    const { fragment } = creating;
    const files = [{ path: "agent.json", text: JSON.stringify({ runtime: "external", connection: cloud ? "cloud" : undefined }) }];
    await api("POST", "/api/f/" + fragment + "/files", { key: "external", message: "Run externally", files });
    if (role) await api("PUT", "/api/f/" + fragment + "/face", { role });
    await load();
    creating = null;
    return { fragment, title: name };
  }

  function pairExternal({ fragment, title }) {
    const dialog = el("dialog", "rename-agent agent-dialog");
    dialog.id = "pair-agent";
    dialog.setAttribute("aria-labelledby", "pair-title");
    const heading = el("h2", null, "Pair " + title);
    heading.id = "pair-title";
    const form = el("form");
    const body = el("div");
    const error = el("p", "form-error");
    error.setAttribute("role", "alert");
    const actions = el("div", "rename-actions");
    const cancel = el("button", null, "Close");
    cancel.type = "button";
    cancel.onclick = () => dialog.close();
    const submit = el("button", null, "Continue");
    submit.type = "submit";
    actions.append(cancel, submit);
    form.append(heading, body, error, actions);
    dialog.append(form);
    document.body.append(dialog);
    dialog.onclose = () => {
      dialog.remove();
      if (isOpen()) load().then(() => reopenSettings()).catch(() => {});
    };
    dialog.showModal();
    let step;
    const run = async () => {
      if (submit.disabled) return;
      submit.disabled = true;
      error.hidden = true;
      try { await step(); }
      catch (e) { error.textContent = e.message; error.hidden = false; }
      finally { submit.disabled = false; }
    };
    form.onsubmit = (event) => { event.preventDefault(); run(); };
    body.append(el("p", null, "Preparing a private chat…"));
    submit.textContent = "Try again";
    step = async () => {
      const { identity } = await api("PUT", "/api/platform/agents/" + fragment + "/identity", {});
      if (!dialog.open) return;
      const label = labelOf(fragment) + "-link";
      const linked = allFragments().find((f) => f.kind === "chat" && own(f) && labelOf(f.name) === label && f.agents?.includes(identity));
      const chat = linked?.name ?? (await api("POST", "/api/fragments", { label, title, template: "chat", agent: identity })).name;
      if (!dialog.open) return;
      const path = "/auth/agent/" + identity + "/";
      const command = el("input");
      command.readOnly = true;
      command.value = ["fragment-relay", "pair", location.origin, fragment, identity, chat].join(" ");
      command.setAttribute("aria-label", "Relay command");
      const copy = el("button", "quiet pair-copy", "Copy command");
      copy.type = "button";
      copy.onclick = async () => {
        try { await navigator.clipboard.writeText(command.value); copy.textContent = "Copied"; }
        catch { command.select(); }
      };
      const code = el("input");
      code.id = "pair-code";
      code.placeholder = "XXXX-XXXX";
      code.autocomplete = "off";
      code.required = true;
      const labelEl = el("label", null, "Code from the relay");
      labelEl.htmlFor = code.id;
      const enterCode = () => {
        body.replaceChildren(el("p", null, "Run this command on the computer that will answer as " + title + "."), command, copy, labelEl, code,
          el("p", null, "Use only a code from your own relay. It expires in 10 minutes."));
        code.focus();
        submit.textContent = "Check code";
        step = async () => {
          const typed = code.value.trim();
          const { key } = await api("POST", path + "check", { code: typed });
          const back = el("button", "quiet", "Change code");
          back.type = "button";
          back.onclick = () => { if (!submit.disabled) { error.hidden = true; enterCode(); } };
          body.replaceChildren(el("p", null, "Compare this key with the one on your relay."), el("strong", null, "Key …" + key.slice(-12)),
            el("p", null, "This computer can act as " + title + " wherever the agent has access. You can revoke its key in Settings."), back);
          submit.textContent = "Pair agent";
          step = async () => {
            await api("POST", path + "approve", { code: typed, key });
            if (!dialog.open) return;
            body.replaceChildren(el("p", null, "Leave the relay running on its computer. To ask for a reply, @mention the agent in this chat."));
            heading.textContent = title + " is paired";
            submit.textContent = "Open chat";
            step = async () => { await load(); if (dialog.open) { dialog.close(); openChat(chat); } };
          };
        };
      };
      enterCode();
    };
    run();
  }

  function externalCard(a, row) {
    const box = el("div", "agent-setting");
    box.dataset.agent = a.fragment;
    const keys = el("div");
    keys.setAttribute("aria-live", "polite");
    const path = "/api/identities/" + encodeURIComponent(a.identity);
    const button = (label, action, click) => {
      const b = el("button", "quiet", label);
      b.type = "button";
      b.dataset[action] = "";
      b.onclick = click;
      return b;
    };
    // The fragment's own key is never a disconnect target. Show each
    // additional key separately so a disconnect only revokes that key.
    function show(view) {
      if (view.kind !== "agent" || view.id !== a.identity || view.owner !== person().id) throw new Error();
      const live = view.keys.filter((k) => k.revokedAt == null);
      const active = live.filter((k) => k.npub !== a.identity);
      keys.replaceChildren(line("External agent · Experimental", active.length ? "Authorized" : "Disconnected", button("Refresh", "refresh", () => refresh())));
      for (const { npub } of active) {
        const label = "Key …" + npub.slice(-8);
        if (live.length === 1) {
          keys.append(line(label, "Pair another key before revoking the last one."));
          continue;
        }
        const entry = line("Runs on another computer", label, button("Disconnect", "disconnect", () => {
          const cancel = button("Cancel", "cancel", () => show(view));
          const confirm = button("Revoke key", "confirm", () => refresh(npub));
          entry.replaceWith(actionLine("Revoke key …" + npub.slice(-8) + "? Existing chats stay here.", cancel, confirm));
        }));
        keys.append(entry);
      }
    }
    async function refresh(revoke) {
      keys.replaceChildren(el("p", "muted", "Checking authorization…"));
      try {
        const view = revoke
          ? await api("DELETE", path + "/keys/" + encodeURIComponent(revoke))
          : await api("GET", path);
        show(view);
      } catch {
        keys.replaceChildren(line("External agent · Experimental", "Couldn’t verify access.", button("Try again", "refresh", () => refresh())));
      }
    }
    const pair = button("Pair relay", "pair", () => pairExternal({ fragment: a.fragment, title: allFragments().find((f) => f.name === a.fragment)?.title || labelOf(a.fragment) }));
    row.querySelector(".settings-control").append(pair);
    box.append(row, keys);
    refresh();
    return box;
  }

  // Settings' Agents, as drawn (`agentsDrawn`): its section, the connections
  // its model picks offer, the roster it drew and each agent's card, so a
  // roster that changes while settings are shown is drawn again in place
  // (`agentsChanged`)
  let drawnAgents = null;
  const rosterOf = () => [...getAgents().values()].map((a) => a.fragment).join(" ") + "|" + candidates().map((f) => f.name).join(" ");
  // An agent's card in Settings' Agents (its summary a box of one size:
  // agent-settings.js `SETTINGS_READ_MS`), and the line its picture and
  // name say what came of a change on: [card, said].
  function cardOf(a, modeled, external = false) {
    const name = el("span", "settings-agent-name");
    name.dataset.agentFace = a.fragment;
    const [actions, said, renameIt, pictures, picture] = faceControls(a);
    // its picture's pencil over its picture, and its pencil and Remove
    // picture beside its name, all outside the name: renderAgentFaces
    // redraws it (its picture and its title)
    const face = el("span", "agent-face-edit");
    face.append(name, picture);
    const title = el("span", "settings-agent-title");
    title.append(face, renameIt, pictures);
    if (external) return [a.cloud ? bots.card(a, actionLine(title)) : externalCard(a, actionLine(title)), said];
    // its profile, where its runtime offers one (agent-runtimes.js)
    const row = markOffer(el("button", "row", "Open"), a.fragment, "profile");
    row.type = "button";
    row.onclick = () => openApp(a.fragment);
    // its own skills: its fragment's skills/, in its files, where its
    // runtime reads them (Paul, 2026-11-04: no copy, no move, and none
    // of this in the Edit dialog)
    const skills = markOffer(el("button", "row", "Skills"), a.fragment, "skills");
    skills.type = "button";
    skills.dataset.skillsFor = a.fragment;
    skills.onclick = () => openFiles(a.fragment, "skills/");
    return [agentSettings(a, actionLine(title, actions, skills, row), modeled), said];
  }
  // What Settings' Agents holds under its heading (`out`): each agent's
  // card, the one `kept` for it when there is one (`cardsFor`), and New
  // agent; and the cards it holds, by agent (`cards`).
  function agentsDrawn(linked, kept = new Map()) {
    const mine = [...getAgents().values()];
    // the models a provider the person connected offers (its own credit pays)
    const modeled = (linked?.providers ?? []).filter((p) => p.models?.length && p.state === "set");
    const cards = cardsFor(mine, kept, (a) => cardOf(a, modeled));
    const out = [];
    if (mine.length && modeled.length) out.push(say("Each agent runs on the platform's own model, included in your credit, unless you pick one of a provider you connected, which your account there pays for."));
    if (mine.length) out.push(...mine.flatMap((a) => cards.get(a.fragment)), ...addAgentForm());
    else {
      const empty = el("p", "muted", "None yet.");
      empty.dataset.noAgents = "";
      out.push(empty);
      if (person()?.platformAgents) out.push(...addAgentForm());
    }
    out.push(bots.add());
    return { out, cards };
  }
  // The roster changed (shell.js `load`): settings shown draw their Agents
  // again, in place under its heading, nothing else read again. An agent
  // still there keeps its card, as it is (its reads, its Edit open, a save
  // on its way); one come has a card of its own, one gone loses its (its
  // Edit closed, its late answers dropped: agent-settings.js `editTenancy`): what
  // is under them moves, as that is a change, while a card's own reads
  // never move anything.
  function agentsChanged() {
    secretsChanged?.();
    const d = drawnAgents;
    if (!isOpen() || !d?.section.isConnected) return;
    const roster = rosterOf();
    if (roster === d.roster) return;
    const drawn = agentsDrawn(d.linked, d.cards);
    // an agent gone: its card retired, its Edit closed if open
    for (const [agent, [card]] of d.cards) if (!drawn.cards.has(agent)) card.retire();
    Object.assign(d, { roster, cards: drawn.cards });
    d.section.replaceChildren(d.section.querySelector(":scope > h2"), ...drawn.out);
    externalCards(d.section);
    renderAgentFaces();
    paintHomes();
  }
  // An action's reload of settings, only while they are shown: an answer that
  // comes once the person has gone to a chat leaves them there, and says
  // nothing there (#439). `failed`: openSettings'.
  async function reopenSettings(failed = null) {
    if (isOpen()) await openSettings(false, failed);
  }

  // Building with a coding agent: one prompt that names this platform's
  // /llms.txt (its handoff: the install, `fragment login --host` here, the
  // manual), copied into Claude Code or Codex with what to build: one line,
  // quiet, its Copy a copy icon at its end (a check once copied; its words,
  // Copy and Copied, its label and its tooltip's). The install line stays,
  // folded, for whoever runs it themselves.
  function buildSection() {
    const prompt = el("input", "build-prompt");
    prompt.id = "build-prompt";
    prompt.type = "text";
    prompt.spellcheck = false;
    prompt.setAttribute("aria-label", "A prompt for your coding agent");
    prompt.value = `Read ${location.origin}/llms.txt and help me build: `;
    const copy = el("button", "icon-button build-copy");
    copy.type = "button";
    copy.dataset.action = "copy-prompt";
    const word = el("span", "build-copy-word");
    const shows = (copied) => {
      word.textContent = copied ? "Copied" : "Copy";
      copy.setAttribute("aria-label", copied ? "Copied" : "Copy the prompt");
      copy.replaceChildren(icon(copied ? "check" : "copy"), word);
    };
    shows(false);
    const field = el("div", "build-prompt-field");
    field.append(prompt, copy);
    // a clipboard that refuses (no permission, a webview's, none at all) is
    // said under the prompt, which is selected to copy by hand; Copy stays
    // Copy, to try again (#438)
    const said = el("p", "form-error");
    said.id = "build-prompt-said";
    said.setAttribute("role", "status");
    said.hidden = true;
    // each press, numbered: one that answers after a newer press changes
    // nothing (that one says how it went)
    let presses = 0;
    copy.onclick = async () => {
      const mine = ++presses;
      said.hidden = true;
      try {
        await navigator.clipboard.writeText(prompt.value);
      } catch {
        if (mine !== presses) return;
        shows(false);
        said.textContent = "Couldn't copy it. The prompt is selected: copy it yourself (Ctrl+C, or ⌘C on a Mac).";
        said.hidden = false;
        prompt.focus();
        prompt.select();
        return;
      }
      if (mine !== presses) return;
      shows(true);
      setTimeout(() => {
        if (mine === presses) shows(false);
      }, 1500);
    };
    // a command to run, its Copy a copy icon in its corner (a check once
    // copied); a clipboard that refuses selects it, to copy by hand
    const command = (text) => {
      const pre = el("pre", "command", text);
      const button = el("button", "icon-button command-copy");
      button.type = "button";
      const showing = (copied) => {
        button.setAttribute("aria-label", copied ? "Copied" : "Copy the command");
        button.replaceChildren(icon(copied ? "check" : "copy"));
      };
      showing(false);
      let pressed = 0;
      button.onclick = async () => {
        const mine = ++pressed;
        try {
          await navigator.clipboard.writeText(text);
        } catch {
          const range = document.createRange();
          range.selectNodeContents(pre);
          getSelection()?.removeAllRanges();
          getSelection()?.addRange(range);
          return;
        }
        showing(true);
        setTimeout(() => mine === pressed && showing(false), 1500);
      };
      const block = el("div", "command-block");
      block.append(pre, button);
      return block;
    };
    // its fold: a chevron that turns as it opens
    const fold = el("summary");
    fold.append(icon("caret"), "Install it yourself");
    const yourself = el("details", "settings-install");
    yourself.append(
      fold,
      say("On macOS or Linux (on Windows, in WSL), then pair it with you:"),
      command(`${install(location.origin)}\nfragment login --host ${location.origin}`),
      say("To give Claude Code its skill:"),
      command(SKILL),
    );
    const about = say("Paste this into your coding agent and finish the sentence: it sets up the `fragment` command line itself, and you approve it here once.");
    about.classList.add("muted");
    return section("Build with Claude Code or Codex", about, field, said, yourself);
  }

  // ---- skills (decision 17): the managed set, the person's skills fragment's
  // (the platform's release, which their computers install for every agent),
  // opened from one row (Paul, 2026-11-04). Each agent's own are its
  // fragment's skills/, opened from its item in Agents. ----
  // one labelled `skills` first, else the first by name, as the computers
  // pick (hermes-boot's skills.rs `pick`)
  const skillsFragmentOf = () => {
    const theirs = allFragments().filter((f) => f.kind === "skills" && own(f)).sort((x, y) => (x.name < y.name ? -1 : x.name > y.name ? 1 : 0));
    return theirs.find((f) => f.name.slice(0, f.name.lastIndexOf("--")) === "skills") ?? theirs[0];
  };
  // The person's skills fragment, made from the blessed template when they
  // have none: at setup, as their default agent is, or from settings' Skills
  // for a person without one (deleted, or set up before 2026-10-03).
  // One made at a time, whoever asks meanwhile waiting for it; and then
  // the one the computers pick, should there be two.
  let makingSkills = null;
  async function skillsFragment() {
    const have = skillsFragmentOf();
    if (have) return have.name;
    makingSkills ??= (async () => {
      try {
        const made = await api("POST", "/api/fragments", { label: freeLabel("skills"), template: "skills" });
        await load();
        return skillsFragmentOf()?.name ?? made.name;
      } finally {
        makingSkills = null;
      }
    })();
    return makingSkills;
  }
  // Skills: one row as Computer's are (its label, a short line under it,
  // Open with an icon). Open is the Skills page (skills-page.js), which
  // makes the person's skills fragment from the blessed template when they
  // have none: what their agents know, and the optional skills they switch
  // on. Only our Hermes image installs them (docs/computers.md, "Skills and
  // the CLI")
  function skillsSection() {
    const s = section("Skills");
    s.id = "settings-skills";
    const mine = skillsFragmentOf();
    if (mine) s.dataset.fragment = mine.name;
    const words = el("span", null, "Open");
    const open = el("button", "quiet with-icon");
    open.type = "button";
    open.dataset.action = "open-skills";
    open.append(icon("folder"), words);
    open.onclick = () => openSkills();
    const row = el("div", "settings-line settings-line-with-action");
    const info = el("div", "settings-info");
    info.append(el("span", "settings-key", "Skills"), el("span", "settings-value settings-sub", "What your agents know how to do, and more to turn on."));
    const control = el("div", "settings-control");
    control.append(open);
    row.append(info, control);
    s.append(row);
    return s;
  }
  return { openSettings, reopenSettings, agentsChanged, skillsFragment, newExternal, pairExternal };
}
