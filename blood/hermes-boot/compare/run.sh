blood build hermes-boot -o ~/hb --dev 2>&1 | tail -3
sudo -n env PYTHONDONTWRITEBYTECODE=1 HOME=$HOME REPO=$HOME/rs SHOW=$SHOW python3 hermes-boot/compare/compare.py ~/rs-target/debug/hermes-boot ~/hb $CASES 2>&1 | tail -${N:-150}
