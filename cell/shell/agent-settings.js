import { avatar } from "./agent-identity.js";
import { icon } from "./icons.js";
import { providerLabel } from "./connections.js";

// The runtimes a new agent may be made on (Settings' New agent), each as its
// Runs on names it; one alone, Add asks nothing. Claude Code is left out for now
// (Paul, 2026-11-03): its install and self-update grew a computer's /data
// past its disk, and Skyler's computer could not start. An agent already on
// Claude Code runs, shows and chats as before. To offer it again, add back
// ["claude", "Claude Code"].
export const NEW_AGENT_RUNTIMES = [["hermes", "Hermes"]];
// An operator's choice, while the deployment runs agents on the platform
// (`GET /api/identities/me`'s `platformAgents`; docs/cloudflare-v1.md,
// decision 15): Claude Code too, and the platform's own runtime, which
// needs no computer.
export const OPERATOR_RUNTIMES = [["hermes", "Hermes"], ["claude", "Claude Code"], ["finite", "FiniteAgent"]];
// A Claude agent's model and thinking (agent.json `claude`), as the bridge
// reads them (images/bridge, Claude's `--model` and `--effort`): Claude
// Code's own aliases and levels; none is Claude Code's default.
export const CLAUDE_MODELS = [["", "Claude's default"], ["fable", "Fable"], ["opus", "Opus"], ["sonnet", "Sonnet"], ["haiku", "Haiku"]];
export const CLAUDE_EFFORTS = [["", "Claude's default"], ["low", "Low"], ["medium", "Medium"], ["high", "High"], ["xhigh", "Extra high"], ["max", "Max"]];
const CLAUDE_SAVED = "Saved: it applies from its next message, within a minute.";
// agent.json's `claude`, an object or none
export const claudeSettings = (j) => (j?.claude && typeof j.claude === "object" && !Array.isArray(j.claude) ? j.claude : {});
// Sets `field` of agent.json `next`'s `claude` to `value` (none: Claude
// Code's default, the field gone, and `claude` gone with its last field),
// the other kept; whether that changed anything.
export function claudeSet(next, field, value) {
  const was = claudeSettings(next);
  if ((was[field] ?? null) === value) return false;
  const claude = { ...was };
  if (value) claude[field] = value;
  else delete claude[field];
  if (Object.keys(claude).length) next.claude = claude;
  else delete next.claude;
  return true;
}
// An agent's role, at most (proto's `ROLE_MAX_CHARS`), and the agents one
// computer runs (the cell's `AGENTS_MAX`): copies, each held to its source
// by a host test (xtask/src/guards.rs, `the_shell_copies_its_limits`).
const ROLE_MAX_CHARS = 48;
const AGENTS_MAX = 16;

// How long an agent's card waits for its settings (its agent.json) before
// saying they could not be read. The card is drawn at once, its summary a
// box of one size (shell.css, `.agent-summary`), so neither a read that
// answers nor one that does not moves anything or holds anything else up
// (FIN-424).
export const SETTINGS_READ_MS = 10_000;
// `read(signal)`'s answer, or null once `ms` pass first, its request
// aborted; null too for a read that fails. `after(ms, f)` arms the
// deadline and answers what disarms it: a timer, or a test's own.
export function readWithin(read, ms, after = (wait, f) => { const t = setTimeout(f, wait); return () => clearTimeout(t); }) {
  const stop = new AbortController();
  return new Promise((resolve) => {
    const disarm = after(ms, () => { stop.abort(); resolve(null); });
    read(stop.signal).then((v) => { disarm(); resolve(v); }, () => { disarm(); resolve(null); });
  });
}

// Settings' cards for `roster` (each agent's, by fragment, in its order):
// the one `kept` for an agent still there, the same card, its reads and
// its Edit with it; one made (`make`) for an agent come. An agent gone has
// none (FIN-424: Settings' Agents drawn again as the roster changes).
export function cardsFor(roster, kept, make) {
  return new Map(roster.map((a) => [a.fragment, kept.get(a.fragment) ?? make(a)]));
}

// Who the one Edit dialog is lent to (FIN-424, #1090): `current()` is the
// dialog and its slot, once made. A card lends it its fields (`lend`), given
// back as it closes; a card whose agent is gone (`retire`) closes it and
// empties it if it holds that card's, and gets none of its fields back; and
// a read or a save of a retired card that answers after (`whileLive`) never
// does: nothing of an agent removed, in another tab, says it was saved or
// can be edited again.
// New private agent's ask (`newAgentDialog`): one at a time, and its
// answer goes somewhere only while the dialog that asked still wants it
// (`still`: open, its form shown) and has not dropped it since (`drop`:
// dismissed, or its form sent for another agent). A dropped ask still out
// holds the next one back until it settles: the door's next invite for the
// person replaces the one before, so an older ask reaching the door after a
// newer one would leave the newer's link dead. Once it goes (`go`), it
// stays asked: the page is leaving.
export function privateAsker(ask, go, said) {
  let asking = null;
  let wanted = null;
  return {
    pending: () => asking !== null,
    drop() {
      wanted = null;
    },
    async press(still) {
      if (asking) return;
      const attempt = (asking = wanted = {});
      const ours = () => wanted === attempt && still();
      try {
        const { url } = await ask();
        if (ours()) return go(url);
      } catch (e) {
        if (ours()) said(e.message);
      }
      asking = null;
      if (wanted === attempt) wanted = null;
    },
  };
}

export function editTenancy(current) {
  let tenant = null;
  const gone = new WeakSet();
  const never = new Promise(() => {});
  return {
    lend(card, giveBack) {
      tenant = card;
      current().dialog.onclose = () => {
        if (tenant === card) tenant = null;
        if (!gone.has(card)) giveBack();
      };
    },
    retire(card) {
      gone.add(card);
      if (tenant !== card) return;
      tenant = null;
      const d = current();
      d.slot.replaceChildren();
      if (d.dialog.open) d.dialog.close();
    },
    whileLive: (card, p) => p.then((v) => (gone.has(card) ? never : v), (e) => (gone.has(card) ? never : Promise.reject(e))),
  };
}

