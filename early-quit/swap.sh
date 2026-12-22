#!/bin/bash
set -eu
APP=$1; ENGINE=${2:-}; F="$APP/Contents/Frameworks/Chromium Framework.framework"
ENT=$(mktemp -d); codesign -d --entitlements - --xml "$APP" > "$ENT/app.plist" 2>/dev/null
for h in "$F"/Versions/Current/Helpers/*.app; do codesign -d --entitlements - --xml "$h" > "$ENT/$(basename "$h").plist" 2>/dev/null || true; done
if [ -n "$ENGINE" ]; then rm -rf "$F"; tar xf "$ENGINE" -C "$APP/Contents/Frameworks"; fi
rm -f "$APP/Contents/embedded.provisionprofile"
python3 -I - "$ENT" <<'P'
import pathlib, plistlib, sys
keep = ("com.apple.security.cs.", "com.apple.security.device.", "com.apple.security.personal-information.")
for path in pathlib.Path(sys.argv[1]).glob("*.plist"):
    try: have = plistlib.loads(path.read_bytes())
    except Exception: have = {}
    have = {k: v for k, v in have.items() if k.startswith(keep)}
    have["com.apple.security.cs.disable-library-validation"] = True
    path.write_bytes(plistlib.dumps(have))
P
for h in "$F"/Versions/Current/Helpers/*; do
  e="$ENT/$(basename "$h").plist"; [ -f "$e" ] && codesign --force --sign - --options runtime --entitlements "$e" "$h" || codesign --force --sign - --options runtime "$h"
done 2>/dev/null
codesign --force --sign - "$F" 2>/dev/null
codesign --force --sign - --options runtime --entitlements "$ENT/app.plist" "$APP" 2>/dev/null
codesign --verify --strict "$APP" && echo "signed for this test: $(basename "$(dirname "$APP")")"
