#!/bin/bash
set -u
git log -1 --format='source %H'
cargo test -p gpui_macos --lib 2>&1 | grep -E "test result|FAILED|panicked at|^error" | tail -8
cargo check -p gpui_macos --release --locked 2>&1 | grep -E "^error|Finished" | tail -3
scripts/gpui-checks.sh --touched clippy 2>&1 | grep -E "^(error|warning)|^ *--> |Finished" | head -16
cargo test --locked -p gpui_platform --test attached_macos --no-run 2>&1 | grep -E "^error|Finished" | tail -3
refused() {
  local dir; dir="$(mktemp -d)"
  out="$(ARDIA_FRAME_TAP="$dir" ARDIA_BACKGROUND=1 cargo test --locked -p gpui_platform --test attached_macos -- --refused-link 2>&1)"; rc=$?
  if [ "$rc" = 0 ]; then echo "$1: pass"; else echo "$1: FAIL ($rc)"; grep -A1 "panicked at" <<<"$out" | cut -c1-700 | head -4; fi
}
refused "refused link"
W=third_party/gpui/gpui_macos/src/window.rs
cp "$W" /tmp/w.rs
perl -0pi -e 's/\n\s*fetch_landing::arm_without_link\(&mut lock\);//g; s/if !drew \{\s*\}//g; s/if wants_more \{\s*\}//g' "$W"
echo "== arming removed: $(grep -c arm_without_link "$W") left"
refused "refused link, fallback reverted"
cp /tmp/w.rs "$W"
out="$(cargo test --locked -p gpui_platform --test attached_macos 2>&1)"; echo "default run exit $?"
grep -A1 "panicked at" <<<"$out" | cut -c1-400 | head -6
cores="$(sysctl -n hw.ncpu)"; pids=()
for _ in $(seq 1 "$cores"); do yes > /dev/null & pids+=("$!"); done
for i in 1 2; do
  out="$(cargo test --locked -p gpui_platform --test attached_macos -- --layout-cycle 2>&1)"; rc=$?
  if [ "$rc" = 0 ]; then echo "loaded layout-cycle $i: pass"; else echo "loaded layout-cycle $i: FAIL ($rc)"; grep -A1 "panicked at" <<<"$out" | cut -c1-600 | head -4; fi
done
kill "${pids[@]}" 2>/dev/null; wait 2>/dev/null
