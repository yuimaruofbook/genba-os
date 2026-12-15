import { useCallback, useEffect, useMemo, useState } from 'react'
import { del, errorMessage, get, post, put } from '../api'
import { parseExpr } from '../calc'
import { fieldKind } from '../components/FilterEditor'
import { ErrorBox, Loading, Tabs } from '../components/ui'
import { FIELD_TYPE_ICONS, FIELD_TYPE_LABELS } from '../format'
import { toast } from '../feedback'
import { navigate } from '../router'
import { BLUEPRINTS, StatusBadge, TRIGGERS, triggerSummary } from './Automations'
import { Icon } from '../components/icons'
import { useTenant } from '../session'
import type { ActionDef, AppDef, AppSettings, AppSummary, Automation, Field, FieldType, PermEntry, StatusDef, Webhook } from '../types'

type Draft = Pick<AppDef, 'name' | 'description' | 'icon' | 'published' | 'fields' | 'settings'>
type Tab = 'form' | 'general' | 'access' | 'workflow' | 'automation' | 'webhook'

const PALETTE: FieldType[] = ['text', 'textarea', 'number', 'calc', 'date', 'datetime', 'radio', 'checkbox', 'dropdown', 'user', 'file', 'link', 'email', 'phone', 'autonumber', 'lookup', 'related', 'table', 'section']
const ICONS = ['📄', '📝', '🏢', '💴', '📊', '📮', '📦', '🛠️', '🚚', '📅', '👥', '✅', '🏗️', '🧾', '🔧', '📈']

function newCode(type: string, fields: Field[]) {
  let n = fields.length + 1
  while (fields.some((f) => f.code === `${type}_${n}`)) n++
  return `${type}_${n}`
}

function newField(type: FieldType, fields: Field[]): Field {
  const f: Field = { code: newCode(type, fields), label: FIELD_TYPE_LABELS[type].replace(/（.*）/, ''), type }
  if (type === 'radio' || type === 'dropdown' || type === 'checkbox') f.options = ['選択肢1', '選択肢2', '選択肢3']
  if (type === 'calc') f.expression = ''
  if (type === 'lookup') f.lookup = { app_id: 0, key_field: '', copies: [] }
  if (type === 'related') f.related = { app_id: 0, this_field: '', match_field: '', show_fields: [], limit: 10 }
  if (type === 'table') {
    const n = f.code.split('_').pop()
    f.fields = [
      { code: `item_${n}`, label: '品名', type: 'text' },
      { code: `qty_${n}`, label: '数量', type: 'number' },
      { code: `price_${n}`, label: '単価', type: 'number' },
      { code: `subtotal_${n}`, label: '小計', type: 'calc', expression: `qty_${n} * price_${n}` },
    ]
  }
  return f
}

export function AppEditor({ aid }: { aid: number }) {
  const { tid, reloadApps } = useTenant()
  const [app, setApp] = useState<AppDef | null>(null)
  const [draft, setDraft] = useState<Draft | null>(null)
  const [tab, setTab] = useState<Tab>('form')
  const [error, setError] = useState<string | null>(null)
  const [saved, setSaved] = useState(false)
  const [saving, setSaving] = useState(false)
  const [dirty, setDirty] = useState(false)

  useEffect(() => {
    get<AppDef>(`/t/${tid}/apps/${aid}`)
      .then((a) => {
        setApp(a)
        setDraft({ name: a.name, description: a.description, icon: a.icon, published: a.published, fields: a.fields, settings: a.settings })
      })
      .catch((e) => setError(errorMessage(e)))
  }, [tid, aid])

  useEffect(() => {
    const on = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
        e.preventDefault()
        document.getElementById('app-save')?.click()
      }
    }
    window.addEventListener('keydown', on)
    return () => window.removeEventListener('keydown', on)
  }, [])

  useEffect(() => {
    if (!dirty) return
    const on = (e: BeforeUnloadEvent) => e.preventDefault()
    window.addEventListener('beforeunload', on)
    return () => window.removeEventListener('beforeunload', on)
  }, [dirty])

  if (error && !app) return <ErrorBox error={error} />
  if (!app || !draft) return <Loading />
  if (!app.perms.manage) return <ErrorBox error="このアプリを管理する権限がありません" />

  const update = (d: Partial<Draft>) => {
    setDraft({ ...draft, ...d })
    setDirty(true)
    setSaved(false)
  }
  const updateSettings = (s: Partial<AppSettings>) => update({ settings: { ...draft.settings, ...s } })

  const save = async () => {
    setSaving(true)
    setError(null)
    try {
      const a = await put<AppDef>(`/t/${tid}/apps/${aid}`, { ...draft, revision: app.revision })
      setApp(a)
      setDraft({ name: a.name, description: a.description, icon: a.icon, published: a.published, fields: a.fields, settings: a.settings })
      setDirty(false)
      setSaved(true)
      reloadApps()
      toast.success('アプリを更新しました')
    } catch (e) {
      setError(errorMessage(e))
    } finally {
      setSaving(false)
    }
  }

  return (
    <div className="page wide">
      <div className="breadcrumb">
        <a href={`#/t/${tid}`}>ホーム</a> › <a href={`#/t/${tid}/apps/${aid}`}>{app.name}</a> › 設定
      </div>
      <div className="page-head">
        <h1>
          <span className="app-icon small">{draft.icon || '📄'}</span> {draft.name} の設定
        </h1>
        <div className="row">
          {saved && <span className="ok-text">保存しました</span>}
          {dirty && <span className="muted small">未保存の変更があります</span>}
          <a className="btn ghost" href={`#/t/${tid}/apps/${aid}`}>アプリに戻る</a>
          <button id="app-save" className="btn primary" onClick={save} disabled={saving || !dirty} title="Ctrl+S">{saving ? '保存中…' : 'アプリを更新'}</button>
        </div>
      </div>
      <ErrorBox error={error} />
      <Tabs<Tab>
        tabs={[['form', 'フォーム'], ['general', '一般設定'], ['access', 'アクセス権'], ['workflow', 'プロセス管理'], ['automation', '自動化'], ['webhook', 'Webhook']]}
        value={tab}
        onChange={setTab}
      />
      {tab === 'form' && <FormDesigner fields={draft.fields} saved={app.fields} selfId={aid} onChange={(fields) => update({ fields })} />}
      {tab === 'general' && <General app={app} draft={draft} update={update} updateSettings={updateSettings} />}
      {tab === 'access' && <Access settings={draft.settings} update={updateSettings} />}
      {tab === 'workflow' && <WorkflowEditor app={app} fields={draft.fields} settings={draft.settings} update={updateSettings} />}
      {tab === 'automation' && <AppAutomations app={app} />}
      {tab === 'webhook' && <WebhookEditor app={app} settings={draft.settings} update={updateSettings} dirty={dirty} />}
    </div>
  )
}

// ============================================================
// フォームデザイナー
// ============================================================

