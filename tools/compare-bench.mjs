#!/usr/bin/env node
// 同一マシン・同一データ・同一操作で 現場OS と NocoDB（セルフホスト）を比較する。
//   node tools/compare-bench.mjs --genba http://127.0.0.1:8080 --nocodb http://127.0.0.1:8095 --records 100000
// 両方とも SQLite をデータストアとしてローカルで起動しておくこと。NocoDB は最初のユーザー登録から自動で行う。
// どちらのサービスにも外部への送信は行わない（ローカルの HTTP のみ）。

const args = Object.fromEntries(
  process.argv.slice(2).reduce((a, v, i, arr) => (v.startsWith('--') ? [...a, [v.slice(2), arr[i + 1]]] : a), []),
)
const N = Number(args.records ?? 100000)
const ITER = Number(args.iterations ?? 20)
const CONC = Number(args.concurrency ?? 32)
const CATS = ['営業', '開発', '事務', '現場作業', 'その他']
const WORDS = ['点検', '報告', '修理', '見積', '打合せ', '納品', '請求', '安全', '巡回', '清掃']

// 両システムに投入する同一データ
function row(i) {
  return {
    title: `${WORDS[i % 10]}${WORDS[(i * 7) % 10]} No.${i}`,
    amount: (i * 37) % 100000,
    qty: (i % 9) + 1,
    cat: CATS[i % 5],
    day: new Date(Date.UTC(2025, 0, 1) + (i % 700) * 86400000).toISOString().slice(0, 10),
    tags: ['A', 'B', 'C'][i % 3],
    memo: `メモ${i}`,
  }
}

const stats = (ms) => {
  const s = [...ms].sort((a, b) => a - b)
  const q = (p) => s[Math.min(s.length - 1, Math.floor(p * s.length))]
  return { p50: q(0.5), p95: q(0.95) }
}
async function measure(fn, iter = ITER) {
  await fn(0)
  const ms = []
  for (let i = 1; i <= iter; i++) {
    const t = performance.now()
    await fn(i)
    ms.push(performance.now() - t)
  }
  return stats(ms)
}
async function concurrency(fn) {
  const total = CONC * 15
  const lat = []
  let next = 0
  let errors = 0
  const t0 = performance.now()
  await Promise.all(
    Array.from({ length: CONC }, async () => {
      while (next < total) {
        const k = next++
        const t = performance.now()
        try {
          await fn(k)
        } catch {
          errors++
        }
        lat.push(performance.now() - t)
      }
    }),
  )
  return { rps: total / ((performance.now() - t0) / 1000), errors, ...stats(lat) }
}

async function http(base, method, path, body, headers = {}) {
  const res = await fetch(base + path, {
    method,
    headers: { ...(body !== undefined ? { 'content-type': typeof body === 'string' ? 'text/csv' : 'application/json' } : {}), ...headers },
    body: body === undefined ? undefined : typeof body === 'string' ? body : JSON.stringify(body),
  })
  const text = await res.text()
  if (!res.ok) throw new Error(`${method} ${path} -> ${res.status} ${text.slice(0, 200)}`)
  return { json: text ? JSON.parse(text) : null, res }
}

