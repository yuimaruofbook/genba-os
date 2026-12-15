#!/usr/bin/env node
// アプリテンプレートを全部、実際のサーバーに作成して確かめる（画面の「テンプレートから作成」と同じ手順）。
//   アプリ作成 → ビュー → 自動化 → サンプルデータの登録 → サンプルのプロセスのアクション
// どれか1つでもサーバーに拒否されたら失敗にする（テンプレートの定義ミスを CI で見つけるため）。
//
//   実行: GENBA_URL=http://127.0.0.1:8097 node tools/check-templates.mjs [キーの一部で絞り込み]
//   （ログインなしモードのサーバーに対して実行。frontend の npm install が済んでいること）
import { execFileSync } from 'node:child_process'
import { mkdtempSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, dirname } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const front = join(root, 'frontend')
const out = join(mkdtempSync(join(tmpdir(), 'genba-tpl-')), 'templates.mjs')
// TypeScript のテンプレート定義を1ファイルにまとめてから読み込む
execFileSync(process.execPath, [join(front, 'node_modules/rolldown/bin/cli.mjs'), join(front, 'src/templates.ts'), '--format', 'esm', '--file', out, '--log-level', 'warn'], { cwd: front, stdio: 'inherit' })
const { TEMPLATES } = await import(pathToFileURL(out).href)

