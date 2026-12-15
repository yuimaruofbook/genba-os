import { useEffect, useMemo, useState } from 'react'
import { errorMessage, get, qs } from '../api'
import { useTenant } from '../session'
import type { AppDef, Condition } from '../types'
import { ErrorBox } from './ui'

/** 集計: グラフ（横棒・縦棒・積み上げ・折れ線・円）とクロス集計表 */

type ChartKind = 'bar' | 'column' | 'stacked' | 'line' | 'pie' | 'table'
type Fn = 'sum' | 'avg' | 'max' | 'min'
type Key = string | number | null
interface Row1 { key: Key; count: number; sum: number | null }
interface Row2 extends Row1 { key2: Key }

const CHARTS: [ChartKind, string][] = [
  ['bar', '横棒'], ['column', '縦棒'], ['stacked', '積み上げ'], ['line', '折れ線'], ['pie', '円'], ['table', '表'],
]
const FN_LABEL: Record<Fn, string> = { sum: '合計', avg: '平均', max: '最大', min: '最小' }
/** 系列色は固定順（並び順で塗り替えない）。8色目以降は「その他」にまとめる */
const SERIES = 8
const OTHER = '__other__'

interface Axis { code: string; label: string; type: string }

function axes(app: AppDef): Axis[] {
  return [
    ...app.fields
      .filter((f) => ['dropdown', 'radio', 'checkbox', 'user', 'date', 'datetime', 'text', 'lookup', 'link', 'email', 'phone'].includes(f.type))
      .map((f) => ({ code: f.code, label: f.label, type: f.type })),
    ...(app.settings.workflow.enabled ? [{ code: '$status', label: 'ステータス', type: 'status' }] : []),
    { code: '$created_by', label: '作成者', type: 'user' },
    { code: '$created_at', label: '作成日時', type: 'date' },
  ]
}

const isDateAxis = (a?: Axis) => a?.type === 'date' || a?.type === 'datetime'
const fmt = (n: number) => (Number.isInteger(n) ? n.toLocaleString() : n.toLocaleString(undefined, { maximumFractionDigits: 2 }))

/** 日付の集計キー（YYYY / YYYY-MM / YYYY-MM-DD）→ その期間の絞り込み条件 */
function keyConds(a: Axis, key: Key, unit: string): Condition[] {
  if (key === null || key === '') return [{ field: a.code, op: 'empty', value: '' }]
  if (!isDateAxis(a)) return [{ field: a.code, op: 'eq', value: key }]
  const k = String(key)
  let end: string
  if (unit === 'year') end = `${Number(k) + 1}-01-01`
  else if (unit === 'day') {
    const d = new Date(`${k}T00:00:00`)
    d.setDate(d.getDate() + 1)
    end = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
  } else {
    const [y, m] = k.split('-').map(Number)
    end = m === 12 ? `${y + 1}-01-01` : `${y}-${String(m + 1).padStart(2, '0')}-01`
  }
  const start = unit === 'year' ? `${k}-01-01` : unit === 'day' ? k : `${k}-01`
  return [{ field: a.code, op: 'gte', value: start }, { field: a.code, op: 'lt', value: end }]
}

