#!/usr/bin/env bash
set -uo pipefail
bad=0; logs=$(mktemp -d)
cargo test --locked -p ardia-sync -p ardia-state -p ardia-ui -p ardia-app --test integration --no-run > "$logs/build" 2>&1 || { grep -E "^error" -A12 "$logs/build" | head -80; echo "UNEXPECTED: it doesn't build"; exit 1; }
echo "built after $((SECONDS / 60)) min"
for n in 1 2 3 4 5; do
  cargo test --locked -p ardia-sync -p ardia-state -p ardia-ui -p ardia-app --no-fail-fast --test integration -- sync_pause:: > "$logs/$n" 2>&1 || bad=1
  p=$(grep -cE '^test sync_pause.*\.\.\. ok' "$logs/$n"); echo "round $n: $p passed, $(grep -cE '^test .*FAILED' "$logs/$n") failed"
  [ "$p" -ge 27 ] || bad=1
  grep -E "panicked at" -A7 "$logs/$n" | cut -c1-300 | head -30
done
echo "took $((SECONDS / 60)) min"; [ "$bad" = 0 ] && echo "ALL AS EXPECTED"; exit "$bad"
