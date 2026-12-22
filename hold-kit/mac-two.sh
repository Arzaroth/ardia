set -uo pipefail
w=$HOME/pe; mkdir -p "$w" target/hold-mac-two
get() { curl -fsSL -o "$w/$1.zip" "https://github.com/ardia-browser/ardia/releases/download/v$2/Ardia-$2.zip" && echo "$3  $w/$1.zip" | shasum -a 256 -c && mkdir -p "$w/$1" && ditto -xk "$w/$1.zip" "$w/$1" && rm "$w/$1.zip"; }
get 51 0.2.51 57d1cd56ca1d74690c340109101deab86f3a3e3a953261665a8f5069dbb3d98f & a=$!
get 52 0.2.52 674719bbb13bb27657a9d3b8028e44bbfc5e063359e13dd4a4ad62a6aec847f0 & b=$!
get 7 0.2.53-nightly.7 ea8ec6ff992cfba73023ade1279a19f95f700f67a99df123e1eac72954d45973
wait $a $b
ls "$w"/*; sysctl -n machdep.cpu.brand_string hw.ncpu; sw_vers -productVersion
mkdir -p "$HOME/hk"; cc -O2 -Wall -o "$HOME/hk/slow" hold-kit/slow.c
echo "127.0.0.1 ib.adnxs.com static.criteo.net cdn.taboola.com plain.example.com off.example.com" | sudo tee -a /etc/hosts
sed "s#@#$w#g; s#ADD#/Ardia.app#g" hold-kit/two.json > /tmp/plan.json
node hold-kit/measure.mjs /tmp/plan.json target/hold-mac-two
