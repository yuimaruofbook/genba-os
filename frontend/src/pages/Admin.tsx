// 管理コンソール（概要・自動化の実行履歴・シークレット・AI 設定・AI ログ・システム情報）
import { useCallback, useEffect, useState } from 'react'
import { del, errorMessage, get, post, put } from '../api'
import { Icon } from '../components/icons'
import { ErrorBox, Loading, Tabs } from '../components/ui'
import { confirmDialog, toast } from '../feedback'
import { fmtDateTime, fmtRelative, fmtSize } from '../format'
import { navigate } from '../router'
import { useTenant } from '../session'
import type { RunLog } from '../types'
import { RunModal, StatusBadge } from './Automations'

type Tab = 'overview' | 'runs' | 'secrets' | 'ai' | 'ailogs' | 'system'

export function Admin({ query }: { query: URLSearchParams }) {
  const { tid, isAdmin } = useTenant()
  const tab = (query.get('tab') as Tab) || 'overview'
  if (!isAdmin) return <ErrorBox error="管理コンソールは組織の管理者のみ利用できます" />
  return (
    <div className="page wide">
      <div className="page-head">
        <h1>
          <Icon name="settings" size={22} /> 管理コンソール
        </h1>
        <div className="row">
          <a className="btn ghost" href={`#/t/${tid}/org`}>
            <Icon name="users" size={16} /> メンバー・グループ
          </a>
          <a className="btn ghost" href={`#/t/${tid}/developer`}>
            <Icon name="link" size={16} /> API・連携
          </a>
        </div>
      </div>
      <Tabs<Tab>
        tabs={[['overview', '概要'], ['runs', '自動化の実行履歴'], ['secrets', 'シークレット'], ['ai', 'AI 設定'], ['ailogs', 'AI ログ'], ['system', 'システム']]}
        value={tab}
        onChange={(t) => navigate(`/t/${tid}/admin?tab=${t}`)}
      />
      {tab === 'overview' && <Overview />}
      {tab === 'runs' && <Runs />}
      {tab === 'secrets' && <Secrets />}
      {tab === 'ai' && <AiSettings />}
      {tab === 'ailogs' && <AiLogs />}
      {tab === 'system' && <System />}
    </div>
  )
}

function useOverview() {
  const { tid } = useTenant()
  const [v, setV] = useState<any>(null)
  const [error, setError] = useState<string | null>(null)
  const load = useCallback(() => {
    setError(null)
    get(`/t/${tid}/admin/overview`).then(setV).catch((e) => setError(errorMessage(e)))
  }, [tid])
  useEffect(load, [load])
  return { v, error, load }
}

