#!/usr/bin/env bash
# 現場OS API スモークテスト（bash + curl + jq + node）
#
#   起動例:  GENBA_ALLOW_SIGNUP=true GENBA_MAIL=log GENBA_WEBHOOK_ALLOW_PRIVATE=true ./backend/target/release/genba-os > server.log 2>&1 &
#   実行例:  GENBA_URL=http://127.0.0.1:8080 SERVER_LOG=server.log bash tools/smoke.sh
#
# SSO（OIDC）の確認もする場合は、モック IdP を起動して OIDC_MOCK_URL を指定する（自動作成オフを前提）:
#   node tools/oidc-mock.mjs 18082 &
#   GENBA_OIDC_ISSUER=http://127.0.0.1:18082 GENBA_OIDC_CLIENT_ID=genba-os-smoke GENBA_OIDC_CLIENT_SECRET=smoke-secret \
#     GENBA_ALLOW_SIGNUP=true GENBA_MAIL=log GENBA_WEBHOOK_ALLOW_PRIVATE=true ./backend/target/release/genba-os > server.log 2>&1 &
#   OIDC_MOCK_URL=http://127.0.0.1:18082 GENBA_URL=http://127.0.0.1:8080 SERVER_LOG=server.log bash tools/smoke.sh
#
# 毎回ランダムなメールアドレスで新しい組織を作るので、既存データには影響しない。
B=${GENBA_URL:-http://127.0.0.1:8080}/api
D=$(mktemp -d)
RUN=$RANDOM$RANDOM
HERE=$(cd "$(dirname "$0")" && pwd)
MA="alice$RUN@example.test"; MB="bob$RUN@example.test"
PW="pw-$RUN-secret"
pass=0; fail=0
ok() { echo "PASS: $1"; pass=$((pass+1)); }
ng() { echo "FAIL: $1 :: $2"; fail=$((fail+1)); }
check() { if [ "$2" == "$3" ]; then ok "$1"; else ng "$1" "got [$2] want [$3]"; fi; }
uri() { jq -rn --arg v "$1" '$v|@uri'; }
# req JAR CSRF METHOD PATH [BODY]  -> 本文を出力、HTTPステータスは st で取得
req() {
  local jar=$1 csrf=$2 m=$3 p=$4 body=$5
  if [ -n "$body" ]; then
    printf '%s' "$body" > "$D/body.json"   # 日本語を正しく送るためファイル経由
    curl -s -o "$D/out" -w "%{http_code}" -b "$jar" -c "$jar" -X "$m" -H "Content-Type: application/json" -H "X-CSRF-Token: $csrf" --data-binary @"$D/body.json" "$B$p" > "$D/status"
  else
    curl -s -o "$D/out" -w "%{http_code}" -b "$jar" -c "$jar" -X "$m" -H "X-CSRF-Token: $csrf" "$B$p" > "$D/status"
  fi
  cat "$D/out"
}
st() { cat "$D/status"; }

A=$D/a.jar; Bj=$D/b.jar; C=$D/c.jar

# ---------- 認証 ----------
r=$(req $A "" POST /auth/signup "$(jq -nc --arg e "$MA" --arg p "$PW" '{email:$e,password:$p,name:"Alice",tenant_name:"テスト株式会社"}')")
if [ "$(st)" == "404" ] || [ "$(st)" == "403" ]; then echo "サーバーを自由登録あり（GENBA_ALLOW_SIGNUP=true）で起動してください"; exit 1; fi
check "signup alice" "$(st)" 200
CA=$(echo "$r" | jq -r .csrf); TA=$(echo "$r" | jq -r '.tenants[0].id'); UA=$(echo "$r" | jq -r .user.id)
r=$(req $Bj "" POST /auth/signup "$(jq -nc --arg e "$MB" --arg p "$PW" '{email:$e,password:$p,name:"Bob"}')")
CB=$(echo "$r" | jq -r .csrf); TB=$(echo "$r" | jq -r '.tenants[0].id'); UB=$(echo "$r" | jq -r .user.id)
req $C "" POST /auth/signup "$(jq -nc --arg e "${MA^^}" --arg p "$PW" '{email:$e,password:$p,name:"dup"}')" >/dev/null
check "duplicate email rejected (case-insensitive)" "$(st)" 409
req $C "" POST /auth/login "$(jq -nc --arg e "$MA" '{email:$e,password:"wrong-password"}')" >/dev/null
check "bad password" "$(st)" 400
req $A "bogus" POST /t/$TA/apps '{"name":"x"}' >/dev/null
check "csrf required" "$(st)" 403
req $Bj $CB GET /t/$TA/apps >/dev/null
check "other tenant hidden" "$(st)" 404

# ---------- OIDC SSO（OIDC_MOCK_URL 設定時のみ。tools/oidc-mock.mjs を起動しておく） ----------
if [ -n "$OIDC_MOCK_URL" ]; then
  loc_of() { sed -n 's/^[Ll]ocation: //p' | head -1 | tr -d '\r'; }
  # start -> mock /authorize -> callback の Location を返す（jar に Cookie を保存する）
  sso_callback_loc() {
    local email=$1 jar=$2 start_loc
    start_loc=$(curl -s -i -b "$jar" -c "$jar" "$B/auth/oidc/start?login_hint=$(uri "$email")" | loc_of)
    curl -s -i -b "$jar" -c "$jar" "$start_loc" | loc_of
  }
  r=$(curl -s "$B/config")
  check "oidc config enabled" "$(echo "$r" | jq -r .oidc.enabled)" true
  CBLOC=$(sso_callback_loc "$MA" "$D/sso.jar")
  curl -s -i -b "$D/sso.jar" -c "$D/sso.jar" "$CBLOC" > "$D/sso_headers"
  check "sso login redirects home" "$(grep -i '^location:' "$D/sso_headers" | head -1 | tr -d '\r' | sed 's/^[^:]*: //')" "/"
  r=$(curl -s -b "$D/sso.jar" "$B/me")
  check "sso login session for alice" "$(echo "$r" | jq -r .user.email)" "$MA"
  # 自動作成オフでは未知のメールは拒否される
  CBLOC=$(sso_callback_loc "unknown$RUN@example.test" "$D/sso2.jar")
  curl -s -i -b "$D/sso2.jar" -c "$D/sso2.jar" "$CBLOC" > "$D/sso_headers"
  case "$(cat "$D/sso_headers")" in *sso_error=not_found*) ok "sso unknown email refused (auto-create off)";; *) ng "sso unknown email refused (auto-create off)" "$(head -1 "$D/sso_headers")";; esac
  curl -s -o /dev/null -w "%{http_code}" -b "$D/sso2.jar" "$B/me" > "$D/status"
  check "sso unknown email gets no session" "$(st)" 401
  # 不正な state は拒否される
  curl -s -i "$B/auth/oidc/callback?code=bogus&state=bogus-state" > "$D/sso_headers"
  case "$(cat "$D/sso_headers")" in *sso_error=state*) ok "sso wrong state refused";; *) ng "sso wrong state refused" "$(head -1 "$D/sso_headers")";; esac
