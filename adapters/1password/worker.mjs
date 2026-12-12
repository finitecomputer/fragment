import * as sdk from "@1password/sdk";
import {
  REFS_MAX,
  AdapterError,
  makeGuardedFetch,
  encodeAuth,
  decodeAuth,
  selectSingleVault,
  projectItemOverviews,
  projectItemFields,
  partitionResolveRefs,
  classifySdkError,
} from "./logic.mjs";

const INTEGRATION_NAME = "fragment-vault-adapter";
const INTEGRATION_VERSION = "0.1.0";

// Install fetch guard once at module load so every SDK outbound call is locked
// to official 1Password HTTPS domains and stops at redirects.
globalThis.fetch = makeGuardedFetch(globalThis.fetch.bind(globalThis));

function errorResponse(err) {
  const { code, message } = classifySdkError(err, {
    AuthExpiredError: sdk.AuthExpiredError,
    RateLimitExceededError: sdk.RateLimitExceededError,
  });
  const status = code === "invalid" ? 400 : code === "auth" ? 401 : code === "limited" ? 429 : 502;
  return Response.json({ error: code, message }, { status });
}

async function withSdkClient(token, fn) {
  const client = await sdk.createClient({
    auth: token,
    integrationName: INTEGRATION_NAME,
    integrationVersion: INTEGRATION_VERSION,
  });
  return await fn(client);
}

export default {
  async fetch(request) {
    if (request.method !== "POST") {
      return Response.json({ error: "invalid", message: "POST required" }, { status: 405 });
    }

    const url = new URL(request.url);
    let body;
    try {
      body = await request.json();
    } catch {
      return Response.json({ error: "invalid", message: "invalid JSON body" }, { status: 400 });
    }

    try {
      // 1. POST /connect { token } -> { auth, label }
      if (url.pathname === "/connect") {
        const token = body?.token;
        if (typeof token !== "string" || !token.startsWith("ops_") || token.length > 16384) {
          throw new AdapterError("invalid", "token must be a 1Password Service Account token starting with ops_");
        }
        return await withSdkClient(token, async (client) => {
          const vaults = await client.vaults.list();
          const { id, label } = selectSingleVault(vaults);
          const auth = encodeAuth(token, id);
          return Response.json({ auth, label });
        });
      }

      // 2. POST /items { auth } -> { items: [{ item, title }] }
      if (url.pathname === "/items") {
        const { token, vaultId } = decodeAuth(body?.auth);
        return await withSdkClient(token, async (client) => {
          const overviews = await client.items.list(vaultId, {
            type: "ByState",
            content: { active: true, archived: false },
          });
          return Response.json({ items: projectItemOverviews(overviews) });
        });
      }

      // 3. POST /fields { auth, item } -> { fields: [{ ref, label }], hosts }
      if (url.pathname === "/fields") {
        const { token, vaultId } = decodeAuth(body?.auth);
        const itemId = body?.item;
        if (typeof itemId !== "string" || !/^[A-Za-z0-9._-]{1,128}$/.test(itemId)) {
          throw new AdapterError("invalid", "invalid item id");
        }
        return await withSdkClient(token, async (client) => {
          const fullItem = await client.items.get(vaultId, itemId);
          return Response.json(projectItemFields(fullItem, vaultId));
        });
      }

      // 4. POST /resolve { auth, refs } -> { values: { [ref]: string | null } }
      if (url.pathname === "/resolve") {
        const { token, vaultId } = decodeAuth(body?.auth);
        const { inVault, values } = partitionResolveRefs(body?.refs, vaultId, REFS_MAX);
        if (inVault.length === 0) {
          return Response.json({ values });
        }
        return await withSdkClient(token, async (client) => {
          const resolved = await client.secrets.resolveAll(inVault);
          for (const r of inVault) {
            const entry = resolved?.individualResponses?.[r];
            if (entry && entry.content && typeof entry.content.secret === "string") {
              values[r] = entry.content.secret;
            } else {
              values[r] = null;
            }
          }
          return Response.json({ values });
        });
      }

      return Response.json({ error: "invalid", message: "unknown endpoint" }, { status: 404 });
    } catch (err) {
      return errorResponse(err);
    }
  },
};
