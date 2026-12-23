set -u
export GPUI_CHECKS_HERE=1
features=()
xcrun metal --version >/dev/null 2>&1 || features=(--features gpui_macos/runtime_shaders,gpui_platform/runtime_shaders)
start=$SECONDS
cargo test --locked -p gpui_platform ${features[@]+"${features[@]}"} --test attached_macos --no-run 2>&1 | tail -5 | tee build.log
bin=$(sed -n 's/.*Executable.*(\(.*\)).*/\1/p' build.log)
[ -x "$bin" ] || { echo "NO BINARY"; exit 1; }
echo "BUILT in $((SECONDS-start))s"
sysctl -n hw.ncpu
mkdir -p logs
one() {
  local name=$1; shift
  local t=$SECONDS
  env "$@" "$bin" --material-onset >"logs/$name.log" 2>&1
  echo "RUN $name exit=$? $((SECONDS-t))s $(grep -c 'CANCEL motion' "logs/$name.log") cancels $(grep -m1 'panicked at' "logs/$name.log" | sed 's/.*tests.//')"
}
for i in 1 2 3 4; do one main-idle-$i A=1; one fix-idle-$i FIX14375=1; done
pids=()
for _ in $(seq "$(sysctl -n hw.ncpu)"); do yes >/dev/null & pids+=($!); done
for i in 1 2 3 4 5 6 7 8; do one main-loaded-$i A=1; one fix-loaded-$i FIX14375=1; done
kill "${pids[@]}"
for kind in main fix; do
  shown=0
  for log in $(grep -l 'panicked at' logs/$kind-*.log); do
    [ $shown -lt 3 ] || break
    shown=$((shown+1)); echo "=== $log"; uniq -c "$log" | tail -60 | cut -c1-420
  done
done
echo "=== a passing run"; pass=$(grep -L 'panicked at' logs/*.log | head -1); [ -n "$pass" ] && uniq -c "$pass" | cut -c1-300 | head -90
exit 0