fi

# ---------- アプリ・レコード ----------
r=$(req $A $CA POST /t/$TA/apps '{"name":"顧客","fields":[{"code":"company","label":"会社名","type":"text","required":true,"unique":true},{"code":"phone","label":"電話","type":"text"},{"code":"rank","label":"ランク","type":"radio","options":["A","B"]}]}')
CUST=$(echo "$r" | jq -r .id); check "create customers app" "$(st)" 200
req $A $CA POST /t/$TA/apps/$CUST/records '{"values":{"company":"山田工業","phone":"03-1111","rank":"A"}}' >/dev/null
check "create customer" "$(st)" 200
req $A $CA POST /t/$TA/apps/$CUST/records '{"values":{"company":"山田工業"}}' >/dev/null
check "unique violation" "$(st)" 422
r=$(req $A $CA POST /t/$TA/apps/$CUST/records '{"values":{"rank":"Z"}}')
check "required+option validation" "$(echo "$r" | jq -r '.fields|length')" 2

EXP='{"name":"経費","fields":[
 {"code":"title","label":"件名","type":"text","required":true},
 {"code":"cust","label":"顧客","type":"lookup","lookup":{"app_id":'$CUST',"key_field":"company","copies":[{"from":"phone","to":"tel"}]}},
 {"code":"tel","label":"電話","type":"text"},
 {"code":"price","label":"単価","type":"number"},
 {"code":"qty","label":"数量","type":"number","default":1},
 {"code":"amount","label":"金額","type":"calc","expression":"price * qty","decimals":0},
 {"code":"approver","label":"承認者","type":"user"},
 {"code":"tags","label":"タグ","type":"checkbox","options":["急ぎ","出張"]},
 {"code":"receipt","label":"領収書","type":"file"}],
 "settings":{"permissions":[{"type":"everyone","view":true,"add":true,"edit":true,"delete":true,"manage":false}],"record_access":"all",
 "workflow":{"enabled":true,"statuses":[{"name":"未申請","assignee":{"type":"creator"}},{"name":"承認待ち","assignee":{"type":"field","value":"approver"}},{"name":"部長","assignee":{"type":"none"}},{"name":"完了","assignee":{"type":"none"}}],
 "actions":[{"id":"submit","name":"申請","from":"未申請","to":"承認待ち","executor":"assignee"},
  {"id":"ok","name":"承認","from":"承認待ち","to":"完了","executor":"assignee","condition":{"field":"amount","op":"lt","value":100000}},
  {"id":"big","name":"部長へ","from":"承認待ち","to":"部長","executor":"assignee","condition":{"field":"amount","op":"gte","value":100000}}]}}}'
r=$(req $A $CA POST /t/$TA/apps "$EXP"); EA=$(echo "$r" | jq -r .id); check "create expense app" "$(st)" 200
req $A $CA POST /t/$TA/apps '{"name":"bad","fields":[{"code":"c","label":"c","type":"calc","expression":"nope * 2"}]}' >/dev/null
check "calc ref validation" "$(st)" 400

r=$(req $A $CA POST /t/$TA/apps/$EA/records '{"values":{"title":"タクシー","cust":"山田工業","price":"1,200","qty":3,"approver":["'$UA'"],"tags":["急ぎ"]}}')
check "create expense" "$(st)" 200
R1=$(echo "$r" | jq -r .record.id)
check "calc amount" "$(echo "$r" | jq -r .record.values.amount)" 3600
check "lookup copied" "$(echo "$r" | jq -r .record.values.tel)" "03-1111"
check "initial status" "$(echo "$r" | jq -r .record.status)" "未申請"
check "actions offered" "$(echo "$r" | jq -r '[.actions[].id]|join(",")')" "submit"
req $A $CA POST /t/$TA/apps/$EA/records '{"values":{"title":"x","cust":"存在しない"}}' >/dev/null
check "lookup miss rejected" "$(st)" 422
req $A $CA POST /t/$TA/apps/$EA/records '{"values":{"title":"x","approver":["'$UB'"]}}' >/dev/null
check "non-member user rejected" "$(st)" 422
r=$(req $A $CA POST /t/$TA/apps/$EA/records '{"values":{"title":"高額","price":200000,"approver":["'$UA'"]}}')
R2=$(echo "$r" | jq -r .record.id)