export function AggregateView({
  app,
  params,
  initial,
  onDrill,
}: {
  app: AppDef
  params: Record<string, unknown>
  /** URL のクエリ（agg_* を読む） */
  initial: URLSearchParams
  /** 表・グラフの値をクリックしたとき、その条件で一覧を開く */
  onDrill: (conds: Condition[]) => void
}) {
  const { tid, userName } = useTenant()
  const list = useMemo(() => axes(app), [app])
  const nums = app.fields.filter((f) => f.type === 'number' || f.type === 'calc')
  const pick = (k: string, ok: (v: string) => boolean, d: string) => {
    const v = initial.get(k)
    return v !== null && ok(v) ? v : d
  }
  const [by, setBy] = useState(() => pick('agg_by', (v) => list.some((a) => a.code === v), list[0]?.code ?? '$created_at'))
  const [by2, setBy2] = useState(() => pick('agg_by2', (v) => list.some((a) => a.code === v), ''))
  const [unit, setUnit] = useState(() => pick('agg_unit', (v) => ['day', 'month', 'year'].includes(v), 'month'))
  const [unit2, setUnit2] = useState(() => pick('agg_unit2', (v) => ['day', 'month', 'year'].includes(v), 'month'))
  const [val, setVal] = useState(() => pick('agg_val', (v) => nums.some((f) => f.code === v), ''))
  const [fn, setFn] = useState<Fn>(() => pick('agg_fn', (v) => v in FN_LABEL, 'sum') as Fn)
  const [chart, setChart] = useState<ChartKind>(() => pick('agg_chart', (v) => CHARTS.some(([k]) => k === v), 'bar') as ChartKind)
  const [rows, setRows] = useState<Row1[] | null>(null)
  const [pivot, setPivot] = useState<Row2[] | null>(null)
  const [error, setError] = useState<string | null>(null)

  const a1 = list.find((x) => x.code === by)
  const a2 = list.find((x) => x.code === by2)
  const additive = !val || fn === 'sum'

  // 設定を URL に残す（再読み込み・共有で同じ表示になる）。履歴は増やさない
  useEffect(() => {
    const [path, search] = location.hash.slice(1).split('?')
    const u = new URLSearchParams(search ?? '')
    const set = (k: string, v: string, d: string) => (v && v !== d ? u.set(k, v) : u.delete(k))
    u.set('agg', '1')
    set('agg_by', by, '')
    set('agg_by2', by2, '')
    set('agg_unit', isDateAxis(a1) ? unit : '', 'month')
    set('agg_unit2', isDateAxis(a2) ? unit2 : '', 'month')
    set('agg_val', val, '')
    set('agg_fn', val ? fn : '', 'sum')
    set('agg_chart', chart, 'bar')
    history.replaceState(history.state, '', `#${path}?${u.toString()}`)
  }, [by, by2, unit, unit2, val, fn, chart, a1, a2])

  useEffect(() => {
    const base = { ...params, sort: undefined, order: undefined, group_by: by, unit: isDateAxis(a1) ? unit : undefined, sum: val || undefined, agg: val ? fn : undefined }
    let on = true
    setError(null)
    Promise.all([
      get(`/t/${tid}/apps/${app.id}/aggregate` + qs(base)),
      by2 ? get(`/t/${tid}/apps/${app.id}/aggregate` + qs({ ...base, group_by2: by2, unit2: isDateAxis(a2) ? unit2 : undefined })) : Promise.resolve(null),
    ])
      .then(([r1, r2]) => {
        if (!on) return
        setRows(r1.groups)
        setPivot(r2 ? r2.groups : null)
      })
      .catch((e) => on && setError(errorMessage(e)))
    return () => {
      on = false
    }
  }, [tid, app.id, params, by, by2, unit, unit2, val, fn, a1, a2])

  const label = (a: Axis | undefined, k: Key) => {
    if (k === OTHER) return 'その他'
    if (k === null || k === '') return '（未入力）'
    if (a?.type === 'user') return userName(String(k))
    return String(k)
  }
  const metric = (r: Row1) => (val ? r.sum ?? 0 : r.count)
  const valueName = val ? `${nums.find((f) => f.code === val)?.label ?? val}の${FN_LABEL[fn]}` : '件数'

  // クロス集計: 行キー・列キーと値
  const cross = useMemo(() => {
    if (!pivot) return null
    const rowKeys = (rows ?? []).map((r) => r.key)
    const colTotals = new Map<Key, number>()
    const cell = new Map<string, Row2>()
    for (const p of pivot) {
      colTotals.set(p.key2, (colTotals.get(p.key2) ?? 0) + metric(p))
      cell.set(JSON.stringify([p.key, p.key2]), p)
      if (!rowKeys.some((k) => k === p.key)) rowKeys.push(p.key)
    }
    let colKeys = [...colTotals.keys()]
    if (isDateAxis(a2)) colKeys.sort((x, y) => String(x ?? '').localeCompare(String(y ?? '')))
    else colKeys.sort((x, y) => (colTotals.get(y) ?? 0) - (colTotals.get(x) ?? 0))
    colKeys = colKeys.slice(0, 50)
    const get = (rk: Key, ck: Key) => cell.get(JSON.stringify([rk, ck]))
    return { rowKeys, colKeys, get }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pivot, rows, val, a2])

  const drill = (k1: Key, k2?: Key) => {
    if (!a1 || k1 === OTHER) return
    const conds = keyConds(a1, k1, unit)
    if (a2 && k2 !== undefined && k2 !== OTHER) conds.push(...keyConds(a2, k2, unit2))
    onDrill(conds)
  }

  const needs2 = chart === 'stacked'
  return (
    <div className="panel agg-panel">
      <div className="row wrap agg-controls">
        <label>
          グラフ
          <div className="seg" role="radiogroup" aria-label="グラフの種類">
            {CHARTS.map(([k, l]) => (
              <button key={k} type="button" role="radio" aria-checked={chart === k} className={chart === k ? 'on' : ''} onClick={() => setChart(k)}>{l}</button>
            ))}
          </div>
        </label>
        <label>
          {by2 || needs2 || chart === 'table' ? '行' : '分類'}
          <select value={by} onChange={(e) => setBy(e.target.value)}>
            {list.map((x) => <option key={x.code} value={x.code}>{x.label}</option>)}
          </select>
        </label>
        {isDateAxis(a1) && (
          <label>
            単位
            <select value={unit} onChange={(e) => setUnit(e.target.value)}>
              <option value="day">日</option><option value="month">月</option><option value="year">年</option>
            </select>
          </label>
        )}
        {(needs2 || chart === 'table' || by2) && (
          <label>
            列（クロス集計）
            <select value={by2} onChange={(e) => setBy2(e.target.value)}>
              <option value="">なし</option>
              {list.filter((x) => x.code !== by).map((x) => <option key={x.code} value={x.code}>{x.label}</option>)}
            </select>
          </label>
        )}
        {by2 && isDateAxis(a2) && (
          <label>
            列の単位
            <select value={unit2} onChange={(e) => setUnit2(e.target.value)}>
              <option value="day">日</option><option value="month">月</option><option value="year">年</option>
            </select>
          </label>
        )}
        <label>
          集計値
          <select value={val} onChange={(e) => setVal(e.target.value)}>
            <option value="">件数</option>
            {nums.map((f) => <option key={f.code} value={f.code}>{f.label}</option>)}
          </select>
        </label>
        {val && (
          <label>
            集計方法
            <select value={fn} onChange={(e) => setFn(e.target.value as Fn)}>
              {(Object.keys(FN_LABEL) as Fn[]).map((k) => <option key={k} value={k}>{FN_LABEL[k]}</option>)}
            </select>
          </label>
        )}
      </div>
      <ErrorBox error={error} />
      {rows && rows.length === 0 && <p className="muted">データがありません</p>}
      {rows && rows.length > 0 && (
        <div className="agg-body">
          {chart === 'bar' && <HBars rows={rows} metric={metric} label={(k) => label(a1, k)} onPick={(k) => drill(k)} />}
          {chart === 'column' && <Columns rows={rows} metric={metric} label={(k) => label(a1, k)} onPick={(k) => drill(k)} name={valueName} />}
          {chart === 'line' && <Line rows={rows} metric={metric} label={(k) => label(a1, k)} onPick={(k) => drill(k)} name={valueName} />}
          {chart === 'pie' &&
            (additive ? <Pie rows={rows} metric={metric} label={(k) => label(a1, k)} onPick={(k) => drill(k)} /> : <p className="muted">円グラフは件数・合計のときに使えます（平均・最大・最小は全体に対する割合になりません）。</p>)}
          {chart === 'stacked' &&
            (!by2 ? (
              <p className="muted">「列（クロス集計）」で色分けする項目を選んでください。</p>
            ) : !additive ? (
              <p className="muted">積み上げは件数・合計のときに使えます。</p>
            ) : cross ? (
              <Stacked cross={cross} metric={metric} l1={(k) => label(a1, k)} l2={(k) => label(a2, k)} onPick={drill} name={valueName} />
            ) : null)}
          {chart === 'table' &&
            (by2 && cross ? (
              <CrossTable cross={cross} metric={metric} additive={additive} l1={(k) => label(a1, k)} l2={(k) => label(a2, k)} onPick={drill} name={valueName} t1={a1?.label ?? ''} />
            ) : (
              <SimpleTable rows={rows} metric={metric} additive={additive} label={(k) => label(a1, k)} onPick={(k) => drill(k)} name={valueName} t1={a1?.label ?? ''} />
            ))}
          <p className="muted small agg-note">
            {valueName}{rows.length >= 200 ? '（上位200件）' : ''}。グラフや表の値をクリックすると、その条件で一覧を開きます。
          </p>
        </div>
      )}
    </div>
  )
}

