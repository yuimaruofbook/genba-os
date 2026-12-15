import { useCallback, useEffect, useState } from 'react'
import { errorMessage, get, qs } from '../api'
import { Icon } from '../components/icons'
import { ErrorBox, Skeleton } from '../components/ui'
import { fmtRelative } from '../format'
import { useSession, useTenant } from '../session'
import { recentApps } from '../theme'
import type { AppSummary } from '../types'

interface Stat {
  id: number
  total: number
  assigned: number
  recent: number
}

function greeting() {
  const h = new Date().getHours()
  if (h < 5) return 'お疲れさまです'
  if (h < 11) return 'おはようございます'
  if (h < 18) return 'こんにちは'
  return 'お疲れさまです'
}

export function Home() {
  const { tid, members, isAdmin, apps: sideApps, appsError, reloadApps } = useTenant()
  const { me, noLogin } = useSession()
  const [stats, setStats] = useState<{ apps: Stat[]; assigned_total: number } | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [q, setQ] = useState('')

  const load = useCallback(() => {
    setError(null)
    get(`/t/${tid}/stats`)
      .then(setStats)
      .catch((e) => setError(errorMessage(e)))
  }, [tid])
  useEffect(load, [load])

  if (appsError) return <ErrorBox error={appsError} onRetry={reloadApps} />
  if (error) return <ErrorBox error={error} onRetry={load} />
  const apps: AppSummary[] | null = sideApps
  const statOf = (id: number) => stats?.apps.find((s) => s.id === id)
  const total = (stats?.apps ?? []).reduce((s, a) => s + a.total, 0)
  const recentCount = (stats?.apps ?? []).reduce((s, a) => s + a.recent, 0)
  const assignedApps = (stats?.apps ?? []).filter((s) => s.assigned > 0)
  const myFilter = qs({ filters: [{ field: '$assignee', op: 'eq', value: '$me' }] })
  const recent = recentApps(tid)
    .map((id) => apps?.find((a) => a.id === id))
    .filter(Boolean) as AppSummary[]

  const steps = [
    { done: (apps?.length ?? 0) > 0, label: 'アプリを作る', desc: 'テンプレートから数秒で作れます', href: `#/t/${tid}/apps/new` },
    { done: total > 0, label: 'レコードを登録する', desc: '画面から1件追加するか、CSVで取り込み', href: apps?.[0] ? `#/t/${tid}/apps/${apps[0].id}/records/new` : `#/t/${tid}/apps/new` },
    ...(noLogin ? [] : [{ done: members.length > 1, label: 'メンバーを招待する', desc: '招待リンクを送るだけ', href: `#/t/${tid}/org` }]),
  ]
  const showSteps = isAdmin && stats !== null && steps.some((s) => !s.done)
  const shown = (apps ?? []).filter((a) => !q || a.name.includes(q) || a.description.includes(q))

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1 className="hello">
            {greeting()}、{me?.user.name}さん
          </h1>
          <p className="muted">{new Date().toLocaleDateString('ja-JP', { year: 'numeric', month: 'long', day: 'numeric', weekday: 'short' })}</p>
        </div>
        <a className="btn primary" href={`#/t/${tid}/apps/new`}>
          <Icon name="plus" size={16} /> アプリを作成
        </a>
      </div>

      {showSteps && (
        <section className="panel onboarding">
          <div className="onboarding-head">
            <Icon name="sparkles" />
            <div>
              <h2>はじめの{steps.length}ステップ</h2>
              <p className="muted small">
                {steps.filter((s) => s.done).length} / {steps.length} 完了
              </p>
            </div>
            <div className="progress">
              <span style={{ width: `${(steps.filter((s) => s.done).length / steps.length) * 100}%` }} />
            </div>
          </div>
          <ol className="steps">
            {steps.map((s, i) => (
              <li key={i} className={s.done ? 'done' : ''}>
                <span className="step-mark">{s.done ? <Icon name="check" size={14} /> : i + 1}</span>
                <a href={s.href} className="step-body">
                  <b>{s.label}</b>
                  <span className="muted small">{s.desc}</span>
                </a>
              </li>
            ))}
          </ol>
        </section>
      )}

      <div className="stat-row">
        <a className="stat-card accent" href={assignedApps[0] ? `#/t/${tid}/apps/${assignedApps[0].id}${myFilter}` : undefined}>
          <span className="stat-icon"><Icon name="inbox" /></span>
          <div>
            <div className="stat-label">自分が作業者のレコード</div>
            <div className="stat-value">{stats ? stats.assigned_total : '–'}</div>
          </div>
        </a>
        <div className="stat-card">
          <span className="stat-icon"><Icon name="grid" /></span>
          <div>
            <div className="stat-label">アプリ</div>
            <div className="stat-value">{apps ? apps.length : '–'}</div>
          </div>
        </div>
        <div className="stat-card">
          <span className="stat-icon"><Icon name="list" /></span>
          <div>
            <div className="stat-label">総レコード</div>
            <div className="stat-value">{stats ? total.toLocaleString() : '–'}</div>
          </div>
        </div>
        <div className="stat-card">
          <span className="stat-icon"><Icon name="zap" /></span>
          <div>
            <div className="stat-label">直近7日の新規</div>
            <div className="stat-value">{stats ? recentCount.toLocaleString() : '–'}</div>
          </div>
        </div>
      </div>

      {assignedApps.length > 0 && (
        <section className="panel">
          <h2>
            <Icon name="inbox" size={17} /> 対応が必要なレコード
          </h2>
          <ul className="todo-list">
            {assignedApps.map((s) => {
              const a = apps?.find((x) => x.id === s.id)
              return (
                <li key={s.id}>
                  <a href={`#/t/${tid}/apps/${s.id}${myFilter}`}>
                    <span className="side-app-icon">{a?.icon || '📄'}</span>
                    {a?.name}
                    <span className="badge">{s.assigned}件</span>
                  </a>
                </li>
              )
            })}
          </ul>
        </section>
      )}

      {recent.length > 0 && (
        <section>
          <div className="section-head">
            <h2>
              <Icon name="clock" size={17} /> 最近使ったアプリ
            </h2>
          </div>
          <div className="recent-row">
            {recent.map((a) => (
              <a key={a.id} className="recent-app" href={`#/t/${tid}/apps/${a.id}`}>
                <span className="app-icon small">{a.icon || '📄'}</span>
                <span className="ellipsis-text">{a.name}</span>
              </a>
            ))}
          </div>
        </section>
      )}

      <section>
        <div className="section-head">
          <h2>
            <Icon name="grid" size={17} /> すべてのアプリ
          </h2>
          <input className="search" aria-label="アプリを検索" placeholder="アプリを検索" value={q} onChange={(e) => setQ(e.target.value)} />
        </div>
        {apps === null ? (
          <div className="app-grid">
            {[0, 1, 2].map((i) => (
              <Skeleton key={i} height={84} />
            ))}
          </div>
        ) : (
          <div className="app-grid">
            {q && shown.length === 0 && <p className="muted" style={{ gridColumn: '1 / -1' }}>「{q}」に一致するアプリはありません</p>}
            {shown.map((a) => {
              const st = statOf(a.id)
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
                      {(st?.total ?? 0).toLocaleString()}件{st && st.recent > 0 && <span className="up"> ・ 今週 +{st.recent}</span>} ・ {fmtRelative(a.updated_at)}
                    </div>
                  </div>
                </a>
              )
            })}
            <a className="app-card new" href={`#/t/${tid}/apps/new`}>
              <div className="app-icon">
                <Icon name="plus" />
              </div>
              <div className="app-card-body">
                <div className="app-name">新しいアプリ</div>
                <div className="app-desc">テンプレート7種から選べます</div>
              </div>
            </a>
          </div>
        )}
      </section>
    </div>
  )
}