function Overview() {
  const { tid } = useTenant()
  const { v, error, load } = useOverview()
  const [run, setRun] = useState<number | null>(null)
  if (error) return <ErrorBox error={error} onRetry={load} />
  if (!v) return <Loading />
  const runs = v.runs_24h ?? {}
  const maxAct = Math.max(1, ...v.activity.map((a: any) => a.created))
  const days = Array.from({ length: 14 }, (_, i) => {
    const d = new Date(Date.now() - (13 - i) * 86400000)
    const key = d.toISOString().slice(0, 10)
    return { key, label: `${d.getMonth() + 1}/${d.getDate()}`, n: v.activity.find((a: any) => a.date === key)?.created ?? 0 }
  })
  const cards: [string, string, string | number, string?][] = [
    ['list', 'レコード', v.counts.records.toLocaleString()],
    ['grid', 'アプリ', v.counts.apps],
    ['users', 'メンバー', v.counts.members, `グループ ${v.counts.groups}`],
    ['zap', '自動化', `${v.counts.automations_enabled} / ${v.counts.automations}`, '有効 / 全体'],
    ['check', '24時間の実行', (runs.success ?? 0) + (runs.failed ?? 0) + (runs.skipped ?? 0), `成功 ${runs.success ?? 0} ・ 失敗 ${runs.failed ?? 0}`],
    ['paperclip', '保存容量', fmtSize((v.storage.db_bytes ?? 0) + (v.storage.files_dir_bytes ?? 0)), `添付 ${v.counts.files}件`],
  ]
  return (
    <div className="stack">
      <div className="stat-row">
        {cards.map(([icon, label, value, sub]) => (
          <div key={label} className="stat-card">
            <span className="stat-icon">
              <Icon name={icon} />
            </span>
            <div>
              <div className="stat-label">{label}</div>
              <div className="stat-value">{value}</div>
              {sub && <div className="muted small">{sub}</div>}
            </div>
          </div>
        ))}
      </div>
      {((runs.failed ?? 0) > 0 || v.webhook_failures_24h > 0 || v.outbox_pending > 20) && (
        <div className="alert-row">
          {(runs.failed ?? 0) > 0 && (
            <a className="alert" href={`#/t/${tid}/admin?tab=runs`}>
              <Icon name="x" size={16} /> 直近24時間に自動化の失敗が {runs.failed} 件あります
            </a>
          )}
          {v.webhook_failures_24h > 0 && (
            <span className="alert">
              <Icon name="send" size={16} /> Webhook の送信失敗 {v.webhook_failures_24h} 件
            </span>
          )}
          {v.outbox_pending > 20 && (
            <span className="alert warn">
              <Icon name="clock" size={16} /> 配信待ち {v.outbox_pending} 件
            </span>
          )}
        </div>
      )}
      <div className="admin-grid">
        <section className="panel">
          <h2>
            <Icon name="chart" size={17} /> 直近14日のレコード登録
          </h2>
          <div className="spark">
            {days.map((d) => (
              <div key={d.key} className="spark-col" title={`${d.label}: ${d.n}件`}>
                <span className="spark-bar" style={{ height: `${(d.n / maxAct) * 100}%` }} />
                <span className="spark-label">{d.label}</span>
              </div>
            ))}
          </div>
        </section>
        <section className="panel">
          <h2>
            <Icon name="grid" size={17} /> レコードの多いアプリ
          </h2>
          <ul className="rank-list">
            {v.top_apps.map((a: any) => (
              <li key={a.id}>
                <a href={`#/t/${tid}/apps/${a.id}`}>
                  <span className="side-app-icon">{a.icon || '📄'}</span>
                  <span className="grow ellipsis-text">{a.name}</span>
                  <b>{a.records.toLocaleString()}</b>
                </a>
              </li>
            ))}
          </ul>
        </section>
        <section className="panel">
          <h2>
            <Icon name="x" size={17} /> 最近の失敗
          </h2>
          {v.recent_failures.length === 0 ? (
            <p className="muted small">失敗はありません 🎉</p>
          ) : (
            <ul className="run-list">
              {v.recent_failures.map((f: any) => (
                <li key={f.id}>
                  <button onClick={() => setRun(f.id)}>
                    <StatusBadge status="failed" />
                    <span className="grow small">
                      <b>{f.automation}</b>
                      <span className="block muted ellipsis-text">{f.error}</span>
                    </span>
                    <span className="muted small nowrap">{fmtRelative(f.started_at)}</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>
        <section className="panel">
          <h2>
            <Icon name="sparkles" size={17} /> AI・連携
          </h2>
          <dl className="kv">
            <dt>AI</dt>
            <dd>{v.ai.enabled ? `有効（${v.ai.provider === 'anthropic' ? 'Anthropic' : 'OpenAI 互換'} / ${v.ai.model}）` : <a href={`#/t/${tid}/admin?tab=ai`}>未設定</a>}</dd>
            <dt>API トークン</dt>
            <dd>{v.counts.api_tokens} 個</dd>
            <dt>MCP</dt>
            <dd>
              <a href={`#/t/${tid}/developer`}>接続方法を見る</a>
            </dd>
          </dl>
        </section>
      </div>
      {run && <RunModal runId={run} onClose={() => setRun(null)} />}
    </div>
  )
}

function Runs() {
  const { tid } = useTenant()
  const [status, setStatus] = useState('')
  const [runs, setRuns] = useState<RunLog[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [open, setOpen] = useState<number | null>(null)
  const [more, setMore] = useState(false)
  const load = useCallback(
    async (before?: number) => {
      if (!before) setError(null)
      try {
        const r = await get(`/t/${tid}/automation-runs?${status ? `status=${status}&` : ''}${before ? `before=${before}` : ''}`)
        setRuns((old) => (before ? [...(old ?? []), ...r.runs] : r.runs))
        setMore(r.runs.length === 100)
      } catch (e) {
        setError(errorMessage(e))
      }
    },
    [tid, status],
  )
  useEffect(() => {
    load()
  }, [load])
  return (
    <div className="stack">
      <div className="row">
        <select value={status} onChange={(e) => setStatus(e.target.value)} aria-label="状態">
          <option value="">すべての状態</option>
          <option value="success">成功</option>
          <option value="failed">失敗</option>
          <option value="skipped">中止（条件不一致）</option>
          <option value="running">実行中</option>
        </select>
        <button className="btn small ghost" onClick={() => load()}>
          <Icon name="history" size={15} /> 更新
        </button>
      </div>
      <ErrorBox error={error} onRetry={() => load()} />
      {runs === null ? (
        !error && <Loading />
      ) : runs.length === 0 ? (
        <p className="muted">実行履歴はありません</p>
      ) : (
        <div className="table-wrap">
          <table className="table records">
            <thead>
              <tr>
                <th>状態</th>
                <th>自動化</th>
                <th>きっかけ</th>
                <th>対象</th>
                <th>開始</th>
                <th>所要</th>
                <th>エラー</th>
              </tr>
            </thead>
            <tbody>
              {runs.map((r) => (
                <tr key={r.id} onClick={() => setOpen(r.id)}>
                  <td>
                    <StatusBadge status={r.status} />
                  </td>
                  <td>
                    <a href={`#/t/${tid}/automations/${r.automation_id}`} onClick={(e) => e.stopPropagation()}>
                      {r.automation_name ?? `#${r.automation_id}`}
                    </a>
                  </td>
                  <td>{r.event}</td>
                  <td>{r.record_id ? `#${r.record_id}` : '—'}</td>
                  <td className="nowrap">{fmtDateTime(r.started_at)}</td>
                  <td className="num">{r.duration_ms ?? '—'} ms</td>
                  <td className="muted small">{r.error}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {more && runs && (
        <button className="btn small ghost" onClick={() => load(runs[runs.length - 1].id)}>
          さらに読み込む
        </button>
      )}
      {open && <RunModal runId={open} onClose={() => setOpen(null)} />}
    </div>
  )
}

const PRESETS = [
  { label: 'OpenAI', provider: 'openai', base_url: 'https://api.openai.com/v1', model: 'gpt-5-mini', key: true },
  { label: 'Anthropic（Claude）', provider: 'anthropic', base_url: 'https://api.anthropic.com', model: 'claude-sonnet-5-5', key: true },
  { label: 'Ollama（このPC）', provider: 'openai', base_url: 'http://127.0.0.1:11434/v1', model: '', key: false },
  { label: 'LM Studio（このPC）', provider: 'openai', base_url: 'http://127.0.0.1:1234/v1', model: '', key: false },
]

function AiSettings() {
  const { tid, reloadTenant } = useTenant()
  const [s, setS] = useState<any>(null)
  const [error, setError] = useState<string | null>(null)
  const [key, setKey] = useState('')
  const [test, setTest] = useState<any>(null)
  const [busy, setBusy] = useState(false)
  const [models, setModels] = useState<string[]>([])
  const load = useCallback(() => {
    setError(null)
    get(`/t/${tid}/ai/settings`)
      .then(setS)
      .catch((e) => setError(errorMessage(e)))
  }, [tid])
  useEffect(load, [load])
  // Ollama ならインストール済みのモデルを候補に出す（ブラウザから直接 127.0.0.1 に問い合わせ。CSP で拒否される場合は手入力）
  useEffect(() => {
    setModels([])
  }, [s?.base_url])
  if (error && !s) return <ErrorBox error={error} onRetry={load} />
  if (!s) return <Loading />
  const save = async () => {
    setBusy(true)
    try {
      const r = await put(`/t/${tid}/ai/settings`, { enabled: s.enabled, provider: s.provider, base_url: s.base_url, model: s.model, api_key: key || null })
      setS(r)
      setKey('')
      reloadTenant()
      toast.success('AI 設定を保存しました')
    } catch (e) {
      toast.error(errorMessage(e))
    } finally {
      setBusy(false)
    }
  }
  const runTest = async () => {
    setTest({ pending: true })
    setTest(await post(`/t/${tid}/ai/test`).catch((e) => ({ ok: false, error: errorMessage(e) })))
  }
  return (
    <div className="settings-body stack">
      <ErrorBox error={error} onRetry={load} />
      <p className="muted">
        自動化の「AI に依頼」ステップ、説明文からのアプリ作成、自然文でのレコード検索に使う AI を設定します。OpenAI 互換 API（OpenAI・Azure・Ollama・LM Studio・vLLM など）と Anthropic（Claude）に対応しています。
        ローカルの Ollama を使えば、データは外部に送られません。
      </p>
      <div>
        <div className="label-like">よく使う設定</div>
        <div className="row wrap">
          {PRESETS.map((p) => (
            <button key={p.label} className="btn small" onClick={() => setS({ ...s, provider: p.provider, base_url: p.base_url, model: p.model || s.model })}>
              {p.label}
            </button>
          ))}
        </div>
      </div>
      <label className="check">
        <input type="checkbox" checked={s.enabled} onChange={(e) => setS({ ...s, enabled: e.target.checked })} /> AI 連携を有効にする
      </label>
      <div className="row wrap">
        <label>
          方式
          <select value={s.provider} onChange={(e) => setS({ ...s, provider: e.target.value })}>
            <option value="openai">OpenAI 互換（/chat/completions）</option>
            <option value="anthropic">Anthropic Messages API</option>
          </select>
        </label>
        <label className="grow">
          接続先 URL
          <input type="text" value={s.base_url} onChange={(e) => setS({ ...s, base_url: e.target.value })} placeholder={s.provider === 'anthropic' ? 'https://api.anthropic.com' : 'https://api.openai.com/v1'} />
        </label>
      </div>
      <label>
        モデル
        <input type="text" value={s.model} onChange={(e) => setS({ ...s, model: e.target.value })} placeholder="例: gpt-5-mini / claude-sonnet-5-5 / qwen3:8b" list="ai-models" />
        <datalist id="ai-models">
          {models.map((m) => (
            <option key={m} value={m} />
          ))}
        </datalist>
      </label>
      <label>
        API キー {s.has_key && <span className="muted small">（設定済み: {s.api_key_masked}。変更するときだけ入力）</span>}
        <input type="password" autoComplete="off" value={key} onChange={(e) => setKey(e.target.value)} placeholder={s.has_key ? '変更しない場合は空欄' : 'sk-... / ローカルなら不要'} />
      </label>
      <div className="row">
        <button className="btn primary" onClick={save} disabled={busy}>
          保存
        </button>
        <button className="btn" onClick={runTest} disabled={busy}>
          <Icon name="zap" size={15} /> 接続テスト
        </button>
        {test?.pending && <span className="muted small">問い合わせ中…</span>}
        {test && !test.pending && (test.ok ? <span className="ok-text">成功（{test.ms} ms）: {test.reply}</span> : <span className="field-error">{test.error}</span>)}
      </div>
      <p className="help">API キーはこの組織のデータベースにのみ保存され、画面や API には一部を伏せて表示します。</p>
    </div>
  )
}

function System() {
  const { v, error, load } = useOverview()
  if (error) return <ErrorBox error={error} onRetry={load} />
  if (!v) return <Loading />
  const s = v.system
  return (
    <div className="settings-body stack">
      <dl className="kv">
        <dt>バージョン</dt>
        <dd>{s.version}</dd>
        <dt>認証</dt>
        <dd>{s.auth_mode === 'none' ? 'ログインなし（このPC専用のローカルモード）' : 'メールアドレス＋パスワード'}</dd>
        <dt>公開 URL</dt>
        <dd>
          <code>{s.public_url}</code>
        </dd>
        <dt>データの保存先</dt>
        <dd>
          <code className="break">{s.data_dir}</code>
        </dd>
        <dt>メール</dt>
        <dd>{{ off: '送信しない', log: 'ログに出力（開発用）', api: 'メール API で送信' }[s.mail as string] ?? s.mail}</dd>
        <dt>社内ネットワークへの送信</dt>
        <dd>{s.webhook_allow_private ? '許可（GENBA_WEBHOOK_ALLOW_PRIVATE=true）' : '拒否（安全な既定値）'}</dd>
        <dt>データベース</dt>
        <dd>{fmtSize(v.storage.db_bytes)}</dd>
        <dt>添付ファイル</dt>
        <dd>
          {fmtSize(v.storage.files_dir_bytes)}（{v.counts.files}件）
        </dd>
      </dl>
      <Backups />
    </div>
  )
}

// ---------- バックアップ（テナントDBのスナップショット。添付ファイルは含まれません） ----------
function Backups() {
  const { tid } = useTenant()
  const [list, setList] = useState<any[] | null>(null)
  const [lastSuccess, setLastSuccess] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const load = useCallback(() => {
    get(`/t/${tid}/admin/backups`)
      .then((r) => {
        setList(r.backups ?? [])
        setLastSuccess(r.last_success_at ?? r.backups?.[0]?.created_at ?? null)
      })
      .catch((e) => setError(errorMessage(e)))
  }, [tid])
  useEffect(load, [load])
  const create = async () => {
    setBusy(true)
    setError(null)
    try {
      await post(`/t/${tid}/admin/backup`)
      toast.success('バックアップを作成しました')
      load()
    } catch (e) {
      toast.error(errorMessage(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <section className="panel stack">
      <h3>バックアップ</h3>
      <ErrorBox error={error} />
      <p className="muted small">
        テナントのデータベースのスナップショットです（添付ファイルは含まれません）。新しい順に最新14件を保持します。最終成功: {lastSuccess ? fmtDateTime(lastSuccess) : 'まだありません'}
      </p>
      <div className="row">
        <button className="btn primary" onClick={create} disabled={busy}>
          <Icon name="download" size={15} /> 今すぐバックアップ
        </button>
      </div>
      {list === null ? (
        <Loading />
      ) : list.length === 0 ? (
        <p className="muted small">バックアップはまだありません</p>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>日時</th>
                <th>サイズ</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {list.map((b) => (
                <tr key={b.name}>
                  <td className="nowrap">{fmtDateTime(b.created_at)}</td>
                  <td className="num">{fmtSize(b.size)}</td>
                  <td>
                    <a className="btn small ghost" href={`/api/t/${tid}/admin/backups/${b.name}`}>
                      <Icon name="download" size={15} /> ダウンロード
                    </a>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  )
}

// ---------- シークレット（n8n の Credentials に相当。HTTP ステップで {{secrets.名前}} として使う）
function Secrets() {
  const { tid } = useTenant()
  const [list, setList] = useState<any[] | null>(null)
  const [name, setName] = useState('')
  const [value, setValue] = useState('')
  const [error, setError] = useState<string | null>(null)
  const load = useCallback(() => get(`/t/${tid}/secrets`).then((r) => setList(r.secrets)), [tid])
  useEffect(() => {
    load().catch((e) => setError(errorMessage(e)))
  }, [load])
  const save = async () => {
    setError(null)
    try {
      await put(`/t/${tid}/secrets/${encodeURIComponent(name.trim())}`, { value })
      toast.success(`シークレット ${name.trim()} を保存しました`)
      setName('')
      setValue('')
      load()
    } catch (e) {
      setError(errorMessage(e))
    }
  }
  const remove = async (n: string) => {
    if (!(await confirmDialog({ title: `シークレット ${n} を削除しますか？`, message: 'これを使っている自動化の HTTP ステップは失敗するようになります。', danger: true, confirmLabel: '削除' }))) return
    await del(`/t/${tid}/secrets/${encodeURIComponent(n)}`).catch((e) => toast.error(errorMessage(e)))
    load()
  }
  return (
    <div className="stack">
      <div className="info-box small">
        API キーやトークンを保存し、自動化の「HTTP リクエスト」ステップで <code>{'{{secrets.名前}}'}</code> として使えます。値は保存後に表示されず、実行履歴でも <code>****</code> に置き換えて記録します。
      </div>
      <ErrorBox error={error} />
      <div className="panel">
        <h3>追加・上書き</h3>
        <div className="row wrap">
          <input placeholder="名前（例: SLACK_TOKEN）" value={name} onChange={(e) => setName(e.target.value.replace(/[^A-Za-z0-9_]/g, ''))} maxLength={64} />
          <input className="grow" type="password" placeholder="値" value={value} onChange={(e) => setValue(e.target.value)} autoComplete="off" />
          <button className="btn primary" onClick={save} disabled={!name.trim() || !value}>
            保存
          </button>
        </div>
      </div>
      {list === null ? (
        <Loading />
      ) : list.length === 0 ? (
        <p className="muted">シークレットはまだありません</p>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>名前</th>
                <th>値</th>
                <th>使い方</th>
                <th>更新</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {list.map((x) => (
                <tr key={x.name}>
                  <td>
                    <b>{x.name}</b>
                  </td>
                  <td className="mono muted">{x.preview}</td>
                  <td>
                    <code>{`{{secrets.${x.name}}}`}</code>
                  </td>
                  <td className="muted small nowrap">{fmtRelative(x.updated_at)}</td>
                  <td>
                    <button className="icon-btn" onClick={() => remove(x.name)} aria-label={`${x.name} を削除`}>
                      <Icon name="trash" size={15} />
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  )
}

// ---------- AI ログ（Dify の LLMOps に相当: 呼び出しごとの用途・モデル・所要時間・失敗）
const PURPOSE: Record<string, string> = {
  assistant: 'アシスタント',
  automation: '自動化',
  generate_app: 'アプリ設計',
  nl_query: '自然文検索',
  test: '接続テスト',
}

function AiLogs() {
  const { tid } = useTenant()
  const [data, setData] = useState<any>(null)
  const [error, setError] = useState<string | null>(null)
  const load = useCallback(() => {
    setError(null)
    return get(`/t/${tid}/ai/logs`).then(setData).catch((e) => setError(errorMessage(e)))
  }, [tid])
  useEffect(() => {
    load()
  }, [load])
  if (error) return <ErrorBox error={error} onRetry={load} />
  if (!data) return <Loading />
  const w = data.week
  return (
    <div className="stack">
      <div className="stat-row">
        {[
          ['直近7日の呼び出し', String(w.calls), 'sparkles'],
          ['失敗', String(w.failures), 'x'],
          ['平均応答時間', `${(w.avg_ms / 1000).toFixed(1)} 秒`, 'clock'],
        ].map(([label, value, icon]) => (
          <div key={label} className="stat-card">
            <span className="stat-icon">
              <Icon name={icon as any} size={18} />
            </span>
            <div>
              <div className="stat-label">{label}</div>
              <div className="stat-value">{value}</div>
            </div>
          </div>
        ))}
      </div>
      {data.logs.length === 0 ? (
        <p className="muted">AI の呼び出しはまだありません</p>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>日時</th>
                <th>用途</th>
                <th>モデル</th>
                <th>結果</th>
                <th className="num">所要</th>
                <th className="num">入力 / 出力（文字）</th>
              </tr>
            </thead>
            <tbody>
              {data.logs.map((l: any) => (
                <tr key={l.id}>
                  <td className="nowrap">{fmtDateTime(l.created_at)}</td>
                  <td>{PURPOSE[l.purpose] ?? l.purpose}</td>
                  <td className="small">
                    {l.model} <span className="muted">({l.provider})</span>
                  </td>
                  <td><span className={'run-badge ' + (l.ok ? 'success' : 'failed')} title={l.error ?? ''}>{l.ok ? '成功' : '失敗'}</span></td>
                  <td className="num">{(l.ms / 1000).toFixed(1)} 秒</td>
                  <td className="num muted">
                    {l.prompt_chars.toLocaleString()} / {l.output_chars.toLocaleString()}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  )
}
