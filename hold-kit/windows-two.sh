set -uo pipefail
mkdir -p target/hold-win-two
powershell -NoProfile -ExecutionPolicy Bypass -File hold-kit/windows-old.ps1
printf "\r\n127.0.0.1 ib.adnxs.com static.criteo.net cdn.taboola.com plain.example.com off.example.com\r\n" >> /c/Windows/System32/drivers/etc/hosts
w=$(cygpath -m "$USERPROFILE/pe")
sed "s#@#$w#g; s#ADD##g" hold-kit/two.json > target/hold-win-two/plan.json
node hold-kit/measure.mjs target/hold-win-two/plan.json target/hold-win-two
