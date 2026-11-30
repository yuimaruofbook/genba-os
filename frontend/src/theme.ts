// テーマ（システム設定に従う / ライト / ダーク）。端末ごとに localStorage に保存する。
export type ThemeMode = 'system' | 'light' | 'dark'
const KEY = 'genba-theme'

export function getTheme(): ThemeMode {
  try {
    const v = localStorage.getItem(KEY)
    if (v === 'light' || v === 'dark') return v
  } catch {
    /* ignore */
  }
  return 'system'
}

export function applyTheme(mode: ThemeMode) {
  const root = document.documentElement
  if (mode === 'system') delete root.dataset.theme
  else root.dataset.theme = mode
  try {
    if (mode === 'system') localStorage.removeItem(KEY)
    else localStorage.setItem(KEY, mode)
  } catch {
    /* ignore */
  }
}

/** 最近開いたアプリ（ホームに表示） */
export function rememberApp(tid: string, aid: number) {
  try {
    const k = `genba-recent-${tid}`
    const list: number[] = JSON.parse(localStorage.getItem(k) ?? '[]')
    localStorage.setItem(k, JSON.stringify([aid, ...list.filter((x) => x !== aid)].slice(0, 6)))
  } catch {
    /* ignore */
  }
}

export function recentApps(tid: string): number[] {
  try {
    return JSON.parse(localStorage.getItem(`genba-recent-${tid}`) ?? '[]')
  } catch {
    return []
  }
}

/** 一覧で表示していたレコードの並び（詳細画面の前後移動に使う） */
export function rememberList(aid: number, ids: number[], query: string) {
  try {
    sessionStorage.setItem(`genba-nav-${aid}`, JSON.stringify({ ids, query }))
  } catch {
    /* ignore */
  }
}

export function listContext(aid: number): { ids: number[]; query: string } | null {
  try {
    return JSON.parse(sessionStorage.getItem(`genba-nav-${aid}`) ?? 'null')
  } catch {
    return null
  }
}
