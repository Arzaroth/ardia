#!/usr/bin/env bash
# Runs apps/sync-relay's tests twice: with the in-memory store, then on a throwaway PostgreSQL.
#
#   scripts/ci/sync-relay-tests.sh
#   scripts/ci/sync-relay-tests.sh -h
#
# PostgreSQL listens only on a socket in a temporary directory, which is removed afterwards. Its programs come from
# ARDIA_PG_BIN, PATH or the newest /usr/lib/postgresql/<version>/bin, and a machine without them fails the run.
set -euo pipefail
case "${1:-}" in -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;; esac

root=$(cd "$(dirname "$0")/../.." && pwd)
bin=${ARDIA_PG_BIN:-}
if [ -z "$bin" ] && command -v initdb >/dev/null; then bin=$(dirname "$(command -v initdb)"); fi
if [ -z "$bin" ]; then
  bin=$(printf '%s\n' /usr/lib/postgresql/*/bin | sort -V | awk 'END { print }')
fi
if [ ! -x "$bin/initdb" ] || [ ! -x "$bin/pg_ctl" ]; then
  echo "::error::sync-relay-tests: no PostgreSQL server programs; install postgresql or set ARDIA_PG_BIN" >&2
  exit 1
fi

cd "$root/apps/sync-relay"
cargo test --locked

dir=$(mktemp -d /tmp/ardia-relay-pg.XXXXXX)
stop() {
  "$bin/pg_ctl" -D "$dir/data" -m immediate -w stop >/dev/null 2>&1 || true
  rm -rf "$dir"
}
trap stop EXIT
"$bin/initdb" -D "$dir/data" -A trust --no-sync >/dev/null
if ! "$bin/pg_ctl" -D "$dir/data" -l "$dir/log" -w -o "-k $dir -c listen_addresses='' -c fsync=off" start >/dev/null; then
  cat "$dir/log" >&2
  exit 1
fi
ARDIA_RELAY_TEST_PG_SOCKET=$dir cargo test --locked --test store_invariants --test chain_deletion