type Common = { metric: (r: Row1) => number; label: (k: Key) => string; onPick: (k: Key) => void }

function HBars({ rows, metric, label, onPick }: Common & { rows: Row1[] }) {
  const max = Math.max(1, ...rows.map(metric).map(Math.abs))
  return (
    <div className="bars">
      {rows.map((r, i) => (
        <button key={i} type="button" className="bar-row bar-btn" onClick={() => onPick(r.key)} title={`${label(r.key)}: ${fmt(metric(r))}`}>
          <span className="bar-label">{label(r.key)}</span>
          <span className="bar-track"><span className="bar" style={{ width: `${(Math.abs(metric(r)) / max) * 100}%` }} /></span>
          <span className="bar-value">{fmt(metric(r))}</span>
        </button>
      ))}
    </div>
  )
}

/** 縦軸の目盛り（0 から始まるきりの良い値） */
function ticks(max: number): number[] {
  if (max <= 0) return [0, 1]
  const raw = max / 4
  const mag = 10 ** Math.floor(Math.log10(raw))
  const step = [1, 2, 2.5, 5, 10].map((m) => m * mag).find((s) => s >= raw) ?? raw
  const out = []
  for (let v = 0; v <= max + step * 0.001; v += step) out.push(v)
  if (out[out.length - 1] < max) out.push(out[out.length - 1] + step)
  return out
}

