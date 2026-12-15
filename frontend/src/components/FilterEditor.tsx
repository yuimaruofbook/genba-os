import { SYSTEM_FIELDS } from '../format'
import { useTenant } from '../session'
import type { AppDef, Condition } from '../types'

const OPS: Record<string, [string, string][]> = {
  str: [['eq', '等しい'], ['ne', '等しくない'], ['contains', '含む'], ['not_contains', '含まない'], ['empty', '空である'], ['not_empty', '空でない']],
  num: [['eq', '＝'], ['ne', '≠'], ['gte', '以上'], ['lte', '以下'], ['gt', 'より大きい'], ['lt', '未満'], ['empty', '空である'], ['not_empty', '空でない']],
  date: [['eq', '等しい'], ['gte', '以降'], ['lte', '以前'], ['gt', 'より後'], ['lt', 'より前'], ['empty', '空である'], ['not_empty', '空でない']],
  choice: [['eq', '等しい'], ['ne', '等しくない'], ['empty', '空である'], ['not_empty', '空でない']],
  arr: [['eq', '含む'], ['ne', '含まない'], ['empty', '空である'], ['not_empty', '空でない']],
  user: [['eq', '含む'], ['ne', '含まない'], ['empty', '空である'], ['not_empty', '空でない']],
  user1: [['eq', '等しい'], ['ne', '等しくない']],
  file: [['empty', '空である'], ['not_empty', '空でない']],
}

export const RELATIVE_DATES: [string, string][] = [
  ['$today', '今日'],
  ['$today-1', '昨日'],
  ['$today+1', '明日'],
  ['$today-6', '7日前'],
  ['$today-29', '30日前'],
  ['$today+7', '7日後'],
]

export function relativeDateLabel(v: string) {
  return RELATIVE_DATES.find(([x]) => x === v)?.[1] ?? v.replace('$today', '今日')
}

export function fieldKind(app: AppDef, code: string): string {
  const sys = SYSTEM_FIELDS.find((s) => s.code === code)
  if (sys) return sys.kind
  const f = app.fields.find((x) => x.code === code)
  if (!f) return 'str'
  switch (f.type) {
    case 'number':
    case 'calc':
      return 'num'
    case 'date':
    case 'datetime':
      return 'date'
    case 'radio':
    case 'dropdown':
      return 'choice'
    case 'checkbox':
      return 'arr'
    case 'user':
      return 'user'
    case 'file':
      return 'file'
    default:
      return 'str'
  }
}

export function filterableFields(app: AppDef) {
  const list: { code: string; label: string }[] = app.fields
    .filter((f) => f.type !== 'section' && f.type !== 'related' && f.type !== 'table')
    .map((f) => ({ code: f.code, label: f.label }))
  for (const s of SYSTEM_FIELDS) {
    if ((s.code === '$status' || s.code === '$assignee') && !app.settings.workflow.enabled) continue
    list.push({ code: s.code, label: s.label })
  }
  return list
}

/** 条件の値入力 */
export function ConditionValue({ app, cond, onChange }: { app: AppDef; cond: Condition; onChange: (v: unknown) => void }) {
  const { members } = useTenant()
  const kind = fieldKind(app, cond.field)
  if (cond.op === 'empty' || cond.op === 'not_empty') return null
  const f = app.fields.find((x) => x.code === cond.field)
  const v = (cond.value ?? '') as string
  if (kind === 'user' || kind === 'user1') {
    return (
      <select value={v} onChange={(e) => onChange(e.target.value)}>
        <option value="$me">ログインユーザー（自分）</option>
        {members.map((m) => (
          <option key={m.id} value={m.id}>{m.name}</option>
        ))}
      </select>
    )
  }
  if (cond.field === '$status') {
    return (
      <select value={v} onChange={(e) => onChange(e.target.value)}>
        <option value=""></option>
        {app.settings.workflow.statuses.map((s) => (
          <option key={s.name} value={s.name}>{s.name}</option>
        ))}
      </select>
    )
  }
  if (f && (kind === 'choice' || kind === 'arr')) {
    return (
      <select value={v} onChange={(e) => onChange(e.target.value)}>
        <option value=""></option>
        {(f.options ?? []).map((o) => (
          <option key={o} value={o}>{o}</option>
        ))}
      </select>
    )
  }
  if (kind === 'date') {
    // 「今日」「7日前」などの相対日付（毎日自動で変わる）か、日付の直接指定
    const rel = v.startsWith('$today')
    return (
      <span className="row tight">
        <select value={rel ? v : ''} onChange={(e) => onChange(e.target.value)} aria-label="日付の指定方法">
          {RELATIVE_DATES.map(([val, label]) => (
            <option key={val} value={val}>{label}</option>
          ))}
          <option value="">日付を指定…</option>
        </select>
        {!rel && <input type={f?.type === 'datetime' ? 'datetime-local' : 'date'} value={v} onChange={(e) => onChange(e.target.value)} />}
      </span>
    )
  }
  return <input value={v} inputMode={kind === 'num' ? 'decimal' : undefined} onChange={(e) => onChange(e.target.value)} placeholder="値" />
}

export function FilterEditor({ app, value, onChange }: { app: AppDef; value: Condition[]; onChange: (v: Condition[]) => void }) {
  const fields = filterableFields(app)
  const set = (i: number, c: Partial<Condition>) => onChange(value.map((x, j) => (j === i ? { ...x, ...c } : x)))
  return (
    <div className="filter-editor">
      {value.length === 0 && <div className="muted small">条件なし（すべてのレコード）</div>}
      {value.map((c, i) => {
        const kind = fieldKind(app, c.field)
        const ops = OPS[kind] ?? OPS.str
        return (
          <div key={i} className="filter-row">
            <select
              value={c.field}
              onChange={(e) => {
                const k = fieldKind(app, e.target.value)
                const op = (OPS[k] ?? OPS.str)[0][0]
                set(i, { field: e.target.value, op, value: k === 'user' || k === 'user1' ? '$me' : '' })
              }}
            >
              {fields.map((f) => (
                <option key={f.code} value={f.code}>{f.label}</option>
              ))}
            </select>
            <select value={c.op} onChange={(e) => set(i, { op: e.target.value })}>
              {ops.map(([k, l]) => (
                <option key={k} value={k}>{l}</option>
              ))}
            </select>
            <ConditionValue app={app} cond={c} onChange={(v) => set(i, { value: v })} />
            <button type="button" className="icon-btn" onClick={() => onChange(value.filter((_, j) => j !== i))} aria-label="条件を削除">✕</button>
          </div>
        )
      })}
      <button
        type="button"
        className="btn small ghost"
        onClick={() => {
          const f = fields[0]
          if (!f) return
          const k = fieldKind(app, f.code)
          onChange([...value, { field: f.code, op: (OPS[k] ?? OPS.str)[0][0], value: '' }])
        }}
      >
        ＋ 条件を追加
      </button>
    </div>
  )
}