function FormDesigner({ fields, saved, selfId, onChange }: { fields: Field[]; saved: Field[]; selfId: number; onChange: (f: Field[]) => void }) {
  const [sel, setSel] = useState<number | null>(fields.length ? 0 : null)
  const [dragOver, setDragOver] = useState<number | null>(null)

  const insert = (type: FieldType, at?: number) => {
    const f = newField(type, fields)
    const i = at ?? (sel !== null ? sel + 1 : fields.length)
    const next = [...fields.slice(0, i), f, ...fields.slice(i)]
    onChange(next)
    setSel(i)
  }
  const move = (from: number, to: number) => {
    if (to < 0 || to > fields.length) return
    const next = [...fields]
    const [f] = next.splice(from, 1)
    next.splice(to > from ? to - 1 : to, 0, f)
    onChange(next)
    setSel(to > from ? to - 1 : to)
  }
  const setField = (i: number, f: Field) => onChange(fields.map((x, j) => (j === i ? f : x)))
  const remove = (i: number) => {
    onChange(fields.filter((_, j) => j !== i))
    setSel(fields.length > 1 ? Math.max(0, i - 1) : null)
  }

  const onDrop = (e: React.DragEvent, at: number) => {
    e.preventDefault()
    setDragOver(null)
    const d = e.dataTransfer.getData('text/plain')
    if (d.startsWith('new:')) insert(d.slice(4) as FieldType, at)
    else if (d.startsWith('move:')) move(Number(d.slice(5)), at)
  }

  return (
    <div className="designer">
      <aside className="palette">
        <div className="palette-title">フィールドを追加</div>
        {PALETTE.map((t) => (
          <button
            key={t}
            className="palette-item"
            draggable
            onDragStart={(e) => e.dataTransfer.setData('text/plain', `new:${t}`)}
            onClick={() => insert(t)}
          >
            <span className="ficon">{FIELD_TYPE_ICONS[t]}</span>
            {FIELD_TYPE_LABELS[t]}
          </button>
        ))}
        <p className="muted small">クリックまたはドラッグで追加</p>
      </aside>

      <div
        className="canvas"
        onDragOver={(e) => {
          e.preventDefault()
          if (dragOver === null) setDragOver(fields.length)
        }}
        onDrop={(e) => onDrop(e, dragOver ?? fields.length)}
      >
        {fields.length === 0 && <div className="canvas-empty">左のパレットからフィールドを追加してください</div>}
        <div className="canvas-grid">
          {fields.map((f, i) => (
            <div
              key={i}
              className={'canvas-item' + (f.width === 'half' ? ' half' : '') + (f.type === 'section' ? ' section' : '') + (sel === i ? ' selected' : '') + (dragOver === i ? ' drop-before' : '')}
              draggable
              onDragStart={(e) => e.dataTransfer.setData('text/plain', `move:${i}`)}
              onDragOver={(e) => {
                e.preventDefault()
                e.stopPropagation()
                setDragOver(i)
              }}
              onDrop={(e) => {
                e.stopPropagation()
                onDrop(e, i)
              }}
              onClick={() => setSel(i)}
            >
              <span className="drag-handle" aria-hidden>⋮⋮</span>
              <span className="ficon">{FIELD_TYPE_ICONS[f.type]}</span>
              <div className="canvas-item-body">
                <div className="canvas-label">
                  {f.label}
                  {f.required && <span className="req">*</span>}
                </div>
                <div className="muted small">
                  {FIELD_TYPE_LABELS[f.type]} ・ {f.code}
                </div>
              </div>
              <div className="canvas-item-actions">
                <button className="icon-btn" title="上へ" onClick={(e) => { e.stopPropagation(); move(i, i - 1) }} disabled={i === 0}>↑</button>
                <button className="icon-btn" title="下へ" onClick={(e) => { e.stopPropagation(); move(i, i + 2) }} disabled={i === fields.length - 1}>↓</button>
              </div>
            </div>
          ))}
        </div>
      </div>

      <aside className="props">
        {sel !== null && fields[sel] ? (
          <FieldProps
            key={sel}
            field={fields[sel]}
            index={sel}
            fields={fields}
            wasSaved={saved.some((s) => s.code === fields[sel].code)}
            savedCodes={saved.map((s) => s.code)}
            selfId={selfId}
            onChange={(f) => setField(sel, f)}
            onRemove={() => remove(sel)}
            onDuplicate={() => {
              const f = { ...structuredClone(fields[sel]), code: newCode(fields[sel].type, fields), label: fields[sel].label + '（コピー）' }
              onChange([...fields.slice(0, sel + 1), f, ...fields.slice(sel + 1)])
              setSel(sel + 1)
            }}
          />
        ) : (
          <p className="muted">フィールドを選択すると設定を編集できます</p>
        )}
      </aside>
    </div>
  )
}

