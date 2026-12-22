#!/bin/bash
set -u
W="$RUNNER_TEMP/eq"; mkdir -p "$W"/{zip,as-shipped,re-signed,new-engine}; T="$HOME/Library/Logs/DiagnosticReports"
curl -fsSL --retry 3 -o "$W/zip/a.zip" "https://github.com/ardia-browser/ardia/releases/download/v0.2.53-nightly.5/Ardia-0.2.53-nightly.5.zip" || exit 9
ditto -x -k "$W/zip/a.zip" "$W/as-shipped" || exit 9
for c in re-signed new-engine; do cp -c -R "$W/as-shipped/Ardia.app" "$W/$c/" || exit 9; done
E="$AGENT_DOWNLOADS/51039079126/engine-dev-mac-arm64"; cat "$E/engine-key"; echo
(cd "$E" && shasum -a 256 -c ArdiaCore-cffdb9d86c57.tar.xz.sha256) || exit 9
bash early-quit/swap.sh "$W/re-signed/Ardia.app" || exit 9
bash early-quit/swap.sh "$W/new-engine/Ardia.app" "$E/ArdiaCore-cffdb9d86c57.tar.xz" || exit 9
sw_vers -productVersion; uname -m; sysctl -n hw.ncpu
for c in as-shipped re-signed new-engine; do
  touch "$W/mark"; WORK="$W/run" bash early-quit/early-quit.sh "$W/$c/Ardia.app" "$c" "$1" "$2"
  sleep 5; f=$(find "$T" -iname 'ardia*.ips' -newer "$W/mark" 2>/dev/null | sort); echo "crash reports: $(printf '%s' "$f" | grep -c .)"
  [ -n "$f" ] && python3 -I early-quit/stack.py "$(printf '%s\n' "$f" | head -1)"
  echo
done
exit 0