r=$(req $A $CA POST /t/$TA/apps/$EA/records/$R1/actions '{"action_id":"submit"}')
check "run submit" "$(echo "$r" | jq -r .record.status)" "承認待ち"
check "branch small" "$(echo "$r" | jq -r '[.actions[].id]|join(",")')" "ok"
req $A $CA POST /t/$TA/apps/$EA/records/$R2/actions '{"action_id":"submit"}' > /dev/null
r=$(req $A $CA GET /t/$TA/apps/$EA/records/$R2)
check "branch big" "$(echo "$r" | jq -r '[.actions[].id]|join(",")')" "big"
req $A $CA POST /t/$TA/apps/$EA/records/$R2/actions '{"action_id":"ok"}' >/dev/null
check "wrong branch refused" "$(st)" 403

req $A $CA PUT /t/$TA/apps/$EA/records/$R1 '{"values":{"qty":5},"revision":1}' >/dev/null
check "stale revision conflict" "$(st)" 409
rev=$(req $A $CA GET /t/$TA/apps/$EA/records/$R1 | jq -r .record.revision)
r=$(req $A $CA PUT /t/$TA/apps/$EA/records/$R1 '{"values":{"qty":5},"revision":'$rev'}')
check "update recalcs" "$(echo "$r" | jq -r .record.values.amount)" 6000
r=$(req $A $CA GET /t/$TA/apps/$EA/records/$R1/history)
check "history entries" "$(echo "$r" | jq -r '[.history[].action]|join(",")')" "update,status,create"

# ---------- 一覧・検索 ----------
r=$(req $A $CA GET "/t/$TA/apps/$EA/records?filters=$(uri '[{"field":"amount","op":"gte","value":10000}]')")
check "filter number gte" "$(echo "$r" | jq -r '.total')" 1
r=$(req $A $CA GET "/t/$TA/apps/$EA/records?filters=$(uri '[{"field":"tags","op":"eq","value":"急ぎ"}]')")
check "filter checkbox (multi index)" "$(echo "$r" | jq -r '.total')" 1
r=$(req $A $CA GET "/t/$TA/apps/$EA/records?filters=$(uri '[{"field":"tags","op":"ne","value":"急ぎ"}]')")
check "filter checkbox ne" "$(echo "$r" | jq -r '.total')" 1
r=$(req $A $CA GET "/t/$TA/apps/$EA/records?filters=$(uri '[{"field":"$assignee","op":"eq","value":"$me"}]')")
check "filter assignee me" "$(echo "$r" | jq -r '.total')" 2
r=$(req $A $CA GET "/t/$TA/apps/$EA/records?q=$(uri 'タクシー')")
check "keyword search (fts)" "$(echo "$r" | jq -r '.total')" 1
r=$(req $A $CA GET "/t/$TA/apps/$EA/records?q=$(uri '高')")
check "keyword search 1 char" "$(echo "$r" | jq -r '.total')" 1
r=$(req $A $CA GET "/t/$TA/apps/$EA/records?sort=amount&order=asc")
check "sort asc (index)" "$(echo "$r" | jq -r '[.records[].values.amount]|join(",")')" "6000,200000"
r=$(req $A $CA GET "/t/$TA/apps/$EA/aggregate?group_by=%24status&sum=amount")
check "aggregate" "$(echo "$r" | jq -c '[.groups[]|.count]|add')" 2
r=$(req $A $CA POST /t/$TA/apps/$EA/views '{"name":"高額","kind":"list","shared":true,"config":{"columns":["title","amount"],"filters":[{"field":"amount","op":"gte","value":100000}]}}')
V=$(echo "$r" | jq -r .id)
r=$(req $A $CA GET "/t/$TA/apps/$EA/records?view=$V")
check "view filter" "$(echo "$r" | jq -r '.total')" 1
req $A $CA POST /t/$TA/apps/$EA/records/$R1/comments '{"body":"確認お願いします","mentions":[]}' >/dev/null
check "comment" "$(st)" 200

# ---------- テーブル（明細） ----------
QT='{"name":"見積","fields":[{"code":"title","label":"件名","type":"text"},
 {"code":"items","label":"明細","type":"table","fields":[{"code":"item","label":"品名","type":"text","required":true},{"code":"qty","label":"数量","type":"number"},{"code":"price","label":"単価","type":"number"},{"code":"sub","label":"小計","type":"calc","expression":"qty * price"}]},
 {"code":"net","label":"小計","type":"calc","expression":"items.sub"},{"code":"total","label":"税込","type":"calc","expression":"ROUND(net * 1.1)"}]}'
