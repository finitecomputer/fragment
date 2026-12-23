// Both sides see one clock and one stream of random bytes, which the driver
// sets before each call: so ids, tokens, codes and stamps are the same words
// on both, and their answers and rows can be compared byte for byte.
const Real = Date;
export const world = { now: 0, seed: 1, drawn: 0 };
class Clocked extends Real {
  constructor(...given) { given.length ? super(...given) : super(world.now); }
  static now() { return world.now; }
}
globalThis.Date = Clocked;
const next = () => { // mulberry32
  world.seed = (world.seed + 0x6d2b79f5) | 0;
  let t = Math.imul(world.seed ^ (world.seed >>> 15), 1 | world.seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  world.drawn += 1;
  return ((t ^ (t >>> 14)) >>> 0) & 255;
};
crypto.getRandomValues = (into) => {
  const bytes = new Uint8Array(into.buffer, into.byteOffset, into.byteLength);
  for (let i = 0; i < bytes.length; i++) bytes[i] = next();
  return into;
};
Math.random = () => next() / 256;
