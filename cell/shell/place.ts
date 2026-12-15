// A place: one Fragment cell the shell calls, over the wire (docs/api.md;
// its types, cell/shell/wire.ts). Today the shell calls one, the platform
// that served it, with the person's session; FIN-1268 makes it a client of
// each place a person has (finite.chat, a private home), each reached here.
import type { ErrorBody } from "./wire.ts";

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
  /**
   * Calls the place: `body` is JSON, or bytes as they are (a File or Blob,
   * an ArrayBuffer or a typed array: an upload), sent as `type`, else as a
   * Blob's own type; `signal` is what may abort it (a read with a
   * deadline). Answers the JSON answer, or throws its refusal.
   */
  api<T = any>(method: string, path: string, body?: Body, type?: string, signal?: AbortSignal): Promise<T>;
  /** How many of its writes are still going: a reload for a new release waits for them. */
  writing(): number;
}

const isBytes = (body: unknown): body is Blob | ArrayBuffer | ArrayBufferView => body instanceof Blob || body instanceof ArrayBuffer || ArrayBuffer.isView(body);

/**
 * The place that served the shell, called with the person's session (its
 * cookie, same origin). `heard` sees each answer first: whether the
 * session still holds and which release answered (session-refresh.js).
 */
export function servedFrom({ heard }: { heard: (r: Response) => void }): Place {
  let writing = 0;
  return {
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
        const out: Partial<ErrorBody> = await r.json().catch(() => ({}));
        if (r.status === 503 && out.error === "deploying") {
          console.info(`${method} ${path}:`, out.message);
          throw new ApiError(r.status, out.error, UPDATING);
        }
        if (!r.ok) throw new ApiError(r.status, out.error, out.message || r.statusText, out.reason);
        return out as any;
      } finally {
        if (writes) writing--;
      }
    },
    writing: () => writing,
  };
}