r=$(req $A $CA POST /t/$TA/apps "$QT"); QA=$(echo "$r" | jq -r .id); check "create table app" "$(st)" 200
req $A $CA POST /t/$TA/apps '{"name":"bad","fields":[{"code":"t","label":"t","type":"table","fields":[{"code":"f","label":"f","type":"file"}]}]}' >/dev/null
check "table rejects file column" "$(st)" 400
r=$(req $A $CA POST /t/$TA/apps/$QA/records '{"values":{"title":"見積A","items":[{"item":"ボルト","qty":10,"price":"1,200"},{"item":"ナット","qty":"5","price":300},{}]}}')
check "table row calc" "$(echo "$r" | jq -c '[.record.values.items[].sub]')" "[12000,1500]"
check "table empty row dropped + parent sum" "$(echo "$r" | jq -r .record.values.net)" 13500
check "table total" "$(echo "$r" | jq -r .record.values.total)" 14850
req $A $CA POST /t/$TA/apps/$QA/records '{"values":{"items":[{"qty":1}]}}' >/dev/null
check "table row required" "$(st)" 422
req $A $CA POST /t/$TA/apps/$QA/records '{"values":{"items":[{"item":"x","qty":"abc"}]}}' >/dev/null
check "table cell validation" "$(st)" 422
r=$(req $A $CA GET "/t/$TA/apps/$QA/records?q=$(uri 'ボルト')"); check "search inside table" "$(echo "$r" | jq -r .total)" 1
req $A $CA GET "/t/$TA/apps/$QA/records?filters=$(uri '[{"field":"items","op":"eq","value":"x"}]')" >/dev/null; check "table filter eq refused" "$(st)" 400
r=$(req $A $CA GET "/t/$TA/apps/$QA/records?filters=$(uri '[{"field":"items","op":"not_empty"}]')"); check "table filter not_empty" "$(echo "$r" | jq -r .total)" 1
curl -s -b $A "$B/t/$TA/apps/$QA/export.csv" -o "$D/qt.csv"
r=$(curl -s -b $A -H "X-CSRF-Token: $CA" -H "Content-Type: text/csv" --data-binary @"$D/qt.csv" "$B/t/$TA/apps/$QA/import")
check "table csv round-trip (update in place)" "$(echo "$r" | jq -c '[.created,.updated]')" "[0,0]"
printf '件名,明細\n見積B,"[{""item"":""板"",""qty"":2,""price"":500}]"\n' > "$D/qt2.csv"
r=$(curl -s -b $A -H "X-CSRF-Token: $CA" -H "Content-Type: text/csv" --data-binary @"$D/qt2.csv" "$B/t/$TA/apps/$QA/import")
check "table csv import" "$(echo "$r" | jq -r .created)" 1
r=$(req $A $CA GET "/t/$TA/apps/$QA/records?q=$(uri '見積B')"); check "imported table calc" "$(echo "$r" | jq -r '.records[0].values.total')" 1100

# ---------- CSV ----------
curl -s -b $A "$B/t/$TA/apps/$EA/export.csv" -o "$D/exp.csv"
check "csv export has BOM" "$(head -c 3 "$D/exp.csv" | od -An -tx1 | tr -d ' \n')" "efbbbf"
printf '件名,単価,数量,承認者\nCSV1,100,2,%s\nCSV2,50,1,\n' "$MA" > "$D/imp.csv"
r=$(curl -s -b $A -H "X-CSRF-Token: $CA" -H "Content-Type: text/csv" --data-binary @"$D/imp.csv" "$B/t/$TA/apps/$EA/import")
check "csv import" "$(echo "$r" | jq -r .created)" 2
printf '件名,単価\nOK,1\nNG,abc\n' > "$D/imp2.csv"
r=$(curl -s -b $A -H "X-CSRF-Token: $CA" -H "Content-Type: text/csv" --data-binary @"$D/imp2.csv" "$B/t/$TA/apps/$EA/import")
check "csv import atomic failure" "$(echo "$r" | jq -r .error)" validation
r=$(req $A $CA GET "/t/$TA/apps/$EA/records?limit=1")
check "atomic: still 4 records" "$(echo "$r" | jq -r .total)" 4

# ---------- 添付ファイル ----------
echo "hello" > "$D/a.txt"
r=$(curl -s -b $A -H "X-CSRF-Token: $CA" -F "file=@$D/a.txt" "$B/t/$TA/apps/$EA/files"); FID=$(echo "$r" | jq -r .id)
check "upload" "$(echo "$r" | jq -r .size)" 6
r=$(req $A $CA POST /t/$TA/apps/$EA/records '{"values":{"title":"添付あり","receipt":["'$FID'"]}}')
R5=$(echo "$r" | jq -r .record.id)
check "attach file" "$(echo "$r" | jq -r '.record.values.receipt[0].name')" "a.txt"
r=$(curl -s -b $A "$B/t/$TA/files/$FID"); check "download" "$r" "hello"
r=$(curl -s -o /dev/null -w "%{http_code}" -b $C "$B/t/$TA/files/$FID"); check "download needs auth" "$r" 401
printf 'MZbad-executable' > "$D/bad.bin"
r=$(curl -s -o /dev/null -w "%{http_code}" -b $A -H "X-CSRF-Token: $CA" -F "file=@$D/bad.bin" "$B/t/$TA/apps/$EA/files"); check "MZ executable upload refused" "$r" 400