// ------------------------------------------------------------ 現場OS
async function genbaSetup(base) {
  const id = Date.now().toString(36)
  let cookie = ''
  const r = await fetch(base + '/api/auth/signup', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ email: `cmp-${id}@example.test`, password: `cmp-${id}-pw`, name: 'Bench' }),
  })
  cookie = r.headers.get('set-cookie').split(';')[0]
  const me = await r.json()
  const h = { cookie, 'x-csrf-token': me.csrf }
  const tid = me.tenants[0].id
  const api = (m, p, b) => http(base + '/api', m, p, b, h).then((x) => x.json)
  const app = await api('POST', `/t/${tid}/apps`, {
    name: 'ベンチ',
    fields: [
      { code: 'title', label: '件名', type: 'text' },
      { code: 'amount', label: '金額', type: 'number' },
      { code: 'qty', label: '数量', type: 'number' },
      { code: 'cat', label: '区分', type: 'dropdown', options: CATS },
      { code: 'day', label: '日付', type: 'date' },
      { code: 'tags', label: 'タグ', type: 'checkbox', options: ['A', 'B', 'C'] },
      { code: 'memo', label: 'メモ', type: 'textarea' },
    ],
  })
  const R = `/t/${tid}/apps/${app.id}`
  const t0 = performance.now()
  for (let done = 0; done < N; done += 5000) {
    const lines = ['件名,金額,数量,区分,日付,タグ,メモ']
    for (let i = done; i < Math.min(N, done + 5000); i++) {
      const x = row(i)
      lines.push([x.title, x.amount, x.qty, x.cat, x.day, x.tags, x.memo].join(','))
    }
    await api('POST', `${R}/import`, lines.join('\n'))
  }
  const seed = (performance.now() - t0) / 1000
  const q = (o) => '?' + new URLSearchParams(Object.entries(o).map(([k, v]) => [k, typeof v === 'string' ? v : JSON.stringify(v)]))
  const first = (await api('GET', `${R}/records${q({ limit: '1', sort: '$id', order: 'asc' })}`)).records[0].id
  let rev = 0
  return {
    seed,
    ops: {
      list100: () => api('GET', `${R}/records${q({ limit: '100' })}`),
      offset: () => api('GET', `${R}/records${q({ limit: '100', offset: String(N / 2) })}`),
      sortNumber: () => api('GET', `${R}/records${q({ limit: '100', sort: 'amount', order: 'desc' })}`),
      sortDate: () => api('GET', `${R}/records${q({ limit: '100', sort: 'day', order: 'asc' })}`),
      filterEq: () => api('GET', `${R}/records${q({ limit: '100', filters: [{ field: 'cat', op: 'eq', value: '開発' }] })}`),
      filterRange: () => api('GET', `${R}/records${q({ limit: '100', filters: [{ field: 'amount', op: 'gte', value: 50000 }, { field: 'amount', op: 'lt', value: 51000 }] })}`),
      filterMulti: () => api('GET', `${R}/records${q({ limit: '100', filters: [{ field: 'tags', op: 'eq', value: 'B' }] })}`),
      search: () => api('GET', `${R}/records${q({ limit: '100', q: 'No.98765' })}`),
      getOne: (i) => api('GET', `${R}/records/${first + ((i * 997) % N)}`),
      create: (i) => api('POST', `${R}/records`, { values: { title: `new ${i}`, amount: 100, qty: 2, cat: '営業', day: '2026-11-30' } }),
      update: async (i) => {
        if (!rev) rev = (await api('GET', `${R}/records/${first}`)).record.revision
        const r = await api('PUT', `${R}/records/${first}`, { values: { amount: 1000 + i }, revision: rev })
        rev = r.record.revision
      },
      mixed: (k) =>
        k % 5 === 0
          ? api('POST', `${R}/records`, { values: { title: `c${k}`, amount: k, qty: 1, cat: 'その他' } })
          : api('GET', `${R}/records${q({ limit: '100', offset: String((k * 131) % N) })}`),
    },
    check: async () => (await api('GET', `${R}/records${q({ limit: '1', filters: [{ field: 'cat', op: 'eq', value: '開発' }] })}`)).total,
  }
}