function FieldProps({
  field: f,
  index,
  fields,
  wasSaved,
  savedCodes,
  selfId,
  onChange,
  onRemove,
  onDuplicate,
}: {
  field: Field
  index: number
  fields: Field[]
  wasSaved: boolean
  savedCodes: string[]
  selfId: number
  onChange: (f: Field) => void
  onRemove: () => void
  onDuplicate: () => void
}) {
  const [origCode] = useState(f.code)
  const set = (p: Partial<Field>) => onChange({ ...f, ...p })
  const hasOptions = f.type === 'radio' || f.type === 'dropdown' || f.type === 'checkbox'
  const above = [
    ...fields.slice(0, index).filter((x) => x.type === 'number' || x.type === 'calc'),
    ...fields
      .slice(0, index)
      .filter((x) => x.type === 'table')
      .flatMap((t) => (t.fields ?? []).filter((c) => c.type === 'number' || c.type === 'calc').map((c) => ({ ...c, code: `${t.code}.${c.code}` }))),
  ]
  let exprError: string | null = null
  if (f.type === 'calc') {
    try {
      parseExpr(f.expression ?? '')
    } catch (e) {
      exprError = (e as Error).message
    }
  }
  const codeChanged = wasSaved || savedCodes.includes(origCode) ? f.code !== origCode : false

  return (
    <div className="stack">
      <div className="props-title">
        <span className="ficon">{FIELD_TYPE_ICONS[f.type]}</span> {FIELD_TYPE_LABELS[f.type]}
      </div>
      <label>
        {f.type === 'section' ? '見出し' : 'フィールド名'}
        <input value={f.label} onChange={(e) => set({ label: e.target.value })} maxLength={128} />
      </label>
      <label>
        フィールドコード
        <input value={f.code} onChange={(e) => set({ code: e.target.value.replace(/[^A-Za-z0-9_]/g, '') })} maxLength={64} />
        <span className="help">半角英数字と _。API・計算式・CSVで使います</span>
        {codeChanged && <span className="warn-text">コードを変更すると、既存レコードのこの項目の値は引き継がれません</span>}
      </label>
      {f.type !== 'section' && f.type !== 'related' && (
        <>
          {f.type !== 'calc' && f.type !== 'autonumber' && (
            <label className="check">
              <input type="checkbox" checked={!!f.required} onChange={(e) => set({ required: e.target.checked })} /> 必須項目にする
            </label>
          )}
          {['text', 'number', 'date', 'lookup', 'link', 'email', 'phone'].includes(f.type) && (
            <label className="check">
              <input type="checkbox" checked={!!f.unique} onChange={(e) => set({ unique: e.target.checked })} /> 値の重複を禁止する
            </label>
          )}
          <label>
            幅
            <select value={f.width ?? 'full'} onChange={(e) => set({ width: e.target.value as 'full' | 'half' })}>
              <option value="full">全幅</option>
              <option value="half">半分</option>
            </select>
          </label>
          <label>
            説明（入力欄の下に表示）
            <input value={f.help ?? ''} onChange={(e) => set({ help: e.target.value || undefined })} />
          </label>
        </>
      )}
      {hasOptions && (
        <label>
          選択肢（1行に1つ）
          <textarea
            rows={5}
            value={(f.options ?? []).join('\n')}
            onChange={(e) => set({ options: e.target.value.split('\n') })}
            onBlur={() => set({ options: (f.options ?? []).map((o) => o.trim()).filter(Boolean) })}
          />
        </label>
      )}
      {['text', 'textarea', 'number', 'date', 'radio', 'dropdown'].includes(f.type) && (
        <label>
          初期値
          {f.type === 'radio' || f.type === 'dropdown' ? (
            <select value={String(f.default ?? '')} onChange={(e) => set({ default: e.target.value || undefined })}>
              <option value="">（なし）</option>
              {(f.options ?? []).map((o) => (
                <option key={o}>{o}</option>
              ))}
            </select>
          ) : (
            <input type={f.type === 'date' ? 'date' : 'text'} value={String(f.default ?? '')} onChange={(e) => set({ default: e.target.value || undefined })} />
          )}
        </label>
      )}
      {(f.type === 'number' || f.type === 'calc') && (
        <div className="row">
          <label className="grow">
            単位
            <input value={f.unit ?? ''} onChange={(e) => set({ unit: e.target.value || undefined })} placeholder="円" />
          </label>
          <label className="grow">
            小数点以下の桁数
            <input type="number" min={0} max={10} value={f.decimals ?? ''} onChange={(e) => set({ decimals: e.target.value === '' ? undefined : Number(e.target.value) })} />
          </label>
        </div>
      )}
      {f.type === 'calc' && (
        <label>
          計算式
          <input value={f.expression ?? ''} onChange={(e) => set({ expression: e.target.value })} placeholder="price * qty" className={exprError ? 'invalid' : ''} />
          {exprError && <span className="field-error">{exprError}</span>}
          <span className="help">
            使えるフィールド（この項目より上の数値）: {above.length ? above.map((a) => <code key={a.code}>{a.code}</code>) : 'なし'}
            <br />
            演算子 + - * / ( ) と SUM, MIN, MAX, ROUND, ABS, FLOOR, CEIL
          </span>
        </label>
      )}
      {f.type === 'autonumber' && (
        <div className="row">
          <label className="grow">
            接頭辞
            <input value={f.prefix ?? ''} onChange={(e) => set({ prefix: e.target.value || undefined })} placeholder="INV-{YYYY}-" maxLength={40} />
          </label>
          <label className="grow">
            桁数
            <input type="number" min={1} max={12} value={f.digits ?? 5} onChange={(e) => set({ digits: e.target.value === '' ? undefined : Number(e.target.value) })} />
          </label>
          <span className="help">
            登録時に「接頭辞＋連番」を付けます（例: {(f.prefix ?? '').replace('{YYYY}', String(new Date().getFullYear())).replace('{YY}', String(new Date().getFullYear()).slice(2)).replace('{MM}', String(new Date().getMonth() + 1).padStart(2, '0')).replace('{DD}', String(new Date().getDate()).padStart(2, '0'))}{'1'.padStart(f.digits ?? 5, '0')}）。
            {'{YYYY} {YY} {MM} {DD}'} は登録日に置き換わり、接頭辞が変わると 1 から数え直します（年ごと・月ごとの連番）。
          </span>
        </div>
      )}
      {f.type === 'lookup' && <LookupProps field={f} fields={fields} selfId={selfId} onChange={onChange} />}
      {f.type === 'related' && <RelatedProps field={f} fields={fields} selfId={selfId} onChange={onChange} />}
      {f.type === 'table' && <TableColumns field={f} allFields={fields} onChange={onChange} />}
      {f.type !== 'section' && f.type !== 'related' && <ShowIfProps field={f} fields={fields} onChange={onChange} />}
      {f.type !== 'section' && f.type !== 'related' && <FieldAccessProps field={f} onChange={onChange} />}
      <div className="row">
        <button className="btn small ghost" onClick={onDuplicate}>複製</button>
        <button className="btn small danger" onClick={onRemove}>削除</button>
      </div>
    </div>
  )
}

const SHOW_IF_OPS: [string, string][] = [
  ['eq', 'が次と等しい'], ['ne', 'が次と等しくない'], ['contains', 'が次を含む'], ['gt', 'が次より大きい'], ['lt', 'が次より小さい'],
  ['not_empty', 'が入力されている'], ['empty', 'が空'],
]

/** 表示条件: 他の項目の値に応じて、この項目の入力欄を出し分ける */
function ShowIfProps({ field: f, fields, onChange }: { field: Field; fields: Field[]; onChange: (f: Field) => void }) {
  const cond = f.show_if
  const candidates = fields.filter((x) => x.code !== f.code && !['section', 'related', 'table', 'file', 'calc', 'autonumber'].includes(x.type))
  const src = candidates.find((x) => x.code === cond?.field)
  const set = (p: Partial<NonNullable<Field['show_if']>>) => onChange({ ...f, show_if: { field: cond?.field ?? '', op: cond?.op ?? 'eq', value: cond?.value ?? '', ...p } })
  const needsValue = cond && !['empty', 'not_empty'].includes(cond.op)
  return (
    <details className="props-group" open={!!cond}>
      <summary>表示条件 {cond ? <span className="badge">設定あり</span> : null}</summary>
      {!cond ? (
        <button type="button" className="btn small ghost" onClick={() => set({ field: candidates[0]?.code ?? '' })} disabled={!candidates.length}>
          条件を設定する
        </button>
      ) : (
        <div className="stack tight">
          <div className="row tight wrap">
            <select value={cond.field} onChange={(e) => set({ field: e.target.value, value: '' })} aria-label="条件の項目">
              {candidates.map((x) => (
                <option key={x.code} value={x.code}>{x.label}</option>
              ))}
            </select>
            <select value={cond.op} onChange={(e) => set({ op: e.target.value })} aria-label="条件の演算子">
              {SHOW_IF_OPS.map(([k, l]) => (
                <option key={k} value={k}>{l}</option>
              ))}
            </select>
            {needsValue && (src?.options?.length ? (
              <select value={String(cond.value ?? '')} onChange={(e) => set({ value: e.target.value })} aria-label="条件の値">
                <option value="">選択…</option>
                {src.options.map((o) => <option key={o}>{o}</option>)}
              </select>
            ) : (
              <input value={String(cond.value ?? '')} onChange={(e) => set({ value: e.target.value })} aria-label="条件の値" />
            ))}
          </div>
          <span className="help">条件を満たすときだけ、この項目を入力画面と詳細画面に表示します。隠れている間は必須チェックをしません。</span>
          <button type="button" className="link-btn" onClick={() => onChange({ ...f, show_if: undefined })}>条件を外す</button>
        </div>
      )}
    </details>
  )
}

