#!/usr/bin/env bash
# 自動化・MCP・受信 Webhook・管理 API の結合テスト（ログインなしモードのサーバーに対して実行）
#   起動例: GENBA_BIND=127.0.0.1:8097 GENBA_OPEN_BROWSER=0 GENBA_WEBHOOK_ALLOW_PRIVATE=true ./backend/target/debug/genba-os &
#   実行例: GENBA_URL=http://127.0.0.1:8097 bash tools/smoke-automation.sh
#   AI ステップも試す場合: AI_BASE_URL=http://127.0.0.1:11434/v1 AI_MODEL=<model> を指定（ローカルの Ollama など）
B=${GENBA_URL:-http://127.0.0.1:8080}/api
D=$(mktemp -d)
HERE=$(cd "$(dirname "$0")" && pwd)
pass=0; fail=0
ok() { echo "PASS: $1"; pass=$((pass+1)); }
ng() { echo "FAIL: $1 :: $2"; fail=$((fail+1)); }
check() { if [ "$2" == "$3" ]; then ok "$1"; else ng "$1" "got [$2] want [$3]"; fi; }
J=$D/jar
req() { # METHOD PATH [BODY]
  if [ -n "$3" ]; then printf '%s' "$3" > "$D/b.json"
    curl -s -o "$D/out" -w "%{http_code}" -b $J -c $J -X "$1" -H "Content-Type: application/json" -H "X-CSRF-Token: $CS" --data-binary @"$D/b.json" "$B$2" > "$D/st"
  else curl -s -o "$D/out" -w "%{http_code}" -b $J -c $J -X "$1" -H "X-CSRF-Token: $CS" "$B$2" > "$D/st"; fi
  cat "$D/out"; }
st() { cat "$D/st"; }

CS=""
me=$(req GET /me); CS=$(echo "$me" | jq -r .csrf); T=$(echo "$me" | jq -r '.tenants[0].id'); U=$(echo "$me" | jq -r .user.id)
check "no-login session" "$(st)" 200

# ---------- 準備: アプリ ----------
r=$(req POST /t/$T/apps '{"name":"問い合わせ","fields":[{"code":"subject","label":"件名","type":"text"},{"code":"body","label":"内容","type":"textarea"},{"code":"priority","label":"優先度","type":"dropdown","options":["高","中","低"]},{"code":"amount","label":"金額","type":"number"},{"code":"category","label":"分類","type":"text"},{"code":"handled_on","label":"対応日","type":"date"}],
 "settings":{"workflow":{"enabled":true,"statuses":[{"name":"受付","assignee":{"type":"creator"}},{"name":"完了","assignee":{"type":"none"}}],"actions":[{"id":"done","name":"完了","from":"受付","to":"完了","executor":"anyone"}]}}}')
A=$(echo "$r" | jq -r .id); check "create app" "$(st)" 200
r=$(req POST /t/$T/apps '{"name":"タスク","fields":[{"code":"title","label":"タスク","type":"text"},{"code":"src","label":"元番号","type":"number"}]}')
A2=$(echo "$r" | jq -r .id)

# ---------- 自動化: 作成時（条件・更新・コメント・通知・別アプリ作成） ----------
AUTO=$(cat <<JSON
{"app_id":$A,"name":"高額は優先度を高に","trigger":{"type":"record.created"},
 "conditions":[{"field":"amount","op":"gte","value":100000}],
 "steps":[
  {"type":"update_record","config":{"values":{"priority":"高","handled_on":"{{today}}"}}},
  {"type":"add_comment","config":{"body":"自動化: {{record.subject}}（{{record.amount}}円）を優先度「{{record.priority}}」にしました"}},
  {"type":"notify","config":{"to":["creator"],"title":"高額の問い合わせ: {{record.subject}}","body":"金額 {{record.amount}}"}},
  {"type":"create_record","config":{"app_id":$A2,"values":{"title":"対応: {{record.subject}}","src":"{{record.\$id}}"}}}
 ]}
JSON
)
r=$(req POST /t/$T/automations "$AUTO"); AU=$(echo "$r" | jq -r .id); check "create automation" "$(st)" 200
req POST /t/$T/automations '{"app_id":'$A',"name":"x","trigger":{"type":"schedule"},"steps":[{"type":"notify","config":{"to":["creator"],"title":"t"}}]}' >/dev/null
check "schedule needs spec" "$(st)" 400
req POST /t/$T/automations '{"app_id":'$A',"name":"x","trigger":{"type":"schedule","every_minutes":60},"steps":[{"type":"update_record","config":{"values":{"priority":"高"}}}]}' >/dev/null
check "record step refused for schedule" "$(st)" 400

r=$(req POST /t/$T/apps/$A/records '{"values":{"subject":"大口案件","amount":250000}}'); R1=$(echo "$r" | jq -r .record.id)
r=$(req POST /t/$T/apps/$A/records '{"values":{"subject":"小口","amount":100}}'); R2=$(echo "$r" | jq -r .record.id)
for i in $(seq 1 30); do n=$(req GET "/t/$T/automation-runs?automation_id=$AU" | jq '.runs|length'); [ "$n" -ge 2 ] && break; sleep 0.5; done
runs=$(req GET "/t/$T/automation-runs?automation_id=$AU")
check "two runs recorded" "$(echo "$runs" | jq '.runs|length')" 2
check "high amount → success" "$(echo "$runs" | jq -r --argjson r $R1 '.runs[]|select(.record_id==$r)|.status')" success
check "low amount → skipped by condition" "$(echo "$runs" | jq -r --argjson r $R2 '.runs[]|select(.record_id==$r)|.status')" skipped
r=$(req GET /t/$T/apps/$A/records/$R1)
check "updated by automation" "$(echo "$r" | jq -r .record.values.priority)" "高"
check "template today" "$(echo "$r" | jq -r .record.values.handled_on)" "$(date +%Y-%m-%d)"
check "comment added" "$(req GET /t/$T/apps/$A/records/$R1/comments | jq -r '.comments[0].body' | grep -c '大口案件（250000円）を優先度「高」')" 1
check "record created in other app" "$(req GET /t/$T/apps/$A2/records | jq -r '.records[0].values.title')" "対応: 大口案件"
check "number template keeps type" "$(req GET /t/$T/apps/$A2/records | jq -r '.records[0].values.src')" "$R1"
RUN=$(echo "$runs" | jq -r --argjson r $R1 '.runs[]|select(.record_id==$r)|.id')
check "run detail has 4 steps" "$(req GET /t/$T/automation-runs/$RUN | jq '[.steps[]|select(.status=="success")]|length')" 4
check "history marks automation" "$(req GET /t/$T/apps/$A/records/$R1/history | jq -r '[.history[]|select(.action=="update")][0].detail.via')" "高額は優先度を高に"
check "no automation loop (update did not re-trigger)" "$(req GET "/t/$T/automation-runs?automation_id=$AU" | jq '.runs|length')" 2

# ---------- 更新トリガー（項目指定）・ステータス変更・プロセス ----------
r=$(req POST /t/$T/automations '{"app_id":'$A',"name":"分類したら完了","trigger":{"type":"record.updated","fields":["category"]},"steps":[{"type":"run_action","config":{"action_id":"done"}}]}')
AU2=$(echo "$r" | jq -r .id)
req PUT /t/$T/apps/$A/records/$R2 '{"values":{"body":"内容だけ変更"}}' >/dev/null
req PUT /t/$T/apps/$A/records/$R2 '{"values":{"category":"請求"}}' >/dev/null
for i in $(seq 1 30); do s=$(req GET /t/$T/apps/$A/records/$R2 | jq -r .record.status); [ "$s" == "完了" ] && break; sleep 0.5; done
check "field-filtered update trigger ran once" "$(req GET "/t/$T/automation-runs?automation_id=$AU2" | jq '.runs|length')" 1
check "run_action moved status" "$(req GET /t/$T/apps/$A/records/$R2 | jq -r .record.status)" "完了"

# ---------- 手動実行・HTTP ステップ・受信 Webhook ----------
PORT=$((21000 + RANDOM % 9000)); LOG=$D/hook.jsonl
node "$HERE/webhook-receiver.mjs" $PORT "$LOG" & RPID=$!; sleep 1
r=$(req POST /t/$T/automations '{"app_id":'$A',"name":"外部に送る","trigger":{"type":"manual"},"steps":[{"type":"http_request","config":{"method":"POST","url":"http://127.0.0.1:'$PORT'/x","body":{"subject":"{{record.subject}}","by":"{{automation.name}}"}}}]}')
AU3=$(echo "$r" | jq -r .id)
check "manual buttons listed" "$(req GET /t/$T/apps/$A/manual-automations | jq -r '.automations[0].name')" "外部に送る"
r=$(req POST /t/$T/automations/$AU3/run '{"record_id":'$R1'}')
check "manual run success" "$(echo "$r" | jq -r .status)" success
check "http step delivered" "$(grep -c '大口案件' "$LOG")" 1
# シークレット（HTTP ステップだけで使え、履歴では伏せられる）
req PUT /t/$T/secrets/API_KEY '{"value":"sk-test-123456789"}' >/dev/null
check "secret saved" "$(st)" 200
check "secret masked in list" "$(req GET /t/$T/secrets | jq -r '.secrets[0].preview')" "****789"
req PUT /t/$T/secrets/bad-name '{"value":"x"}' >/dev/null
check "secret name validated" "$(st)" 400
r=$(req POST /t/$T/automations '{"app_id":'$A',"name":"鍵つき送信","trigger":{"type":"manual"},"steps":[{"type":"http_request","config":{"method":"POST","url":"http://127.0.0.1:'$PORT'/k","headers":{"Authorization":"Bearer {{secrets.API_KEY}}"},"body":{"echo":"{{secrets.API_KEY}}"}}}]}')
r=$(req POST /t/$T/automations/$(echo "$r" | jq -r .id)/run '{"record_id":'$R1'}')
check "secret sent in header" "$(grep -c 'Bearer sk-test-123456789' "$LOG")" 1
check "secret not stored in run log" "$(echo "$r" | grep -c 'sk-test-123456789')" 0
# ステップごとの実行条件・再試行・実行モード
r=$(req POST /t/$T/automations '{"app_id":'$A',"name":"条件つきステップ","trigger":{"type":"manual","mode":"single"},"steps":[{"type":"add_comment","when":[{"field":"amount","op":"gte","value":1000000}],"config":{"body":"超高額"}},{"type":"add_comment","when":[{"field":"amount","op":"gte","value":1000}],"config":{"body":"高額"}}]}')
AW=$(echo "$r" | jq -r .id); check "when/mode accepted" "$(st)" 200
r=$(req POST /t/$T/automations/$AW/run '{"record_id":'$R1'}')
check "step skipped by when" "$(echo "$r" | jq -r '.steps[0].status')" skipped
check "next step ran" "$(echo "$r" | jq -r '.steps[1].status')" success
req POST /t/$T/automations '{"app_id":'$A',"name":"x","trigger":{"type":"manual","mode":"queued"},"steps":[{"type":"add_comment","config":{"body":"x"}}]}' >/dev/null
check "bad mode refused" "$(st)" 400
r=$(req POST /t/$T/automations '{"app_id":'$A',"name":"再試行","trigger":{"type":"manual"},"steps":[{"type":"http_request","retries":2,"retry_delay":0,"config":{"url":"https://127.0.0.1:1/never"}}]}')
AR=$(echo "$r" | jq -r .id)
r=$(req POST /t/$T/automations/$AR/run '{"record_id":'$R1'}')
check "retried 3 attempts" "$(echo "$r" | jq -r '.steps[0].attempts')" 3
RUN=$(echo "$r" | jq -r .id)
check "failure notifies owner" "$(req GET /t/$T/notifications | jq -r '[.notifications[]|select(.kind=="automation_failed")]|length >= 1')" true
r=$(req POST /t/$T/automation-runs/$RUN/rerun)
check "rerun creates new run" "$(echo "$r" | jq -r '.id != '$RUN' and .event == "rerun"')" true
# 変更履歴の取り消し
req PUT /t/$T/apps/$A/records/$R1 '{"values":{"category":"取り消し前"}}' >/dev/null
H=$(req GET /t/$T/apps/$A/records/$R1/history | jq -r '[.history[]|select(.action=="update")][0].id')
req POST /t/$T/apps/$A/records/$R1/history/$H/revert >/dev/null
check "revert ok" "$(st)" 200
check "reverted value" "$(req GET /t/$T/apps/$A/records/$R1 | jq -r '.record.values.category // ""')" ""
kill $RPID 2>/dev/null
r=$(req POST /t/$T/automations '{"app_id":'$A',"name":"フォームから登録","trigger":{"type":"webhook"},"steps":[{"type":"create_record","config":{"values":{"subject":"{{trigger.body.name}}さんから","amount":"{{trigger.body.yen}}"}}}]}')
HOOK=$(echo "$r" | jq -r .hook_url)
check "hook url issued" "$(echo "$HOOK" | grep -c '/api/hooks/')" 1
printf '%s' '{"name":"山田","yen":5000}' > "$D/h.json"   # 日本語はファイル経由で送る（Windows の引数文字コード対策）
r=$(curl -s -X POST -H 'content-type: application/json' --data-binary @"$D/h.json" "$HOOK")
check "incoming webhook run" "$(echo "$r" | jq -r .status)" success
check "webhook created record" "$(req GET "/t/$T/apps/$A/records?q=%E5%B1%B1%E7%94%B0" | jq -r '.records[0].values.amount')" 5000
check "bad hook token 404" "$(curl -s -o /dev/null -w '%{http_code}' -X POST "$B/hooks/$(printf '0%.0s' $(seq 1 64))")" 404

# ---------- 失敗の記録 ----------
r=$(req POST /t/$T/automations '{"app_id":'$A',"name":"失敗する","trigger":{"type":"manual"},"steps":[{"type":"http_request","config":{"url":"https://127.0.0.1:1/never"}},{"type":"add_comment","config":{"body":"届かない"}}]}')
r=$(req POST /t/$T/automations/$(echo "$r" | jq -r .id)/run '{"record_id":'$R1'}')
check "failed run recorded" "$(echo "$r" | jq -r .status)" failed
check "later steps not run" "$(echo "$r" | jq '.steps|length')" 1

# ---------- MCP ----------
mcp() { printf '%s' "$1" > "$D/m.json"; curl -s -X POST -H 'content-type: application/json' --data-binary @"$D/m.json" "$B/mcp"; }
r=$(mcp '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"smoke","version":"1"}}}')
check "mcp initialize" "$(echo "$r" | jq -r .result.serverInfo.name)" "genba-os"
check "mcp notification → 202" "$(curl -s -o /dev/null -w '%{http_code}' -X POST -H 'content-type: application/json' --data-binary '{"jsonrpc":"2.0","method":"notifications/initialized"}' "$B/mcp")" 202
check "mcp tools/list" "$(mcp '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' | jq '.result.tools|length >= 12')" true
r=$(mcp '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search_records","arguments":{"app_id":'$A',"filters":[{"field":"priority","op":"eq","value":"高"}]}}}')
check "mcp search_records" "$(echo "$r" | jq -r .result.structuredContent.total)" 1
r=$(mcp '{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"create_record","arguments":{"app_id":'$A',"values":{"subject":"MCPから","amount":1}}}}')
check "mcp create_record" "$(echo "$r" | jq -r .result.structuredContent.values.subject)" "MCPから"
r=$(mcp '{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"create_record","arguments":{"app_id":'$A',"values":{"priority":"ありえない"}}}}')
check "mcp validation error is tool error" "$(echo "$r" | jq -r .result.isError)" true
r=$(mcp '{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"describe_app","arguments":{"app_id":'$A'}}}')
check "mcp describe_app" "$(echo "$r" | jq -r '.result.structuredContent.fields[0].code')" subject
check "mcp rejects foreign origin" "$(curl -s -o /dev/null -w '%{http_code}' -X POST -H 'Origin: https://evil.example' -H 'content-type: application/json' --data-binary '{"jsonrpc":"2.0","id":1,"method":"ping"}' "$B/mcp")" 403
check "mcp rejects text/plain (CSRF)" "$(curl -s -o /dev/null -w '%{http_code}' -X POST -H 'content-type: text/plain' --data-binary '{"jsonrpc":"2.0","id":1,"method":"ping"}' "$B/mcp")" 415
TOK=$(req POST /t/$T/tokens '{"name":"mcp"}' | jq -r .token)
check "mcp with bearer token" "$(curl -s -X POST -H "Authorization: Bearer $TOK" -H 'content-type: application/json' --data-binary '{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"list_apps","arguments":{}}}' "$B/mcp" | jq '.result.structuredContent.apps|length >= 2')" true
check "mcp bad token 401" "$(curl -s -o /dev/null -w '%{http_code}' -X POST -H 'Authorization: Bearer gos_nope' -H 'content-type: application/json' --data-binary '{"jsonrpc":"2.0","id":1,"method":"ping"}' "$B/mcp")" 401

# ---------- 条件の動的な日付（$today±N） ----------
r=$(req POST /t/$T/automations '{"app_id":'$A',"name":"日付条件","trigger":{"type":"manual"},"steps":[{"type":"filter","config":{"conditions":[{"field":"handled_on","op":"gte","value":"$today-1"},{"field":"handled_on","op":"lte","value":"$today+1"}]}},{"type":"add_comment","config":{"body":"今日の前後1日"}}]}')
DA=$(echo "$r" | jq -r .id)
check "filter with \$today±N (match)" "$(req POST /t/$T/automations/$DA/run '{"record_id":'$R1'}' | jq -r .status)" success
check "filter with \$today±N (no date → skip)" "$(req POST /t/$T/automations/$DA/run '{"record_id":'$R2'}' | jq -r .status)" skipped

# ---------- 外部連携（コネクション: API コネクタ・外部 MCP サーバー） ----------
r=$(req GET /t/$T/integrations/catalog)
check "catalog" "$(echo "$r" | jq '.connectors|length >= 20')" true
check "stdio allowed in no-login mode" "$(echo "$r" | jq -r .stdio_allowed)" true
# 自分自身の MCP サーバーに Streamable HTTP でつなぐ
r=$(req POST /t/$T/connections '{"name":"自分自身","connector":"mcp_http","config":{"url":"'$B'/mcp"},"allow_agents":true}')
CM=$(echo "$r" | jq -r .id); check "create mcp_http connection" "$(st)" 200
r=$(req POST /t/$T/connections/$CM/test)
check "mcp_http test" "$(echo "$r" | jq -r .ok)" true
check "mcp_http tools cached" "$(echo "$r" | jq '.connection.operations|length >= 12')" true
r=$(req POST /t/$T/connections/$CM/call '{"op":"list_apps","args":{}}')
check "mcp_http call list_apps" "$(echo "$r" | jq '.result.json.apps|length >= 2')" true
# stdio（コマンド起動）の MCP サーバー
ECHO_JS=$(cd "$HERE" && (pwd -W 2>/dev/null || pwd))/mcp-stdio-echo.mjs
r=$(req POST /t/$T/connections "$(jq -nc --arg js "$ECHO_JS" '{name:"echo",connector:"mcp_stdio",config:{command:"node",args:$js},secrets:{env:"ECHO_PREFIX=himitsu-value-123"}}')")
CS2=$(echo "$r" | jq -r .id); check "create stdio connection" "$(st)" 200
check "masked value not returned" "$(req GET /t/$T/connections | grep -c himitsu)" 0
r=$(req POST /t/$T/connections/$CS2/test)
check "stdio test" "$(echo "$r" | jq -r .ok)" true
check "stdio tools" "$(echo "$r" | jq '.connection.operations|length')" 4
check "stdio call add (structured)" "$(req POST /t/$T/connections/$CS2/call '{"op":"add","args":{"a":2,"b":3}}' | jq -r .result.json.sum)" 5
check "stdio masked in output" "$(req POST /t/$T/connections/$CS2/call '{"op":"env","args":{}}' | jq -r .result.text)" "****"
check "stdio tool error" "$(req POST /t/$T/connections/$CS2/call '{"op":"fail","args":{}}' | jq -r .ok)" false
# 汎用 REST（認証ヘッダーは伏せ字で保存）
r=$(req POST /t/$T/connections '{"name":"自社API","connector":"rest","config":{"base_url":"'$B'","auth_header":"X-Api-Key"},"secrets":{"auth_value":"rest-key-999"}}')
CR=$(echo "$r" | jq -r .id)
check "rest secrets_set" "$(echo "$r" | jq -r '.secrets_set[0]')" auth_value
check "rest call" "$(req POST /t/$T/connections/$CR/call '{"op":"request","args":{"method":"GET","path":"/health"}}' | jq -r .result.body)" ok
check "rest refuses other host" "$(req POST /t/$T/connections/$CR/call '{"op":"request","args":{"method":"GET","path":"@other.example/x"}}' | jq -r .ok)" false
req POST /t/$T/connections '{"name":"x","connector":"chatwork"}' >/dev/null
check "required field enforced" "$(st)" 400
# 自動化の「外部サービス連携」ステップ
r=$(req POST /t/$T/automations '{"app_id":'$A2',"name":"外部連携で足し算","trigger":{"type":"webhook"},"steps":[
  {"type":"connector","config":{"connection_id":'$CS2',"op":"add","args":{"a":"{{trigger.body.a}}","b":40}}},
  {"type":"create_record","config":{"values":{"title":"合計 {{steps.1.json.sum}}"}}}]}')