// ------------------------------------------------------------ NocoDB
async function nocoSetup(base) {
  const id = Date.now().toString(36)
  // NocoDB では最初に登録したユーザーだけがベースを作れる（スーパー管理者）。ローカル検証用の固定アカウントを使い回す
  const email = args.nocodbEmail ?? 'bench-admin@example.test'
  const password = args.nocodbPassword ?? 'Bench-local-only-2026!'
  let token
  try {
    token = (await http(base, 'POST', '/api/v1/auth/user/signin', { email, password })).json.token
  } catch {
    token = (await http(base, 'POST', '/api/v1/auth/user/signup', { email, password })).json.token
  }
  const h = { 'xc-auth': token }
  const api = (m, p, b) => http(base, m, p, b, h).then((x) => x.json)
  const baseRes = await api('POST', '/api/v2/meta/bases', { title: `bench_${id}` })
  const table = await api('POST', `/api/v2/meta/bases/${baseRes.id}/tables`, {
    table_name: 'bench',
    title: 'bench',
    columns: [
      { column_name: 'title', title: 'title', uidt: 'SingleLineText' },
      { column_name: 'amount', title: 'amount', uidt: 'Number' },
      { column_name: 'qty', title: 'qty', uidt: 'Number' },
      { column_name: 'cat', title: 'cat', uidt: 'SingleSelect', colOptions: { options: CATS.map((t) => ({ title: t })) } },
      { column_name: 'day', title: 'day', uidt: 'Date' },
      { column_name: 'tags', title: 'tags', uidt: 'MultiSelect', colOptions: { options: ['A', 'B', 'C'].map((t) => ({ title: t })) } },
      { column_name: 'memo', title: 'memo', uidt: 'LongText' },
    ],
  })
  const T = `/api/v2/tables/${table.id}/records`
  const t0 = performance.now()
  const CH = Number(args.nocodbChunk ?? 100) // 1000件だと NocoDB 側で SQLite の式サイズ上限エラーになる
  for (let done = 0; done < N; done += CH) {
    const rows = []
    for (let i = done; i < Math.min(N, done + CH); i++) rows.push(row(i))
    await api('POST', T, rows)
    if (done % 10000 === 0) process.stdout.write(`\r  NocoDB seeding ${done}/${N}`)
  }
  process.stdout.write('\n')
  const seed = (performance.now() - t0) / 1000
  const enc = encodeURIComponent
  const first = (await api('GET', `${T}?limit=1&sort=Id`)).list[0].Id
  return {
    seed,
    ops: {
      list100: () => api('GET', `${T}?limit=100`),
      offset: () => api('GET', `${T}?limit=100&offset=${N / 2}`),
      sortNumber: () => api('GET', `${T}?limit=100&sort=-amount`),
      sortDate: () => api('GET', `${T}?limit=100&sort=day`),
      filterEq: () => api('GET', `${T}?limit=100&where=${enc('(cat,eq,開発)')}`),
      filterRange: () => api('GET', `${T}?limit=100&where=${enc('(amount,gte,50000)~and(amount,lt,51000)')}`),
      filterMulti: () => api('GET', `${T}?limit=100&where=${enc('(tags,anyof,B)')}`),
      search: () => api('GET', `${T}?limit=100&where=${enc('(title,like,%No.98765%)')}`),
      getOne: (i) => api('GET', `${T}/${first + ((i * 997) % N)}`),
      create: (i) => api('POST', T, { title: `new ${i}`, amount: 100, qty: 2, cat: '営業', day: '2026-11-30' }),
      update: (i) => api('PATCH', T, { Id: first, amount: 1000 + i }),
      mixed: (k) =>
        k % 5 === 0
          ? api('POST', T, { title: `c${k}`, amount: k, qty: 1, cat: 'その他' })
          : api('GET', `${T}?limit=100&offset=${(k * 131) % N}`),
    },
    check: async () => (await api('GET', `${T}?limit=1&where=${enc('(cat,eq,開発)')}`)).pageInfo?.totalRows,
  }
}

