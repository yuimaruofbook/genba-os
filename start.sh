#!/usr/bin/env bash
# 現場OS 起動スクリプト（macOS / Linux）: ./start.sh
# Rust / Node.js があれば必要な分だけビルドしてから起動し、ブラウザを開きます。データは ./data に保存されます。
set -e
cd "$(dirname "$0")"
ROOT=$(pwd)
EXE="$ROOT/backend/target/release/genba-os"

if [ -f backend/Cargo.toml ] && command -v cargo >/dev/null 2>&1; then
  if [ ! -f frontend/dist/index.html ] || [ -n "$(find frontend/src frontend/index.html frontend/package.json -newer frontend/dist/index.html 2>/dev/null | head -1)" ]; then
    if command -v npm >/dev/null 2>&1; then
      echo "画面をビルドしています..."
      (cd frontend && { [ -d node_modules ] || npm ci --no-audit --no-fund; } && npm run build)
    elif [ ! -f frontend/dist/index.html ]; then
      echo "Node.js が見つかりません。https://nodejs.org からインストールしてください。" >&2; exit 1
    fi
  fi
  echo "サーバーをビルドしています（初回のみ数分かかります）..."
  (cd backend && cargo build --release --quiet)
elif [ ! -x "$EXE" ] && [ -x "$ROOT/genba-os" ]; then
  EXE="$ROOT/genba-os"
fi

[ -x "$EXE" ] || { echo "genba-os が見つかりません。Rust（https://rustup.rs）をインストールしてください。" >&2; exit 1; }
export GENBA_DATA_DIR="${GENBA_DATA_DIR:-$ROOT/data}"
exec "$EXE"