/** 項目の権限: 上から順に最初に当てはまった行を使い、どれにも当てはまらない人には項目ごと見せない */
function FieldAccessProps({ field: f, onChange }: { field: Field; onChange: (f: Field) => void }) {
  const rows = f.access ?? []
  const setRows = (a: NonNullable<Field['access']>) => onChange({ ...f, access: a.length ? a : undefined })
  return (
    <details className="props-group" open={rows.length > 0}>
      <summary>項目の権限 {rows.length ? <span className="badge">{rows.length}件</span> : null}</summary>
      {rows.length === 0 && <span className="help">未設定のときは、レコードを編集できる人全員がこの項目も編集できます。</span>}
      {rows.map((a, i) => (
        <div key={i} className="row tight wrap field-access-row">
          <SubjectSelect entry={a} onChange={(e) => setRows(rows.map((x, j) => (j === i ? { ...x, type: e.type as 'everyone' | 'group' | 'user', id: e.id } : x)))} />
          <select value={a.level} onChange={(e) => setRows(rows.map((x, j) => (j === i ? { ...x, level: e.target.value as 'edit' | 'view' | 'none' } : x)))} aria-label="権限">
            <option value="edit">編集できる</option>
            <option value="view">閲覧のみ</option>
            <option value="none">見せない</option>
          </select>
          <button type="button" className="icon-btn" title="上へ" disabled={i === 0} onClick={() => setRows(rows.map((x, j) => (j === i - 1 ? rows[i] : j === i ? rows[i - 1] : x)))}>↑</button>
          <button type="button" className="icon-btn" title="削除" onClick={() => setRows(rows.filter((_, j) => j !== i))}>×</button>
        </div>
      ))}
      <button type="button" className="btn small ghost" onClick={() => setRows([...rows, { type: rows.length ? 'everyone' : 'group', id: null, level: rows.length ? 'view' : 'edit' }])}>
        ＋ 行を追加
      </button>
      {rows.length > 0 && (
        <span className="help">
          上から順に最初に当てはまった行が使われます。どの行にも当てはまらない人には、この項目は一覧・詳細・CSV・検索・集計・API のすべてで表示されません。
          アプリの管理権限を持つ人は常に全項目を編集できます。
        </span>
      )}
    </details>
  )
}

function LookupProps({ field: f, fields, selfId, onChange }: { field: Field; fields: Field[]; selfId: number; onChange: (f: Field) => void }) {
  const { tid } = useTenant()
  const [apps, setApps] = useState<AppSummary[]>([])
  const [src, setSrc] = useState<AppDef | null>(null)
  const cfg = f.lookup ?? { app_id: 0, key_field: '', copies: [] }
  const setCfg = (p: Partial<typeof cfg>) => onChange({ ...f, lookup: { ...cfg, ...p } })

  useEffect(() => {
    get(`/t/${tid}/apps`).then((r) => setApps(r.apps)).catch(() => {})
  }, [tid])
  useEffect(() => {
    if (!cfg.app_id) return setSrc(null)
    get<AppDef>(`/t/${tid}/apps/${cfg.app_id}`).then(setSrc).catch(() => setSrc(null))
  }, [tid, cfg.app_id])

  const targets = fields.filter((x) => x.code !== f.code && !['section', 'related', 'calc', 'lookup', 'file'].includes(x.type))
  const srcFields = (src?.fields ?? []).filter((x) => x.type !== 'section' && x.type !== 'related')
  return (
    <div className="stack sub-panel">
      <label>
        参照するアプリ
        <select value={cfg.app_id || ''} onChange={(e) => setCfg({ app_id: Number(e.target.value), key_field: '', copies: [] })}>
          <option value="">選択してください</option>
          {apps.map((a) => (
            <option key={a.id} value={a.id}>
              {a.name}
              {a.id === selfId ? '（このアプリ）' : ''}
            </option>
          ))}
        </select>
      </label>
      {src && (
        <>
          <label>
            キーにするフィールド
            <select value={cfg.key_field} onChange={(e) => setCfg({ key_field: e.target.value })}>
              <option value="">選択してください</option>
              {srcFields
                .filter((x) => ['text', 'number', 'lookup'].includes(x.type))
                .map((x) => (
                  <option key={x.code} value={x.code}>{x.label}</option>
                ))}
            </select>
          </label>
          <div>
            <div className="label-like">ほかのフィールドへのコピー</div>
            {cfg.copies.map((c, i) => (
              <div key={i} className="row tight">
                <select value={c.from} onChange={(e) => setCfg({ copies: cfg.copies.map((x, j) => (j === i ? { ...x, from: e.target.value } : x)) })}>
                  {srcFields.map((x) => (
                    <option key={x.code} value={x.code}>{x.label}</option>
                  ))}
                </select>
                →
                <select value={c.to} onChange={(e) => setCfg({ copies: cfg.copies.map((x, j) => (j === i ? { ...x, to: e.target.value } : x)) })}>
                  {targets.map((x) => (
                    <option key={x.code} value={x.code}>{x.label}</option>
                  ))}
                </select>
                <button className="icon-btn" onClick={() => setCfg({ copies: cfg.copies.filter((_, j) => j !== i) })}>✕</button>
              </div>
            ))}
            {srcFields.length > 0 && targets.length > 0 && (
              <button className="btn small ghost" onClick={() => setCfg({ copies: [...cfg.copies, { from: srcFields[0].code, to: targets[0].code }] })}>
                ＋ コピー設定を追加
              </button>
            )}
          </div>
        </>
      )}
    </div>
  )
}

const RELATED_KEY_TYPES = ['text', 'number', 'lookup', 'link', 'email', 'phone', 'autonumber', 'dropdown', 'radio']

