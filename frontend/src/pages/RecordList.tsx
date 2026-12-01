import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { api, del, errorMessage, get, post, put, qs } from '../api'
import { cellText, FieldInput, sysCellText } from '../components/fields'
import { CalendarView, KanbanView } from '../components/BoardViews'
import { FilterEditor, relativeDateLabel } from '../components/FilterEditor'
import { Icon } from '../components/icons'
import { Empty, ErrorBox, Modal, Skeleton, SkeletonRows } from '../components/ui'
import { isTyping } from '../keys'
import { rememberApp, rememberList } from '../theme'
import { recordTitle, statusTone, SYSTEM_FIELDS } from '../format'
import { confirmDialog, toast } from '../feedback'
import { navigate } from '../router'
import { useTenant } from '../session'
import type { AppDef, Condition, Field, Perms, RecordData, ViewConfig, ViewDef } from '../types'

const PAGE_SIZES = [20, 50, 100]

interface Col {
  code: string
  label: string
  field?: Field
  sortable: boolean
}

function buildCols(app: AppDef, codes: string[]): Col[] {
  const out: Col[] = []
  for (const c of codes) {
    const f = app.fields.find((x) => x.code === c && x.type !== 'section')
    if (f) out.push({ code: c, label: f.label, field: f, sortable: !['checkbox', 'user', 'file'].includes(f.type) })
    const s = SYSTEM_FIELDS.find((x) => x.code === c)
    if (s) out.push({ code: c, label: s.label, sortable: c !== '$assignee' })
  }
  return out
}

function defaultColumns(app: AppDef): string[] {
  const cols = app.fields.filter((f) => !['section', 'textarea', 'file', 'table'].includes(f.type)).slice(0, 7).map((f) => f.code)
  if (app.settings.workflow.enabled) cols.push('$status', '$assignee')
  cols.push('$updated_at')
  return cols
}

async function readCsvText(file: File): Promise<string> {
  const buf = await file.arrayBuffer()
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(buf)
  } catch {
    // Excel で保存された Shift_JIS の CSV にも対応
    return new TextDecoder('shift_jis').decode(buf)
  }
}

