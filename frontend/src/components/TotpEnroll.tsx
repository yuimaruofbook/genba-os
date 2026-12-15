import { useState } from 'react'
import { errorMessage, post } from '../api'
import { ErrorBox } from './ui'

interface Enrollment {
  secret: string
  otpauth_uri: string
  qr: { size: number; path: string }
}

/** 2段階認証の設定: QR コードの読み取り → コードの確認 → リカバリコードの表示 */
export function TotpEnroll({ onDone }: { onDone: () => void }) {
  const [enrollment, setEnrollment] = useState<Enrollment | null>(null)
  const [code, setCode] = useState('')
  const [recovery, setRecovery] = useState<string[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const run = async (fn: () => Promise<void>) => {
    setBusy(true)
    setError(null)
    try {
      await fn()
    } catch (e) {
      setError(errorMessage(e))
    } finally {
      setBusy(false)
    }
  }

  if (recovery) {
    return (
      <div className="ok-box stack tight">
        <b>2段階認証を有効にしました</b>
        <span className="small">スマートフォンをなくしたときに使うリカバリコードです。この画面でだけ表示されます。安全な場所に保管してください。</span>
        {recovery.map((c) => <code key={c} className="break">{c}</code>)}
        <div>
          <button className="btn primary" onClick={onDone}>保管しました</button>
        </div>
      </div>
    )
  }
  if (!enrollment) {
    return (
      <div className="stack">
        <ErrorBox error={error} />
        <p className="small muted">ログイン時に、パスワードに加えて認証アプリの6桁コードを求めることで、アカウントを保護します。</p>
        <div>
          <button className="btn" disabled={busy} onClick={() => run(async () => setEnrollment(await post('/me/totp/setup')))}>2段階認証を設定する</button>
        </div>
      </div>
    )
  }
  return (
    <form
      className="stack"
      onSubmit={(e) => {
        e.preventDefault()
        run(async () => setRecovery((await post('/me/totp/enable', { code })).recovery_codes))
      }}
    >
      <ErrorBox error={error} />
      <p className="small">認証アプリ（Google Authenticator など）で QR コードを読み取り、表示された6桁のコードを入力してください。</p>
      <svg role="img" aria-label="2段階認証の QR コード" width="200" height="200" viewBox={`-4 -4 ${enrollment.qr.size + 8} ${enrollment.qr.size + 8}`} shapeRendering="crispEdges" style={{ background: '#fff', borderRadius: 8 }}>
        <path d={enrollment.qr.path} fill="#000" />
      </svg>
      <details className="small">
        <summary>QR コードを読み取れない場合</summary>
        認証アプリに次のキーを入力してください。
        <br />
        <code className="break">{enrollment.secret}</code>
      </details>
      <label>
        認証コード
        <input inputMode="numeric" autoComplete="one-time-code" value={code} onChange={(e) => setCode(e.target.value)} required placeholder="123456" />
      </label>
      <div className="row">
        <button className="btn primary" disabled={busy || !code}>有効にする</button>
        <button type="button" className="btn ghost" onClick={() => setEnrollment(null)}>キャンセル</button>
      </div>
    </form>
  )
}
