import { useEffect, useState } from 'react'
import { post } from './api'
import { Loading } from './components/ui'
import { AppEditor } from './pages/AppEditor'
import { AppNew } from './pages/AppNew'
import { ForgotPassword, Login, ResetPassword, Signup } from './pages/Auth'
import { Home } from './pages/Home'
import { Account, NotFound, Notifications } from './pages/Misc'
import { Org } from './pages/Org'
import { RecordList } from './pages/RecordList'
import { RecordDetailPage, RecordNew } from './pages/RecordPages'
import { match, navigate, useRoute } from './router'
import { TenantProvider, useSession, useTenant } from './session'

export default function App() {
  const { me, loading } = useSession()
  const { path, query } = useRoute()

  const invite = match('/invite/:token', path)
  if (loading) return <Loading />
  if (invite) return <Signup invite={invite.token} />
  const reset = match('/reset/:token', path)
  if (reset) return <ResetPassword token={reset.token} />
  if (path === '/forgot') return <ForgotPassword />
  if (!me) {
    if (path === '/signup') return <Signup />
    return <Login />
  }
  if (path === '/' || path === '/login' || path === '/signup') {
    const first = me.tenants[0]
    if (first) {
      navigate(`/t/${first.id}`)
      return <Loading />
    }
    return <NoTenant />
  }
  const t = path.match(/^\/t\/([0-9a-f]+)(\/.*)?$/)
  if (!t || !me.tenants.some((x) => x.id === t[1])) return <NotFound />
  const tid = t[1]
  const sub = t[2] ?? '/'
  return (
    <TenantProvider tid={tid} key={tid}>
      <Shell>
        <TenantRoutes sub={sub} query={query} />
      </Shell>
    </TenantProvider>
  )
}

function TenantRoutes({ sub, query }: { sub: string; query: URLSearchParams }) {
  let m: Record<string, string> | null
  if (sub === '/' || sub === '') return <Home />
  if (sub === '/apps/new') return <AppNew />
  if (sub === '/org') return <Org />
  if (sub === '/notifications') return <Notifications />
  if (sub === '/account') return <Account />
  if ((m = match('/apps/:aid', sub))) return <RecordList key={m.aid + query.toString()} aid={Number(m.aid)} query={query} />
  if ((m = match('/apps/:aid/settings', sub))) return <AppEditor key={m.aid} aid={Number(m.aid)} />
  if ((m = match('/apps/:aid/records/new', sub)))
    return <RecordNew key={sub + query.toString()} aid={Number(m.aid)} copyFrom={query.get('copy') ? Number(query.get('copy')) : undefined} />
  if ((m = match('/apps/:aid/records/:rid', sub))) return <RecordDetailPage key={sub} aid={Number(m.aid)} rid={Number(m.rid)} />
  return <NotFound />
}

function Shell({ children }: { children: React.ReactNode }) {
  const { me, setMe } = useSession()
  const { tid, unread } = useTenant()
  const [menu, setMenu] = useState(false)
  const { path } = useRoute()
  useEffect(() => setMenu(false), [path])

  const logout = async () => {
    await post('/auth/logout').catch(() => {})
    setMe(null)
    navigate('/login')
  }
  const tenant = me?.tenants.find((t) => t.id === tid)
  return (
    <div className="shell">
      <header className="topbar">
        <a className="brand" href={`#/t/${tid}`}>
          <span className="logo">現</span>
          <span className="brand-text">現場OS</span>
        </a>
        {me && me.tenants.length > 1 ? (
          <select className="tenant-select" value={tid} onChange={(e) => navigate(`/t/${e.target.value}`)} aria-label="組織を切り替え">
            {me.tenants.map((t) => (
              <option key={t.id} value={t.id}>{t.name}</option>
            ))}
          </select>
        ) : (
          <span className="tenant-name">{tenant?.name}</span>
        )}
        <div className="spacer" />
        <nav className="topnav">
          <a href={`#/t/${tid}`} className={path === `/t/${tid}` ? 'active' : ''}>ホーム</a>
          <a href={`#/t/${tid}/org`} className={path.endsWith('/org') ? 'active' : ''}>組織</a>
          <a href={`#/t/${tid}/notifications`} className={'notif-link' + (path.endsWith('/notifications') ? ' active' : '')} aria-label={`通知 ${unread}件`}>
            🔔{unread > 0 && <span className="dot">{unread > 99 ? '99+' : unread}</span>}
          </a>
        </nav>
        <div className="user-menu">
          <button className="user-btn" onClick={() => setMenu(!menu)} aria-expanded={menu}>
            {me?.user.name} ▾
          </button>
          {menu && (
            <div className="dropdown" onMouseLeave={() => setMenu(false)}>
              <a href={`#/t/${tid}/account`}>アカウント設定</a>
              <button onClick={logout}>ログアウト</button>
            </div>
          )}
        </div>
      </header>
      <main className="main">{children}</main>
    </div>
  )
}

function NoTenant() {
  return (
    <div className="page narrow">
      <h1>所属している組織がありません</h1>
      <p>招待リンクから組織に参加するか、ログアウトして新しいアカウントを作成してください。</p>
      <button
        className="btn"
        onClick={async () => {
          await post('/auth/logout').catch(() => {})
          location.hash = '/login'
          location.reload()
        }}
      >
        ログアウト
      </button>
    </div>
  )
}
