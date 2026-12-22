set -u
out=target/occlusion; mkdir -p "$out"; here=$PWD
( cd "$out" && swiftc -O "$here/occlusion-tmp/probe.swift" -o probe > swiftc.log 2>&1 && ./probe > probe.log 2>&1; DYLD_INSERT_LIBRARIES=$(find "$(xcode-select -p)" -name libMainThreadChecker.dylib -path '*MacOSX*' 2>/dev/null | head -1) ./probe --thread-check > thread-check.log 2>&1; echo "probe exit $?" > probe.exit ) &
probe=$!
flags=(--locked -p gpui_platform --features gpui_macos/runtime_shaders,gpui_platform/runtime_shaders)
step() { local name=$1; shift; "$@" > "$out/$name.log" 2>&1; echo "$name exit $?" | tee -a "$out/summary.txt"; }
step build cargo test "${flags[@]}" --test attached_macos --no-run
wait $probe
step with-fix cargo test "${flags[@]}" --test attached_macos -- --wrongly-hidden
step whole-harness cargo test "${flags[@]}" --test attached_macos
step unit cargo test --locked -p gpui_macos --features runtime_shaders,gpui/test-support --lib seen_on_screen
step clippy cargo clippy --locked -p gpui_macos -p gpui_platform --features gpui_macos/runtime_shaders,gpui_platform/runtime_shaders --all-targets -- -D warnings
python3 - <<'PY'
import re
p="third_party/gpui/gpui_macos/src/window.rs"
s=open(p).read()
a="self.system_says_visible() || self.seen_on_screen.trusted()"
assert s.count(a)==1
open(p,"w").write(s.replace(a,"self.system_says_visible()"))
PY
step without-fix cargo test "${flags[@]}" --test attached_macos -- --wrongly-hidden
git checkout -q -- third_party/gpui/gpui_macos/src/window.rs 2>/dev/null
cat "$out/summary.txt" "$out/probe.exit"; grep LOOKUP "$out/probe.log"; echo THREAD CHECK; head -30 "$out/thread-check.log"; sed -n '/LONGEST/,$p' "$out/probe.log"; grep -h "panicked" -A4 "$out"/*.log | head -40
exit 0
