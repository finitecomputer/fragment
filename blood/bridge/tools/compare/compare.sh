# compare.sh, on Linux from ~/blood with the repo at ~/repo: one scenario (scenario.txt, a test) run on the Rust bridge, on Blood's, and with
# one reading the state the other left; into ~/diff and ~/diff.tgz. Then: python3 -I cmp.py ~/diff rust blood (rust rust2 shows what timing alone moves).
# edge.py BIN OUT: a bridge's answers to bad settings and its screen port's, to diff (five minutes each).
set -u
cd ~/blood; cp bridge/tools/compare/scenario.txt bridge/tests/diff_tests.blood
(cd ~/repo/images && CARGO_TARGET_DIR=$HOME/rt cargo build -p fragment-bridge --bin fragment-bridge --locked 2>&1 | tail -3)
blood build fragment.bridge.main -o ~/bb --dev 2>&1 | tail -1
R=$HOME/rt/debug/fragment-bridge B=$HOME/bb
rm -rf ~/diff; mkdir -p ~/diff
one() {
  O=$HOME/diff/$1; mkdir -p $O; echo "== $1"
  DIFF_OUT=$O DIFF_BIN=$2 DIFF_BIN2=$3 BLOOD_TEST_TIMEOUT_MS=120000 blood test bridge/tests/diff_tests.blood > $O/run.txt 2>&1
  grep "^ok\|^refused\|^ *fail\|listed\|life\|!= " $O/run.txt | cut -c1-300
}
one rust $R $R; one rust2 $R $R; one blood $B $B; one rust-blood $R $B; one blood-rust $B $R
tar -czf ~/diff.tgz -C ~ diff; date
