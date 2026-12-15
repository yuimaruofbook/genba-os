import { useEffect, useMemo, useRef, useState } from 'react'
import { ApiError, errorMessage, post, put } from '../api'
import { evalExpr, parseExpr, roundTo, rowCalc } from '../calc'
import { fmtNumber } from '../format'
import { useTenant } from '../session'
import type { AppDef, Field, RecordDetail, ShowIf, Values } from '../types'
import { FieldInput, FieldValue } from './fields'
import { ErrorBox } from './ui'

const pad = (n: number) => String(n).padStart(2, '0')
/** "$today" / "$today-7" / "$now" / "$me" を実際の値にする（サーバー側の resolve_dynamic と同じ規則） */
export function resolveDynamic(v: unknown, me?: string): unknown {
  if (typeof v !== 'string' || !v.startsWith('$')) return v
  const d = new Date()
  if (v === '$me') return me ?? ''
  if (v === '$now') return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`
  const m = v.match(/^\$today([+-]\d+)?$/)
  if (m) {
    const x = new Date(d.getFullYear(), d.getMonth(), d.getDate() + Number(m[1] ?? 0))
    return `${x.getFullYear()}-${pad(x.getMonth() + 1)}-${pad(x.getDate())}`
  }
  return v
}

const isEmpty = (v: unknown) => v === null || v === undefined || v === '' || (Array.isArray(v) && v.length === 0)
const asText = (v: unknown) => (v === null || v === undefined ? '' : String(v))

/** 表示条件の評価（サーバー側の eval_condition と同じ規則） */
export function showIfMatches(app: AppDef, cond: ShowIf | undefined, values: Values, status?: string | null): boolean {
  if (!cond || !cond.field) return true
  const v = cond.field === '$status' ? status ?? null : values[cond.field]
  const target = cond.value
  const t = asText(target)
  switch (cond.op) {
    case 'empty':
      return isEmpty(v)
    case 'not_empty':
      return !isEmpty(v)
  }
  if (Array.isArray(v)) {
    const has = v.some((x) => (cond.op === 'contains' ? asText(x).includes(t) : asText(x) === t))
    if (['eq', 'contains', 'in'].includes(cond.op)) return has
    if (['ne', 'not_contains'].includes(cond.op)) return !has
    return false
  }
  const f = app.fields.find((x) => x.code === cond.field)
  if (f && (f.type === 'number' || f.type === 'calc')) {
    const a = Number(asText(v).replace(/,/g, ''))
    const b = Number(t)
    if (asText(v) === '' || Number.isNaN(a) || Number.isNaN(b)) return cond.op === 'ne'
    switch (cond.op) {
      case 'eq': return a === b
      case 'ne': return a !== b
      case 'gt': return a > b
      case 'gte': return a >= b
      case 'lt': return a < b
      case 'lte': return a <= b
    }
    return false
  }
  const a = asText(v)
  switch (cond.op) {
    case 'eq': return a === t
    case 'ne': return a !== t
    case 'contains': return a.includes(t)
    case 'not_contains': return !a.includes(t)
    case 'gt': return a > t
    case 'gte': return a >= t
    case 'lt': return a < t
    case 'lte': return a <= t
    case 'in': return Array.isArray(target) && target.some((x) => asText(x) === a)
  }
  return false
}

export function initialValues(app: AppDef, from?: Values, me?: string): Values {
  const v: Values = {}
  const readonly = new Set(app.field_perms?.readonly ?? [])
  for (const f of app.fields) {
    if (f.type === 'section' || f.type === 'related' || f.type === 'calc' || f.type === 'autonumber') continue
    if (readonly.has(f.code) && !from) {
      if (f.default !== undefined && f.default !== null) v[f.code] = resolveDynamic(f.default, me)
      continue
    }
    if (from && f.code in from) v[f.code] = f.type === 'file' ? [] : from[f.code]
    else if (f.default !== undefined && f.default !== null) {
      const r = resolveDynamic(f.default, me)
      v[f.code] = f.type === 'user' ? (Array.isArray(r) ? r : r ? [r] : []) : r
    }
    else if (f.type === 'table') v[f.code] = [{}]
    else v[f.code] = ['checkbox', 'user', 'file'].includes(f.type) ? [] : ''
  }
  return v
}

function calcPreview(app: AppDef, values: Values): Values {
  const out: Values = { ...values }
  for (const f of app.fields) {
    if (f.type === 'number') {
      const n = Number(String(values[f.code] ?? '').replace(/,/g, ''))
      out[f.code] = values[f.code] === '' || Number.isNaN(n) ? null : n
    }
  }
  // テーブル: 行内の計算列を評価し、`table.col` で列合計を参照できるようにする
  const sums: Record<string, number> = {}
  for (const f of app.fields.filter((x) => x.type === 'table')) {
    const rows: Values[] = Array.isArray(values[f.code]) ? values[f.code] : []
    for (const sf of f.fields ?? []) {
      if (sf.type !== 'number' && sf.type !== 'calc') continue
      sums[`${f.code}.${sf.code}`] = rows.reduce((acc, r) => {
        const v = sf.type === 'calc' ? rowCalc(sf.expression, r, sf.decimals) : Number(String(r[sf.code] ?? '').replace(/,/g, ''))
        return acc + (typeof v === 'number' && !Number.isNaN(v) ? v : 0)
      }, 0)
    }
  }
  for (const f of app.fields.filter((x) => x.type === 'calc')) {
    try {
      const e = parseExpr(f.expression ?? '')
      let r = evalExpr(e, (c) => (c in sums ? sums[c] : typeof out[c] === 'number' ? out[c] : 0))
      if (r !== null && f.decimals !== undefined && f.decimals !== null) r = roundTo(r, f.decimals)
      out[f.code] = r
    } catch {
      out[f.code] = null
    }
  }
  return out
}

/** フィールドをグループ見出しごとにまとめる */
export function sections(fields: Field[]): { title: string | null; fields: Field[] }[] {
  const out: { title: string | null; fields: Field[] }[] = [{ title: null, fields: [] }]
  for (const f of fields) {
    if (f.type === 'section') out.push({ title: f.label, fields: [] })
    else out[out.length - 1].fields.push(f)
  }
  return out.filter((s) => s.title !== null || s.fields.length > 0)
}

export function RecordForm({
  app,
  initial,
  recordId,
  revision,
  status,
  onSaved,
  onCancel,
}: {
  app: AppDef
  initial: Values
  recordId?: number
  revision?: number
  /** 表示条件で $status を使うときの現在のステータス */
  status?: string | null
  onSaved: (d: RecordDetail) => void
  onCancel: () => void
}) {
  const { tid } = useTenant()
  const [values, setValues] = useState<Values>(initial)
  const [errors, setErrors] = useState<Record<string, string>>({})
  const [error, setError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  const preview = useMemo(() => calcPreview(app, values), [app, values])
  const formRef = useRef<HTMLFormElement>(null)
  const dirty = useMemo(() => JSON.stringify(values) !== JSON.stringify(initial), [values, initial])

  // Ctrl+S で保存、Esc でキャンセル、未保存のまま離れるときは確認
  useEffect(() => {
    const on = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
        e.preventDefault()
        formRef.current?.requestSubmit()
      } else if (e.key === 'Escape' && !document.querySelector('.modal-backdrop')) {
        onCancel()
      }
    }
    window.addEventListener('keydown', on)
    return () => window.removeEventListener('keydown', on)
  }, [onCancel])
  useEffect(() => {
    if (!dirty) return
    const on = (e: BeforeUnloadEvent) => e.preventDefault()
    window.addEventListener('beforeunload', on)
    return () => window.removeEventListener('beforeunload', on)
  }, [dirty])

  const set = (code: string, v: unknown) => setValues((s) => ({ ...s, [code]: v }))
  const readonly = useMemo(() => new Set(app.field_perms?.readonly ?? []), [app])
  const shown = (f: Field) => showIfMatches(app, f.show_if, preview, status)

  const save = async (e: React.FormEvent) => {
    e.preventDefault()
    setSaving(true)
    setError(null)
    setErrors({})
    try {
      // 編集できない項目はサーバー側でも無視されるが、送らない
      const body = { values: Object.fromEntries(Object.entries(values).filter(([k]) => !readonly.has(k))), revision }
      const d: RecordDetail = recordId
        ? await put(`/t/${tid}/apps/${app.id}/records/${recordId}`, body)
        : await post(`/t/${tid}/apps/${app.id}/records`, body)
      onSaved(d)
    } catch (err) {
      if (err instanceof ApiError && err.fields.length) {
        const m: Record<string, string> = {}
        for (const f of err.fields) m[f.field] = f.message
        setErrors(m)
        setError(err.message)
        const first = document.getElementById(`f_${err.fields[0].field}`)
        first?.scrollIntoView({ behavior: 'smooth', block: 'center' })
      } else setError(errorMessage(err))
    } finally {
      setSaving(false)
    }
  }

  return (
    <form className="record-form" onSubmit={save} ref={formRef}>
      <ErrorBox error={error} />
      {sections(app.fields.filter((f) => f.type !== 'related')).map((s, i) => (
        <fieldset key={i} className="form-section">
          {s.title && <legend>{s.title}</legend>}
          <div className="form-grid">
            {s.fields.filter(shown).map((f) => (
              <div key={f.code} className={'form-field' + (f.width === 'half' ? ' half' : '')}>
                <label htmlFor={`f_${f.code}`}>
                  {f.label}
                  {f.required && !readonly.has(f.code) && <span className="req">*</span>}
                  {readonly.has(f.code) && <span className="muted small"> （閲覧のみ）</span>}
                </label>
                {f.type === 'calc' ? (
                  <div className="calc-value">{fmtNumber(preview[f.code], f) || '—'}</div>
                ) : readonly.has(f.code) ? (
                  <div className="readonly-value"><FieldValue field={f} value={values[f.code]} /></div>
                ) : (
                  <FieldInput
                    field={f}
                    value={values[f.code]}
                    onChange={(v) => set(f.code, v)}
                    appId={app.id}
                    error={errors[f.code]}
                    onLookup={(vals) => setValues((s) => ({ ...s, ...vals }))}
                  />
                )}
                {f.help && <div className="help">{f.help}</div>}
                {errors[f.code] && <div id={`err_${f.code}`} className="field-error" role="alert">{errors[f.code]}</div>}
              </div>
            ))}
          </div>
        </fieldset>
      ))}
      <div className="form-actions sticky">
        {dirty && <span className="muted small grow">未保存の変更があります</span>}
        <span className="muted small hide-mobile">Ctrl+S で保存 / Esc でキャンセル</span>
        <button type="button" className="btn ghost" onClick={onCancel} disabled={saving}>キャンセル</button>
        <button type="submit" className="btn primary" disabled={saving}>{saving ? '保存中…' : '保存'}</button>
      </div>
    </form>
  )
}