CA=$(echo "$r" | jq -r .id); check "create connector automation" "$(st)" 200
r=$(req POST /t/$T/automations/$CA/run '{"body":{"a":2}}')
check "connector step success" "$(echo "$r" | jq -r .status)" success
check "connector step output" "$(echo "$r" | jq -r '.steps[0].output.json.sum')" 42
req POST /t/$T/automations '{"app_id":'$A2',"name":"x","trigger":{"type":"manual"},"steps":[{"type":"connector","config":{"op":"add"}}]}' >/dev/null
check "connector step needs connection" "$(st)" 400
# MCP（AI エージェント）から: AI 利用を許可したものだけ
r=$(mcp '{"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"list_connections","arguments":{}}}')
check "mcp list_connections (allowed only)" "$(echo "$r" | jq -c '[.result.structuredContent.connections[].name]')" '["自分自身"]'
r=$(mcp '{"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"call_connection","arguments":{"connection_id":'$CS2',"operation":"echo","arguments":{"text":"x"}}}}')
check "mcp call_connection refused without permission" "$(echo "$r" | jq -r .result.isError)" true
r=$(mcp '{"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"name":"call_connection","arguments":{"connection_id":'$CM',"operation":"describe_app","arguments":{"app_id":'$A'}}}}')
check "mcp call_connection" "$(echo "$r" | jq -r .result.structuredContent.json.name)" "問い合わせ"
req DELETE /t/$T/connections/$CR >/dev/null; check "delete connection" "$(st)" 200
# 公開 API（インターネット接続が必要なので任意）
if [ -n "$SMOKE_INTERNET" ]; then
  CZ=$(req POST /t/$T/connections '{"name":"郵便番号","connector":"zipcode"}' | jq -r .id)
  check "zipcode" "$(req POST /t/$T/connections/$CZ/call '{"op":"lookup","args":{"zipcode":"100-0001"}}' | jq -r .result.address)" "東京都千代田区千代田"
  CH=$(req POST /t/$T/connections '{"name":"祝日","connector":"holidays"}' | jq -r .id)
  check "holiday" "$(req POST /t/$T/connections/$CH/call '{"op":"check","args":{"date":"2026-01-01"}}' | jq -r .result.name)" "元日"
