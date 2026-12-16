// cell/shell/embedded.js: in another site's page (the home embedded:
// docs/api.md, Embedded) an answer that grants access is never pressed in
// the frame. A post that grants (Share as viewer, Save to Vault, Allow)
// becomes one link to the home's own tab; a page that grants (a Vault
// ask's Open) opens in that tab; any other answer (Dismiss, Decline) stays.
// Outside a frame nothing changes.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import { framedNotice, OWN_TAB } from "../shell/embedded.js";

const HOME = "https://home.example";

// a person's ask for access to an app (fragment_core::registry::said
// `access_asked`), as the server sends it
const asked = () => ({
  id: "asked:notes--k3x9:npub1kit",
  kind: "access_asked",
  title: "kit@example.com asks for access to Notes",
  actions: [
    { label: "Share as viewer", post: "/api/f/notes--k3x9/invites", body: { email: "kit@example.com", role: "view" }, grants: true },
    { label: "Share as editor", post: "/api/f/notes--k3x9/invites", body: { email: "kit@example.com", role: "edit" }, grants: true },
    { label: "Dismiss", post: "/api/access-requests/notes--k3x9/dismiss", body: { requester: "npub1kit" } },
  ],
});

test("outside a frame a notice is as the server sent it", () => {
  const n = asked();
  assert.equal(framedNotice(n, HOME, false), n);
});

test("in a frame, sharing is one link to the home's own tab, and Dismiss stays", () => {
  const n = framedNotice(asked(), HOME, true);
  assert.deepEqual(
    n.actions.map((a) => [a.label, a.post ?? a.open, !!a.ownTab]),
    [
      [OWN_TAB, `${HOME}/`, true],
      ["Dismiss", "/api/access-requests/notes--k3x9/dismiss", false],
    ],
  );
  assert.equal(n.title, "kit@example.com asks for access to Notes", "the card still says who asks");
});

test("in a frame, a Vault ask's field goes and its Save becomes the link; Decline stays", () => {
  const n = framedNotice(
    {
      id: "vault_ask:abc",
      kind: "vault_ask",
      field: { placeholder: "Paste it here" },
      actions: [
        { label: "Save to Vault", post: "/api/vault/asks/abc", field: true, body: { held: 1 }, grants: true },
        { label: "Decline", post: "/api/vault/asks/abc/decline", body: {} },
      ],
    },
    HOME,
    true,
  );
  assert.equal(n.field, null, "nothing typed into a frame another site lays out");
  assert.deepEqual(n.actions.map((a) => a.label), [OWN_TAB, "Decline"]);
});

test("in a frame, a page where a grant is pressed (a Vault ask's Open) opens in the home's own tab", () => {
  const n = framedNotice(
    {
      id: "vault_ask:abc",
      kind: "vault_ask",
      actions: [
        { label: "Open", open: "/vault/asks/abc", grants: true },
        { label: "Decline", post: "/api/vault/asks/abc/decline", body: {} },
      ],
    },
    HOME,
    true,
  );
  assert.deepEqual(
    n.actions.map((a) => [a.label, a.open ?? a.post, !!a.ownTab]),
    [
      ["Open", "/vault/asks/abc", true],
      ["Decline", "/api/vault/asks/abc/decline", false],
    ],
  );
});

test("in a frame, a notice that grants nothing is as the server sent it", () => {
  const n = { id: "credit_low:2026-12", kind: "credit_low", actions: [{ label: "Billing", open: "/settings#settings-billing" }] };
  assert.equal(framedNotice(n, HOME, true), n);
});
