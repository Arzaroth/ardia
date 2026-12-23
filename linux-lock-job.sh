#!/bin/bash
set -uo pipefail
part=${1:?state, app or app-clippy}
kit=$(mktemp -d); mv -- "${PWD:?}/stack-breaks.py" "${PWD:?}/profile-breaks.py" "${kit:?}/"
SECONDS=0; limit=1740 failed=""
within() { local left=$((limit - SECONDS)); [ $left -gt 5 ] || return 124; timeout -k 15 $left "$@"; }
step() {
  local name=$1; shift
  within "$@" > "$kit/$name.txt" 2>&1; local r=$?
  echo "STEP $name | exit $r | $(awk '/^test result:/{p+=$4; f+=$6; i+=$8} END{printf "%d passed, %d failed, %d ignored",p,f,i}' "$kit/$name.txt") | $((SECONDS / 60)) min $((SECONDS % 60)) s so far"
  [ $r = 0 ] && return
  failed="$failed $name"; [ $r != 124 ] || echo "THE TIME LIMIT CUT $name SHORT"
  grep -A10 "^error" "$kit/$name.txt" | head -60; grep -A6 "panicked\|FAILED" "$kit/$name.txt" | head -60
}
echo "===== SUMMARY linux lock $part"
if [ "$part" = state ]; then
node_check() { local name=$1; shift; "$@" > "$kit/$name.txt" 2>&1; echo "$?" > "$kit/$name.code"; }
node_check invariants node --test scripts/gpui-invariants.test.mjs &
node_check conventions node apps/browser/src/conventions.test.mjs &
node_check kani node scripts/ci/kani.mjs check &
node_check patterns scripts/lint-patterns.sh &
node_check main-thread node scripts/lint-render-reach.mjs &
wait
for name in invariants conventions kani patterns main-thread; do
  code=$(cat "$kit/$name.code"); echo "NODE $name | exit $code"
  [ "$code" = 0 ] || { failed="$failed $name"; tail -30 "$kit/$name.txt"; }
done
step state scripts/gpui-checks.sh --crates ardia-state fmt clippy test
step state-breaks python3 "$kit/stack-breaks.py" lock; grep "^BREAK\|missed" "$kit/state-breaks.txt"
elif [ "$part" = app-clippy ]; then
step app-clippy scripts/gpui-checks.sh --crates ardia-app clippy
else
step app cargo test -p ardia-app --lib -- idle_profiles
if [[ " $failed " != *" app "* ]]; then step profile-breaks python3 "$kit/profile-breaks.py"; grep "^BREAK\|^error" "$kit/profile-breaks.txt"; fi
fi
echo "failed:${failed:- none}"; [ -z "$failed" ]
