// The blocks of Blood's vectors, for a Worker's Wasm: the functions of its
// runtime (std.rt's `buf_…`) that make, grow and copy one, in place of its own
// (worker/runtime.py puts them in, rt/calls.ll says for which).
//
// Where a function gives a block and the number of items there is room for, it
// gives both as one number: the block, and above it the room.
//
// No item is aligned to more than 16 bytes, which every block is: runtime.py
// looks for one that is. Blood's own runtime aligns large items to 32 and 64,
// for the caches of a processor that a Worker never sees.

#include "blocks.h"

// How many bytes `count` items are: more than there is memory stops the program.
static inline u32 sized(u64 count, u64 item, u64 site) {
    if (UNLIKELY((count | item) >> 32) || UNLIKELY(count * item > MOST_BYTES)) {
        if (item) __blood_rt_trap(NO_MEMORY, site);
        return 0;
    }
    return (u32)(count * item);
}

// `bytes`, made for a number of `item`s, with what the chunk has left over: how
// many fit then. Items of nothing are as many as one likes.
static inline u32 fitting(u32 *bytes, u64 count, u32 item) {
    if (item >= 16 || !item) return item ? (u32)count : 0xFFFFFFFFu;
    u32 all = rounded(*bytes);
    u32 fit = item & (item - 1) ? all / item : all >> __builtin_ctz(item);
    *bytes = fit * item;
    return fit;
}

static inline u64 both(const u8 *at, u32 room) { return (u32)at | (u64)room << 32; }

// Room for `count` items, at least one, of which nothing is said.
HIDDEN u32 __blood_items(u64 count, u64 item, u64 site) {
    return (u32)block(sized(count ? count : 1, item, site), site);
}

HIDDEN u32 __blood_items_zeroed(u64 count, u64 item, u64 site) {
    charge(site);
    u32 bytes = sized(count ? count : 1, item, site);
    return (u32)guarded(calloc(bytes + GUARD, 1), bytes, site);
}

// The block `at` of `room` items, of which `used` bytes are to stay, with room
// for `count`. One without room is not the program's to change or to let go.
static inline u64 resized(u8 *at, u64 room, u64 used, u64 count, u64 item, u64 site) {
    u32 bytes = sized(count, item, site), fit = fitting(&bytes, count, (u32)item);
    if (at && room) return both(larger(at, bytes, site), fit);
    u8 *made = block(bytes, site);
    if (at) copied(made, at, used < bytes ? (u32)used : bytes);
    return both(made, fit);
}

// One item more is to go into a vector that is full.
HIDDEN u64 __blood_items_grow(u8 *at, u64 len, u64 room, u64 item, u64 site) {
    u64 count = len < 4 ? item == 1 ? 32 : 4 : len * 2;
    return resized(at, room, len * item, count, item, site);
}

// Room for `count` items, or fewer than there was. A vector that is asked for
// more, a little at a time, gets half as much again.
HIDDEN u64 __blood_items_resize(u8 *at, u64 room, u64 used, u64 count, u64 item, u64 site) {
    u64 more = room + (room >> 1);
    if (count > room && count < more && item) count = more;
    return resized(at, room, used, count, item, site);
}

// A copy of the first `len` of the items at `from`, with room for `count`.
HIDDEN u64 __blood_items_copy(const u8 *from, u64 count, u64 len, u64 item, u64 site) {
    if (site) {
        u64 used = __blood_buffer_copies;
        if (UNLIKELY(used >= __blood_copy_deadline)) __blood_rt_trap(OVER_COPIES, site);
        __blood_buffer_copies = used + 1;
    }
    if (!count) count = 1;
    u32 bytes = sized(count, item, site), fit = fitting(&bytes, count, (u32)item);
    u8 *made = block(bytes, site);
    if (from) copied(made, from, (u32)((len < fit ? len : fit) * item));
    return both(made, fit);
}

HIDDEN void __blood_items_drop(void *at) { free(at); }