# ---------- 招待・権限 ----------
r=$(req $A $CA POST /t/$TA/invites '{"role":"member"}'); INV=$(echo "$r" | jq -r .token)
r=$(req $Bj $CB POST /invites/$INV/accept); check "bob joins" "$(echo "$r" | jq -r .tenant_id)" "$TA"
r=$(req $Bj $CB GET /t/$TA/apps/$EA/records); check "bob sees all (record_access=all)" "$(echo "$r" | jq -r .total)" 5
r=$(curl -s -o /dev/null -w "%{http_code}" -b $Bj "$B/t/$TA/files/$FID"); check "bob downloads visible record's file" "$r" 200
app=$(req $A $CA GET /t/$TA/apps/$EA)
upd=$(echo "$app" | jq '{name,description,icon,fields,published,revision,settings:(.settings|.record_access="creator")}')
req $A $CA PUT /t/$TA/apps/$EA "$upd" >/dev/null; check "set record_access creator" "$(st)" 200
r=$(req $Bj $CB GET /t/$TA/apps/$EA/records); check "bob sees none (creator only)" "$(echo "$r" | jq -r .total)" 0
req $Bj $CB GET /t/$TA/apps/$EA/records/$R1 >/dev/null; check "bob direct access 404" "$(st)" 404
r=$(curl -s -o /dev/null -w "%{http_code}" -b $Bj "$B/t/$TA/files/$FID"); check "bob blocked from hidden record's file" "$r" 404
req $Bj $CB PUT /t/$TA/apps/$EA "$upd" >/dev/null; check "bob cannot manage app" "$(st)" 403
req $Bj $CB GET /t/$TA/audit-logs >/dev/null; check "bob not admin" "$(st)" 403
# 参照先の閲覧範囲: Bob から見えない顧客はルックアップできない
cust_app=$(req $A $CA GET /t/$TA/apps/$CUST)
cu=$(echo "$cust_app" | jq '{name,description,icon,fields,published,revision,settings:(.settings|.record_access="creator")}')
req $A $CA PUT /t/$TA/apps/$CUST "$cu" >/dev/null
req $Bj $CB POST /t/$TA/apps/$EA/records '{"values":{"title":"bob","cust":"山田工業"}}' >/dev/null
check "lookup respects source record access" "$(st)" 422

# ---------- 一括操作 ----------
ids=$(req $A $CA GET "/t/$TA/apps/$EA/records" | jq -c '[.records[].id]')
r=$(req $A $CA POST /t/$TA/apps/$EA/records/bulk-update '{"ids":'$ids',"values":{"tags":["出張"]}}')
check "bulk update" "$(echo "$r" | jq -r .updated)" 5
r=$(req $A $CA GET "/t/$TA/apps/$EA/records?filters=$(uri '[{"field":"tags","op":"eq","value":"出張"}]')")
check "multi index follows bulk update" "$(echo "$r" | jq -r '.total')" 5
fast=$(echo "$r" | jq -c '[.records[].id]')
r=$(req $A $CA GET "/t/$TA/apps/$EA/records?sort=%24id&order=desc&filters=$(uri '[{"field":"tags","op":"eq","value":"出張"}]')")
check "fast multi path returns same rows as normal path" "$fast" "$(echo "$r" | jq -c '[.records[].id]')"
r=$(req $A $CA GET "/t/$TA/apps/$EA/records?limit=2&offset=2&filters=$(uri '[{"field":"tags","op":"eq","value":"出張"}]')")
check "fast multi path paging" "$(echo "$r" | jq -c '[.records[].id]')" "$(echo "$fast" | jq -c '.[2:4]')"