// ------------------------------------------------------------ Directus
async function directusSetup(base) {
  const email = args.directusEmail ?? 'bench-admin@example.com' // Directus は .test ドメインを不正なメールとして拒否する
  const password = args.directusPassword ?? 'Bench-local-only-2026!'
  const token = (await http(base, 'POST', '/auth/login', { email, password })).json.data.access_token
  const h = { authorization: `Bearer ${token}` }
  const api = (m, p, b) => http(base, m, p, b, h).then((x) => x.json)
  const col = `bench_${Date.now().toString(36)}`
  await api('POST', '/collections', {
    collection: col,
    schema: {},
    meta: {},
    fields: [
      { field: 'id', type: 'integer', meta: { hidden: true }, schema: { is_primary_key: true, has_auto_increment: true } },
      { field: 'title', type: 'string' },
      { field: 'amount', type: 'integer' },
      { field: 'qty', type: 'integer' },
      { field: 'cat', type: 'string', meta: { interface: 'select-dropdown', options: { choices: CATS.map((c) => ({ text: c, value: c })) } } },
      { field: 'day', type: 'date' },
      { field: 'tags', type: 'csv', meta: { interface: 'select-multiple-checkbox' } },
      { field: 'memo', type: 'text' },
    ],
  })
  const I = `/items/${col}`
  const CH = Number(args.directusChunk ?? 500)
  const t0 = performance.now()
  for (let done = 0; done < N; done += CH) {
    const rows = []
    for (let i = done; i < Math.min(N, done + CH); i++) {
      const x = row(i)
      rows.push({ ...x, tags: [x.tags] })
    }
    await api('POST', I, rows)
    if (done % 10000 === 0) process.stdout.write(`\r  Directus seeding ${done}/${N}`)
  }
  process.stdout.write('\n')
  const seed = (performance.now() - t0) / 1000
  const first = (await api('GET', `${I}?limit=1&sort=id&fields=id`)).data[0].id
  const enc = encodeURIComponent
  // 他システムと同じく、一覧では件数（filter_count）も返させる
  const L = `${I}?limit=100&meta=filter_count`
  return {
    seed,
    ops: {
      list100: () => api('GET', L),
      offset: () => api('GET', `${L}&offset=${N / 2}`),
      sortNumber: () => api('GET', `${L}&sort=-amount`),
      sortDate: () => api('GET', `${L}&sort=day`),
      filterEq: () => api('GET', `${L}&filter[cat][_eq]=${enc('開発')}`),
      filterRange: () => api('GET', `${L}&filter[amount][_gte]=50000&filter[amount][_lt]=51000`),
      filterMulti: () => api('GET', `${L}&filter[tags][_contains]=B`),
      search: () => api('GET', `${L}&filter[title][_contains]=${enc('No.98765')}`),
      getOne: (i) => api('GET', `${I}/${first + ((i * 997) % N)}`),
      create: (i) => api('POST', I, { title: `new ${i}`, amount: 100, qty: 2, cat: '営業', day: '2026-11-30' }),
      update: (i) => api('PATCH', `${I}/${first}`, { amount: 1000 + i }),
      mixed: (k) =>
        k % 5 === 0 ? api('POST', I, { title: `c${k}`, amount: k, qty: 1, cat: 'その他' }) : api('GET', `${L}&offset=${(k * 131) % N}`),
    },
    check: async () => (await api('GET', `${I}?limit=1&meta=filter_count&filter[cat][_eq]=${enc('開発')}`)).meta.filter_count,
  }
}

