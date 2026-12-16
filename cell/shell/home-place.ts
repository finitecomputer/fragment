// At a private home, its platform (FIN-1266; docs/api.md, "Places"): the
// person's other place, which this shell shows beside the home's own
// things. The home keeps one key for its owner there (`GET
// /api/places/key`, its owner's session alone), and signs each of this
// shell's calls there with it (`POST /api/places/sign`: the key never
// leaves the home). The key is paired once, with no page between: a key
// never paired sends this tab to the platform's `/places/pair`, signed in
// there, and the platform sends a one-use ticket straight back to this
// home's `/auth/paired`, which the home redeems. That is tried once a
// tab; after it, and once the platform revoked the key (its Settings'
// Disconnect), the person connects again by a tap (`connect`), never by
// itself, so a Disconnect there stays done. The platform's account must
// be the home's owner's (its email): another is shown, and nothing of it.
// Only a home's page names a platform (its `fragment-home-platform` meta,
// fragment_templates::HOME_BLANK): any other cell's asks for no key, and
// its page waits on nothing of this.
import type { PlaceKey, PlaceSigned } from "./wire.ts";
import { ApiError, signedAt, type Place } from "./place.ts";

/** Where the platform is, as this shell last found it. */
export type Status =
  /** This cell is no home of the person's: no other place. */
  | { kind: "none" }
  /** Its key is not paired (yet, or any more: `revoked`); a tap connects it. */
  | { kind: "unpaired"; platform: string; revoked: boolean }
  /** On its way to the platform to pair. */
  | { kind: "pairing"; platform: string }
  /** Paired, and its account the home's owner's: its things are shown. */
  | { kind: "connected"; platform: string; place: Place }
  /** Paired, but the platform's account is someone else's: nothing of it shown. */
  | { kind: "mismatch"; platform: string; email: string; owner: string }
  /** It did not answer: what it listed last stays (once its account was seen to be the owner's), and it is asked again. */
  | { kind: "unanswered"; platform: string; place: Place };

// a tab's pairing: the state it sent, and where it was (sessionStorage)
const PAIRING = "shell.place.pairing.v1";
// a tab tries a key it never paired once, by itself
const TRIED = "shell.place.tried.v1";
// what `/auth/paired` is at this home (fragment_core::places::PAIRED_PATH)
export const PAIRED_PATH = "/auth/paired";
const PAIR_PATH = "/places/pair";

interface Here {
  api<T = any>(method: string, path: string, body?: unknown): Promise<T>;
}

