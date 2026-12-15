import { lazy, Suspense, useEffect, useMemo, useRef, useState } from 'react'
import { post } from './api'
import { Icon } from './components/icons'
import { ErrorBoundary, ErrorBox, Loading, Modal } from './components/ui'
import { ConfirmHost, ToastHost } from './feedback'
import { isTyping } from './keys'
import { match, navigate, useRoute } from './router'
import { TenantProvider, useSession, useTenant } from './session'
import { applyTheme, getTheme, type ThemeMode } from './theme'

const Assistant = lazy(() => import('./components/Assistant').then((m) => ({ default: m.Assistant })))
const Admin = lazy(() => import('./pages/Admin').then((m) => ({ default: m.Admin })))
const AppEditor = lazy(() => import('./pages/AppEditor').then((m) => ({ default: m.AppEditor })))
const AutomationEditor = lazy(() => import('./pages/Automations').then((m) => ({ default: m.AutomationEditor })))
const AutomationList = lazy(() => import('./pages/Automations').then((m) => ({ default: m.AutomationList })))
const Developer = lazy(() => import('./pages/Developer').then((m) => ({ default: m.Developer })))
const Integrations = lazy(() => import('./pages/Integrations').then((m) => ({ default: m.Integrations })))
const AppNew = lazy(() => import('./pages/AppNew').then((m) => ({ default: m.AppNew })))
const ForgotPassword = lazy(() => import('./pages/Auth').then((m) => ({ default: m.ForgotPassword })))
const Login = lazy(() => import('./pages/Auth').then((m) => ({ default: m.Login })))
const ResetPassword = lazy(() => import('./pages/Auth').then((m) => ({ default: m.ResetPassword })))
const Setup = lazy(() => import('./pages/Auth').then((m) => ({ default: m.Setup })))
const Signup = lazy(() => import('./pages/Auth').then((m) => ({ default: m.Signup })))
const VerifyEmail = lazy(() => import('./pages/Auth').then((m) => ({ default: m.VerifyEmail })))
const Home = lazy(() => import('./pages/Home').then((m) => ({ default: m.Home })))
const Account = lazy(() => import('./pages/Misc').then((m) => ({ default: m.Account })))
const NotFound = lazy(() => import('./pages/Misc').then((m) => ({ default: m.NotFound })))
const Notifications = lazy(() => import('./pages/Misc').then((m) => ({ default: m.Notifications })))
const Org = lazy(() => import('./pages/Org').then((m) => ({ default: m.Org })))
const RecordList = lazy(() => import('./pages/RecordList').then((m) => ({ default: m.RecordList })))
const RecordDetailPage = lazy(() => import('./pages/RecordPages').then((m) => ({ default: m.RecordDetailPage })))
const RecordNew = lazy(() => import('./pages/RecordPages').then((m) => ({ default: m.RecordNew })))

export default function App() {
  return (
    <>
      <Suspense fallback={<Loading />}>
        <ErrorBoundary>
          <Routes />
        </ErrorBoundary>
      </Suspense>
      <ToastHost />
      <ConfirmHost />
    </>
  )
}

