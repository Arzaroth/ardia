#!/bin/bash
set -uo pipefail
usage="usage: f6-display-both.sh NEW_FRAMEWORK|none visible|hidden OUT [ROUNDS] [VERSION]"
new="${1:?$usage}" seen="${2:?$usage}" out="${3:?$usage}" rounds="${4:-20}" version="${5:-0.2.53-nightly.5}"
mkdir -p "$out"
. scripts/lib/launchservices.sh
work=$(mktemp -d "$HOME/.f6a-XXXXXX")
screens() { printf 'list\n' | "$work/display" 2>/dev/null; }
clean() {
  if [ -x "$work/display" ]; then
    for one in $(pgrep -f "^$work/display"); do kill "$one"; done
    now=""
    for _ in $(seq 1 20); do now=$(screens); [ "$now" = "$first" ] && break; sleep 0.5; done
    echo "== screens before: $first"
    echo "== screens after:  $now"
    if [ "$now" = "$first" ]; then echo "== same screens"; else echo "== WRONG: the screens changed"; fi
  fi
  if [ -f "$out/macos-asked" ]; then
    echo "== macOS asked for something, from its own log:"
    log show --last 10m --style compact --predicate 'subsystem == "com.apple.TCC" AND eventMessage CONTAINS "Ardia"' 2>/dev/null | grep -iE "prompt|request|service" | tail -8
  fi
  hdiutil detach -quiet "$work/mount" 2>/dev/null
  ardia_ls_forget "$work"
  rm -rf "${work:?}/copy"
  rm -f "$work/app.dmg" "$work/display" "$work/watch.dylib"
  rmdir "$work/mount" "$work"
  echo "== left behind"
  pgrep -fl "$work" || echo "no process"
  find "$HOME" -maxdepth 1 -name '.f6[da]-*' | grep . || echo "no data or app folder"
}
first=""
trap clean EXIT
trap 'exit 130' INT TERM HUP
echo "== $(sw_vers -productVersion), $(sysctl -n hw.model), load $(sysctl -n vm.loadavg)"
clang++ -std=c++20 -fobjc-arc -O1 -Wall -o "$work/display" tools/f6-display.mm -framework AppKit || exit 1
clang++ -std=c++20 -fobjc-arc -O1 -Wall -dynamiclib -o "$work/watch.dylib" tools/f6-display-watch.mm -framework AppKit -framework CoreVideo -framework QuartzCore || exit 1
first=$(screens)
if [ "$rounds" != 0 ]; then
echo "== can this Mac make a virtual display?"
printf 'check\nlist\nattach 7 1920 1080 0\nlist\nremove\nlist\n' | "$work/display"
fi
curl -fsSL -o "$work/app.dmg" "https://github.com/ardia-browser/ardia/releases/download/v$version/Ardia-$version.dmg" || exit 1
mkdir "$work/mount" "$work/copy"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$work/mount" "$work/app.dmg" || exit 1
app="$work/copy/Ardia.app"
ditto "$work/mount/Ardia.app" "$app"
hdiutil detach -quiet "$work/mount"
codesign --force --sign - --entitlements crates/ardia-app/resources/Ardia.entitlements "$app" 2>&1 | tail -1
status=0
node tools/f6-display.mjs before "$app" "$work/display" "$work/watch.dylib" "$rounds" "$seen" "$out" || status=1
[ "$new" = none ] || [ -f "$out/macos-asked" ] || node tools/f6-display.mjs after "$app" "$work/display" "$work/watch.dylib" "$rounds" "$seen" "$out" "$new" || status=1
exit "$status"