// ------------------------------------------------------------ NocoBase
async function nocobaseSetup(base) {
  const account = args.nocobaseEmail ?? 'admin@nocobase.com'
  const password = args.nocobasePassword ?? 'admin123'
  const login = await http(base, 'POST', '/api/auth:signIn', { account, password }, { 'x-authenticator': 'basic' })
  const h = { authorization: `Bearer ${login.json.data.token}`, 'x-authenticator': 'basic' }
  const api = (m, p, b) => http(base, m, p, b, h).then((x) => x.json)
  const name = `bench_${Date.now().toString(36)}`
  const opts = (xs) => xs.map((v) => ({ value: v, label: v }))
  await api('POST', '/api/collections:create', {
    name,
    title: name,
    autoGenId: true,
    createdAt: true,
    updatedAt: true,
    fields: [
      { name: 'title', type: 'string', interface: 'input', uiSchema: { title: 'title', type: 'string', 'x-component': 'Input' } },
      { name: 'amount', type: 'integer', interface: 'integer', uiSchema: { title: 'amount', type: 'number', 'x-component': 'InputNumber' } },
      { name: 'qty', type: 'integer', interface: 'integer', uiSchema: { title: 'qty', type: 'number', 'x-component': 'InputNumber' } },
      { name: 'cat', type: 'string', interface: 'select', uiSchema: { title: 'cat', enum: opts(CATS), type: 'string', 'x-component': 'Select' } },
      { name: 'day', type: 'dateOnly', interface: 'date', uiSchema: { title: 'day', type: 'string', 'x-component': 'DatePicker' } },
      { name: 'tags', type: 'array', interface: 'multipleSelect', defaultValue: [], uiSchema: { title: 'tags', enum: opts(['A', 'B', 'C']), type: 'array', 'x-component': 'Select', 'x-component-props': { mode: 'multiple' } } },
      { name: 'memo', type: 'text', interface: 'textarea', uiSchema: { title: 'memo', type: 'string', 'x-component': 'Input.TextArea' } },
    ],
  })
  const R = `/api/${name}`
  // NocoBase の create は values に配列を渡すと一括作成になる
  const CH = Number(args.nocobaseChunk ?? 500)
  const t0 = performance.now()
  for (let done = 0; done < N; done += CH) {
    const rows = []
    for (let i = done; i < Math.min(N, done + CH); i++) {
      const x = row(i)
      rows.push({ ...x, tags: [x.tags] })
    }
    await api('POST', `${R}:create`, rows)
    if (done % 10000 === 0) process.stdout.write(`\r  NocoBase seeding ${done}/${N}`)
  }
  process.stdout.write('\n')
  const seed = (performance.now() - t0) / 1000
  const enc = (o) => encodeURIComponent(JSON.stringify(o))
  const L = `${R}:list?pageSize=100`
  const first = (await api('GET', `${R}:list?pageSize=1&sort=id`)).data[0].id
  return {
    seed,
    ops: {
      list100: () => api('GET', L),
      offset: () => api('GET', `${L}&page=${N / 2 / 100 + 1}`),
      sortNumber: () => api('GET', `${L}&sort=-amount`),
      sortDate: () => api('GET', `${L}&sort=day`),
      filterEq: () => api('GET', `${L}&filter=${enc({ cat: { $eq: '開発' } })}`),
      filterRange: () => api('GET', `${L}&filter=${enc({ $and: [{ amount: { $gte: 50000 } }, { amount: { $lt: 51000 } }] })}`),
      filterMulti: () => api('GET', `${L}&filter=${enc({ tags: { $anyOf: ['B'] } })}`),
      search: () => api('GET', `${L}&filter=${enc({ title: { $includes: 'No.98765' } })}`),
      getOne: (i) => api('GET', `${R}:get?filterByTk=${first + ((i * 997) % N)}`),
      create: (i) => api('POST', `${R}:create`, { title: `new ${i}`, amount: 100, qty: 2, cat: '営業', day: '2026-11-30' }),
      update: (i) => api('POST', `${R}:update?filterByTk=${first}`, { amount: 1000 + i }),
      mixed: (k) =>
        k % 5 === 0
          ? api('POST', `${R}:create`, { title: `c${k}`, amount: k, qty: 1, cat: 'その他' })
          : api('GET', `${L}&page=${Math.floor(((k * 131) % N) / 100) + 1}`),
    },
    check: async () => (await api('GET', `${R}:list?pageSize=1&filter=${enc({ cat: { $eq: '開発' } })}`)).meta.count,
  }
}