function Routes() {
  const { me, loading, offline, noLogin, setup, refresh } = useSession()
  const { path, query } = useRoute()

  const invite = match('/invite/:token', path)
  if (loading) return <Loading />
  if (offline && !me) return <Offline onRetry={refresh} />
  if (setup) return <Setup />
  if (invite) return <Signup invite={invite.token} />
  const reset = match('/reset/:token', path)
  const verify = match('/verify/:token', path)
  if (!noLogin) {
    if (reset) return <ResetPassword token={reset.token} />
    if (verify) return <VerifyEmail token={verify.token} />
    if (path === '/forgot') return <ForgotPassword />
  } else if (reset || verify || path === '/forgot') {
    navigate('/')
    return <Loading />
  }
  if (!me) {
    if (path === '/signup') return <Signup />
    return <Login />
  }
  if (path === '/' || path === '/login' || path === '/signup' || path === '/forgot') {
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
      <Shell sub={sub}>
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
  if (sub === '/automations') return <AutomationList key={query.toString()} query={query} />
  if (sub === '/automations/new') return <AutomationEditor key={'new' + query.toString()} id={null} query={query} />
  if ((m = match('/automations/:id', sub))) return <AutomationEditor key={m.id} id={Number(m.id)} query={query} />
  if (sub === '/admin') return <Admin query={query} />
  if (sub === '/developer') return <Developer />
  if (sub === '/integrations') return <Integrations />
  if ((m = match('/apps/:aid', sub))) return <RecordList key={m.aid + query.toString()} aid={Number(m.aid)} query={query} />
  if ((m = match('/apps/:aid/settings', sub))) return <AppEditor key={m.aid} aid={Number(m.aid)} />
  if ((m = match('/apps/:aid/records/new', sub)))
    return <RecordNew key={sub + query.toString()} aid={Number(m.aid)} copyFrom={query.get('copy') ? Number(query.get('copy')) : undefined} prefill={query.get('prefill') ?? undefined} />
  if ((m = match('/apps/:aid/records/:rid', sub))) return <RecordDetailPage key={sub} aid={Number(m.aid)} rid={Number(m.rid)} />
  return <NotFound />
}


function Shell({ sub, children }: { sub: string; children: React.ReactNode }) {
  const { me, setMe, noLogin } = useSession()
  const { tid, unread, apps, appsError, reloadApps, tenantError, reload, isAdmin, aiEnabled } = useTenant()
  const [drawer, setDrawer] = useState(false)
  const [assistant, setAssistant] = useState(false)
  const [palette, setPalette] = useState(false)
  const [help, setHelp] = useState(false)
  const [menu, setMenu] = useState(false)
  const userMenuRef = useRef<HTMLDivElement>(null)
  const userBtnRef = useRef<HTMLButtonElement>(null)
  const [appFilter, setAppFilter] = useState('')
  const [theme, setTheme] = useState<ThemeMode>(getTheme)
  const { path } = useRoute()

  useEffect(() => {
    setDrawer(false)
    setMenu(false)
  }, [path])

  // ユーザーメニュー: 外側クリックと Escape でも閉じる（Escape 時はボタンへフォーカスを戻す）
  useEffect(() => {
    if (!menu) return
    const onDown = (e: MouseEvent) => {
      if (userMenuRef.current && !userMenuRef.current.contains(e.target as Node)) setMenu(false)
    }
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setMenu(false)
        userBtnRef.current?.focus()
      }
    }
    document.addEventListener('mousedown', onDown)
    document.addEventListener('keydown', onKey)
    return () => {
      document.removeEventListener('mousedown', onDown)
      document.removeEventListener('keydown', onKey)
    }
  }, [menu])

  useEffect(() => {
    const on = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault()
        setPalette((p) => !p)
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'j') {
        e.preventDefault()
        setAssistant((a) => !a)
      } else if (e.key === '?' && !isTyping(e)) {
        setHelp(true)
      }
    }
    window.addEventListener('keydown', on)
    return () => window.removeEventListener('keydown', on)
  }, [])

  const logout = async () => {
    await post('/auth/logout').catch(() => {})
    setMe(null)
    navigate('/login')
  }
  const cycleTheme = () => {
    const next: ThemeMode = theme === 'system' ? 'light' : theme === 'light' ? 'dark' : 'system'
    applyTheme(next)
    setTheme(next)
  }
  const tenant = me?.tenants.find((t) => t.id === tid)
  const activeApp = sub.match(/^\/apps\/(\d+)/)?.[1]
  const shownApps = (apps ?? []).filter((a) => !appFilter || a.name.toLowerCase().includes(appFilter.toLowerCase()))
  const themeLabel = { system: 'テーマ: 自動', light: 'テーマ: ライト', dark: 'テーマ: ダーク' }[theme]

  const nav = (
    <nav className="side-nav" aria-label="メイン">
      <a href={`#/t/${tid}`} className={'side-link' + (sub === '/' ? ' active' : '')}>
        <Icon name="home" /> ホーム
      </a>
      <a href={`#/t/${tid}/notifications`} className={'side-link' + (sub === '/notifications' ? ' active' : '')}>
        <Icon name="bell" /> 通知
        {unread > 0 && <span className="count">{unread > 99 ? '99+' : unread}</span>}
      </a>
      <a href={`#/t/${tid}/automations`} className={'side-link' + (sub.startsWith('/automations') ? ' active' : '')}>
        <Icon name="zap" /> 自動化
      </a>
      <a href={`#/t/${tid}/integrations`} className={'side-link' + (sub === '/integrations' ? ' active' : '')}>
        <Icon name="plug" /> 外部連携
      </a>
      <a href={`#/t/${tid}/developer`} className={'side-link' + (sub === '/developer' ? ' active' : '')}>
        <Icon name="link" /> API・連携
      </a>
      <a href={`#/t/${tid}/org`} className={'side-link' + (sub === '/org' ? ' active' : '')}>
        <Icon name="users" /> 組織・メンバー
      </a>
      {isAdmin && (
        <a href={`#/t/${tid}/admin`} className={'side-link' + (sub === '/admin' ? ' active' : '')}>
          <Icon name="settings" /> 管理コンソール
        </a>
      )}
      <div className="side-section">
        <span>アプリ</span>
        <a href={`#/t/${tid}/apps/new`} className="icon-btn" title="アプリを作成" aria-label="アプリを作成">
          <Icon name="plus" size={16} />
        </a>
      </div>
      {(apps?.length ?? 0) > 8 && (
        <input className="side-filter" placeholder="アプリを絞り込み" value={appFilter} onChange={(e) => setAppFilter(e.target.value)} />
      )}
      <div className="side-apps">
        {appsError && <ErrorBox error={appsError} onRetry={reloadApps} />}
        {apps === null && !appsError && <div className="skeleton-line" />}
        {apps?.length === 0 && (
          <a href={`#/t/${tid}/apps/new`} className="side-link muted">
            <Icon name="sparkles" /> 最初のアプリを作成
          </a>
        )}
        {shownApps.map((a) => (
          <a key={a.id} href={`#/t/${tid}/apps/${a.id}`} className={'side-link app' + (activeApp === String(a.id) ? ' active' : '')} title={a.name}>
            <span className="side-app-icon">{a.icon || '📄'}</span>
            <span className="ellipsis-text">{a.name}</span>
          </a>
        ))}
      </div>
    </nav>
  )

  return (
    <div className={'layout' + (drawer ? ' drawer-open' : '')}>
      <aside className="sidebar">
        <div className="side-head">
          <a className="brand" href={`#/t/${tid}`}>
            <span className="logo">現</span>
            <span className="brand-text">現場OS</span>
          </a>
          <button className="icon-btn only-mobile" onClick={() => setDrawer(false)} aria-label="メニューを閉じる">
            <Icon name="x" />
          </button>
        </div>
        {me && me.tenants.length > 1 ? (
          <select className="tenant-select" value={tid} onChange={(e) => navigate(`/t/${e.target.value}`)} aria-label="組織を切り替え">
            {me.tenants.map((t) => (
              <option key={t.id} value={t.id}>{t.name}</option>
            ))}
          </select>
        ) : (
          <div className="tenant-name" title={tenant?.name}>
            <Icon name="building" size={15} /> {tenant?.name}
          </div>
        )}
        <button className="search-trigger" onClick={() => setPalette(true)}>
          <Icon name="search" size={16} />
          <span>検索・移動</span>
          <kbd>Ctrl K</kbd>
        </button>
        {nav}
        <div className="side-foot">
          <div className="user-menu" ref={userMenuRef}>
            <button ref={userBtnRef} className="user-btn" onClick={() => setMenu(!menu)} aria-expanded={menu} aria-haspopup="menu">
              <span className="avatar sm">{me?.user.name.slice(0, 1)}</span>
              <span className="ellipsis-text">{me?.user.name}</span>
              <Icon name="chevronDown" size={14} />
            </button>
            {menu && (
              <div className="dropdown up" onMouseLeave={() => setMenu(false)}>
                <a href={`#/t/${tid}/account`}>
                  <Icon name="user" size={16} /> アカウント設定
                </a>
                <button onClick={cycleTheme}>
                  <Icon name={theme === 'dark' ? 'moon' : theme === 'light' ? 'sun' : 'monitor'} size={16} /> {themeLabel}
                </button>
                <button onClick={() => setHelp(true)}>
                  <Icon name="keyboard" size={16} /> ショートカット一覧
                </button>
                {!noLogin && (
                  <button onClick={logout}>
                    <Icon name="logout" size={16} /> ログアウト
                  </button>
                )}
              </div>
            )}
          </div>
        </div>
      </aside>
      <div className="drawer-backdrop" onClick={() => setDrawer(false)} />
      <div className="content">
        <header className="mobile-bar">
          <button className="icon-btn" onClick={() => setDrawer(true)} aria-label="メニュー">
            <Icon name="menu" />
          </button>
          <a className="brand" href={`#/t/${tid}`}>
            <span className="logo">現</span>
          </a>
          <div className="spacer" />
          <button className="icon-btn" onClick={() => setPalette(true)} aria-label="検索">
            <Icon name="search" />
          </button>
          <a className="icon-btn notif" href={`#/t/${tid}/notifications`} aria-label={`通知 ${unread}件`}>
            <Icon name="bell" />
            {unread > 0 && <span className="dot" />}
          </a>
        </header>
        <main className="main">
          {tenantError && <ErrorBox error={tenantError} onRetry={() => reload().catch(() => {})} />}
          {children}
        </main>
      </div>
      {palette && (
        <CommandPalette
          onClose={() => setPalette(false)}
          onTheme={cycleTheme}
          onHelp={() => setHelp(true)}
          onAssistant={aiEnabled ? () => setAssistant(true) : undefined}
          activeApp={activeApp}
        />
      )}
      {aiEnabled && !assistant && (
        <button className="assistant-fab" onClick={() => setAssistant(true)} aria-label="AI アシスタントを開く" title="AI アシスタント（Ctrl+J）">
          <Icon name="sparkles" size={20} />
        </button>
      )}
      {assistant && (aiEnabled ? <Assistant onClose={() => setAssistant(false)} /> : <AssistantOff onClose={() => setAssistant(false)} isAdmin={isAdmin} tid={tid} />)}
      {help && <ShortcutHelp onClose={() => setHelp(false)} />}
    </div>
  )
}

