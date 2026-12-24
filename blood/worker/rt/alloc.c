// The heap of a Worker's Wasm: `malloc` and its like, in place of the ones
// Blood's own runtime has (worker/runtime.py puts them in). A request makes
// thousands of small blocks and lets go of them again, so that is a few
// instructions here: a list for each small size, last in, first out.
//
// The heap is a row of chunks from `__heap_base` up to `top`; what is above
// `top` was never used, or is free again. A chunk is a multiple of 16 bytes and
// starts 8 bytes before one:
//
//     u32 tag    its size, with LIVE (it is in use) and BEFORE (so is the
//                chunk before it)
//     u32 mark   MARK while it is somebody's
//     ...        theirs: 16-aligned, all but 8 bytes of the chunk
//
// A free one is in the bin of its size, a list that goes both ways, and says
// its size again in its last word, for the chunk after it to find its start:
//
//     u32 tag, u32 next, u32 prev, ..., u32 size
//
// Two free chunks never touch, nor does a free one touch `top`. A small chunk
// that is let go is neither: it waits in `quick` as it was, still LIVE to its
// neighbours, for the next that asks for its size. Before the memory would grow
// they are all joined up after all (`settle`), so what waits there never makes
// a Worker larger.
//
// Wasm's memory never shrinks, and nothing here is for more than one thread.

typedef unsigned int u32;
typedef unsigned long long u64;

#define HIDDEN __attribute__((visibility("hidden")))
#define EXPORT(name) __attribute__((export_name(name)))
#define NOINLINE __attribute__((noinline))
#define COLD __attribute__((noinline, cold))
#define UNLIKELY(x) __builtin_expect(!!(x), 0)

#define LIVE 1u
#define BEFORE 2u
#define FLAGS 15u
#define MARK 0x4232484Bu     // of a chunk that is somebody's; no chunk's address
#define WAITING 0x4232484Du  // of one in `quick`
#define MOST 0x7FFFFFE0u     // the largest that may be asked for

#define WORD(at) (*(u32 *)(at))
#define TAG(c) WORD(c)
#define MARKED(c) WORD((c) + 4)
#define NEXT(c) WORD((c) + 4)
#define PREV(c) WORD((c) + 8)
#define LAST(end) WORD((end) - 4)
#define SIZE(c) (TAG(c) & ~FLAGS)
#define BLOCK(c) ((void *)((c) + 8))

#define QUICK 64u            // chunks of 16 to 1,024 bytes wait in lists
#define BINS 128
#define EXACT 512u           // below it a bin is of one size; above, 8 to an octave
#define TRIES 8              // looked at in a bin where not every chunk is large enough

extern char __heap_base;
extern void __blood_trap_double_free(void *site) __attribute__((noreturn, cold));

static u32 top;
static u32 quick[QUICK];     // by size / 16 - 1: blocks, linked through their first word
static u32 bins[BINS];
static u64 full[2];          // which bins have a chunk

static inline u32 bin_of(u32 size) {
    if (size < EXACT) return size >> 4;
    u32 log = 31 - (u32)__builtin_clz(size);
    u32 bin = ((log - 5) << 3) + ((size >> (log - 3)) & 7);
    return bin < BINS ? bin : BINS - 1;
}

static NOINLINE void unlink(u32 c) {
    u32 next = NEXT(c), prev = PREV(c);
    if (next) PREV(next) = prev;
    if (prev) {
        NEXT(prev) = next;
        return;
    }
    u32 bin = bin_of(SIZE(c));
    bins[bin] = next;
    if (!next) full[bin >> 6] &= ~(1ull << (bin & 63));
}

// Makes `size` bytes at `c` a free chunk. The one after it knows already that
// what is before it is free, or is told by the caller.
static NOINLINE void put(u32 c, u32 size) {
    u32 bin = bin_of(size), next = bins[bin];
    TAG(c) = size | BEFORE;
    LAST(c + size) = size;
    NEXT(c) = next;
    PREV(c) = 0;
    if (next) PREV(next) = c;
    bins[bin] = c;
    full[bin >> 6] |= 1ull << (bin & 63);
}

