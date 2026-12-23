// What an app takes from chance and from the clock, as the lab sets it: the
// same for the JavaScript app and the Blood one, so their answers compare.
const RealDate = Date;
let at = 0;
let state = 1;
const next = () => (state = (Math.imul(state, 1103515245) + 12345) >>> 0) >>> 16;
globalThis.Date = class Date extends RealDate {
  constructor(...args) {
    if (args.length === 0) super(at);
    else super(...args);
  }
  static now() { return at; }
};
Math.random = () => next() / 65536;
crypto.getRandomValues = (view) => {
  const bytes = new Uint8Array(view.buffer, view.byteOffset, view.byteLength);
  for (let i = 0; i < bytes.length; i++) bytes[i] = next();
  return view;
};
crypto.randomUUID = () => {
  const b = crypto.getRandomValues(new Uint8Array(16));
  b[6] = (b[6] & 15) | 64;
  b[8] = (b[8] & 63) | 128;
  const h = [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
};
export function set(ms, seed) {
  at = ms;
  state = seed >>> 0;
}
