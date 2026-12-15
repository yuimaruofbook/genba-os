import { useEffect, useRef, useState } from 'react'
import { ApiError, errorMessage, get, post } from '../api'
import { Icon } from '../components/icons'
import { TotpEnroll } from '../components/TotpEnroll'
import { ErrorBox } from '../components/ui'
import { navigate } from '../router'
import { useSession } from '../session'
import type { Me } from '../types'

function AuthShell({ children, title }: { children: React.ReactNode; title: string }) {
  return (
    <div className="auth-page">
      <section className="auth-hero" aria-hidden>
        <div className="brand big">
          <span className="logo">現</span>現場OS
        </div>
        <h1>
          業務アプリを、
          <br />
          誰でも、無料で。
        </h1>
        <ul className="hero-points">
          <li>
            <Icon name="sparkles" /> テンプレートから数秒でアプリ作成
          </li>
          <li>
            <Icon name="zap" /> 10万件でも一覧・検索が 0.01 秒
          </li>
          <li>
            <Icon name="users" /> 承認フロー・権限・通知まで標準搭載
          </li>
          <li>
            <Icon name="lock" /> 組織ごとにデータを完全分離
          </li>
        </ul>
      </section>
      <div className="auth-card">
        <div className="brand only-mobile-flex">
          <span className="logo">現</span>現場OS
        </div>
        <h2>{title}</h2>
        {children}
      </div>
    </div>
  )
}

const SSO_ERROR_MESSAGES: Record<string, string> = {
  disabled: 'SSOログインは有効ではありません',
  state: 'SSOログインのセッションが無効です。もう一度SSOでログインしてください',
  invalid_request: 'SSOログインリクエストが不正です。もう一度お試しください',
  discovery: 'SSOプロバイダーへの接続に失敗しました。しばらくしてからもう一度お試しください',
  token: 'SSOプロバイダーとの認証に失敗しました。もう一度お試しください',
  provider: 'SSOプロバイダー側でログインがキャンセルされました',
  invalid_token: 'SSOの認証情報の検証に失敗しました。もう一度お試しください',
  no_email: 'SSOプロバイダーからメールアドレスを取得できませんでした',
  unverified: 'SSOプロバイダーでメールアドレスの確認ができていません',
  domain: 'このメールアドレスのドメインではSSOログインできません',
  not_found: 'このSSOアカウントに対応するユーザーが見つかりません。先に新規登録するか、管理者に連絡してください',
  setup: '先に管理者の初回設定を完了してください',
  internal: 'SSOログインに失敗しました。しばらくしてからもう一度お試しください',
}

function hashQuery(): URLSearchParams {
  return new URLSearchParams(window.location.hash.split('?')[1] ?? '')
}