/** A state of the tab's own: 32 random bytes, as letters and digits (`places::state_ok`). */
function newState(): string {
  const b = crypto.getRandomValues(new Uint8Array(32));
  return [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
}

const sameEmail = (a: string | null | undefined, b: string) => !!a && a.toLowerCase() === b.toLowerCase();

export function createHomePlace({ platform, here, changed }: { platform: string; here: Here; changed: (status: Status) => void }) {
  let status: Status = { kind: "none" };
  let key: PlaceKey | null = null;
  let place: Place | null = null;
  // its account seen to be the home's owner's, in this tab: until then
  // nothing of it is shown, however its other reads answer
  let verified = false;
  const set = (s: Status) => {
    status = s;
    changed(s);
  };
  // the key's place, made once a key is paired: its calls signed at the home
  const placeOf = (k: PlaceKey): Place =>
    signedAt({
      origin: k.platform,
      fragments: k.fragments,
      sign: (method, url, payload) => here.api<PlaceSigned>("POST", "/api/places/sign", payload ? { method, url, payload } : { method, url }),
      // revoked there (its Settings' Disconnect): its things go, and a tap connects again
      refused: () => {
        if (status.kind !== "connected" && status.kind !== "unanswered") return;
        verified = false;
        set({ kind: "unpaired", platform: k.platform, revoked: true });
      },
    });

  // to the platform, signed in there, which sends a ticket straight back
  function pair(k: PlaceKey) {
    const state = newState();
    sessionStorage.setItem(PAIRING, JSON.stringify({ state, key: k.key, back: location.pathname + location.search }));
    sessionStorage.setItem(TRIED, k.key);
    set({ kind: "pairing", platform: k.platform });
    const q = new URLSearchParams({ for: location.origin, key: k.key, state });
    location.assign(`${k.platform}${PAIR_PATH}?${q}`);
  }

  // `/auth/paired#ticket=&state=`: the platform's ticket, redeemed by the
  // home when the state is this tab's own; then back where the tab was
  async function landed(): Promise<void> {
    if (location.pathname !== PAIRED_PATH) return;
    const given = new URLSearchParams(location.hash.slice(1));
    const kept = JSON.parse(sessionStorage.getItem(PAIRING) || "null");
    sessionStorage.removeItem(PAIRING);
    history.replaceState(null, "", kept?.back && kept.back.startsWith("/") && !kept.back.startsWith("//") ? kept.back : "/");
    const ticket = given.get("ticket");
    // a ticket this tab didn't ask for (a link someone sent) is never redeemed
    if (!kept || !ticket || given.get("state") !== kept.state) return;
    await here.api("POST", "/api/places/key", { ticket }).catch(() => {});
  }

  /**
   * Where the platform is, found again: the key read (none: no home of
   * theirs), paired once a tab by itself, and its account checked.
   * Answers false while the tab is on its way to pair.
   */
  async function find(): Promise<boolean> {
    verified = false;
    // no home's page: no other place, and nothing asked
    if (!platform) {
      set({ kind: "none" });
      return true;
    }
    await landed();
    try {
      key = await here.api<PlaceKey>("GET", "/api/places/key");
    } catch (e) {
      // no home here (404), or not its owner (403): no other place
      if (e instanceof ApiError && (e.status === 404 || e.status === 403)) {
        set({ kind: "none" });
        return true;
      }
      throw e;
    }
    if (!key.paired) {
      if (sessionStorage.getItem(TRIED) !== key.key) {
        pair(key);
        return false;
      }
      set({ kind: "unpaired", platform: key.platform, revoked: false });
      return true;
    }
    place = placeOf(key);
    await check();
    return true;
  }

  // the platform's account, the home's owner's or not; refused, revoked
  async function check() {
    if (!key || !place) return;
    try {
      // their own view there (`GET /api/identities/me`): its email alone is read here
      const me = await place.api<{ email?: string | null }>("GET", "/api/identities/me");
      verified = sameEmail(me.email, key.email);
      if (!verified) set({ kind: "mismatch", platform: key.platform, email: me.email ?? "", owner: key.email });
      else set({ kind: "connected", platform: key.platform, place });
    } catch (e) {
      if (e instanceof ApiError && e.status === 401) {
        verified = false;
        set({ kind: "unpaired", platform: key.platform, revoked: true });
      } else set({ kind: "unanswered", platform: key.platform, place });
    }
  }

  /** A tap: a revoked key forgotten and the next made, then paired. */
  async function connect() {
    if (!key) return;
    if (status.kind === "unpaired" && status.revoked) {
      key = await here.api<PlaceKey>("DELETE", `/api/places/key?key=${encodeURIComponent(key.key)}`);
    }
    pair(key);
  }

  return {
    find,
    check,
    connect,
    status: () => status,
    /** Its place while its things are shown: connected, or not answering for now once its account was seen to be the owner's. */
    place: () => (verified && (status.kind === "connected" || status.kind === "unanswered") ? status.place : null),
    /** It answered (a read of it went through) or didn't. */
    answered(ok: boolean) {
      if (!key || !place) return;
      if (ok && status.kind === "unanswered" && verified) set({ kind: "connected", platform: key.platform, place });
      if (!ok && status.kind === "connected") set({ kind: "unanswered", platform: key.platform, place });
    },
  };
}