// Lets go of a chunk for good: joined with what is free on either side.
static NOINLINE void release(u32 c) {
    u32 tag = TAG(c), size = tag & ~FLAGS, after = c + size;
    MARKED(c) = 0;
    if (!(tag & BEFORE)) {
        u32 before = LAST(c);
        c -= before;
        size += before;
        unlink(c);
    }
    if (after == top) {
        top = c;
        return;
    }
    u32 next = TAG(after);
    if (next & LIVE) {
        TAG(after) = next & ~BEFORE;
    } else {
        unlink(after);
        size += next & ~FLAGS;
    }
    put(c, size);
}

// Joins up all that waits in `quick`; whether any did.
static COLD int settle(void) {
    u32 any = 0;
    for (u32 i = 0; i < QUICK; i++) {
        u32 p = quick[i];
        quick[i] = 0;
        any |= p;
        while (p) {
            u32 next = WORD(p);
            release(p - 8);
            p = next;
        }
    }
    return any != 0;
}

// A free chunk of `need` bytes or more, out of its bin; 0 where none is.
static u32 take(u32 need) {
    u32 bin = bin_of(need), c = bins[bin];
    if (need >= EXACT) {
        for (u32 i = 0; c && SIZE(c) < need; c = NEXT(c))
            if (++i == TRIES && bin != BINS - 1) {
                c = 0;
                break;
            }
    }
    if (!c) {
        if (++bin == BINS) return 0;
        u32 word = bin >> 6;
        u64 left = full[word] & (~0ull << (bin & 63));
        if (!left && !word) left = full[word = 1];
        if (!left) return 0;
        c = bins[(word << 6) + (u32)__builtin_ctzll(left)];
    }
    unlink(c);
    return c;
}

static inline u32 room(void) { return ((u32)__builtin_wasm_memory_size(0) << 16) - top; }

// Memory for `need` more bytes at `top`.
static COLD int grown(u32 need) {
    u64 end = (u64)top + need;
    if (end > 0xFFFFFFF0u) return 0;
    u32 pages = (u32)((end + 0xFFFF) >> 16) - (u32)__builtin_wasm_memory_size(0);
    return __builtin_wasm_memory_grow(0, pages) != (__SIZE_TYPE__)-1;
}

// A chunk of just `need` bytes that is in use, but for its mark; 0 when the
// memory is at its end.
static NOINLINE u32 chunk(u32 need) {
    if (UNLIKELY(!top)) top = (((u32)&__heap_base + 7) & ~15u) + 8;
    u32 c;
    while (!(c = take(need))) {
        if (room() < need) {
            if (settle()) continue;
            if (!grown(need)) return 0;
        }
        c = top;
        top = c + need;
        TAG(c) = need | LIVE | BEFORE;
        return c;
    }
    u32 size = SIZE(c), end = c + need;
    if (size != need) put(end, size - need);
    else TAG(end) |= BEFORE;
    TAG(c) = need | LIVE | BEFORE;
    return c;
}

static NOINLINE void *fresh(u32 size) {
    if (size > MOST) return 0;
    u32 c = chunk((size + 23) & ~15u);
    if (UNLIKELY(!c)) return 0;
    MARKED(c) = MARK;
    return BLOCK(c);
}

HIDDEN NOINLINE __attribute__((malloc)) void *malloc(__SIZE_TYPE__ size) {
    if (size <= QUICK * 16 - 8) {
        u32 *list = &quick[(size + 7) >> 4], p = *list;
        if (p) {
            *list = WORD(p);
            MARKED(p - 8) = MARK;
            return (void *)p;
        }
    }
    return fresh(size);
}

// A block that was let go already, or never given out, stops the program: by
// its mark, and by a tag that no chunk in use at `c` can have.
static inline int marked(u32 p) { return !(p & 15) && MARKED(p - 8) == MARK; }

static inline int sound(u32 c, u32 tag) {
    return (tag & (FLAGS & ~BEFORE)) == LIVE && tag >= 16 && (tag & ~FLAGS) <= top - c;
}

