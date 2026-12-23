// A person's app in Apps and an admin's app in Settings use the same dialog.
// Read on open, since someone may have answered an offer since the list loaded.
export function ownership({ el, api }, app, refresh) {
  const open = el("button", "quiet", "Ownership");
  open.type = "button";
  open.dataset.ownership = app.name;
  open.setAttribute("aria-haspopup", "dialog");
  open.onclick = async () => {
    const path = `/api/f/${encodeURIComponent(app.name)}/owner`;
    const title = app.title || app.name;
    const dialog = el("dialog", "rename-agent");
    const form = el("form");
    const heading = el("h2", null, title);
    heading.id = "ownership-title";
    dialog.setAttribute("aria-labelledby", heading.id);
    const cancel = el("button", null, "Cancel");
    cancel.type = "button";
    cancel.onclick = () => dialog.close();
    const actions = el("div", "rename-actions");
    actions.append(cancel);
    form.append(heading, actions);
    dialog.append(form);
    dialog.onclose = () => dialog.remove();
    document.body.append(dialog);
    dialog.showModal();

    function show({ owner, yourOrg, moving, cantMove }) {
      if (!dialog.open) return;
      const give = owner.kind === "org";
      const email = el("input");
      const submit = el("button", null, moving ? "Withdraw" : give ? "Give" : "Move");
      submit.type = "submit";
      const error = el("p", "form-error");
      error.setAttribute("role", "alert");
      error.hidden = true;
      actions.replaceChildren(cancel, submit);
      form.replaceChildren(heading, error, actions);
      if (moving) {
        heading.textContent = title;
        form.insertBefore(el("p", null, `Waiting for ${moving.to.name || moving.to.email || "a reply"}`), error);
        cancel.textContent = "Done";
        cancel.focus();
      } else if (give) {
        heading.textContent = `Give “${title}” to…`;
        Object.assign(email, { type: "email", required: true, maxLength: 320, placeholder: "Email address" });
        email.setAttribute("aria-label", "Email address");
        form.insertBefore(email, error);
        email.focus();
      } else if (yourOrg) {
        heading.textContent = `Move “${title}” to ${yourOrg.name}?`;
      } else {
        // their org can't take it yet (no credit of its own): why, in
        // place of a Move that would be refused
        heading.textContent = cantMove ? `“${title}” can’t move to your org yet` : "This app can’t be moved.";
        if (cantMove) form.insertBefore(el("p", null, cantMove), error);
        submit.remove();
        cancel.textContent = "Close";
        return;
      }
      form.onsubmit = async (event) => {
        event.preventDefault();
        if (submit.disabled) return;
        submit.disabled = true;
        error.hidden = true;
        try {
          const to = give ? { kind: "person", email: email.value.trim() } : { kind: "org", id: yourOrg?.id };
          const result = moving ? await api("DELETE", path + "/move") : await api("POST", path, to);
          if (result.moving) show(result);
          else dialog.close();
          refresh();
        } catch (e) {
          // a refusal (the platform's JSON, 4xx) says why in its own words,
          // since trying again changes nothing; a fault or a dropped
          // connection is worth another try
          const refused = e.status >= 400 && e.status < 500 && e.code && e.message;
          error.textContent = e.status === 404 && give && !moving ? "No account uses that email." : refused ? e.message : "Couldn’t change ownership. Try again.";
          error.hidden = false;
          submit.disabled = false;
        }
      };
    }
    try { show(await api("GET", path)); }
    catch {
      heading.textContent = "Couldn’t load ownership.";
      cancel.textContent = "Close";
    }
  };
  return open;
}
