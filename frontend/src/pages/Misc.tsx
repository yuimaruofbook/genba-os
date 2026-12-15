import { useCallback, useEffect, useState } from 'react'
import { del, errorMessage, get, patch, post, put } from '../api'
import { Empty, ErrorBox, Loading } from '../components/ui'
import { fmtDateTime, fmtRelative } from '../format'
import { confirmDialog, toast } from '../feedback'
import { Icon } from '../components/icons'
import { navigate } from '../router'
import { useSession, useTenant } from '../session'
import type { Me } from '../types'

interface Notif {
  id: number
  kind: string
  title: string
  body: string
  link: { app_id?: number; record_id?: number; automation_id?: number; run_id?: number }
  read: boolean
  created_at: string
}

const KIND_ICON: Record<string, string> = { assigned: 'inbox', status: 'check', mention: 'message', comment: 'message', automation_failed: 'zap' }

export function Notifications() {
  const { tid, refreshUnread } = useTenant()
  const [list, setList] = useState<Notif[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [onlyUnread, setOnlyUnread] = useState(false)
  const load = useCallback(() => {
    setError(null)
    get(`/t/${tid}/notifications${onlyUnread ? '?unread=true' : ''}`)
      .then((r) => setList(r.notifications))
      .catch((e) => setError(errorMessage(e)))
  }, [tid, onlyUnread])
  useEffect(load, [load])
  const open = async (n: Notif) => {
    if (!n.read) await post(`/t/${tid}/notifications/read`, { ids: [n.id] }).catch(() => {})
    refreshUnread()
    if (n.link.app_id && n.link.record_id) navigate(`/t/${tid}/apps/${n.link.app_id}/records/${n.link.record_id}`)
    else if (n.link.automation_id) navigate(`/t/${tid}/automations/${n.link.automation_id}`)
    else load()
  }
  const readAll = async () => {
    await post(`/t/${tid}/notifications/read`, { all: true })
    refreshUnread()
    load()
  }
  return (
    <div className="page">
      <div className="page-head">
        <h1>通知</h1>
        <div className="row">
          <label className="check small">
            <input type="checkbox" checked={onlyUnread} onChange={(e) => setOnlyUnread(e.target.checked)} /> 未読のみ
          </label>
          <button className="btn small ghost" onClick={readAll}>すべて既読にする</button>
        </div>
      </div>
      <ErrorBox error={error} onRetry={load} />
      {list === null ? (
        !error && <Loading />
      ) : list.length === 0 ? (
        <Empty icon="bell">通知はありません</Empty>
      ) : (
        <ul className="notif-list">
          {list.map((n) => (
            <li key={n.id} className={n.read ? '' : 'unread'}>
              <button onClick={() => open(n)}>
                <span className="notif-icon"><Icon name={KIND_ICON[n.kind] ?? 'bell'} /></span>
                <span className="grow">
                  <span className="notif-title">{n.title}</span>
                  {n.body && <span className="notif-body muted">{n.body}</span>}
                </span>
                <span className="muted small nowrap">{fmtRelative(n.created_at)}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

export function Account() {
  const { me, setMe, refresh, noLogin } = useSession()
  const { tid } = useTenant()
  const [name, setName] = useState(me?.user.name ?? '')
  const [pw, setPw] = useState({ current: '', next: '' })
  const [tenantName, setTenantName] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [tokens, setTokens] = useState<any[] | null>(null)
  const [tokenName, setTokenName] = useState('')
  const [tokenExpiry, setTokenExpiry] = useState('90')
  const [tokenScope, setTokenScope] = useState('write')
  const [newToken, setNewToken] = useState<string | null>(null)
  const [totpSetup, setTotpSetup] = useState<{ secret: string; otpauth_uri: string } | null>(null)
  const [totpCode, setTotpCode] = useState('')
  const [recoveryCodes, setRecoveryCodes] = useState<string[] | null>(null)
  const [disablePw, setDisablePw] = useState('')
  const [disableCode, setDisableCode] = useState('')
  const [sessions, setSessions] = useState<any[] | null>(null)
  const [sessionsError, setSessionsError] = useState<string | null>(null)
  const [tokensError, setTokensError] = useState<string | null>(null)
  const [deletePw, setDeletePw] = useState('')
  const noPw = me?.user.has_password === false // SSO専用ユーザー: パスワード入力は不要

  const loadSessions = useCallback(() => {
    setSessionsError(null)
    get('/me/sessions')
      .then((r) => setSessions(r.sessions))
      .catch((e) => setSessionsError(errorMessage(e)))
  }, [])
  useEffect(() => { if (!noLogin) loadSessions() }, [noLogin, loadSessions])

  const loadTokens = useCallback(() => {
    setTokensError(null)
    get(`/t/${tid}/tokens`)
      .then((r) => setTokens(r.tokens))
      .catch((e) => setTokensError(errorMessage(e)))
  }, [tid])
  useEffect(loadTokens, [loadTokens])

  const run = async (fn: () => Promise<void>, ok: string) => {
    setError(null)
    try {
      await fn()
      toast.success(ok)
    } catch (e) {
      setError(errorMessage(e))
    }
  }

  return (
    <div className="page narrow">
      <h1>アカウント設定</h1>
      <ErrorBox error={error} />

      <section className="panel stack">
        <h2>プロフィール</h2>
        {!noLogin && <p className="muted small">{me?.user.email}</p>}
        <label>
          表示名
          <input value={name} onChange={(e) => setName(e.target.value)} maxLength={100} />
        </label>
        <div>
          <button className="btn primary" onClick={() => run(async () => setMe({ ...(await patch<Me>('/me', { name })), csrf: me?.csrf }), '表示名を変更しました')}>保存</button>
        </div>
      </section>

      <NotificationPrefs />

      {!noLogin && (
      <section className="panel stack">
        <h2>パスワード変更</h2>
        {!noPw && (
        <label>
          現在のパスワード
          <input type="password" autoComplete="current-password" value={pw.current} onChange={(e) => setPw({ ...pw, current: e.target.value })} />
        </label>
        )}
        <label>
          新しいパスワード（8文字以上）
          <input type="password" autoComplete="new-password" value={pw.next} onChange={(e) => setPw({ ...pw, next: e.target.value })} minLength={8} />
        </label>
        <div>
          <button
            className="btn primary"
            disabled={(!noPw && !pw.current) || pw.next.length < 8}
            onClick={() =>
              run(async () => {
                await patch('/me', { current_password: pw.current, new_password: pw.next })
                setPw({ current: '', next: '' })
              }, 'パスワードを変更しました（他の端末はログアウトされました）')
            }
          >
            変更
          </button>
        </div>
      </section>
      )}

      {!noLogin && (
      <section className="panel stack">
        <h2>2段階認証</h2>
        {recoveryCodes ? (
          <div className="ok-box stack tight">
            <b>リカバリコード（この画面でだけ表示されます。安全な場所に保管してください）</b>
            {recoveryCodes.map((c) => <code key={c} className="break">{c}</code>)}
            <div>
              <button className="btn small" onClick={() => setRecoveryCodes(null)}>閉じる</button>
            </div>
          </div>
        ) : me?.user.totp_enabled ? (
          <>
            <p className="small">2段階認証は有効です。ログイン時に認証コード（またはリカバリコード）が必要です。</p>
            {!noPw && (
            <label>
              パスワード
              <input type="password" autoComplete="current-password" value={disablePw} onChange={(e) => setDisablePw(e.target.value)} />
            </label>
            )}
            <label>
              認証コード
              <input autoComplete="one-time-code" value={disableCode} onChange={(e) => setDisableCode(e.target.value)} placeholder="123456" />
            </label>
            <div>
              <button
                className="btn danger"
                disabled={(!noPw && !disablePw) || !disableCode}
                onClick={() =>
                  run(async () => {
                    await post('/me/totp/disable', { password: disablePw, code: disableCode })
                    setDisablePw('')
                    setDisableCode('')
                    await refresh()
                  }, '2段階認証を無効化しました')
                }
              >
                2段階認証を無効化
              </button>
            </div>
          </>
        ) : totpSetup ? (
          <>
            <p className="small">認証アプリ（Google Authenticator など）に次のシークレットを登録してください。</p>
            <label>
              シークレット
              <code className="break">{totpSetup.secret}</code>
            </label>
            <label>
              otpauth URI
              <code className="break">{totpSetup.otpauth_uri}</code>
            </label>
            <label>
              認証コード
              <input autoComplete="one-time-code" value={totpCode} onChange={(e) => setTotpCode(e.target.value)} placeholder="123456" />
            </label>
            <div className="row">
              <button
                className="btn primary"
                disabled={!totpCode}
                onClick={() =>
                  run(async () => {
                    const r = await post('/me/totp/enable', { code: totpCode })
                    setRecoveryCodes(r.recovery_codes ?? null)
                    setTotpSetup(null)
                    setTotpCode('')
                    await refresh()
                  }, '2段階認証を有効化しました')
                }
              >
                有効化
              </button>
              <button className="btn ghost" onClick={() => { setTotpSetup(null); setTotpCode('') }}>キャンセル</button>
            </div>
          </>
        ) : (
          <>
            <p className="small muted">ログイン時にパスワードに加えて認証アプリの6桁コードを求めることで、アカウントを保護します。</p>
            <div>
              <button
                className="btn"
                onClick={() => run(async () => setTotpSetup(await post('/me/totp/setup')), 'セットアップ情報を表示しました')}
              >
                セットアップを開始
              </button>
            </div>
          </>
        )}
      </section>
      )}

      {!noLogin && (
      <section className="panel stack">
        <h2>セッション</h2>
        <p className="muted small">ログイン中の端末・ブラウザの一覧です。不審なセッションは取り消せます。</p>
        <ErrorBox error={sessionsError} onRetry={loadSessions} />
        {sessions === null ? (
          !sessionsError && <Loading />
        ) : (
          sessions.map((s) => (
            <div key={s.id} className="row">
              <span className="grow small">
                {s.is_current && <span className="tag">現在のセッション</span>}{' '}
                ログイン {fmtDateTime(s.created_at)} ・ 最終利用 {s.last_seen_at ? fmtRelative(s.last_seen_at) : '—'}
                <br />
                <span className="muted">{s.user_agent || 'ユーザーエージェント不明'}</span>
              </span>
              {!s.is_current && (
                <button
                  className="btn small ghost danger"
                  onClick={() => run(async () => { await del(`/me/sessions/${s.id}`); loadSessions() }, 'セッションを取り消しました')}
                >
                  取り消す
                </button>
              )}
            </div>
          ))
        )}
        <div>
          <button className="btn" onClick={() => run(async () => { await post('/me/sessions/revoke-others'); loadSessions() }, '他のセッションを取り消しました')}>
            他のセッションをすべて取り消す
          </button>
        </div>
      </section>
      )}

      <section className="panel stack">
        <h2>APIトークン</h2>
        <p className="muted small">
          REST API を外部システムから呼び出すためのトークンです（この組織専用・あなたの権限で動作）。
          <br />
          例: <code>curl -H "Authorization: Bearer gos_..." {location.origin}/api/t/{tid}/apps</code>
        </p>
        {newToken && (
          <div className="ok-box">
            このトークンは一度だけ表示されます。安全な場所に保管してください。
            <br />
            <code className="break">{newToken}</code>
          </div>
        )}
        <ErrorBox error={tokensError} onRetry={loadTokens} />
        {tokens === null ? (
          !tokensError && <Loading />
        ) : (
          tokens.map((t) => (
            <div key={t.id} className="row">
              <b className="grow">{t.name}</b>
              <span className="muted small">作成 {fmtDateTime(t.created_at)} ・ 最終利用 {t.last_used_at ? fmtRelative(t.last_used_at) : 'なし'} ・ 有効期限 {t.expires_at ? fmtDateTime(t.expires_at) : '無期限'} ・ スコープ {t.scope === 'read' ? '読み取り専用' : '読み書き'}</span>
              <button className="btn small ghost danger" onClick={() => run(async () => { await del(`/t/${tid}/tokens/${t.id}`); loadTokens() }, 'トークンを削除しました')}>削除</button>
            </div>
          ))
        )}
        <div className="row">
          <input className="grow" value={tokenName} onChange={(e) => setTokenName(e.target.value)} placeholder="トークン名（例: 基幹システム連携）" maxLength={100} />
          <select value={tokenScope} onChange={(e) => setTokenScope(e.target.value)} aria-label="スコープ">
            <option value="write">読み書き</option>
            <option value="read">読み取り専用</option>
          </select>
          <select value={tokenExpiry} onChange={(e) => setTokenExpiry(e.target.value)} aria-label="有効期限">
            <option value="30">30日</option>
            <option value="90">90日</option>
            <option value="365">365日</option>
            <option value="">無期限</option>
          </select>
          <button
            className="btn"
            disabled={!tokenName.trim()}
            onClick={() =>
              run(async () => {
                const r = await post(`/t/${tid}/tokens`, { name: tokenName, expires_in_days: tokenExpiry === '' ? null : Number(tokenExpiry), scope: tokenScope })
                setNewToken(r.token)
                setTokenName('')
                loadTokens()
              }, 'トークンを作成しました')
            }
          >
            作成
          </button>
        </div>
      </section>

      <section className="panel stack">
        <h2>新しい組織を作成</h2>
        <p className="muted small">別のチームや会社用に、データが完全に分かれた組織を追加できます。</p>
        <div className="row">
          <input className="grow" value={tenantName} onChange={(e) => setTenantName(e.target.value)} placeholder="組織名" maxLength={100} />
          <button
            className="btn"
            disabled={!tenantName.trim()}
            onClick={() =>
              run(async () => {
                const r = await post('/tenants', { name: tenantName })
                await refresh()
                navigate(`/t/${r.id}`)
              }, '組織を作成しました')
            }
          >
            作成
          </button>
        </div>
      </section>

      {!noLogin && (
      <section className="panel stack">
        <div className="danger-zone stack">
          <b>アカウントの削除</b>
          <p className="small">アカウント情報は削除され、所属も解除されます。元に戻せません。唯一のオーナーである組織がある場合は削除できません。</p>
          {!noPw && (
          <label>
            パスワード
            <input type="password" autoComplete="current-password" value={deletePw} onChange={(e) => setDeletePw(e.target.value)} />
          </label>
          )}
          <div>
            <button
              className="btn danger"
              disabled={!noPw && !deletePw}
              onClick={async () => {
                if (!(await confirmDialog({ title: 'アカウントを削除しますか？', message: 'この操作は元に戻せません。', confirmLabel: '削除する', danger: true }))) return
                await run(async () => {
                  await del('/me', { password: deletePw })
                  setMe(null)
                  navigate('/login')
                }, 'アカウントを削除しました')
              }}
            >
              アカウントを削除
            </button>
          </div>
        </div>
      </section>
      )}
    </div>
  )
}

export function NotFound() {
  return (
    <div className="page">
      <ErrorBox error="ページが見つかりません" />
      <a href="#/">ホームへ</a>
    </div>
  )
}

export { Loading }

function NotificationPrefs() {
  const { tid } = useTenant()
  const [p, setP] = useState<Record<string, boolean> | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [saved, setSaved] = useState(false)
  const load = useCallback(() => {
    setError(null)
    get(`/t/${tid}/notification-settings`)
      .then(setP)
      .catch((e) => setError(errorMessage(e)))
  }, [tid])
  useEffect(load, [load])
  if (error && !p)
    return (
      <section className="panel stack">
        <h2>メール通知</h2>
        <ErrorBox error={error} onRetry={load} />
      </section>
    )
  if (!p) return null
  const items: [string, string][] = [
    ['email_assigned', '自分が作業者になったとき'],
    ['email_mention', 'コメントでメンションされたとき'],
    ['email_comment', '自分のレコードにコメントがあったとき'],
    ['email_status', '自分のレコードの処理が完了したとき'],
  ]
  const save = async (next: Record<string, boolean>) => {
    setP(next)
    setSaved(false)
    const { mail_enabled: _m, ...body } = next
    await put(`/t/${tid}/notification-settings`, body)
    setSaved(true)
    toast.success('通知設定を保存しました')
  }
  return (
    <section className="panel stack">
      <h2>メール通知</h2>
      {!p.mail_enabled && <p className="muted small">このサーバーではメール送信が設定されていません（アプリ内通知のみ届きます）。</p>}
      {items.map(([k, l]) => (
        <label key={k} className="check">
          <input type="checkbox" checked={!!p[k]} disabled={!p.mail_enabled} onChange={(e) => save({ ...p, [k]: e.target.checked })} /> {l}
        </label>
      ))}
      {saved && <span className="ok-text">保存しました</span>}
    </section>
  )
}
