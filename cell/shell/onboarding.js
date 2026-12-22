import { seatOffer } from "./billing.js";
import { ownComputer } from "./agent-runtimes.js";
import { PHASE } from "./computer.js";

// Sign In, back to this view with what its address carries. It is a
// sign-in, not a switch: one WorkOS answers from a session it holds in the
// browser comes back here too, as that account.
export const signInHref = () => `/auth/login?screen_hint=sign-in&return=${encodeURIComponent(location.pathname + location.search)}`;

export function createOnboarding({ api, ui, account, fragments, computer, navigation, reads, load, skillsFragment, rosterChanged, platformHosted = () => {}, offerChanged = () => {} }) {
  const { $, el, notice, hideNotice, noticeCurrent } = ui;
  const { person, isGuest, setGuest, told } = account;
  const { allFragments, chats: listedChats, own, labelOf, titleOf, primaryAgent: mainOf, ownAgents, agentsOwnChat: ownChatOf, freeLabel, slug, seg, atHere = () => true } = fragments;
  const { computerView, computerFor = () => null, computerFailed, agents: allAgents, computerOf, computerIs, readAgain } = computer;
  // At a private home, the first run is the home's own (FIN-1266): a chat,
  // an agent or a main agent of its platform's, listed beside the home's,
  // is none of the home's (`atHere`: the page's own place's names), so a
  // home with only the platform's things still makes its first agent there.
  const chats = () => listedChats().filter((f) => atHere(f.name));
  const agents = () => new Map([...allAgents()].filter(([, a]) => atHere(a.fragment)));
  const primaryAgent = () => {
    const main = mainOf(atHere);
    return main && atHere(main.fragment) ? main : null;
  };
  const agentsOwnChat = (agent) => ownChatOf(agent, atHere);
  const { start, openChat, atHome, hasFrame, page, shownChat, welcomePath: WELCOME } = navigation;
  // A new agent's name, when its maker names none (Paul, 2026-10-03): the
  // beige boxes of an alternate 1990s, never a real one's.
  const NAMES = ["XBT-2000", "Starfire 40K", "Turbo Quasar 486", "Novatron DX", "Hyperion 9000", "Cobalt Prism 66", "Megastation LX", "Orbitron 3D", "Datastar Pro", "Pulsar 360", "Zephyr XL", "Titan MX", "Vortex 7", "Nimbus 4K", "Galaxion SE", "Powerframe 99"];

  function pickName() {
    const taken = new Set(allFragments().map((f) => titleOf(f.name)));
    const free = NAMES.filter((n) => !taken.has(n));
    return free.length ? free[Math.floor(Math.random() * free.length)] : `Unit ${allFragments().length + 1}`;
  }
  // The agent speaks first: a routine on its own `tasks`, which its computer
  // takes as a turn in its chat asked by its owner (docs/chat-records.md,
  // `tasks`), so its chat opens with its hello and no message of the
  // person's. Posted once it is in the chat, where its turn posts; its id
  // makes a retry the same record.
  //
  // A move's new agent (`from`: the finite.computer agent it was made for)
  // is empty until its import's routine runs, minutes after its Yes: its
  // hello says its upgrade is under way, and before then it answers nothing
  // as if it knew them (FIN-492, 11-22: one greeted its person as a
  // stranger, in Chinese). So it is said only while it is true: its move
  // names the agent (its Yes landed) and has not begun to import, whose
  // routine then speaks for itself (`helloDue`; FIN-817: said before the
  // Yes, a Yes that never arrived left the person told their memories were
  // coming, and no import begun). The move's page asks after each Yes
  // (`moveHello`), a page opened later for a hello lost (`resumeAdd`). Its
  // making says no hello of its own.
  // Every hello names the language their browser is set to, so an agent
  // with nothing else to go on writes in theirs.
  // A hello already posted in other words (a retry from a browser set to
  // another language, or one an older release wrote) is its hello: the
  // channel refuses its id with another body (409 `conflicting_body`), and
  // a making goes on.
  const hello = (agent, chat, from = null) =>
    api("POST", `/api/f/${agent}/channels/tasks`, {
      id: "hello",
      body: { kind: "routine", chat, text: helloText(from) },
    }).catch((e) => {
      if (e?.code !== "conflicting_body") throw e;
    });
  // whether a move's hello is due: the move of `from` names the agent `id`
  // and its import is still to come; undefined while unread
  const helloDue = (from, id) =>
    api("GET", "/api/migrations/offers").then((r) => (r?.offers ?? []).some((o) => o.old === from && o.agent === id && ["asked", "staging"].includes(o.state)), () => undefined);
  const helloText = (from) => [
    from
      ? "You were just made to take in your person's agent from finite.computer: to them, this is its upgrade, and you are that agent. Your memories, chats and skills are still on their way: a routine brings them in a few minutes. Say in a sentence or two that your upgrade is under way and that you'll write again when everything is here. Until that routine has run you know nothing about them: if they write before then, say you're still bringing yourself over, and never guess who they are or what they want."
      : "You were just made, and this is your chat with the person you work for. Say hello in a sentence or two: who you are, and what you will do for them (your SOUL.md). Start no work until they answer.",
    `Write in the language their browser is set to (${globalThis.navigator?.language || "en"}) until they write to you in another.`,
  ].join(" ");

  // ---- first run: sign in, a seat, then the default agent is made
  // (decision 10); it never goes through settings ----
  // Match the chat composer's rim reflection, including its 64px approach
  // and rounded corners, on every first-run card (Skyler's onboarding design,
  // 2026-10-22). Listen once: firstRun replaces only the card's children.
  const splashPointer = matchMedia("(hover: hover) and (pointer: fine)");
  let splashEdgeFrame = 0;
  let splashEdgePointer = null;
  function clearSplashEdge() {
    cancelAnimationFrame(splashEdgeFrame);
    splashEdgeFrame = 0;
    $("first-run-card").style.setProperty("--edge-light", "0");
  }
  $("first-run").addEventListener("pointermove", (event) => {
    if (!splashPointer.matches || event.pointerType === "touch") return;
    splashEdgePointer = { x: event.clientX, y: event.clientY };
    if (splashEdgeFrame) return;
    splashEdgeFrame = requestAnimationFrame(() => {
      splashEdgeFrame = 0;
      const card = $("first-run-card");
      const rect = card.getBoundingClientRect();
      const x = splashEdgePointer.x - rect.left;
      const y = splashEdgePointer.y - rect.top;
      const radius = parseFloat(getComputedStyle(card).borderRadius);
      const qx = Math.abs(x - rect.width / 2) - rect.width / 2 + radius;
      const qy = Math.abs(y - rect.height / 2) - rect.height / 2 + radius;
      const distance = Math.max(0, Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) + Math.min(Math.max(qx, qy), 0) - radius);
      const proximity = Math.max(0, 1 - distance / 64);
      card.style.setProperty("--edge-x", `${x}px`);
      card.style.setProperty("--edge-y", `${y}px`);
      card.style.setProperty("--edge-light", String(proximity * proximity));
    });
  });
  $("first-run").addEventListener("pointerleave", clearSplashEdge);
  $("first-run").addEventListener("scroll", clearSplashEdge, { passive: true });
  addEventListener("blur", clearSplashEdge);
  addEventListener("resize", clearSplashEdge);
  // The two ways the shell is first drawn (its first run's card, here, and
  // its layout, `showLayout`) take away "Still loading…" (index.html), so it
  // is never said beside the shell, and is said while nothing is drawn: its
  // scripts not come, or their first answers.
  function firstRun(...children) {
    $("still-loading")?.remove();
    clearSplashEdge();
    stopCardStep();
    $("layout").hidden = true;
    $("first-run").hidden = false;
    $("first-run-year").textContent = String(new Date().getFullYear());
    $("first-run-card").replaceChildren(...children);
  }
  // One step of the first run's card to another, in place (the welcome's
  // seat and its trial code: billing.js seatOffer): the card's height moves
  // from the one to the other and the new step's parts rise in, as Skyler's
  // design moves them; at once with reduced motion. Focus that was in the
  // card goes to the new step's heading.
  let cardMotion = { run: 0, animations: [] };
  function stopCardStep() {
    cardMotion.run++;
    for (const a of cardMotion.animations) a.cancel();
    cardMotion.animations = [];
    $("first-run-card").classList.remove("moving");
  }
  async function cardStep(from, to) {
    const card = $("first-run-card");
    const before = card.getBoundingClientRect().height;
    const focused = card.contains(document.activeElement);
    stopCardStep();
    const run = cardMotion.run;
    from.hidden = true;
    to.hidden = false;
    const heading = to.querySelector("h1");
    if (focused && heading) {
      heading.tabIndex = -1;
      heading.focus({ preventScroll: true });
    }
    if (!before || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const after = card.getBoundingClientRect().height;
    const ease = "cubic-bezier(.22, 1, .36, 1)";
    card.classList.add("moving");
    cardMotion.animations = [
      card.animate([{ height: `${before}px` }, { height: `${after}px` }], { duration: 520, easing: ease }),
      ...[...to.children].map((part, i) => part.animate([{ opacity: 0, transform: "translateY(9px)" }, { opacity: 1, transform: "none" }], { duration: 380, delay: 65 + Math.min(i, 8) * 45, easing: ease, fill: "backwards" })),
    ];
    await Promise.all(cardMotion.animations.map((a) => a.finished.catch(() => {})));
    if (run === cardMotion.run) stopCardStep();
  }
  function showLayout() {
    $("still-loading")?.remove();
    $("first-run").hidden = true;
    $("layout").hidden = false;
  }
  const PITCH = "Welcome to Finite";
  const SUBTITLE = "Superintelligent agents for you and your organization";
  function signIn() {
    // back to this view, with what its address carries (a mailed trial's
    // code), whichever screen of AuthKit's each opens on
    const back = location.pathname + location.search;
    const go = el("a", "primary", "Sign Up");
    go.href = `/auth/login?screen_hint=sign-up&return=${encodeURIComponent(back)}`;
    const other = el("a", "secondary splash-secondary", "Sign In");
    other.href = signInHref();
    firstRun(el("h1", null, PITCH), el("p", null, SUBTITLE), go, other);
  }
  // "Use another account" (`POST /auth/switch`, docs/api.md, Sign-in), back
  // to `back`: WorkOS keeps its own sign-in in the browser (clearing this
  // site's data leaves it), and Sign in comes back as that account without
  // asking. A switch ends this session here, if there is one, and that one
  // there (whose logout comes back to the platform's root, not `back`), so
  // the next sign-in asks who is signing in. A form: the shell's
  // `form-action 'self'` lets the browser leave for WorkOS only from the
  // page its answer is.
  function switchForm(back, cls = "quiet") {
    const other = el("form");
    other.method = "post";
    other.action = `/auth/switch?return=${encodeURIComponent(back)}`;
    const use = el("button", cls, "Use another account");
    use.type = "submit";
    other.append(use);
    return other;
  }
  // Who is signed in, wherever someone is told they have no seat (a guest:
  // `GET /api/seat`): a browser's autofill can sign someone in as an email
  // their seat is not under, a new guest, whose seat waits under the other
  // (2026-10-20, in production). The email is their latest sign-in's.
  function noSeatSaid() {
    const p = el("p", "no-seat");
    if (person().email) p.append("You're signed in as ", el("strong", null, person().email), ". ");
    p.append("This account has no seat. If your team gave you a seat under another email, use another account.");
    return p;
  }
  // A new person's welcome (docs/billing.md, "The shell"): what this is, the
  // one seat and a trial code, then Stripe's Checkout, whose return comes
  // back here (`?checkout=<session>`, or `?checkout=canceled`), as a mailed
  // trial's link does (`?trial=<code>`). Someone who is no guest (a seat
  // bought, an org's claimed at sign-in, or the deployment's plan) goes home,
  // or on to the first agent; a guest is offered the seat, whatever they
  // own (one whose seat ended keeps their chats).
  async function welcome() {
    const q = new URLSearchParams(location.search);
    const back = q.get("checkout");
    const paid = back && back !== "canceled" ? back : null;
    const goHome = () => {
      history.replaceState(null, "", "/");
      return start();
    };
    if (paid && chats().some(own)) {
      // a seat paid for again: applied, then home
      await api("POST", `/api/billing/sessions/${encodeURIComponent(paid)}`, {}).catch(() => {});
      return goHome();
    }
    if (paid) return creatingAgent({ session: paid });
    const mine = await api("GET", "/api/seat").catch(() => null);
    if (mine) setGuest(mine.guest);
    if (!isGuest()) return chats().some(own) ? goHome() : creatingAgent(mine?.seat ? {} : null);
    history.replaceState(null, "", WELCOME);
    // LATER (fbfc's import; not built): "Import your finite.computer agent",
    // a choice beside the seats for someone moving their agent here. Its
    // place is kept, hidden, until the import is built.
    const imports = el("button", "plan", "Import your finite.computer agent");
    imports.type = "button";
    imports.dataset.slot = "import";
    imports.hidden = true;
    // who is signed in, and another account (back here, its trial code kept),
    // under whichever step the card shows
    const trial = q.get("trial");
    const foot = el("div", "welcome-foot");
    foot.append(noSeatSaid(), switchForm(trial ? `${WELCOME}?trial=${encodeURIComponent(trial)}` : WELCOME, "text"));
    // someone shared something with them first, or they are told something
    // (an invite): it is still theirs to open, or to answer
    if (allFragments().length || told()) {
      const home = el("a", "text", "Not now");
      home.href = "/";
      foot.append(home);
    }
    const out = el("form");
    out.method = "post";
    out.action = "/auth/logout";
    const leave = el("button", "text", "Sign out");
    leave.type = "submit";
    out.append(leave);
    foot.append(out);
    const canceled = el("div", "ticket");
    canceled.append(el("p", null, "Checkout was canceled: nothing was bought."));
    const top = [el("h1", null, PITCH), el("p", null, SUBTITLE), ...(back === "canceled" ? [canceled] : [])];
    firstRun(...seatOffer({ api, el, step: cardStep }, mine, trial, top), imports, foot);
  }
  // A seat before the first agent. Checkout's return names its session,
  // applied at once (whatever Stripe's webhook's timing; again, it changes
  // nothing) and kept in the address until its seat holds, so a reload
  // applies it again. Then the seat's plan reaches the ledger from the
  // registry, a moment after, and the first run's creates are a seat's.
  // Bounded: SEAT_WAIT_MS.
  const SEAT_WAIT_MS = 30_000;
  async function seated(session) {
    if (session) {
      // a refusal said plainly, with what to do (Try again retries it; the
      // platform's words go to the console, for us)
      const mine = await api("POST", `/api/billing/sessions/${encodeURIComponent(session)}`, {}).catch((e) => {
        console.warn("A seat's Checkout return was not applied:", e);
        throw new Error(
          e.status === 404
            ? "This payment wasn't found. Choose a seat to start again."
            : "We couldn't confirm your payment yet. If you were charged, try again in a moment.",
        );
      });
      if (!mine.seat?.good) throw new Error("Your payment has not reached us yet: try again in a moment.");
      history.replaceState(null, "", "/");
    }
    const t0 = Date.now();
    for (;;) {
      const ledger = await api("GET", "/api/ledger").catch(() => null);
      // as the ledger decides a create (`permit::guest`): a plan, and a
      // seat not canceled (a restored seat's push may lag the registry's)
      if (ledger && ledger.plan !== "guest" && ledger.seat !== "canceled") return;
      if (Date.now() - t0 > SEAT_WAIT_MS) throw new Error("Your seat has not reached your account yet: try again in a moment.");
      await new Promise((r) => setTimeout(r, 500));
    }
  }
  // The first agent (Paul, 2026-10-03: no question asked): the person's
  // default agent, in charge, made with its computer and its chat. The chat
  // is made first and opens at once (Skyler, 2026-10-12), so they may write
  // while the rest is made; its page sends only once the agent is a member
  // (a message from before its joining starts nothing: docs/chat-records.md).
  // What the chat shows of the making is the platform's word alone (Paul,
  // 2026-10-13: nothing fake or optimistic): a step is done once its call
  // answered, the computer's phase is its view's, and nothing is said in the
  // agent's name. Nothing of it is kept in this browser: a reload reads the
  // list again (`owesFirstAgent`, `resumeAdd`) and goes on from what was made.
  const SETUP_WAIT_MS = 4 * 60_000;
  // the first run or an Add while it runs, or after it failed (Try again, in
  // its chat): { label, title, role, job, added, agent, written, chat, made,
  // joined, ready, error }; null otherwise
  let setup = null;
  let setupRun = null;
  // the "Making your agent…" notice the making said (its ask), if any
  let makingSaid = null;
  // What the first run's chat shows of it (the roster's `setup`, to that
  // chat's frame alone): each step done, being done, not yet, or failed,
  // and what failed.
  function setupFor(name) {
    if (!setup || setup.chat !== name) return null;
    // its name as the list says it once it is made (renamed meanwhile, the new one)
    const made = allFragments().find((f) => f.kind === "agent" && own(f) && labelOf(f.name) === setup.label);
    const t = made ? titleOf(made.name) : setup.title;
    const step = (text, done, now) => ({ text, state: done ? "done" : !now ? "todo" : setup.error ? "failed" : "doing" });
    // the computer that runs it: its own (`ownComputer`), else theirs
    const c = (setup.agent && computerFor(setup.agent)) || computerView();
    return {
      steps: [
        step(setup.made ? `${t} is made` : `Making ${t}`, setup.made, !setup.made),
        step(setup.joined ? `${t} is in this chat` : `Adding ${t} to this chat`, setup.joined, setup.made && !setup.joined),
        step(setup.ready ? `${t} is ready` : c?.phase === "awake" ? `${t} is starting on its computer` : `Its computer: ${PHASE[c?.phase] ?? "not made yet"}`, setup.ready, setup.joined && !setup.ready),
      ],
      error: setup.error,
    };
  }
  function setupChanged(change) {
    Object.assign(setup, change);
    rosterChanged();
  }
  // Its job (its SOUL.md, written once: an agent already set up keeps its
  // own), never its name: that is its agent fragment's title alone, which a
  // rename changes (Paul, 2026-10-16: renamed, its job still said the old one).
  const firstSoul = (owner) => `You are ${owner}'s default agent: the first one they talk to, and in charge of the rest. Help with whatever they ask. When a job would be better as an app, or as an agent of its own, say so and offer to set it up. The first time you talk, say hello briefly and ask what they'd like to start with.\n`;
  // Its chat's own title (Paul, 2026-10-16), never the agent's name, which the
  // sidebar shows above it.
  const FIRST_CHAT = "Your first chat";
  // The name of NAMES an earlier try's label was made from (`freeLabel(slug(name))`,
  // maybe with its `-<n>`), so a retry names its agent as that try would have.
  const nameOfLabel = (label) => NAMES.find((n) => new RegExp(`^${slug(n)}(-[0-9]+)?$`).test(label));
  // a chat an earlier try made before its agent: theirs, `<label>-chat`, no agent in it
  const unjoined = (f) => own(f) && !f.agents?.length && /-chat$/.test(labelOf(f.name));
  // A chat on screen at home that the making does not go on in (shared
  // with them, or another of theirs; opened by them, or by the page as it
  // was asked: shell.js `start`): the making covers it never, nor leaves
  // it for its own chat, which comes to the sidebar (Paul, 2026-12-21).
  const elsewhere = (shown = shownChat()) => {
    if (!shown || shown === setup?.chat) return false;
    const f = allFragments().find((x) => x.name === shown);
    return !f || !unjoined(f);
  };
  // The first run's one question (FIN-1287): does this seat's person have
  // an agent of their own? Their agents are the ones the sidebar lists
  // (chat-list.js `ownAgents`): each a computer of theirs, or the
  // platform, runs for them, as its read says; never a fragment's kind,
  // nor a chat's members. Its one decider: the shell's start, each read
  // that answers, each arrival home, the offer of it (`offered`) and every
  // making ask it. Three answers (Paul, 2026-12-21):
  // - not owed: a guest, or an agent of theirs.
  // - owed: a seat's person with none, whatever is shared with them.
  // - unknown: their seat, their list or their agents (their computers'
  //   read) unread: nothing is made, the first run put off until a read
  //   answers (`resumeFirstRun`), with nothing to show said so, with Try
  //   again (`nothingYet`).
  // An agent made but cut short (on no computer yet, or not yet in its
  // chat) is the making's to finish (`creatingAgent`'s own names, `resumeAdd`).
  const OWED = "owed";
  const NOT_OWED = "not owed";
  const UNKNOWN = "unknown";
  let owedNow = UNKNOWN;
  let deciding = 0;
  // their seat as the decider read it again (`GET /api/seat`'s answer)
  let seatRead = null;
  async function owesFirstAgent() {
    deciding++;
    try {
      const owed = await firstRunAnswer();
      if (owed === UNKNOWN) firstRunPutOff = true;
      if (owed !== owedNow) {
        owedNow = owed;
        offerChanged();
      }
      return owed;
    } finally {
      deciding--;
    }
  }
  async function firstRunAnswer() {
    // their seat unread as the page started (shell.js `start`): asked here
    if (isGuest() === null) {
      const mine = await api("GET", "/api/seat").catch(() => null);
      if (!mine) return UNKNOWN;
      seatRead = mine;
      setGuest(!!mine.guest);
    }
    if (isGuest()) return NOT_OWED;
    if (reads().listFailed || reads().updating || computerFailed()) return UNKNOWN;
    return ownAgents().some((a) => atHere(a.fragment)) ? NOT_OWED : OWED;
  }
  // Nothing to show at home (shell.js `start`): the first run unknown, it
  // couldn't check for their agent, said with Try again (the line's read,
  // which goes on with the first run once it answers: `resumeFirstRun`);
  // else no chats yet.
  let uncheckedSaid = null;
  function nothingYet() {
    if (owedNow !== UNKNOWN) return void notice("No chats yet", "Make an agent to start.");
    const again = el("button", "primary", "Try again");
    again.type = "button";
    again.onclick = () => readAgain(again);
    uncheckedSaid = notice("Couldn't check for your agent", null, again);
  }
  // The first run's question, put off while it is unknown (`owesFirstAgent`)
  // or as a page started away from home (shell.js `start`), is asked
  // again by each read that answers (`load`: Try again's, or the list's
  // socket's) and each arrival home (`openChat`, the one way there), while
  // the person is at home, and after it too (they may have gone to Settings
  // meanwhile: then their way back asks it). Owed, it is made once
  // (`creatingAgent`); not owed, an Add a reload cut short goes on
  // (`resumeAdd`), as the shell's start asks too.
  let firstRunPutOff = false;
  async function resumeFirstRun() {
    // away from home nothing is made: asked again for the offer alone
    if (!atHome()) return offerAgain();
    firstRunPutOff = false;
    const owed = await owesFirstAgent();
    if (owed === UNKNOWN) return;
    if (!atHome()) firstRunPutOff = true;
    else if (owed === OWED) creatingAgent();
    else {
      if (noticeCurrent(uncheckedSaid)) nothingYet();
      await resumeAdd();
    }
  }
  // A making a reload cut short once the first agent is made (Settings'
  // Add agent): a chat of theirs, `<label>-chat`, with no message yet (its
  // page sends nothing before its agent is in it), and their agent
  // `<label>`. Not yet in it, it is made on from there, named as it was:
  // Add made its agent, its job and its role before its chat (`makeAgent`).
  // In it, only its hello may be missing: it is posted again (the same
  // record), once a page; a move's, only while it is due (`helloDue`). Put
  // off, as the first run is, while a read failed, or once the person left
  // home: nothing is made away from home. Whether it went on with one:
  // a page that starts at home asks before it opens a chat, so that chat
  // opens as its making's (shell.js `start`: its card, no Send before its
  // agent is in it).
  const helloAgain = new Set();
  async function resumeAdd() {
    if (setup || isGuest()) return;
    if (reads().listFailed || reads().updating || computerFailed()) {
      firstRunPutOff = true;
      return;
    }
    for (const chat of chats().filter((f) => own(f) && /-chat$/.test(labelOf(f.name)) && !f.previewAt && !f.listed?.length)) {
      const label = labelOf(chat.name).slice(0, -"-chat".length);
      const agent = allFragments().find((f) => f.kind === "agent" && own(f) && labelOf(f.name) === label);
      if (!agent) continue;
      const id = [...agents().values()].find((a) => a.fragment === agent.name)?.identity;
      // made, in another chat of this label (this one a create's whose answer was lost)
      if (id && chats().some((c) => c !== chat && own(c) && labelOf(c.name) === labelOf(chat.name) && (c.agents ?? []).includes(id))) continue;
      let joined = !!id && (chat.agents ?? []).includes(id);
      if (id && !joined) {
        // asked of the chat: a row may not name its agents yet
        const members = await api("GET", `/api/f/${seg(chat.name)}/members`).catch(() => null);
        if (!members) {
          firstRunPutOff = true;
          continue;
        }
        joined = (members.members ?? []).some((m) => m.principal === id);
      }
      if (joined) {
        if (!helloAgain.has(chat.name)) {
          helloAgain.add(chat.name);
          // a move's agent says its own (agent.json `from`) while it is due
          // (`helloDue`), and none else: unread, either, put off until a read
          // answers, never the other hello
          const from = await api("GET", `/api/f/${seg(agent.name)}/file?path=agent.json`).then((json) => json?.from ?? null, (e) => (e?.status === 404 ? null : undefined));
          const due = from === undefined ? undefined : from ? await helloDue(from, id) : true;
          if (due === undefined) {
            helloAgain.delete(chat.name);
            firstRunPutOff = true;
          } else if (due) hello(agent.name, chat.name, from).catch(() => helloAgain.delete(chat.name));
        }
        continue;
      }
      if (!atHome()) {
        firstRunPutOff = true;
        return;
      }
      if (setup) return;
      // made on, a move's agent says no hello (`agentWritten` reads its
      // agent.json's `from`): its move's is said once its Yes lands
      setup = { label, title: titleOf(agent.name), role: null, job: addedJob, added: true, agent: agent.name, written: false, chat: null, made: false, joined: false, ready: false, error: null };
      creatingAgent();
      return true;
    }
    return false;
  }
  // Another agent's job (Settings' Add agent): what it does is its role
  // (its `meta.role`, which its runtime tells it), never copied here.
  const addedJob = (owner) => `You are one of ${owner}'s agents. Help with whatever they ask, in your role. The first time you talk, say hello briefly and ask what they'd like to start with.\n`;
  // Another agent, named and given a role by its person (Settings' Agents,
  // Add; Paul, 2026-10-30), made as the first is but for its order: the
  // agent with its job and role, then its own chat, open at once, the
  // making's steps in it, then its hello (`resumeAdd` goes on after a
  // reload). One making at a time: one under way, or failed and waiting for
  // Try again in its chat, is the one to finish first. An agent of theirs
  // of this name on no computer and with no chat of its own (an Add cut
  // short before its chat, or one made elsewhere) is the one made on.
  // A making that failed before its chat, asked from a page, is Add's to say
  // (it rejects): nothing is drawn over the page, and Add again goes on with
  // what was made.
  // `quiet` (the move's page): its chat is made but not opened, the page
  // staying as it is; answered with what was made (`{chat, id, computer,
  // agent}`). `from`: the old finite.computer agent it is made for, kept in
  // its agent.json (`from`), so the page finds it again (move-page.js
  // `madeFor`); its hello is the page's, after its Yes (`moveHello`).
  // `agent`: the one made for it before, which the page found so: gone on
  // with by its own label (its chat too, one made whose answer was lost),
  // under the name it has, never another made.
  async function addAgent({ name, role, runtime = "hermes", quiet = false, from = null, agent = null }) {
    if (setup) throw new Error("Another agent is being made: finish it in its chat first.");
    const placed = new Set([...agents().values()].map((a) => a.fragment));
    const left = agent ?? allFragments().find((f) => f.kind === "agent" && own(f) && titleOf(f.name) === name && !placed.has(f.name) && !agentsOwnChat(f.name))?.name;
    setup = { label: left ? labelOf(left) : freeLabel(slug(name)), title: agent ? titleOf(agent) : name, role: role || null, runtime, job: addedJob, added: true, quiet, from, agent: left ?? null, written: false, chat: null, made: false, joined: false, ready: false, error: null };
    lastMade = null;
    const unsaid = await creatingAgent();
    if (unsaid) throw new Error(unsaid);
    return lastMade;
  }
  let lastMade = null;
  // The first run's agent, named as an earlier try named it, if one did.
  async function defaultAgent() {
    await load();
    if (!setup) {
      // an earlier try's names, by what it made: its agent, else its chat's
      // label (the chat's title is its own)
      const agent = primaryAgent();
      const chat = agent ? null : chats().find(unjoined);
      const earlier = agent ? labelOf(agent.fragment) : chat ? labelOf(chat.name).slice(0, -"-chat".length) : null;
      const title = agent ? titleOf(agent.fragment) : (earlier && nameOfLabel(earlier)) || pickName();
      setup = { label: earlier ?? freeLabel(slug(title)), title, role: null, job: firstSoul, added: false, agent: null, written: false, chat: null, made: false, joined: false, ready: false, error: null };
    }
    return makeAgent();
  }
  // An agent and its own chat, as `setup` names them (the first run's, and
  // Settings' Add agent's): each step reuses what an earlier try made,
  // including a create whose response was lost. The chat's frame opens
  // once: a draft in it stays put.
  async function makeAgent() {
    setupChanged({ error: null });
    const { label } = setup;
    if (setup.added) await agentWritten();
    const chatName = allFragments().find((f) => f.kind === "chat" && own(f) && labelOf(f.name) === `${label}-chat`)?.name ??
      (await api("POST", "/api/fragments", { label: `${label}-chat`, template: "chat", title: FIRST_CHAT })).name;
    setupChanged({ chat: chatName });
    // its chat open already (they opened it, and the first run went on
    // from there): its card says what is made, and "Making your agent…"
    // goes, if nothing has been said since
    if (!setup.quiet && hasFrame(chatName) && noticeCurrent(makingSaid)) hideNotice();
    await load();
    if (!setup.quiet && !hasFrame(chatName) && !elsewhere()) openChat(chatName);

    // These can run together once the chat is on screen. The computer is
    // assigned before it wakes, with the agent's configuration deployed. An
    // agent on the platform's own runtime (`finite`, an operator's:
    // docs/cloudflare-v1.md, decision 15) has none: the platform takes it.
    // One that runs alone (`ownComputer`: Claude Code's) has a computer of
    // its own, made once its agent fragment is, whose key names it.
    const onPlatform = setup.runtime === "finite";
    const alone = ownComputer(setup.runtime ?? "hermes");
    const prepared = await Promise.allSettled([skillsFragment(), onPlatform || alone ? null : computerOf()]);
    // Finish both before offering Retry: no previous create is left in flight.
    for (const result of prepared) if (result.status === "rejected") throw result.reason;
    const agent = await agentWritten();
    // one already on a computer (an Add a release before began, gone on
    // with after a reload: Codex, FIN-1223) stays there
    const computer = alone ? (computerFor(agent) ?? (await computerOf(agent))) : prepared[1].value;
    let id;
    if (onPlatform) {
      id = (await api("PUT", `/api/platform/agents/${seg(agent)}`, {})).identity;
      if (!id) throw new Error("the platform did not take it");
      platformHosted(agent, id);
    } else {
      const assigned = await api("PUT", `/api/computers/${seg(computer.computer)}/agents/${seg(agent)}`, {});
      id = assigned.agents.find((a) => a.fragment === agent)?.identity;
      if (!id) throw new Error("its computer did not take it");
    }
    await api("POST", `/api/f/${agent}/deploy`, {});
    setupChanged({ made: true });
    // its joining is what lets the chat's page send (and wakes its computer)
    await api("PUT", `/api/f/${chatName}/members/${seg(id)}`, { role: "editor" });
    setupChanged({ joined: true });
    // a move's agent's hello waits for its Yes (`moveHello`); one on the
    // platform runs no routine (its hello's), and speaks when spoken to
    if (!setup.from && !onPlatform) await hello(agent, chatName);
    if (computer) api("POST", `/api/computers/${seg(computer.computer)}/wake`, {}).then(computerIs).catch(() => {});
    await load();
    return { chat: chatName, id, computer: computer?.computer ?? null, agent };
  }
  // Its agent fragment's name: made unless a try made it (`setup.agent`, else
  // found by its label), with its job, tier and role written once (an agent
  // already set up keeps its own).
  async function agentWritten() {
    const { label, title, job } = setup;
    let agent = setup.agent ?? allFragments().find((f) => f.kind === "agent" && own(f) && labelOf(f.name) === label)?.name;
    if (!agent) agent = (await api("POST", "/api/fragments", { label, template: "agent", title })).name;
    setupChanged({ agent });
    if (setup.written) return agent;
    // Written, it may name the old agent a move made it for (`from`): a
    // making gone on with after a reload, by Add's or the first run's way
    // (a mover's first agent here), knows it only from here, and says no
    // hello of its own (its move's waits for its Yes).
    // (any answer but 404 is written, whatever it holds)
    const read = await api("GET", `/api/f/${seg(agent)}/file?path=agent.json`).then((json) => ({ json }), (e) => { if (e.status === 404) return null; throw e; });
    if (read) {
      if (read.json?.from && !setup.from) setupChanged({ from: read.json.from });
      // one made for a runtime (an Add gone on with after a reload) is so
      // still: the platform's, or one on a computer of its own
      if (typeof read.json?.runtime === "string") setupChanged({ runtime: read.json.runtime });
    } else {
      const owner = person().email || "your person";
      // what it runs on, as the bridge reads it (docs/bridge.md): another
      // runtime named (Claude Code, Codex, Antigravity, the platform's own), else Hermes
      // (none named) on the deployment's default route (none named)
      const runs = setup.runtime && setup.runtime !== "hermes" ? { runtime: setup.runtime } : {};
      if (setup.from) runs.from = setup.from;
      const files = [{ path: "SOUL.md", text: job(owner) }, { path: "agent.json", text: JSON.stringify(runs, null, 2) + "\n" }];
      // its role, beside its name in its face, before its job (whose file
      // says it is written: a retry sets the role again, the same)
      if (setup.role) await api("PUT", `/api/f/${seg(agent)}/face`, { role: setup.role });
      await api("POST", `/api/f/${agent}/files`, { key: "agent-default", message: "its job", files });
    }
    setupChanged({ written: true });
    return agent;
  }
  // Ready: its computer awake, and the agent following its chat (its wake
  // subscription, which its guest makes as it follows: the chat's owner sees
  // it). The computer as it answered is shown at once (its phase, in the chat).
  // An agent on the platform has no computer: following its chat is ready
  // (the platform makes its subscription as it joins).
  async function agentReady({ chat, id, computer }) {
    const [c, subs] = await Promise.all([
      computer ? api("GET", "/api/computers").then((v) => v.computers?.find((x) => x.computer === computer)) : null,
      api("GET", `/api/f/${chat}/subscriptions`),
    ]);
    const follows = (subs.subscriptions ?? []).some((x) => x.wake && x.principal === id && x.channel === "chat");
    if (!computer) return follows;
    computerIs(c);
    // a wake refused (its owner's credit) is said, not waited out
    if (c?.why && c.phase !== "awake") throw Object.assign(new Error(c.why), { refused: true });
    return c?.phase === "awake" && follows;
  }
  // `seat` (`{session?}`): a seat comes first (`seatFirst`), then the agent;
  // over a chat it does not go on in, the seat is waited for in its run,
  // nothing said (shell.js `start`: a chat the page was asked to show).
  // At home, the middle column says what is being made until its chat is,
  // but over a chat it does not go on in (`elsewhere`), which stays open;
  // a page open (Settings' Add, a reload there going on with one) stays as
  // it is until the chat is made and opens, nothing said over it (Paul,
  // 11-01: "Making your agent…" over Settings). An Add's failure before
  // its chat, a page open, is answered (its asker's to say: its dialog, the
  // move's page), its making let go so an Add goes on with what was made;
  // the first run's is said there, with Try again (FIN-1287: it was said
  // nowhere, and nothing made it again).
  function creatingAgent(seat = null) {
    if (seat && !elsewhere()) return seatFirst(seat);
    if (setupRun) return setupRun;
    showLayout();
    if (!page() && !elsewhere()) {
      history.replaceState(null, "", "/");
      if (!setup?.chat || !hasFrame(setup.chat)) makingSaid = notice("Making your agent…");
    }
    let left = false;
    setupRun = (async () => {
      if (seat) await seated(seat.session);
      // One making at a time among this person's tabs (the browser's Web
      // Locks); the first run's asks again as it starts whether it is still
      // owed, and makes on from what the platform holds then, never a name
      // an earlier try chose: two tabs, or a Try again after another tab
      // made it, make one agent and one chat (FIN-1287). Not owed (made
      // meanwhile) or unknown (put off: `owesFirstAgent`), nothing is made.
      let owed = OWED;
      const made = await oneAtATime(async () => {
        if (!setup?.added) {
          await load();
          owed = await owesFirstAgent();
          // its own agent and chat made already (Try again after a step
          // after them failed: its joining, its hello), it finishes what is
          // left, owed or not; else, only owed, from what the platform holds
          const itsOwn = !!setup?.agent && !!setup?.chat;
          if (owed === UNKNOWN || (owed === NOT_OWED && !itsOwn)) return null;
          if (!itsOwn) setup = null;
        }
        return defaultAgent();
      });
      if (!made) {
        setup = null;
        // made meanwhile (another tab): what that making left (its joining,
        // its hello) is finished as an arrival home finishes it, once this
        // one has let go (`resumeFirstRun`)
        left = owed === NOT_OWED;
        // and "Making your agent…" still all that is shown: its chat opens,
        // as a page at home opens one
        if (noticeCurrent(makingSaid)) {
          hideNotice();
          const agent = owed === NOT_OWED && atHome() ? primaryAgent() : null;
          const itsChat = agent && agentsOwnChat(agent.fragment);
          if (itsChat) openChat(itsChat.name);
        }
        rosterChanged();
        return null;
      }
      lastMade = made;
      // a quiet making (the move's page) is done once made, its computer
      // assigned and it in its chat: what it is made for wakes it (its
      // move's routine), and a wake its computer's view refused a moment
      // ago (a guest's, comped since) is no answer about it
      const quiet = !!setup?.quiet;
      const t0 = Date.now();
      for (; !quiet; ) {
        let ready = false;
        try {
          ready = await agentReady(made);
        } catch (e) {
          if (e.refused) throw e;
        }
        if (ready) break;
        if (Date.now() - t0 > SETUP_WAIT_MS) throw new Error("Its computer is taking longer than usual to start. What you send waits for it; Try again looks again.");
        await new Promise((r) => setTimeout(r, 1500));
      }
      setupChanged({ ready: true });
      setup = null;
      rosterChanged();
      await load();
    })().catch((err) => {
      if (setup) setupChanged({ error: err.message || "It did not answer." });
      // its chat says it (its steps), and "Making your agent…" goes
      if (setup?.chat && hasFrame(setup.chat)) {
        if (noticeCurrent(makingSaid)) hideNotice();
        return null;
      }
      if (page() && setup?.added) {
        setup = null;
        return err.message || "It did not answer.";
      }
      // a chat open that it does not go on in: nothing over it; its own
      // chat, made, says it (its steps, Try again); else it is put off to
      // the next read that answers, or arrival home
      if (!page() && elsewhere()) {
        if (!setup?.chat) {
          setup = null;
          firstRunPutOff = true;
        }
        return null;
      }
      const retry = el("button", "primary", "Try again");
      retry.type = "button";
      retry.onclick = () => creatingAgent();
      notice("Your agent could not start", err.message, retry);
      return null;
    }).finally(() => {
      setupRun = null;
      offerChanged();
      if (left) {
        firstRunPutOff = true;
        resumeFirstRun().catch(() => {});
      }
    });
    offerChanged();
    return setupRun;
  }
  // Asked again for the offer alone (a read that answered, on any page:
  // shell.js `load`, `resumeFirstRun`), unless a decision is under way,
  // which will say it.
  function offerAgain() {
    return deciding ? null : owesFirstAgent().catch(() => {});
  }
  // one making at a time among this person's tabs, where the browser can hold a lock
  const oneAtATime = (make) => (globalThis.navigator?.locks ? navigator.locks.request(`fragment-first-run:${person()?.id ?? ""}`, make) : make());
  // A seat before the first agent (the welcome's: a Checkout's return, or a
  // seat given whose plan is on its way): the welcome's card says it is
  // being set up until the platform says it holds (`seated`; Checkout's
  // return stays in the address until then, so a reload applies it again),
  // then the agent is made in its chat (`creatingAgent`). Refused, it says
  // why, with Try again and Choose a seat (the welcome's seats again).
  function seatFirst(seat) {
    const step = el("li", "doing", "Setting up your seat");
    const list = el("ol", "creating-steps ticket");
    list.append(step);
    const error = el("p", "form-error");
    error.hidden = true;
    const retry = el("button", "primary", "Try again");
    retry.type = "button";
    retry.hidden = true;
    retry.onclick = () => creatingAgent(seat);
    const choose = el("button", "text", "Choose a seat");
    choose.type = "button";
    choose.hidden = true;
    choose.onclick = () => {
      history.replaceState(null, "", WELCOME);
      welcome().catch((e) => notice("This page did not load", e.message));
    };
    firstRun(el("h1", null, "Setting up your seat…"), list, error, retry, choose);
    seated(seat.session).then(
      () => {
        step.className = "done";
        // a seat now, as the ledger said: the shell offers what a seat makes
        setGuest(false);
        return creatingAgent();
      },
      (err) => {
        step.className = "failed";
        error.textContent = err.message;
        error.hidden = false;
        retry.hidden = false;
        choose.hidden = false;
      },
    );
  }
  return { signIn, showLayout, welcome, switchForm, noSeatSaid, setupFor, owesFirstAgent, resumeFirstRun, resumeAdd, creatingAgent, addAgent, nothingYet,
    setupChat: () => setup?.chat ?? null,
    setupState: () => setup && [setup.chat, setupFor(setup.chat)],
    setupPending: () => setup && !setup.joined,
    retrySetup: (name) => { if (name === setup?.chat && setup.error) creatingAgent(); },
    // a move's agent's hello, as `addAgent` answered it, if it is due
    moveHello: async ({ agent, chat, id }, from) => {
      if (await helloDue(from, id)) await hello(agent, chat, from);
    },
    putOff: () => firstRunPutOff,
    offerAgain,
    // their seat as the decider read it again, its first read having failed (shell.js `start`)
    seat: () => seatRead,
    // "Set up your agent" offered (shell.js `firstAgentOffer`): exactly
    // while the decider says owed and nothing is making it
    offered: () => owedNow === OWED && !setupRun,
    // owed as a page starts away from home (shell.js `start`)
    putOffFirstRun: () => { firstRunPutOff = true; },
    // a chat a page was asked to show that the making goes on beside, never in (shell.js `start`)
    beside: (name) => elsewhere(name),
  };
}