export function RecordList({ aid, query }: { aid: number; query: URLSearchParams }) {
  const { tid, userName, aiEnabled } = useTenant()
  const [aiQ, setAiQ] = useState('')
  const [aiBusy, setAiBusy] = useState(false)
  const [app, setApp] = useState<AppDef | null>(null)
  const [views, setViews] = useState<ViewDef[]>([])
  const [viewId, setViewId] = useState<number | null>(query.get('view') ? Number(query.get('view')) : null)
  const [q, setQ] = useState(query.get('q') ?? '')
  const [qInput, setQInput] = useState(query.get('q') ?? '')
  const searchRef = useRef<HTMLInputElement>(null)
  const [filters, setFilters] = useState<Condition[]>(() => {
    try {
      return JSON.parse(query.get('filters') ?? '[]')
    } catch {
      return []
    }
  })
  const [draftFilters, setDraftFilters] = useState<Condition[]>(filters)
  const [sort, setSort] = useState<{ field: string; dir: string } | null>(null)
  const [page, setPage] = useState(0)
  const [size, setSize] = useState(20)
  const [data, setData] = useState<{ records: RecordData[]; total: number; perms: Perms } | null>(null)
  const [selected, setSelected] = useState<Set<number>>(new Set())
  const [panel, setPanel] = useState<'none' | 'filter' | 'agg' | 'ai'>('none')
  const [viewEditor, setViewEditor] = useState<ViewDef | 'new' | null>(null)
  const [bulkOpen, setBulkOpen] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [loading, setLoading] = useState(false)

  const view = views.find((v) => v.id === viewId) ?? null

  const loadMeta = useCallback(async () => {
    const [a, v] = await Promise.all([get<AppDef>(`/t/${tid}/apps/${aid}`), get(`/t/${tid}/apps/${aid}/views`)])
    setApp(a)
    setViews(v.views)
  }, [tid, aid])

  useEffect(() => {
    loadMeta().catch((e) => setError(errorMessage(e)))
  }, [loadMeta])

  const listParams = useMemo(
    () => ({ view: viewId ?? undefined, q, filters: filters.length ? filters : undefined, sort: sort?.field, order: sort?.dir }),
    [viewId, q, filters, sort],
  )

  const loadRecords = useCallback(async () => {
    if (!app) return
    setLoading(true)
    try {
      const r = await get(`/t/${tid}/apps/${aid}/records` + qs({ ...listParams, limit: size, offset: page * size }))
      setData(r)
      setError(null)
    } catch (e) {
      setError(errorMessage(e))
    } finally {
      setLoading(false)
    }
  }, [app, tid, aid, listParams, size, page])

  useEffect(() => {
    loadRecords()
  }, [loadRecords])

  useEffect(() => {
    setSelected(new Set())
    // 詳細画面の「前へ / 次へ」用に、表示中の並びを覚えておく
    if (data) rememberList(aid, data.records.map((r) => r.id), location.hash)
  }, [data, aid])

  useEffect(() => {
    rememberApp(tid, aid)
  }, [tid, aid])

  // ショートカット: / で検索、N で新規
  useEffect(() => {
    const on = (e: KeyboardEvent) => {
      if (isTyping(e) || e.ctrlKey || e.metaKey || e.altKey) return
      if (e.key === '/') {
        e.preventDefault()
        searchRef.current?.focus()
      } else if (e.key.toLowerCase() === 'n' && (data?.perms ?? app?.perms)?.add) {
        navigate(`/t/${tid}/apps/${aid}/records/new`)
      }
    }
    window.addEventListener('keydown', on)
    return () => window.removeEventListener('keydown', on)
  }, [tid, aid, data, app])

  if (error && !app) return <ErrorBox error={error} />
  if (!app) return <SkeletonPage />

  const cols = buildCols(app, view?.config.columns.length ? view.config.columns : defaultColumns(app))
  const records = data?.records ?? []
  const perms = data?.perms ?? app.perms
  const pages = Math.max(1, Math.ceil((data?.total ?? 0) / size))

  const toggleSort = (c: Col) => {
    if (!c.sortable) return
    setPage(0)
    setSort(sort?.field === c.code ? { field: c.code, dir: sort.dir === 'asc' ? 'desc' : 'asc' } : { field: c.code, dir: 'asc' })
  }

  const exportUrl = `/api/t/${tid}/apps/${aid}/export.csv` + qs(listParams)

  const onImport = async (file: File | undefined) => {
    if (!file) return
    setError(null)
    try {
      const text = await readCsvText(file)
      const r = await api('POST', `/t/${tid}/apps/${aid}/import`, text, 'text/csv; charset=utf-8')
      toast.success(`CSVを取り込みました（追加 ${r.created}件 / 更新 ${r.updated}件）`)
      loadRecords()
    } catch (e) {
      setError('CSVの取り込みに失敗しました（1件も登録されていません）\n' + errorMessage(e))
    }
  }

  const bulkDelete = async () => {
    if (!(await confirmDialog({ title: `${selected.size}件のレコードを削除しますか？`, message: 'コメント・履歴・添付ファイルも削除され、元に戻せません。', confirmLabel: '削除する', danger: true }))) return
    try {
      const r = await post(`/t/${tid}/apps/${aid}/records/bulk-delete`, { ids: [...selected] })
      toast.success(`${r.deleted}件を削除しました`)
      loadRecords()
    } catch (e) {
      setError(errorMessage(e))
    }
  }

  const cell = (c: Col, r: RecordData) => (c.field ? cellText(c.field, r.values[c.field.code], userName) : sysCellText(c.code, r, userName))

  return (
    <div className="page wide">
      <div className="breadcrumb">
        <a href={`#/t/${tid}`}>ホーム</a> › {app.name}
      </div>
      <div className="page-head">
        <h1>
          <span className="app-icon small">{app.icon || '📄'}</span> {app.name}
          {data && <span className="count-pill">{data.total.toLocaleString()}件</span>}
        </h1>
        <div className="row">
          {app.perms.manage && (
            <a className="btn ghost" href={`#/t/${tid}/apps/${aid}/settings`}>
              <Icon name="settings" size={16} /> 設定
            </a>
          )}
          {perms.add && (
            <a className="btn primary" href={`#/t/${tid}/apps/${aid}/records/new`} title="ショートカット: N">
              <Icon name="plus" size={16} /> レコードを追加
            </a>
          )}
        </div>
      </div>
      {app.description && <p className="muted app-description">{app.description}</p>}

      {/* ビューはタブで切り替える（kintone の一覧切り替えに相当） */}
      <div className="view-tabs" role="tablist" aria-label="ビュー">
        {[{ id: null as number | null, name: 'すべて', kind: 'list' as ViewDef['kind'], shared: true }, ...views].map((v) => (
          <button
            key={v.id ?? 'all'}
            role="tab"
            aria-selected={viewId === v.id}
            className={'view-tab' + (viewId === v.id ? ' active' : '')}
            onClick={() => {
              setViewId(v.id)
              setSort(null)
              setPage(0)
            }}
          >
            <Icon name={({ card: 'card', kanban: 'kanban', calendar: 'calendar', list: 'list' } as const)[v.kind]} size={14} />
            {v.name}
            {!v.shared && <span className="tag">個人</span>}
          </button>
        ))}
      </div>

      <div className="toolbar">
        <button className="btn small ghost" onClick={() => setViewEditor(view ?? 'new')} title="ビューの作成・編集">
          <Icon name={view ? 'edit' : 'plus'} size={15} /> {view ? 'ビューを編集' : 'ビューを作成'}
        </button>
        <form
          className="search-form"
          onSubmit={(e) => {
            e.preventDefault()
            setPage(0)
            setQ(qInput)
          }}
        >
          <Icon name="search" size={16} />
          <input ref={searchRef} className="search" type="search" placeholder="キーワード検索（/）" value={qInput} onChange={(e) => setQInput(e.target.value)} />
        </form>
        <button className={'btn small ' + (panel === 'filter' || filters.length ? 'active' : 'ghost')} onClick={() => setPanel(panel === 'filter' ? 'none' : 'filter')}>
          <Icon name="filter" size={15} /> 絞り込み{filters.length ? `（${filters.length}）` : ''}
        </button>
        <button className={'btn small ' + (panel === 'agg' ? 'active' : 'ghost')} onClick={() => setPanel(panel === 'agg' ? 'none' : 'agg')}>
          <Icon name="chart" size={15} /> 集計
        </button>
        {aiEnabled && (
          <button className={'btn small ' + (panel === 'ai' ? 'active' : 'ghost')} onClick={() => setPanel(panel === 'ai' ? 'none' : 'ai')} title="自然な文章で絞り込み条件を作る">
            <Icon name="sparkles" size={15} /> AI に聞く
          </button>
        )}
        {app.perms.manage && (
          <a className="btn small ghost" href={`#/t/${tid}/automations?app=${aid}`} title="このアプリの自動化">
            <Icon name="zap" size={15} /> 自動化
          </a>
        )}
        <div className="spacer" />
        <a className="btn small ghost" href={exportUrl} title="表示中の条件で CSV を出力">
          <Icon name="download" size={15} /> CSV出力
        </a>
        {(perms.add || perms.edit) && (
          <label className="btn small ghost" title="CSV を取り込み（Excel の Shift_JIS にも対応）">
            <Icon name="upload" size={15} /> CSV取込
            <input type="file" accept=".csv,text/csv" hidden onChange={(e) => { onImport(e.target.files?.[0]); e.target.value = '' }} />
          </label>
        )}
      </div>

      {panel === 'ai' && (
        <form
          className="panel ai-ask"
          onSubmit={async (e) => {
            e.preventDefault()
            if (!aiQ.trim()) return
            setAiBusy(true)
            try {
              const r = await post(`/t/${tid}/apps/${aid}/ai/query`, { question: aiQ })
              setFilters(r.filters ?? [])
              setDraftFilters(r.filters ?? [])
              setQ(r.q ?? '')
              setQInput(r.q ?? '')
              setSort(r.sort?.field ? r.sort : null)
              setPage(0)
              toast.success(`条件を ${(r.filters ?? []).length} 件設定しました`)
            } catch (err) {
              toast.error(errorMessage(err))
            } finally {
              setAiBusy(false)
            }
          }}
        >
          <Icon name="sparkles" />
          <input className="grow" value={aiQ} onChange={(e) => setAiQ(e.target.value)} placeholder="例: 今月作成されて、まだ完了していない高額のもの" autoFocus />
          <button className="btn primary small" disabled={aiBusy || !aiQ.trim()}>
            {aiBusy ? '考え中…' : '条件にする'}
          </button>
        </form>
      )}

      {(filters.length > 0 || q) && (
        <div className="chip-row">
          {q && (
            <span className="filter-chip">
              <Icon name="search" size={13} /> 「{q}」
              <button onClick={() => { setQ(''); setQInput(''); setPage(0) }} aria-label="検索を解除">
                <Icon name="x" size={12} />
              </button>
            </span>
          )}
          {filters.map((f, i) => (
            <span key={i} className="filter-chip">
              {describeFilter(app, f, userName)}
              <button
                onClick={() => {
                  const next = filters.filter((_, j) => j !== i)
                  setFilters(next)
                  setDraftFilters(next)
                  setPage(0)
                }}
                aria-label="条件を解除"
              >
                <Icon name="x" size={12} />
              </button>
            </span>
          ))}
          <button className="link-btn" onClick={() => { setFilters([]); setDraftFilters([]); setQ(''); setQInput(''); setPage(0) }}>すべて解除</button>
        </div>
      )}

      {panel === 'filter' && (
        <div className="panel">
          <FilterEditor app={app} value={draftFilters} onChange={setDraftFilters} />
          <div className="row end">
            {filters.length > 0 && (
              <button className="btn small ghost" onClick={() => { setDraftFilters([]); setFilters([]); setPage(0) }}>条件をクリア</button>
            )}
            <button className="btn small primary" onClick={() => { setFilters(draftFilters.filter((f) => f.field)); setPage(0) }}>適用</button>
          </div>
        </div>
      )}
      {panel === 'agg' && <Aggregate app={app} params={listParams} />}

      <ErrorBox error={error} />

      {selected.size > 0 && (
        <div className="bulk-bar">
          <b>{selected.size}件を選択中</b>
          {perms.edit && <button className="btn small" onClick={() => setBulkOpen(true)}>一括編集</button>}
          {perms.delete && <button className="btn small danger" onClick={bulkDelete}>一括削除</button>}
          <button className="btn small ghost" onClick={() => setSelected(new Set())}>選択解除</button>
        </div>
      )}

      {view?.kind === 'kanban' ? (
        <KanbanView app={app} view={view} params={listParams} />
      ) : view?.kind === 'calendar' ? (
        <CalendarView app={app} view={view} params={listParams} />
      ) : data === null ? (
        <SkeletonRows />
      ) : records.length === 0 ? (
        <Empty icon={q || filters.length ? 'search' : 'inbox'}>
          {q || filters.length || view ? '条件に一致するレコードはありません' : 'まだレコードがありません'}
          {perms.add && !q && !filters.length && (
            <p>
              <a className="btn primary" href={`#/t/${tid}/apps/${aid}/records/new`}>最初のレコードを追加</a>
            </p>
          )}
        </Empty>
      ) : view?.kind === 'card' ? (
        <div className="card-grid">
          {records.map((r) => {
            const cf = buildCols(app, view.config.card_fields?.length ? view.config.card_fields : app.fields.filter((f) => f.type !== 'section').slice(1, 5).map((f) => f.code))
            return (
              <a key={r.id} className="record-card" href={`#/t/${tid}/apps/${aid}/records/${r.id}`}>
                <div className="record-card-title">
                  {recordTitle(app.fields, app.settings.title_field, r.values, r.id)}
                  {r.status && <span className={statusTone(app.settings.workflow.statuses, r.status)}>{r.status}</span>}
                </div>
                {cf.map((c) => (
                  <div key={c.code} className="record-card-row">
                    <span className="muted">{c.label}</span>
                    <span>{cell(c, r)}</span>
                  </div>
                ))}
              </a>
            )
          })}
        </div>
      ) : (
        <div className={'table-wrap' + (loading ? ' dim' : '')}>
          <table className="table records">
            <thead>
              <tr>
                <th className="check-col">
                  <input
                    type="checkbox"
                    aria-label="すべて選択"
                    checked={records.length > 0 && selected.size === records.length}
                    onChange={(e) => setSelected(e.target.checked ? new Set(records.map((r) => r.id)) : new Set())}
                  />
                </th>
                <th className={'sortable' + (sort?.field === '$id' ? ' sorted' : '')} onClick={() => toggleSort({ code: '$id', label: '#', sortable: true })}>
                  # {sort?.field === '$id' ? (sort.dir === 'asc' ? '▲' : '▼') : ''}
                </th>
                {cols.map((c) => (
                  <th key={c.code} className={(c.sortable ? 'sortable' : '') + (sort?.field === c.code ? ' sorted' : '')} onClick={() => toggleSort(c)}>
                    {c.label} {sort?.field === c.code ? (sort.dir === 'asc' ? '▲' : '▼') : ''}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {records.map((r) => (
                <tr key={r.id} onClick={() => navigate(`/t/${tid}/apps/${aid}/records/${r.id}`)} className={selected.has(r.id) ? 'selected' : ''}>
                  <td className="check-col" onClick={(e) => e.stopPropagation()}>
                    <input
                      type="checkbox"
                      aria-label={`#${r.id} を選択`}
                      checked={selected.has(r.id)}
                      onChange={(e) => {
                        const s = new Set(selected)
                        e.target.checked ? s.add(r.id) : s.delete(r.id)
                        setSelected(s)
                      }}
                    />
                  </td>
                  <td className="muted">{r.id}</td>
                  {cols.map((c) => (
                    <td key={c.code} className={c.field && (c.field.type === 'number' || c.field.type === 'calc') ? 'num' : ''}>
                      {c.code === '$status' && r.status ? <span className={statusTone(app.settings.workflow.statuses, r.status)}>{r.status}</span> : cell(c, r)}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      {data && data.total > 0 && view?.kind !== 'kanban' && view?.kind !== 'calendar' && (
        <div className="pager">
          <span className="muted">
            {data.total.toLocaleString()}件中 {page * size + 1}〜{Math.min(data.total, (page + 1) * size)}件
          </span>
          <button className="btn small ghost" disabled={page === 0} onClick={() => setPage(page - 1)}>‹ 前へ</button>
          <span>
            {page + 1} / {pages}
          </span>
          <button className="btn small ghost" disabled={page + 1 >= pages} onClick={() => setPage(page + 1)}>次へ ›</button>
          <select value={size} onChange={(e) => { setSize(Number(e.target.value)); setPage(0) }} aria-label="表示件数">
            {PAGE_SIZES.map((s) => (
              <option key={s} value={s}>{s}件</option>
            ))}
          </select>
        </div>
      )}

      {viewEditor && (
        <ViewEditor
          app={app}
          view={viewEditor === 'new' ? null : viewEditor}
          initialFilters={filters}
          onClose={() => setViewEditor(null)}
          onSaved={async (id) => {
            setViewEditor(null)
            await loadMeta()
            setViewId(id)
          }}
        />
      )}
      {bulkOpen && (
        <BulkEdit
          app={app}
          ids={[...selected]}
          onClose={() => setBulkOpen(false)}
          onDone={(n) => {
            setBulkOpen(false)
            toast.success(`${n}件を更新しました`)
            loadRecords()
          }}
        />
      )}
    </div>
  )
}

function ViewEditor({ app, view, initialFilters, onClose, onSaved }: { app: AppDef; view: ViewDef | null; initialFilters: Condition[]; onClose: () => void; onSaved: (id: number | null) => void }) {
  const { tid } = useTenant()
  const [name, setName] = useState(view?.name ?? '')
  const [kind, setKind] = useState<ViewDef['kind']>(view?.kind ?? 'list')
  const [shared, setShared] = useState(view?.shared ?? app.perms.manage)
  const [cfg, setCfg] = useState<ViewConfig>(view?.config ?? { columns: defaultColumns(app), filters: initialFilters, sort: null, card_fields: [] })
  const [error, setError] = useState<string | null>(null)
  const all = [
    ...app.fields.filter((f) => f.type !== 'section').map((f) => ({ code: f.code, label: f.label })),
    ...SYSTEM_FIELDS.filter((s) => app.settings.workflow.enabled || (s.code !== '$status' && s.code !== '$assignee')).map((s) => ({ code: s.code, label: s.label })),
  ]
  const key = kind === 'list' ? 'columns' : 'card_fields'
  const selectedCols: string[] = (cfg[key] as string[] | undefined) ?? []

  const save = async () => {
    setError(null)
    try {
      const body = { name, kind, shared, config: cfg }
      if (view) {
        await put(`/t/${tid}/apps/${app.id}/views/${view.id}`, body)
        onSaved(view.id)
      } else {
        const r = await post(`/t/${tid}/apps/${app.id}/views`, body)
        onSaved(r.id)
      }
    } catch (e) {
      setError(errorMessage(e))
    }
  }
  const remove = async () => {
    if (!view || !(await confirmDialog({ title: `ビュー「${view.name}」を削除しますか？`, message: 'レコードは削除されません。', confirmLabel: '削除する', danger: true }))) return
    try {
      await del(`/t/${tid}/apps/${app.id}/views/${view.id}`)
      onSaved(null)
    } catch (e) {
      setError(errorMessage(e))
    }
  }
  return (
    <Modal
      title={view ? 'ビューを編集' : 'ビューを作成'}
      onClose={onClose}
      wide
      footer={
        <>
          {view && <button className="btn danger ghost" onClick={remove}>削除</button>}
          <div className="spacer" />
          <button className="btn ghost" onClick={onClose}>キャンセル</button>
          <button className="btn primary" onClick={save} disabled={!name.trim()}>保存</button>
        </>
      }
    >
      <div className="stack">
        <ErrorBox error={error} />
        <div className="row wrap">
          <label className="grow">
            ビュー名
            <input value={name} onChange={(e) => setName(e.target.value)} maxLength={100} placeholder="例: 自分の担当・今月分" />
          </label>
          <label>
            表示形式
            <select value={kind} onChange={(e) => setKind(e.target.value as ViewDef['kind'])}>
              <option value="list">リスト（表）</option>
              <option value="card">カード</option>
              <option value="kanban">カンバン</option>
              <option value="calendar">カレンダー</option>
            </select>
          </label>
          {kind === 'kanban' && (
            <label>
              列にする項目
              <select value={cfg.group_field ?? ''} onChange={(e) => setCfg({ ...cfg, group_field: e.target.value || null })}>
                <option value="">選択…</option>
                {app.settings.workflow.enabled && <option value="$status">ステータス</option>}
                {app.fields
                  .filter((f) => f.type === 'dropdown' || f.type === 'radio')
                  .map((f) => (
                    <option key={f.code} value={f.code}>{f.label}</option>
                  ))}
              </select>
            </label>
          )}
          {kind === 'calendar' && (
            <label>
              日付の項目
              <select value={cfg.date_field ?? ''} onChange={(e) => setCfg({ ...cfg, date_field: e.target.value || null })}>
                <option value="">選択…</option>
                {app.fields
                  .filter((f) => f.type === 'date' || f.type === 'datetime')
                  .map((f) => (
                    <option key={f.code} value={f.code}>{f.label}</option>
                  ))}
                <option value="$created_at">作成日時</option>
                <option value="$updated_at">更新日時</option>
              </select>
            </label>
          )}
        </div>
        {app.perms.manage ? (
          <label className="check">
            <input type="checkbox" checked={shared} onChange={(e) => setShared(e.target.checked)} /> 全員に共有する（オフ: 自分だけのビュー）
          </label>
        ) : (
          <p className="muted small">このビューはあなた専用です（共有ビューはアプリ管理者が作成できます）</p>
        )}
        <div>
          <div className="label-like">{kind === 'list' ? '表示する列' : 'カードに表示する項目'}（クリックで追加・削除）</div>
          <div className="col-picker">
            {all.map((c) => {
              const idx = selectedCols.indexOf(c.code)
              return (
                <button
                  key={c.code}
                  className={idx >= 0 ? 'selected' : ''}
                  onClick={() => setCfg({ ...cfg, [key]: idx >= 0 ? selectedCols.filter((x) => x !== c.code) : [...selectedCols, c.code] })}
                >
                  {idx >= 0 && <span className="badge">{idx + 1}</span>}
                  {c.label}
                </button>
              )
            })}
          </div>
        </div>
        <div>
          <div className="label-like">絞り込み条件（すべて満たす）</div>
          <FilterEditor app={app} value={cfg.filters} onChange={(filters) => setCfg({ ...cfg, filters })} />
        </div>
        <div className="row wrap">
          <label>
            並び順
            <select value={cfg.sort?.field ?? ''} onChange={(e) => setCfg({ ...cfg, sort: e.target.value ? { field: e.target.value, dir: cfg.sort?.dir ?? 'desc' } : null })}>
              <option value="">レコード番号（新しい順）</option>
              {all
                .filter((c) => !['$assignee'].includes(c.code) && !['checkbox', 'user', 'file'].includes(app.fields.find((f) => f.code === c.code)?.type ?? ''))
                .map((c) => (
                  <option key={c.code} value={c.code}>{c.label}</option>
                ))}
            </select>
          </label>
          {cfg.sort && (
            <label>
              順序
              <select value={cfg.sort.dir} onChange={(e) => setCfg({ ...cfg, sort: { ...cfg.sort!, dir: e.target.value } })}>
                <option value="asc">昇順</option>
                <option value="desc">降順</option>
              </select>
            </label>
          )}
        </div>
      </div>
    </Modal>
  )
}

function BulkEdit({ app, ids, onClose, onDone }: { app: AppDef; ids: number[]; onClose: () => void; onDone: (n: number) => void }) {
  const { tid } = useTenant()
  const editable = app.fields.filter((f) => !['section', 'calc', 'file', 'lookup', 'table'].includes(f.type))
  const [code, setCode] = useState(editable[0]?.code ?? '')
  const [value, setValue] = useState<any>('')
  const [error, setError] = useState<string | null>(null)
  const f = editable.find((x) => x.code === code)
  const apply = async () => {
    setError(null)
    try {
      const r = await post(`/t/${tid}/apps/${app.id}/records/bulk-update`, { ids, values: { [code]: value } })
      onDone(r.updated)
    } catch (e) {
      setError(errorMessage(e))
    }
  }
  return (
    <Modal
      title={`${ids.length}件を一括編集`}
      onClose={onClose}
      footer={
        <>
          <button className="btn ghost" onClick={onClose}>キャンセル</button>
          <button className="btn primary" onClick={apply} disabled={!f}>適用</button>
        </>
      }
    >
      <div className="stack">
        <ErrorBox error={error} />
        <label>
          変更する項目
          <select value={code} onChange={(e) => { setCode(e.target.value); const nf = editable.find((x) => x.code === e.target.value); setValue(nf && ['checkbox', 'user'].includes(nf.type) ? [] : '') }}>
            {editable.map((x) => (
              <option key={x.code} value={x.code}>{x.label}</option>
            ))}
          </select>
        </label>
        {f && (
          <div className="form-field">
            <div className="label-like">新しい値</div>
            <FieldInput field={f} value={value} onChange={setValue} appId={app.id} />
          </div>
        )}
      </div>
    </Modal>
  )
}

function Aggregate({ app, params }: { app: AppDef; params: Record<string, unknown> }) {
  const { tid, userName } = useTenant()
  const groupable = [
    ...app.fields.filter((f) => ['dropdown', 'radio', 'checkbox', 'user', 'date', 'datetime', 'text', 'lookup'].includes(f.type)).map((f) => ({ code: f.code, label: f.label, type: f.type })),
    ...(app.settings.workflow.enabled ? [{ code: '$status', label: 'ステータス', type: 'status' }] : []),
    { code: '$created_by', label: '作成者', type: 'user' },
    { code: '$created_at', label: '作成日時', type: 'date' },
  ]
  const nums = app.fields.filter((f) => f.type === 'number' || f.type === 'calc')
  const [by, setBy] = useState(groupable[0]?.code ?? '$created_at')
  const [sum, setSum] = useState('')
  const [unit, setUnit] = useState('month')
  const [rows, setRows] = useState<{ key: unknown; count: number; sum: number | null }[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const g = groupable.find((x) => x.code === by)
  const isDate = g?.type === 'date' || g?.type === 'datetime'

  useEffect(() => {
    get(`/t/${tid}/apps/${app.id}/aggregate` + qs({ ...params, sort: undefined, order: undefined, group_by: by, sum, unit: isDate ? unit : undefined }))
      .then((r) => {
        setRows(r.groups)
        setError(null)
      })
      .catch((e) => setError(errorMessage(e)))
  }, [tid, app.id, params, by, sum, unit, isDate])

  const metric = (r: { count: number; sum: number | null }) => (sum ? r.sum ?? 0 : r.count)
  const max = Math.max(1, ...(rows ?? []).map(metric))
  const label = (k: unknown) => {
    if (k === null || k === '') return '（未入力）'
    if (g?.type === 'user') return userName(String(k))
    return String(k)
  }
  return (
    <div className="panel">
      <div className="row wrap">
        <label>
          分類
          <select value={by} onChange={(e) => setBy(e.target.value)}>
            {groupable.map((x) => (
              <option key={x.code} value={x.code}>{x.label}</option>
            ))}
          </select>
        </label>
        {isDate && (
          <label>
            単位
            <select value={unit} onChange={(e) => setUnit(e.target.value)}>
              <option value="day">日</option>
              <option value="month">月</option>
              <option value="year">年</option>
            </select>
          </label>
        )}
        <label>
          集計値
          <select value={sum} onChange={(e) => setSum(e.target.value)}>
            <option value="">件数</option>
            {nums.map((f) => (
              <option key={f.code} value={f.code}>{f.label} の合計</option>
            ))}
          </select>
        </label>
      </div>
      <ErrorBox error={error} />
      {rows && rows.length === 0 && <p className="muted">データがありません</p>}
      {rows && rows.length > 0 && (
        <div className="bars">
          {rows.map((r, i) => (
            <div key={i} className="bar-row">
              <span className="bar-label" title={label(r.key)}>{label(r.key)}</span>
              <span className="bar-track">
                <span className="bar" style={{ width: `${(metric(r) / max) * 100}%` }} />
              </span>
              <span className="bar-value">{metric(r).toLocaleString()}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  )
}

function SkeletonPage() {
  return (
    <div className="page wide">
      <Skeleton height={14} width={160} />
      <div style={{ height: 14 }} />
      <Skeleton height={32} width={280} />
      <div style={{ height: 20 }} />
      <SkeletonRows rows={8} />
    </div>
  )
}

const OP_LABEL: Record<string, string> = {
  eq: '＝', ne: '≠', contains: 'を含む', not_contains: 'を含まない', gt: '＞', gte: '≧', lt: '＜', lte: '≦', empty: 'が空', not_empty: 'が空でない', in: 'のいずれか',
}

function describeFilter(app: AppDef, f: Condition, userName: (id: string) => string) {
  const label = app.fields.find((x) => x.code === f.field)?.label ?? SYSTEM_FIELDS.find((x) => x.code === f.field)?.label ?? f.field
  if (f.op === 'empty' || f.op === 'not_empty') return `${label}${OP_LABEL[f.op]}`
  let v = String(f.value ?? '')
  if (v === '$me') v = '自分'
  else if (v.startsWith('$today')) v = relativeDateLabel(v)
  else if (['$assignee', '$created_by', '$updated_by'].includes(f.field) || app.fields.find((x) => x.code === f.field)?.type === 'user') v = userName(v)
  const op = OP_LABEL[f.op] ?? f.op
  return op.startsWith('を') || op.startsWith('の') ? `${label}「${v}」${op}` : `${label} ${op} ${v}`
}
