#!/bin/bash
set -uo pipefail
usage="usage: f6-screens-both.sh NEW_FRAMEWORK [VERSION]   (runs on the test Mac, from a folder holding scripts/ and tools/)"
new="${1:?$usage}"
version="${2:-0.2.53-nightly.5}"
[ "$new" = none ] || [ -f "$new/Chromium Framework" ] || [ -L "$new/Chromium Framework" ] || { echo "no framework at $new"; exit 64; }
. scripts/lib/launchservices.sh
marker=$(mktemp "$HOME/.f6m-XXXXXX")
work=$(mktemp -d "$HOME/.f6a-XXXXXX")
clean() {
  hdiutil detach -quiet "$work/mount" 2>/dev/null
  ardia_ls_forget "$work"
  rm -rf "${work:?}/copy"
  rm -f "$work/app.dmg"
  rmdir "$work/mount" "$work"
  echo "== left behind"
  pgrep -fl "$work" || echo "no process"
  find "$HOME" -maxdepth 1 -name '.f6[sa]-*' | grep . || echo "no data or app folder"
  find "$(getconf DARWIN_USER_TEMP_DIR)" -maxdepth 1 -name '*ardia.browser.*' -newer "$marker" 2>/dev/null | grep . || echo "no temporary folder"
  rm -f "$marker"
}
trap clean EXIT
echo "== $(sw_vers -productVersion), $(sysctl -n hw.model), $(($(sysctl -n hw.memsize) / 1073741824)) GB, load $(sysctl -n vm.loadavg)"
curl -fsSL -o "$work/app.dmg" "https://github.com/ardia-browser/ardia/releases/download/v$version/Ardia-$version.dmg" || exit 1
mkdir "$work/mount" "$work/copy"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$work/mount" "$work/app.dmg" || exit 1
app="$work/copy/Ardia.app"
ditto "$work/mount/Ardia.app" "$app"
hdiutil detach -quiet "$work/mount"
codesign --force --sign - --entitlements crates/ardia-app/resources/Ardia.entitlements "$app" 2>&1 | tail -1
status=0
if [ "$new" = none ]; then
  node tools/f6-screens.mjs "$app"
  exit
fi
for turn in 1 2; do
  echo "== before, turn $turn, load $(sysctl -n vm.loadavg)"
  node tools/f6-screens.mjs "$app" || status=1
  echo "== after, turn $turn, load $(sysctl -n vm.loadavg)"
  node tools/f6-screens.mjs "$app" "$new" || status=1
done
exit "$status"