export function createAgentSettings({ api, el, seg, byName, agentFace, titleOf, agents, named, rename, retitle, load, nameScreen, renderNames, computer, computerIs, homePicker, addAgent, primaryAgent, chats, agentsOwnChat, own, me }) {
  // ---- an agent's name and picture (docs/api.md, "An agent's name and
  // picture"): its face's title (`retitle`) and its avatar.png, a commit to
  // main, which shows it with no deploy. Every page and the platform show
  // it by them; the rows here follow the list. ----
  const AGENT_PICTURE = "avatar.png";
  // What the platform takes (fragment_core::face): a PNG, JPEG, WebP or GIF
  // of at most 256 KiB. A larger one, or any other image the browser reads,
  // is drawn again at most PICTURE_PX square: a PNG, else a JPEG, that fits.
  const PICTURE_MAX_BYTES = 256 * 1024;
  const PICTURE_PX = 512;
  async function pictureOf(file) {
    if (file.size <= PICTURE_MAX_BYTES && /^image\/(png|jpeg|webp|gif)$/.test(file.type)) return file;
    let bitmap;
    try {
      bitmap = await createImageBitmap(file);
    } catch {
      throw new Error("That file is not a picture: choose a PNG, JPEG, WebP or GIF.");
    }
    const scale = Math.min(1, PICTURE_PX / Math.max(bitmap.width, bitmap.height));
    const canvas = el("canvas");
    canvas.width = Math.max(1, Math.round(bitmap.width * scale));
    canvas.height = Math.max(1, Math.round(bitmap.height * scale));
    canvas.getContext("2d").drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    for (const [type, quality] of [["image/png"], ["image/jpeg", 0.9], ["image/jpeg", 0.7]]) {
      const blob = await new Promise((done) => canvas.toBlob(done, type, quality));
      if (blob && blob.size <= PICTURE_MAX_BYTES) return blob;
    }
    throw new Error("That picture stays over 256 KiB however it is drawn: choose a smaller one.");
  }
  async function base64Of(blob) {
    const bytes = new Uint8Array(await blob.arrayBuffer());
    let text = "";
    for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    return btoa(text);
  }
  // The agent's picture from `file`, or none (null).
  async function setPicture(agent, file) {
    const write = file ? { path: AGENT_PICTURE, base64: await base64Of(await pictureOf(file)) } : { path: AGENT_PICTURE, delete: true };
    await api("POST", `/api/f/${seg(agent)}/files`, { message: file ? "its picture" : "no picture", files: [write] });
  }
  // An agent removed (FIN-250): the chats it is the last live agent of are
  // archived first, so they are in History, read and continued with another
  // agent (its membership kept, so its words stay its), and then its
  // fragment is deleted: it leaves its computer, and its routines (its own
  // schedules) stop with it (docs/api.md, DELETE /api/f/{name}). Archived
  // first: a delete that fails leaves it as it was but for those chats,
  // which Remove again finds archived, and the person can unarchive.
  async function removeAgent(a) {
    const live = liveOwn();
    const last = [];
    for (const f of chats().filter((f) => own(f) && !f.archived && (f.agents ?? []).includes(a.identity))) {
      if (!(await keepsAnAgent(f, a, live))) last.push(f);
    }
    for (const f of last) await api("PUT", `/api/fragments/${seg(f.name)}/archived`, { archived: true });
    await api("DELETE", `/api/f/${seg(a.fragment)}`);
    await load();
  }
  // The person's own agents still theirs: run by their computer and in
  // their list (one removed leaves the list at once, its computer a moment
  // after: Continue's boundary too).
  const liveOwn = () => new Set([...agents().values()].filter((x) => x.fragment && byName(x.fragment)).map((x) => x.identity));
  // Whether `chat` keeps a live agent once `a` is gone: one of theirs still
  // theirs, or another person's. A chat's agents are its agent members,
  // and a removed agent keeps its membership (for whose words were its), so
  // one not live of theirs is told from another person's by the chat's
  // members' owners, asked only then.
  async function keepsAnAgent(chat, a, live) {
    const others = (chat.agents ?? []).filter((id) => id !== a.identity);
    if (others.some((id) => live.has(id))) return true;
    if (!others.length) return false;
    const { members = [] } = await api("GET", `/api/f/${seg(chat.name)}/members`);
    const mine = me()?.id;
    return members.some((m) => m.kind === "agent" && others.includes(m.principal) && !!m.owner && m.owner !== mine);
  }
  // Whether an agent may be removed here: one of several, never the main
  // agent (the first of theirs, whom new chats go to).
  const removable = (a) => {
    const live = liveOwn();
    return live.has(a.identity) && live.size > 1 && primaryAgent()?.fragment !== a.fragment;
  };
  // An agent's row's Remove agent (asked once more, saying what it does),
  // a line that says what they did or why not, and what the row puts beside
  // its name: its Rename, a pencil, as the Apps page puts one beside an
  // app's (apps-page.js); its picture's Add and Change, a pencil over the
  // picture itself, shown on hover or focus, its tooltip saying which; and
  // its Remove, beside the name while it has one.
  function faceControls(a) {
    const said = el("p", "muted agent-face-said");
    said.hidden = true;
    const tell = (text) => {
      said.textContent = text;
      said.hidden = !text;
    };
    const renameIt = el("button", "app-title-edit agent-rename");
    renameIt.type = "button";
    // (its name as it is now: renamed elsewhere, it follows)
    named(renameIt, a.fragment, (t) => `Rename ${t}`, "aria-label");
    renameIt.append(icon("rename"));
    renameIt.dataset.renameAgent = a.fragment;
    renameIt.onclick = () => rename(a.fragment);
    // the file input stays in reach of the keyboard, unseen: its focus shows
    // the pencil and the tooltip; its words (Add a picture, Change picture)
    // are the label's name, read aloud, and the tooltip's (renderAgentFaces)
    const picture = el("label", "agent-picture-edit");
    const label = el("span", "agent-picture-said");
    label.dataset.pictureLabel = a.fragment;
    const file = el("input");
    file.type = "file";
    file.accept = "image/png,image/jpeg,image/webp,image/gif";
    file.dataset.pictureFor = a.fragment;
    picture.append(icon("rename"), label, file);
    const remove = el("button", "quiet", "Remove picture");
    remove.type = "button";
    remove.dataset.pictureRemove = a.fragment;
    const change = async (chosen) => {
      for (const b of [renameIt, remove, file]) b.disabled = true;
      tell(chosen ? "Saving its picture…" : "Taking its picture away…");
      try {
        await setPicture(a.fragment, chosen);
        tell("");
        await load();
      } catch (e) {
        tell(e.message);
      } finally {
        for (const b of [renameIt, remove, file]) b.disabled = false;
        file.value = "";
      }
    };
    file.onchange = () => file.files?.[0] && change(file.files[0]);
    remove.onclick = () => change(null);
    const pictures = el("span", "agent-picture-actions");
    pictures.append(picture, remove);
    const actions = el("span", "agent-face-actions");
    if (removable(a)) {
      const ask = el("button", "quiet", "Remove agent");
      ask.type = "button";
      ask.dataset.removeAgent = a.fragment;
      ask.onclick = () => {
        const what = el("span", "muted agent-remove-what", "Its chats go to History. Its routines stop.");
        const sure = el("button", "quiet", `Remove ${titleOf(a.fragment)}`);
        sure.type = "button";
        sure.dataset.removeAgentSure = a.fragment;
        const cancel = el("button", "quiet", "Cancel");
        cancel.type = "button";
        cancel.onclick = () => actions.replaceChildren(ask);
        sure.onclick = async () => {
          for (const b of [sure, cancel]) b.disabled = true;
          tell(`Removing ${titleOf(a.fragment)}…`);
          try {
            await removeAgent(a);
            // its row goes with it
            const row = document.querySelector(`.agent-setting[data-agent="${CSS.escape(a.fragment)}"]`);
            row?.nextElementSibling === said && said.remove();
            row?.remove();
          } catch (e) {
            tell(e.message);
            actions.replaceChildren(ask);
          }
        };
        actions.replaceChildren(what, sure, cancel);
      };
      actions.append(ask);
    }
    return [actions, said, renameIt, pictures, picture];
  }
  // Settings' agent rows as the list says now: each one's face and name, and
  // whether it has a picture to change or remove; and its open screens. The
  // names its other controls carry are `named`'s.
  function renderAgentFaces() {
    for (const f of document.querySelectorAll("iframe[data-screen]")) nameScreen(f);
    for (const name of document.querySelectorAll("[data-agent-face]")) {
      const fragment = name.dataset.agentFace;
      const id = [...agents().values()].find((a) => a.fragment === fragment)?.identity ?? null;
      const face = agentFace(fragment, id);
      const shown = JSON.stringify([face.picture, titleOf(fragment)]);
      if (name.dataset.shown === shown) continue;
      name.dataset.shown = shown;
      name.replaceChildren(avatar(face, "small"), titleOf(fragment));
    }
    for (const label of document.querySelectorAll("[data-picture-label]")) {
      label.textContent = byName(label.dataset.pictureLabel)?.picture ? "Change picture" : "Add a picture";
      label.closest(".agent-picture-edit")?.setAttribute("data-tooltip", label.textContent);
    }
    for (const remove of document.querySelectorAll("[data-picture-remove]")) remove.hidden = !byName(remove.dataset.pictureRemove)?.picture;
    renderNames();
  }

  // ---- an agent's settings in Settings' Agents: its row, then its
  // agent.json's picks, read once for them all. Each pick is written as the
  // others are, one write at a time (each reads what the one before wrote),
  // and put live, as its name and picture are: its computer reads main, its
  // page live (`__file`), and both then say the same. Its computer reads
  // agent.json again within seconds and runs its next turn so. A pick is
  // written only onto agent.json as it is now, read just before (none there,
  // 404, is nothing to keep): a read that fails otherwise writes nothing and
  // says so, so no other setting of the agent (its tier, its model) is lost.
  const agentJson = (agent, signal) => api("GET", `/api/f/${seg(agent)}/file?path=agent.json`, undefined, undefined, signal);
  const UNREAD_SETTINGS = "Couldn't read this agent's settings, so nothing was changed. Try again.";
  // One write of an agent's agent.json at a time, each on what the one before
  // wrote: `change` sets its pick on what agent.json holds now (its route
  // kept, or none: the deployment's default), and says what changed.
  const agentJsonWrites = new Map();
  function writeAgentJson(agent, change) {
    const written = (agentJsonWrites.get(agent) ?? Promise.resolve()).catch(() => {}).then(async () => {
      const now = await agentJson(agent).catch((e) => {
        if (e.status === 404) return {};
        throw new Error(UNREAD_SETTINGS);
      });
      const next = { ...now };
      const message = change(next);
      // (none: as it is already, so nothing written)
      if (message === null) return;
      await api("POST", `/api/f/${seg(agent)}/files`, { message, files: [{ path: "agent.json", text: JSON.stringify(next, null, 2) + "\n" }] });
      await api("POST", `/api/f/${seg(agent)}/deploy`, {});
    });
    agentJsonWrites.set(agent, written);
    return written;
  }
  // ---- an agent's role (its face's; Paul, 2026-10-30): the tag its chats'
  // rows show beside its name, one source, set as its name is; a role taken
  // away ("") is none. The rows follow the list, never this field. ----
  const setRole = (agent, role) => api("PUT", `/api/f/${seg(agent)}/face`, { role });
  // ---- an agent's name and picture in its Edit dialog, written as they
  // change, as its other fields are: its name its face's title (as Rename
  // sets it: fragment-title.js `retitle`), none or as it was
  // changing nothing; its picture chosen there, or taken away
  // (`setPicture`). Neither is said in its summary, which its card's
  // header shows ----
  function nameField(a, said) {
    const field = el("input", "agent-name-field");
    field.type = "text";
    field.maxLength = 48;
    field.dataset.nameFor = a.fragment;
    field.value = titleOf(a.fragment);
    named(field, a.fragment, (t) => `${t}'s name`, "aria-label");
    field.onchange = async () => {
      const title = field.value.trim();
      if (!title || title === titleOf(a.fragment)) {
        field.value = titleOf(a.fragment);
        return;
      }
      field.disabled = true;
      said.textContent = "Saving…";
      try {
        await retitle(a.fragment, title);
        said.textContent = "Saved.";
        await load();
      } catch (e) {
        said.textContent = e.message;
        field.value = titleOf(a.fragment);
      } finally {
        field.disabled = false;
      }
    };
    const label = settingLabel("Name", field);
    label.dataset.summary = "skip";
    return label;
  }
  function pictureField(a, said) {
    const row = el("div", "agent-model-label agent-picture-field");
    row.dataset.summary = "skip";
    const shown = el("span", "agent-picture-shown");
    const choose = el("label", "quiet");
    const words = el("span");
    const file = el("input");
    file.type = "file";
    file.accept = "image/png,image/jpeg,image/webp,image/gif";
    file.hidden = true;
    choose.append(words, file);
    const remove = el("button", "quiet", "Remove picture");
    remove.type = "button";
    const draw = () => {
      shown.replaceChildren(avatar(agentFace(a.fragment, a.identity)));
      const has = !!byName(a.fragment)?.picture;
      words.textContent = has ? "Change picture" : "Add a picture";
      remove.hidden = !has;
    };
    draw();
    const change = async (chosen) => {
      file.disabled = remove.disabled = true;
      said.textContent = chosen ? "Saving its picture…" : "Taking its picture away…";
      try {
        await setPicture(a.fragment, chosen);
        said.textContent = "Saved.";
        await load();
        draw();
      } catch (e) {
        said.textContent = e.message;
      } finally {
        file.disabled = remove.disabled = false;
        file.value = "";
      }
    };
    file.onchange = () => file.files?.[0] && change(file.files[0]);
    remove.onclick = () => change(null);
    const buttons = el("span", "agent-picture-buttons");
    buttons.append(shown, choose, remove);
    row.append(el("span", "settings-key", "Picture"), buttons);
    row.redraw = draw;
    return row;
  }
  function roleField(a, said) {
    const field = el("input", "agent-role");
    field.type = "text";
    field.maxLength = ROLE_MAX_CHARS;
    field.placeholder = "e.g. chief of staff";
    field.dataset.roleFor = a.fragment;
    field.value = byName(a.fragment)?.agentRole ?? "";
    named(field, a.fragment, (t) => `${t}'s role`, "aria-label");
    field.onchange = async () => {
      const role = field.value.trim();
      field.disabled = true;
      said.textContent = "Saving…";
      try {
        await setRole(a.fragment, role);
        said.textContent = "Saved.";
        await load();
      } catch (e) {
        said.textContent = e.message;
        field.value = byName(a.fragment)?.agentRole ?? "";
      } finally {
        field.disabled = false;
      }
    };
    const label = settingLabel("Role", field);
    label.classList.add("agent-role-label");
    return label;
  }
  // ---- another agent (Paul, 2026-10-30): its name and role, and what it
  // runs on (FIN-250, chosen here only; `NEW_AGENT_RUNTIMES`), asked in a
  // dialog New agent opens; then it is made as the first was, in its own
  // chat (onboarding.js `addAgent`), which opens at once for the making's
  // steps. Asked, the dialog says it is on its way and closes as that chat
  // opens (Settings hidden), a moment after it said so at the least; a
  // making that fails before its chat brings the form back, saying why.
  // None past what one computer runs. To a person whose own view names
  // their private home (`privateHome`; docs/api.md, "A private agent"), it
  // offers New private agent too, the one way in to it: asked, the
  // platform asks the home for the person's own invite, and the browser
  // goes there, a page of its own (the home's door shows in no frame), to
  // make their passkey; one with an account there already goes there to
  // sign in. ----
  const CONFIRMED_MS = 1200;
  let newAgent = null;
  function newAgentDialog() {
    if (newAgent?.isConnected) return newAgent;
    const dialog = el("dialog", "rename-agent agent-dialog");
    dialog.id = "new-agent";
    dialog.setAttribute("aria-labelledby", "new-agent-title");
    const form = el("form", "agent-add");
    const title = el("h2", null, "New agent");
    title.id = "new-agent-title";
    const name = el("input", "agent-add-name");
    name.type = "text";
    name.maxLength = 48;
    name.placeholder = "e.g. Wren";
    const role = el("input", "agent-add-role");
    role.type = "text";
    role.maxLength = ROLE_MAX_CHARS;
    role.placeholder = "e.g. dev";
    // its runtime, as the bridge reads it (agent.json `runtime`; none,
    // Hermes): a choice only when there is one (`NEW_AGENT_RUNTIMES`; an
    // operator's, `OPERATOR_RUNTIMES`)
    const offered = me()?.platformAgents ? OPERATOR_RUNTIMES : NEW_AGENT_RUNTIMES;
    const runs = offered.length > 1 ? el("select", "agent-model agent-add-runtime") : null;
    for (const [value, text] of runs ? offered : []) runs.append(modelOption(value, text));
    const fields = el("div", "agent-fields");
    fields.append(settingLabel("Name", name), settingLabel("Role", role), ...(runs ? [settingLabel("Runs on", runs)] : []));
    const error = el("p", "form-error");
    error.setAttribute("role", "alert");
    error.hidden = true;
    // the private one: its own button, never the form's submit
    const privately = el("div", "agent-add-private");
    const goPrivate = el("button", "quiet agent-add-private-open");
    goPrivate.type = "button";
    goPrivate.append(icon("lock"), "New private agent");
    privately.append(goPrivate, el("p", "muted", "It runs in your own private home, and you make its passkey there."));
    const asker = privateAsker(() => api("POST", "/api/admin/private-agent"), (url) => location.assign(url), (words) => {
      error.textContent = words;
      error.hidden = false;
    });
    goPrivate.onclick = async () => {
      if (asker.pending()) return;
      goPrivate.disabled = true;
      error.hidden = true;
      await asker.press(() => dialog.open && !form.hidden);
      goPrivate.disabled = asker.pending();
    };
    // dismissed, an ask still out is dropped: its answer goes nowhere, and
    // the button waits for it to settle (its press's end enables it)
    dialog.addEventListener("close", () => {
      asker.drop();
      goPrivate.disabled = asker.pending();
    });
    const cancel = el("button", null, "Cancel");
    cancel.type = "button";
    cancel.onclick = () => dialog.close();
    const add = el("button", "agent-add-submit", "Add agent");
    add.type = "submit";
    const buttons = el("div", "rename-actions");
    buttons.append(cancel, add);
    form.append(title, fields, privately, error, buttons);
    // what it offers, read as it opens: another agent while the computer
    // takes one, and the private one while the person's view names a home
    dialog.offer = () => {
      const more = agents().size > 0 && agents().size < AGENTS_MAX;
      fields.hidden = add.hidden = !more;
      privately.hidden = !me()?.privateHome;
      return more;
    };
    // its confirmation, in the form's place
    const done = el("div", "agent-dialog-done");
    done.setAttribute("role", "status");
    done.hidden = true;
    const mark = el("span", "agent-dialog-check");
    mark.append(icon("check"));
    const doneTitle = el("h2");
    done.append(mark, doneTitle, el("p", null, "Its chat opens next, where it says hello."));
    dialog.append(form, done);
    const asking = () => {
      form.hidden = false;
      done.hidden = true;
    };
    dialog.addEventListener("close", () => {
      form.reset();
      error.hidden = true;
      asking();
    });
    form.onsubmit = async (event) => {
      event.preventDefault();
      const called = name.value.trim();
      if (!called) return name.focus();
      // another agent asked for: a private ask still out goes nowhere, even
      // once a failed making brings this form back
      asker.drop();
      const asked = { name: called, role: role.value.trim(), runtime: runs?.value ?? offered[0][0] };
      error.hidden = true;
      form.hidden = true;
      done.hidden = false;
      doneTitle.textContent = `${called} is on its way`;
      const shown = Date.now();
      const page = document.getElementById("settings-page");
      const opened = new Promise((resolve) => {
        if (page.hidden) return resolve();
        const watch = new MutationObserver(() => page.hidden && (watch.disconnect(), resolve()));
        watch.observe(page, { attributes: true, attributeFilter: ["hidden"] });
      });
      opened.then(() => setTimeout(() => dialog.open && !done.hidden && dialog.close(), Math.max(0, CONFIRMED_MS - (Date.now() - shown))));
      try {
        await addAgent(asked);
      } catch (e) {
        // still in Settings, no chat opened: asked again, its words kept, saying why
        if (!dialog.open) dialog.showModal();
        asking();
        name.value = asked.name;
        role.value = asked.role;
        if (runs) runs.value = asked.runtime;
        error.textContent = e.message;
        error.hidden = false;
      }
    };
    document.body.append(dialog);
    newAgent = dialog;
    return dialog;
  }
  // New agent, in Settings under the agents: there while the computer
  // takes another, or the person's view names their private home
  function addAgentForm() {
    const more = agents().size > 0 && agents().size < AGENTS_MAX;
    if (!more && !me()?.privateHome) return [];
    const open = el("button", "quiet agent-add-open");
    open.type = "button";
    open.append(icon("plus"), "New agent");
    open.onclick = () => {
      const dialog = newAgentDialog();
      const named = dialog.offer();
      dialog.showModal();
      dialog.querySelector(named ? ".agent-add-name" : ".agent-add-private-open").focus();
    };
    return [open];
  }
  // ---- an agent's settings, edited in a dialog its Edit (a pencil) opens: Settings shows
  // what they are, each its label above it, as text; its fields (each
  // written as it changes, said under them) are kept in its card, unseen,
  // and lent to the dialog while it is open ----
  let editing = null;
  const tenancy = editTenancy(() => editing);
  function editDialog() {
    if (editing?.dialog.isConnected) return editing;
    const dialog = el("dialog", "rename-agent agent-dialog");
    dialog.id = "edit-agent";
    dialog.setAttribute("aria-labelledby", "edit-agent-title");
    const form = el("form");
    form.method = "dialog";
    const title = el("h2");
    title.id = "edit-agent-title";
    const slot = el("div", "agent-dialog-fields");
    const done = el("button", null, "Done");
    done.type = "submit";
    const buttons = el("div", "rename-actions");
    buttons.append(done);
    form.append(title, slot, buttons);
    dialog.append(form);
    document.body.append(dialog);
    editing = { dialog, title, slot };
    return editing;
  }
  // what an agent's fields hold, as text: each shown field's label and its
  // value (a pick's option, both of a mode's picks), none said so. A row
  // its agent.json fills (`data-from-settings`) says `unread` while that is
  // not read (reading, or it could not be); a row `data-summary="always"`
  // is said even with nothing to pick in it.
  function summaryOf(fields, unread) {
    return [...fields.querySelectorAll(":scope > .agent-model-label")].filter((l) => (!l.hidden || l.dataset.summary === "always") && l.dataset.summary !== "skip").map((l) => {
      const shown = [...l.querySelectorAll("input, select")].filter((c) => !c.hidden);
      const value = shown.map((c) => (c.tagName === "SELECT" ? c.selectedOptions[0]?.textContent ?? "" : c.value.trim())).filter(Boolean).join(" · ");
      const item = el("div", "agent-summary-item");
      const fromSettings = "fromSettings" in l.dataset;
      if (fromSettings) item.dataset.fromSettings = "";
      const said = fromSettings && unread ? unread : value;
      item.append(el("dt", "settings-key", l.querySelector(".settings-key")?.textContent ?? ""), el("dd", said && said !== unread ? null : "muted", said || "None"));
      return item;
    });
  }
  // Both surfaces show the same envelope and send exactly the text on
  // screen. Neither the draft nor its recipients go into the chat frame.
  function replyDetails(m) {
    const details = el("div", "mail-reply");
    details.append(el("div", null, `From ${m.address}`), el("div", null, `To ${m.sender}`));
    if (m.cc.length) details.append(el("div", null, `Cc ${m.cc.join(", ")}`));
    details.append(el("div", "mail-text", m.draft));
    return details;
  }
  const sendLabel = (m) => m.cc.length ? "Send reply to all" : "Send reply";
  const approve = (m) => ({ action: "send", text: m.draft });
  async function mailReview(agent, chat) {
    const url = `/api/f/${seg(agent)}/mailbox`;
    const page = await api("GET", `${url}?reviewIn=${seg(chat)}`);
    const m = page.message;
    if (page.settings.chat !== chat || !page.settings.enabled || m?.state !== "draft" || !m.draft || m.address !== page.address) return null;
    const post = `${url}/${seg(m.id)}`;
    return {
      id: `mail:${agent}:${m.id}`, kind: "mail_reply", agent,
      title: `${titleOf(agent)} wants to send a reply`,
      review: () => {
        const details = replyDetails(m);
        details.prepend(el("strong", null, m.subject));
        return details;
      },
      actions: [
        { label: sendLabel(m), post, body: approve(m), done: "Reply sent" },
        { label: "Discard", post, body: { action: "discard" }, done: "Draft discarded" },
      ],
    };
  }
  function mailboxButton(a) {
    const open = el("button", "quiet", "Email");
    open.type = "button";
    open.dataset.mailbox = a.fragment;
    open.onclick = () => {
      const url = `/api/f/${seg(a.fragment)}/mailbox`;
      const dialog = el("dialog", "rename-agent agent-dialog agent-mail");
      const title = el("h2", null, `Email for ${titleOf(a.fragment)}`);
      dialog.setAttribute("aria-label", title.textContent);
      const body = el("div", "mail-body");
      const status = el("p", "muted");
      status.setAttribute("role", "status");
      const footer = el("div", "rename-actions");
      const done = el("button", "quiet", "Done");
      done.onclick = () => dialog.close();
      dialog.onclose = () => dialog.remove();
      footer.append(done);
      dialog.append(title, body, status, footer);
      document.body.append(dialog);
      dialog.showModal();
      const button = (label, action, run, primary = false) => {
        const b = el("button", primary ? "mail-primary" : "quiet", label);
        b.type = "button";
        b.dataset.mail = action;
        b.onclick = () => busy(run);
        return b;
      };
      async function busy(run) {
        status.textContent = "Working…";
        body.inert = true;
        try {
          await run();
          status.textContent = "";
        } catch (e) {
          status.textContent = e.message;
        } finally {
          body.inert = false;
        }
      }
      const loadPage = async (cursor) => draw(await api("GET", cursor ? `${url}?before=${cursor}` : url));
      function draw(page) {
        const { address, settings, message: m, before } = page;
        body.replaceChildren();
        if (address) {
          const line = el("div", "mail-line");
          line.append(el("strong", null, address), el("span", "muted", settings.enabled ? "On" : "Off"));
          body.append(line);
        } else {
          body.append(el("p", null, "Email is unavailable for this agent on this deployment."));
        }
        if (address || settings.enabled) {
          const setup = el("details");
          setup.open = !settings.enabled;
          setup.append(el("summary", null, settings.enabled ? "Manage address and replies" : "Set up email"));
          const label = el("label", null, "Also allow email from");
          const input = el("input");
          input.placeholder = "pat@example.org, @example.org";
          input.value = settings.allowedSenders.join(", ");
          label.append(input);
          const modeLabel = el("label", null, "When can this agent send replies?");
          const mode = el("select");
          mode.dataset.mail = "reply-mode";
          mode.append(modelOption("ask", "Ask me every time"), modelOption("trusted", "Auto-send to trusted recipients"), modelOption("anyone", "Auto-send to anyone"));
          mode.value = settings.replyMode ?? "ask";
          modeLabel.append(mode);
          const trusted = el("label", null, "Trusted recipients");
          const recipients = el("input");
          recipients.dataset.mail = "trusted";
          recipients.placeholder = "pat@example.org, @example.org";
          recipients.value = (settings.trustedRecipients ?? []).join(", ");
          trusted.append(recipients);
          const hint = el("p", "muted");
          mode.onchange = () => {
            trusted.hidden = mode.value !== "trusted";
            hint.textContent = {
              ask: "Review each reply in your private chat before it goes out.",
              trusted: "Every To and Cc address must match this list. Otherwise, you’ll review the reply in chat.",
              anyone: "Your agent can reply to everyone on a thread without asking you, including people on Cc.",
            }[mode.value];
          };
          mode.onchange();
          const entries = (field) => field.value.split(/[,\s]+/).filter(Boolean);
          const save = async (enabled) => draw(await api("PUT", url, {
            enabled, version: settings.version ?? "",
            chat: settings.chat ?? agentsOwnChat(a.fragment)?.name ?? null,
            allowedSenders: enabled ? entries(input) : settings.allowedSenders,
            replyMode: enabled ? mode.value : "ask",
            trustedRecipients: enabled && mode.value === "trusted" ? entries(recipients) : settings.trustedRecipients ?? [],
          }));
          const controls = el("div", "mail-line");
          if (address) controls.append(button(settings.enabled ? "Save changes" : "Turn on email", "enable", () => save(true), true));
          if (settings.enabled) controls.append(button("Turn off email", "disable", () => save(false)));
          setup.append(el("p", null, "You can forward mail or CC this address. Mail from you starts a turn in your private chat and can use credit. For other senders, you choose which messages the agent handles."), label, modeLabel, trusted, hint, controls);
          if (settings.enabled) setup.append(el("p", "muted", "Turning off email discards pending replies and resets automatic sending. Sent mail stays here."));
          body.append(setup);
        }
        const nav = el("div", "mail-line");
        nav.append(button("Latest", "latest", () => loadPage()));
        if (before) nav.append(button("Older", "older", () => loadPage(before)));
        if (!m) {
          if (settings.enabled) body.append(el("p", "muted", "No messages yet."), nav);
          return;
        }
        const act = async (action) => {
          const message = await api("POST", `${url}/${seg(m.id)}`, action);
          draw({ ...page, message });
        };
        const message = el("section");
        message.append(el("div", "muted", new Date(m.receivedAt).toLocaleString()), el("h3", null, m.subject), el("div", null, `From ${m.sender}`), el("div", "mail-text", m.text));
        if (m.attachments.length) message.append(el("p", null, `Attachments omitted · ${m.attachments.join(", ")}`));
        const captions = { received: "Waiting for a draft", draft: "Review reply", discarded: "Discarded", review: "Choose whether to share this email with your agent", uncertain: "Delivery unconfirmed · check with the recipient", sent: "Sent" };
        const reply = el("section");
        reply.dataset.state = m.state;
        reply.append(el("strong", null, m.sentAt ? `Sent ${new Date(m.sentAt).toLocaleString()}` : captions[m.state]));
        if (m.draft) reply.append(replyDetails(m));
        const actions = el("div", "mail-line");
        if (["received", "review", "draft"].includes(m.state)) actions.append(button("Discard", "discard", () => act({ action: "discard" })));
        if (m.state === "review" && settings.enabled) actions.append(button("Ask agent", "ask", () => act({ action: "ask" }), true));
        if (m.state === "draft" && settings.enabled && m.address === address) {
          actions.append(button(sendLabel(m), "send", () => act(approve(m)), true));
        }
        reply.append(actions);
        body.append(message, reply, nav);
      }
      busy(() => loadPage());
    };
    return open;
  }
  function agentSettings(a, row, modeled) {
    const box = el("div", "agent-setting");
    box.dataset.agent = a.fragment;
    const said = el("span", "muted agent-model-said");
    // what the picks show: agent.json, none (404: the defaults), or unread
    // (null: its read failed, or did not answer within SETTINGS_READ_MS)
    // (as one of its writes: dropped once its agent is gone, `retire`)
    const read = tenancy.whileLive(box, readWithin((signal) => agentJson(a.fragment, signal).catch((e) => (e.status === 404 ? {} : Promise.reject(e))), SETTINGS_READ_MS));
    let unread = "Reading…";
    read.then((j) => {
      unread = j === null ? "Couldn't read" : null;
      if (j === null) said.textContent = "Couldn't read this agent's settings: reload to see them.";
    });
    const write = (change) => tenancy.whileLive(box, writeAgentJson(a.fragment, change));
    // the model pick: when there may be a choice, a route the deployment
    // lists or a model of a provider the person connected; whether there is
    // one, with a single route, is the agent's own route's to say (once
    // agent.json is read)
    const name = nameField(a, said), picture = pictureField(a, said);
    const picks = [picture, name, roleField(a, said), ...homePicker(a, said), ...modelPickers(a, modeled, read, write, said), ...claudePickers(a, read, write, said)];
    const fields = el("div", "agent-fields");
    fields.append(...picks);
    const home = el("div", "agent-edit-home");
    home.hidden = true;
    home.append(fields, said);
    const summary = el("dl", "agent-summary");
    summary.dataset.summaryFor = a.fragment;
    const summarize = () => summary.replaceChildren(...summaryOf(fields, unread));
    // drawn again as its fields fill (their reads answer), change, or show
    new MutationObserver(summarize).observe(fields, { subtree: true, childList: true, attributes: true, attributeFilter: ["hidden"] });
    fields.addEventListener("change", summarize);
    read.then(summarize);
    summarize();
    // Edit: a pencil at the end of the line of what they are, its tooltip
    // its name (tooltips.js: an icon button's label)
    const edit = el("button", "icon-button agent-edit");
    edit.type = "button";
    edit.append(icon("rename"));
    edit.dataset.editAgent = a.fragment;
    named(edit, a.fragment, (t) => `Edit ${t}`, "aria-label");
    edit.onclick = () => {
      const d = editDialog();
      named(d.title, a.fragment, (t) => `Edit ${t}`);
      // its name and picture as they are now (renamed, or pictured, elsewhere)
      name.querySelector("input").value = titleOf(a.fragment);
      picture.redraw();
      d.slot.replaceChildren(fields, said);
      tenancy.lend(box, () => {
        if (home.isConnected) home.append(fields, said);
        summarize();
      });
      d.dialog.showModal();
    };
    const details = el("div", "agent-details");
    details.append(summary, mailboxButton(a), edit);
    box.append(row, details, diagnoseRow(a), home);
    // its agent gone (settings.js `agentsChanged`): its Edit closed if open,
    // and what it was waiting on dropped
    box.retire = () => tenancy.retire(box);
    return box;
  }
  // ---- "Let Finite diagnose" (FIN-1108; Paul, 2026-12-05): Finite keeps
  // no record of who did what when, unless its owner lets it, for a day:
  // then its computer's log lines name it and its agents, each call's
  // status and timing, never what was said. The flag is its computer's
  // (`diagnoseUntil`), so every agent's row on it says the same, drawn
  // again with each view of the computer (`renderDiagnose`). ----
  function diagnoseRow(a) {
    const line = el("div", "agent-diagnose");
    line.dataset.diagnose = a.fragment;
    drawDiagnose(line);
    return line;
  }
  function drawDiagnose(line) {
    const c = computer();
    const until = c?.diagnoseUntil ?? 0;
    const on = until > Date.now();
    // drawn again as it ends by itself
    clearTimeout(line.ends);
    if (on) line.ends = setTimeout(() => drawDiagnose(line), until - Date.now() + 1000);
    const agent = titleOf(line.dataset.diagnose);
    const at = new Date(until).toLocaleString([], { weekday: "short", hour: "numeric", minute: "2-digit" });
    const words = el("span", "muted", on ? `Finite can see how ${agent}'s calls go until ${at}: their status and timing, never what they say.` : `Is ${agent} not working? Let Finite see how its calls go for a day: their status and timing, never what they say.`);
    const button = el("button", "quiet", on ? "Turn off" : `Let Finite diagnose ${agent}`);
    button.type = "button";
    button.hidden = !c?.computer;
    button.onclick = async () => {
      button.disabled = true;
      try {
        computerIs(await api("PUT", `/api/computers/${seg(c.computer)}/diagnose`, { on: !on }));
      } catch {
        words.textContent = "Couldn't change it. Try again.";
        button.disabled = false;
      }
    };
    line.replaceChildren(words, button);
  }
  function renderDiagnose() {
    for (const line of document.querySelectorAll("[data-diagnose]")) drawDiagnose(line);
  }
  // a pick (`value`) being written (`written`), said under its agent's
  // settings; one not written shows again what agent.json holds (`was`)
  async function savePick(pick, value, said, written, saved = "Saved: its next message uses it.") {
    pick.disabled = true;
    delete pick.dataset.saved;
    said.textContent = "Saving…";
    try {
      await written;
      said.textContent = saved;
      pick.dataset.saved = value;
      pick.dataset.was = value;
      return true;
    } catch (e) {
      said.textContent = e.message;
      pick.value = pick.dataset.was ?? "";
      return false;
    } finally {
      pick.disabled = false;
    }
  }
  function settingLabel(key, pick) {
    const label = el("label", "agent-model-label");
    label.append(el("span", "settings-key", key), pick);
    return label;
  }
  function modelOption(value, text) {
    const o = el("option", null, text);
    o.value = value;
    return o;
  }

  // ---- an agent's model: its agent.json's `model` ({provider, id}), a model
  // of a provider the person connected, or none: its route's, the one its
  // `tier` names of the deployment's routes as their computer's view lists
  // them (`models.choices`, in the config's order; FIN-1185), else the
  // view's default (`models.default`). A route the deployment labels is one
  // a person picks (Paul, 2026-10-24: "Private (recommended)", "Standard"):
  // each labelled route is offered by its label and its model's id, and
  // picked, its name is the agent's `tier`, its own model gone. No route's
  // name means anything here (Paul, 2026-11-17: "we don't want to hardcode
  // what they all mean"). The agent's own route, unlabelled, is shown by its
  // name and its model's id; one the view no longer lists is shown as
  // picked, saying the default it runs on (the agent is not told). Vision
  // and voice notes stay on the platform's own models.
  const routes = () => computer()?.models?.choices ?? [];
  const listed = (name) => routes().find((r) => r.name === name);
  const routeOf = (tier) => listed(tier) ?? listed(computer()?.models?.default);
  const routesOffered = () => routes().filter((r) => r.label);
  const routeName = (tier) => {
    const r = routeOf(tier);
    if (!r) return tier ?? "Default";
    const runs = r.label ? `${r.label} · ${r.id}` : `${r.name} (${r.id})`;
    return tier && r.name !== tier ? `${tier}: no longer offered, runs on ${runs}` : runs;
  };
  // the route an agent naming `tier` is shown on: its own, even one the view
  // no longer lists (`routeName` says what it runs on); none, the default's
  const shownRoute = (tier) => tier ?? routeOf(tier)?.name;
  // a route's value: no provider's name has a colon (a model's is `provider id`)
  const routeValue = (name) => `route:${name}`;
  const modelValue = (provider, id) => `${provider} ${id}`;
  // BYO keeps the legacy model + reasoning as Fast. Deep is an optional
  // nested choice, ignored by old images; without one it inherits Fast.
  const REASONING = [["low", "Low"], ["high", "High"], ["max", "Max"]];
  const effortOf = (value, fallback = "high") => REASONING.some(([v]) => v === value) ? value : fallback;
  function ownChoice(value) {
    if (typeof value?.provider !== "string" || typeof value?.id !== "string") return null;
    const { provider, id } = value;
    if (!provider.length || provider.length > 32 || /[^a-z0-9-]/.test(provider)) return null;
    if (!id.length || id.length > 128 || /[^A-Za-z0-9._:/@-]/.test(id)) return null;
    return { provider, id };
  }
  function ownModes(j) {
    const fast = ownChoice(j?.model);
    if (!fast) return null;
    const reasoning = effortOf(j.reasoning);
    const saved = j.model.deep;
    const deep = ownChoice({ ...saved, provider: saved?.provider === undefined ? fast.provider : saved.provider });
    return { fast: { ...fast, reasoning }, deep: deep ? { ...deep, reasoning: effortOf(saved.reasoning, reasoning) } : { ...fast, reasoning } };
  }
  function modelPickers(a, modeled, read, write, said) {
    const offered = routesOffered();
    const fast = el("select", "agent-model"), deep = el("select", "agent-model");
    fast.dataset.modelFor = deep.dataset.deepModelFor = a.fragment;
    const effort = (mode) => {
      const pick = el("select", "agent-model agent-effort");
      pick.dataset[mode === "Fast" ? "reasoningFor" : "deepReasoningFor"] = a.fragment;
      named(pick, a.fragment, (t) => `${t}'s ${mode} reasoning`, "aria-label");
      for (const [value, text] of REASONING) pick.append(modelOption(value, text));
      return pick;
    };
    const fastEffort = effort("Fast"), deepEffort = effort("Deep");
    const row = (key, model, level) => {
      const line = el("div", "agent-model-label");
      const picks = el("span", "agent-mode-picks");
      picks.append(model, level);
      line.append(el("span", "settings-key", key), picks);
      return line;
    };
    const fastRow = row("Model", fast, fastEffort), deepRow = row("Deep", deep, deepEffort);
    // filled by its agent.json, and said in its summary from the first
    // (`summaryOf`), as its model, whether or not there is one to pick
    fastRow.dataset.fromSettings = deepRow.dataset.fromSettings = "";
    fastRow.dataset.summary = "always";
    deepRow.classList.add("has-modes");
    deepRow.hidden = fastEffort.hidden = true;
    const controls = [fast, deep, fastEffort, deepEffort];
    for (const pick of controls) pick.disabled = true;
    named(deep, a.fragment, (t) => `${t}'s Deep model`, "aria-label");
    const fill = (pick, choice, tier, routes) => {
      pick.replaceChildren();
      if (routes) pick.append(...(offered.length ? offered.map((r) => modelOption(routeValue(r.name), routeName(r.name))) : [modelOption("", routeName(tier))]));
      for (const p of modeled) {
        const group = el("optgroup");
        group.label = `${providerLabel(p)} (your account)`;
        for (const m of p.models) group.append(modelOption(modelValue(p.provider, m.id), m.name));
        pick.append(group);
      }
      const value = choice ? modelValue(choice.provider, choice.id) : routes && offered.length ? routeValue(shownRoute(tier)) : "";
      if (value && ![...pick.options].some((o) => o.value === value)) pick.append(modelOption(value, choice ? choice.id : routeName(tier)));
      pick.value = pick.dataset.was = value;
    };
    const show = (j) => {
      // a Claude agent's model is Claude Code's (`claudePickers`); the
      // platform's runs on the deployment's default route
      if (j?.runtime === "claude" || j?.runtime === "finite") {
        fastRow.hidden = deepRow.hidden = true;
        delete fastRow.dataset.summary;
        return;
      }
      const modes = ownModes(j);
      // a tier that is no route's name in form names none, as its computer
      // reads it (images/hermes/boot, `Picked::of`): the default
      const tier = typeof j?.tier === "string" ? j.tier : undefined;
      fill(fast, modes?.fast, tier, true);
      fill(deep, modes?.deep, tier, false);
      fastEffort.value = fastEffort.dataset.was = modes?.fast.reasoning ?? "high";
      deepEffort.value = deepEffort.dataset.was = modes?.deep.reasoning ?? "high";
      fastEffort.hidden = deepRow.hidden = !modes;
      fastRow.classList.toggle("has-modes", !!modes);
      fastRow.querySelector(".settings-key").textContent = modes ? "Fast" : "Model";
      fastRow.hidden = !modes && modeled.length === 0 && fast.options.length < 2;
      named(fast, a.fragment, (t) => `${t}'s ${modes ? "Fast model" : "model"}`, "aria-label");
      for (const pick of controls) { pick.disabled = j === null; pick.dataset.read = "1"; }
    };
    const choose = async (pick, change) => {
      let applied;
      const value = pick.value;
      const written = write((next) => { const message = change(next, value); applied = next; return message; });
      if (await savePick(pick, value, said, written)) show(applied);
    };
    const requireOwn = (next) => {
      const modes = ownModes(next);
      if (!modes) throw new Error("The model changed. Reload these settings and try again.");
      return modes;
    };
    fast.onchange = () => choose(fast, (next, value) => {
      if (!value || value.startsWith("route:")) {
        if (value) next.tier = value.slice(6);
        delete next.model;
        const r = routeOf(next.tier);
        return `its route: ${r?.label ?? r?.name ?? next.tier ?? "the default"}`;
      }
      const [provider, id] = value.split(" ");
      const choice = ownChoice({ provider, id });
      if (!choice) return null;
      const modes = ownModes(next);
      const prior = modes ? next.model : {};
      next.model = { ...prior, ...choice, deep: { ...prior.deep, ...(modes?.deep ?? { ...choice, reasoning: effortOf(next.reasoning) }) } };
      return `its Fast model: ${id}`;
    });
    deep.onchange = () => choose(deep, (next, value) => {
      const modes = requireOwn(next);
      const [provider, id] = value.split(" ");
      const choice = ownChoice({ provider, id });
      if (!choice) return null;
      next.model.deep = { ...next.model.deep, ...modes.deep, ...choice };
      return `its Deep model: ${id}`;
    });
    for (const [mode, pick] of [["Fast", fastEffort], ["Deep", deepEffort]]) pick.onchange = () => choose(pick, (next, value) => {
      const modes = requireOwn(next);
      next.model.deep = { ...next.model.deep, ...modes.deep };
      if (mode === "Fast") next.reasoning = effortOf(value);
      else next.model.deep.reasoning = effortOf(value);
      return `its ${mode} reasoning: ${value}`;
    });
    read.then(show);
    return [fastRow, deepRow];
  }
  // ---- a Claude agent's model and thinking (agent.json `runtime: "claude"`):
  // its `claude.model` and `claude.effort`, Claude Code's own aliases and
  // levels, none for Claude Code's default, the other kept as it is. Its
  // computer reads agent.json again within a minute, and a change applies
  // from the agent's next turn, never one under way. ----
  function claudePickers(a, read, write, said) {
    return [["Model", "model", CLAUDE_MODELS], ["Thinking", "effort", CLAUDE_EFFORTS]].map(([key, field, choices]) => {
      const pick = el("select", "agent-model");
      pick.dataset[field === "model" ? "claudeModelFor" : "claudeEffortFor"] = a.fragment;
      named(pick, a.fragment, (t) => `${t}'s ${key === "Model" ? "model" : "thinking"}`, "aria-label");
      for (const [value, text] of choices) pick.append(modelOption(value, text));
      pick.disabled = true;
      const row = settingLabel(key, pick);
      row.hidden = true;
      row.dataset.fromSettings = "";
      // what agent.json holds, one it names that is none of these shown as it is
      const show = (j) => {
        const value = claudeSettings(j)[field] ?? "";
        if (value && ![...pick.options].some((o) => o.value === value)) pick.append(modelOption(value, value));
        pick.value = pick.dataset.was = value;
      };
      read.then((j) => {
        row.hidden = j?.runtime !== "claude";
        if (j) show(j);
        pick.disabled = j === null;
        pick.dataset.read = "1";
      });
      pick.onchange = () => {
        const value = pick.value;
        const written = write((next) => claudeSet(next, field, value || null) ? `its ${key === "Model" ? "model" : "thinking"}: ${choices.find(([v]) => v === value)?.[1] ?? value}` : null);
        savePick(pick, value, said, written, CLAUDE_SAVED);
      };
      return row;
    });
  }
  return { faceControls, renderAgentFaces, renderDiagnose, mailReview, agentSettings, addAgentForm, agentJson, writeAgentJson, savePick, settingLabel, modelOption, removeAgent, removable };
}
