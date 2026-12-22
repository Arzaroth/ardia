#!/bin/bash
set -euo pipefail
usage="usage: f6-screens-send.sh HOST NEW_FRAMEWORK"
host="${1:?$usage}"
new="${2:?$usage}"
cd "$(git rev-parse --show-toplevel)"
folder=$(ssh -o BatchMode=yes "$host" 'mktemp -d "$HOME/.f6r-XXXXXX"')
case "$folder" in */.f6r-*) ;; *) echo "unexpected folder: $folder"; exit 1 ;; esac
trap 'ssh -o BatchMode=yes "$host" "rm -rf \"$folder\" && echo removed $folder"' EXIT
git archive HEAD scripts tools crates/ardia-app/resources/Ardia.entitlements | ssh -o BatchMode=yes "$host" "tar -x -C \"$folder\""
rsync -a "$new" "$host:$folder/new/"
ssh -o BatchMode=yes "$host" "cd \"$folder\" && PATH=/opt/homebrew/bin:/usr/local/bin:\$PATH tools/f6-screens-both.sh \"$folder/new/$(basename "$new")\""