static COLD __attribute__((noreturn)) void misused(void) { __blood_trap_double_free(0); }

HIDDEN NOINLINE void free(void *block) {
    if (!block) return;
    if (UNLIKELY(!marked((u32)block))) misused();
    u32 c = (u32)block - 8, tag = TAG(c);
    // size / 16 - 1, and past every list where the flags are not a live chunk's
    u32 i = __builtin_rotateright32((tag & ~BEFORE) - LIVE - 16, 4);
    if (i < QUICK) {
        MARKED(c) = WAITING;
        WORD(block) = quick[i];
        quick[i] = (u32)block;
        return;
    }
    if (UNLIKELY(!sound(c, tag))) misused();
    release(c);
}

HIDDEN NOINLINE void *realloc(void *block, __SIZE_TYPE__ size) {
    if (!block) return malloc(size);
    if (UNLIKELY(!marked((u32)block))) misused();
    u32 c = (u32)block - 8, tag = TAG(c), old = tag & ~FLAGS;
    if (UNLIKELY(!sound(c, tag))) misused();
    if (size > MOST) return 0;
    u32 need = (size + 23) & ~15u, end = c + old;
    if (need > old) {
        if (end == top) {
            if (room() >= need - old || grown(need - old)) {
                top = c + need;
                TAG(c) = need | (tag & FLAGS);
                return block;
            }
        } else if (!(TAG(end) & LIVE) && old + SIZE(end) >= need) {
            unlink(end);
            old += SIZE(end);
            end = c + old;
            TAG(end) |= BEFORE;
            TAG(c) = old | (tag & FLAGS);
        } else {
            void *moved = malloc(size);
            if (!moved) return 0;
            __builtin_memcpy(moved, block, old - 8);
            free(block);
            return moved;
        }
    }
    // a tail that is worth it goes back
    if (old - need >= 32) {
        u32 tail = c + need;
        TAG(c) = need | (tag & FLAGS);
        TAG(tail) = (old - need) | LIVE | BEFORE;
        release(tail);
    }
    return block;
}

HIDDEN __attribute__((malloc)) void *calloc(__SIZE_TYPE__ count, __SIZE_TYPE__ size) {
    u64 all = (u64)count * size;
    void *block = all > MOST ? 0 : malloc((u32)all);
    if (block) __builtin_memset(block, 0, (u32)all);
    return block;
}

// `align` is a power of two over 16: a larger chunk, whose ends go back.
static NOINLINE void *aligned(u32 size, u32 align) {
    if (size > MOST || align > 0x40000000u || size + align > MOST) return 0;
    u32 need = (size + 23) & ~15u;
    u32 c = chunk(need + align - 16);
    if (!c) return 0;
    u32 whole = SIZE(c), at = ((c + 8 + align - 1) & ~(align - 1)) - 8, lead = at - c;
    if (lead) {
        TAG(at) = (whole - lead) | LIVE | BEFORE;
        TAG(c) = lead | LIVE | (TAG(c) & BEFORE);
        release(c);
        whole -= lead;
    }
    if (whole != need) {
        TAG(at) = need | (TAG(at) & FLAGS);
        TAG(at + need) = (whole - need) | LIVE | BEFORE;
        release(at + need);
    }
    MARKED(at) = MARK;
    return BLOCK(at);
}

HIDDEN int posix_memalign(void **out, __SIZE_TYPE__ align, __SIZE_TYPE__ size) {
    if (!out || align < 4 || (align & (align - 1))) return 22;
    void *block = align <= 16 ? malloc(size) : aligned(size, align);
    if (!block) return 12;
    *out = block;
    return 0;
}

// What JavaScript calls: the activations' stacks and what it hands over.
EXPORT("blood_alloc") void *blood_alloc(u32 size, u32 align) {
    if (!align || (align & (align - 1))) return 0;
    return align <= 16 ? malloc(size) : aligned(size, align);
}

EXPORT("blood_free") void blood_free(void *block, u32 size) {
    (void)size;
    free(block);
}
