// What an activation's `provide { std.mem.Arena }` holds: a block of Blood's,
// and past its end a chain of more. An activation that returns gives both
// back itself. One that is dropped where it waits cannot, and Blood has no
// function to do it from outside, so this walks them as std/rt/arena.blood
// (Blood 0.0.19) lays them out: a block's last three words are its spare
// segments, a tag that says the other two count, and its chained segments;
// a segment's first word is the next one.

const BLOCK_BYTES = 1048576;
const SPARES = BLOCK_BYTES - 24;
const TAG = BLOCK_BYTES - 16;
const CHAINED = BLOCK_BYTES - 8;
const TAGGED = 0xb100da7e4a5e6a11n;

/** Every address to free, for the arena at `block`; none where it is 0. */
export function arenaBlocks(memory, block) {
  if (block === 0) return [];
  const word = (at) => memory.word64(at);
  if (word(block + TAG) !== (BigInt(block) ^ TAGGED)) return [block];
  const chain = (at) => {
    const all = [];
    for (let next = Number(word(at)); next !== 0; next = Number(word(next))) all.push(next);
    return all;
  };
  return [...chain(block + SPARES), ...chain(block + CHAINED), block];
}