fi

# ---------- API 仕様・管理 ----------
check "openapi" "$(curl -s "$B/openapi.json" | jq -r .openapi)" "3.1.0"
check "llms.txt" "$(curl -s "$B/llms.txt" | grep -c '/api/mcp')" 2
r=$(req GET /t/$T/admin/overview)
check "admin overview" "$(echo "$r" | jq -r '.counts.automations >= 5')" true
check "admin failures listed" "$(echo "$r" | jq -r '.recent_failures[0].automation')" "失敗する"

# ---------- AI（任意） ----------
if [ -n "$AI_BASE_URL" ]; then
  req PUT /t/$T/ai/settings '{"enabled":true,"provider":"openai","base_url":"'$AI_BASE_URL'","model":"'$AI_MODEL'"}' >/dev/null
  check "ai settings saved" "$(st)" 200
  check "ai test" "$(req POST /t/$T/ai/test | jq -r .ok)" true
  r=$(req POST /t/$T/automations '{"app_id":'$A',"name":"AIで分類","trigger":{"type":"manual"},"steps":[{"type":"ai","config":{"prompt":"次の問い合わせを「請求」「技術」「その他」のどれか1語だけで分類してください: {{record.subject}} {{record.body}}","save_to":"category"}}]}')
  RA=$(req POST /t/$T/apps/$A/records '{"values":{"subject":"請求書の金額が違う","body":"先月の請求書の合計が見積と違います"}}' | jq -r .record.id)
  r=$(req POST /t/$T/automations/$(echo "$r" | jq -r .id)/run '{"record_id":'$RA'}')
  check "ai step success" "$(echo "$r" | jq -r .status)" success
  echo "  AI category: $(req GET /t/$T/apps/$A/records/$RA | jq -r .record.values.category)"
  r=$(req POST /t/$T/ai/generate-app '{"description":"建設現場の安全パトロール記録。日付、現場名、点検者、指摘事項、危険度（高中低）、是正期限、写真"}')
  check "ai generate-app" "$(echo "$r" | jq -r '.fields|length > 3')" true
  r=$(req POST /t/$T/apps/$A/ai/query '{"question":"金額が10万円以上のもの"}')
  check "ai nl query" "$(echo "$r" | jq -r '.filters[0].field')" amount
  r=$(req POST /t/$T/ai/chat '{"messages":[{"role":"user","content":"問い合わせアプリに金額が10万円以上のレコードは何件ありますか？ツールで調べて数字で答えてください"}]}')
  check "ai assistant used tools" "$(echo "$r" | jq -r '.steps|length > 0')" true
  echo "  assistant: $(echo "$r" | jq -r .reply | head -c 300)"
  check "ai logs recorded" "$(req GET /t/$T/ai/logs | jq -r '.week.calls >= 4')" true
fi

echo "==== $pass passed, $fail failed ===="
[ $fail -eq 0 ]