const W = 720
const H = 280
const PAD = { l: 64, r: 12, t: 12, b: 56 }

function Frame({ max, n, label, keys, children }: { max: number; n: number; label: (k: Key) => string; keys: Key[]; children: React.ReactNode }) {
  const t = ticks(max)
  const top = t[t.length - 1]
  const y = (v: number) => PAD.t + (H - PAD.t - PAD.b) * (1 - v / top)
  const bw = (W - PAD.l - PAD.r) / Math.max(1, n)
  const every = Math.ceil(n / 14)
  return (
    <>
      {t.map((v) => (
        <g key={v}>
          <line className="grid-line" x1={PAD.l} x2={W - PAD.r} y1={y(v)} y2={y(v)} />
          <text className="axis-text" x={PAD.l - 6} y={y(v) + 4} textAnchor="end">{fmt(v)}</text>
        </g>
      ))}
      {keys.map((k, i) =>
        i % every === 0 ? (
          <text key={i} className="axis-text" x={PAD.l + bw * (i + 0.5)} y={H - PAD.b + 16} textAnchor="middle">
            {label(k).length > 10 ? label(k).slice(0, 9) + '…' : label(k)}
          </text>
        ) : null,
      )}
      {children}
    </>
  )
}

function scaleOf(max: number) {
  const t = ticks(max)
  const top = t[t.length - 1]
  return (v: number) => PAD.t + (H - PAD.t - PAD.b) * (1 - Math.max(0, v) / top)
}

