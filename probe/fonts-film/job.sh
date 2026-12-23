#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); repo=$PWD; out=$PWD/target/font-film; apps=$PWD/target/font-apps; work=$(mktemp -d); delay=5 version=0.2.53-nightly.5
: "${BEFORE:?}" "${FIX:?}"; mkdir -p "$out" "$apps"
echo "machine $(nproc) cores, started $(date -u +%T)"
no() { echo "FONT FILM FAILED: $*"; exit 3; }
trap 'echo "FONT FILM FAILED: line $LINENO stopped the job"' ERR
quiet() { local log; log=$(mktemp "$work/log.XXXXXX"); "$@" > "$log" 2>&1 || { tail -40 "$log"; no "$*"; }; }
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1
quiet sudo apt-get update -qq
quiet sudo -E apt-get install -y -qq --no-install-recommends ffmpeg xdotool dmsetup xvfb dbus gnome-keyring libsecret-1-0 libvulkan1 mesa-vulkan-drivers libgl1-mesa-dri libegl1 adwaita-icon-theme fontconfig fonts-dejavu-core \
  fonts-noto-core fonts-noto-extra fonts-noto-ui-core fonts-noto-ui-extra fonts-noto-cjk fonts-noto-cjk-extra fonts-noto-color-emoji fonts-noto-mono \
  libnss3 libnspr4 libatk1.0-0t64 libatk-bridge2.0-0t64 libatspi2.0-0t64 libcups2t64 libxtst6 libxkbcommon0 libxkbcommon-x11-0 libxcb-xkb1 libxcb-xinput0 libxinerama1 libxcursor1 libgbm1 libasound2t64 libgtk-3-0t64
node --test "$here/film.test.mjs" > "$work/tests.log" 2>&1 || { tail -60 "$work/tests.log"; no "the script's own tests"; }
node "$here/film.mjs" captions "$out/check" || no "the captions"

[ "$(sysctl -n kernel.apparmor_restrict_unprivileged_userns 2>/dev/null || echo 0)" = 0 ] || quiet sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
sudo modprobe dm-delay 2>/dev/null || { quiet sudo -E apt-get install -y -qq "linux-modules-extra-$(uname -r)"; quiet sudo modprobe dm-delay; }
size=$(du -sm /usr/share/fonts | cut -f1); truncate -s "$((size * 13 / 10 + 200))M" "$work/fonts.img"
loop=$(sudo losetup --find --show "$work/fonts.img"); sectors=$(sudo blockdev --getsz "$loop")
quiet sudo dmsetup create slowfonts --table "0 $sectors delay $loop 0 0"
quiet sudo mkfs.ext4 -q -N 60000 /dev/mapper/slowfonts
sudo mkdir -p "$work/new"; sudo mount -o noatime /dev/mapper/slowfonts "$work/new"; sudo rmdir "${work:?}/new/lost+found"; sudo cp -a /usr/share/fonts/. "$work/new/"; sudo umount "$work/new"
sudo mount -o noatime /dev/mapper/slowfonts /usr/share/fonts
quiet sudo fc-cache -f
setDelay() { sudo dmsetup suspend slowfonts; sudo dmsetup reload slowfonts --table "0 $sectors delay $loop 0 $1"; sudo dmsetup resume slowfonts; }
probe=$(find /usr/share/fonts -name 'NotoSans-Regular.ttf' | awk 'NR == 1')
slowed() {
  sudo python3 -I - "$probe" <<'PY' || no "the font disk isn't slowed down as the film says"
import mmap, os, statistics, sys, time
file = os.open(sys.argv[1], os.O_RDONLY); took = []
for _ in range(5):
    os.posix_fadvise(file, 0, 0, os.POSIX_FADV_DONTNEED)
    with mmap.mmap(file, 0, prot=mmap.PROT_READ) as view:
        start = time.monotonic(); view[0]; took.append((time.monotonic() - start) * 1000)
middle = statistics.median(took)
print(f"one read from the font disk takes {middle:.1f} ms"); sys.exit(0 if 4 <= middle < 9 else 3)
PY
}
mkdir -m 700 "$work/run"; mkdir "$work/share" "$work/nightly"
film() { XDG_DATA_HOME="$work/share" XDG_RUNTIME_DIR="$work/run" scripts/linux/keyring-session node "$here/film.mjs" "$@"; }

(cd "$work" && url=https://github.com/ardia-browser/ardia/releases/download/v$version file=Ardia-$version-linux-x64.tar.xz && curl -fsSL --retry 3 -O "$url/$file" && curl -fsSL --retry 3 -O "$url/$file.sha256" \
  && [ "$(cut -d' ' -f1 "$file.sha256")" = "$(sha256sum "$file" | cut -d' ' -f1)" ] && tar -xJf "$file" -C nightly) || no "$version couldn't be fetched for the rehearsal"
setDelay "$delay"; slowed; echo "set up $(date -u +%T)"
film rehearsal "$out/rehearsal" "$repo" "$delay" "$work/nightly/ardia" || no "the rehearsal, so nothing was built"
echo "rehearsal done $(date -u +%T)"; setDelay 0
for one in "main $BEFORE" "fix $FIX"; do
  read -r name commit <<< "$one"
  bash "$here/make-app.sh" "$commit" published build "$apps/$name" > "$work/$name.log" 2>&1 || { tail -80 "$work/$name.log"; no "$name couldn't be built"; }
  tail -1 "$work/$name.log"; echo "$name built $(date -u +%T)"
done
setDelay "$delay"; slowed
film film "$out" "$repo" "$delay" "$apps/main" "$apps/fix" || no "the film"
(cd "$out" && sha256sum ./*.mp4 ./*.mkv > clips.sha256); ls -la "$out"
echo "FONT FILM passed, finished $(date -u +%T)"