# ---------- Webhook ----------
HOOK_PORT=$((20000 + RUN % 20000)); HOOK_LOG="$D/hook.jsonl"
node "$HERE/webhook-receiver.mjs" $HOOK_PORT "$HOOK_LOG" & HOOK_PID=$!
sleep 1
app=$(req $A $CA GET /t/$TA/apps/$EA)
wh=$(echo "$app" | jq --arg u "http://127.0.0.1:$HOOK_PORT/hook" '{name,description,icon,fields,published,revision,settings:(.settings|.webhooks=[{id:"w1",url:$u,events:["record.created","record.status"],enabled:true}])}')
req $A $CA PUT /t/$TA/apps/$EA "$wh" >/dev/null; check "save webhook" "$(st)" 200
SECRET=$(req $A $CA GET /t/$TA/apps/$EA | jq -r '.settings.webhooks[0].secret')
check "webhook secret generated" "$([ ${#SECRET} -eq 64 ] && echo yes)" yes
check "secret hidden from non-manager" "$(req $Bj $CB GET /t/$TA/apps/$EA | jq -r '.settings.webhooks|length')" 0
r=$(req $A $CA POST /t/$TA/apps/$EA/webhooks/w1/test); check "webhook test ping" "$(echo "$r" | jq -r .ok)" true
req $A $CA POST /t/$TA/apps/$EA/records '{"values":{"title":"webhook!"}}' >/dev/null
for i in 1 2 3 4 5 6 7 8 9 10; do [ "$(grep -c record.created "$HOOK_LOG" 2>/dev/null)" -ge 1 ] && break; sleep 0.5; done
check "webhook delivered via outbox" "$(grep -c '"record.created"' "$HOOK_LOG")" 1
sig_ok=$(node -e '
const fs=require("fs"),c=require("crypto");
const l=fs.readFileSync(process.argv[1],"utf8").trim().split("\n").map(JSON.parse).find(x=>x.headers["x-genba-event"]==="record.created");
const want="sha256="+c.createHmac("sha256",process.argv[2]).update(l.headers["x-genba-timestamp"]+"."+l.body).digest("hex");
console.log(want===l.headers["x-genba-signature"]?"valid":"invalid");' "$HOOK_LOG" "$SECRET")
check "webhook HMAC signature valid" "$sig_ok" valid
kill $HOOK_PID 2>/dev/null
r=$(req $A $CA GET /t/$TA/apps/$EA/webhook-deliveries); check "delivery log" "$(echo "$r" | jq -r '.deliveries[0].status')" 200

# ---------- 一括削除・APIトークン ----------
ids=$(req $A $CA GET "/t/$TA/apps/$EA/records" | jq -c '[.records[].id]')
r=$(req $A $CA POST /t/$TA/apps/$EA/records/bulk-delete '{"ids":'$ids'}')
check "bulk delete" "$(echo "$r" | jq -r .deleted)" 6
r=$(req $A $CA POST /t/$TA/tokens '{"name":"ci"}'); TOK=$(echo "$r" | jq -r .token)
r=$(curl -s -H "Authorization: Bearer $TOK" "$B/t/$TA/apps"); check "api token works" "$(echo "$r" | jq -r '.apps|length')" 3
r=$(curl -s -o /dev/null -w "%{http_code}" -H "Authorization: Bearer $TOK" "$B/t/$TB/apps"); check "token scoped to tenant" "$r" 403
r=$(req $A $CA POST /t/$TA/tokens '{"name":"readonly","scope":"read"}'); RTOK=$(echo "$r" | jq -r .token)
check "read token scope in response" "$(echo "$r" | jq -r .scope)" read
r=$(curl -s -o /dev/null -w "%{http_code}" -H "Authorization: Bearer $RTOK" "$B/t/$TA/apps"); check "read token GET apps" "$r" 200
r=$(curl -s -o /dev/null -w "%{http_code}" -X POST -H "Authorization: Bearer $RTOK" -H "Content-Type: application/json" -d '{"values":{"company":"readonly-x"}}' "$B/t/$TA/apps/$CUST/records"); check "read token POST refused" "$r" 403

# ---------- 通知設定・パスワード再設定 ----------
req $A $CA PUT /t/$TA/notification-settings '{"email_assigned":false,"email_mention":true,"email_comment":true,"email_status":true}' >/dev/null
check "save notification prefs" "$(req $A $CA GET /t/$TA/notification-settings | jq -r .email_assigned)" false
# ---------- 項目単位の権限・表示条件・新しい型・自動採番 ----------
FP='{"name":"人事","fields":[
 {"code":"no","label":"社員番号","type":"autonumber","prefix":"EMP-","digits":4},
 {"code":"name","label":"氏名","type":"text","required":true},
 {"code":"salary","label":"給与","type":"number","access":[{"type":"user","id":"'"$UA"'","level":"edit"}]},
 {"code":"note","label":"人事メモ","type":"text","access":[{"type":"everyone","level":"view"}]},
 {"code":"kind","label":"区分","type":"radio","options":["正社員","パート"]},
 {"code":"reason","label":"パート理由","type":"text","required":true,"show_if":{"field":"kind","op":"eq","value":"パート"}},
 {"code":"mail","label":"メール","type":"email"},{"code":"tel","label":"電話","type":"phone"},{"code":"site","label":"URL","type":"link"}],
 "settings":{"permissions":[{"type":"everyone","view":true,"add":true,"edit":true,"delete":true,"manage":false}],"record_access":"all"}}'