function Columns({ rows, metric, label, onPick, name }: Common & { rows: Row1[]; name: string }) {
  const max = Math.max(0, ...rows.map(metric))
  const y = scaleOf(max)
  const bw = (W - PAD.l - PAD.r) / rows.length
  const w = Math.max(2, Math.min(48, bw - 2))
  return (
    <div className="chart-scroll">
      <svg className="chart" viewBox={`0 0 ${W} ${H}`} role="img" aria-label={`${name}の縦棒グラフ`}>
        <Frame max={max} n={rows.length} label={label} keys={rows.map((r) => r.key)}>
          {rows.map((r, i) => {
            const x = PAD.l + bw * i + (bw - w) / 2
            const top = y(metric(r))
            const h = Math.max(0, H - PAD.b - top)
            return (
              <g key={i} className="mark" onClick={() => onPick(r.key)}>
                <rect className="hit" x={PAD.l + bw * i} y={PAD.t} width={bw} height={H - PAD.t - PAD.b} />
                <path className="s1" d={roundTop(x, top, w, h)} />
                <title>{`${label(r.key)}: ${fmt(metric(r))}`}</title>
              </g>
            )
          })}
        </Frame>
      </svg>
    </div>
  )
}

/** 上端だけ角丸（4px）の棒 */
function roundTop(x: number, y: number, w: number, h: number) {
  const r = Math.min(4, w / 2, h)
  return `M${x},${y + h}V${y + r}Q${x},${y} ${x + r},${y}H${x + w - r}Q${x + w},${y} ${x + w},${y + r}V${y + h}Z`
}

function Line({ rows, metric, label, onPick, name }: Common & { rows: Row1[]; name: string }) {
  const max = Math.max(0, ...rows.map(metric))
  const y = scaleOf(max)
  const bw = (W - PAD.l - PAD.r) / rows.length
  const pts = rows.map((r, i) => [PAD.l + bw * (i + 0.5), y(metric(r))] as const)
  return (
    <div className="chart-scroll">
      <svg className="chart" viewBox={`0 0 ${W} ${H}`} role="img" aria-label={`${name}の折れ線グラフ`}>
        <Frame max={max} n={rows.length} label={label} keys={rows.map((r) => r.key)}>
          <polyline className="line s1" points={pts.map((p) => p.join(',')).join(' ')} />
          {rows.map((r, i) => (
            <g key={i} className="mark" onClick={() => onPick(r.key)}>
              <rect className="hit" x={PAD.l + bw * i} y={PAD.t} width={bw} height={H - PAD.t - PAD.b} />
              <circle className="dot s1" cx={pts[i][0]} cy={pts[i][1]} r={4} />
              <title>{`${label(r.key)}: ${fmt(metric(r))}`}</title>
            </g>
          ))}
        </Frame>
      </svg>
    </div>
  )
}

/** 上位7件＋その他（系列色は8色まで） */
function fold(rows: Row1[], metric: (r: Row1) => number): Row1[] {
  const sorted = [...rows].sort((a, b) => metric(b) - metric(a))
  if (sorted.length <= SERIES) return sorted
  const head = sorted.slice(0, SERIES - 1)
  const rest = sorted.slice(SERIES - 1)
  return [...head, { key: OTHER, count: rest.reduce<number>((s, r) => s + r.count, 0), sum: rest.reduce<number>((s, r) => s + (r.sum ?? 0), 0) }]
}

