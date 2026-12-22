#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
sudo apt-get update -qq
sudo apt-get install -y -qq --no-install-recommends xvfb openbox xdotool x11-utils imagemagick >/dev/null
mkdir -p "$RUNNER_TEMP/app" "$here/out"
curl -sfL -o "$RUNNER_TEMP/ardia.tar.xz" "https://github.com/ardia-browser/ardia/releases/download/v0.2.53-nightly.5/Ardia-0.2.53-nightly.5-linux-x64.tar.xz"
echo "$1  $RUNNER_TEMP/ardia.tar.xz" | sha256sum -c -
tar -xJf "$RUNNER_TEMP/ardia.tar.xz" -C "$RUNNER_TEMP/app"
root=$(dirname "$(dirname "$(find "$RUNNER_TEMP/app" -path '*/bin/ardia' | head -1)")")
export DISPLAY=:97
Xvfb :97 -screen 0 1280x900x24 -nolisten tcp &
sleep 2
openbox &
sleep 2
result=0
timeout 1500 python3 -I "$here/run.py" "$root" "$here/out" || result=$?
tar -C "$here" -czf "$here/keys-linux.tgz" out
ls "$here/out" | wc -l
echo "keys-linux result $result"
