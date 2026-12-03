#!/usr/bin/env node
// テスト用の最小 MCP サーバー（stdio・依存なし）。現場OS の「MCP サーバー（コマンド起動）」連携の結合テストに使う。
//   コマンド: node   引数: tools/mcp-stdio-echo.mjs
// ツール: echo（受け取った文字列を返す）/ add（2数の和を structuredContent で返す）/ env（環境変数 ECHO_PREFIX を返す）/ fail（isError を返す）
import readline from 'node:readline'

const tools = [
  { name: 'echo', description: '受け取った文字列をそのまま返す', inputSchema: { type: 'object', properties: { text: { type: 'string' } }, required: ['text'] }, annotations: { readOnlyHint: true } },
  { name: 'add', description: '2つの数を足す', inputSchema: { type: 'object', properties: { a: { type: 'number' }, b: { type: 'number' } }, required: ['a', 'b'] } },
  { name: 'env', description: '環境変数 ECHO_PREFIX の値を返す', inputSchema: { type: 'object', properties: {} } },
  { name: 'fail', description: '常にエラーを返す', inputSchema: { type: 'object', properties: {} } },
]

const send = (m) => process.stdout.write(JSON.stringify(m) + '\n')
console.error('mcp-stdio-echo: started') // stderr はログ（現場OS はエラー表示に使う）

readline.createInterface({ input: process.stdin }).on('line', (line) => {
  let m
  try {
    m = JSON.parse(line)
  } catch {
    return
  }
  if (m.id === undefined) return // 通知
  const ok = (result) => send({ jsonrpc: '2.0', id: m.id, result })
  switch (m.method) {
    case 'initialize':
      return ok({ protocolVersion: m.params?.protocolVersion ?? '2025-06-18', capabilities: { tools: {} }, serverInfo: { name: 'echo', version: '1.0.0' } })
    case 'ping':
      return ok({})
    case 'tools/list':
      return ok({ tools })
    case 'tools/call': {
      const a = m.params?.arguments ?? {}
      switch (m.params?.name) {
        case 'echo':
          return ok({ content: [{ type: 'text', text: String(a.text ?? '') }] })
        case 'add':
          return ok({ content: [{ type: 'text', text: String(a.a + a.b) }], structuredContent: { sum: a.a + a.b } })
        case 'env':
          return ok({ content: [{ type: 'text', text: process.env.ECHO_PREFIX ?? '' }] })
        case 'fail':
          return ok({ content: [{ type: 'text', text: 'わざと失敗しました' }], isError: true })
      }
      return send({ jsonrpc: '2.0', id: m.id, error: { code: -32602, message: 'Unknown tool' } })
    }
    default:
      return send({ jsonrpc: '2.0', id: m.id, error: { code: -32601, message: 'Method not found' } })
  }
})
