#!/usr/bin/env bash
# 初回設定・ログイン必須・仮パスワードの結合テスト。サーバーは自分で起動する（空のデータフォルダを使う）
#   実行: bash tools/smoke-setup.sh ./backend/target/release/genba-os
set -uo pipefail
EXE=$1; D=$(mktemp -d); PORT=18097; B=http://127.0.0.1:$PORT/api; pid=
export GENBA_BIND=127.0.0.1:$PORT GENBA_DATA_DIR=$D/data GENBA_OPEN_BROWSER=0
fail=0
check() { if [ "$2" == "$3" ]; then echo "PASS: $1"; else echo "FAIL: $1 :: got [$2] want [$3]"; fail=1; fi; }
start() { env "$@" "$EXE" > "$D/log" 2>&1 & pid=$!; curl -sf --retry 20 --retry-connrefused --retry-delay 1 $B/health >/dev/null; }
stop() { kill $pid; wait $pid 2>/dev/null; }
trap 'stop; rm -rf "$D"' EXIT
# req JAR PATH [BODY] -> ステータス（本文は $D/out）
req() { curl -s -o "$D/out" -w '%{http_code}' -b "$D/$1" -c "$D/$1" ${3:+-H 'Content-Type: application/json' -H "X-CSRF-Token: ${CSRF:-}" -d "$3"} "$B$2"; }
code() { sed -n 's/.*セットアップコード: *\([0-9a-f]*\).*/\1/p' "$D/log"; }
setup() { jq -nc --arg c "$1" --arg p "$2" '{code:$c,email:"Owner@example.test",password:$p,name:"Owner"}'; }
PW=correct-horse-battery

# ログインなしモードで作ったデータを用意する
start GENBA_AUTH=none
check "no-login mode still works when asked for" "$(req old /me)" 200
TID=$(jq -r '.tenants[0].id' "$D/out"); CSRF=$(jq -r .csrf "$D/out")
check "create app in no-login mode" "$(req old "/t/$TID/apps" '{"name":"legacy","fields":[]}')" 200
stop

start GENBA_AUTH=
check "login is required by default" "$(req old2 /me)" 401
req x /config >/dev/null; check "setup is required" "$(jq -c '[.setup_required,.setup_has_data,.allow_signup]' "$D/out")" "[true,true,false]"
check "wrong code is rejected" "$(req x /auth/setup "$(setup 0000000000000000 $PW)")" 403
check "short password is rejected" "$(req x /auth/setup "$(setup "$(code)" short-pw-1)")" 400
check "password containing the email is rejected" "$(req x /auth/setup "$(setup "$(code)" my-owner-password)")" 400
check "signup is closed before setup" "$(req x /auth/signup '{"email":"a@example.test","password":"password-123","name":"a"}')" 403
check "setup succeeds" "$(req own /auth/setup "$(setup "$(code)" $PW)")" 200
check "existing organization is kept" "$(jq -r '.tenants[0].id' "$D/out")" "$TID"
CSRF=$(jq -r .csrf "$D/out")
check "existing app is kept" "$(req own "/t/$TID/apps")-$(jq -r '.apps[0].name' "$D/out")" "200-legacy"
check "old no-login session is revoked" "$(req old /me)" 401
check "setup cannot run twice" "$(req x /auth/setup "$(setup "$(code)" $PW)")" 409
check "signup stays closed" "$(req x /auth/signup '{"email":"a@example.test","password":"password-123","name":"a"}')" 403
check "MCP without a token is rejected" "$(req x /mcp '{"jsonrpc":"2.0","id":1,"method":"tools/list"}')" 401
req own "/t/$TID/integrations/catalog" >/dev/null; check "local commands allowed for a single local user" "$(jq .stdio_allowed "$D/out")" true
check "TOTP QR code" "$(req own /me/totp/setup '{}')-$(jq '.qr.size > 20' "$D/out")" "200-true"
check "login" "$(req l /auth/login "{\"email\":\"owner@example.test\",\"password\":\"$PW\"}")" 200
# 2人目が入ったら、ローカル専用の緩和をやめる
check "invite" "$(req own "/t/$TID/invites" '{"role":"member"}')" 200
INV=$(jq -r '.token // (.url | split("/") | last)' "$D/out")
check "invited signup" "$(req m /auth/signup "{\"email\":\"m@example.test\",\"password\":\"password-123\",\"name\":\"m\",\"invite\":\"$INV\"}")" 200
req own "/t/$TID/integrations/catalog" >/dev/null; check "local commands are off with two users" "$(jq .stdio_allowed "$D/out")" false

TMP=$("$EXE" reset-password owner@example.test | sed -n 's/^仮パスワード: \([0-9a-f]*\).*/\1/p')
check "reset-password revokes sessions" "$(req own /me)" 401
check "old password stops working" "$(req l /auth/login "{\"email\":\"owner@example.test\",\"password\":\"$PW\"}")" 400
check "temporary password works" "$(req l /auth/login "{\"email\":\"owner@example.test\",\"password\":\"$TMP\"}")" 200
"$EXE" reset-password nobody@example.test >/dev/null 2>&1; check "unknown account fails" $? 1
stop; start GENBA_AUTH=
req x /config >/dev/null; check "setup stays done after restart" "$(jq .setup_required "$D/out")-$(code)" "false-"
exit $fail
