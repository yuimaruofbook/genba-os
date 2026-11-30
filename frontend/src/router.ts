import { useEffect, useState } from 'react'

// ハッシュルーター（静的ホスティング / Cloudflare Pages でもそのまま動く）
function current() {
  const h = location.hash.replace(/^#/, '') || '/'
  const [path, query = ''] = h.split('?')
  return { path, query: new URLSearchParams(query) }
}

export function useRoute() {
  const [r, setR] = useState(current)
  useEffect(() => {
    const on = () => setR(current())
    window.addEventListener('hashchange', on)
    return () => window.removeEventListener('hashchange', on)
  }, [])
  return r
}

export function navigate(to: string) {
  location.hash = to
}

export function match(pattern: string, path: string): Record<string, string> | null {
  const p = pattern.split('/').filter(Boolean)
  const s = path.split('/').filter(Boolean)
  if (p.length !== s.length) return null
  const out: Record<string, string> = {}
  for (let i = 0; i < p.length; i++) {
    if (p[i].startsWith(':')) out[p[i].slice(1)] = decodeURIComponent(s[i])
    else if (p[i] !== s[i]) return null
  }
  return out
}
