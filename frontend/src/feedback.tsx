// トースト通知と確認ダイアログ（window.alert / confirm を使わない）
import { useEffect, useId, useRef, useState, type ReactNode } from 'react'
import { Icon } from './components/icons'
import { useDialogFocus } from './components/ui'

type ToastKind = 'success' | 'error' | 'info'
interface Toast {
  id: number
  kind: ToastKind
  message: string
}

let toasts: Toast[] = []
let nextId = 1
const listeners = new Set<() => void>()
const emit = () => listeners.forEach((l) => l())

function push(kind: ToastKind, message: string, ms = kind === 'error' ? 7000 : 3500) {
  const id = nextId++
  toasts = [...toasts, { id, kind, message }].slice(-4)
  emit()
  setTimeout(() => dismiss(id), ms)
}
function dismiss(id: number) {
  toasts = toasts.filter((t) => t.id !== id)
  emit()
}

export const toast = {
  success: (m: string) => push('success', m),
  error: (m: string) => push('error', m),
  info: (m: string) => push('info', m),
}

export function ToastHost() {
  const [, set] = useState(0)
  useEffect(() => {
    const l = () => set((n) => n + 1)
    listeners.add(l)
    return () => {
      listeners.delete(l)
    }
  }, [])
  return (
    <div className="toast-host" role="status" aria-live="polite">
      {toasts.map((t) => (
        <div key={t.id} className={'toast ' + t.kind}>
          <Icon name={t.kind === 'success' ? 'check' : t.kind === 'error' ? 'x' : 'bell'} size={16} />
          <span className="toast-msg">{t.message}</span>
          <button className="icon-btn" onClick={() => dismiss(t.id)} aria-label="閉じる">
            <Icon name="x" size={14} />
          </button>
        </div>
      ))}
    </div>
  )
}

// ---------- 確認ダイアログ ----------

interface ConfirmOpts {
  title: string
  message?: ReactNode
  confirmLabel?: string
  danger?: boolean
}
interface Pending extends ConfirmOpts {
  resolve: (ok: boolean) => void
}
let pending: Pending | null = null
const cListeners = new Set<() => void>()

/** await confirmDialog({...}) で true/false を返す */
export function confirmDialog(o: ConfirmOpts): Promise<boolean> {
  return new Promise((resolve) => {
    pending?.resolve(false)
    pending = { ...o, resolve }
    cListeners.forEach((l) => l())
  })
}

export function ConfirmHost() {
  const [, set] = useState(0)
  const titleId = useId()
  const dialogRef = useRef<HTMLDivElement>(null)
  const cancelBtn = useRef<HTMLButtonElement>(null)
  const btn = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    const l = () => set((n) => n + 1)
    cListeners.add(l)
    return () => {
      cListeners.delete(l)
    }
  }, [])
  const close = (ok: boolean) => {
    const p = pending
    pending = null
    p?.resolve(ok)
    set((n) => n + 1)
  }
  // 破壊的操作ではキャンセル側へ初期フォーカスを置く（Enter の誤爆防止）
  useDialogFocus(dialogRef, () => close(false), () => (pending?.danger ? cancelBtn.current : btn.current), pending !== null)
  if (!pending) return null
  const p = pending
  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && close(false)}>
      <div ref={dialogRef} tabIndex={-1} className="modal confirm" role="dialog" aria-modal="true" aria-labelledby={titleId}>
        <div className="modal-body">
          <div className="confirm-head">
            <span className={'confirm-icon' + (p.danger ? ' danger' : '')}>
              <Icon name={p.danger ? 'trash' : 'bell'} size={20} />
            </span>
            <div>
              <h3 id={titleId}>{p.title}</h3>
              {p.message && <div className="muted">{p.message}</div>}
            </div>
          </div>
        </div>
        <div className="modal-foot">
          <button ref={cancelBtn} className="btn ghost" onClick={() => close(false)}>キャンセル</button>
          <button ref={btn} className={'btn ' + (p.danger ? 'danger solid' : 'primary')} onClick={() => close(true)}>
            {p.confirmLabel ?? 'OK'}
          </button>
        </div>
      </div>
    </div>
  )
}
