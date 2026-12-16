// A place: one Fragment cell the shell calls, over the wire (docs/api.md;
// its types, cell/shell/wire.ts): its calls, its bytes, its live list and
// its frames' sign-in. The directory (directory.ts) says which place each
// call is for. The place that served the shell is called with the
// person's session (`servedFrom`); at a private home, its platform too
// (`signedAt`: FIN-1266), each call signed by the key the home keeps for
// its owner there.
import type { ErrorBody, PlaceSigned, WatchTicket } from "./wire.ts";

/** A refusal, as the place answered it: its status, its `error`, and why where it says (billing's refusals: docs/api.md). */
export class ApiError extends Error {
  readonly status: number;
  /** Its `error`, as sent: none (a gateway's page, not the platform's JSON) leaves it undefined; a refusal of the shell's own, null. */
  readonly code: ErrorBody["error"] | null | undefined;
  readonly reason: NonNullable<ErrorBody["reason"]> | null;
  constructor(status: number, code: ErrorBody["error"] | null | undefined, message: string, reason?: ErrorBody["reason"]) {
    super(message);
    this.status = status;
    this.code = code;
    this.reason = reason ?? null;
  }
}

// What the page says while a deploy goes out (503 `deploying`: docs/MODEL.md,
// "Calls between releases"), as the platform's updating page does: the
// refusal's releases are an operator's, for the console alone
export const UPDATING = "Updating — back in a moment";

/** What a call sends: JSON, or bytes as they are (an upload). */
export type Body = Blob | ArrayBuffer | ArrayBufferView | unknown;

export interface Place {
  /** Its origin: where its API is. */
  readonly origin: string;
  /** A fragment's origin here, by its name. */
  originAt(name: string): string;
  /**
   * Calls the place: `body` is JSON, or bytes as they are (a File or Blob,
   * an ArrayBuffer or a typed array: an upload), sent as `type`, else as a
   * Blob's own type; `signal` is what may abort it (a read with a
   * deadline). Answers the JSON answer, or throws its refusal.
   */
  api<T = any>(method: string, path: string, body?: Body, type?: string, signal?: AbortSignal): Promise<T>;
  /** Reads bytes of its (a card, a file), as the person: the answer as it came, for its caller to read. */
  read(path: string, headers?: Record<string, string>): Promise<Response>;
  /** A frame's address: `name`'s page at `path`, signed in there by this place's mint (`/auth/frame`). */
  frame(name: string, path?: string): string;
  /** Its live list: a socket that says when the person's list here, or what they are told, changes (`GET /api/fragments/watch`). */
  watch(): Promise<WebSocket>;
  /** How many of its writes are still going: a reload for a new release waits for them. */
  writing(): number;
}

const isBytes = (body: unknown): body is Blob | ArrayBuffer | ArrayBufferView => body instanceof Blob || body instanceof ArrayBuffer || ArrayBuffer.isView(body);

/** A refusal's answer read as the place said it: its JSON, or nothing (a gateway's page). */
async function refusal(r: Response, method: string, path: string): Promise<Partial<ErrorBody>> {
  const out: Partial<ErrorBody> = await r.json().catch(() => ({}));
  if (r.status === 503 && out.error === "deploying") {
    console.info(`${method} ${path}:`, out.message);
    throw new ApiError(r.status, out.error, UPDATING);
  }
  if (!r.ok) throw new ApiError(r.status, out.error, out.message || r.statusText, out.reason);
  return out;
}

/**
 * The place that served the shell, called with the person's session (its
 * cookie, same origin). `heard` sees each answer first: whether the
 * session still holds and which release answered (session-refresh.js).
 * `fragments` is its fragments' origin, `{name}` where the name goes.
 */
