import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from 'react'
import { ApiError, errorMessage, get, setCsrf, setUnauthorizedHandler } from './api'
import type { AppSummary, Group, Me, Member } from './types'

interface SessionCtx {
  me: Me | null
  loading: boolean
  /** サーバーに接続できない等で /me が取れなかった */
  offline: boolean
  /** ログインなしモードか（ログイン画面・ログアウト・パスワード変更を出さない） */
  noLogin: boolean
  /** 初回設定（管理者アカウントの作成）がまだか */
  setup: { hasData: boolean } | null
  finishSetup: () => void
  setMe: (m: Me | null) => void
  refresh: () => Promise<void>
}

const Ctx = createContext<SessionCtx>(null as unknown as SessionCtx)

export function SessionProvider({ children }: { children: ReactNode }) {
  const [me, setMeState] = useState<Me | null>(null)
  const [loading, setLoading] = useState(true)
  const [offline, setOffline] = useState(false)
  const [setup, setSetup] = useState<{ hasData: boolean } | null>(null)
  const finishSetup = useCallback(() => setSetup(null), [])
  const setMe = useCallback((m: Me | null) => {
    if (m?.csrf) setCsrf(m.csrf)
    setMeState(m)
  }, [])
  const refresh = useCallback(async () => {
    try {
      // ログインなしモードでは、サーバーが自動でローカルユーザーのセッションを発行する
      setMe(await get<Me>('/me'))
      setOffline(false)
    } catch (e) {
      let unauthorized = e instanceof ApiError && e.status === 401
      if (unauthorized) {
        try {
          const c = await get('/config')
          setSetup(c.setup_required ? { hasData: !!c.setup_has_data } : null)
        } catch {
          unauthorized = false
        }
      }
      setMe(null)
      setOffline(!unauthorized)
    } finally {
      setLoading(false)
    }
  }, [setMe])
  useEffect(() => {
    // セッション切れ（401）になったら取り直す（ログインなしモードなら自動で入り直す）
    setUnauthorizedHandler(() => {
      refresh()
    })
    refresh()
  }, [refresh])
  const noLogin = me?.auth_mode === 'none'
  return <Ctx.Provider value={{ me, loading, offline, noLogin, setup, finishSetup, setMe, refresh }}>{children}</Ctx.Provider>
}

export const useSession = () => useContext(Ctx)

interface TenantCtx {
  tid: string
  role: string
  isAdmin: boolean
  members: Member[]
  groups: Group[]
  memberMap: Map<string, Member>
  userName: (id: string) => string
  reload: () => Promise<void>
  unread: number
  refreshUnread: () => void
  /** サイドバー等で使うアプリ一覧 */
  apps: AppSummary[] | null
  /** アプリ一覧の読み込み失敗（空一覧と区別してエラー＋再試行を表示する） */
  appsError: string | null
  reloadApps: () => Promise<void>
  /** メンバー・グループの読み込み失敗（Shell でエラー＋再試行を表示する） */
  tenantError: string | null
  /** AI 連携が使えるか（管理 → AI 設定） */
  aiEnabled: boolean
  reloadTenant: () => Promise<void>
}

const TCtx = createContext<TenantCtx>(null as unknown as TenantCtx)

export function TenantProvider({ tid, children }: { tid: string; children: ReactNode }) {
  const { me } = useSession()
  const [members, setMembers] = useState<Member[]>([])
  const [groups, setGroups] = useState<Group[]>([])
  const [unread, setUnread] = useState(0)
  const role = me?.tenants.find((t) => t.id === tid)?.role ?? 'member'

  const [apps, setApps] = useState<AppSummary[] | null>(null)
  const [appsError, setAppsError] = useState<string | null>(null)
  const reloadApps = useCallback(async () => {
    setAppsError(null)
    try {
      setApps((await get(`/t/${tid}/apps`)).apps)
    } catch (e) {
      // 空一覧と混同させない: 失敗を appsError に残し、呼び出し側で再試行を表示する
      setAppsError(errorMessage(e))
    }
  }, [tid])
  useEffect(() => {
    reloadApps()
  }, [reloadApps])

  const [aiEnabled, setAiEnabled] = useState(false)
  const reloadTenant = useCallback(async () => {
    try {
      setAiEnabled(!!(await get(`/t/${tid}`)).ai_enabled)
    } catch {
      setAiEnabled(false)
    }
  }, [tid])
  useEffect(() => {
    reloadTenant()
  }, [reloadTenant])

  const [tenantError, setTenantError] = useState<string | null>(null)
  const reload = useCallback(async () => {
    setTenantError(null)
    try {
      const [m, g] = await Promise.all([get(`/t/${tid}/members`), get(`/t/${tid}/groups`)])
      setMembers(m.members)
      setGroups(g.groups)
    } catch (e) {
      // 呼び出し側の catch に加え、Shell のバナーでも再試行できるよう残す
      setTenantError(errorMessage(e))
      throw e
    }
  }, [tid])

  const refreshUnread = useCallback(() => {
    get(`/t/${tid}/notifications?unread=true`)
      .then((r) => setUnread(r.unread))
      .catch(() => {})
  }, [tid])

  useEffect(() => {
    // 失敗時は tenantError（Shell のバナー＋再試行）で表示されるため、ここでは握りつぶしてよい
    reload().catch(() => {})
    refreshUnread()
    const t = setInterval(refreshUnread, 60_000)
    return () => clearInterval(t)
  }, [reload, refreshUnread])

  const value = useMemo(() => {
    const memberMap = new Map(members.map((m) => [m.id, m]))
    return {
      tid,
      role,
      isAdmin: role === 'owner' || role === 'admin',
      members,
      groups,
      memberMap,
      userName: (id: string) => memberMap.get(id)?.name ?? '（不明なユーザー）',
      reload,
      unread,
      refreshUnread,
      apps,
      reloadApps,
      appsError,
      tenantError,
      aiEnabled,
      reloadTenant,
    }
  }, [tid, role, members, groups, reload, unread, refreshUnread, apps, reloadApps, appsError, tenantError, aiEnabled, reloadTenant])

  return <TCtx.Provider value={value}>{children}</TCtx.Provider>
}

export const useTenant = () => useContext(TCtx)
