// Pure, unit-testable adapter logic for the 1Password VaultAdapter.
// Zero side effects, zero secret logging.

export const ALLOWED_OP_SUFFIXES = [".1password.com", ".1password.ca", ".1password.eu"];
export const ALLOWED_FIELD_TYPES = new Set(["Concealed", "Text"]);
export const ITEMS_MAX = 500;
export const REFS_MAX = 4;
const LABEL_MAX_BYTES = 512;
const textEncoder = new TextEncoder();

function normalizeLabel(raw, fallback) {
  const cleaned = String(raw || "")
    .replace(/\p{Cc}+/gu, " ")
    .trim();
  const text = cleaned || String(fallback || "field");
  if (textEncoder.encode(text).length <= LABEL_MAX_BYTES) return text;
  let out = "";
  let bytes = 0;
  for (const ch of text) {
    const n = textEncoder.encode(ch).length;
    if (bytes + n > LABEL_MAX_BYTES) break;
    out += ch;
    bytes += n;
  }
  return out.trimEnd() || String(fallback || "field").slice(0, LABEL_MAX_BYTES);
}

// Strict ID token (1Password UUIDs are 26-char lowercase base32, or short built-in ids like "password"/"credential")
const OP_SEGMENT_RE = /^[A-Za-z0-9._-]{1,128}$/;
function segmentOk(id) {
  return typeof id === "string" && OP_SEGMENT_RE.test(id) && id !== "." && !id.includes("..");
}

export function isAllowed1PasswordUrl(rawUrl) {
  let u;
  try {
    u = new URL(rawUrl);
  } catch {
    return false;
  }
  if (u.protocol !== "https:") return false;
  if (u.port !== "") return false;
  if (u.username || u.password) return false;
  const host = u.hostname.toLowerCase();
  return ALLOWED_OP_SUFFIXES.some((s) => host.endsWith(s) && host.length > s.length);
}

/**
 * Wraps globalThis.fetch so every outbound request made by @1password/sdk
 * is restricted to official 1Password HTTPS hosts and stops on redirects.
 */
export function makeGuardedFetch(baseFetch) {
  return async function guardedFetch(input, init) {
    const reqUrl = input instanceof Request ? input.url : String(input);
    if (!isAllowed1PasswordUrl(reqUrl)) {
      throw new Error("blocked_host: outbound fetch refused for non-1Password URL");
    }
    // Workerd only supports "follow" and "manual". Reject the redirect
    // ourselves before any credential could be sent to its destination.
    const options = { ...init, redirect: "manual" };
    const response = input instanceof Request
      ? await baseFetch(new Request(input, options))
      : await baseFetch(input, options);
    if ([301, 302, 303, 307, 308].includes(response.status)) {
      throw new TypeError("1Password redirected the request");
    }
    return response;
  };
}

export function encodeAuth(token, vaultId) {
  if (typeof token !== "string" || !token.startsWith("ops_") || token.length > 16384) {
    throw new AdapterError("invalid", "token must be a 1Password Service Account token starting with ops_");
  }
  if (!segmentOk(vaultId)) {
    throw new AdapterError("invalid", "invalid vault id");
  }
  return JSON.stringify({ v: 1, token, vaultId });
}

export function decodeAuth(auth) {
  if (typeof auth !== "string" || auth.length === 0 || auth.length > 20480) {
    throw new AdapterError("auth", "missing or malformed adapter auth");
  }
  let parsed;
  try {
    parsed = JSON.parse(auth);
  } catch {
    throw new AdapterError("auth", "malformed adapter auth");
  }
  if (
    !parsed ||
    parsed.v !== 1 ||
    typeof parsed.token !== "string" ||
    !parsed.token.startsWith("ops_") ||
    !segmentOk(parsed.vaultId)
  ) {
    throw new AdapterError("auth", "malformed adapter auth");
  }
  return { token: parsed.token, vaultId: parsed.vaultId };
}

export function selectSingleVault(vaults) {
  if (!Array.isArray(vaults) || vaults.length === 0) {
    throw new AdapterError("auth", "Service Account token has access to no vaults");
  }
  if (vaults.length > 1) {
    throw new AdapterError(
      "invalid",
      `Service Account token sees ${vaults.length} vaults; create a Service Account scoped to a single vault (e.g. Finite Agents)`
    );
  }
  const v = vaults[0];
  if (!v || !segmentOk(v.id)) {
    throw new AdapterError("down", "unexpected vault object from 1Password");
  }
  return { id: v.id, label: normalizeLabel(v.title, v.id) };
}

export function projectItemOverviews(overviews) {
  if (!Array.isArray(overviews)) return [];
  const out = [];
  for (const ov of overviews) {
    if (!ov || !segmentOk(ov.id)) continue;
    out.push({
      item: ov.id,
      title: String(ov.title || "(untitled)"),
    });
    if (out.length >= ITEMS_MAX) break;
  }
  return out;
}

