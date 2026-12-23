// What side.mjs and pages.mjs give both sides: the deployment's settings and
// secrets, and how a built module's files are read.
import { readFileSync, readdirSync } from "node:fs";
import path from "node:path";

export const START = Date.UTC(2031, 0, 1); // no alarm set by this clock rings on its own
// a key the deployment lists as an operator's: its secret is 3
export const OPERATOR = "f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9";

// ada's private homes (one listed by the operator's key), and the platform this deployment is a home of
const HOMES = [{ npub: OPERATOR, door: "https://home.test/door" }];
const HOME_OF = { platform: "https://platform.test", fragments: "https://{name}.platform.test", email: "ada@e2e.test" };

export const text = (file) => readFileSync(file, "utf8");
export const module = (dir, as) => readdirSync(dir).filter((f) => /\.(m?js|wasm)$/.test(f)).map((f) => f.endsWith(".wasm")
  ? { type: "CompiledWasm", path: `${as}/${f}`, contents: readFileSync(path.join(dir, f)) }
  : { type: "ESModule", path: `${as}/${f}`, contents: text(path.join(dir, f)) });

const PROVIDERS = [
  { name: "sample", kind: "connection", hosts: ["sample.test"], placements: [{ header: "authorization", format: "Bearer {}" }], env: ["SAMPLE_TOKEN"], accounts_max: 3,
    connection_oauth: { authorize: "https://vendor.test/oauth/authorize", exchange: "https://vendor.test/oauth/token", client_id: "sample-client", access: { read: { scopes: ["openid", "mail.read"] }, write: { scopes: ["openid", "mail.read", "mail.send"] } }, revoke: "https://vendor.test/oauth/revoke" } },
  { name: "single", kind: "connection", hosts: ["single.test"], placements: [{ header: "authorization", format: "Bearer {}" }], env: ["SINGLE_TOKEN"],
    connection_oauth: { authorize: "https://vendor.test/oauth/authorize", exchange: "https://vendor.test/oauth/token", client_id: "single-client", access: { read: { scopes: ["openid", "files.read"] } } } },
];
export const SECRETS = {
  HOST_SECRET: "0123456789abcdef0123456789abcdef0123456789abcdef",
  WORKOS_CLIENT: "client_side", WORKOS_KEY: "sk_workos", STRIPE_KEY: "sk_test_side", STRIPE_WEBHOOK: "whsec_side", PRIVATE_HOME_KEY: "1".repeat(64),
  CONNECTION_SECRET_SAMPLE: "sample-secret", CONNECTION_SECRET_SINGLE: "single-secret",
};

export const bindings = {
  FRAGMENT_PLATFORM_URL: "https://finite.test", FRAGMENT_HOST_SUFFIX: "finite.test", FRAGMENT_EGRESS_LOCAL: "allow",
  CODESTORAGE_ORG: "dev", CODESTORAGE_API_URL: "http://127.0.0.1:9", FRAGMENT_DEPLOY_ID: "side",
  FRAGMENT_TEST_SECRET: "a-test-secret-of-a-side-by-side-run-0123456789", FRAGMENT_MAIL_FROM: "Finite <hello@finite.test>", FRAGMENT_MAIL_URL: "https://mail.test",
  WORKOS_API_URL: "https://workos.test", STRIPE_API_URL: "https://stripe.test", FRAGMENT_STRIPE_TAX: "off",
  FRAGMENT_OPERATORS: `${"a".repeat(64)},${OPERATOR}`, FRAGMENT_PROVIDERS: JSON.stringify(PROVIDERS), SECRETS,
  ...(process.env.HOMES ? { FRAGMENT_PRIVATE_HOMES: JSON.stringify(HOMES), FRAGMENT_HOME_OF: JSON.stringify(HOME_OF) } : {}),
  ...(process.env.CUSTODY ? { FRAGMENT_CONNECTION_TOKENS: process.env.CUSTODY } : {}),
};
