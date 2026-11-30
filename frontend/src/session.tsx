import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from 'react'
import { get, setCsrf, setUnauthorizedHandler } from './api'
import type { AppSummary, Group, Me, Member } from './types'

interface SessionCtx {
  me: Me | null
  loading: boolean
  setMe: (m: Me | null) => void
  refresh: () => Promise<void>
}

const Ctx = createContext<SessionCtx>(null as unknown as SessionCtx)

export function SessionProvider({ children }: { children: ReactNode }) {
  const [me, setMeState] = useState<Me | null>(null)
  const [loading, setLoading] = useState(true)
  const setMe = useCallback((m: Me | null) => {
    if (m?.csrf) setCsrf(m.csrf)
    setMeState(m)
  }, [])
  const refresh = useCallback(async () => {
    try {
      setMe(await get<Me>('/me'))
    } catch {
      setMe(null)
    } finally {
      setLoading(false)
    }
  }, [setMe])
  useEffect(() => {
    setUnauthorizedHandler(() => setMeState(null))
    refresh()
  }, [refresh])
  return <Ctx.Provider value={{ me, loading, setMe, refresh }}>{children}</Ctx.Provider>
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
  reloadApps: () => Promise<void>
}

const TCtx = createContext<TenantCtx>(null as unknown as TenantCtx)

export function TenantProvider({ tid, children }: { tid: string; children: ReactNode }) {
  const { me } = useSession()
  const [members, setMembers] = useState<Member[]>([])
  const [groups, setGroups] = useState<Group[]>([])
  const [unread, setUnread] = useState(0)
  const role = me?.tenants.find((t) => t.id === tid)?.role ?? 'member'

  const [apps, setApps] = useState<AppSummary[] | null>(null)
  const reloadApps = useCallback(async () => {
    try {
      setApps((await get(`/t/${tid}/apps`)).apps)
    } catch {
      setApps([])
    }
  }, [tid])
  useEffect(() => {
    reloadApps()
  }, [reloadApps])

  const reload = useCallback(async () => {
    const [m, g] = await Promise.all([get(`/t/${tid}/members`), get(`/t/${tid}/groups`)])
    setMembers(m.members)
    setGroups(g.groups)
  }, [tid])

  const refreshUnread = useCallback(() => {
    get(`/t/${tid}/notifications?unread=true`)
      .then((r) => setUnread(r.unread))
      .catch(() => {})
  }, [tid])

  useEffect(() => {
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
    }
  }, [tid, role, members, groups, reload, unread, refreshUnread, apps, reloadApps])

  return <TCtx.Provider value={value}>{children}</TCtx.Provider>
}

export const useTenant = () => useContext(TCtx)
