set -uo pipefail
w=$HOME/pe; mkdir -p "$w" target/hold-$1
get() { mkdir -p "$w/$1"; curl -fsSL -o "$w/$1.tar.xz" "https://github.com/ardia-browser/ardia/releases/download/v$2/Ardia-$2-linux-x64.tar.xz" && echo "$3  $w/$1.tar.xz" | sha256sum -c && tar -xJf "$w/$1.tar.xz" -C "$w/$1" --strip-components=1; }
sudo apt-get install -y -q xvfb x11-utils xauth at-spi2-core dbus-bin mesa-vulkan-drivers > /dev/null 2>&1 & a=$!
get 52 0.2.52 e0cd7236df2c0fb97c758a1a8fb88cbef0be6418cd801cb9b13492346a9b4414 & b=$!
get 7 0.2.53-nightly.7 a7b8cd01dff340e34a0f59bfb66f17d758f73987ce1384246cdaa3fd87ec77e5
case $1 in b|old|older|gap*|whyold|draw*|turn*|slow*) true;; *) false;; esac && get 51 0.2.51 fa6aefa51ff6bab3ed9955c96435d95367622e8c0c9746675f9e15fbf7658a48
[ "$1" = why ] && get 5 0.2.53-nightly.5 d2c8eefbc9131598909d1318bd2109e6b4a82da1e8ddb9c327402af12863b66c
wait $a $b
echo "127.0.0.1 ib.adnxs.com own.example.com late.example.com extra.example.com plain.example.com off.example.com redir.example.com" | sudo tee -a /etc/hosts > /dev/null
mkdir -p "$HOME/hk"; cc -O2 -o "$HOME/hk/slow" hold-kit/slow.c
cp -a "$w/7" "$w/engine"
if [ "$1" = fresh ] || [ "$1" = older ]; then
  for kind in engine2 kept own; do cp -a "$w/7" "$w/$kind"; done
  js() { dirname "$(find "$w/$1" -path '*ublock/js/start.js')"; }
  node hold-kit/keep.mjs "$(js kept)" || exit 1
  node hold-kit/engine2.mjs "$(js engine2)" || exit 1
  node hold-kit/own.mjs "$(js own)" || exit 1
  ubo=$(dirname "$(js engine2)"); sudo sysctl -qw kernel.apparmor_restrict_unprivileged_userns=0
  cp -a "$(dirname "$(js 7)")" "$w/nine"
  node -e 'const fs=require("fs"),f=process.argv[1];const a=JSON.parse(fs.readFileSync(f));for(const k of ["helium-annoyances","helium-unbreak"])a[k].off=true;fs.writeFileSync(f,JSON.stringify(a,null,2))' "$w/nine/assets/assets.json"
  node scripts/ubo/seed.mjs --chrome "$w/7/lib/ardia/ardia" --blocker "$w/nine" 2>&1 | tail -1
  node hold-kit/engines.mjs "$ubo/js/s14e-serializer.js" "$ubo/ardia-seed" "$ubo/ardia-seed/storage.json" "$w/nine/ardia-seed/storage.json" || exit 1
fi
{ [ "$1" = why ] || [ "$1" = whyold ]; } && cp -a "$w/7" "$w/why" && { node hold-kit/why.mjs "$(dirname "$(find "$w/why" -path '*ublock/js/start.js')")" || exit 1; }
node hold-kit/engine.mjs "$(dirname "$(find "$w/engine" -path '*ublock/js/start.js')")" || exit 1
case $1 in whyold|fits|early|swapkills1|swapkills2|cost) for kind in own2 own2fast; do cp -a "$w/7" "$w/$kind"; node hold-kit/own2.mjs "$(dirname "$(find "$w/$kind" -path '*ublock/js/start.js')")" "$([ $kind = own2fast ] && echo 3000 || echo 30000)" || exit 1; done; node hold-kit/engine-trial.mjs "$w" "target/hold-$1" "$1"; exit 0;; esac
case $1 in turn*|twofix*|slow*) lib=$(find "$AGENT_DOWNLOADS" -name artifact.tgz | head -1); mkdir -p "$w/lib"; tar -xzf "$lib" -C "$w/lib"; (cd "$(dirname "$(find "$w/lib" -name SHA256SUMS | head -1)")" && sha256sum -c SHA256SUMS) || exit 1; cp -a "$w/7" "$w/fix"; cp "$(find "$w/lib" -name libardia_app.so | head -1)" "$w/fix/lib/ardia/libardia_app.so";; esac
case $1 in slow*) for kind in steps keptsteps; do cp -a "$w/fix" "$w/$kind"; js=$(dirname "$(find "$w/$kind" -path '*ublock/js/start.js')"); [ $kind = steps ] || node hold-kit/keep.mjs "$js" || exit 1; node hold-kit/steps.mjs "$js" || exit 1; done;; esac
case $1 in gap*|two*|draw*|turn*|slow*) nproc; lscpu | grep "Model name"; node hold-kit/engine-trial.mjs "$w" "target/hold-$1" "$1"; exit 0;; esac
if [ "$1" = quit ] || [ "$1" = usedtime ] || [ "$1" = old ] || [ "$1" = why ] || [ "$1" = fresh ] || [ "$1" = older ]; then node hold-kit/engine-trial.mjs "$w" "target/hold-$1" "$1"; exit 0; fi
if [ "$1" = a ]; then
  node hold-kit/engine-trial.mjs "$w" target/hold-a time
  me=$(id -un); node=$(command -v node)
  sudo unshare -n bash -c "ip link set lo up; cd '$PWD' && sudo -u $me --preserve-env=HOME,PATH env HOME='$HOME' PATH='$PATH' '$node' hold-kit/engine-trial.mjs '$w' target/hold-a offline"
else
  node hold-kit/engine-trial.mjs "$w" target/hold-b changes
  node hold-kit/engine-trial.mjs "$w" target/hold-b used
  node hold-kit/engine-trial.mjs "$w" target/hold-b kills
fi