function RelatedProps({ field: f, fields, selfId, onChange }: { field: Field; fields: Field[]; selfId: number; onChange: (f: Field) => void }) {
  const { tid } = useTenant()
  const [apps, setApps] = useState<AppSummary[]>([])
  const [src, setSrc] = useState<AppDef | null>(null)
  const cfg = f.related ?? { app_id: 0, this_field: '', match_field: '', show_fields: [], limit: 10 }
  const setCfg = (p: Partial<typeof cfg>) => onChange({ ...f, related: { ...cfg, ...p } })

  useEffect(() => {
    get(`/t/${tid}/apps`).then((r) => setApps(r.apps)).catch(() => {})
  }, [tid])
  useEffect(() => {
    if (!cfg.app_id) return setSrc(null)
    get<AppDef>(`/t/${tid}/apps/${cfg.app_id}`).then(setSrc).catch(() => setSrc(null))
  }, [tid, cfg.app_id])

  const thisFields = fields.filter((x) => x.code !== f.code && RELATED_KEY_TYPES.includes(x.type))
  const srcFields = (src?.fields ?? []).filter((x) => x.type !== 'section' && x.type !== 'related')
  const sortable = srcFields.filter((x) => !['table', 'checkbox', 'user'].includes(x.type))
  return (
    <div className="stack sub-panel">
      <label>
        参照するアプリ
        <select value={cfg.app_id || ''} onChange={(e) => setCfg({ app_id: Number(e.target.value), this_field: '', match_field: '', show_fields: [] })}>
          <option value="">選択してください</option>
          {apps.map((a) => (
            <option key={a.id} value={a.id}>
              {a.name}
              {a.id === selfId ? '（このアプリ）' : ''}
            </option>
          ))}
        </select>
      </label>
      {src && (
        <>
          <label>
            このアプリのフィールド
            <select value={cfg.this_field} onChange={(e) => setCfg({ this_field: e.target.value })}>
              <option value="">選択してください</option>
              {thisFields.map((x) => (
                <option key={x.code} value={x.code}>{x.label}</option>
              ))}
            </select>
          </label>
          <label>
            参照先アプリのフィールド（一致条件）
            <select value={cfg.match_field} onChange={(e) => setCfg({ match_field: e.target.value })}>
              <option value="">選択してください</option>
              {srcFields
                .filter((x) => RELATED_KEY_TYPES.includes(x.type))
                .map((x) => (
                  <option key={x.code} value={x.code}>{x.label}</option>
                ))}
            </select>
          </label>
          <div>
            <div className="label-like">一覧に表示するフィールド</div>
            {srcFields.map((x) => (
              <label key={x.code} className="row tight">
                <input
                  type="checkbox"
                  checked={cfg.show_fields.includes(x.code)}
                  onChange={(e) =>
                    setCfg({ show_fields: e.target.checked ? [...cfg.show_fields, x.code] : cfg.show_fields.filter((c) => c !== x.code) })
                  }
                />
                {x.label}
              </label>
            ))}
          </div>
          <div className="row tight">
            <label>
              並び替え
              <select value={cfg.sort ?? ''} onChange={(e) => setCfg({ sort: e.target.value })}>
                <option value="">レコード順</option>
                {sortable.map((x) => (
                  <option key={x.code} value={x.code}>{x.label}</option>
                ))}
              </select>
            </label>
            <label>
              並び順
              <select value={cfg.order ?? 'desc'} onChange={(e) => setCfg({ order: e.target.value })} disabled={!cfg.sort}>
                <option value="desc">降順</option>
                <option value="asc">昇順</option>
              </select>
            </label>
          </div>
          <label>
            表示件数
            <input
              type="number"
              min={1}
              max={100}
              value={cfg.limit ?? 10}
              onChange={(e) => setCfg({ limit: Number(e.target.value) || 10 })}
            />
          </label>
        </>
      )}
    </div>
  )
}

// ============================================================
// 一般設定
// ============================================================

function General({ app, draft, update, updateSettings }: { app: AppDef; draft: Draft; update: (d: Partial<Draft>) => void; updateSettings: (s: Partial<AppSettings>) => void }) {
  const { tid, reloadApps } = useTenant()
  const [error, setError] = useState<string | null>(null)
  const [confirmName, setConfirmName] = useState('')
  const textFields = draft.fields.filter((f) => ['text', 'lookup', 'dropdown', 'radio', 'date', 'number'].includes(f.type))

  const duplicate = async () => {
    try {
      const r = await post(`/t/${tid}/apps/${app.id}/duplicate`)
      await reloadApps()
      toast.success('アプリを複製しました')
      navigate(`/t/${tid}/apps/${r.id}/settings`)
    } catch (e) {
      setError(errorMessage(e))
    }
  }
  const remove = async () => {
    try {
      await del(`/t/${tid}/apps/${app.id}`)
      await reloadApps()
      toast.success(`アプリ「${app.name}」を削除しました`)
      navigate(`/t/${tid}`)
    } catch (e) {
      setError(errorMessage(e))
    }
  }

  return (
    <div className="settings-body stack">
      <ErrorBox error={error} />
      <label>
        アプリ名
        <input value={draft.name} onChange={(e) => update({ name: e.target.value })} maxLength={100} />
      </label>
      <div>
        <div className="label-like">アイコン</div>
        <div className="icon-picker">
          {ICONS.map((i) => (
            <button key={i} className={draft.icon === i ? 'selected' : ''} onClick={() => update({ icon: i })}>{i}</button>
          ))}
          <input value={draft.icon} onChange={(e) => update({ icon: [...e.target.value].slice(0, 2).join('') })} className="icon-input" aria-label="アイコン（絵文字）" />
        </div>
      </div>
      <label>
        説明
        <textarea rows={3} value={draft.description} onChange={(e) => update({ description: e.target.value })} maxLength={2000} />
      </label>
      <label>
        レコードのタイトルに使うフィールド
        <select value={draft.settings.title_field ?? ''} onChange={(e) => updateSettings({ title_field: e.target.value || null })}>
          <option value="">自動（最初の文字列フィールド）</option>
          {textFields.map((f) => (
            <option key={f.code} value={f.code}>{f.label}</option>
          ))}
        </select>
      </label>
      <label className="check">
        <input type="checkbox" checked={draft.published} onChange={(e) => update({ published: e.target.checked })} />
        アプリを公開する（オフにすると管理者のみ利用できます）
      </label>
      <hr />
      <div className="row">
        <button className="btn ghost" onClick={duplicate}>このアプリを複製（レコードは含みません）</button>
      </div>
      <div className="danger-zone stack">
        <b>アプリの削除</b>
        <p className="small">すべてのレコード・コメント・履歴・添付ファイルが削除されます。元に戻せません。</p>
        <label>
          確認のためアプリ名「{app.name}」を入力
          <input value={confirmName} onChange={(e) => setConfirmName(e.target.value)} />
        </label>
        <div>
          <button className="btn danger" disabled={confirmName !== app.name} onClick={remove}>アプリを削除する</button>
        </div>
      </div>
    </div>
  )
}

// ============================================================
// アクセス権
// ============================================================

function SubjectSelect({ entry, onChange }: { entry: { type: string; id?: string | null }; onChange: (e: { type: string; id?: string | null }) => void }) {
  const { members, groups } = useTenant()
  return (
    <div className="row tight">
      <select value={entry.type} onChange={(e) => onChange({ type: e.target.value, id: null })}>
        <option value="everyone">全員</option>
        <option value="group">グループ</option>
        <option value="user">ユーザー</option>
      </select>
      {entry.type === 'group' && (
        <select value={entry.id ?? ''} onChange={(e) => onChange({ ...entry, id: e.target.value })}>
          <option value="">選択…</option>
          {groups.map((g) => (
            <option key={g.id} value={g.id}>{g.name}</option>
          ))}
        </select>
      )}
      {entry.type === 'user' && (
        <select value={entry.id ?? ''} onChange={(e) => onChange({ ...entry, id: e.target.value })}>
          <option value="">選択…</option>
          {members.map((m) => (
            <option key={m.id} value={m.id}>{m.name}</option>
          ))}
        </select>
      )}
    </div>
  )
}

