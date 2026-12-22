#!/bin/bash
set -euo pipefail
usage="usage: f6-slot.sh HOST NEW_FRAMEWORK visible|hidden OUT"
host="${1:?$usage}"
new="${2:?$usage}"
seen="${3:?$usage}"
out="${4:?$usage}"
mkdir -p "$out"
cd "$(git rev-parse --show-toplevel)"
folder=$(ssh -o BatchMode=yes "$host" 'mktemp -d "$HOME/.f6r-XXXXXX"')
case "$folder" in */.f6r-*) ;; *) echo "unexpected folder: $folder"; exit 1 ;; esac
trap 'ssh -o BatchMode=yes "$host" "rm -rf \"$folder\" && echo removed $folder"' EXIT
git archive HEAD scripts tools crates/ardia-app/resources/Ardia.entitlements | ssh -o BatchMode=yes "$host" "tar -x -C \"$folder\""
rsync -a "$new" "$host:$folder/new/"
status=0
there="$folder/new/$(basename "$new")"
run() { ssh -o BatchMode=yes "$host" "cd \"$folder\" && PATH=/opt/homebrew/bin:/usr/local/bin:\$PATH $1" 2>&1 | tee "$out/$2.txt"; return "${PIPESTATUS[0]}"; }
run "tools/f6-screens-both.sh \"$there\"" screenshots || status=1
run "scripts/agent/locked pointer --wait 300 -- tools/f6-display-both.sh \"$there\" $seen \"$folder/display\"" display || status=1
rsync -a "$host:$folder/display/" "$out/display/" || true
exit "$status"
