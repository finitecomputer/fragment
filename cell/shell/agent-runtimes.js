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

export function createRuntimes({ agentJson, agents, own, byName }) {
  const runtimes = new Map();
  const reading = new Set();
  // Reads the runtime of each of the person's agents not read yet; each read
  // that lands shows or hides what it offers (`renderOffers`). Answers once
  // the reads it began have landed (none begun: at once).
  function loadRuntimes() {
    const reads = [];
    for (const a of agents().values()) {
      const agent = a.fragment;
      if (!agent || runtimes.has(agent) || reading.has(agent) || !own(byName(agent) ?? {})) continue;
      reading.add(agent);
      reads.push(agentJson(agent)
        .catch((e) => (e.status === 404 ? {} : null))
        .then((j) => {
          reading.delete(agent);
          if (!j) return;
          runtimes.set(agent, typeof j.runtime === "string" ? j.runtime : "hermes");
          renderOffers();
        }));
    }
    return Promise.all(reads);
  }
  // Whether `agent` offers `what` ("profile", "screen").
  function offers(agent, what) {
    const runtime = runtimes.get(agent);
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
