// What text.c and items.c share: the blocks that Blood's strings and vectors
// are kept in, with what its own runtime says of every one: eight bytes of
// zeros stand after the last item there is room for, a program's budget of
// blocks is charged for it, and memory that is not to be had stops the program.
//
// A size is rounded up so that the block fills its chunk (alloc.c: a multiple
// of 16 bytes, of which 8 are the heap's own): what is left over would be of
// no use to anyone else.

typedef unsigned char u8;
typedef unsigned int u32;
typedef unsigned long long u64;
typedef long long i64;

#define HIDDEN __attribute__((visibility("hidden")))
#define COLD __attribute__((noinline, cold))
#define LIKELY(x) __builtin_expect(!!(x), 1)
#define UNLIKELY(x) __builtin_expect(!!(x), 0)

// Why `__blood_rt_trap` stops the program (std.rt's TRAP_…)
enum { OUTSIDE = 4, NO_MEMORY = 7, NOT_A_CHARACTER = 10, OVER_BUDGET = 11, OVER_COPIES = 15 };

#define GUARD 8u               // the zeros after the last item
#define MOST_BYTES 0x7FFFFF00u // of one block: more than the heap gives, so it says no

HIDDEN extern _Thread_local u64 __blood_heap_allocs, __blood_heap_deadline, __blood_heap_bytes;
HIDDEN extern _Thread_local u64 __blood_buffer_copies, __blood_copy_deadline;
HIDDEN extern void __blood_rt_trap(u8 why, u64 site) __attribute__((noreturn, cold));
extern void *malloc(u32), *realloc(void *, u32), *calloc(u32, u32);
extern void free(void *);

static inline void charge(u64 site) {
    u64 used = __blood_heap_allocs;
    if (UNLIKELY(used >= __blood_heap_deadline)) __blood_rt_trap(OVER_BUDGET, site);
    __blood_heap_allocs = used + 1;
}

static inline u32 rounded(u32 bytes) { return (bytes + 15) & ~15u; }

// `at` is the block that was asked for, with room for `bytes` and the guard.
static inline u8 *guarded(void *at, u32 bytes, u64 site) {
    if (UNLIKELY(!at)) __blood_rt_trap(NO_MEMORY, site);
    __blood_heap_bytes += bytes + GUARD;
    __builtin_memset((u8 *)at + bytes, 0, GUARD);
    return at;
}

static inline u8 *block(u32 bytes, u64 site) {
    charge(site);
    return guarded(malloc(bytes + GUARD), bytes, site);
}

static inline u8 *larger(u8 *old, u32 bytes, u64 site) {
    charge(site);
    return guarded(realloc(old, bytes + GUARD), bytes, site);
}

typedef u64 v2 __attribute__((vector_size(16), aligned(1), may_alias));
typedef u64 u64_at __attribute__((aligned(1), may_alias));
typedef u32 u32_at __attribute__((aligned(1), may_alias));

// `n` bytes. The two may overlap when there are fewer than 65: everything is
// read before anything is written. Wasm's own instruction calls out of the
// module, which for a short text takes longer than the text.
static inline void copied(u8 *to, const u8 *from, u32 n) {
    if (n >= 16) {
        if (UNLIKELY(n > 64)) {
            __builtin_memcpy(to, from, n);
            return;
        }
        v2 a = *(v2 *)from, z = *(v2 *)(from + n - 16);
        if (n > 32) {
            v2 b = *(v2 *)(from + 16), y = *(v2 *)(from + n - 32);
            *(v2 *)(to + 16) = b;
            *(v2 *)(to + n - 32) = y;
        }
        *(v2 *)to = a;
        *(v2 *)(to + n - 16) = z;
    } else if (n >= 8) {
        u64 a = *(u64_at *)from, z = *(u64_at *)(from + n - 8);
        *(u64_at *)to = a;
        *(u64_at *)(to + n - 8) = z;
    } else if (n >= 4) {
        u32 a = *(u32_at *)from, z = *(u32_at *)(from + n - 4);
        *(u32_at *)to = a;
        *(u32_at *)(to + n - 4) = z;
    } else if (n) {
        u8 a = from[0], m = from[n >> 1], z = from[n - 1];
        to[0] = a;
        to[n >> 1] = m;
        to[n - 1] = z;
    }
}
