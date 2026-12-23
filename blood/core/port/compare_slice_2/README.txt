Slice 2 against the Rust on random cases (about 49,000 a seed).
1. A copy of the Rust repo in scratch: cmp_gen.rs.txt to crates/core/src/cmp_gen.rs,
   "#[cfg(test)] mod cmp_gen;" at the end of its lib.rs, then
   CMP_SEED=1000 CMP_OUT=<dir>/cases.txt cargo test -p fragment-core --lib zz_cases
   (configs.txt is written beside it).
2. A copy of blood/ in scratch: each cmp_*_tests.blood.txt to core/ without .txt,
   @DIR@ in cmp_tests.blood set to <dir>; mkdir <dir>/diff; blood test core -k "cmp ".
3. verdicts.py in <dir>: what differs, by verdict. On 2026-12-23, three seeds,
   147,107 cases: 13 where the Rust takes an array for a struct and Blood
   refuses it; else only cases both refuse, in other words (serde's own, the
   other of two faults first, the url crate's in catalog.blood).