function Pie({ rows, metric, label, onPick }: Common & { rows: Row1[] }) {
  const items = fold(rows.filter((r) => metric(r) > 0), metric)
  const total = items.reduce<number>((s, r) => s + metric(r), 0)
  if (!total) return <p className="muted">正の値がありません</p>
  const R = 100
  const r0 = 58
  let a = -Math.PI / 2
  const arcs = items.map((r, i) => {
    const frac = metric(r) / total
    const a0 = a
    const a1 = a + frac * Math.PI * 2
    a = a1
    const large = a1 - a0 > Math.PI ? 1 : 0
    const p = (ang: number, rad: number) => `${110 + rad * Math.cos(ang)},${110 + rad * Math.sin(ang)}`
    const d =
      frac >= 0.9999
        ? `M${p(0, R)}A${R},${R} 0 1 1 ${p(Math.PI, R)}A${R},${R} 0 1 1 ${p(0, R)}M${p(0, r0)}A${r0},${r0} 0 1 0 ${p(Math.PI, r0)}A${r0},${r0} 0 1 0 ${p(0, r0)}Z`
        : `M${p(a0, R)}A${R},${R} 0 ${large} 1 ${p(a1, R)}L${p(a1, r0)}A${r0},${r0} 0 ${large} 0 ${p(a0, r0)}Z`
    return { r, i, d, frac }
  })
  return (
    <div className="pie-wrap">
      <svg className="chart pie" viewBox="0 0 220 220" role="img" aria-label="円グラフ">
        {arcs.map(({ r, i, d, frac }) => (
          <path key={i} className={`slice s${i + 1}`} d={d} onClick={() => onPick(r.key)}>
            <title>{`${label(r.key)}: ${fmt(metric(r))}（${(frac * 100).toFixed(1)}%）`}</title>
          </path>
        ))}
        <text className="pie-total" x={110} y={106} textAnchor="middle">{fmt(total)}</text>
        <text className="axis-text" x={110} y={124} textAnchor="middle">合計</text>
      </svg>
      <ul className="legend">
        {arcs.map(({ r, i, frac }) => (
          <li key={i}>
            <button type="button" className="link-btn" onClick={() => onPick(r.key)}>
              <span className={`swatch s${i + 1}`} />
              {label(r.key)}
              <span className="muted"> {fmt(metric(r))}（{(frac * 100).toFixed(1)}%）</span>
            </button>
          </li>
        ))}
      </ul>
    </div>
  )
}

interface Cross { rowKeys: Key[]; colKeys: Key[]; get: (r: Key, c: Key) => Row2 | undefined }

function Stacked({ cross, metric, l1, l2, onPick, name }: { cross: Cross; metric: (r: Row1) => number; l1: (k: Key) => string; l2: (k: Key) => string; onPick: (k1: Key, k2?: Key) => void; name: string }) {
  // 列（色分け）は合計の多い順に7件＋その他
  const totals = new Map<Key, number>()
  for (const ck of cross.colKeys) totals.set(ck, cross.rowKeys.reduce<number>((s, rk) => s + (cross.get(rk, ck) ? metric(cross.get(rk, ck)!) : 0), 0))
  const ordered = [...cross.colKeys].sort((a, b) => (totals.get(b) ?? 0) - (totals.get(a) ?? 0))
  const series: Key[] = ordered.length <= SERIES ? ordered : [...ordered.slice(0, SERIES - 1), OTHER]
  const inOther = new Set(ordered.slice(SERIES - 1))
  const v = (rk: Key, s: Key) =>
    s === OTHER
      ? [...inOther].reduce<number>((acc, ck) => acc + (cross.get(rk, ck) ? metric(cross.get(rk, ck)!) : 0), 0)
      : cross.get(rk, s) ? metric(cross.get(rk, s)!) : 0
  const stackTotals = cross.rowKeys.map((rk) => series.reduce<number>((s, k) => s + Math.max(0, v(rk, k)), 0))
  const max = Math.max(0, ...stackTotals)
  const y = scaleOf(max)
  const bw = (W - PAD.l - PAD.r) / cross.rowKeys.length
  const w = Math.max(2, Math.min(48, bw - 2))
  return (
    <>
      <ul className="legend inline">
        {series.map((s, i) => (
          <li key={i}><span className={`swatch s${i + 1}`} />{l2(s)}</li>
        ))}
      </ul>
      <div className="chart-scroll">
        <svg className="chart" viewBox={`0 0 ${W} ${H}`} role="img" aria-label={`${name}の積み上げ棒グラフ`}>
          <Frame max={max} n={cross.rowKeys.length} label={l1} keys={cross.rowKeys}>
            {cross.rowKeys.map((rk, i) => {
              const x = PAD.l + bw * i + (bw - w) / 2
              let acc = 0
              return (
                <g key={i}>
                  {series.map((s, j) => {
                    const val = Math.max(0, v(rk, s))
                    if (!val) return null
                    const y1 = y(acc + val)
                    const y0 = y(acc)
                    acc += val
                    // 区切りは 2px の隙間（面の色で塗る）
                    return (
                      <rect key={j} className={`seg-fill s${j + 1}`} x={x} y={y1} width={w} height={Math.max(0, y0 - y1)} onClick={() => onPick(rk, s)}>
                        <title>{`${l1(rk)} / ${l2(s)}: ${fmt(val)}`}</title>
                      </rect>
                    )
                  })}
                </g>
              )
            })}
          </Frame>
        </svg>
      </div>
    </>
  )
}

