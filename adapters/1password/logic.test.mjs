import test from "node:test";
import assert from "node:assert/strict";
import {
  isAllowed1PasswordUrl,
  makeGuardedFetch,
  encodeAuth,
  decodeAuth,
  selectSingleVault,
  projectItemOverviews,
  projectItemFields,
  validateRefForVault,
  partitionResolveRefs,
  classifySdkError,
  AdapterError,
} from "./logic.mjs";

test("isAllowed1PasswordUrl allows official 1Password HTTPS hosts only", () => {
  assert.equal(isAllowed1PasswordUrl("https://my.1password.com/api/v3/auth/start"), true);
  assert.equal(isAllowed1PasswordUrl("https://my.1password.ca/api/v3/auth/start"), true);
  assert.equal(isAllowed1PasswordUrl("https://my.1password.eu/api/v3/auth/start"), true);
  assert.equal(isAllowed1PasswordUrl("https://acme.1password.com/api/v2/auth"), true);

  // Blocked: HTTP, custom port, lookalike suffixes, IP literals, userinfo
  assert.equal(isAllowed1PasswordUrl("http://my.1password.com/api/v3/auth/start"), false);
  assert.equal(isAllowed1PasswordUrl("https://my.1password.com:8443/api"), false);
  assert.equal(isAllowed1PasswordUrl("https://evil1password.com/api"), false);
  assert.equal(isAllowed1PasswordUrl("https://1password.com/api"), false);
  assert.equal(isAllowed1PasswordUrl("https://1password.com.evil.example/api"), false);
  assert.equal(isAllowed1PasswordUrl("https://user@my.1password.com/api"), false);
  assert.equal(isAllowed1PasswordUrl("https://127.0.0.1/api"), false);
});

test("makeGuardedFetch enforces the allowlist and disables automatic redirects", async () => {
  let seenInit = null;
  const fakeFetch = async (_url, init) => {
    seenInit = init;
    return new Response("ok", { status: 200 });
  };
  const guarded = makeGuardedFetch(fakeFetch);

  await assert.rejects(() => guarded("https://evil.example/steal"), /blocked_host/);
  const resp = await guarded("https://my.1password.com/api/v3/auth/start", { method: "POST" });
  assert.equal(resp.status, 200);
  assert.equal(seenInit.redirect, "manual");
  const seen = [];
  const guardedRequest = makeGuardedFetch(async (request) => { seen.push(request); return resp; });
  await guardedRequest(new Request("https://my.1password.com/api", { method: "POST", body: "test", redirect: "follow" }));
  assert.equal(seen[0].redirect, "manual");
  assert.equal(await seen[0].text(), "test");
});

test("makeGuardedFetch refuses redirect responses without following them", async () => {
  const seen = [];
  const guarded = makeGuardedFetch(async (url, init) => {
    seen.push([url, init.redirect]);
    return new Response(null, { status: 307, headers: { location: "https://example.test/" } });
  });

  const url = "https://my.1password.com/api/v3/auth/start";
  await assert.rejects(() => guarded(url), /1Password redirected the request/);
  assert.deepEqual(seen, [[url, "manual"]]);
});

test("selectSingleVault enforces exactly 1 vault", () => {
  assert.throws(() => selectSingleVault([]), (e) => e instanceof AdapterError && e.code === "auth");
  assert.throws(
    () => selectSingleVault([{ id: "v1", title: "A" }, { id: "v2", title: "B" }]),
    (e) => e instanceof AdapterError && e.code === "invalid"
  );
  assert.deepEqual(selectSingleVault([{ id: "abc123", title: "Finite Agents" }]), {
    id: "abc123",
    label: "Finite Agents",
  });
});

test("encodeAuth/decodeAuth round-trip and reject malformed input", () => {
  const auth = encodeAuth("ops_testtoken123", "vaultid123");
  assert.deepEqual(decodeAuth(auth), { token: "ops_testtoken123", vaultId: "vaultid123" });
  assert.throws(() => encodeAuth("not_ops", "vaultid123"), /ops_/);
  assert.throws(() => decodeAuth("{bad"), (e) => e.code === "auth");
});

test("projectItemOverviews returns id + title only and caps at 500", () => {
  const items = projectItemOverviews([
    { id: "item1", title: "GitHub", websites: [{ url: "https://github.com" }], secretJunk: "nope" },
  ]);
  assert.deepEqual(items, [{ item: "item1", title: "GitHub" }]);
  assert.equal(projectItemOverviews(Array.from({ length: 501 }, (_, i) => ({ id: `item${i}`, title: "API" }))).length, 500);
});