function Access({ settings, update }: { settings: AppSettings; update: (s: Partial<AppSettings>) => void }) {
  const perms = settings.permissions
  const setP = (i: number, p: Partial<PermEntry>) => update({ permissions: perms.map((x, j) => (j === i ? { ...x, ...p } : x)) })
  const cols: [keyof PermEntry, string][] = [['view', '閲覧'], ['add', '追加'], ['edit', '編集'], ['delete', '削除'], ['manage', 'アプリ管理']]
  return (
    <div className="settings-body stack">
      <p className="muted small">組織の管理者とアプリの作成者は、常にすべての権限を持ちます。複数の行に該当する場合は権限が合算されます。</p>
      <div className="table-wrap">
        <table className="table">
          <thead>
            <tr>
              <th>対象</th>
              {cols.map(([, l]) => (
                <th key={l} className="center">{l}</th>
              ))}
              <th></th>
            </tr>
          </thead>
          <tbody>
            {perms.map((p, i) => (
              <tr key={i}>
                <td>
                  <SubjectSelect entry={p} onChange={(e) => setP(i, e as Partial<PermEntry>)} />
                </td>
                {cols.map(([k]) => (
                  <td key={k} className="center">
                    <input type="checkbox" checked={!!p[k]} onChange={(e) => setP(i, { [k]: e.target.checked })} aria-label={String(k)} />
                  </td>
                ))}
                <td>
                  <button className="icon-btn" onClick={() => update({ permissions: perms.filter((_, j) => j !== i) })}>✕</button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <div>
        <button className="btn small ghost" onClick={() => update({ permissions: [...perms, { type: 'group', id: null, view: true, add: false, edit: false, delete: false, manage: false }] })}>
          ＋ 行を追加
        </button>
      </div>
      <hr />
      <div className="label-like">レコードの閲覧範囲（アプリ管理者以外）</div>
      {(
        [
          ['all', 'すべてのレコード'],
          ['creator', '自分が作成したレコードと、作業者になっているレコードのみ'],
          ['creator_group', '同じグループのメンバーが作成したレコードと、作業者になっているレコード'],
        ] as const
      ).map(([k, l]) => (
        <label key={k} className="check">
          <input type="radio" name="record_access" checked={settings.record_access === k} onChange={() => update({ record_access: k })} /> {l}
        </label>
      ))}
    </div>
  )
}

// ============================================================
// プロセス管理
// ============================================================

function WorkflowEditor({ app, fields, settings, update }: { app: AppDef; fields: Field[]; settings: AppSettings; update: (s: Partial<AppSettings>) => void }) {
  const { members, groups } = useTenant()
  const wf = settings.workflow
  const setWf = (p: Partial<typeof wf>) => update({ workflow: { ...wf, ...p } })
  const userFields = fields.filter((f) => f.type === 'user')
  const condFields = fields.filter((f) => f.type !== 'section' && f.type !== 'related')
  const fakeApp = useMemo(() => ({ ...app, fields, settings }), [app, fields, settings])

  const setStatus = (i: number, s: StatusDef) => {
    const old = wf.statuses[i].name
    const statuses = wf.statuses.map((x, j) => (j === i ? s : x))
    const actions = wf.actions.map((a) => ({ ...a, from: a.from === old ? s.name : a.from, to: a.to === old ? s.name : a.to }))
    setWf({ statuses, actions })
  }
  const setAction = (i: number, a: Partial<ActionDef>) => setWf({ actions: wf.actions.map((x, j) => (j === i ? { ...x, ...a } : x)) })
  const moveStatus = (i: number, d: number) => {
    const s = [...wf.statuses]
    const [x] = s.splice(i, 1)
    s.splice(i + d, 0, x)
    setWf({ statuses: s })
  }

  return (
    <div className="settings-body stack">
      <label className="check">
        <input type="checkbox" checked={wf.enabled} onChange={(e) => setWf({ enabled: e.target.checked })} />
        プロセス管理（ステータス・承認フロー）を有効にする
      </label>
      <p className="muted small">
        レコード作成時は先頭のステータスになります。各ステータスの「作業者」がアクションを実行してレコードを次のステータスへ進めます。
        同じステータスから複数のアクションを作り、条件を設定すると分岐できます。
      </p>

      <h3>ステータス</h3>
      {wf.statuses.map((s, i) => (
        <div key={i} className="wf-row">
          <span className="wf-num">{i + 1}</span>
          <input value={s.name} onChange={(e) => setStatus(i, { ...s, name: e.target.value })} placeholder="ステータス名" />
          <span className="muted small">作業者</span>
          <select value={s.assignee.type} onChange={(e) => setStatus(i, { ...s, assignee: { type: e.target.value, value: null } })}>
            <option value="none">なし（編集権限があれば誰でも）</option>
            <option value="creator">作成者</option>
            <option value="user">ユーザー指定</option>
            <option value="group">グループ指定</option>
            <option value="field">ユーザー選択フィールドの値</option>
          </select>
          {s.assignee.type === 'user' && (
            <select value={s.assignee.value ?? ''} onChange={(e) => setStatus(i, { ...s, assignee: { ...s.assignee, value: e.target.value } })}>
              <option value="">選択…</option>
              {members.map((m) => (
                <option key={m.id} value={m.id}>{m.name}</option>
              ))}
            </select>
          )}
          {s.assignee.type === 'group' && (
            <select value={s.assignee.value ?? ''} onChange={(e) => setStatus(i, { ...s, assignee: { ...s.assignee, value: e.target.value } })}>
              <option value="">選択…</option>
              {groups.map((g) => (
                <option key={g.id} value={g.id}>{g.name}</option>
              ))}
            </select>
          )}
          {s.assignee.type === 'field' && (
            <select value={s.assignee.value ?? ''} onChange={(e) => setStatus(i, { ...s, assignee: { ...s.assignee, value: e.target.value } })}>
              <option value="">選択…</option>
              {userFields.map((f) => (
                <option key={f.code} value={f.code}>{f.label}</option>
              ))}
            </select>
          )}
          <button className="icon-btn" onClick={() => moveStatus(i, -1)} disabled={i === 0}>↑</button>
          <button className="icon-btn" onClick={() => moveStatus(i, 1)} disabled={i === wf.statuses.length - 1}>↓</button>
          <button
            className="icon-btn"
            onClick={() => setWf({ statuses: wf.statuses.filter((_, j) => j !== i), actions: wf.actions.filter((a) => a.from !== s.name && a.to !== s.name) })}
          >
            ✕
          </button>
        </div>
      ))}
      <div>
        <button
          className="btn small ghost"
          onClick={() => {
            let n = wf.statuses.length + 1
            while (wf.statuses.some((s) => s.name === `ステータス${n}`)) n++
            setWf({ statuses: [...wf.statuses, { name: `ステータス${n}`, assignee: { type: 'none' } }] })
          }}
        >
          ＋ ステータスを追加
        </button>
      </div>

      <h3>アクション</h3>
      {wf.actions.map((a, i) => (
        <div key={i} className="wf-action">
          <div className="row tight wrap">
            <input value={a.name} onChange={(e) => setAction(i, { name: e.target.value })} placeholder="ボタン名（例: 承認する）" />
            <select value={a.from} onChange={(e) => setAction(i, { from: e.target.value })}>
              {wf.statuses.map((s) => (
                <option key={s.name}>{s.name}</option>
              ))}
            </select>
            →
            <select value={a.to} onChange={(e) => setAction(i, { to: e.target.value })}>
              {wf.statuses.map((s) => (
                <option key={s.name}>{s.name}</option>
              ))}
            </select>
            <select value={a.executor} onChange={(e) => setAction(i, { executor: e.target.value })}>
              <option value="assignee">実行者: 作業者</option>
              <option value="creator">実行者: 作成者</option>
              <option value="anyone">実行者: 編集権限のある人</option>
            </select>
            <select value={a.comment ?? ''} onChange={(e) => setAction(i, { comment: (e.target.value || null) as ActionDef['comment'] })} title="実行時にコメント（理由）を入力させる">
              <option value="">コメント: なし</option>
              <option value="optional">コメント: 任意</option>
              <option value="required">コメント: 必須（差し戻し向け）</option>
            </select>
            <button className="icon-btn" onClick={() => setWf({ actions: wf.actions.filter((_, j) => j !== i) })}>✕</button>
          </div>
          <div className="row tight wrap small">
            <span className="muted">条件:</span>
            <select
              value={a.condition?.field ?? ''}
              onChange={(e) => setAction(i, { condition: e.target.value ? { field: e.target.value, op: 'eq', value: '' } : null })}
            >
              <option value="">なし（常に実行可）</option>
              {condFields.map((f) => (
                <option key={f.code} value={f.code}>{f.label}</option>
              ))}
            </select>
            {a.condition && (
              <>
                <select value={a.condition.op} onChange={(e) => setAction(i, { condition: { ...a.condition!, op: e.target.value } })}>
                  {(fieldKind(fakeApp, a.condition.field) === 'num'
                    ? [['eq', '＝'], ['ne', '≠'], ['gte', '以上'], ['lte', '以下'], ['gt', 'より大きい'], ['lt', '未満']]
                    : [['eq', '等しい'], ['ne', '等しくない'], ['contains', '含む'], ['empty', '空'], ['not_empty', '空でない']]
                  ).map(([k, l]) => (
                    <option key={k} value={k}>{l}</option>
                  ))}
                </select>
                {!['empty', 'not_empty'].includes(a.condition.op) && (
                  <input
                    value={String(a.condition.value ?? '')}
                    onChange={(e) => {
                      const num = fieldKind(fakeApp, a.condition!.field) === 'num'
                      const v = e.target.value
                      setAction(i, { condition: { ...a.condition!, value: num && v !== '' && !Number.isNaN(Number(v)) ? Number(v) : v } })
                    }}
                    placeholder="値"
                  />
                )}
              </>
            )}
          </div>
        </div>
      ))}
      <div>
        <button
          className="btn small ghost"
          disabled={wf.statuses.length < 2}
          onClick={() =>
            setWf({
              actions: [
                ...wf.actions,
                { id: `a${Date.now().toString(36)}`, name: '次へ進む', from: wf.statuses[0].name, to: wf.statuses[1].name, executor: 'assignee', condition: null },
              ],
            })
          }
        >
          ＋ アクションを追加
        </button>
      </div>
    </div>
  )
}

// ============================================================
// Webhook
// ============================================================

const EVENTS: [string, string][] = [
  ['record.created', 'レコード追加'],
  ['record.updated', 'レコード編集'],
  ['record.deleted', 'レコード削除'],
  ['record.status', 'ステータス変更'],
]

interface Delivery {
  id: number
  webhook_id: string
  event: string
  status: number | null
  error: string | null
  attempts: number
  created_at: string
}

function WebhookEditor({ app, settings, update, dirty }: { app: AppDef; settings: AppSettings; update: (s: Partial<AppSettings>) => void; dirty: boolean }) {
  const { tid } = useTenant()
  const hooks = settings.webhooks ?? []
  const [log, setLog] = useState<{ deliveries: Delivery[]; pending: number } | null>(null)
  const [logError, setLogError] = useState<string | null>(null)
  const [testResult, setTestResult] = useState<Record<string, string>>({})
  const setHook = (i: number, h: Partial<Webhook>) => update({ webhooks: hooks.map((x, j) => (j === i ? { ...x, ...h } : x)) })
  const saved = (id: string) => app.settings.webhooks?.some((h) => h.id === id)

  const loadLog = () => {
    setLogError(null)
    return get(`/t/${tid}/apps/${app.id}/webhook-deliveries`)
      .then(setLog)
      .catch((e) => setLogError(errorMessage(e)))
  }
  useEffect(() => {
    loadLog()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tid, app.id])

  const test = async (id: string) => {
    setTestResult({ ...testResult, [id]: '送信中…' })
    try {
      const r = await post(`/t/${tid}/apps/${app.id}/webhooks/${id}/test`)
      setTestResult({ ...testResult, [id]: r.ok ? `成功（HTTP ${r.status}）` : `失敗: ${r.error}` })
    } catch (e) {
      setTestResult({ ...testResult, [id]: errorMessage(e) })
    }
  }

  return (
    <div className="settings-body stack">
      <p className="muted small">
        レコードの追加・編集・削除・ステータス変更を、外部サービス（Slack 連携の中継、基幹システム、ノーコード自動化ツールなど）に JSON で通知します。
        送信は保存処理と同じトランザクションで記録され、失敗時は最大6回まで自動で再送されます。
        各リクエストには <code>X-Genba-Signature: sha256=HMAC(secret, timestamp + "." + body)</code> が付きます。
      </p>
      {hooks.map((h, i) => (
        <div key={h.id} className="panel stack">
          <div className="row wrap">
            <input className="grow" value={h.url} onChange={(e) => setHook(i, { url: e.target.value })} placeholder="https://example.com/webhook" />
            <label className="check">
              <input type="checkbox" checked={h.enabled} onChange={(e) => setHook(i, { enabled: e.target.checked })} /> 有効
            </label>
            <button className="icon-btn" onClick={() => update({ webhooks: hooks.filter((_, j) => j !== i) })} aria-label="削除">✕</button>
          </div>
          <div className="row wrap">
            {EVENTS.map(([k, l]) => (
              <label key={k} className="check">
                <input
                  type="checkbox"
                  checked={h.events.includes(k)}
                  onChange={(e) => setHook(i, { events: e.target.checked ? [...h.events, k] : h.events.filter((x) => x !== k) })}
                />
                {l}
              </label>
            ))}
          </div>
          {h.secret && (
            <div className="small">
              署名シークレット: <code className="break">{h.secret}</code>
            </div>
          )}
          <div className="row">
            <button className="btn small ghost" disabled={!saved(h.id) || dirty} onClick={() => test(h.id)} title={!saved(h.id) || dirty ? '保存してからテストできます' : ''}>
              テスト送信
            </button>
            {testResult[h.id] && <span className="small">{testResult[h.id]}</span>}
          </div>
        </div>
      ))}
      <div>
        <button
          className="btn small ghost"
          disabled={hooks.length >= 10}
          onClick={() => update({ webhooks: [...hooks, { id: `w${Date.now().toString(36)}`, url: '', events: ['record.created', 'record.updated'], enabled: true }] })}
        >
          ＋ Webhook を追加
        </button>
      </div>
      <hr />
      <div className="row">
        <h3 className="grow">送信履歴</h3>
        {log && log.pending > 0 && <span className="muted small">再送待ち {log.pending}件</span>}
        <button className="btn small ghost" onClick={loadLog}>更新</button>
      </div>
      {logError ? (
        <ErrorBox error={logError} onRetry={loadLog} />
      ) : !log || log.deliveries.length === 0 ? (
        <p className="muted small">まだ送信はありません</p>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>日時</th>
                <th>イベント</th>
                <th>結果</th>
                <th>試行</th>
              </tr>
            </thead>
            <tbody>
              {log.deliveries.map((d) => (
                <tr key={d.id}>
                  <td className="nowrap">{d.created_at.replace('T', ' ').replace('Z', '')}</td>
                  <td><code>{d.event}</code></td>
                  <td className={d.status ? 'ok-text' : 'field-error'}>{d.status ? `HTTP ${d.status}` : d.error}</td>
                  <td>{d.attempts}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  )
}

const SUB_TYPES: FieldType[] = ['text', 'textarea', 'number', 'calc', 'date', 'datetime', 'dropdown', 'radio', 'checkbox', 'user', 'link', 'email', 'phone']

/** テーブルの列の編集 */
function TableColumns({ field: f, allFields, onChange }: { field: Field; allFields: Field[]; onChange: (f: Field) => void }) {
  const cols = f.fields ?? []
  const set = (i: number, c: Partial<Field>) => onChange({ ...f, fields: cols.map((x, j) => (j === i ? { ...x, ...c } : x)) })
  const used = new Set([...allFields.map((x) => x.code), ...allFields.flatMap((x) => (x.fields ?? []).map((c) => c.code))])
  const add = () => {
    let n = cols.length + 1
    while (used.has(`col_${n}`)) n++
    onChange({ ...f, fields: [...cols, { code: `col_${n}`, label: `列${n}`, type: 'text' }] })
  }
  const move = (i: number, d: number) => {
    const next = [...cols]
    const [x] = next.splice(i, 1)
    next.splice(i + d, 0, x)
    onChange({ ...f, fields: next })
  }
  return (
    <div className="stack sub-panel">
      <div className="label-like">列（左から順に表示）</div>
      {cols.map((c, i) => {
        const left = cols.slice(0, i).filter((x) => x.type === 'number' || x.type === 'calc')
        return (
          <div key={i} className="stack col-def">
            <div className="row tight">
              <input className="grow" value={c.label} onChange={(e) => set(i, { label: e.target.value })} aria-label="列名" />
              <select value={c.type} onChange={(e) => set(i, { type: e.target.value as FieldType, options: ['radio', 'dropdown', 'checkbox'].includes(e.target.value) ? c.options ?? ['選択肢1', '選択肢2'] : undefined })} aria-label="型">
                {SUB_TYPES.map((t) => (
                  <option key={t} value={t}>{FIELD_TYPE_LABELS[t]}</option>
                ))}
              </select>
              <button className="icon-btn" onClick={() => move(i, -1)} disabled={i === 0}>←</button>
              <button className="icon-btn" onClick={() => move(i, 1)} disabled={i === cols.length - 1}>→</button>
              <button className="icon-btn" onClick={() => onChange({ ...f, fields: cols.filter((_, j) => j !== i) })} disabled={cols.length <= 1}>✕</button>
            </div>
            <div className="row tight wrap small">
              <input value={c.code} onChange={(e) => set(i, { code: e.target.value.replace(/[^A-Za-z0-9_]/g, '') })} aria-label="列のコード" style={{ width: 110 }} />
              {c.type !== 'calc' && (
                <label className="check">
                  <input type="checkbox" checked={!!c.required} onChange={(e) => set(i, { required: e.target.checked })} /> 必須
                </label>
              )}
              {(c.type === 'number' || c.type === 'calc') && <input value={c.unit ?? ''} onChange={(e) => set(i, { unit: e.target.value || undefined })} placeholder="単位" style={{ width: 60 }} />}
              {c.type === 'calc' && (
                <input
                  className="grow"
                  value={c.expression ?? ''}
                  onChange={(e) => set(i, { expression: e.target.value })}
                  placeholder={left.length ? `${left.map((x) => x.code).join(' * ')}` : '左側の数値列のコード'}
                  aria-label="計算式"
                />
              )}
            </div>
            {['radio', 'dropdown', 'checkbox'].includes(c.type) && (
              <textarea rows={2} value={(c.options ?? []).join('\n')} onChange={(e) => set(i, { options: e.target.value.split('\n') })} onBlur={() => set(i, { options: (c.options ?? []).map((o) => o.trim()).filter(Boolean) })} aria-label="選択肢（1行に1つ）" />
            )}
          </div>
        )
      })}
      <button className="btn small ghost" onClick={add} disabled={cols.length >= 50}>＋ 列を追加</button>
      <span className="help">
        親フォームの計算フィールドから <code>{f.code}.列コード</code> で列の合計を参照できます（例: <code>{f.code}.{cols.find((c) => c.type === 'calc' || c.type === 'number')?.code ?? 'subtotal'} * 1.1</code>）
      </span>
    </div>
  )
}

// ============================================================
// 自動化（このアプリ）
// ============================================================

function AppAutomations({ app }: { app: AppDef }) {
  const { tid } = useTenant()
  const [list, setList] = useState<Automation[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const load = useCallback(() => {
    setError(null)
    get(`/t/${tid}/automations?app_id=${app.id}`)
      .then((r) => setList(r.automations))
      .catch((e) => setError(errorMessage(e)))
  }, [tid, app.id])
  useEffect(load, [load])
  return (
    <div className="settings-body stack">
      <p className="muted small">このアプリのレコードが追加・更新されたとき、ステータスが変わったとき、決まった時刻などに、自動で処理を実行します。</p>
      {error ? (
        <ErrorBox error={error} onRetry={load} />
      ) : list === null ? null : list.length === 0 ? (
        <p className="muted">このアプリの自動化はまだありません。</p>
      ) : (
        <div className="auto-list">
          {list.map((a) => (
            <a key={a.id} className={'auto-card' + (a.enabled ? '' : ' off')} href={`#/t/${tid}/automations/${a.id}`}>
              <span className="auto-main">
                <span className="auto-icon">
                  <Icon name={TRIGGERS.find((t) => t.type === a.trigger.type)?.icon ?? 'zap'} />
                </span>
                <span className="grow">
                  <b>{a.name}</b>
                  <span className="muted small block">
                    {triggerSummary(a.trigger, app)} → {a.steps.length}ステップ{a.enabled ? '' : '（停止中）'}
                  </span>
                </span>
              </span>
              <StatusBadge status={a.last_status} />
            </a>
          ))}
        </div>
      )}
      <div className="label-like">テンプレートから追加</div>
      <div className="bp-grid">
        <a className="bp-card blank" href={`#/t/${tid}/automations/new?app=${app.id}&bp=`}>
          <Icon name="plus" />
          <b>空の自動化</b>
          <span className="muted small">トリガーとステップを自分で組み立てる</span>
        </a>
        {BLUEPRINTS.map((b) => (
          <a key={b.key} className="bp-card" href={`#/t/${tid}/automations/new?app=${app.id}&bp=${b.key}`}>
            <Icon name={b.icon} />
            <b>{b.name}</b>
            <span className="muted small">{b.desc}</span>
          </a>
        ))}
      </div>
    </div>
  )
}