export function Login() {
  const { setMe } = useSession()
  const [email, setEmail] = useState('')
  const [password, setPassword] = useState('')
  const [totpNeeded, setTotpNeeded] = useState(false)
  const [totp, setTotp] = useState('')
  const [error, setError] = useState<string | null>(() => {
    const code = hashQuery().get('sso_error')
    return code ? (SSO_ERROR_MESSAGES[code] ?? 'SSOログインに失敗しました。もう一度お試しください') : null
  })
  const [busy, setBusy] = useState(false)
  const [ssoPending] = useState(() => hashQuery().get('sso_pending') ?? '')
  const [allowSignup, setAllowSignup] = useState(false)
  const [oidc, setOidc] = useState<{ enabled: boolean; name: string } | null>(null)
  useEffect(() => {
    get('/config')
      .then((c) => {
        if (c?.oidc) setOidc(c.oidc)
        setAllowSignup(!!c?.allow_signup)
      })
      .catch(() => {})
  }, [])
  const submitSsoTotp = async (e: React.FormEvent) => {
    e.preventDefault()
    setBusy(true)
    setError(null)
    try {
      const me = await post<Me>('/auth/oidc/totp', { pending: ssoPending, totp })
      setMe(me)
      navigate(me.tenants[0] ? `/t/${me.tenants[0].id}` : '/')
    } catch (err) {
      setError(errorMessage(err))
    } finally {
      setBusy(false)
    }
  }
  const submit = async (e: React.FormEvent) => {
    e.preventDefault()
    setBusy(true)
    setError(null)
    try {
      const me = await post<Me>('/auth/login', { email, password, ...(totpNeeded ? { totp } : {}) })
      setMe(me)
      navigate(me.tenants[0] ? `/t/${me.tenants[0].id}` : '/')
    } catch (err) {
      if (err instanceof ApiError && err.code === 'totp_required') {
        setTotpNeeded(true)
        setError('2段階認証コードを入力してください')
      } else if (err instanceof ApiError && err.code === 'email_unverified') {
        setError('メールアドレスの確認がまだ完了していません。確認メール内のリンクを開いて登録を完了してください。（確認メールは10分に1回まで再送されます）')
      } else {
        setError(errorMessage(err))
      }
    } finally {
      setBusy(false)
    }
  }
  return (
    <AuthShell title="ログイン">
      {ssoPending ? (
        <form onSubmit={submitSsoTotp} className="stack">
          <ErrorBox error={error} />
          <p className="muted small">SSOでログインしました。2段階認証コードを入力してください（5分以内）。</p>
          <label>
            認証コード（6桁コード、またはリカバリコード）
            <input inputMode="text" autoComplete="one-time-code" value={totp} onChange={(e) => setTotp(e.target.value)} required placeholder="123456" />
          </label>
          <button className="btn primary block" disabled={busy || !totp}>{busy ? '確認中…' : 'ログイン'}</button>
        </form>
      ) : (
        <>
          <form onSubmit={submit} className="stack">
            <ErrorBox error={error} />
            <label>
              メールアドレス
              <input type="email" autoComplete="email" value={email} onChange={(e) => setEmail(e.target.value)} required />
            </label>
            <label>
              パスワード
              <input type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} required />
            </label>
            {totpNeeded && (
              <label>
                認証コード（6桁コード、またはリカバリコード）
                <input inputMode="text" autoComplete="one-time-code" value={totp} onChange={(e) => setTotp(e.target.value)} required placeholder="123456" />
              </label>
            )}
            <button className="btn primary block" disabled={busy || (totpNeeded && !totp)}>{busy ? 'ログイン中…' : 'ログイン'}</button>
          </form>
          {oidc?.enabled && (
            <a className="btn block" href="/api/auth/oidc/start" style={{ marginTop: 14, display: 'flex', boxSizing: 'border-box' }}>{oidc.name || 'SSO'} でログイン</a>
          )}
          <p className="center small">
            <a href="#/forgot">パスワードをお忘れの方</a>
          </p>
          {allowSignup && (
            <p className="center small">
              アカウントをお持ちでない方は <a href="#/signup">新規登録（無料）</a>
            </p>
          )}
        </>
      )}
    </AuthShell>
  )
}

