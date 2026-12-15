#!/usr/bin/env bash
# install.sh の動作確認（CI 用）: 新規 → 起動中の更新 → アンインストール（データは残る）→ --purge
# 使い方: installer/test-unix.sh <tar.gz のあるフォルダ>
set -euo pipefail
dir=$(cd "$1" && pwd)
here=$(cd "$(dirname "$0")/.." && pwd)
export HOME=$(mktemp -d) GENBA_OPEN_BROWSER=0 GENBA_BIND=127.0.0.1:18099 GENBA_DOWNLOAD_URL="file://$dir"
unset XDG_DATA_HOME
app="$HOME/.local/share/genba-os"; bin="$HOME/.local/bin/genba-os"
(cd "$dir" && { sha256sum ./*.tar.gz 2>/dev/null || shasum -a 256 ./*.tar.gz; } | sed 's# \./# #' > SHA256SUMS)
start() { "$bin" & pid=$!; curl -sf --retry 30 --retry-connrefused --retry-delay 1 http://127.0.0.1:18099/api/ready; }
check() { if "${@:2}"; then echo "PASS: $1"; else echo "FAIL: $1"; exit 1; fi; }
stopped() { ! kill -0 "$pid" 2>/dev/null; }

sh "$here/install.sh"; start
check "データがインストール先に作られる" test -f "$app/data/secret.key"
sh "$here/install.sh"; wait "$pid" || true
check "更新時に起動中のサーバーが止まる" stopped
check "更新してもデータが残る" test -f "$app/data/secret.key"
start
sh "$here/install.sh" --uninstall; wait "$pid" || true
check "アンインストール時にサーバーが止まる" stopped
check "プログラムが削除される" test ! -e "$app/genba-os" -a ! -e "$bin"
check "データは残る" test -f "$app/data/secret.key"
sh "$here/install.sh" --uninstall --purge
check "--purge でデータも削除される" test ! -e "$app"
cp "$dir/SHA256SUMS" "$HOME/sums"; sed 's/^./x/' "$HOME/sums" > "$dir/SHA256SUMS"
check "チェックサム不一致なら中止する" bash -c "! sh '$here/install.sh' 2>/dev/null && test ! -e '$app'"
cp "$HOME/sums" "$dir/SHA256SUMS"