export function servedFrom({ heard, fragments }: { heard: (r: Response) => void; fragments: string }): Place {
  let writing = 0;
  return {
    get origin() {
      return location.origin;
    },
    originAt: (name) => fragments.replace("{name}", name),
    async api(method, path, body, type, signal) {
      const headers: Record<string, string> = { "x-fragment-shell": "1" };
      const bytes = isBytes(body);
      // bytes' own type, where they say one (a Blob's, a File's)
      const kind = bytes ? type || (body as { type?: string }).type : body !== undefined && "application/json";
      if (kind) headers["content-type"] = kind;
      const writes = method !== "GET";
      if (writes) writing++;
      try {
        const sent = body === undefined ? undefined : bytes ? (body as BodyInit) : JSON.stringify(body);
        const r = await fetch(path, { method, headers, body: sent, credentials: "same-origin", signal });
        heard(r);
        return (await refusal(r, method, path)) as any;
      } finally {
        if (writes) writing--;
      }
    },
    async read(path, headers = {}) {
      const r = await fetch(path, { headers: { "x-fragment-shell": "1", ...headers }, credentials: "same-origin" });
      heard(r);
      return r;
    },
    frame: (name, path = "/") => `/auth/frame?name=${encodeURIComponent(name)}&return=${encodeURIComponent(path)}`,
    watch: async () => new WebSocket(`${location.protocol === "https:" ? "wss:" : "ws:"}//${location.host}/api/fragments/watch`),
    writing: () => writing,
  };
}

/** Bytes, as they are sent: a body's. */
async function bytesOf(body: Blob | ArrayBuffer | ArrayBufferView): Promise<ArrayBuffer> {
  if (body instanceof Blob) return body.arrayBuffer();
  if (body instanceof ArrayBuffer) return body;
  return new Uint8Array(body.buffer, body.byteOffset, body.byteLength).slice().buffer;
}
const hex = (b: ArrayBuffer) => [...new Uint8Array(b)].map((x) => x.toString(16).padStart(2, "0")).join("");

/**
 * A place reached across origins (FIN-1266): at a private home, its
 * platform at `origin`, whose fragments are at `fragments` (`{name}` where
 * the name goes). Each call is signed by the key the home keeps for its
 * owner there (`sign`: the home's `POST /api/places/sign`, which never
 * lets the key go) and carries no cookie: the platform answers it
 * readable here alone (its CORS: `fragment_core::places::cors`).
 * `refused` hears a refusal of the key itself (401: revoked there). Its
 * frames are minted by the home (`/auth/frame?at=`), and its live list
 * opens by a one-use ticket its key asks for, which a socket can't sign.
 */
export function signedAt({ origin, fragments, sign, refused }: {
  origin: string;
  fragments: string;
  sign: (method: string, url: string, payload?: string) => Promise<PlaceSigned>;
  refused: (status: number) => void;
}): Place {
  let writing = 0;
  const call = async (method: string, path: string, body?: Body, type?: string, signal?: AbortSignal, extra: Record<string, string> = {}) => {
    const url = `${origin}${path}`;
    const headers: Record<string, string> = { ...extra };
    let sent: BodyInit | undefined;
    let payload: string | undefined;
    if (body !== undefined) {
      const raw = isBytes(body) ? await bytesOf(body) : new TextEncoder().encode(JSON.stringify(body)).buffer;
      const kind = isBytes(body) ? type || (body as { type?: string }).type : "application/json";
      if (kind) headers["content-type"] = kind;
      payload = hex(await crypto.subtle.digest("SHA-256", raw));
      sent = raw;
    }
    headers.authorization = (await sign(method, url, payload)).authorization;
    const r = await fetch(url, { method, headers, body: sent, mode: "cors", credentials: "omit", signal });
    if (r.status === 401) refused(r.status);
    return r;
  };
  const place: Place = {
    origin,
    originAt: (name) => fragments.replace("{name}", name),
    async api(method, path, body, type, signal) {
      const writes = method !== "GET";
      if (writes) writing++;
      try {
        return (await refusal(await call(method, path, body, type, signal), method, path)) as any;
      } finally {
        if (writes) writing--;
      }
    },
    read: (path, headers = {}) => call("GET", path, undefined, undefined, undefined, headers),
    frame: (name, path = "/") => `/auth/frame?name=${encodeURIComponent(name)}&return=${encodeURIComponent(path)}&at=${encodeURIComponent(origin)}`,
    async watch() {
      const { ticket } = await place.api<WatchTicket>("POST", "/api/fragments/watch/ticket");
      return new WebSocket(`${origin.replace(/^http/, "ws")}/api/fragments/watch?ticket=${encodeURIComponent(ticket)}`);
    },
    writing: () => writing,
  };
  return place;
}