interface Cmd {
  id: string
  label: string
  hint?: string
  icon: React.ReactNode
  run: () => void
}

function AssistantOff({ onClose, isAdmin, tid }: { onClose: () => void; isAdmin: boolean; tid: string }) {
  return (
    <aside className="assistant" role="dialog" aria-label="AI アシスタント">
      <header className="assistant-head">
        <Icon name="sparkles" size={18} />
        <b className="grow">AI アシスタント</b>
        <button className="icon-btn" onClick={onClose} aria-label="閉じる">
          <Icon name="x" size={16} />
        </button>
      </header>
      <div className="assistant-body">
        <p className="muted">AI 連携が設定されていません。</p>
        {isAdmin ? (
          <a className="btn primary" href={`#/t/${tid}/admin?tab=ai`} onClick={onClose}>
            AI 設定を開く
          </a>
        ) : (
          <p className="muted small">組織の管理者に AI 設定を依頼してください。</p>
        )}
      </div>
    </aside>
  )
}

function CommandPalette({
  onClose,
  onTheme,
  onHelp,
  onAssistant,
  activeApp,
}: {
  onClose: () => void
  onTheme: () => void
  onHelp: () => void
  onAssistant?: () => void
  activeApp?: string
}) {
  const { tid, apps } = useTenant()
  const [q, setQ] = useState('')
  const [sel, setSel] = useState(0)
  const list = useRef<HTMLDivElement>(null)

  const cmds = useMemo<Cmd[]>(() => {
    const go = (to: string) => () => navigate(to)
    const base: Cmd[] = []
    const cur = apps?.find((a) => String(a.id) === activeApp)
    if (cur) {
      base.push({ id: 'new-rec', label: `「${cur.name}」にレコードを追加`, icon: <Icon name="plus" />, run: go(`/t/${tid}/apps/${cur.id}/records/new`) })
      if (q.trim()) base.push({ id: 'search-rec', label: `「${cur.name}」で「${q.trim()}」を検索`, icon: <Icon name="search" />, run: go(`/t/${tid}/apps/${cur.id}?q=${encodeURIComponent(q.trim())}`) })
    }
    for (const a of apps ?? []) base.push({ id: `app-${a.id}`, label: a.name, hint: 'アプリ', icon: <span className="side-app-icon">{a.icon || '📄'}</span>, run: go(`/t/${tid}/apps/${a.id}`) })
    base.push(
      { id: 'home', label: 'ホーム', icon: <Icon name="home" />, run: go(`/t/${tid}`) },
      { id: 'notif', label: '通知', icon: <Icon name="bell" />, run: go(`/t/${tid}/notifications`) },
      { id: 'org', label: '組織・メンバー', icon: <Icon name="users" />, run: go(`/t/${tid}/org`) },
      { id: 'automations', label: '自動化', icon: <Icon name="zap" />, run: go(`/t/${tid}/automations`) },
      { id: 'integrations', label: '外部連携（Chatwork・LINE・kintone・MCP など）', icon: <Icon name="plug" />, run: go(`/t/${tid}/integrations`) },
      { id: 'developer', label: 'API・連携（MCP / REST）', icon: <Icon name="link" />, run: go(`/t/${tid}/developer`) },
      { id: 'admin', label: '管理コンソール', icon: <Icon name="settings" />, run: go(`/t/${tid}/admin`) },
      { id: 'account', label: 'アカウント設定', icon: <Icon name="user" />, run: go(`/t/${tid}/account`) },
      { id: 'new-app', label: 'アプリを作成', icon: <Icon name="sparkles" />, run: go(`/t/${tid}/apps/new`) },
      { id: 'theme', label: 'テーマを切り替え（自動 / ライト / ダーク）', icon: <Icon name="moon" />, run: onTheme },
      { id: 'help', label: 'ショートカット一覧', icon: <Icon name="keyboard" />, run: onHelp },
    )
    if (onAssistant) base.unshift({ id: 'assistant', label: 'AI アシスタントに聞く', hint: 'Ctrl+J', icon: <Icon name="sparkles" />, run: onAssistant })
    const k = q.trim().toLowerCase()
    return k ? base.filter((c) => c.id === 'search-rec' || c.label.toLowerCase().includes(k)) : base
  }, [apps, tid, q, activeApp, onTheme, onHelp, onAssistant])

  useEffect(() => setSel(0), [q])
  useEffect(() => {
    list.current?.querySelector('.active')?.scrollIntoView({ block: 'nearest' })
  }, [sel])

  const run = (c: Cmd | undefined) => {
    if (!c) return
    onClose()
    c.run()
  }
  return (
    <div className="modal-backdrop cmdk-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="cmdk" role="dialog" aria-label="検索・移動">
        <div className="cmdk-input">
          <Icon name="search" />
          <input
            autoFocus
            value={q}
            onChange={(e) => setQ(e.target.value)}
            placeholder="アプリ名・ページ名・操作を入力"
            onKeyDown={(e) => {
              if (e.key === 'ArrowDown') (e.preventDefault(), setSel((s) => Math.min(cmds.length - 1, s + 1)))
              else if (e.key === 'ArrowUp') (e.preventDefault(), setSel((s) => Math.max(0, s - 1)))
              else if (e.key === 'Enter') run(cmds[sel])
              else if (e.key === 'Escape') onClose()
            }}
          />
          <kbd>Esc</kbd>
        </div>
        <div className="cmdk-list" ref={list}>
          {cmds.length === 0 && <div className="muted cmdk-empty">見つかりません</div>}
          {cmds.map((c, i) => (
            <button key={c.id} className={'cmdk-item' + (i === sel ? ' active' : '')} onMouseEnter={() => setSel(i)} onClick={() => run(c)}>
              <span className="cmdk-icon">{c.icon}</span>
              <span className="grow ellipsis-text">{c.label}</span>
              {c.hint && <span className="muted small">{c.hint}</span>}
            </button>
          ))}
        </div>
      </div>
    </div>
  )
}

