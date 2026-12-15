// API・連携（MCP・REST API・トークン・受信 Webhook）
import { useCallback, useEffect, useState } from 'react'
import { del, errorMessage, get, post } from '../api'
import { Icon } from '../components/icons'
import { ErrorBox, Loading, Tabs } from '../components/ui'
import { toast } from '../feedback'
import { fmtDateTime, fmtRelative } from '../format'
import { useSession, useTenant } from '../session'
import { CopyField } from './Automations'

type Client = 'claude-code' | 'claude-desktop' | 'cursor' | 'vscode' | 'other'

export function Developer() {
  const { tid } = useTenant()
  const { me } = useSession()
  const origin = location.origin
  const mcpUrl = `${origin}/api/mcp`
  const [client, setClient] = useState<Client>('claude-code')
  const [tokens, setTokens] = useState<any[] | null>(null)
  const [tokenExpiry, setTokenExpiry] = useState('90')
  const [tokenScope, setTokenScope] = useState('write')
  const [newToken, setNewToken] = useState<string | null>(null)
  const [tools, setTools] = useState<any[] | null>(null)
  const [tokensError, setTokensError] = useState<string | null>(null)
  const [toolsError, setToolsError] = useState<string | null>(null)
  const local = me?.auth_mode === 'none'

  const loadTokens = useCallback(() => {
    setTokensError(null)
    get(`/t/${tid}/tokens`)
      .then((r) => setTokens(r.tokens))
      .catch((e) => setTokensError(errorMessage(e)))
  }, [tid])
  useEffect(loadTokens, [loadTokens])
  const loadTools = useCallback(() => {
    setToolsError(null)
    // ツール一覧は MCP サーバー自身に問い合わせる（ローカルモードならトークン不要）
    const headers: Record<string, string> = { 'content-type': 'application/json' }
    if (newToken) headers.authorization = `Bearer ${newToken}`
    fetch('/api/mcp', { method: 'POST', headers, body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/list' }) })
      .then((r) => r.json())
      .then((r) => {
        if (r.error) throw new Error(r.error.message ?? 'ツール一覧を取得できませんでした')
        setTools(r.result?.tools ?? [])
      })
      .catch((e) => setToolsError(errorMessage(e)))
  }, [newToken])
  useEffect(loadTools, [loadTools])

  const createToken = async () => {
    try {
      const r = await post(`/t/${tid}/tokens`, { name: `AI エージェント ${new Date().toLocaleDateString('ja-JP')}`, expires_in_days: tokenExpiry === '' ? null : Number(tokenExpiry), scope: tokenScope })
      setNewToken(r.token)
      loadTokens()
      toast.success('API トークンを発行しました。この画面でだけ表示されます')
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }
  const tok = newToken ?? 'gos_xxxxxxxx（下で発行したトークン）'
  const header = local && !newToken ? '' : ` --header "Authorization: Bearer ${tok}"`
  const snippets: Record<Client, { title: string; where: string; code: string }> = {
    'claude-code': {
      title: 'Claude Code',
      where: 'ターミナルで実行',
      code: `claude mcp add --transport http genba-os ${mcpUrl}${header}`,
    },
    'claude-desktop': {
      title: 'Claude Desktop',
      where: '設定 → 開発者 → 構成を編集（claude_desktop_config.json）',
      code: JSON.stringify(
        { mcpServers: { 'genba-os': { command: 'npx', args: ['-y', 'mcp-remote', mcpUrl, ...(local && !newToken ? [] : ['--header', `Authorization: Bearer ${tok}`])] } } },
        null,
        2,
      ),
    },
    cursor: {
      title: 'Cursor',
      where: '.cursor/mcp.json',
      code: JSON.stringify({ mcpServers: { 'genba-os': { url: mcpUrl, ...(local && !newToken ? {} : { headers: { Authorization: `Bearer ${tok}` } }) } } }, null, 2),
    },
    vscode: {
      title: 'VS Code（Copilot）',
      where: '.vscode/mcp.json',
      code: JSON.stringify({ servers: { 'genba-os': { type: 'http', url: mcpUrl, ...(local && !newToken ? {} : { headers: { Authorization: `Bearer ${tok}` } }) } } }, null, 2),
    },
    other: {
      title: 'Dify / n8n / その他',
      where: 'MCP クライアント（Streamable HTTP）の設定',
      code: `URL: ${mcpUrl}\nTransport: Streamable HTTP（JSON-RPC 2.0）\nHeader: Authorization: Bearer ${tok}`,
    },
  }
  const sn = snippets[client]

  return (
    <div className="page wide">
      <div className="page-head">
        <div>
          <h1>
            <Icon name="link" size={22} /> API・連携
          </h1>
          <p className="muted">AI エージェント（MCP）、外部システム（REST API）、ノーコード自動化ツールから現場OSを操作できます。</p>
        </div>
      </div>

      <section className="panel stack">
        <h2>
          <Icon name="sparkles" size={18} /> AI エージェントから使う（MCP）
        </h2>
        <p className="small">
          Claude・Cursor・Copilot などの AI に「経費精算アプリで今月の未承認を一覧して」「この内容で問い合わせを登録して」と頼めるようになります。AI はあなたの権限の範囲で、アプリの構造を調べ、レコードを検索・登録・更新し、承認フローを進めます。
        </p>
        <CopyField value={mcpUrl} />
        <Tabs<Client>
          tabs={Object.entries(snippets).map(([k, v]) => [k as Client, v.title])}
          value={client}
          onChange={setClient}
        />
        <div className="small muted">{sn.where}</div>
        <div className="code-block">
          <pre>{sn.code}</pre>
          <button className="btn small" onClick={() => navigator.clipboard.writeText(sn.code).then(() => toast.success('コピーしました'))}>
            <Icon name="copy" size={14} /> コピー
          </button>
        </div>
        {local && !newToken && <p className="help">ログインなしモードでは、このPCからの接続はトークンなしで使えます。他のPCやクラウドの AI から使う場合はトークンを発行してください。</p>}
        <details>
          <summary>
            使えるツール（{tools?.length ?? '…'}）
          </summary>
          {toolsError ? (
            <ErrorBox error={toolsError} onRetry={loadTools} />
          ) : tools === null ? (
            <Loading />
          ) : (
            <div className="table-wrap">
              <table className="table">
                <tbody>
                  {tools.map((t) => (
                    <tr key={t.name}>
                      <td className="nowrap">
                        <code>{t.name}</code>
                        {t.annotations?.readOnlyHint && <span className="tag">読み取り</span>}
                        {t.annotations?.destructiveHint && <span className="tag danger-tag">削除</span>}
                      </td>
                      <td>{t.description}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </details>
      </section>

      <section className="panel stack">
        <h2>
          <Icon name="plug" size={18} /> 現場OS から外部サービスを使う
        </h2>
        <p className="small">
          逆方向の連携です。Chatwork・LINE・Slack・Teams・Google Chat・kintone・Backlog・Notion・GitHub・Google スプレッドシート、郵便番号・祝日・インボイス登録番号などの無料 API、
          freee・kintone・Backlog などの公式 MCP サーバーを登録すると、自動化のステップや AI アシスタントから呼び出せます。登録した連携先は、上の MCP の <code>list_connections</code> /{' '}
          <code>call_connection</code> で外部の AI エージェントからも使えます（「AI からの利用を許可」したものだけ）。
        </p>
        <div>
          <a className="btn" href={`#/t/${tid}/integrations`}>
            <Icon name="plug" size={15} /> 外部連携を開く
          </a>
        </div>
      </section>

      <section className="panel stack">
        <h2>
          <Icon name="lock" size={18} /> API トークン
        </h2>
        <p className="small muted">トークンはこの組織専用で、発行した人の権限で動きます。漏れた場合はすぐ削除してください。</p>
        {newToken && (
          <div className="ok-box stack tight">
            <b>新しいトークン（この画面を離れると二度と表示されません）</b>
            <CopyField value={newToken} />
          </div>
        )}
        <div className="row">
          <label>
            スコープ
            <select value={tokenScope} onChange={(e) => setTokenScope(e.target.value)} aria-label="スコープ">
              <option value="write">読み書き</option>
              <option value="read">読み取り専用</option>
            </select>
          </label>
          <label>
            有効期限
            <select value={tokenExpiry} onChange={(e) => setTokenExpiry(e.target.value)}>
              <option value="30">30日</option>
              <option value="90">90日</option>
              <option value="365">365日</option>
              <option value="">無期限</option>
            </select>
          </label>
          <button className="btn primary" onClick={createToken}>
            <Icon name="plus" size={16} /> トークンを発行
          </button>
        </div>
        <ErrorBox error={tokensError} onRetry={loadTokens} />
        {tokens === null ? (
          !tokensError && <Loading />
        ) : (
          tokens.length > 0 && (
            <div className="table-wrap">
              <table className="table">
                <thead>
                  <tr>
                    <th>名前</th>
                    <th>スコープ</th>
                    <th>作成</th>
                    <th>最終利用</th>
                    <th>有効期限</th>
                    <th></th>
                  </tr>
                </thead>
                <tbody>
                  {tokens.map((t) => (
                    <tr key={t.id}>
                      <td>{t.name}</td>
                      <td className="nowrap">{t.scope === 'read' ? '読み取り専用' : '読み書き'}</td>
                      <td className="nowrap">{fmtDateTime(t.created_at)}</td>
                      <td className="nowrap">{t.last_used_at ? fmtRelative(t.last_used_at) : '未使用'}</td>
                      <td className="nowrap">{t.expires_at ? fmtDateTime(t.expires_at) : '無期限'}</td>
                      <td>
                        <button
                          className="btn small ghost danger"
                          onClick={async () => {
                            await del(`/t/${tid}/tokens/${t.id}`)
                            toast.success('削除しました')
                            loadTokens()
                          }}
                        >
                          削除
                        </button>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )
        )}
      </section>

      <section className="panel stack">
        <h2>
          <Icon name="grid" size={18} /> REST API
        </h2>
        <div className="row wrap">
          <a className="btn" href="/api/openapi.json" target="_blank" rel="noreferrer">
            <Icon name="download" size={15} /> OpenAPI 仕様（JSON）
          </a>
          <a className="btn" href="/api/llms.txt" target="_blank" rel="noreferrer">
            <Icon name="sparkles" size={15} /> AI 向けガイド（llms.txt）
          </a>
        </div>
        <div className="small">組織 ID: <code>{tid}</code></div>
        <div className="code-block">
          <pre>{`# アプリ一覧
curl -H "Authorization: Bearer ${tok}" ${origin}/api/t/${tid}/apps

# レコード検索（金額 1万円以上）
curl -G -H "Authorization: Bearer ${tok}" ${origin}/api/t/${tid}/apps/1/records \\
  --data-urlencode 'filters=[{"field":"amount","op":"gte","value":10000}]'

# レコード登録
curl -X POST -H "Authorization: Bearer ${tok}" -H "Content-Type: application/json" \\
  -d '{"values":{"title":"API から登録"}}' ${origin}/api/t/${tid}/apps/1/records`}</pre>
        </div>
        <p className="help">
          n8n・Make・Zapier などからは HTTP リクエストでこの API を呼び出せます。逆に外部から現場OSの処理を起動したい場合は、<a href={`#/t/${tid}/automations`}>自動化</a> のトリガー「外部から呼び出し」で専用 URL を発行します。レコードの変更を外部に送るには、アプリ設定の Webhook か、自動化の「HTTP リクエスト」を使います。
        </p>
      </section>
    </div>
  )
}
