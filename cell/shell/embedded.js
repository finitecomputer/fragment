// The platform in another site's page (a private home embedded:
// docs/api.md, "Embedded"). That page could lay controls of its own over
// this one and steer a press, so nothing that grants access is pressed in
// a frame. A notice's answers that grant (each action the server marks
// `grants`: proto `NoticeAction`) and the share sheet open in this home's
// own tab instead, where no other page sits above them.

export const EMBEDDED = typeof window !== "undefined" && window.top !== window;

export const OWN_TAB = "Answer in this home's own tab";

// A notice as a frame shows it (`embedded`): a granting page to open is
// opened in the home's own tab (`ownTab`), and its granting posts are one
// link there, to the home (`origin`), where the notice is answered. Any
// other answer (Decline, Dismiss) stays as it is. A notice with no grant
// is the same notice.
export function framedNotice(n, origin, embedded = EMBEDDED) {
  const actions = n.actions ?? [];
  if (!embedded || !actions.some((a) => a.grants)) return n;
  const shown = [];
  let linked = false;
  for (const a of actions) {
    if (!a.grants) shown.push(a);
    else if (a.open) shown.push({ ...a, ownTab: true });
    else if (!linked) {
      linked = true;
      shown.push({ label: OWN_TAB, open: `${origin}/`, ownTab: true });
    }
  }
  return { ...n, field: null, actions: shown };
}
