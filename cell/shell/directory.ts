// The directory: where each of the person's things is, and so which place
// each call is for (place.ts). A call's route says: one about an item
// (`/api/f/{name}…`, `/api/fragments/{name}…`, `/api/platform/agents/{name}`)
// goes to the place that lists the item, and any other (who they are,
// their seat, their computer, billing, search) to the place that served
// this page, `here`. So the shell's modules call `api` as they always did,
// and which place answers is decided here alone. Each place's list is its
// own, as it last answered; the person's list (`all`) is theirs together,
// worked out at each read, never a copy kept in step. At a private home,
// its platform is a place too (FIN-1266: place.ts `signedAt`), its list
// beside the home's. An item is found by its name, at the first place
// that lists it, `here` first: a name both places list is `here`'s.
import type { ListedFragment } from "./wire.ts";
import { ApiError, type Body, type Place } from "./place.ts";

/** A name's place, held from an ask the person confirms later (`Directory.held`). */
export interface Held {
  readonly place: Place;
  /** The name is still that place's. */
  holds(): boolean;
  /** Calls that place, or none: refused (409) once the name is another's. */
  api<T = any>(method: string, path: string, body?: Body, type?: string, signal?: AbortSignal): Promise<T>;
}

export interface Directory {
  /** The place that served this page: the person's own calls go there. */
  readonly here: Place;
  /** Each of the person's places, `here` first. */
  places(): Place[];
  /** What `place` listed, as it answered last: it replaces what it listed before. */
  listed(place: Place, rows: ListedFragment[]): void;
  /** `place` and its rows gone from the person's list (`here` is never). */
  drop(place: Place): void;
  /** `name`, made at `place` a moment ago: its calls go there before a read lists it. */
  expect(name: string, place: Place): void;
  /** A fragment's origin, at its place. */
  originAt(name: string): string;
  /** Every place's rows, `here`'s first: the person's list (a name two places hold, here's alone). */
  all(): ListedFragment[];
  /** `place`'s own rows: where the person's one of a kind (their skills, their archive) is that place's own. */
  rowsAt(place: Place): ListedFragment[];
  /** An item by its name, at the place that lists it. */
  find(name: string): ListedFragment | undefined;
  /** The place an item is at: the one that lists it, else `here` (one made a moment ago, before a read lists it). */
  of(name: string): Place;
  /** The place a call is for, by its route (above). */
  for(path: string): Place;
  /**
   * `name`'s place now, held while the person confirms an ask of it (a
   * delete): by its name alone, a list read meanwhile could send it to
   * another place's item of that name.
   */
  held(name: string): Held;
  /** Calls the place `path` is for (Place's `api`). */
  api<T = any>(method: string, path: string, body?: Body, type?: string, signal?: AbortSignal): Promise<T>;
  /** Reads bytes from the place `path` is for (Place's `read`). */
  read(path: string, headers?: Record<string, string>): Promise<Response>;
  /** A frame's address: `name`'s page at `path`, signed in by its place. */
  frame(name: string, path?: string): string;
  /** How many writes are still going, at every place: a reload for a new release waits for them. */
  writing(): number;
}

// The routes that name an item, its name the first segment after them (as
// sent: a segment encoded as `seg` in shell.js encodes it).
const ITEM = /^\/api\/(?:f|fragments|platform\/agents)\/([^/?#]+)/;

// Grouping chats, reading their status and routing each call all look up
// a row by its name. Each list is indexed once, as it is read. The ordered
// rows and the index share the same objects, including local changes such
// as clearing an unread count.
interface List {
  rows: ListedFragment[];
  byName: Map<string, ListedFragment>;
}
const listOf = (rows: ListedFragment[]): List => ({ rows, byName: new Map(rows.map((f) => [f.name, f])) });

export function createDirectory(here: Place): Directory {
  const lists = new Map<Place, List>([[here, listOf([])]]);
  // made at a place, until a read lists it (or the place goes)
  const expected = new Map<string, Place>();
  const find = (name: string) => {
    for (const [place, list] of lists) {
      const f = list.byName.get(name);
      if (f) return { place, f };
    }
    return undefined;
  };
  const of = (name: string) => find(name)?.place ?? expected.get(name) ?? here;
  const placeFor = (path: string) => {
    const item = ITEM.exec(path)?.[1];
    if (item === undefined) return here;
    try {
      return of(decodeURIComponent(item));
    } catch {
      // no name a list holds: sent where it always went
      return here;
    }
  };
  return {
    here,
    places: () => [...lists.keys()],
    listed(place, rows) {
      lists.set(place, listOf(rows));
      for (const f of rows) expected.delete(f.name);
    },
    drop(place) {
      if (place === here) return;
      lists.delete(place);
      for (const [name, at] of expected) if (at === place) expected.delete(name);
    },
    expect(name, place) {
      if (lists.has(place) && !find(name)) expected.set(name, place);
    },
    originAt: (name) => of(name).originAt(name),
    // one place's rows are its list itself, as `listed` was given them; a
    // name two places hold is the first's (here's), as every lookup finds
    // it, and the other's row is not shown, so nothing acts on one by the
    // other's name
    all: () => {
      if (lists.size === 1) return lists.get(here)?.rows ?? [];
      const seen = new Set<string>();
      return [...lists.values()].flatMap((l) => l.rows.filter((f) => !seen.has(f.name) && seen.add(f.name)));
    },
    rowsAt: (place) => lists.get(place)?.rows ?? [],
    find: (name) => find(name)?.f,
    of,
    for: placeFor,
    held(name) {
      const place = of(name);
      const holds = () => of(name) === place;
      return {
        place,
        holds,
        api: (method, path, body, type, signal) =>
          holds() ? place.api(method, path, body, type, signal) : Promise.reject(new ApiError(409, null, "It changed since you asked. Nothing was deleted.")),
      };
    },
    api: (method, path, body, type, signal) => placeFor(path).api(method, path, body, type, signal),
    read: (path, headers) => placeFor(path).read(path, headers),
    frame: (name, path) => of(name).frame(name, path),
    writing: () => [...lists.keys()].reduce((n, p) => n + p.writing(), 0),
  };
}
