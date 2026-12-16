// The share sheet's people as its owner types (FIN-1269, share.rs
// `render`): the people they already share with, on the other things they
// own (`GET /api/access`, the Apps page's), then their org's members when
// they run it (`GET /api/org`, which answers its admins alone). Both are
// the shell's own reads of what this person sees already, so a suggestion
// shows no one new. Read once, when the field is first used; those on
// this sheet already (its `data-here`, as the sheet lists them, since the
// access view may hold only some of a fragment's; and its row there, read
// later), and the owner, are never offered.
const field = document.querySelector("main.share form.add:not(.move) input[type=email]");
const MAX = 5;

if (field) {
  const me = field.dataset.me;
  const lower = (email) => (email ?? "").toLowerCase();
  const here = new Set((field.dataset.here ?? "").split(" ").filter(Boolean).map(lower));
  const list = document.createElement("ul");
  list.id = "people-suggest";
  list.className = "suggest";
  list.setAttribute("role", "listbox");
  list.setAttribute("aria-label", "People you share with");
  list.hidden = true;
  // hung from the field's box (the email and its role), its width
  const box = field.closest(".field");
  box.append(list);
  field.setAttribute("role", "combobox");
  field.setAttribute("aria-autocomplete", "list");
  field.setAttribute("aria-controls", list.id);
  field.setAttribute("aria-expanded", "false");

  // the shell's reads: a refusal (no org, not its admin) or a failure is none
  const read = (path) =>
    fetch(path, { headers: { "x-fragment-shell": "1" }, credentials: "same-origin" })
      .then((r) => (r.ok ? r.json() : null))
      .catch(() => null);
  const gather = async () => {
    const [access, org] = await Promise.all([read("/api/access"), read("/api/org")]);
    // this fragment's row, read now, is never a source: who it adds (an
    // invite sent since the sheet was drawn, in another tab) is on it too
    const name = decodeURIComponent(location.pathname.replace(/^\/share\//, ""));
    const rows = access?.fragments ?? [];
    for (const f of rows.filter((f) => f.name === name)) {
      for (const p of [...(f.members ?? []), ...(f.invites ?? [])]) if (p.email) here.add(lower(p.email));
    }
    const found = new Map();
    const add = (email, from) => {
      const key = lower(email);
      if (!key || here.has(key) || found.has(key)) return;
      found.set(key, { email: key, from });
    };
    // the list's order, newest first; a fragment's invites newest first,
    // then its people (an agent is its person's)
    for (const f of rows) {
      if (f.name === name) continue;
      const from = f.title || f.name.split("--")[0];
      for (const i of [...(f.invites ?? [])].sort((a, b) => b.expiresAt - a.expiresAt)) add(i.email, from);
      for (const m of f.members ?? []) if (m.kind !== "agent") add(m.email, from);
    }
    for (const m of [...(org?.members ?? [])].sort((a, b) => b.addedAt - a.addedAt)) {
      if (m.person !== me) add(m.email, org.name);
    }
    return [...found.values()];
  };
  let people = null;
  const load = () => (people ??= gather());

  let shown = [];
  let active = -1;
  const close = () => {
    list.hidden = true;
    delete box.dataset.open;
    shown = [];
    active = -1;
    field.setAttribute("aria-expanded", "false");
    field.removeAttribute("aria-activedescendant");
  };
  const mark = (n) => {
    active = n;
    for (const [i, li] of [...list.children].entries()) li.setAttribute("aria-selected", String(i === n));
    if (n < 0) field.removeAttribute("aria-activedescendant");
    else {
      field.setAttribute("aria-activedescendant", list.children[n].id);
      reveal();
    }
  };
  // the marked one in the list's own view: its scroll alone, never the page's
  const reveal = () => {
    const li = list.children[active];
    if (!li) return;
    if (li.offsetTop < list.scrollTop) list.scrollTop = li.offsetTop;
    else if (li.offsetTop + li.offsetHeight > list.scrollTop + list.clientHeight) list.scrollTop = li.offsetTop + li.offsetHeight - list.clientHeight;
  };
  // over the sheet, never in its flow: the frame is only as tall as the
  // sheet says, and a list that grew it would resize the shell's dialog.
  // So the list opens below the field, over the people there, as tall as
  // the room allows (it scrolls); only when not even three of it fit below
  // does it open above, if there is more room there. Its side is chosen
  // before it is drawn
  const place = () => {
    list.classList.remove("up");
    list.style.maxHeight = "";
    const at = box.getBoundingClientRect(), tall = list.getBoundingClientRect().height;
    const row = list.firstElementChild?.getBoundingClientRect().height ?? 0;
    const below = innerHeight - at.bottom - 8, above = at.top - 8;
    const up = below < Math.min(tall, 3 * row + 10) && above > below;
    list.classList.toggle("up", up);
    list.style.maxHeight = `${Math.floor(Math.max(up ? above : below, 0))}px`;
    box.dataset.open = up ? "up" : "down";
    // the one marked stays in view, as Enter would pick it
    reveal();
  };
  addEventListener("resize", () => { if (!list.hidden) place(); });
  const pick = (p) => {
    field.value = p.email;
    close();
    field.focus();
  };
  // an option: its letter, its email with what was typed in bold, and
  // where they are already
  const option = (p, n, q) => {
    const li = document.createElement("li");
    li.id = `people-suggest-${n}`;
    li.setAttribute("role", "option");
    li.setAttribute("aria-selected", "false");
    const av = document.createElement("span");
    av.className = "av";
    av.setAttribute("aria-hidden", "true");
    av.textContent = p.email[0].toUpperCase();
    const at = p.email.indexOf(q);
    const typed = document.createElement("b");
    typed.textContent = p.email.slice(at, at + q.length);
    const email = document.createElement("span");
    email.append(p.email.slice(0, at), typed, p.email.slice(at + q.length));
    const from = document.createElement("small");
    from.textContent = p.from;
    const who = document.createElement("span");
    who.className = "who";
    who.append(email, from);
    li.append(av, who);
    // a press keeps the field's focus; its click picks
    li.addEventListener("pointerdown", (e) => e.preventDefault());
    li.addEventListener("click", () => pick(p));
    return li;
  };
  const show = async () => {
    const q = field.value.trim().toLowerCase();
    if (!q) return close();
    const all = await load();
    // what was typed may have changed while they were read
    if (field.value.trim().toLowerCase() !== q || document.activeElement !== field) return;
    // a word's start first: the address's, a name's after a dot, the domain's
    const starts = (p) => p.email.startsWith(q) || p.email.includes(`.${q}`) || p.email.includes(`@${q}`);
    shown = all.filter((p) => p.email.includes(q) && p.email !== q).sort((a, b) => starts(b) - starts(a)).slice(0, MAX);
    if (!shown.length) return close();
    list.replaceChildren(...shown.map((p, n) => option(p, n, q)));
    list.hidden = false;
    list.scrollTop = 0;
    mark(-1);
    place();
    field.setAttribute("aria-expanded", "true");
  };

  field.addEventListener("focus", () => void load(), { once: true });
  field.addEventListener("input", () => void show());
  field.addEventListener("blur", close);
  field.addEventListener("keydown", (e) => {
    if (list.hidden) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      // the options and the field itself, in a ring
      e.preventDefault();
      const ring = shown.length + 1;
      const next = ((active < 0 ? shown.length : active) + (e.key === "ArrowDown" ? 1 : -1) + ring) % ring;
      mark(next === shown.length ? -1 : next);
    } else if (e.key === "Enter" && active >= 0) {
      e.preventDefault();
      pick(shown[active]);
    } else if (e.key === "Escape") {
      // the list closes first; the sheet's own Escape waits for the next
      e.preventDefault();
      e.stopPropagation();
      close();
    }
  });
}
