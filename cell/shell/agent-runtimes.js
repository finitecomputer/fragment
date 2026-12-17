// What each of the person's agents' runtime offers beyond its chats.
//
// Each runtime offers what it supports, and the shell shows only what an
// agent's runtime can do (AGENTS.md, "Rules and approvals"): Hermes, the
// agent's profile (its own page), its screen (its computer's desktop) and
// its own skills (its fragment's skills/, which Hermes installs); Claude
// Code, Codex and Antigravity, none of them (Paul, 2026-11-02: "different
// harness, different capabilities"). All take a hosted door (`doors`: Settings' Telegram),
// whose messages the bridge relays to any runtime (Paul, 2026-11-07:
// "Telegram row for claude yes"). The platform's own runtime (`finite`:
// docs/cloudflare-v1.md, decision 15) answers in its chats and offers
// nothing beyond them: it has no computer, so no profile page, screen,
// skills or bridge for a door. An agent's runtime is its agent.json's `runtime` (none:
// Hermes), as Settings reads it (agent-settings.js `agentJson`), chosen at
// its making and never changed: read once a page. Until it is read, or when
// its read fails, an agent is offered what it was before; a runtime this
// shell does not know is offered nothing beyond its chats.

export const RUNTIME_OFFERS = { hermes: ["profile", "screen", "skills", "doors"], claude: ["doors"], codex: ["doors"], antigravity: ["doors"], finite: [] };

// Where a new agent of `runtime` runs, chosen at its making
// (onboarding.js `makeAgent`; docs/computers.md, "What a computer is"):
// Hermes on its person's own computer, beside their other Hermes agents
// (and awake with it on an always-on seat); the platform's own runtime on
// no computer; every other runtime on a computer of its own, which runs it
// alone and always sleeps (FIN-1223).
export function ownComputer(runtime) {
  return runtime !== "hermes" && runtime !== "finite";
}

// An agent made before its runtime ran alone (FIN-1223) runs on its
// person's own computer: once a page has read its runtime, it goes to a
// computer of its own, as Add puts one made now, at a load when it is
// doing nothing (`busy`: none of its chats says it works or waits; its
// bridge there would drop a turn under way). Its computer is made, it is
// assigned there, and only then taken off theirs, each again the same, so
// a page closed midway is gone on with at the next load. Then its own
// computer is woken once: its bridge follows its chats, so a chat's
// subscription from before wakes went to agents, which names their
// computer, names it from then (runs_on.rs `subscribe`). Its fragment goes
// with it (its key, chats, skills, memories, what it may use); what its
// runtime kept in their computer's `/data` stays there. Answers whether it
// moved. Not while their computer's view says its grants went unread
// (`grantsUnread`): a row of them that computer still kept from before
// (computers.md, "Who may use what") is handed to its fragment only
// when it answers, and once it runs elsewhere it would answer that
// computer no more, so it would run with all its owner has; the next load
// asks again. One whose move was cut short after its assign is refused
// there (an answer, not unread) and goes on. A retirement:
// docs/technical-debt-ledger.md, "Agents made before their own computers".
export function moveAlone({ computerFor, computerOf, assign, unassign, busy, wake }) {
  const moving = new Set();
  return async (agent, runtime) => {
    const theirs = computerFor(agent);
    if (!ownComputer(runtime) || !theirs || theirs.agentsOwn || moving.has(agent) || busy(agent)) return false;
    if ((theirs.agents ?? []).some((a) => a.fragment === agent && a.grantsUnread)) return false;
    moving.add(agent);
    try {
      const its = await computerOf(agent);
      await assign(its.computer, agent);
      await unassign(theirs.computer, agent);
      // a wake that fails leaves it to its next start (its chat opened, a
      // message to it), a record meanwhile waking their computer
      await wake(its.computer).catch((e) => console.error("Its own computer's wake:", agent, e.message));
      return true;
    } finally {
      moving.delete(agent);
    }
  };
}

export function createRuntimes({ agentJson, agents, own, byName, read = () => {} }) {
  // agent fragment → {identity, runtime}: what was read of the agent that
  // had its name then
  const runtimes = new Map();
  const reading = new Set();
  const identityOf = (agent) => [...agents().values()].find((a) => a.fragment === agent)?.identity;
  // Reads the runtime of each of the person's agents not read yet; each read
  // that lands shows or hides what it offers (`renderOffers`). Each agent
  // whose runtime is read is told (`read`) as its read lands and at each
  // load after, while the agent of its name is the one read: one made
  // again under it since is another, read afresh. Answers once the reads
  // it began have landed (none begun: at once).
  function loadRuntimes() {
    const reads = [];
    for (const [agent, was] of runtimes) {
      const identity = identityOf(agent);
      if (identity === undefined) continue;
      if (identity === was.identity) read(agent, was.runtime);
      else runtimes.delete(agent);
    }
    for (const a of agents().values()) {
      const agent = a.fragment;
      if (!agent || runtimes.has(agent) || reading.has(agent) || !own(byName(agent) ?? {})) continue;
      reading.add(agent);
      const identity = a.identity;
      reads.push(agentJson(agent)
        .catch((e) => (e.status === 404 ? {} : null))
        .then((j) => {
          reading.delete(agent);
          if (!j || identityOf(agent) !== identity) return;
          runtimes.set(agent, { identity, runtime: typeof j.runtime === "string" ? j.runtime : "hermes" });
          renderOffers();
          read(agent, runtimes.get(agent).runtime);
        }));
    }
    return Promise.all(reads);
  }
  // Whether `agent` offers `what` ("profile", "screen").
  function offers(agent, what) {
    const runtime = runtimes.get(agent)?.runtime;
    return runtime === undefined || (RUNTIME_OFFERS[runtime] ?? []).includes(what);
  }
  // A control of what `agent` offers, drawn now and shown or hidden as its
  // runtime is read (`renderOffers`).
  function markOffer(node, agent, what) {
    node.dataset.offer = what;
    node.dataset.offerFor = agent;
    node.hidden = !offers(agent, what);
    return node;
  }
  // Each drawn control as its agent's runtime says; a line of them alone
  // (`data-offers`: Settings' Screens, its Telegram) with none shown goes
  // too, and a section's link in Settings' nav with it.
  function renderOffers() {
    if (typeof document === "undefined") return;
    for (const node of document.querySelectorAll("[data-offer]")) node.hidden = !offers(node.dataset.offerFor, node.dataset.offer);
    for (const line of document.querySelectorAll("[data-offers]")) {
      line.hidden = ![...line.querySelectorAll("[data-offer]")].some((n) => !n.hidden);
      const jump = line.id ? document.querySelector(`.settings-nav-link[data-section="${line.id}"]`) : null;
      if (jump) jump.hidden = line.hidden;
    }
  }
  return { loadRuntimes, offers, markOffer, renderOffers };
}
