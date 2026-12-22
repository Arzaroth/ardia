#!/bin/bash
export PATH="$HOME/.cargo/bin:$PATH"; set -o pipefail
H=crates/ardia-app/src/test_fixtures.rs
tests=$(python3 -c 'import json;d=json.load(open("scripts/gpui-app-thread-tests.json"))["startsTheApp"];print("\n".join(sorted(n for k,v in d.items() for n in v)))')
build() { cargo test --no-run -p ardia-app --lib --message-format=json 2>/tmp/b.log | python3 -c 'import json,sys
for l in sys.stdin:
    try: d=json.loads(l)
    except ValueError: continue
    if d.get("executable") and d.get("target",{}).get("name")=="ardia_app": print(d["executable"])' | tail -1; }
measure() {
  bin=$(build); [ -x "$bin" ] || { tail -40 /tmp/b.log; echo "BUILD FAILED $1"; return 1; }
  cp "$bin" "/tmp/$1.bin"; all=$("/tmp/$1.bin" --list 2>/dev/null | sed -n 's/: test$//p')
  picked=$(for t in $tests; do echo "$all" | grep "::$t\$"; done); echo "$1 picked $(echo "$picked" | wc -l) of $(echo "$tests" | wc -l)"
  cd crates/ardia-app; "/tmp/$1.bin" $picked --exact 2>&1 | grep -a "test result\|FAILED\|panicked\|Detected" | cut -c1-240 | sed "s/^/$1 once: /"
  picked=$(echo "$picked" | grep -v '^test_fixtures::'); echo "$1 stress uses $(echo "$picked" | wc -l) tests"
  rm -rf /tmp/o; mkdir /tmp/o
  seq 1 "$2" | xargs -P 6 -I{} bash -c 'n=$1; shift; perl -e "alarm 120; exec @ARGV" -- "$@" --exact > /tmp/o/$n.log 2>&1; echo $? > /tmp/o/$n.rc' _ {} "/tmp/$1.bin" $picked
  echo "MEASURE $1: runs $(ls /tmp/o/*.rc | wc -l) failed $(grep -Lx 0 /tmp/o/*.rc | wc -l) other-thread $(grep -la 'Detected activity on thread' /tmp/o/*.log | wc -l) pill $(grep -la 'the pill replaces the card' /tmp/o/*.log | wc -l) left-waiting $(grep -la 'updates still waiting' /tmp/o/*.log | wc -l)"
  grep -ah '\.\.\. FAILED' /tmp/o/*.log | sort | uniq -c | sort -rn | head -8 | cut -c1-200
  grep -ah 'Detected activity on thread' /tmp/o/*.log | grep -o 'thread Some("[^"]*")' | sort | uniq -c | head -6
  cd ../..
}
rc=0; measure fix 300 || rc=1
perl -0pi -e 's/        cx\.executor\(\)\.allow_parking\(\);\n        cx\.executor\(\)\.forbid_parking\(\);\n//' $H; git diff --stat -- $H | tail -1
measure without 300 || rc=1
git checkout -- $H
cargo clippy -p ardia-app --all-targets --no-deps --locked -- -D warnings 2>&1 | tail -5; c=$?
echo "RESULT build $rc clippy $c"; [ $rc = 0 ] && [ $c = 0 ]
