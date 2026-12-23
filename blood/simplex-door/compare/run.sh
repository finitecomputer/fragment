# On Boat, from ~/blood: the Blood simplex-door built and compared with the
# Rust's (~/rs-target/debug/simplex-door), case by case.
blood build simplex-door -o ~/sd --dev 2>&1 | tail -3
env PYTHONDONTWRITEBYTECODE=1 HOME=$HOME SHOW=$SHOW python3 simplex-door/compare/compare.py ~/rs-target/debug/simplex-door ~/sd $CASES 2>&1 | tail -${N:-300}
