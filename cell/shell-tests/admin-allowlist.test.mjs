// cell/shell/admin-allowlist.js: sign-in allowlist summary & row ordering.

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { allowlistModeText, allowlistRows } from "../shell/admin-allowlist.js";

describe("admin allowlist view helpers", () => {
  it("describes open vs restricted mode cleanly", () => {
    assert.match(
      allowlistModeText({ restricted: false, configured: [], added: [] }),
      /^Open sign-in/,
    );
    assert.match(
      allowlistModeText({
        restricted: false,
        configured: [],
        added: [{ email: "guest@example.com", addedAt: 1, addedBy: "npub1a" }],
      }),
      /1 saved guest entry inactive/,
    );
    assert.equal(
      allowlistModeText({
        restricted: true,
        configured: ["a@example.com", "b@example.com"],
        added: [{ email: "guest@example.com", addedAt: 1, addedBy: "npub1a" }],
      }),
      "Restricted sign-in: 2 from deploy config, 1 operator-added guest.",
    );
  });

  it("lists removable operator guests before read-only deploy config rows", () => {
    const rows = allowlistRows({
      restricted: true,
      configured: ["a@example.com"],
      added: [{ email: "guest@example.com", addedAt: 1700000000000, addedBy: "npub1op", note: "Customer demo" }],
    });
    assert.equal(rows.length, 2);
    assert.deepEqual(rows[0], {
      email: "guest@example.com",
      source: "operator",
      addedAt: 1700000000000,
      addedBy: "npub1op",
      note: "Customer demo",
      removable: true,
    });
    assert.equal(rows[1].email, "a@example.com");
    assert.equal(rows[1].source, "config");
    assert.equal(rows[1].removable, false);
  });
});
