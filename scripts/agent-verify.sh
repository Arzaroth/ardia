set -uo pipefail
B=5e436b988b4ae0602dda26aa9c7ef19482a12ecc
FILES="crates/ardia-app/src/coordinator/pump.rs crates/ardia-app/src/library_actions/tests.rs crates/ardia-state/src/downloads.rs crates/ardia-ui/src/pages/downloads.rs crates/ardia-ui/src/sidebar/strip_layout.rs crates/ardia-ui/src/tests/list_perf.rs"
P=plugins::programs::tests::concurrent_readers_always_find
R=a_download_reconciles_when_it_starts_or_ends
run() { label=$1; shift; "$@" >/tmp/out.log 2>&1; c=$?; echo "RESULT $label exit=$c"; grep -E "^test result|panicked|^error" /tmp/out.log | head -8; [ $c = 0 ] || tail -40 /tmp/out.log; }
arm() {
  run "$1 plugin-build" cargo test --locked -p ardia-app --lib --no-run
  for i in 1 2 3 4 5 6 7 8; do run "$1 plugin-alone-$i" cargo test --locked -p ardia-app --lib -- $P; done
  run "$1 plugin-full-suite" cargo test --locked -p ardia-app --lib
  run "$1 shots" env ARDIA_GOLDENS=check cargo test --locked -p ardia-ui --test shots
}
git fetch -q --depth 1 origin $B || { echo FETCH FAILED; exit 1; }
arm changed
run "reconcile with fix" cargo test --locked -p ardia-app --lib -- $R
git checkout -q $B -- crates/ardia-app/src/coordinator/pump.rs || exit 1
run "reconcile without fix (should fail)" cargo test --locked -p ardia-app --lib -- $R
git checkout -q $B -- $FILES || exit 1
arm base
echo VERIFY DONE
