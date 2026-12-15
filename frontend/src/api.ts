let csrf = ''
let onUnauthorized: (() => void) | null = null

export function setCsrf(token: string | undefined) {
  csrf = token ?? ''
}

export function setUnauthorizedHandler(fn: () => void) {
  onUnauthorized = fn
}

export class ApiError extends Error {
  status: number
  code: string
  fields: { field: string; message: string }[]
  constructor(status: number, message: string, fields?: { field: string; message: string }[], code?: string) {
    super(message)
    this.status = status
    this.code = code ?? ''
    this.fields = fields ?? []
  }
}

export async function api<T = any>(method: string, path: string, body?: unknown, contentType?: string): Promise<T> {
  const headers: Record<string, string> = {}
  let payload: BodyInit | undefined
  if (body instanceof FormData) {
    payload = body
  } else if (typeof body === 'string') {
    payload = body
    headers['Content-Type'] = contentType ?? 'text/plain; charset=utf-8'
  } else if (body !== undefined) {
    payload = JSON.stringify(body)
    headers['Content-Type'] = 'application/json'
  }
  if (method !== 'GET') headers['X-CSRF-Token'] = csrf
  let res: Response
  try {
    res = await fetch('/api' + path, { method, headers, body: payload, credentials: 'same-origin' })
  } catch {
    throw new ApiError(0, 'サーバーに接続できませんでした')
  }
  if (!res.ok) {
    let data: any = {}
    try {
      data = await res.json()
    } catch {
      /* ignore */
    }
    // GET /me の 401 は「未ログイン」の答えなので、取り直すと無限に繰り返す
    if (res.status === 401 && onUnauthorized && !path.startsWith('/auth/') && !(method === 'GET' && path === '/me')) onUnauthorized()
    throw new ApiError(res.status, data.message ?? `エラーが発生しました (${res.status})`, data.fields, data.error)
  }
  return res.json()
}

export const get = <T = any>(p: string) => api<T>('GET', p)
export const post = <T = any>(p: string, b?: unknown) => api<T>('POST', p, b ?? {})
export const put = <T = any>(p: string, b?: unknown) => api<T>('PUT', p, b ?? {})
export const patch = <T = any>(p: string, b?: unknown) => api<T>('PATCH', p, b ?? {})
export const del = <T = any>(p: string, b?: unknown) => api<T>('DELETE', p, b)

export function qs(params: Record<string, unknown>): string {
  const u = new URLSearchParams()
  for (const [k, v] of Object.entries(params)) {
    if (v === undefined || v === null || v === '') continue
    u.set(k, typeof v === 'string' ? v : JSON.stringify(v))
  }
  const s = u.toString()
  return s ? '?' + s : ''
}

export function errorMessage(e: unknown): string {
  if (e instanceof ApiError) {
    if (e.fields.length) return e.message + '\n' + e.fields.map((f) => `・${f.message}`).join('\n')
    return e.message
  }
  return e instanceof Error ? e.message : String(e)
}
