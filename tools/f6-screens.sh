#!/bin/bash
set -uo pipefail
version=0.2.53-nightly.5
. scripts/lib/launchservices.sh
work=$(mktemp -d "$HOME/.f6a-XXXXXX")
trap 'ardia_ls_forget "$work"; hdiutil detach -quiet "$work/mount" 2>/dev/null; rm -rf "$work/copy" "$work/app.dmg"; rmdir "$work/mount" "$work"' EXIT
curl -fsSL -o "$work/app.dmg" "https://github.com/ardia-browser/ardia/releases/download/v$version/Ardia-$version.dmg" || exit 1
mkdir "$work/mount" "$work/copy"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$work/mount" "$work/app.dmg" || exit 1
ditto "$work/mount/Ardia.app" "$work/copy/Ardia.app"
hdiutil detach -quiet "$work/mount"
sw_vers -productVersion
sysctl -n hw.memsize hw.ncpu
for turn in 1 2; do node tools/f6-screens.mjs "$work/copy/Ardia.app"; done
