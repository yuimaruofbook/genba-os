// 公式 MCP SDK（@modelcontextprotocol/sdk）のクライアントで /api/mcp に接続し、実際のエージェントと同じ手順で動作を確かめる。
//   準備: npm i --no-save --prefix <dir> @modelcontextprotocol/sdk
//   実行: MCP_SDK_DIR=<dir>/node_modules GENBA_URL=http://127.0.0.1:8097 [GENBA_TOKEN=gos_...] node tools/mcp-client-check.mjs
import path from 'node:path'
import { pathToFileURL } from 'node:url'

const sdk = process.env.MCP_SDK_DIR
if (!sdk) {
  console.error('MCP_SDK_DIR を指定してください（@modelcontextprotocol/sdk を入れた node_modules）')
  process.exit(2)
}
const load = (p) => import(pathToFileURL(path.join(sdk, '@modelcontextprotocol/sdk/dist/esm', p)).href)
const { Client } = await load('client/index.js')
const { StreamableHTTPClientTransport } = await load('client/streamableHttp.js')

const base = (process.env.GENBA_URL || 'http://127.0.0.1:8080').replace(/\/$/, '')
const headers = process.env.GENBA_TOKEN ? { Authorization: `Bearer ${process.env.GENBA_TOKEN}` } : {}
let pass = 0
let fail = 0
const check = (name, ok, info = '') => {
  if (ok) pass++
  else fail++
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${name}${ok ? '' : ' :: ' + info}`)
}

const client = new Client({ name: 'genba-mcp-check', version: '1.0.0' })
const transport = new StreamableHTTPClientTransport(new URL(base + '/api/mcp'), { requestInit: { headers } })
await client.connect(transport)
const info = client.getServerVersion()
check('initialize (SDK handshake)', info?.name === 'genba-os', JSON.stringify(info))
check('server advertises tools', !!client.getServerCapabilities()?.tools)
await client.ping()
check('ping', true)

const { tools } = await client.listTools()
const names = tools.map((t) => t.name)
for (const n of ['list_apps', 'describe_app', 'search_records', 'create_record', 'update_record', 'aggregate', 'run_automation']) {
  check(`tool ${n} listed`, names.includes(n), names.join(','))
}
check('tool schemas are objects', tools.every((t) => t.inputSchema?.type === 'object'))

const apps = await client.callTool({ name: 'list_apps', arguments: {} })
const appList = apps.structuredContent?.apps ?? []
check('list_apps', !apps.isError && appList.length > 0, JSON.stringify(apps).slice(0, 200))
const app = appList[0]
if (app) {
  const d = await client.callTool({ name: 'describe_app', arguments: { app_id: app.id } })
  const fields = d.structuredContent?.fields ?? []
  check('describe_app', !d.isError && fields.length > 0, JSON.stringify(d).slice(0, 200))
  const text = fields.find((f) => f.type === 'text')
  if (text) {
    const c = await client.callTool({ name: 'create_record', arguments: { app_id: app.id, values: { [text.code]: 'MCP SDK から登録' } } })
    const rid = c.structuredContent?.id
    check('create_record', !c.isError && rid > 0, JSON.stringify(c).slice(0, 300))
    const s = await client.callTool({ name: 'search_records', arguments: { app_id: app.id, query: 'MCP SDK' } })
    check('search_records finds it', (s.structuredContent?.records ?? []).some((r) => r.id === rid), JSON.stringify(s).slice(0, 300))
    const u = await client.callTool({ name: 'update_record', arguments: { app_id: app.id, record_id: rid, values: { [text.code]: 'MCP SDK で更新' } } })
    check('update_record', !u.isError, JSON.stringify(u).slice(0, 300))
  }
}
const bad = await client.callTool({ name: 'get_record', arguments: { app_id: 999999, record_id: 1 } })
check('errors come back as tool errors', bad.isError === true, JSON.stringify(bad).slice(0, 200))
let rejected = false
try {
  await client.callTool({ name: 'no_such_tool', arguments: {} })
} catch {
  rejected = true
}
check('unknown tool rejected', rejected)
await client.close()
console.log(`==== MCP SDK client: ${pass} passed, ${fail} failed ====`)
process.exit(fail ? 1 : 0)
