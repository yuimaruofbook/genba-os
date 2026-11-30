#!/usr/bin/env node
// 現場OS ベンチマーク
//   node tools/bench.mjs [--base http://127.0.0.1:8080] [--records 100000] [--concurrency 32]
// 新規ユーザー・組織・アプリを作り、CSV取込で N 件投入してから各操作のレイテンシを計測する。
// 本番データには触れない（毎回新しい組織を作る）。ローカル/検証環境でのみ実行すること。

const args = Object.fromEntries(
  process.argv.slice(2).reduce((a, v, i, arr) => (v.startsWith('--') ? [...a, [v.slice(2), arr[i + 1]]] : a), []),
)
const BASE = (args.base ?? 'http://127.0.0.1:8080') + '/api'
const N = Number(args.records ?? 100000)
const CONC = Number(args.concurrency ?? 32)
const ITER = Number(args.iterations ?? 30)

let cookie = ''
let csrf = ''
async function call(method, path, body, ctype) {
  const headers = { cookie, 'x-csrf-token': csrf }
  let payload
  if (body !== undefined) {
    payload = typeof body === 'string' ? body : JSON.stringify(body)
    headers['content-type'] = ctype ?? 'application/json'
  }
  const res = await fetch(BASE + path, { method, headers, body: payload })
  const sc = res.headers.get('set-cookie')
  if (sc) cookie = sc.split(';')[0]
  const text = await res.text()
  if (!res.ok) throw new Error(`${method} ${path} -> ${res.status} ${text.slice(0, 300)}`)
  return text ? JSON.parse(text) : null
}

function stats(ms) {
  const s = [...ms].sort((a, b) => a - b)
  const q = (p) => s[Math.min(s.length - 1, Math.floor(p * s.length))]
  return { p50: q(0.5), p95: q(0.95), max: s[s.length - 1] }
}
const fmt = (v) => `${v.toFixed(1)}ms`

async function measure(name, fn, iter = ITER) {
  await fn() // warm-up
  const ms = []
  for (let i = 0; i < iter; i++) {
    const t = performance.now()
    await fn(i)
    ms.push(performance.now() - t)
  }
  const s = stats(ms)
  console.log(`${name.padEnd(38)} p50 ${fmt(s.p50).padStart(9)}  p95 ${fmt(s.p95).padStart(9)}  max ${fmt(s.max).padStart(9)}`)
  return { name, ...s }
}

const CATS = ['営業', '開発', '事務', '現場作業', 'その他']
const WORDS = ['点検', '報告', '修理', '見積', '打合せ', '納品', '請求', '安全', '巡回', '清掃']

