// The high half of a product of two 64-bit numbers. Wasm has no instruction
// for it, and LLVM asks its runtime for all 128 bits of a product of 128-bit
// numbers instead (`__multi3`), which answers through memory: elliptic curves
// are little else. It takes the same steps for every number.

typedef unsigned long long u64;

__attribute__((visibility("hidden"), noinline, const)) u64 __blood_wasm_mul_high(u64 a, u64 b) {
    u64 a0 = a & 0xFFFFFFFFu, a1 = a >> 32, b0 = b & 0xFFFFFFFFu, b1 = b >> 32;
    u64 cross = a1 * b0 + (a0 * b0 >> 32);
    // LLVM knows these steps by sight, and would make them one 128-bit
    // product again: it is not to know what this one gives
    __asm__("" : "+r"(cross));
    u64 middle = a0 * b1 + (cross & 0xFFFFFFFFu);
    return a1 * b1 + (cross >> 32) + (middle >> 32);
}
