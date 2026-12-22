set -uo pipefail
out=target/live-cost; mkdir -p "$out"; sysctl -n machdep.cpu.brand_string hw.ncpu; sw_vers -productVersion
export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=none
at=$SECONDS
cargo test --release --locked -p ardia-ui --test shots --no-run --message-format=json 2> "$out/build.log" | python3 -c 'import json,sys
for line in sys.stdin:
    try: m=json.loads(line)
    except ValueError: continue
    if m.get("reason")=="compiler-message" and m["message"]["level"]=="error": print("ERR",m["message"]["rendered"][:900],file=sys.stderr)
    if m.get("executable") and m["target"]["name"]=="shots": print(m["executable"])' > "$out/bin.txt"
bin=$(tail -1 "$out/bin.txt"); echo "built in $((SECONDS-at)) s: ${bin:-NOTHING}"
[ -x "${bin:-/none}" ] || { tail -40 "$out/build.log"; echo "VERDICT INCOMPLETE build"; exit 0; }
root=$PWD; cd crates/ardia-ui
ARDIA_SHOTS="$root/$out/pictures" LIVE_COST=pictures "$bin" > "$root/$out/pictures.txt" 2>&1; echo "pictures exit $?"; grep PICTURES "$root/$out/pictures.txt" | cut -c1-900 || tail -20 "$root/$out/pictures.txt"
LIVE_COST=time LIVE_COST_ROUNDS=${ROUNDS:-9} "$bin" > "$root/$out/cost.txt" 2>&1; echo "cost exit $?"; grep COST "$root/$out/cost.txt" || tail -20 "$root/$out/cost.txt"
cd "$root"; uptime
[ "${TESTS:-1}" = 1 ] && for mode in 1 2; do LIVE_COST_MODE=$mode cargo test --locked -p ardia-ui --lib -- live_folder group_list > "$out/tests-$mode.log" 2>&1; echo "tests with mode $mode exit $?"; grep -E "^test result|FAILED|^error|panicked" "$out/tests-$mode.log" | sort | uniq -c | head -12; done
grep -q "COST done" "$out/cost.txt" && [ "$(grep -c PICTURES "$out/pictures.txt")" = 3 ] && echo "VERDICT COMPLETE" || echo "VERDICT INCOMPLETE"
exit 0