/** 初回設定: 管理者アカウントの作成 → 2段階認証（任意） */
export function Setup() {
  const { me, setMe, setup, finishSetup, refresh } = useSession()
  const [form, setForm] = useState({ code: hashQuery().get('code') ?? '', name: '', email: '', password: '', tenant_name: '' })
  const [codeFromUrl] = useState(!!form.code)
  const [confirm, setConfirm] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const set = (k: keyof typeof form) => (e: React.ChangeEvent<HTMLInputElement>) => setForm({ ...form, [k]: e.target.value })

  const submit = async (e: React.FormEvent) => {
    e.preventDefault()
    if (form.password !== confirm) return setError('確認用のパスワードが一致しません')
    setBusy(true)
    setError(null)
    try {
      setMe(await post<Me>('/auth/setup', form))
    } catch (err) {
      setError(errorMessage(err))
    } finally {
      setBusy(false)
    }
  }
  const finish = async () => {
    await refresh()
    navigate('/')
    finishSetup()
  }

  if (me) {
    return (
      <AuthShell title="初回設定 2/2: 2段階認証（推奨）">
        <TotpEnroll onDone={finish} />
        <p className="center small">
          <button type="button" className="btn ghost small" onClick={finish}>あとで設定する</button>
        </p>
      </AuthShell>
    )
  }
  return (
    <AuthShell title="初回設定 1/2: 管理者アカウント">
      <form onSubmit={submit} className="stack">
        <ErrorBox error={error} />
        {setup?.hasData && <p className="info-box">これまでのアプリとデータは、このアカウントに引き継がれます。</p>}
        {!codeFromUrl && (
          <label>
            セットアップコード（現場OSの黒いウィンドウに表示されています）
            <input value={form.code} onChange={set('code')} required autoComplete="off" spellCheck={false} />
          </label>
        )}
        <label>
          お名前（表示名）
          <input value={form.name} onChange={set('name')} required maxLength={100} autoComplete="name" />
        </label>
        <label>
          メールアドレス（ログインに使います）
          <input type="email" value={form.email} onChange={set('email')} required autoComplete="username" />
        </label>
        <label>
          パスワード（12文字以上）
          <input type="password" value={form.password} onChange={set('password')} required minLength={12} autoComplete="new-password" />
        </label>
        <label>
          パスワード（確認）
          <input type="password" value={confirm} onChange={(e) => setConfirm(e.target.value)} required autoComplete="new-password" />
        </label>
        {!setup?.hasData && (
          <label>
            組織名（任意）
            <input value={form.tenant_name} onChange={set('tenant_name')} maxLength={100} placeholder="例: 株式会社サンプル" />
          </label>
        )}
        <button className="btn primary block" disabled={busy}>{busy ? '作成中…' : '作成して次へ'}</button>
      </form>
    </AuthShell>
  )
}

export function Signup({ invite }: { invite?: string }) {
  const { setMe, me } = useSession()
  const [form, setForm] = useState({ name: '', email: '', password: '', tenant_name: '' })
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [verifySent, setVerifySent] = useState(false)
  const [inviteInfo, setInviteInfo] = useState<{ tenant_name: string } | null>(null)

  useEffect(() => {
    if (!invite) return
    get(`/invites/${invite}`)
      .then(setInviteInfo)
      .catch((e) => setError(errorMessage(e)))
  }, [invite])

  const acceptAsMe = async () => {
    setBusy(true)
    try {
      const r = await post(`/invites/${invite}/accept`)
      const m = await get<Me>('/me')
      setMe(m)
      navigate(`/t/${r.tenant_id}`)
    } catch (e) {
      setError(errorMessage(e))
    } finally {
      setBusy(false)
    }
  }

  const submit = async (e: React.FormEvent) => {
    e.preventDefault()
    setBusy(true)
    setError(null)
    try {
      const m = await post<Me & { verify_required?: boolean }>('/auth/signup', { ...form, invite })
      if (m.verify_required) {
        setVerifySent(true)
        return
      }
      setMe(m)
      navigate(`/t/${m.tenants[m.tenants.length - 1].id}`)
    } catch (err) {
      setError(errorMessage(err))
    } finally {
      setBusy(false)
    }
  }
  const set = (k: keyof typeof form) => (e: React.ChangeEvent<HTMLInputElement>) => setForm({ ...form, [k]: e.target.value })

  if (invite && me) {
    return (
      <AuthShell title="組織への招待">
        <ErrorBox error={error} />
        {inviteInfo && (
          <>
            <p>
              <b>{inviteInfo.tenant_name}</b> に招待されています。{me.user.name} さんとして参加しますか？
            </p>
            <button className="btn primary block" onClick={acceptAsMe} disabled={busy}>参加する</button>
          </>
        )}
        <p className="center small"><a href="#/">戻る</a></p>
      </AuthShell>
    )
  }

  if (verifySent) {
    return (
      <AuthShell title="確認メールを送信しました">
        <p className="ok-box">確認メールを送信しました。メール内のリンクを開いて登録を完了してください</p>
        <p className="center small"><a href="#/login">ログインへ</a></p>
      </AuthShell>
    )
  }

  return (
    <AuthShell title={invite ? '招待されたアカウントを作成' : '新規登録（無料）'}>
      {inviteInfo && (
        <p className="info-box">
          <b>{inviteInfo.tenant_name}</b> に参加します
        </p>
      )}
      <form onSubmit={submit} className="stack">
        <ErrorBox error={error} />
        <label>
          お名前（表示名）
          <input value={form.name} onChange={set('name')} required maxLength={100} autoComplete="name" />
        </label>
        <label>
          メールアドレス
          <input type="email" value={form.email} onChange={set('email')} required autoComplete="email" />
        </label>
        <label>
          パスワード（8文字以上）
          <input type="password" value={form.password} onChange={set('password')} required minLength={8} autoComplete="new-password" />
        </label>
        {!invite && (
          <label>
            組織名（任意）
            <input value={form.tenant_name} onChange={set('tenant_name')} maxLength={100} placeholder="例: 株式会社サンプル" />
          </label>
        )}
        <button className="btn primary block" disabled={busy}>{busy ? '登録中…' : '登録してはじめる'}</button>
      </form>
      <p className="center small">
        すでにアカウントをお持ちの方は <a href="#/login">ログイン</a>
        {invite && '（ログイン後にこのリンクを再度開いてください）'}
      </p>
    </AuthShell>
  )
}