async function main() {
  const id = Date.now().toString(36)
  const me = await call('POST', '/auth/signup', { email: `bench-${id}@example.test`, password: `bench-${id}-pw`, name: 'Bench' })
  csrf = me.csrf
  const tid = me.tenants[0].id
  const app = await call('POST', `/t/${tid}/apps`, {
    name: 'ベンチ',
    fields: [
      { code: 'title', label: '件名', type: 'text' },
      { code: 'amount', label: '金額', type: 'number' },
      { code: 'qty', label: '数量', type: 'number' },
      { code: 'total', label: '合計', type: 'calc', expression: 'amount * qty' },
      { code: 'cat', label: '区分', type: 'dropdown', options: CATS },
      { code: 'day', label: '日付', type: 'date' },
      { code: 'tags', label: 'タグ', type: 'checkbox', options: ['A', 'B', 'C'] },
      { code: 'memo', label: 'メモ', type: 'textarea' },
    ],
  })
  const aid = app.id
  const R = `/t/${tid}/apps/${aid}`

  // ---- seed ----
  const CHUNK = 5000
  const t0 = performance.now()
  for (let done = 0; done < N; done += CHUNK) {
    const rows = ['件名,金額,数量,区分,日付,タグ,メモ']
    for (let i = done; i < Math.min(N, done + CHUNK); i++) {
      const d = new Date(Date.UTC(2025, 0, 1) + (i % 700) * 86400000).toISOString().slice(0, 10)
      rows.push(
        [`${WORDS[i % 10]}${WORDS[(i * 7) % 10]} No.${i}`, (i * 37) % 100000, (i % 9) + 1, CATS[i % 5], d, ['A', 'B', 'C'][i % 3], `メモ${i}`].join(','),
      )
    }
    await call('POST', `${R}/import`, rows.join('\n'), 'text/csv')
    process.stdout.write(`\rseeding ${Math.min(N, done + CHUNK)}/${N}`)
  }
  const seedSec = (performance.now() - t0) / 1000
  console.log(`\nseeded ${N} records in ${seedSec.toFixed(1)}s (${Math.round(N / seedSec)} rec/s via CSV import)\n`)

  const q = (o) => '?' + new URLSearchParams(Object.entries(o).map(([k, v]) => [k, typeof v === 'string' ? v : JSON.stringify(v)]))
  const results = []
  results.push(await measure('list 100 (default order)', () => call('GET', `${R}/records${q({ limit: '100' })}`)))
  results.push(await measure('list 100, page 500 (offset 50k)', () => call('GET', `${R}/records${q({ limit: '100', offset: String(Math.floor(N / 2)) })}`)))
  results.push(await measure('list 100 sorted by number', () => call('GET', `${R}/records${q({ limit: '100', sort: 'amount', order: 'desc' })}`)))
  results.push(await measure('list 100 sorted by date asc', () => call('GET', `${R}/records${q({ limit: '100', sort: 'day', order: 'asc' })}`)))
  results.push(await measure('filter dropdown eq + count', () => call('GET', `${R}/records${q({ limit: '100', filters: [{ field: 'cat', op: 'eq', value: '開発' }] })}`)))
  results.push(await measure('filter number range', () => call('GET', `${R}/records${q({ limit: '100', filters: [{ field: 'amount', op: 'gte', value: 50000 }, { field: 'amount', op: 'lt', value: 51000 }] })}`)))
  results.push(await measure('filter checkbox contains', () => call('GET', `${R}/records${q({ limit: '100', filters: [{ field: 'tags', op: 'eq', value: 'B' }] })}`)))
  results.push(await measure('keyword search (Japanese)', () => call('GET', `${R}/records${q({ limit: '100', q: '修理見積' })}`)))
  results.push(await measure('keyword search (rare: No.98765)', () => call('GET', `${R}/records${q({ limit: '100', q: 'No.98765' })}`)))
  results.push(await measure('aggregate group by dropdown + sum', () => call('GET', `${R}/aggregate${q({ group_by: 'cat', sum: 'total' })}`)))
  results.push(await measure('aggregate by month', () => call('GET', `${R}/aggregate${q({ group_by: 'day', unit: 'month' })}`)))
  results.push(await measure('get one record', (i) => call('GET', `${R}/records/${1 + ((i ?? 0) * 997) % N}`)))
  results.push(await measure('create record', (i) => call('POST', `${R}/records`, { values: { title: `new ${i}`, amount: 100, qty: 2, cat: '営業', day: '2026-11-30' } })))
  const target = (await call('GET', `${R}/records${q({ limit: '1' })}`)).records[0]
  let rev = target.revision
  results.push(
    await measure('update record', async (i) => {
      const r = await call('PUT', `${R}/records/${target.id}`, { values: { amount: 1000 + (i ?? -1) }, revision: rev })
      rev = r.record.revision
    }),
  )

  // ---- concurrency ----
  const total = CONC * 20
  const lat = []
  let next = 0
  const tc = performance.now()
  await Promise.all(
    Array.from({ length: CONC }, async () => {
      while (next < total) {
        const k = next++
        const t = performance.now()
        if (k % 5 === 0) await call('POST', `${R}/records`, { values: { title: `c${k}`, amount: k, qty: 1, cat: 'その他' } })
        else await call('GET', `${R}/records${q({ limit: '100', offset: String((k * 131) % N) })}`)
        lat.push(performance.now() - t)
      }
    }),
  )
  const secs = (performance.now() - tc) / 1000
  const cs = stats(lat)
  console.log(`\nconcurrency ${CONC} (80% list100 / 20% create): ${Math.round(total / secs)} req/s, p50 ${fmt(cs.p50)}, p95 ${fmt(cs.p95)}, max ${fmt(cs.max)}`)

  if (args.json) {
    const fs = await import('node:fs')
    fs.writeFileSync(args.json, JSON.stringify({ records: N, seedSec, results, concurrency: { conc: CONC, rps: total / secs, ...cs } }, null, 2))
  }
}

main().catch((e) => {
  console.error(e)
  process.exit(1)
})
