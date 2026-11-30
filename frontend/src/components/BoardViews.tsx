import { useEffect, useMemo, useRef, useState } from 'react'
import { errorMessage, get, put, qs } from '../api'
import { recordTitle } from '../format'
import { navigate } from '../router'
import { useTenant } from '../session'
import type { AppDef, Condition, RecordData, ViewDef } from '../types'
import { ErrorBox, Loading } from './ui'
import { Icon } from './icons'

const LIMIT = 500

/** カンバン: ドロップダウン/ラジオ/ステータスで列を作り、カードをドラッグして値を変更する */
export function KanbanView({ app, view, params }: { app: AppDef; view: ViewDef; params: Record<string, unknown> }) {
  const { tid, userName } = useTenant()
  const [records, setRecords] = useState<RecordData[] | null>(null)
  const [total, setTotal] = useState(0)
  const [error, setError] = useState<string | null>(null)
  const [over, setOver] = useState<string | null>(null)
  // Pointer Events によるドラッグ（マウス・タッチ両対応。HTML5 DnD はスマホで動かないため使わない）
  const drag = useRef<{ id: number; x: number; y: number; moved: boolean; el: HTMLElement } | null>(null)
  const [ghost, setGhost] = useState<{ id: number; x: number; y: number } | null>(null)
  const colAt = (x: number, y: number) =>
    (document.elementsFromPoint(x, y).find((el) => !el.closest('.dragging'))?.closest('[data-col]') as HTMLElement | null)?.dataset.col ?? null
  const gf = view.config.group_field ?? ''
  const isStatus = gf === '$status'
  const field = app.fields.find((f) => f.code === gf)
  const columns = isStatus ? app.settings.workflow.statuses.map((s) => s.name) : field?.options ?? []
  const editable = !isStatus && !!field && app.perms.edit

  useEffect(() => {
    get(`/t/${tid}/apps/${app.id}/records` + qs({ ...params, limit: LIMIT }))
      .then((r) => {
        setRecords(r.records)
        setTotal(r.total)
      })
      .catch((e) => setError(errorMessage(e)))
  }, [tid, app.id, params])

  const groups = useMemo(() => {
    const m = new Map<string, RecordData[]>([['', []], ...columns.map((c) => [c, []] as [string, RecordData[]])])
    for (const r of records ?? []) {
      const k = isStatus ? r.status ?? '' : String(r.values[gf] ?? '')
      ;(m.get(k) ?? m.get('')!).push(r)
    }
    return m
  }, [records, columns, gf, isStatus])

  if (!gf || (!isStatus && !field)) return <ErrorBox error="ビューの設定で、列に使うフィールドを選んでください" />
  if (error && !records) return <ErrorBox error={error} />
  if (!records) return <Loading />

  const move = async (rid: number, to: string) => {
    const rec = records.find((r) => r.id === rid)
    if (!rec || String(rec.values[gf] ?? '') === to) return
    // 楽観的に更新し、失敗したら戻す
    const prev = records
    setRecords(records.map((r) => (r.id === rid ? { ...r, values: { ...r.values, [gf]: to } } : r)))
    try {
      const d = await put(`/t/${tid}/apps/${app.id}/records/${rid}`, { values: { [gf]: to }, revision: rec.revision })
      setRecords((rs) => (rs ?? []).map((r) => (r.id === rid ? d.record : r)))
      setError(null)
    } catch (e) {
      setRecords(prev)
      setError(errorMessage(e))
    }
  }

  const cardFields = (view.config.card_fields ?? []).map((c) => app.fields.find((f) => f.code === c)).filter(Boolean)
  return (
    <>
      <ErrorBox error={error} />
      {total > LIMIT && <p className="muted small">先頭 {LIMIT} 件を表示しています（全 {total} 件）。絞り込み条件で件数を減らしてください。</p>}
      <div className="kanban">
        {[...groups.entries()]
          .filter(([k, rs]) => k !== '' || rs.length > 0)
          .map(([col, rs]) => (
            <div
              key={col || '__none'}
              className={'kanban-col' + (over === col ? ' over' : '')}
              data-col={col}
            >
              <div className="kanban-head">
                <b>{col || '（未設定）'}</b>
                <span className="muted small">{rs.length}</span>
              </div>
              {rs.map((r) => (
                <div
                  key={r.id}
                  className={'kanban-card' + (ghost?.id === r.id ? ' dragging' : '') + (editable ? ' movable' : '')}
                  style={ghost?.id === r.id ? { transform: `translate(${ghost.x}px, ${ghost.y}px) rotate(2deg)` } : undefined}
                  onPointerDown={(e) => {
                    if (!editable || e.button !== 0) return
                    drag.current = { id: r.id, x: e.clientX, y: e.clientY, moved: false, el: e.currentTarget }
                  }}
                  onPointerMove={(e) => {
                    const d = drag.current
                    if (!d || d.id !== r.id) return
                    if (!d.moved && Math.hypot(e.clientX - d.x, e.clientY - d.y) < 6) return
                    if (!d.moved) {
                      d.moved = true
                      d.el.setPointerCapture(e.pointerId)
                    }
                    setGhost({ id: r.id, x: e.clientX - d.x, y: e.clientY - d.y })
                    setOver(colAt(e.clientX, e.clientY))
                  }}
                  onPointerUp={(e) => {
                    const d = drag.current
                    drag.current = null
                    setGhost(null)
                    setOver(null)
                    if (d?.moved) {
                      const to = colAt(e.clientX, e.clientY)
                      if (to !== null) move(d.id, to)
                    } else navigate(`/t/${tid}/apps/${app.id}/records/${r.id}`)
                  }}
                  onPointerCancel={() => {
                    drag.current = null
                    setGhost(null)
                    setOver(null)
                  }}
                  onClick={(e) => !editable && (e.preventDefault(), navigate(`/t/${tid}/apps/${app.id}/records/${r.id}`))}
                >
                  <div className="kanban-title">{recordTitle(app.fields, app.settings.title_field, r.values, r.id)}</div>
                  {cardFields.map((f) => {
                    const v = r.values[f!.code]
                    if (v === null || v === undefined || v === '' || (Array.isArray(v) && !v.length)) return null
                    const text = f!.type === 'user' ? (v as string[]).map(userName).join(', ') : Array.isArray(v) ? v.map((x) => (typeof x === 'object' ? x.name : x)).join(', ') : String(v)
                    return (
                      <div key={f!.code} className="small muted ellipsis">
                        {f!.label}: {text}
                      </div>
                    )
                  })}
                  {r.assignees.length > 0 && <div className="small muted row tight"><Icon name="user" size={13} /> {r.assignees.map(userName).join(', ')}</div>}
                </div>
              ))}
            </div>
          ))}
      </div>
      {isStatus && <p className="muted small">ステータスはレコード詳細画面のアクションで変更します（承認フローを経由するため）。</p>}
    </>
  )
}

