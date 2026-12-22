#!/bin/bash
set -uo pipefail
out="$PWD/target/f6-film"
mkdir -p "$out"
tests() {
  cargo test --locked -p ardia-ui --lib native_popovers 2>&1 | grep -E "^error|^test |panicked|test result" | cut -c1-240
}
echo "::: the new engine"
new=none
packed=$(find "${AGENT_DOWNLOADS:-/nonexistent}/51031002188" -name '*.tar.xz' 2>/dev/null | grep -vE -- '-(symbols|source)\.' | head -1)
if [ -n "$packed" ]; then
  engine=$(mktemp -d)
  (cd "$(dirname "$packed")" && cat ./*.sha256 SHA256SUMS 2>/dev/null | grep -F "$(basename "$packed")" | shasum -a 256 -c) && tar -xJf "$packed" -C "$engine"
  new=$(find "$engine" -name 'Chromium Framework.framework' -type d -prune | head -1)
fi
echo "new engine: ${new:=none}"
echo "::: virtual display, nightly.5 with the old and the new engine"
tools/f6-display-both.sh "$new" visible "$out/display"
echo "display exit=$?"
echo "::: screenshots, nightly.5 with the old and the new engine"
tools/f6-screens-both.sh "$new"
echo "screenshots exit=$?"
echo "::: tests with the fixes"
cargo test --locked -p ardia-ui --lib native_popovers > "$out/ui.txt" 2>&1; echo "ui exit=$?"
grep -E "^error|^test |panicked|test result" "$out/ui.txt" | cut -c1-240; grep -A12 "^error" "$out/ui.txt" | head -60
cargo test --locked -p ardia-app --lib system_probe:: > "$out/app.txt" 2>&1; echo "app exit=$?"
grep -E "login_changes|panicked|test result" "$out/app.txt" | cut -c1-240; grep -A12 "^error" "$out/app.txt" | head -60
cargo test --locked -p ardia-app --test macos_harnesses -- native_popover_size > "$out/harness.txt" 2>&1; echo "harness exit=$?"
tail -n 4 "$out/harness.txt"
echo "::: app"
scripts/build-gpui-macos.sh --release --brand release > "$out/build.txt" 2>&1; echo "build exit=$?"
tail -n 5 "$out/build.txt"
app=$(find target -maxdepth 4 -name "Ardia.app" -type d | head -1)
echo "built: $app"
echo "::: film"
command -v ffmpeg || HOMEBREW_NO_AUTO_UPDATE=1 brew install -q ffmpeg > /dev/null 2>&1
work=$(mktemp -d)
version=0.2.53-nightly.5
curl -fsSL -o "$work/app.dmg" "https://github.com/ardia-browser/ardia/releases/download/v$version/Ardia-$version.dmg"
mkdir "$work/mount" "$work/before" "$work/after"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$work/mount" "$work/app.dmg"
ditto "$work/mount/Ardia.app" "$work/before/Ardia.app"
hdiutil detach -quiet "$work/mount"
[ -n "$app" ] && ditto "$app" "$work/after/Ardia.app"
clang -dynamiclib -Wall -o "$work/slow.dylib" tools/f6-slow-load.c
export F6_SLOW_LIBRARY="$work/slow.dylib"
for side in before after; do
  [ -d "$work/$side/Ardia.app" ] && codesign --force --sign - --entitlements crates/ardia-app/resources/Ardia.entitlements "$work/$side/Ardia.app"
done
for side in before after; do
  [ -d "$work/$side/Ardia.app" ] && perl -e 'alarm 420; exec @ARGV' node tools/f6-film.mjs "$side" "$work/$side/Ardia.app" "$out"
done
for name in downloads-normal downloads-slow site-normal site-slow login; do
  [ -f "$out/before-$name.mov" ] && [ -f "$out/after-$name.mov" ] && ffmpeg -loglevel error -y -i "$out/before-$name.mov" -i "$out/after-$name.mov" \
    -filter_complex "[0:v]fps=60,scale=960:-2[a];[1:v]fps=60,scale=960:-2[b];[a][b]hstack" -an -pix_fmt yuv420p "$out/$name.mp4"
done
ls -l "$out"
echo "::: the UI tests with parts of the fix taken out"
ui=crates/ardia-ui/src/native_popover.rs
cp "$ui" "$work/kept.rs"
sed -i '' -e 's/(enabled && self.waits/(!enabled \&\& self.waits/' -e 's/waiting.generation == generation/waiting.generation >= generation/' "$ui"
git diff --stat -- "$ui"; echo "no click-away, older waits count:"; tests
cp "$work/kept.rs" "$ui"
sed -i '' -e 's/state.built_in.is_none() && c.host/c.host/' -e 's/if host.prepare_native_popovers() || !host.native_popovers()/if false/' "$ui"
git diff --stat -- "$ui"; echo "built-in panel swapped while open, nobody checks the load:"; tests
cp "$work/kept.rs" "$ui"
echo "::: the password prompt's Rust on a Mac"
git apply tools/f6-password.patch && cargo test --locked -p ardia-app --lib webkit::logins > "$out/password.txt" 2>&1; echo "password exit=$?"
grep -E "^error|^test |test result" "$out/password.txt" | cut -c1-240
rm -rf "$work"
exit 0
