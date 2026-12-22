set -uo pipefail
w=$HOME/pe; mkdir -p "$w" target/hold-mac
get() { curl -fsSL -o "$w/$1.zip" "https://github.com/ardia-browser/ardia/releases/download/v$2/Ardia-$2.zip" && echo "$3  $w/$1.zip" | shasum -a 256 -c && mkdir -p "$w/$1" && ditto -xk "$w/$1.zip" "$w/$1" && rm "$w/$1.zip"; }
get 52 0.2.52 674719bbb13bb27657a9d3b8028e44bbfc5e063359e13dd4a4ad62a6aec847f0 & a=$!
get 5 0.2.53-nightly.5 3b15870b60005980287ed146e958d55e9308e570e14247ae4a0e5d24195ad440 & b=$!
get 7 0.2.53-nightly.7 ea8ec6ff992cfba73023ade1279a19f95f700f67a99df123e1eac72954d45973
wait $a $b
ls "$w"/*; sysctl -n machdep.cpu.brand_string hw.ncpu; sw_vers -productVersion
mkdir -p "$HOME/hk"; cc -O2 -Wall -o "$HOME/hk/slow" hold-kit/slow.c
echo "127.0.0.1 ib.adnxs.com static.criteo.net cdn.taboola.com plain.example.com" | sudo tee -a /etc/hosts
sed "s#@#$w#g; s#ADD#/Ardia.app#g" hold-kit/both.json > /tmp/plan.json
node hold-kit/measure.mjs /tmp/plan.json target/hold-mac
