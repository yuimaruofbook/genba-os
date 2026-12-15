#!/bin/sh
# 現場OS のインストール・更新・アンインストール（macOS / Linux、管理者権限は不要）
#   インストール・更新: curl -fsSL https://raw.githubusercontent.com/yuimaruofbook/genba-os/main/install.sh | sh
#   アンインストール:   curl -fsSL https://raw.githubusercontent.com/yuimaruofbook/genba-os/main/install.sh | sh -s -- --uninstall
#   データも削除:       … | sh -s -- --uninstall --purge
set -eu

main() {
  app="${XDG_DATA_HOME:-$HOME/.local/share}/genba-os"
  bin="$HOME/.local/bin/genba-os"
  # GENBA_DOWNLOAD_URL はテスト用（file:// も可）
  url="${GENBA_DOWNLOAD_URL:-https://github.com/yuimaruofbook/genba-os/releases/latest/download}"
  uninstall='' purge=''
  for a in "$@"; do
    case "$a" in
      --uninstall) uninstall=1 ;;
      --purge) purge=1 ;;
      *) die "不明なオプションです: $a（使えるのは --uninstall と --purge）" ;;
    esac
  done
  [ -z "$purge" ] || [ -n "$uninstall" ] || die "--purge は --uninstall と一緒に指定してください"

  if [ -n "$uninstall" ]; then
    stop_app
    rm -f "$bin" "$app/genba-os" "$app/LICENSE" "$app/THIRD_PARTY_LICENSES.txt"
    [ -z "$purge" ] || rm -rf "$app/data"
    rmdir "$app" 2>/dev/null || true
    echo "現場OS をアンインストールしました。"
    [ ! -d "$app/data" ] || echo "データは残しています: $app/data（不要なら --uninstall --purge で削除）"
    return
  fi

  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) target=linux-x64 ;;
    Darwin-arm64) target=macos-arm64 ;;
    Darwin-x86_64) target=macos-x64 ;;
    *) die "$(uname -s) $(uname -m) 用の配布物はありません。ソースからビルドしてください（README の「ソースから動かす」）。" ;;
  esac
  file="genba-os-$target.tar.gz"
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT

  echo "ダウンロードしています: $file"
  curl -fsSL "$url/$file" -o "$tmp/$file"
  curl -fsSL "$url/SHA256SUMS" -o "$tmp/SHA256SUMS"
  want=$(awk -v f="$file" '$2 == f { print $1 }' "$tmp/SHA256SUMS")
  got=$( (sha256sum "$tmp/$file" 2>/dev/null || shasum -a 256 "$tmp/$file") | awk '{ print $1 }')
  [ -n "$want" ] && [ "$want" = "$got" ] || die "ダウンロードしたファイルのチェックサムが一致しません"
  tar -xzf "$tmp/$file" -C "$tmp"

  stop_app
  mkdir -p "$app" "$(dirname "$bin")"
  mv -f "$tmp/genba-os" "$tmp/LICENSE" "$tmp/THIRD_PARTY_LICENSES.txt" "$app/"
  cat > "$bin" <<EOF
#!/bin/sh
export GENBA_DATA_DIR="\${GENBA_DATA_DIR:-$app/data}"
exec "$app/genba-os" "\$@"
EOF
  chmod +x "$bin"

  echo "インストールしました。起動: genba-os"
  case ":$PATH:" in
    *":$HOME/.local/bin:"*) ;;
    *) echo "~/.local/bin が PATH にありません。$bin で起動するか、PATH に追加してください。" ;;
  esac
}

die() { echo "エラー: $1" >&2; exit 1; }

# このインストール先の現場OSだけを止める（SIGTERM で正常終了する）
stop_app() {
  pids=$(ps -axo pid=,args= | awk -v exe="$app/genba-os" '{ p = $1; sub(/^ *[0-9]+ /, ""); if ($0 == exe || index($0, exe " ") == 1) print p }')
  [ -n "$pids" ] || return 0
  echo "起動中の現場OSを終了しています..."
  kill $pids 2>/dev/null || true
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    kill -0 $pids 2>/dev/null || return 0
    sleep 1
  done
  die "起動中の現場OSを終了できませんでした。手動で終了してからやり直してください。"
}

main "$@"