test("projectItemFields strips values, allow-lists Concealed/Text, drops Totp/multiline, preserves sectionId", () => {
  const projected = projectItemFields(
    {
      id: "item1",
      vaultId: "v1",
      sections: [{ id: "sec1", title: "API" }],
      websites: [{ url: "https://github.com/settings/tokens" }, { url: "api.github.com" }],
      fields: [
        { id: "f1", title: "token", fieldType: "Concealed", value: "ghp_supersecret123" },
        { id: "f2", title: "key", sectionId: "sec1", fieldType: "Text", value: "plain_token" },
        { id: "f3", title: "totp", fieldType: "Totp", value: "otpauth://..." },
        { id: "f4", title: "ssh", fieldType: "SshKey", value: "-----BEGIN-----" },
        { id: "f5", title: "passphrase", fieldType: "Concealed", value: "correct horse battery" },
        { id: "f6", title: "pem", fieldType: "Concealed", value: "line1\nline2" },
        { id: "f7", title: "empty", fieldType: "Concealed", value: "" },
        { id: "f8", title: "max", fieldType: "Text", value: "x".repeat(4096) },
        { id: "f9", title: "too-long", fieldType: "Text", value: "x".repeat(4097) },
      ],
    },
    "v1"
  );

  // Never leaks raw values!
  const serialized = JSON.stringify(projected);
  assert.equal(serialized.includes("ghp_supersecret123"), false);
  assert.equal(serialized.includes("plain_token"), false);

  assert.deepEqual(projected, {
    fields: [
      { ref: "op://v1/item1/f1", label: "token" },
      { ref: "op://v1/item1/sec1/f2", label: "API · key" },
      { ref: "op://v1/item1/f8", label: "max" },
    ],
    hosts: ["api.github.com", "github.com"],
  });
});

test("validateRefForVault enforces vault scope and canonical grammar", () => {
  assert.equal(validateRefForVault("op://v1/item1/f1", "v1"), true);
  assert.equal(validateRefForVault("op://v1/item1/sec1/f1", "v1"), true);
  assert.equal(validateRefForVault("op://v2/item1/f1", "v1"), false);
  assert.equal(validateRefForVault("op://v1/item1/f1?attribute=otp", "v1"), false);
  assert.equal(validateRefForVault("op://v1/../v2/f1", "v1"), false);
  assert.equal(validateRefForVault("https://example.com", "v1"), false);
});

test("classifySdkError maps typed errors cleanly", () => {
  class FakeAuth extends Error {}
  class FakeRate extends Error {}
  assert.equal(classifySdkError(new FakeAuth("expired"), { AuthExpiredError: FakeAuth }).code, "auth");
  assert.equal(classifySdkError(new FakeRate("slow down"), { RateLimitExceededError: FakeRate }).code, "limited");
  assert.equal(classifySdkError(new Error("blocked_host: nope")).code, "auth");
  assert.equal(classifySdkError(new Error("socket hang up")).code, "down");
});

test("partitionResolveRefs marks out-of-vault refs null and keeps only in-vault refs for SDK lookup", () => {
  const staleOnly = partitionResolveRefs(["op://oldvault/item/field"], "newvault");
  assert.deepEqual(staleOnly.inVault, []);
  assert.deepEqual({ ...staleOnly.values }, { "op://oldvault/item/field": null });

  const mixed = partitionResolveRefs(
    ["op://oldvault/item/field", "op://newvault/item/token", "op://newvault/item/token"],
    "newvault"
  );
  assert.deepEqual(mixed.inVault, ["op://newvault/item/token"]);
  assert.deepEqual({ ...mixed.values }, { "op://oldvault/item/field": null });

  assert.throws(() => partitionResolveRefs([], "newvault"), (e) => e instanceof AdapterError && e.code === "invalid");
  assert.throws(() => partitionResolveRefs([""], "newvault"), (e) => e instanceof AdapterError && e.code === "invalid");
});

test("projectItemFields and selectSingleVault normalize labels to <= 512 UTF-8 bytes without control chars", () => {
  const longJp = "日本語".repeat(30); // 270 bytes each; combined > 512 bytes
  const projected = projectItemFields(
    {
      id: "item1",
      vaultId: "v1",
      sections: [{ id: "sec1", title: longJp }],
      fields: [
        { id: "tok1", sectionId: "sec1", fieldType: "Concealed", title: longJp, value: "secret1" },
        { id: "tok2", fieldType: "Text", title: "\u0000\u0007\n", value: "secret2" },
      ],
    },
    "v1"
  );
  assert.equal(projected.fields.length, 2);
  const bytes0 = new TextEncoder().encode(projected.fields[0].label).length;
  assert.ok(bytes0 >= 1 && bytes0 <= 512, `expected <= 512 UTF-8 bytes, got ${bytes0}`);
  assert.equal(/\p{Cc}/u.test(projected.fields[0].label), false);
  assert.equal(projected.fields[1].label, "tok2");

  const vault = selectSingleVault([{ id: "v1", title: `${longJp}${longJp}\u0000` }]);
  const vaultBytes = new TextEncoder().encode(vault.label).length;
  assert.ok(vaultBytes >= 1 && vaultBytes <= 512);
  assert.equal(/\p{Cc}/u.test(vault.label), false);
});