function CrossTable({ cross, metric, additive, l1, l2, onPick, name, t1 }: { cross: Cross; metric: (r: Row1) => number; additive: boolean; l1: (k: Key) => string; l2: (k: Key) => string; onPick: (k1: Key, k2?: Key) => void; name: string; t1: string }) {
  const cellV = (rk: Key, ck: Key) => {
    const c = cross.get(rk, ck)
    return c ? metric(c) : null
  }
  const rowTotal = (rk: Key) => cross.colKeys.reduce<number>((s, ck) => s + (cellV(rk, ck) ?? 0), 0)
  const colTotal = (ck: Key) => cross.rowKeys.reduce<number>((s, rk) => s + (cellV(rk, ck) ?? 0), 0)
  const grand = cross.rowKeys.reduce<number>((s, rk) => s + rowTotal(rk), 0)
  return (
    <div className="table-wrap">
      <table className="table cross-table" aria-label={`${name}のクロス集計表`}>
        <thead>
          <tr>
            <th>{t1}</th>
            {cross.colKeys.map((ck, i) => <th key={i} className="num">{l2(ck)}</th>)}
            {additive && <th className="num total">合計</th>}
          </tr>
        </thead>
        <tbody>
          {cross.rowKeys.map((rk, i) => (
            <tr key={i}>
              <th scope="row"><button type="button" className="link-btn" onClick={() => onPick(rk)}>{l1(rk)}</button></th>
              {cross.colKeys.map((ck, j) => {
                const v = cellV(rk, ck)
                return (
                  <td key={j} className="num">
                    {v === null ? <span className="muted">—</span> : <button type="button" className="link-btn" onClick={() => onPick(rk, ck)}>{fmt(v)}</button>}
                  </td>
                )
              })}
              {additive && <td className="num total">{fmt(rowTotal(rk))}</td>}
            </tr>
          ))}
        </tbody>
        {additive && (
          <tfoot>
            <tr>
              <th>合計</th>
              {cross.colKeys.map((ck, j) => <td key={j} className="num total">{fmt(colTotal(ck))}</td>)}
              <td className="num total">{fmt(grand)}</td>
            </tr>
          </tfoot>
        )}
      </table>
    </div>
  )
}

function SimpleTable({ rows, metric, additive, label, onPick, name, t1 }: Common & { rows: Row1[]; additive: boolean; name: string; t1: string }) {
  const total = rows.reduce<number>((s, r) => s + metric(r), 0)
  return (
    <div className="table-wrap">
      <table className="table cross-table">
        <thead>
          <tr>
            <th>{t1}</th>
            <th className="num">{name}</th>
            {additive && <th className="num">構成比</th>}
            <th className="num">件数</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((r, i) => (
            <tr key={i}>
              <th scope="row"><button type="button" className="link-btn" onClick={() => onPick(r.key)}>{label(r.key)}</button></th>
              <td className="num">{fmt(metric(r))}</td>
              {additive && <td className="num">{total ? ((metric(r) / total) * 100).toFixed(1) + '%' : '—'}</td>}
              <td className="num">{r.count.toLocaleString()}</td>
            </tr>
          ))}
        </tbody>
        {additive && (
          <tfoot>
            <tr>
              <th>合計</th>
              <td className="num total">{fmt(total)}</td>
              <td className="num">100%</td>
              <td className="num">{rows.reduce<number>((s, r) => s + r.count, 0).toLocaleString()}</td>
            </tr>
          </tfoot>
        )}
      </table>
    </div>
  )
}