const SHORTCUTS: [string, string][] = [
  ['Ctrl + K', '検索・移動（アプリやページへジャンプ）'],
  ['?', 'このショートカット一覧'],
  ['/', 'レコード一覧: キーワード検索へ移動'],
  ['N', 'レコード一覧: レコードを追加'],
  ['E', 'レコード詳細: 編集'],
  ['J / K', 'レコード詳細: 次 / 前のレコード'],
  ['Ctrl + S', 'フォーム: 保存'],
  ['Esc', '編集をキャンセル・ダイアログを閉じる'],
]

function ShortcutHelp({ onClose }: { onClose: () => void }) {
  return (
    <Modal title="キーボードショートカット" onClose={onClose}>
      <table className="shortcut-table">
        <tbody>
          {SHORTCUTS.map(([k, d]) => (
            <tr key={k}>
              <td>
                {k.split(' / ').map((x, i) => (
                  <span key={x}>
                    {i > 0 && ' / '}
                    {x.split(' + ').map((p, j) => (
                      <span key={p}>
                        {j > 0 && ' + '}
                        <kbd>{p}</kbd>
                      </span>
                    ))}
                  </span>
                ))}
              </td>
              <td>{d}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </Modal>
  )
}

function NoTenant() {
  return (
    <div className="page narrow" style={{ paddingTop: 48 }}>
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

function Offline({ onRetry }: { onRetry: () => void }) {
  return (
    <div className="page narrow" style={{ paddingTop: 64, textAlign: 'center' }}>
      <h1 style={{ justifyContent: 'center' }}>サーバーに接続できません</h1>
      <p className="muted">現場OS が起動しているか確認してください（「現場OSを起動.bat」をダブルクリック）。</p>
      <button className="btn primary" onClick={onRetry}>
        再接続
      </button>
    </div>
  )
}
