ardia_mark_used() {
  local target=$1 top=$2 named=$3 marker=$1/.ardia-last-used real
  [[ -n "$(ls -A "$target" 2>/dev/null)" ]] || return 0
  real=$(cd "$target" 2>/dev/null && pwd -P) || return 0
  [[ -n "$named" || "$real" == "$(cd "$top" && pwd -P)"/* ]] || return 0
  rm -f "$marker" 2>/dev/null
  (set -C && : >"$marker") 2>/dev/null
  return 0
}

ardia_warm_seed() {
  local wrapper_forced=${RUSTC_WRAPPER+set} top target profile root lib
  [[ ${AC_LOCKED_WRAPPER_AUTO:-} == 1 ]] && wrapper_forced=""
  [[ ${ARDIA_WARM_SEED:-1} == 0 ]] && return 0
  command -v node >/dev/null 2>&1 || return 0
  top=$(git rev-parse --show-toplevel 2>/dev/null) || return 0
  lib="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
  if [[ -f "$top/pnpm-lock.yaml" ]] && { [[ ! -e "$top/node_modules" && ! -L "$top/node_modules" ]] || grep -qs '"state": "linking"' "$top/node_modules/.ardia-linked-deps.json"; }; then
    node "$lib/worktree-deps.mjs" --if-missing "$top" >&2 || true
  fi
  [[ -f "$top/Cargo.toml" ]] || return 0
  target=${1:-${CARGO_TARGET_DIR:-$top/target}}
  profile=${ARDIA_WARM_PROFILE:-test}
  root=${ARDIA_WARM_ROOT:-$HOME/ardia/target/warm-main}
  if [[ -f "$root/$profile/.warm-main.json" ]] && [[ ! -e "$target" || -z "$(ls -A "$target" 2>/dev/null)" ]]; then
    node "$lib/../agent/warm-main" --seed "$target" --profile "$profile" --worktree "$top" --quiet || true
  fi
  if [[ -z "$wrapper_forced" && -f "$target/.warm-main.json" ]]; then
    export RUSTC_WRAPPER=""
    unset AC_LOCKED_WRAPPER_AUTO
  fi
  return 0
}

ardia_warm_prepare() {
  local top target
  ardia_warm_seed "$@"
  top=$(git rev-parse --show-toplevel 2>/dev/null)
  target=${1:-${CARGO_TARGET_DIR:-${top:+$top/target}}}
  [[ -n "$target" ]] && ardia_mark_used "$target" "$top" "${1:-${CARGO_TARGET_DIR:-}}"
  return 0
}
