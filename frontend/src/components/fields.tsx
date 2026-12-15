import { useState } from 'react'
import { api, errorMessage, get, qs } from '../api'
import { rowCalc } from '../calc'
import { fmtDateTime, fmtNumber, fmtSize } from '../format'
import { useTenant } from '../session'
import type { Field, FileRef, RecordData, Values } from '../types'
import { UserChip, UserPicker } from './ui'
import { Icon } from './icons'

/** フィールド値の表示 */
export function FieldValue({ field, value }: { field: Field; value: any }) {
  const { tid } = useTenant()
  if (value === null || value === undefined || value === '' || (Array.isArray(value) && value.length === 0)) {
    return <span className="muted">—</span>
  }
  switch (field.type) {
    case 'number':
    case 'calc':
      return <span className="num">{fmtNumber(value, field)}</span>
    case 'textarea':
      return <div className="pre">{String(value)}</div>
    case 'datetime':
      return <span>{String(value).replace('T', ' ')}</span>
    case 'link':
      return /^https?:\/\//i.test(String(value))
        ? <a href={String(value)} target="_blank" rel="noopener noreferrer" className="ext-link">{String(value)}</a>
        : <span>{String(value)}</span>
    case 'email':
      return <a href={`mailto:${String(value)}`}>{String(value)}</a>
    case 'phone':
      return <a href={`tel:${String(value).replace(/[^0-9+]/g, '')}`}>{String(value)}</a>
    case 'checkbox':
      return (
        <span className="chips">
          {(value as string[]).map((v) => (
            <span key={v} className="chip">{v}</span>
          ))}
        </span>
      )
    case 'user':
      return (
        <span className="chips">
          {(value as string[]).map((v) => (
            <UserChip key={v} id={v} />
          ))}
        </span>
      )
    case 'table': {
      const rows = value as Values[]
      const cols = field.fields ?? []
      return (
        <div className="subtable-wrap">
          <table className="subtable">
            <thead>
              <tr>
                {cols.map((c) => (
                  <th key={c.code}>{c.label}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((r, i) => (
                <tr key={i}>
                  {cols.map((c) => (
                    <td key={c.code} className={c.type === 'number' || c.type === 'calc' ? 'num' : ''}>
                      <FieldValue field={c} value={r[c.code]} />
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )
    }
    case 'file':
      return (
        <span className="files">
          {(value as FileRef[]).map((f) => (
            <a key={f.id} href={`/api/t/${tid}/files/${f.id}`} target="_blank" rel="noopener noreferrer" className="file-link">
              {f.mime?.startsWith('image/') && !f.mime.includes('svg') ? (
                <img src={`/api/t/${tid}/files/${f.id}`} alt={f.name} loading="lazy" />
              ) : (
                <Icon name="paperclip" size={14} />
              )}
              {f.name} <span className="muted">({fmtSize(f.size)})</span>
            </a>
          ))}
        </span>
      )
    default:
      return <span>{String(value)}</span>
  }
}

/** 一覧のセル用（1行の短い表示） */
export function cellText(field: Field, value: any, userName: (id: string) => string): string {
  if (value === null || value === undefined) return ''
  switch (field.type) {
    case 'number':
    case 'calc':
      return fmtNumber(value, field)
    case 'checkbox':
      return (value as string[]).join(', ')
    case 'user':
      return (value as string[]).map(userName).join(', ')
    case 'file':
      return (value as FileRef[]).map((f) => f.name).join(', ')
    case 'table':
      return Array.isArray(value) && value.length ? `${value.length}行` : ''
    case 'datetime':
      return String(value).replace('T', ' ')
    default:
      return String(value)
  }
}

export function sysCellText(code: string, r: RecordData, userName: (id: string) => string) {
  switch (code) {
    case '$id':
      return String(r.id)
    case '$status':
      return r.status ?? ''
    case '$assignee':
      return r.assignees.map(userName).join(', ')
    case '$created_by':
      return userName(r.created_by)
    case '$updated_by':
      return userName(r.updated_by)
    case '$created_at':
      return fmtDateTime(r.created_at)
    case '$updated_at':
      return fmtDateTime(r.updated_at)
  }
  return ''
}

interface InputProps {
  field: Field
  value: any
  onChange: (v: any) => void
  appId: number
  error?: string
  /** ルックアップ取得時に、コピー先フィールドへ値を反映する */
  onLookup?: (values: Values) => void
}

/** フィールドの入力コントロール */
export function FieldInput({ field, value, onChange, appId, error, onLookup }: InputProps) {
  const { tid } = useTenant()
  const id = `f_${field.code}`
  const cls = error ? 'invalid' : ''
  // error message id convention shared with RecordForm's field-error div
  const a11y = error ? { 'aria-invalid': true, 'aria-describedby': `err_${field.code}` } : {}
  switch (field.type) {
    case 'text':
      return <input id={id} className={cls} value={value ?? ''} onChange={(e) => onChange(e.target.value)} maxLength={1000} {...a11y} />
    case 'link':
      return <input id={id} className={cls} type="url" inputMode="url" placeholder="https://" value={value ?? ''} onChange={(e) => onChange(e.target.value)} maxLength={1000} {...a11y} />
    case 'email':
      return <input id={id} className={cls} type="email" inputMode="email" autoComplete="email" value={value ?? ''} onChange={(e) => onChange(e.target.value)} maxLength={1000} {...a11y} />
    case 'phone':
      return <input id={id} className={cls} type="tel" inputMode="tel" autoComplete="tel" value={value ?? ''} onChange={(e) => onChange(e.target.value)} maxLength={40} {...a11y} />
    case 'autonumber':
      return <div className="calc-value" id={id}>{value ? String(value) : <span className="muted">保存時に自動で採番されます</span>}</div>
    case 'textarea':
      return <textarea id={id} className={cls} value={value ?? ''} onChange={(e) => onChange(e.target.value)} rows={4} {...a11y} />
    case 'number':
      return (
        <div className="with-unit">
          <input id={id} className={cls} inputMode="decimal" value={value ?? ''} onChange={(e) => onChange(e.target.value)} {...a11y} />
          {field.unit && <span className="unit">{field.unit}</span>}
        </div>
      )
    case 'date':
      return <input id={id} className={cls} type="date" value={value ?? ''} onChange={(e) => onChange(e.target.value)} {...a11y} />
    case 'datetime':
      return <input id={id} className={cls} type="datetime-local" value={value ?? ''} onChange={(e) => onChange(e.target.value)} {...a11y} />
    case 'dropdown':
      return (
        <select id={id} className={cls} value={value ?? ''} onChange={(e) => onChange(e.target.value)} {...a11y}>
          <option value="">-----</option>
          {(field.options ?? []).map((o) => (
            <option key={o} value={o}>{o}</option>
          ))}
        </select>
      )
    case 'radio':
      return (
        <div className="choice-group" role="radiogroup" id={id}>
          {(field.options ?? []).map((o) => (
            <label key={o} className="choice">
              <input type="radio" name={id} checked={value === o} onChange={() => onChange(o)} />
              {o}
            </label>
          ))}
          {value && !field.required && (
            <button type="button" className="link-btn" onClick={() => onChange('')}>クリア</button>
          )}
        </div>
      )
    case 'checkbox': {
      const arr: string[] = Array.isArray(value) ? value : []
      return (
        <div className="choice-group" id={id}>
          {(field.options ?? []).map((o) => (
            <label key={o} className="choice">
              <input
                type="checkbox"
                checked={arr.includes(o)}
                onChange={(e) => onChange(e.target.checked ? [...arr, o] : arr.filter((x) => x !== o))}
              />
              {o}
            </label>
          ))}
        </div>
      )
    }
    case 'user':
      return <UserPicker value={Array.isArray(value) ? value : []} onChange={onChange} />
    case 'file':
      return <FileInput tid={tid} appId={appId} value={Array.isArray(value) ? value : []} onChange={onChange} />
    case 'lookup':
      return <LookupInput field={field} value={value ?? ''} onChange={onChange} onLookup={onLookup} error={error} />
    case 'table':
      return <TableInput field={field} value={Array.isArray(value) ? value : []} onChange={onChange} appId={appId} />
    default:
      return null
  }
}

function FileInput({ tid, appId, value, onChange }: { tid: string; appId: number; value: FileRef[]; onChange: (v: FileRef[]) => void }) {
  const [busy, setBusy] = useState(false)
  const [err, setErr] = useState<string | null>(null)
  const upload = async (files: FileList | null) => {
    if (!files?.length) return
    setBusy(true)
    setErr(null)
    try {
      const added: FileRef[] = []
      for (const f of Array.from(files)) {
        const fd = new FormData()
        fd.append('file', f)
        added.push(await api<FileRef>('POST', `/t/${tid}/apps/${appId}/files`, fd))
      }
      onChange([...value, ...added])
    } catch (e) {
      setErr(errorMessage(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="file-input">
      {value.map((f) => (
        <div key={f.id} className="file-row">
          <Icon name="paperclip" size={14} /> {f.name} <span className="muted">({fmtSize(f.size)})</span>
          <button type="button" className="link-btn danger" onClick={() => onChange(value.filter((x) => x.id !== f.id))}>削除</button>
        </div>
      ))}
      <label className="btn small">
        {busy ? 'アップロード中…' : 'ファイルを選択'}
        <input type="file" multiple hidden disabled={busy} onChange={(e) => { upload(e.target.files); e.target.value = '' }} />
      </label>
      {err && <div className="field-error">{err}</div>}
    </div>
  )
}

function LookupInput({ field, value, onChange, onLookup, error }: { field: Field; value: string; onChange: (v: string) => void; onLookup?: (v: Values) => void; error?: string }) {
  const { tid } = useTenant()
  const [cands, setCands] = useState<RecordData[] | null>(null)
  const [msg, setMsg] = useState<string | null>(null)
  const cfg = field.lookup
  const apply = (r: RecordData | null) => {
    if (!cfg) return
    const vals: Values = {}
    for (const c of cfg.copies) vals[c.to] = r ? r.values[c.from] ?? '' : ''
    if (r) onChange(String(r.values[cfg.key_field] ?? ''))
    onLookup?.(vals)
    setCands(null)
  }
  const fetchIt = async () => {
    if (!cfg) return
    setMsg(null)
    try {
      const op = value ? 'contains' : 'not_empty'
      const res = await get(
        `/t/${tid}/apps/${cfg.app_id}/records` + qs({ filters: [{ field: cfg.key_field, op, value }], limit: 20 }),
      )
      const exact = res.records.filter((r: RecordData) => String(r.values[cfg.key_field] ?? '') === value)
      if (exact.length === 1) apply(exact[0])
      else if (res.records.length === 0) setMsg('一致するレコードがありません')
      else setCands(res.records)
    } catch (e) {
      setMsg(errorMessage(e))
    }
  }
  return (
    <div className="lookup">
      <div className="row">
        <input
          id={`f_${field.code}`}
          className={error ? 'invalid' : ''}
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? `err_${field.code}` : undefined}
          value={value}
          onChange={(e) => onChange(e.target.value)}
          onKeyDown={(e) => e.key === 'Enter' && (e.preventDefault(), fetchIt())}
        />
        <button type="button" className="btn small" onClick={fetchIt}>取得</button>
        <button type="button" className="btn small ghost" onClick={() => { onChange(''); apply(null) }}>クリア</button>
      </div>
      {msg && <div className="field-error">{msg}</div>}
      {cands && (
        <div className="lookup-list">
          {cands.map((r) => (
            <button type="button" key={r.id} onClick={() => apply(r)}>
              <b>{String(r.values[cfg!.key_field] ?? '')}</b>
              <span className="muted">
                {cfg!.copies.slice(0, 3).map((c) => String(r.values[c.from] ?? '')).filter(Boolean).join(' / ')}
              </span>
            </button>
          ))}
        </div>
      )}
    </div>
  )
}

function TableInput({ field, value, onChange, appId }: { field: Field; value: Values[]; onChange: (v: Values[]) => void; appId: number }) {
  const cols = field.fields ?? []
  const setCell = (i: number, code: string, v: unknown) => onChange(value.map((r, j) => (j === i ? { ...r, [code]: v } : r)))
  return (
    <div className="subtable-wrap" id={`f_${field.code}`}>
      <table className="subtable edit">
        <thead>
          <tr>
            {cols.map((c) => (
              <th key={c.code}>
                {c.label}
                {c.required && <span className="req">*</span>}
              </th>
            ))}
            <th aria-label="操作"></th>
          </tr>
        </thead>
        <tbody>
          {value.map((r, i) => (
            <tr key={i}>
              {cols.map((c) => (
                <td key={c.code} className={c.type === 'calc' ? 'num' : ''}>
                  {c.type === 'calc' ? (
                    fmtNumber(rowCalc(c.expression, r, c.decimals), c) || '—'
                  ) : (
                    <FieldInput field={c} value={r[c.code] ?? (['checkbox', 'user'].includes(c.type) ? [] : '')} onChange={(v) => setCell(i, c.code, v)} appId={appId} />
                  )}
                </td>
              ))}
              <td className="row-actions">
                <button type="button" className="icon-btn" title="下に行を追加" onClick={() => onChange([...value.slice(0, i + 1), {}, ...value.slice(i + 1)])}>＋</button>
                <button type="button" className="icon-btn" title="行を削除" onClick={() => onChange(value.filter((_, j) => j !== i))}>✕</button>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <button type="button" className="btn small ghost" onClick={() => onChange([...value, {}])} disabled={value.length >= 200}>
        ＋ 行を追加
      </button>
    </div>
  )
}
