// The agent fragment owns the connection. No webhook credentials go into
// agent.json, URLs, clipboard prompts, browser storage or the chat.
export function routineToken(value) {
  return value.trim().replace(/^authorization:\s*/i, "").replace(/^bearer\s+/i, "").trim();
}

export function cloudBots({ api, el, line, actionLine, newExternal, load, openChat, isOpen, reopenSettings, allFragments, labelOf, own }) {
  const path = (fragment) => "/api/cloud-bots/" + encodeURIComponent(fragment) + "/";
  const read = (fragment) => api("GET", path(fragment) + "status");
  const send = (fragment, action, body) => api("POST", path(fragment) + action, body);
  function button(text, click) {
    const b = el("button", "quiet", text);
    b.type = "button";
    b.onclick = click;
    return b;
  }

  let provider;
  async function offer(b) {
    try {
      provider ??= (await api("GET", "/api/cloud-bots")).provider;
      b.textContent = "Connect " + provider;
      b.onclick = () => setup();
    } catch {
      b.textContent = "Retry loading cloud bots";
    }
  }
  function add() {
    const b = button("Connect a cloud bot", () => offer(b));
    b.classList.add("cloud-add");
    offer(b);
    return b;
  }

  function card(a, row) {
    const box = el("div", "agent-setting");
    box.dataset.agent = a.fragment;
    const status = el("div");
    status.setAttribute("aria-live", "polite");
    box.append(row, status);
    const reconnect = button("Connect", () => setup(a));
    reconnect.dataset.cloudPair = "";
    let version = 0;
    async function refresh(initial) {
      const mine = ++version;
      try {
        const info = initial?.state ? initial : await read(a.fragment);
        if (mine !== version) return;
        if (info.state !== "connected") {
          status.replaceChildren(line("Cloud bot", "Disconnected", reconnect));
          return;
        }
        const open = button("Open chat", async () => {
          try { await load(); openChat(info.chat); }
          catch { status.append(el("p", "form-error", "Couldn’t open the chat. Try again.")); }
        });
        const disconnect = button("Disconnect", () => {
          const confirm = button("Disconnect", async () => {
            confirm.disabled = true;
            try {
              await send(a.fragment, "disconnect", { attempt: info.attempt });
              await refresh();
            } catch {
              status.replaceChildren(line("Couldn’t confirm disconnection", "Check the connection again.", button("Refresh", refresh)));
            }
          });
          confirm.dataset.cloudConfirm = "";
          status.replaceChildren(actionLine("Stop sending messages and reject pending replies? Your chat stays here.", button("Cancel", refresh), confirm));
        });
        disconnect.dataset.cloudDisconnect = "";
        status.replaceChildren(line("Cloud bot", "Connected", open), line("Access", "Addressed messages in one chat", disconnect));
      } catch {
        status.replaceChildren(line("Cloud bot", "Couldn’t check the connection.", button("Refresh", refresh)));
      }
    }
    refresh(a.info);
    return box;
  }

  function setup(agent) {
    const dialog = el("dialog", "rename-agent agent-dialog cloud-dialog");
    dialog.id = "cloud-bot";
    dialog.setAttribute("aria-labelledby", "cloud-title");
    const form = el("form");
    const heading = el("h2", null, "Connect " + (provider || "a cloud bot"));
    heading.id = "cloud-title";
    const body = el("div");
    const error = el("p", "form-error");
    error.setAttribute("role", "alert");
    error.hidden = true;
    const actions = el("div", "rename-actions");
    const close = button("Cancel", () => dialog.close());
    const submit = el("button", null, "Continue");
    submit.type = "submit";
    actions.append(close, submit);
    form.append(heading, body, error, actions);
    dialog.append(form);
    document.body.append(dialog);
    let fragment = agent?.fragment, title = agent && allFragments().find((f) => f.name === fragment)?.title;
    let step, timer, attempt, identity, chat;
    let connected = false;
    const webhook = field("cloud-url", "Webhook URL", "password");
    const token = field("cloud-token", "Authorization token", "password");
    function field(id, text, type) {
      const label = el("label", null, text);
      label.htmlFor = id;
      const input = el("input");
      input.id = id;
      input.type = type;
      input.required = true;
      input.autocomplete = "off";
      input.spellcheck = false;
      return { label, input };
    }
    function clear() { token.input.value = ""; webhook.input.value = ""; }
    function showError(e) {
      error.hidden = false;
      error.textContent = e.message;
    }
    dialog.onclose = async () => {
      clearTimeout(timer);
      clear();
      dialog.remove();
      if (attempt && !connected) {
        // Cancel only this test. A later attempt belongs to another visit.
        await send(fragment, "disconnect", { attempt }).catch(() => {});
      }
      if (fragment && isOpen()) load().then(() => reopenSettings()).catch(() => {});
    };
    async function run() {
      if (submit.disabled || !step) return;
      submit.disabled = true;
      error.hidden = true;
      try { await step(); }
      catch (e) { showError(e); }
      finally { submit.disabled = false; }
    }
    form.onsubmit = (e) => { e.preventDefault(); run(); };

    async function prepare() {
      if (!fragment) {
        title = name.input.value.trim();
        if (!title) return name.input.focus();
        ({ fragment } = await newExternal({ name: title, cloud: true }));
      }
      if (!dialog.open) return;
      const data = await send(fragment, "prepare", {});
      if (!dialog.open) return;
      provider = data.provider;
      heading.textContent = "Connect " + provider;
      identity = data.identity;
      title ||= labelOf(fragment);
      const prompt = el("textarea");
      prompt.readOnly = true;
      prompt.value = data.prompt;
      prompt.setAttribute("aria-label", "Setup message");
      const copy = button("Copy setup message", async () => {
        try { await navigator.clipboard.writeText(prompt.value); copy.textContent = "Copied"; }
        catch { prompt.hidden = false; prompt.select(); }
      });
      prompt.hidden = true;
      const reveal = button("Show message", () => {
        prompt.hidden = !prompt.hidden;
        reveal.textContent = prompt.hidden ? "Show message" : "Hide message";
      });
      const buttons = el("div", "cloud-copy");
      buttons.append(copy, reveal);
      function details() {
        body.replaceChildren(el("p", null, "1. Paste this message into your bot’s chat."), buttons, prompt,
          el("p", null, "2. Open the routine it creates. Copy these two values from the routine into Finite."),
          webhook.label, webhook.input, token.label, token.input,
          el("p", "muted", "Testing sends one sample request. Your chat stays private until you connect."));
        submit.hidden = false;
        submit.textContent = "Test connection";
        step = async () => {
          const result = await send(fragment, "test", { webhook: webhook.input.value.trim(), bearer: routineToken(token.input.value) });
          clear();
          attempt = result.attempt;
          if (!dialog.open) return send(fragment, "disconnect", { attempt });
          body.replaceChildren(el("p", null, "Waiting for " + title + " to answer the test…"));
          body.setAttribute("aria-live", "polite");
          step = null;
          submit.hidden = true;
          const check = async () => {
            if (!dialog.open) return;
            try {
              const status = await read(fragment);
              if (!dialog.open) return;
              if (status.attempt === attempt && status.state === "testing") {
                submit.hidden = true;
                step = null;
                timer = setTimeout(check, 1500);
                return;
              }
              if (status.attempt !== attempt || status.state !== "verified") {
                details();
                showError(new Error("The test expired or changed. Check your routine and try again."));
                return;
              }
              heading.textContent = title + " responded";
              body.replaceChildren(el("p", null, "Connect this bot to its own chat? It will receive messages you address to it and direct requests from your other agents there."),
                el("p", null, "It won’t receive chat history, files or access to other chats. You can disconnect at any time."));
              submit.textContent = "Connect";
              submit.hidden = false;
              step = connect;
              submit.focus();
            } catch {
              if (!dialog.open) return;
              showError(new Error("Couldn’t check the reply. Try again."));
              step = check;
              submit.textContent = "Check again";
              submit.hidden = false;
            }
          };
          timer = setTimeout(check, 500);
        };
      }
      details();
    }

    async function connect() {
      const label = labelOf(fragment) + "-chat";
      const linked = allFragments().find((f) => f.kind === "chat" && own(f) && labelOf(f.name) === label && f.agents?.includes(identity));
      chat ??= linked?.name ?? (await api("POST", "/api/fragments", { label, title, template: "chat", agent: identity })).name;
      if (!dialog.open) return;
      await send(fragment, "connect", { attempt, chat });
      connected = true;
      if (!dialog.open) return;
      heading.textContent = title + " is connected";
      body.replaceChildren(el("p", null, "Open the chat and @mention " + title + " to ask for a reply. You can close Finite while it works."));
      close.textContent = "Close";
      submit.textContent = "Open chat";
      step = async () => { await load(); if (dialog.open) { dialog.close(); openChat(chat); } };
    }
    const name = field("cloud-name", "Agent name", "text");
    name.input.maxLength = 48;
    name.input.value = provider?.replace(/ Bot$/, "") || "Assistant";
    step = prepare;
    body.append(name.label, name.input, el("p", null, "Keep your bot running in the cloud. You’ll copy a setup message into its chat next."));
    dialog.showModal();
    if (agent) run();
    else name.input.select();
  }
  return { add, card, read };
}