const WEEK = ['日', '月', '火', '水', '木', '金', '土']
const pad = (n: number) => String(n).padStart(2, '0')
const ymd = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`

/** カレンダー: 日付フィールドで月表示 */
export function CalendarView({ app, view, params }: { app: AppDef; view: ViewDef; params: Record<string, unknown> }) {
  const { tid } = useTenant()
  const df = view.config.date_field ?? ''
  const field = app.fields.find((f) => f.code === df)
  const sys = df === '$created_at' || df === '$updated_at'
  const [month, setMonth] = useState(() => {
    const d = new Date()
    return new Date(d.getFullYear(), d.getMonth(), 1)
  })
  const [records, setRecords] = useState<RecordData[] | null>(null)
  const [error, setError] = useState<string | null>(null)

  const start = new Date(month.getFullYear(), month.getMonth(), 1 - month.getDay())
  const days = Array.from({ length: 42 }, (_, i) => new Date(start.getFullYear(), start.getMonth(), start.getDate() + i))
  const from = ymd(days[0])
  const to = ymd(new Date(days[41].getFullYear(), days[41].getMonth(), days[41].getDate() + 1))

  useEffect(() => {
    if (!df) return
    const base = (params.filters as Condition[] | undefined) ?? []
    const filters = [...base, { field: df, op: 'gte', value: from }, { field: df, op: 'lt', value: to }]
    setRecords(null)
    get(`/t/${tid}/apps/${app.id}/records` + qs({ ...params, filters, sort: df, order: 'asc', limit: LIMIT }))
      .then((r) => setRecords(r.records))
      .catch((e) => setError(errorMessage(e)))
  }, [tid, app.id, params, df, from, to])

  if (!df || (!field && !sys)) return <ErrorBox error="ビューの設定で、日付フィールドを選んでください" />
  const byDay = new Map<string, RecordData[]>()
  for (const r of records ?? []) {
    const raw = sys ? (df === '$created_at' ? r.created_at : r.updated_at) : String(r.values[df] ?? '')
    const key = sys ? ymd(new Date(raw)) : raw.slice(0, 10)
    byDay.set(key, [...(byDay.get(key) ?? []), r])
  }
  const today = ymd(new Date())
  return (
    <div className="calendar">
      <ErrorBox error={error} />
      <div className="row">
        <button className="btn small ghost" onClick={() => setMonth(new Date(month.getFullYear(), month.getMonth() - 1, 1))}>‹ 前月</button>
        <h3 className="grow center">
          {month.getFullYear()}年 {month.getMonth() + 1}月
        </h3>
        <button className="btn small ghost" onClick={() => setMonth(new Date(new Date().getFullYear(), new Date().getMonth(), 1))}>今月</button>
        <button className="btn small ghost" onClick={() => setMonth(new Date(month.getFullYear(), month.getMonth() + 1, 1))}>翌月 ›</button>
      </div>
      <div className="cal-grid">
        {WEEK.map((w, i) => (
          <div key={w} className={'cal-week' + (i === 0 ? ' sun' : i === 6 ? ' sat' : '')}>{w}</div>
        ))}
        {days.map((d) => {
          const k = ymd(d)
          const items = byDay.get(k) ?? []
          return (
            <div key={k} className={'cal-day' + (d.getMonth() !== month.getMonth() ? ' other' : '') + (k === today ? ' today' : '')}>
              <div className="cal-date">{d.getDate()}</div>
              {items.slice(0, 4).map((r) => (
                <a key={r.id} className="cal-item" href={`#/t/${tid}/apps/${app.id}/records/${r.id}`} title={recordTitle(app.fields, app.settings.title_field, r.values, r.id)}>
                  {field?.type === 'datetime' && <span className="muted">{String(r.values[df]).slice(11, 16)} </span>}
                  {recordTitle(app.fields, app.settings.title_field, r.values, r.id)}
                </a>
              ))}
              {items.length > 4 && <div className="small muted">他 {items.length - 4} 件</div>}
            </div>
          )
        })}
      </div>
      {!records && <Loading />}
    </div>
  )
}