export function ForgotPassword() {
  const [email, setEmail] = useState('')
  const [done, setDone] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const submit = async (e: React.FormEvent) => {
    e.preventDefault()
    setError(null)
    try {
      await post('/auth/forgot', { email })
      setDone(true)
    } catch (err) {
      setError(errorMessage(err))
    }
  }
  return (
    <AuthShell title="パスワードの再設定">
      {done ? (
        <p className="ok-box">登録済みのメールアドレスであれば、再設定用のリンクを送信しました。1時間以内に手続きしてください。</p>
      ) : (
        <form onSubmit={submit} className="stack">
          <ErrorBox error={error} />
          <label>
            登録したメールアドレス
            <input type="email" value={email} onChange={(e) => setEmail(e.target.value)} required autoComplete="email" />
          </label>
          <button className="btn primary block">再設定メールを送る</button>
        </form>
      )}
      <p className="center small"><a href="#/login">ログインに戻る</a></p>
    </AuthShell>
  )
}

export function ResetPassword({ token }: { token: string }) {
  const [pw, setPw] = useState('')
  const [done, setDone] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const submit = async (e: React.FormEvent) => {
    e.preventDefault()
    setError(null)
    try {
      await post('/auth/reset', { token, password: pw })
      setDone(true)
    } catch (err) {
      setError(errorMessage(err))
    }
  }
  return (
    <AuthShell title="新しいパスワードを設定">
      {done ? (
        <p className="ok-box">パスワードを変更しました。新しいパスワードでログインしてください。</p>
      ) : (
        <form onSubmit={submit} className="stack">
          <ErrorBox error={error} />
          <label>
            新しいパスワード（8文字以上）
            <input type="password" value={pw} onChange={(e) => setPw(e.target.value)} required minLength={8} autoComplete="new-password" />
          </label>
          <button className="btn primary block">変更する</button>
        </form>
      )}
      <p className="center small"><a href="#/login">ログインへ</a></p>
    </AuthShell>
  )
}

export function VerifyEmail({ token }: { token: string }) {
  const { setMe, refresh } = useSession()
  const [error, setError] = useState<string | null>(null)
  const started = useRef(false)
  useEffect(() => {
    if (started.current) return
    started.current = true
    post<Me>(`/auth/verify?token=${encodeURIComponent(token)}`)
      .then((m) => {
        setMe(m)
        navigate(m.tenants[0] ? `/t/${m.tenants[0].id}` : '/')
        void refresh()
      })
      .catch((e) => setError(errorMessage(e)))
  }, [token, setMe, refresh])
  return (
    <AuthShell title="メールアドレスの確認">
      {error ? <ErrorBox error={error} /> : <p className="muted">メールアドレスを確認しています…</p>}
      <p className="center small"><a href="#/login">ログインへ</a></p>
    </AuthShell>
  )
}
