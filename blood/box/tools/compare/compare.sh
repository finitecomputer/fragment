# compare.sh [cmp.py's arguments], on Linux from ~/blood with the repo at ~/repo: the Rust fragment-box and Blood's, each put in the same release
# and run through the same cases (cmp.py says which), with a stand-in engine, code store and celld, and the pinned OpenBao
# (fetched as devstack fetches it, and held to the repo's hash).
set -u
cd ~/blood
(cd ~/repo && CARGO_TARGET_DIR=$HOME/rt cargo build --release -p fragment-box -p fragment-identity-door --bins --locked 2>&1 | tail -1)
strip -o ~/rbox ~/rt/release/fragment-box; strip -o ~/rbox-door ~/rt/release/fragment-identity-door
blood build fragment.box.main -o ~/bbox --dev 2>&1 | tail -1
blood build fragment.identity_door.main -o ~/bbox-door --dev 2>&1 | tail -1
PIN=~/repo/crates/devstack/src/openbao_release.rs
V=$(sed -n 's/.*OPENBAO_VERSION: &str = "\(.*\)";/\1/p' $PIN)
SUM=$(tr -d '\n' < $PIN | grep -o 'linux_amd64"[^}]*' | grep -o '[^_]sha256: "[0-9a-f]*' | grep -o '[0-9a-f]*$')
if [ ! -x ~/bao/bao ]; then
  mkdir -p ~/bao && curl -fsSL -o ~/bao/t.tgz "https://github.com/openbao/openbao/releases/download/v$V/openbao_${V}_linux_amd64.tar.gz" &&
    echo "$SUM  $HOME/bao/t.tgz" | sha256sum -c - && tar -xzf ~/bao/t.tgz -C ~/bao bao
fi
BAO=$([ -x ~/bao/bao ] && echo ~/bao/bao)
echo "openbao: $BAO"
python3 -I box/tools/compare/cmp.py ~/rbox ~/bbox ~/repo "$BAO" "$@"
