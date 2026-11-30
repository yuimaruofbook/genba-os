import { useMemo, useState } from 'react'
import { ApiError, errorMessage, post, put } from '../api'
import { evalExpr, parseExpr, roundTo, rowCalc } from '../calc'
import { fmtNumber } from '../format'
import { useTenant } from '../session'
import type { AppDef, Field, RecordDetail, Values } from '../types'
import { FieldInput } from './fields'
import { ErrorBox } from './ui'

export function initialValues(app: AppDef, from?: Values): Values {
  const v: Values = {}
  for (const f of app.fields) {
    if (f.type === 'section' || f.type === 'calc') continue
    if (from && f.code in from) v[f.code] = f.type === 'file' ? [] : from[f.code]
    else if (f.default !== undefined && f.default !== null) v[f.code] = f.default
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
  onSaved,
  onCancel,
}: {
  app: AppDef
  initial: Values
  recordId?: number
  revision?: number
  onSaved: (d: RecordDetail) => void
  onCancel: () => void
}) {
  const { tid } = useTenant()
  const [values, setValues] = useState<Values>(initial)
  const [errors, setErrors] = useState<Record<string, string>>({})
  const [error, setError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  const preview = useMemo(() => calcPreview(app, values), [app, values])

  const set = (code: string, v: unknown) => setValues((s) => ({ ...s, [code]: v }))

  const save = async (e: React.FormEvent) => {
    e.preventDefault()
    setSaving(true)
    setError(null)
    setErrors({})
    try {
      const body = { values, revision }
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
    <form className="record-form" onSubmit={save}>
      <ErrorBox error={error} />
      {sections(app.fields).map((s, i) => (
        <fieldset key={i} className="form-section">
          {s.title && <legend>{s.title}</legend>}
          <div className="form-grid">
            {s.fields.map((f) => (
              <div key={f.code} className={'form-field' + (f.width === 'half' ? ' half' : '')}>
                <label htmlFor={`f_${f.code}`}>
                  {f.label}
                  {f.required && <span className="req">*</span>}
                </label>
                {f.type === 'calc' ? (
                  <div className="calc-value">{fmtNumber(preview[f.code], f) || '—'}</div>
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
                {errors[f.code] && <div className="field-error">{errors[f.code]}</div>}
              </div>
            ))}
          </div>
        </fieldset>
      ))}
      <div className="form-actions sticky">
        <button type="button" className="btn ghost" onClick={onCancel} disabled={saving}>キャンセル</button>
        <button type="submit" className="btn primary" disabled={saving}>{saving ? '保存中…' : '保存'}</button>
      </div>
    </form>
  )
}
