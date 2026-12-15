// 外部連携: 日本の業務でよく使うサービス（Chatwork・LINE・Slack・Teams・kintone・Backlog・freee など）と
// 外部 MCP サーバーへの接続を、組織で一度だけ登録して自動化・AI アシスタント・MCP から使う
import { useCallback, useEffect, useMemo, useState } from 'react'
import { del, errorMessage, get, post, put } from '../api'
import { Icon } from '../components/icons'
import { Empty, ErrorBox, Loading, Modal } from '../components/ui'
import { confirmDialog, toast } from '../feedback'
import { fmtRelative } from '../format'
import { useTenant } from '../session'
import type { Connection, ConnectionOp, ConnectorDef, ConnectorParam } from '../types'

interface Catalog {
  categories: { id: string; label: string }[]
  connectors: ConnectorDef[]
  stdio_allowed: boolean
  private_allowed: boolean
}

// ============================================================ データ取得（自動化エディターと共用）

let catalogCache: Promise<Catalog> | null = null
export function loadCatalog(tid: string): Promise<Catalog> {
  if (!catalogCache) catalogCache = get<Catalog>(`/t/${tid}/integrations/catalog`).catch((e) => ((catalogCache = null), Promise.reject(e)))
  return catalogCache
}

export function useConnections() {
  const { tid } = useTenant()
  const [list, setList] = useState<Connection[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const reload = useCallback(() => {
    setError(null)
    get<{ connections: Connection[] }>(`/t/${tid}/connections`)
      .then((r) => setList(r.connections))
      .catch((e) => setError(errorMessage(e)))
  }, [tid])
  useEffect(reload, [reload])
  return { list, reload, error }
}

/** 結果のうち、後のステップで {{steps.N.…}} として使える主な値 */
export function outputHints(conn: Connection | undefined, op: string | undefined): string[] {
  if (!conn) return []
  const special: Record<string, string[]> = {
    'zipcode/lookup': ['address', 'prefecture', 'city', 'town', 'found'],
    'holidays/check': ['is_holiday', 'name', 'weekday', 'date'],
    'invoice/lookup': ['found', 'name', 'address', 'registration_date'],
    'chatwork/send_message': ['body.message_id'],
    'kintone/add_record': ['body.id'],
    'backlog/add_issue': ['body.issueKey', 'body.id'],
    'github/create_issue': ['body.html_url', 'body.number'],
  }
  return special[`${conn.connector}/${op}`] ?? (conn.kind === 'mcp' ? ['text', 'json'] : ['body', 'status'])
}

// ============================================================ パラメーター入力（試し実行・自動化ステップで共用）

/** MCP ツールの inputSchema を、画面の入力欄の定義に変換する */
function schemaParams(schema: any): ConnectorParam[] | null {
  const props = schema?.properties
  if (!props || typeof props !== 'object') return null
  const req: string[] = Array.isArray(schema.required) ? schema.required : []
  return Object.entries<any>(props).map(([key, p]) => {
    const t = Array.isArray(p?.type) ? p.type.find((x: string) => x !== 'null') : p?.type
    const type = Array.isArray(p?.enum) ? 'select' : t === 'object' || t === 'array' ? 'json' : t === 'boolean' ? 'boolean' : t === 'number' || t === 'integer' ? 'number' : (p?.description ?? '').length > 80 ? 'textarea' : 'text'
    return { key, label: p?.title ?? key, required: req.includes(key), type, placeholder: p?.description ?? '', options: p?.enum?.map(String), default: undefined }
  })
}

export function paramsOf(op: ConnectionOp | undefined): ConnectorParam[] | null {
  if (!op) return []
  if (op.params) return op.params
  return schemaParams(op.input_schema)
}

function JsonInput({ value, onChange, placeholder, rows = 3 }: { value: any; onChange: (v: any) => void; placeholder?: string; rows?: number }) {
  const text = value === undefined || value === null ? '' : typeof value === 'string' ? value : JSON.stringify(value, null, 2)
  const [draft, setDraft] = useState(text)
  useEffect(() => setDraft(text), [text])
  return (
    <textarea
      rows={rows}
      className="mono"
      value={draft}
      placeholder={placeholder}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={() => {
        const t = draft.trim()
        if (!t) return onChange(undefined)
        try {
          onChange(JSON.parse(t))
        } catch {
          onChange(t) // そのまま渡し、実行時に JSON として解釈できなければエラーにする
        }
      }}
    />
  )
}

export function ParamsForm({ op, value, onChange }: { op: ConnectionOp | undefined; value: Record<string, any>; onChange: (v: Record<string, any>) => void }) {
  const params = paramsOf(op)
  if (!op) return null
  // スキーマから入力欄を作れないツールは、引数全体を JSON で書く
  if (params === null) return <JsonInput value={value} onChange={(v) => onChange(v && typeof v === 'object' ? v : {})} placeholder='{"key": "value"}' rows={4} />
  if (!params.length) return <p className="small muted">パラメーターはありません</p>
  const set = (k: string, v: any) => {
    const next = { ...value }
    if (v === undefined || v === '') delete next[k]
    else next[k] = v
    onChange(next)
  }
  return (
    <div className="param-form">
      {params.map((p) => {
        const v = value[p.key]
        const ph = p.placeholder || (p.default ? `既定: ${p.default}` : '')
        let input
        switch (p.type) {
          case 'textarea':
            input = <textarea rows={3} value={v ?? ''} onChange={(e) => set(p.key, e.target.value)} placeholder={ph} />
            break
          case 'json':
            input = <JsonInput value={v} onChange={(x) => set(p.key, x)} placeholder={ph} />
            break
          case 'select':
            input = (
              <select value={v ?? p.default ?? ''} onChange={(e) => set(p.key, e.target.value)}>
                {!p.required && <option value="">（指定しない）</option>}
                {(p.options ?? []).map((o) => (
                  <option key={o} value={o}>
                    {o.includes(':') ? o.split(':').slice(1).join(':') : o}
                  </option>
                ))}
              </select>
            )
            break
          case 'boolean':
            input = (
              <select value={v === undefined ? '' : String(v)} onChange={(e) => set(p.key, e.target.value === '' ? undefined : e.target.value === 'true')}>
                <option value="">（指定しない）</option>
                <option value="true">はい（true）</option>
                <option value="false">いいえ（false）</option>
              </select>
            )
            break
          case 'number':
            input = (
              <input
                value={v ?? ''}
                placeholder={ph}
                onChange={(e) => {
                  const t = e.target.value
                  set(p.key, t !== '' && !t.includes('{{') && !Number.isNaN(Number(t)) ? Number(t) : t)
                }}
              />
            )
            break
          default:
            input = <input value={v ?? ''} onChange={(e) => set(p.key, e.target.value)} placeholder={ph} />
        }
        return (
          <label key={p.key} className="param-row">
            <span>
              {p.label}
              {p.required && <span className="req">*</span>}
              {p.label !== p.key && <code className="param-key">{p.key}</code>}
            </span>
            {input}
          </label>
        )
      })}
    </div>
  )
}

// ============================================================ 画面

export function Integrations() {
  const { tid, isAdmin } = useTenant()
  const [catalog, setCatalog] = useState<Catalog | null>(null)
  const [error, setError] = useState<string | null>(null)
  const { list, reload, error: listError } = useConnections()
  const [cat, setCat] = useState('all')
  const [q, setQ] = useState('')
  const [editing, setEditing] = useState<{ def: ConnectorDef; conn?: Connection } | null>(null)
  const [trying, setTrying] = useState<Connection | null>(null)
  const [testing, setTesting] = useState<number | null>(null)

  const loadCat = useCallback(() => {
    setError(null)
    loadCatalog(tid)
      .then(setCatalog)
      .catch((e) => setError(errorMessage(e)))
  }, [tid])
  useEffect(loadCat, [loadCat])

  const defOf = (id: string) => catalog?.connectors.find((c) => c.id === id)
  const shown = useMemo(() => {
    const s = q.trim().toLowerCase()
    return (catalog?.connectors ?? []).filter((c) => (cat === 'all' || c.category === cat) && (!s || `${c.name} ${c.desc}`.toLowerCase().includes(s)))
  }, [catalog, cat, q])

  const runTest = async (c: Connection) => {
    setTesting(c.id)
    try {
      const r = await post(`/t/${tid}/connections/${c.id}/test`)
      if (r.ok) toast.success(c.kind === 'mcp' ? `接続できました（ツール ${r.connection.operations.length} 個）` : '接続できました')
      else toast.error(`接続できませんでした: ${r.error}`)
      reload()
    } catch (e) {
      toast.error(errorMessage(e))
    } finally {
      setTesting(null)
    }
  }
  const remove = async (c: Connection) => {
    if (!(await confirmDialog({ title: `連携先「${c.name}」を削除しますか？`, message: 'この連携先を使っている自動化のステップは失敗するようになります。', confirmLabel: '削除する', danger: true }))) return
    try {
      await del(`/t/${tid}/connections/${c.id}`)
      toast.success('削除しました')
      reload()
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }

  if (error) return <div className="page wide"><ErrorBox error={error} onRetry={loadCat} /></div>
  if (listError && !list) return <div className="page wide"><ErrorBox error={listError} onRetry={reload} /></div>
  if (!catalog || !list) return <div className="page wide"><Loading /></div>

  return (
    <div className="page wide">
      <div className="page-head">
        <div>
          <h1>
            <Icon name="plug" size={22} /> 外部連携
          </h1>
          <p className="muted">
            Chatwork・LINE・Teams・kintone・Backlog・freee などのサービスや MCP サーバーを一度登録すれば、<a href={`#/t/${tid}/automations`}>自動化</a>のステップ「外部サービス連携」・AI アシスタント・
            <a href={`#/t/${tid}/developer`}>MCP</a> から同じ接続を使えます。認証情報はこの組織のデータベースにだけ保存され、画面や実行履歴には表示されません。
          </p>
        </div>
      </div>

      <section className="panel stack">
        <h2>
          <Icon name="link" size={18} /> 登録済みの連携先（{list.length}）
        </h2>
        {!isAdmin && <p className="help">連携先の登録・変更は組織の管理者が行います。自動化では、ここにある連携先を選んで使えます。</p>}
        {list.length === 0 ? (
          <Empty icon="plug">まだ登録されていません。下の一覧から連携したいサービスを選んでください。</Empty>
        ) : (
          <ul className="conn-list">
            {list.map((c) => (
              <li key={c.id}>
                <span className="conn-icon">
                  <Icon name={c.icon || 'link'} />
                </span>
                <div className="grow">
                  <div className="row tight wrap">
                    <b>{c.name}</b>
                    <span className="tag">{c.connector_name}</span>
                    <span className={'tag kind-' + c.kind}>{c.kind === 'mcp' ? `MCP${c.transport === 'stdio' ? '（コマンド）' : ''}` : 'API'}</span>
                    {c.allow_agents && <span className="tag ai-tag">AI から利用可</span>}
                  </div>
                  <div className="small muted">
                    {c.last_test_ok === null ? (
                      '未テスト'
                    ) : c.last_test_ok ? (
                      <span className="ok-text">
                        接続OK{c.kind === 'mcp' && `・ツール ${c.operations.length} 個`}（{fmtRelative(c.last_test_at!)}）
                      </span>
                    ) : (
                      <span className="field-error" title={c.last_error ?? ''}>
                        接続エラー: {(c.last_error ?? '').slice(0, 120)}
                      </span>
                    )}
                  </div>
                </div>
                {isAdmin && (
                  <div className="row tight">
                    <button className="btn small" disabled={testing === c.id} onClick={() => runTest(c)}>
                      {testing === c.id ? '確認中…' : '接続テスト'}
                    </button>
                    <button className="btn small" onClick={() => setTrying(c)} disabled={c.kind === 'mcp' && !c.operations.length} title={c.kind === 'mcp' && !c.operations.length ? '先に接続テストでツール一覧を取得してください' : ''}>
                      試しに実行
                    </button>
                    <button className="icon-btn" title="編集" onClick={() => defOf(c.connector) && setEditing({ def: defOf(c.connector)!, conn: c })}>
                      <Icon name="edit" size={16} />
                    </button>
                    <button className="icon-btn" title="削除" onClick={() => remove(c)}>
                      <Icon name="trash" size={16} />
                    </button>
                  </div>
                )}
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="panel stack">
        <div className="row wrap" style={{ justifyContent: 'space-between' }}>
          <h2 style={{ margin: 0 }}>
            <Icon name="grid" size={18} /> 連携できるサービス
          </h2>
          <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="サービス名で探す" style={{ maxWidth: 240 }} />
        </div>
        <div className="chip-row">
          {[{ id: 'all', label: 'すべて' }, ...catalog.categories].map((c) => (
            <button key={c.id} className={'cat-chip' + (cat === c.id ? ' active' : '')} onClick={() => setCat(c.id)}>
              {c.label}
            </button>
          ))}
        </div>
        {!catalog.stdio_allowed && (
          <p className="help">
            このサーバーでは「コマンド起動型」の MCP サーバー（kintone・freee・Backlog などの公式 MCP）は無効です。サーバー管理者が <code>GENBA_MCP_ALLOW_STDIO=true</code> を設定すると使えます（このPCを1人で使っている間は、設定なしで使えます）。
          </p>
        )}
        {catalog.categories
          .filter((c) => shown.some((x) => x.category === c.id))
          .map((c) => (
            <div key={c.id} className="stack tight">
              <div className="bp-cat">{c.label}</div>
              <div className="bp-grid">
                {shown
                  .filter((x) => x.category === c.id)
                  .map((d) => {
                    const disabled = !isAdmin || (d.transport === 'stdio' && !catalog.stdio_allowed)
                    const count = list.filter((x) => x.connector === d.id).length
                    return (
                      <button key={d.id} className="bp-card conn-card" disabled={disabled} onClick={() => setEditing({ def: d })} title={!isAdmin ? '登録は組織の管理者が行います' : ''}>
                        <div className="row tight" style={{ width: '100%' }}>
                          <Icon name={d.icon || 'link'} />
                          <b className="grow">{d.name}</b>
                          <span className={'tag kind-' + d.kind}>{d.kind === 'mcp' ? 'MCP' : 'API'}</span>
                        </div>
                        <span className="small muted">{d.desc}</span>
                        <span className="small conn-pricing">{d.pricing}</span>
                        {count > 0 && <span className="small ok-text">登録済み（{count}）</span>}
                      </button>
                    )
                  })}
              </div>
            </div>
          ))}
      </section>

      {editing && (
        <ConnectionModal
          def={editing.def}
          conn={editing.conn}
          privateAllowed={catalog.private_allowed}
          onClose={() => setEditing(null)}
          onSaved={(c) => {
            setEditing(null)
            reload()
            runTest(c)
          }}
        />
      )}
      {trying && <TryModal conn={trying} onClose={() => setTrying(null)} />}
    </div>
  )
}

function ConnectionModal({ def, conn, privateAllowed, onClose, onSaved }: { def: ConnectorDef; conn?: Connection; privateAllowed: boolean; onClose: () => void; onSaved: (c: Connection) => void }) {
  const { tid } = useTenant()
  const [name, setName] = useState(conn?.name ?? def.name)
  const [config, setConfig] = useState<Record<string, string>>(conn?.config ?? {})
  const [secrets, setSecrets] = useState<Record<string, string>>({})
  const [clear, setClear] = useState<string[]>([])
  const [allowAgents, setAllowAgents] = useState(conn?.allow_agents ?? false)
  const [busy, setBusy] = useState(false)
  const [err, setErr] = useState<string | null>(null)

  const save = async () => {
    setBusy(true)
    setErr(null)
    try {
      const body = { name, connector: def.id, config, secrets, clear_secrets: clear, allow_agents: allowAgents }
      const r: Connection = conn ? await put(`/t/${tid}/connections/${conn.id}`, body) : await post(`/t/${tid}/connections`, body)
      toast.success(conn ? '保存しました' : '登録しました。接続を確認しています…')
      onSaved(r)
    } catch (e) {
      setErr(errorMessage(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <Modal
      title={conn ? `${def.name} の連携設定` : `${def.name} と連携`}
      onClose={onClose}
      wide
      footer={
        <>
          <button className="btn" onClick={onClose}>
            キャンセル
          </button>
          <button className="btn primary" onClick={save} disabled={busy}>
            {busy ? '保存中…' : conn ? '保存して接続テスト' : '登録して接続テスト'}
          </button>
        </>
      }
    >
      <div className="stack">
        <p className="small">
          {def.desc}
          <br />
          <span className="muted">
            {def.kind === 'mcp' ? (def.transport === 'stdio' ? 'MCP サーバーをこの PC でコマンドとして起動します。' : 'リモートの MCP サーバーに接続します。') + '登録後、接続テストでツールの一覧を取得します。' : ''}
            料金: {def.pricing}
          </span>
          {def.docs && (
            <>
              {' '}
              <a href={def.docs} target="_blank" rel="noreferrer">
                公式ドキュメント
              </a>
            </>
          )}
        </p>
        {def.setup && (
          <div className="info-box small">
            <b>事前の準備</b>
            <pre className="setup-pre">{def.setup}</pre>
          </div>
        )}
        <label>
          この連携先の名前
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder="例: 営業部の Chatwork" />
        </label>
        {def.fields.map((f) => {
          const isSet = conn?.secrets_set.includes(f.key) && !clear.includes(f.key)
          const ph = f.secret && isSet ? '設定済み（変更する場合だけ入力）' : f.placeholder
          const val = f.secret ? secrets[f.key] ?? '' : config[f.key] ?? ''
          const setVal = (v: string) => (f.secret ? setSecrets({ ...secrets, [f.key]: v }) : setConfig({ ...config, [f.key]: v }))
          return (
            <label key={f.key}>
              <span>
                {f.label}
                {f.required && <span className="req">*</span>}
                {f.secret && (
                  <span className="tag" style={{ marginLeft: 6 }}>
                    <Icon name="lock" size={11} /> 伏せ字で保存
                  </span>
                )}
              </span>
              {f.kind === 'lines' ? (
                <textarea rows={3} className="mono" value={val} onChange={(e) => setVal(e.target.value)} placeholder={ph} />
              ) : (
                <input type={f.secret && f.kind !== 'url' ? 'password' : 'text'} autoComplete="off" value={val} onChange={(e) => setVal(e.target.value)} placeholder={ph} />
              )}
              {f.help && <span className="help">{f.help}</span>}
              {f.kind === 'url' && privateAllowed && <span className="help">社内ネットワークの http:// も指定できます</span>}
              {f.secret && isSet && !f.required && (
                <button type="button" className="link-btn small" style={{ alignSelf: 'flex-start' }} onClick={() => setClear([...clear, f.key])}>
                  設定済みの値を消す
                </button>
              )}
            </label>
          )
        })}
        <label className="check">
          <input type="checkbox" checked={allowAgents} onChange={(e) => setAllowAgents(e.target.checked)} />
          <span>
            AI からの利用を許可する
            <span className="help" style={{ display: 'block' }}>
              AI アシスタントや MCP で接続した AI エージェント（Claude など）が、この連携先の操作（{def.kind === 'mcp' ? 'ツール' : 'メッセージ送信など'}）を実行できるようになります。認証情報そのものは AI に渡りません。実行は監査ログに残ります。
            </span>
          </span>
        </label>
        <ErrorBox error={err} />
      </div>
    </Modal>
  )
}

function TryModal({ conn, onClose }: { conn: Connection; onClose: () => void }) {
  const { tid } = useTenant()
  const [op, setOp] = useState(conn.operations.find((o) => o.readonly)?.id ?? conn.operations[0]?.id ?? '')
  const [args, setArgs] = useState<Record<string, any>>({})
  const [busy, setBusy] = useState(false)
  const [res, setRes] = useState<{ ok: boolean; result?: any; error?: string; ms: number } | null>(null)
  const cur = conn.operations.find((o) => o.id === op)

  const run = async () => {
    setBusy(true)
    setRes(null)
    try {
      setRes(await post(`/t/${tid}/connections/${conn.id}/call`, { op, args }))
    } catch (e) {
      setRes({ ok: false, error: errorMessage(e), ms: 0 })
    } finally {
      setBusy(false)
    }
  }

  return (
    <Modal
      title={`${conn.name} を試しに実行`}
      onClose={onClose}
      wide
      footer={
        <>
          <button className="btn" onClick={onClose}>
            閉じる
          </button>
          <button className="btn primary" onClick={run} disabled={busy || !op}>
            {busy ? '実行中…' : '実行'}
          </button>
        </>
      }
    >
      <div className="stack">
        <label>
          {conn.kind === 'mcp' ? 'ツール' : '操作'}
          <select
            value={op}
            onChange={(e) => {
              setOp(e.target.value)
              setArgs({})
              setRes(null)
            }}
          >
            {conn.operations.map((o) => (
              <option key={o.id} value={o.id}>
                {o.label}
                {o.label !== o.id ? `（${o.id}）` : ''}
                {o.readonly ? '' : ' ✎'}
              </option>
            ))}
          </select>
        </label>
        {cur?.desc && <p className="small muted">{cur.desc}</p>}
        {cur && !cur.readonly && <p className="warn-text small">この操作は実際にデータの送信・変更を行います（✎）。</p>}
        <ParamsForm op={cur} value={args} onChange={setArgs} />
        {res && (
          <div className={res.ok ? 'ok-box stack tight' : 'error-box'}>
            <b>
              {res.ok ? '成功' : '失敗'}（{res.ms} ms）
            </b>
            {res.ok ? <pre className="result-pre">{JSON.stringify(res.result, null, 2)}</pre> : <div>{res.error}</div>}
          </div>
        )}
      </div>
    </Modal>
  )
}

// ============================================================ 自動化のステップ設定

export function ConnectorStepConfig({ config, onChange }: { config: any; onChange: (c: any) => void }) {
  const { tid, isAdmin } = useTenant()
  const { list, reload, error } = useConnections()
  const c = config ?? {}
  const conn = list?.find((x) => x.id === c.connection_id)
  const candidates = (list ?? []).filter((x) => !c.connector || x.connector === c.connector)

  // テンプレートから作ったステップ: 種類が合う連携先が1つだけなら自動で選ぶ
  useEffect(() => {
    if (!c.connection_id && c.connector && candidates.length === 1) onChange({ ...c, connection_id: candidates[0].id })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [list])

  if (error && !list) return <ErrorBox error={error} onRetry={reload} />
  if (!list) return <Loading />
  const op = conn?.operations.find((o) => o.id === c.op)
  const hints = outputHints(conn, c.op)
  return (
    <div className="stack tight">
      {list.length === 0 || (c.connector && candidates.length === 0) ? (
        <p className="warn-text">
          {c.connector ? 'この種類の連携先がまだ登録されていません。' : '連携先がまだ登録されていません。'}
          <a href={`#/t/${tid}/integrations`} target="_blank" rel="noreferrer">
            外部連携
          </a>
          で{isAdmin ? '登録してください' : '管理者に登録を依頼してください'}（登録後、この画面を開き直すと選べます）。
        </p>
      ) : null}
      <div className="row tight wrap">
        <select
          className="grow"
          value={c.connection_id ?? ''}
          onChange={(e) => {
            const id = Number(e.target.value) || undefined
            const next = list.find((x) => x.id === id)
            // 同じ操作がある連携先に切り替えたときは、入力済みのパラメーターを残す
            const keep = next?.operations.some((o) => o.id === c.op)
            onChange({ ...c, connection_id: id, connector: next?.connector ?? c.connector, op: keep ? c.op : '', args: keep ? c.args : {} })
          }}
        >
          <option value="">連携先を選択</option>
          {(c.connector && candidates.length ? candidates : list).map((x) => (
            <option key={x.id} value={x.id}>
              {x.name}（{x.connector_name}）
            </option>
          ))}
        </select>
        {conn && (
          <select className="grow" value={c.op ?? ''} onChange={(e) => onChange({ ...c, op: e.target.value, args: e.target.value === c.op ? c.args : {} })}>
            <option value="">{conn.kind === 'mcp' ? 'ツールを選択' : '操作を選択'}</option>
            {c.op && !op && <option value={c.op}>{c.op}</option>}
            {conn.operations.map((o) => (
              <option key={o.id} value={o.id}>
                {o.label}
                {o.label !== o.id ? `（${o.id}）` : ''}
              </option>
            ))}
          </select>
        )}
      </div>
      {conn?.kind === 'mcp' && !conn.operations.length && <p className="warn-text small">ツール一覧が未取得です。外部連携の画面で「接続テスト」を実行してください。</p>}
      {op?.desc && <span className="small muted">{op.desc.slice(0, 200)}</span>}
      {conn && op && <ParamsForm op={op} value={c.args ?? {}} onChange={(args) => onChange({ ...c, args })} />}
      {conn && c.op && (
        <span className="help">
          値の中で {'{{変数}}'} が使えます。結果は後のステップで {hints.map((h) => `{{steps.N.${h}}}`).join(' ')} として使えます。
        </span>
      )}
    </div>
  )
}