export function extractHostsFromWebsites(websites) {
  if (!Array.isArray(websites)) return [];
  const set = new Set();
  for (const w of websites) {
    const raw = typeof w?.url === "string" ? w.url.trim() : "";
    if (!raw) continue;
    const withScheme = /^[a-zA-Z][a-zA-Z0-9+.-]*:\/\//.test(raw) ? raw : `https://${raw}`;
    try {
      const u = new URL(withScheme);
      const host = u.hostname.toLowerCase();
      if (host && host.includes(".")) set.add(host);
    } catch {
      // ignore unparseable URL hints
    }
  }
  return [...set].sort();
}

export function buildFieldRef(vaultId, itemId, sectionId, fieldId) {
  if (!segmentOk(vaultId) || !segmentOk(itemId) || !segmentOk(fieldId)) {
    return null;
  }
  if (sectionId && !segmentOk(sectionId)) return null;
  const ref = sectionId ? `op://${vaultId}/${itemId}/${sectionId}/${fieldId}` : `op://${vaultId}/${itemId}/${fieldId}`;
  return ref.length <= 512 ? ref : null;
}

export function validateRefForVault(ref, expectedVaultId) {
  if (typeof ref !== "string" || !ref.startsWith("op://") || ref.length > 512) return false;
  if (ref.includes("?") || ref.includes("#") || ref.includes("..")) return false;
  const parts = ref.slice("op://".length).split("/");
  if (parts.length !== 3 && parts.length !== 4) return false;
  if (parts[0] !== expectedVaultId) return false;
  return parts.every(segmentOk);
}

export function partitionResolveRefs(refs, expectedVaultId, maxRefs = 4) {
  if (!Array.isArray(refs) || refs.length === 0 || refs.length > maxRefs) {
    throw new AdapterError("invalid", `refs must contain 1 to ${maxRefs} entries`);
  }
  const values = Object.create(null);
  const inVault = [];
  for (const r of new Set(refs)) {
    if (typeof r !== "string" || r.length === 0) {
      throw new AdapterError("invalid", "invalid secret reference");
    }
    if (validateRefForVault(r, expectedVaultId)) {
      inVault.push(r);
    } else {
      values[r] = null;
    }
  }
  return { inVault, values };
}

/**
 * Projects a decrypted SDK Item into safe field descriptors ONLY.
 * Never retains or emits field.value. Allow-lists Concealed and Text fields,
 * excluding multiline values (which cannot fit HTTP headers) and empty values.
 */
export function projectItemFields(item, expectedVaultId) {
  if (!item || item.vaultId !== expectedVaultId || !segmentOk(item.id)) {
    throw new AdapterError("invalid", "item does not belong to connected vault");
  }
  const sectionTitles = new Map();
  if (Array.isArray(item.sections)) {
    for (const s of item.sections) {
      if (s && typeof s.id === "string") sectionTitles.set(s.id, String(s.title || ""));
    }
  }

  const fields = [];
  if (Array.isArray(item.fields)) {
    for (const f of item.fields) {
      if (!f || !ALLOWED_FIELD_TYPES.has(f.fieldType)) continue;
      if (typeof f.value !== "string" || f.value.length === 0 || f.value.length > 4096) continue;
      // Exclude values with whitespace/newlines that can never pass swap printable check
      if (!/^[\x21-\x7e]+$/.test(f.value)) continue;
      const ref = buildFieldRef(expectedVaultId, item.id, f.sectionId || null, f.id);
      if (!ref) continue;
      const sec = f.sectionId ? sectionTitles.get(f.sectionId) : "";
      const baseTitle = String(f.title || f.id);
      const label = normalizeLabel(sec ? `${sec} · ${baseTitle}` : baseTitle, f.id);
      fields.push({ ref, label });
    }
  }

  return {
    fields,
    hosts: extractHostsFromWebsites(item.websites),
  };
}

export class AdapterError extends Error {
  constructor(code, message) {
    super(message);
    this.name = "AdapterError";
    this.code = code; // "invalid" | "auth" | "limited" | "down"
  }
}

export function classifySdkError(err, { AuthExpiredError, RateLimitExceededError } = {}) {
  if (err instanceof AdapterError) {
    return { code: err.code, message: err.message };
  }
  if (RateLimitExceededError && err instanceof RateLimitExceededError) {
    return { code: "limited", message: "1Password rate limit exceeded" };
  }
  if (AuthExpiredError && err instanceof AuthExpiredError) {
    return { code: "auth", message: "1Password Service Account token is invalid or expired" };
  }
  const msg = String(err?.message || err || "");
  if (msg.includes("blocked_host:")) {
    return { code: "auth", message: "Token points to an unsupported sign-in address" };
  }
  if (/invalid service account token|authentication error|unauthorized|401|revoked|bad credentials|session expired/i.test(msg)) {
    return { code: "auth", message: "1Password authentication failed" };
  }
  if (/rate limit|429|too many requests/i.test(msg)) {
    return { code: "limited", message: "1Password rate limit exceeded" };
  }
  return { code: "down", message: "1Password request failed" };
}