// ------------------------------------------------------------ Baserow
async function baserowSetup(base) {
  const id = Date.now().toString(36)
  const email = args.baserowEmail ?? `bench-${id}@example.com`
  const password = args.baserowPassword ?? 'Bench-local-only-2026!'
  let token
  try {
    token = (await http(base, 'POST', '/api/user/token-auth/', { email, password })).json.access_token
  } catch {
    token = (await http(base, 'POST', '/api/user/', { name: 'Bench', email, password, authenticate: true })).json.access_token
  }
  const h = { authorization: `JWT ${token}` }
  const api = (m, p, b) => http(base, m, p, b, h).then((x) => x.json)
  const ws = await api('POST', '/api/workspaces/', { name: `bench_${id}` })
  const db = await api('POST', `/api/applications/workspace/${ws.id}/`, { name: 'bench', type: 'database' })
  // 1列（title）だけの空テーブルを作り、残りの列を追加する
  const table = await api('POST', `/api/database/tables/database/${db.id}/`, { name: 'bench', data: [['title']], first_row_header: true })
  const T = table.id
  const addField = (f) => api('POST', `/api/database/fields/table/${T}/`, f)
  await addField({ name: 'amount', type: 'number', number_decimal_places: 0 })
  await addField({ name: 'qty', type: 'number', number_decimal_places: 0 })
  const cat = await addField({ name: 'cat', type: 'single_select', select_options: CATS.map((v) => ({ value: v, color: 'blue' })) })
  await addField({ name: 'day', type: 'date', date_format: 'ISO', date_include_time: false })
  const tags = await addField({ name: 'tags', type: 'multiple_select', select_options: ['A', 'B', 'C'].map((v) => ({ value: v, color: 'green' })) })
  await addField({ name: 'memo', type: 'long_text' })
  const catId = Object.fromEntries(cat.select_options.map((o) => [o.value, o.id]))
  const tagId = Object.fromEntries(tags.select_options.map((o) => [o.value, o.id]))
  const R = `/api/database/rows/table/${T}`
  const Q = 'user_field_names=true'
  const CH = Number(args.baserowChunk ?? 200) // Baserow の一括作成は1回200件まで
  const t0 = performance.now()
  for (let done = 0; done < N; done += CH) {
    const items = []
    for (let i = done; i < Math.min(N, done + CH); i++) {
      const x = row(i)
      items.push({ ...x, cat: catId[x.cat], tags: [tagId[x.tags]] })
    }
    await api('POST', `${R}/batch/?${Q}`, { items })
    if (done % 10000 === 0) process.stdout.write(`\r  Baserow seeding ${done}/${N}`)
  }
  process.stdout.write('\n')
  const seed = (performance.now() - t0) / 1000
  const first = (await api('GET', `${R}/?${Q}&size=1`)).results[0].id // 既定の並びは行番号の昇順
  const enc = encodeURIComponent
  const L = `${R}/?${Q}&size=100`
  return {
    seed,
    ops: {
      list100: () => api('GET', L),
      offset: () => api('GET', `${L}&page=${N / 2 / 100 + 1}`),
      sortNumber: () => api('GET', `${L}&order_by=-amount`),
      sortDate: () => api('GET', `${L}&order_by=day`),
      filterEq: () => api('GET', `${L}&filter__cat__single_select_equal=${catId['開発']}`),
      filterRange: () => api('GET', `${L}&filter__amount__higher_than_or_equal=50000&filter__amount__lower_than=51000`),
      filterMulti: () => api('GET', `${L}&filter__tags__multiple_select_has=${tagId.B}`),
      search: () => api('GET', `${L}&filter__title__contains=${enc('No.98765')}`),
      getOne: (i) => api('GET', `${R}/${first + ((i * 997) % N)}/?${Q}`),
      create: (i) => api('POST', `${R}/?${Q}`, { title: `new ${i}`, amount: 100, qty: 2, cat: catId['営業'], day: '2026-11-30' }),
      update: (i) => api('PATCH', `${R}/${first}/?${Q}`, { amount: 1000 + i }),
      mixed: (k) =>
        k % 5 === 0
          ? api('POST', `${R}/?${Q}`, { title: `c${k}`, amount: k, qty: 1, cat: catId['その他'] })
          : api('GET', `${L}&page=${Math.floor(((k * 131) % N) / 100) + 1}`),
    },
    check: async () => (await api('GET', `${R}/?${Q}&size=1&filter__cat__single_select_equal=${catId['開発']}`)).count,
  }
}

