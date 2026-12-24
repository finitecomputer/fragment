// Blood's strings, for a Worker's Wasm: the functions of its runtime (std.rt's
// `str_…`) that make, slice, copy and grow one, in place of its own, which go
// through a table of size classes for a cache that Wasm does not have
// (worker/runtime.py puts them in, rt/calls.ll says for which).
//
// A `str` is three words. What `cap` says goes for all of it:
//
//     over 0           a block of its own, with room for `cap` bytes
//     0                a text of the program's, which nobody lets go
//     VIEW             a piece of somebody else's, who stays longer
//     top byte 0x80|n  it is small: its `n` bytes are the three words' first
//                      23, and what they do not fill is zeros

#include "blocks.h"

typedef struct {
    u64 at, len, cap;
} Str;

#define SMALL 23u
#define VIEW 0xB000000000000000ull
#define IS_SMALL(cap) ((i64)(cap) < (i64)0xA000000000000000ull)
#define SMALL_LEN(cap) ((u32)((cap) >> 56) & 31)
#define SMALL_TAG(n) ((u64)(0x80 | (n)) << 56)

static const u8 nothing[8];

static inline void set(Str *s, const void *at, u64 len, u64 cap) {
    s->at = (u32)at;
    s->len = len;
    s->cap = cap;
}

static inline u64 word(const u8 *p) { return *(u64_at *)p; }

// The `n` bytes at `p`, 1 to 8 of them, as a word with zeros after them.
static inline u64 few(const u8 *p, u32 n) {
    if (n >= 4) return *(u32_at *)p | ((u64) * (u32_at *)(p + n - 4) << (8 * (n - 4)));
    return p[0] | ((u64)p[n >> 1] << (8 * (n >> 1))) | ((u64)p[n - 1] << (8 * (n - 1)));
}

// A small one of 1 to 23 bytes.
static inline void small(Str *s, const u8 *p, u32 n) {
    u64 a, b = 0, c = 0;
    if (n > 8) {
        a = word(p);
        if (n > 16) {
            b = word(p + 8);
            c = word(p + n - 8) >> (8 * (24 - n));
        } else {
            b = word(p + n - 8) >> (8 * (16 - n));
        }
    } else {
        a = few(p, n);
    }
    s->at = a;
    s->len = b;
    s->cap = c | SMALL_TAG(n);
}

static inline u32 asked(u64 bytes, u64 site) {
    if (UNLIKELY(bytes > MOST_BYTES)) __blood_rt_trap(NO_MEMORY, site);
    return (u32)bytes;
}

// A string of its own with these `n` bytes.
HIDDEN void __blood_text(Str *out, const u8 *p, u64 n, u64 site) {
    if (n <= SMALL) {
        if (n) small(out, p, (u32)n);
        else set(out, nothing, 0, 0);
        return;
    }
    u32 cap = rounded(asked(n, site));
    u8 *at = block(cap, site);
    copied(at, p, (u32)n);
    set(out, at, n, cap);
}

// `n` bytes more at the end of `s`. They may be a piece of `s` itself.
HIDDEN void __blood_text_push(Str *s, const u8 *q, u64 n, u64 site) {
    u64 cap = s->cap, len, all;
    const u8 *p;
    if (LIKELY((i64)cap > 0)) {
        u8 *at = (u8 *)(u32)s->at;
        len = s->len;
        all = len + n;
        if (UNLIKELY(all > cap)) {
            u32 inside = (u32)(q - at), room = rounded(asked(all > cap + (cap >> 1) ? all : cap + (cap >> 1), site));
            at = larger(at, room, site);
            if (inside < len) q = at + inside;
            s->at = (u32)at;
            s->cap = room;
        }
        copied(at + len, q, (u32)n);
        s->len = all;
        return;
    }
    if (IS_SMALL(cap)) {
        len = SMALL_LEN(cap);
        p = (const u8 *)s;
        all = len + n;
        if (all <= SMALL) {
            copied((u8 *)s + len, q, (u32)n);
            ((u8 *)s)[SMALL] = (u8)(0x80 | all);
            return;
        }
    } else {
        len = s->len;
        if (!len) {
            __blood_text(s, q, n, site);
            return;
        }
        p = (const u8 *)(u32)s->at;
        all = len + n;
        if (all <= SMALL) {
            s->at = s->len = s->cap = 0;
            copied((u8 *)s, p, (u32)len);
            copied((u8 *)s + len, q, (u32)n);
            ((u8 *)s)[SMALL] = (u8)(0x80 | all);
            return;
        }
    }
    // who pushed once is likely to again
    u32 room = rounded(asked(all + (all >> 1), site));
    u8 *at = block(room, site);
    copied(at, p, (u32)len);
    copied(at + len, q, (u32)n);
    set(s, at, all, room);
}

static inline int inside_character(const u8 *p) { return (signed char)*p < -64; }

// From byte `start` up to `end`, which are where characters begin. With `view`
// a longer one is no copy.
HIDDEN void __blood_text_slice(Str *out, const Str *s, u64 start, u64 end, int view, u64 site) {
    u64 cap = s->cap, len = s->len;
    const u8 *p = (const u8 *)(u32)s->at;
    if (IS_SMALL(cap)) {
        len = SMALL_LEN(cap);
        p = (const u8 *)s;
    }
    if (UNLIKELY(start > end || end > len)) __blood_rt_trap(OUTSIDE, site);
    if (UNLIKELY((start != len && inside_character(p + start)) || (end != len && inside_character(p + end))))
        __blood_rt_trap(NOT_A_CHARACTER, site);
    p += start;
    u64 n = end - start;
    if (view && n && (!cap || len > SMALL)) set(out, p, n, cap ? VIEW : 0);
    else __blood_text(out, p, n, site);
}

// The same text in a block of its own, where it had one or was a view of one.
HIDDEN void __blood_text_clone(Str *out, u64 at, u64 len, u64 cap) {
    if ((i64)cap > 0 || cap == VIEW) {
        __blood_text(out, (const u8 *)(u32)at, len, 0);
        return;
    }
    out->at = at;
    out->len = len;
    out->cap = cap;
}

HIDDEN void __blood_text_drop(u64 at, u64 cap) {
    if ((i64)cap > 0) free((void *)(u32)at);
}