r=$(req $A $CA POST /t/$TA/apps "$FP"); HR=$(echo "$r" | jq -r .id); check "create field-perm app" "$(st)" 200
r=$(req $A $CA POST /t/$TA/apps/$HR/records '{"values":{"name":"佐藤","salary":500000,"note":"昇給候補","kind":"正社員","mail":"sato@example.test","tel":"03-1234-5678","site":"https://example.test"}}')
HR1=$(echo "$r" | jq -r .record.id); check "autonumber assigned" "$(echo "$r" | jq -r .record.values.no)" "EMP-0001"
r=$(req $A $CA POST /t/$TA/apps/$HR/records '{"values":{"name":"鈴木","salary":300000,"kind":"正社員"}}')
check "autonumber increments" "$(echo "$r" | jq -r .record.values.no)" "EMP-0002"
req $A $CA POST /t/$TA/apps/$HR/records '{"values":{"name":"田中","kind":"パート"}}' >/dev/null
check "required when shown by condition" "$(st)" 422
req $A $CA POST /t/$TA/apps/$HR/records '{"values":{"name":"x","mail":"bad","tel":"abc","site":"ftp://x"}}' >/dev/null
check "email/phone/link validation" "$(echo "$(cat $D/out)" | jq -r '.fields|length')" 3
r=$(req $Bj $CB GET /t/$TA/apps/$HR); check "bob: hidden field not in app definition" "$(echo "$r" | jq -r '[.fields[].code]|index("salary")')" null
check "bob: readonly field reported" "$(echo "$r" | jq -r '.field_perms.readonly|join(",")')" "note"
r=$(req $Bj $CB GET /t/$TA/apps/$HR/records/$HR1); check "bob: hidden value redacted (detail)" "$(echo "$r" | jq -r '.record.values|has("salary")')" false
r=$(req $Bj $CB GET /t/$TA/apps/$HR/records); check "bob: hidden value redacted (list)" "$(echo "$r" | jq -r '[.records[].values|has("salary")]|any')" false
req $Bj $CB GET "/t/$TA/apps/$HR/records?filters=$(uri '[{"field":"salary","op":"gt","value":400000}]')" >/dev/null
check "bob: cannot filter by hidden field" "$(st)" 400
req $Bj $CB GET "/t/$TA/apps/$HR/records?sort=salary" >/dev/null; check "bob: cannot sort by hidden field" "$(st)" 400
req $Bj $CB GET "/t/$TA/apps/$HR/aggregate?group_by=name&sum=salary" >/dev/null; check "bob: cannot sum hidden field" "$(st)" 400
r=$(req $Bj $CB GET "/t/$TA/apps/$HR/records?q=500000"); check "bob: search ignores hidden values" "$(echo "$r" | jq -r .total)" 0
r=$(req $Bj $CB GET "/t/$TA/apps/$HR/records?q=$(uri 佐藤)"); check "bob: search finds visible values" "$(echo "$r" | jq -r .total)" 1
r=$(req $A $CA GET "/t/$TA/apps/$HR/records?q=500000"); check "alice: search finds own field" "$(echo "$r" | jq -r .total)" 1
r=$(curl -s -b $Bj "$B/t/$TA/apps/$HR/export.csv"); check "bob: CSV has no hidden column" "$(echo "$r" | grep -c 給与)" 0
rev=$(req $Bj $CB GET /t/$TA/apps/$HR/records/$HR1 | jq -r .record.revision)
r=$(req $Bj $CB PUT /t/$TA/apps/$HR/records/$HR1 "$(jq -nc --argjson v $rev '{values:{name:"佐藤一郎",salary:1,note:"改ざん",no:"X"},revision:$v}')")
check "bob: edit allowed field" "$(echo "$r" | jq -r .record.values.name)" "佐藤一郎"
r=$(req $A $CA GET /t/$TA/apps/$HR/records/$HR1)
check "bob: hidden/readonly/autonumber writes ignored" "$(echo "$r" | jq -r '[.record.values.salary,.record.values.note,.record.values.no]|join(",")')" "500000,昇給候補,EMP-0001"
r=$(req $A $CA GET "/t/$TA/apps/$HR/aggregate?group_by=kind&sum=salary&agg=avg"); check "aggregate avg" "$(echo "$r" | jq -r '.groups[0].sum|floor')" 400000
r=$(req $A $CA GET "/t/$TA/apps/$HR/aggregate?group_by=kind&sum=salary&agg=max"); check "aggregate max" "$(echo "$r" | jq -r '.groups[0].sum|floor')" 500000
r=$(req $A $CA GET "/t/$TA/apps/$HR/aggregate?group_by=kind&group_by2=name"); check "aggregate cross tab" "$(echo "$r" | jq -c '[.groups[]|[.key,.key2,.count]]|sort')" '[["正社員","佐藤一郎",1],["正社員","鈴木",1]]'
r=$(req $A $CA GET "/t/$TA/apps/$HR/aggregate?group_by=kind&group_by2=\$created_at&unit2=year"); check "aggregate cross tab by year" "$(echo "$r" | jq -r '.groups[0].key2|length')" 4
req $A $CA GET "/t/$TA/apps/$HR/aggregate?group_by=kind&sum=salary&agg=median" >/dev/null; check "aggregate bad func" "$(st)" 400
req $Bj $CB GET "/t/$TA/apps/$HR/aggregate?group_by=kind&group_by2=salary" >/dev/null; check "bob: cannot cross tab hidden field" "$(st)" 400
r=$(req $Bj $CB GET /t/$TA/apps/$HR/records/$HR1/history); check "bob: history hides hidden field" "$(echo "$r" | jq -r '[.history[].detail.changes // {} | has("salary")]|any')" false