// ------------------------------------------------------------ 実行
const LABELS = {
  list100: '一覧100件',
  offset: '一覧100件（5万件目から）',
  sortNumber: '数値で並び替え',
  sortDate: '日付で並び替え',
  filterEq: '選択肢で絞り込み＋件数',
  filterRange: '数値の範囲で絞り込み',
  filterMulti: '複数選択で絞り込み',
  search: '部分一致検索',
  getOne: '1件取得',
  create: '1件作成',
  update: '1件更新',
}

async function run(name, setup, base) {
  console.log(`\n[${name}] ${N}件を投入中…`)
  const sys = await setup(base)
  console.log(`  投入: ${sys.seed.toFixed(1)}秒 (${Math.round(N / sys.seed)}件/秒)`)
  const devCount = await sys.check()
  const out = { seed: sys.seed, devCount, ops: {} }
  for (const k of Object.keys(LABELS)) {
    out.ops[k] = await measure(sys.ops[k], k === 'create' || k === 'update' ? ITER : ITER)
    console.log(`  ${LABELS[k].padEnd(18)} p50 ${out.ops[k].p50.toFixed(1).padStart(8)}ms  p95 ${out.ops[k].p95.toFixed(1).padStart(8)}ms`)
  }
  out.conc = await concurrency(sys.ops.mixed)
  console.log(`  同時${CONC}並列（読み80%/書き20%）: ${Math.round(out.conc.rps)} req/s, p95 ${out.conc.p95.toFixed(0)}ms, エラー ${out.conc.errors}`)
  return out
}

const res = {}
if (args.genba) res.genba = await run('現場OS', genbaSetup, args.genba)
if (args.nocodb) res.nocodb = await run('NocoDB', nocoSetup, args.nocodb)
if (args.directus) res.directus = await run('Directus', directusSetup, args.directus)
if (args.nocobase) res.nocobase = await run('NocoBase', nocobaseSetup, args.nocobase)
if (args.baserow) res.baserow = await run('Baserow', baserowSetup, args.baserow)

const others = [['nocodb', 'NocoDB'], ['directus', 'Directus'], ['nocobase', 'NocoBase'], ['baserow', 'Baserow']].filter(([k]) => res[k])
if (res.genba && others.length) {
  console.log('\n=== 比較（p50。括弧内は 現場OS が何倍速いか） ===')
  console.log(`| 操作 | 現場OS | ${others.map(([, n]) => n).join(' | ')} |\n|---|---:|${others.map(() => '---:').join('|')}|`)
  const fmt = (v, unit) => `${v.toFixed(1)} ${unit}`
  const line = (label, g, pick, unit = 'ms') =>
    console.log(`| ${label} | ${fmt(g, unit)} | ${others.map(([k]) => `${fmt(pick(res[k]), unit)}（${(pick(res[k]) / g).toFixed(1)}x）`).join(' | ')} |`)
  line('データ投入（10万件）', res.genba.seed, (r) => r.seed, '秒')
  for (const k of Object.keys(LABELS)) line(LABELS[k], res.genba.ops[k].p50, (r) => r.ops[k].p50)
  console.log(`| 同時${CONC}並列スループット | ${Math.round(res.genba.conc.rps)} req/s | ${others.map(([k]) => `${Math.round(res[k].conc.rps)} req/s（${(res.genba.conc.rps / res[k].conc.rps).toFixed(1)}x）`).join(' | ')} |`)
  console.log(`\n件数の一致確認（区分=開発）: 現場OS ${res.genba.devCount} / ${others.map(([k, n]) => `${n} ${res[k].devCount}`).join(' / ')}`)
}
if (args.json) (await import('node:fs')).writeFileSync(args.json, JSON.stringify(res, null, 2))
