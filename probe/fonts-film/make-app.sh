#!/usr/bin/env bash
set -euo pipefail
commit=$1 engine_from=$2 bins_from=$3 out=$4
[[ "$out" == "$PWD/target/"?* && "$out" != *..* ]] || { echo "NO RESULT  the app folder has to be a full path inside $PWD/target" >&2; exit 3; }
[ ! -e "$out" ] || { echo "NO RESULT  $out already exists" >&2; exit 3; }
[[ "$commit" =~ ^[0-9a-f]{40}$ ]] || { echo "NO RESULT  $commit isn't a full commit id" >&2; exit 3; }
root=$PWD; work=$(mktemp -d); src=$work/src
quiet() { local log; log=$(mktemp "$work/log.XXXXXX"); "$@" > "$log" 2>&1 || { tail -60 "$log" >&2; echo "NO RESULT  making the app from $commit failed: $*" >&2; exit 3; }; }
stage() {
  local lib=$1 to=$2 log=$work/stage.log
  local args=(--cpu x64 --out "$engine" --app-lib "$lib" --content-blocker "$(tail -1 "$work/ubo.path")" --version "$version" --allow-host-glibc --fast --stage-only "$to")
  python3 "$src/scripts/linux/package.py" "${args[@]}" > "$log" 2>&1 && return
  tail -15 "$log"; echo "NOTE    trying again without the prepared filter lists"; rm -rf "${to:?}"
  python3 "$src/scripts/linux/package.py" "${args[@]}" --no-ubo-seed > "$log" 2>&1 || { tail -40 "$log" >&2; echo "NO RESULT  packaging $commit failed" >&2; exit 3; }
}
[ "$(sysctl -n kernel.apparmor_restrict_unprivileged_userns 2>/dev/null || echo 0)" = 0 ] || quiet sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
quiet git fetch --no-tags --depth 1 https://github.com/ardia-browser/ardia.git "$commit"
quiet git worktree add --force --detach "$src" "$commit"
version=$(sed -n 's/^ARDIA_VERSION=//p' "$src/version.env" | tr -d '\r' | awk 'NR == 1')
key=$("$src/engine/engine-key.sh" --platform linux)

if [ "$engine_from" = published ]; then
  engine=$("$src/packages/ardiacore/scripts/fetch-engine.sh" --arch linux-x86_64 2> "$work/engine.log") || { tail -20 "$work/engine.log" >&2; echo "NO RESULT  no published engine for $commit" >&2; exit 3; }
else
  if [ -n "${OTHER_ENGINE:-}" ]; then key=$(cat "$engine_from/engine-key"); [[ "$key" == "$OTHER_ENGINE"* ]] || { echo "NO RESULT  the engine's key is $key, not $OTHER_ENGINE" >&2; exit 3; }; fi
  [ "$(cat "$engine_from/engine-key")" = "$key" ] || { echo "NO RESULT  the engine's key $(cat "$engine_from/engine-key") isn't $commit's $key" >&2; exit 3; }
  (cd "$engine_from" && sha256sum -c --quiet ./*.sha256) || { echo "NO RESULT  the engine doesn't match its checksums" >&2; exit 3; }
  mkdir "$work/engine"; tar -xJf "$engine_from/ArdiaCore-${key:0:12}-linux-x64.tar.xz" -C "$work/engine"; engine=$work/engine/ardiacore-linux-x64
fi

(cd "$src" && scripts/linux/fetch-ubo.sh > "$work/ubo.path" 2> "$work/ubo.log") || { tail -20 "$work/ubo.log" >&2; echo "NO RESULT  uBlock Origin couldn't be prepared" >&2; exit 3; }
if [ "$bins_from" = build ]; then
  cc -shared -fPIC -Wl,--build-id=sha1 -x c -o "$work/trial.so" /dev/null; stage "$work/trial.so" "$work/trial"; rm -rf "${work:?}/trial"; echo "packaging works, now building the app $(date -u +%T)"
  lib=$(cd "$src" && FAST_CI=1 CARGO_INCREMENTAL=0 scripts/linux/build-gpui.sh app-lib --cpu x64 --profile ci-package --target-dir "$root/target" 2> "$work/build.log") || { tail -60 "$work/build.log" >&2; echo "NO RESULT  the app from $commit didn't build" >&2; exit 3; }
else
  (cd "$bins_from" && echo "$BINS_SHA256  linux-bins.tar.zst" | sha256sum -c --quiet) || { echo "NO RESULT  the ready-built app isn't the one that was saved" >&2; exit 3; }
  mkdir "$work/bins"; tar -I zstd -xf "$bins_from/linux-bins.tar.zst" -C "$work/bins"; lib=$work/bins/libardia_app_host.so
fi
stage "$lib" "$out"
echo "APP     $out: Ardia $version from ${commit:0:12}, engine ${key:0:12} ($([ "$engine_from" = published ] && echo published || echo "Engine CI artifact")), app $([ "$bins_from" = build ] && echo "built here" || echo "from CI")"
