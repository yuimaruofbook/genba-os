import { useEffect, useState } from 'react'
import { errorMessage, get, qs } from '../api'
import { Empty, ErrorBox, Loading } from '../components/ui'
import { fmtRelative } from '../format'
import { useTenant } from '../session'
import type { AppSummary } from '../types'

interface Stat {
  id: number
  total: number
  assigned: number
  recent: number
}

export function Home() {
  const { tid } = useTenant()
  const [apps, setApps] = useState<AppSummary[] | null>(null)
  const [stats, setStats] = useState<{ apps: Stat[]; assigned_total: number } | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [q, setQ] = useState('')

  useEffect(() => {
    setApps(null)
    Promise.all([get(`/t/${tid}/apps`), get(`/t/${tid}/stats`)])
      .then(([a, s]) => {
        setApps(a.apps)
        setStats(s)
      })
      .catch((e) => setError(errorMessage(e)))
  }, [tid])

  if (error) return <ErrorBox error={error} />
  if (!apps) return <Loading />
  const statOf = (id: number) => stats?.apps.find((s) => s.id === id)
  const shown = apps.filter((a) => !q || a.name.includes(q) || a.description.includes(q))
  const assignedApps = (stats?.apps ?? []).filter((s) => s.assigned > 0)
  const myFilter = qs({ filters: [{ field: '$assignee', op: 'eq', value: '$me' }] })

  return (
    <div className="page">
      <div className="page-head">
        <h1>ホーム</h1>
        <a className="btn primary" href={`#/t/${tid}/apps/new`}>＋ アプリを作成</a>
      </div>

      <div className="stat-row">
        <div className="stat-card">
          <div className="stat-label">あなたが作業者のレコード</div>
          <div className="stat-value">{stats?.assigned_total ?? 0}</div>
        </div>
        <div className="stat-card">
          <div className="stat-label">アプリ数</div>
          <div className="stat-value">{apps.length}</div>
        </div>
        <div className="stat-card">
          <div className="stat-label">総レコード数</div>
          <div className="stat-value">{(stats?.apps ?? []).reduce((s, a) => s + a.total, 0).toLocaleString()}</div>
        </div>
        <div className="stat-card">
          <div className="stat-label">直近7日の新規</div>
          <div className="stat-value">{(stats?.apps ?? []).reduce((s, a) => s + a.recent, 0).toLocaleString()}</div>
        </div>
      </div>

      {assignedApps.length > 0 && (
        <section className="panel">
          <h2>対応が必要なレコード</h2>
          <ul className="todo-list">
            {assignedApps.map((s) => {
              const a = apps.find((x) => x.id === s.id)
              return (
                <li key={s.id}>
                  <a href={`#/t/${tid}/apps/${s.id}${myFilter}`}>
                    <span className="app-icon small">{a?.icon || '📄'}</span>
                    {a?.name}
                    <span className="badge">{s.assigned}件</span>
                  </a>
                </li>
              )
            })}
          </ul>
        </section>
      )}

      <section>
        <div className="section-head">
          <h2>アプリ</h2>
          {apps.length > 6 && <input className="search" placeholder="アプリを検索" value={q} onChange={(e) => setQ(e.target.value)} />}
        </div>
        {apps.length === 0 ? (
          <Empty>
            <p>まだアプリがありません。</p>
            <p>
              <a className="btn primary" href={`#/t/${tid}/apps/new`}>テンプレートから作成する</a>
            </p>
          </Empty>
        ) : (
          <div className="app-grid">
            {shown.map((a) => {
              const s = statOf(a.id)
              return (
                <a key={a.id} className="app-card" href={`#/t/${tid}/apps/${a.id}`}>
                  <div className="app-icon">{a.icon || '📄'}</div>
                  <div className="app-card-body">
                    <div className="app-name">
                      {a.name}
                      {!a.published && <span className="tag">非公開</span>}
                    </div>
                    {a.description && <div className="app-desc">{a.description}</div>}
                    <div className="app-meta muted small">
                      {s?.total ?? 0}件 ・ 更新 {fmtRelative(a.updated_at)}
                    </div>
                  </div>
                </a>
              )
            })}
          </div>
        )}
      </section>
    </div>
  )
}