const B = (process.env.GENBA_URL ?? 'http://127.0.0.1:8080') + '/api'
let cookie = ''
let csrf = ''
async function call(method, path, body) {
  const r = await fetch(B + path, {
    method,
    headers: { cookie, 'content-type': 'application/json', ...(method !== 'GET' ? { 'x-csrf-token': csrf } : {}) },
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  const sc = r.headers.get('set-cookie')
  if (sc) cookie = sc.split(';')[0]
  const data = await r.json().catch(() => ({}))
  if (!r.ok) throw new Error(`${r.status} ${data.message ?? ''} ${data.fields ? JSON.stringify(data.fields) : ''}`.trim())
  return data
}

const me = await call('GET', '/me')
csrf = me.csrf
const T = me.tenants[0].id
const uid = me.user.id
const only = process.argv[2]

let ok = 0
const failures = []
const keys = new Set()
for (const t of TEMPLATES) {
  if (t.key === 'blank' || (only && !t.key.includes(only))) continue
  const problems = []
  if (keys.has(t.key)) problems.push(`キーが重複しています: ${t.key}`)
  keys.add(t.key)
  let appId
  try {
    const r = await call('POST', `/t/${T}/apps`, {
      name: t.name.replace(/（.*）/, '').slice(0, 60),
      icon: t.icon,
      description: t.description,
      fields: t.fields,
      settings: t.settings
        ? { permissions: [{ type: 'everyone', view: true, add: true, edit: true, delete: true, manage: false }], record_access: 'all', workflow: { enabled: false, statuses: [], actions: [] }, ...t.settings }
        : undefined,
    })
    appId = r.id
  } catch (e) {
    failures.push(`${t.key}（${t.name}）: アプリ作成 ${e.message}`)
    continue
  }
  for (const v of t.views ?? []) await call('POST', `/t/${T}/apps/${appId}/views`, { name: v.name, kind: v.kind, shared: true, config: v.config }).catch((e) => problems.push(`ビュー「${v.name}」: ${e.message}`))
  for (const a of t.automations ?? []) {
    // 作成だけ確かめて、すぐ停止する（サンプル登録で通知が大量に飛ばないように）
    await call('POST', `/t/${T}/automations`, { app_id: appId, description: '', conditions: [], ...a, enabled: false }).catch((e) => problems.push(`自動化「${a.name}」: ${e.message}`))
  }
  for (const [i, s] of (t.samples?.(uid) ?? []).entries()) {
    try {
      const d = await call('POST', `/t/${T}/apps/${appId}/records`, { values: s.values })
      for (const act of s.actions ?? []) {
        await call('POST', `/t/${T}/apps/${appId}/records/${d.record.id}/actions`, typeof act === 'string' ? { action_id: act } : { action_id: act.id, comment: act.comment }).catch((e) =>
          problems.push(`サンプル${i + 1} のアクション「${typeof act === 'string' ? act : act.id}」: ${e.message}`),
        )
      }
    } catch (e) {
      problems.push(`サンプル${i + 1}: ${e.message}`)
    }
  }
  // ビューを実際に開けるか（絞り込み条件・並び順の確認）
  const views = await call('GET', `/t/${T}/apps/${appId}/views`).catch(() => ({ views: [] }))
  for (const v of views.views ?? []) await call('GET', `/t/${T}/apps/${appId}/records?view=${v.id}&limit=1`).catch((e) => problems.push(`ビュー「${v.name}」の表示: ${e.message}`))
  if (problems.length) failures.push(`${t.key}（${t.name}）:\n    ${problems.join('\n    ')}`)
  else ok++
}

console.log(`テンプレート ${ok} 件 OK`)

// ---------------------------------------------------------------- 自動化テンプレート（追加分）
// 作ったアプリそれぞれに当てはめて保存できるかを確かめる。外部連携のステップは、種類ごとに用意した仮の連携先を使う。
const bpOut = join(dirname(out), 'blueprints.mjs')
execFileSync(process.execPath, [join(front, 'node_modules/rolldown/bin/cli.mjs'), join(front, 'src/pages/blueprints.ts'), '--format', 'esm', '--file', bpOut, '--log-level', 'warn'], { cwd: front, stdio: 'inherit' })
const { EXTRA_BLUEPRINTS } = await import(pathToFileURL(bpOut).href)
const catalog = await call('GET', `/t/${T}/integrations/catalog`)
const dummy = { host: 'example.cybozu.com', url: 'https://example.com/hook', text: 'dummy-value', lines: 'x' }
const connOf = {}
async function connectionFor(connector) {
  if (connOf[connector]) return connOf[connector]
  const def = catalog.connectors.find((c) => c.id === connector)
  if (!def) throw new Error(`カタログにない連携先: ${connector}`)
  const config = {}
  const secrets = {}
  for (const fd of def.fields) (fd.secret ? secrets : config)[fd.key] = dummy[fd.kind] ?? 'dummy-value'
  connOf[connector] = (await call('POST', `/t/${T}/connections`, { name: `検証用 ${def.name}`, connector, config, secrets })).id
  return connOf[connector]
}
const apps = (await call('GET', `/t/${T}/apps`)).apps
const stats = Object.fromEntries(EXTRA_BLUEPRINTS.map((b) => [b.key, { ok: 0, ng: 0, sample: '' }]))
for (const a of apps) {
  const app = await call('GET', `/t/${T}/apps/${a.id}`)
  for (const b of EXTRA_BLUEPRINTS) {
    const d = b.make(app)
    for (const s of d.steps) if (s.type === 'connector' && s.config.connector) s.config.connection_id = await connectionFor(s.config.connector)
    try {
      const saved = await call('POST', `/t/${T}/automations`, { ...d, enabled: false })
      await call('DELETE', `/t/${T}/automations/${saved.id}`) // 1組織500件の上限に当たらないよう、確かめたら消す
      stats[b.key].ok++
    } catch (e) {
      stats[b.key].ng++
      stats[b.key].sample ||= `${app.name}: ${e.message}`
    }
  }
}
for (const [k, s] of Object.entries(stats)) {
  console.log(`  ${s.ng === 0 ? '✓' : s.ok === 0 ? '✗' : '△'} ${k}: ${s.ok}/${s.ok + s.ng} 個のアプリで保存できた${s.ng ? `（例: ${s.sample}）` : ''}`)
  // 合う項目・プロセスがないアプリで保存できないのは想定内（エディターの「設定のチェック」で知らせる）。どのアプリでも保存できないのは定義の誤り
  if (s.ok === 0 && k !== 'mcp-tool') failures.push(`自動化テンプレート ${k}: どのアプリでも保存できません（${s.sample}）`)
}

if (failures.length) {
  console.log(`失敗 ${failures.length} 件:\n  ${failures.join('\n  ')}`)
  process.exit(1)
}