# ---------- 2段階認証・セッション・トークン有効期限・バックアップ・組織削除 ----------
totp_code() {
  node -e '
const c=require("crypto"); const alpha="ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
let val=0,bits=0; const out=[];
for (const ch of process.argv[1].toUpperCase().replace(/[^A-Z2-7]/g,"")) { val=(val<<5)|alpha.indexOf(ch); bits+=5; if (bits>=8) { bits-=8; out.push((val>>bits)&255); } }
const msg=Buffer.alloc(8); msg.writeBigUInt64BE(BigInt(Math.floor(Date.now()/1000/30) + Number(process.argv[2] || 0)));
const h=c.createHmac("sha1",Buffer.from(out)).update(msg).digest();
const o=h[h.length-1]&15;
const code=((h[o]&127)<<24)|((h[o+1]&255)<<16)|((h[o+2]&255)<<8)|(h[o+3]&255);
console.log(String(code%1000000).padStart(6,"0"));' "$1" "${2:-0}"
}
r=$(req $C "" GET /ready); check "ready" "$r" "ready"
check "ready status" "$(st)" 200
r=$(req $A $CA POST /t/$TA/admin/backup); BK=$(echo "$r" | jq -r .name)
check "create backup returns name" "$([ -n "$BK" ] && [ "$BK" != "null" ] && echo yes)" yes
r=$(req $A $CA GET /t/$TA/admin/backups)
check "backup listed" "$(echo "$r" | jq --arg n "$BK" '[.backups[].name]|index($n) != null')" true
r=$(curl -s -o "$D/backup.sqlite3" -w "%{http_code}" -b $A "$B/t/$TA/admin/backups/$BK")
check "download backup" "$r" 200
check "backup is sqlite" "$(head -c 15 "$D/backup.sqlite3")" "SQLite format 3"
req $Bj $CB POST /t/$TA/admin/backup >/dev/null; check "member cannot backup" "$(st)" 403
r=$(curl -s -o /dev/null -w "%{http_code}" -H "Authorization: Bearer $RTOK" "$B/t/$TA/admin/backups/$BK"); check "read token cannot download backup" "$r" 403
r=$(curl -s -o /dev/null -w "%{http_code}" -H "Authorization: Bearer $TOK" "$B/t/$TA/admin/backups/$BK"); check "api token cannot download backup" "$r" 403
r=$(curl -s -o /dev/null -w "%{http_code}" -H "Authorization: Bearer $RTOK" "$B/t/$TA/audit-logs.csv"); check "read token cannot download audit csv" "$r" 403
req $A $CA GET /t/$TA/audit-logs.csv >/dev/null; check "audit-logs.csv" "$(st)" 200
r=$(req $A $CA POST /t/$TA/tokens '{"name":"expiring","expires_in_days":30}')
check "token expires_at returned" "$([ -n "$(echo "$r" | jq -r '.expires_at // empty')" ] && echo yes)" yes
r=$(req $A $CA GET /me/sessions)
check "sessions list" "$([ "$(echo "$r" | jq -r '.sessions|length')" -ge 1 ] && echo yes)" yes
check "session token not exposed" "$(echo "$r" | jq -r '[.sessions[]|has("token_hash")]|any')" false
check "session is_current" "$(echo "$r" | jq -r '[.sessions[].is_current]|index(true) != null')" true
r=$(req $A $CA POST /me/totp/setup); TSEC=$(echo "$r" | jq -r .secret)
check "totp setup secret" "$([ -n "$TSEC" ] && [ "$TSEC" != "null" ] && echo yes)" yes
check "totp setup otpauth uri" "$(echo "$r" | jq -r '.otpauth_uri' | grep -c '^otpauth://totp/')" 1
CODE=$(totp_code "$TSEC")
r=$(req $A $CA POST /me/totp/enable "$(jq -nc --arg c "$CODE" '{code:$c}')")
check "totp enable" "$(st)" 200
check "recovery codes issued" "$(echo "$r" | jq -r '.recovery_codes|length')" 8
TJ=$D/totp.jar
req $TJ "" POST /auth/login "$(jq -nc --arg e "$MA" --arg p "$PW" '{email:$e,password:$p}')" >/dev/null
check "login requires totp" "$(st)" 401
check "login totp_required" "$(cat $D/out | jq -r .error)" totp_required
req $TJ "" POST /auth/login "$(jq -nc --arg e "$MA" --arg p "$PW" --arg c "$CODE" '{email:$e,password:$p,totp:$c}')" >/dev/null
check "enable code cannot be reused for login" "$(st)" 400
CODE=$(totp_code "$TSEC" 1)
r=$(req $TJ "" POST /auth/login "$(jq -nc --arg e "$MA" --arg p "$PW" --arg c "$CODE" '{email:$e,password:$p,totp:$c}')")
check "login with totp" "$(st)" 200
r=$(req $A $CA POST /tenants '{"name":"捨て組織"}'); DELT=$(echo "$r" | jq -r .id)
check "create throwaway tenant" "$([ -n "$DELT" ] && [ "$DELT" != "null" ] && echo yes)" yes
req $A $CA DELETE /t/$DELT "$(jq -nc --arg p "$PW" '{confirm_name:"wrong",password:$p}')" >/dev/null
check "tenant delete wrong name refused" "$([ "$(st)" != "200" ] && echo yes)" yes
req $A $CA DELETE /t/$DELT "$(jq -nc --arg p "$PW" '{confirm_name:"捨て組織",password:$p}')" >/dev/null
check "tenant delete right name" "$(st)" 200
req $A $CA GET /t/$DELT >/dev/null; check "tenant deleted" "$(st)" 404

if [ -n "$SERVER_LOG" ]; then
  req $C "" POST /auth/forgot "$(jq -nc --arg e "$MB" '{email:$e}')" >/dev/null; check "forgot password" "$(st)" 200
  sleep 1
  TOKEN=$(grep -o '#/reset/[0-9a-f]*' "$SERVER_LOG" | tail -1 | cut -d/ -f3)
  req $C "" POST /auth/reset "$(jq -nc --arg t "$TOKEN" '{token:$t,password:"brand-new-pass-1"}')" >/dev/null; check "reset password" "$(st)" 200
  req $C "" POST /auth/reset "$(jq -nc --arg t "$TOKEN" '{token:$t,password:"brand-new-pass-2"}')" >/dev/null; check "reset token single use" "$(st)" 400
  req $Bj $CB GET /me >/dev/null; check "reset revokes sessions" "$(st)" 401
  req $C "" POST /auth/login "$(jq -nc --arg e "$MB" '{email:$e,password:"brand-new-pass-1"}')" >/dev/null; check "login with new password" "$(st)" 200
fi
req $C "" POST /auth/forgot '{"email":"nobody@example.test"}' >/dev/null; check "forgot does not reveal accounts" "$(st)" 200

r=$(req $A $CA GET /t/$TA/audit-logs); check "audit logs present" "$(echo "$r" | jq -r '.logs|length > 3')" true

echo "==== $pass passed, $fail failed ===="
[ $fail -eq 0 ]
