set -uo pipefail
w=$HOME/pe; mkdir -p "$w/7" target/two
curl -fsSL -o "$w/7.tar.xz" "https://github.com/ardia-browser/ardia/releases/download/v0.2.53-nightly.7/Ardia-0.2.53-nightly.7-linux-x64.tar.xz" && echo "a7b8cd01dff340e34a0f59bfb66f17d758f73987ce1384246cdaa3fd87ec77e5  $w/7.tar.xz" | sha256sum -c && tar -xJf "$w/7.tar.xz" -C "$w/7" --strip-components=1 || exit 1
ubo=$(dirname "$(find "$w/7" -path '*ublock/manifest.json')"); chrome=$w/7/lib/ardia/ardia
sudo sysctl -qw kernel.apparmor_restrict_unprivileged_userns=0
for kind in eleven nine; do
  cp -a "$ubo" "$w/$kind"
  [ $kind = nine ] && node -e 'const fs=require("fs"),f=process.argv[1];const a=JSON.parse(fs.readFileSync(f));for(const k of ["helium-annoyances","helium-unbreak"])a[k].off=true;fs.writeFileSync(f,JSON.stringify(a,null,2))' "$w/$kind/assets/assets.json"
  ( node scripts/ubo/seed.mjs --chrome "$chrome" --blocker "$w/$kind" 2>&1 | sed "s/^/$kind: /"; node scripts/ubo/seed.mjs --check --blocker "$w/$kind" && echo "RESULT $kind check passed"; cp "$w/$kind/ardia-seed/storage.json" "target/two/$kind.json" )
done
cp "$ubo/ardia-seed/storage.json" target/two/shipped.json
cp "$w/eleven/js/s14e-serializer.js" target/two/
node scripts/ubo/seed.mjs --check --blocker "$ubo" && echo "RESULT shipped check passed"
cp "$w/nine/ardia-seed/storage.json" "$ubo/ardia-seed/storage.json"; node scripts/ubo/seed.mjs --check --blocker "$ubo" && echo "RESULT WRONG: the nine-list engine passes as today's" || echo "RESULT the nine-list engine is refused as today's"
ls -l target/two
