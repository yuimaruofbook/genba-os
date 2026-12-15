import { Component, useEffect, useId, useRef, type ErrorInfo, type ReactNode, type RefObject } from 'react'
import { useTenant } from '../session'
import { Icon } from './icons'

const FOCUSABLE = 'a[href], button:not([disabled]), input:not([disabled]), textarea:not([disabled]), select:not([disabled]), [contenteditable="true"], [tabindex]:not([tabindex="-1"])'

function focusablesIn(root: HTMLElement): HTMLElement[] {
  return Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE)).filter((el) => el.getClientRects().length > 0)
}

/** 開いているダイアログの積み上げ（末尾が最前面。Escape / Tab は最前面だけが処理する） */
const dialogStack: symbol[] = []

/** ダイアログ用: 開いたら中へフォーカス移動、Tab を中へ閉じ込め、Escape で閉じ、閉じたら元の要素へ戻す */
export function useDialogFocus(containerRef: RefObject<HTMLElement | null>, onClose: () => void, initialFocus?: () => HTMLElement | null, enabled = true) {
  const closeRef = useRef(onClose)
  closeRef.current = onClose
  useEffect(() => {
    if (!enabled) return
    const node = containerRef.current
    if (!node) return
    const entry = Symbol('dialog')
    dialogStack.push(entry)
    const prev = document.activeElement instanceof HTMLElement && document.activeElement !== document.body ? document.activeElement : null
    const alreadyInside = document.activeElement instanceof HTMLElement && node.contains(document.activeElement)
    const target =
      initialFocus?.() ??
      (alreadyInside
        ? (document.activeElement as HTMLElement)
        : node.querySelector<HTMLElement>('.modal-body input:not([disabled]), .modal-body textarea:not([disabled]), .modal-body select:not([disabled])') ??
          focusablesIn(node.querySelector<HTMLElement>('.modal-body') ?? node)[0] ??
          focusablesIn(node)[0] ??
          node)
    target.focus()
    const onKey = (e: KeyboardEvent) => {
      if (dialogStack[dialogStack.length - 1] !== entry) return
      if (e.key === 'Escape') {
        closeRef.current()
        return
      }
      if (e.key !== 'Tab') return
      const list = focusablesIn(node)
      if (!list.length) {
        e.preventDefault()
        node.focus()
        return
      }
      const active = document.activeElement
      if (e.shiftKey && (active === list[0] || !node.contains(active))) {
        e.preventDefault()
        list[list.length - 1].focus()
      } else if (!e.shiftKey && (active === list[list.length - 1] || !node.contains(active))) {
        e.preventDefault()
        list[0].focus()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => {
      window.removeEventListener('keydown', onKey)
      const i = dialogStack.indexOf(entry)
      if (i >= 0) dialogStack.splice(i, 1)
      prev?.focus()
    }
    // 開いた時だけ動く（onClose の同一性の変化で再実行しない）
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [enabled])
}

export function Modal({ title, onClose, children, footer, wide }: { title: string; onClose: () => void; children: ReactNode; footer?: ReactNode; wide?: boolean }) {
  const titleId = useId()
  const dialogRef = useRef<HTMLDivElement>(null)
  useDialogFocus(dialogRef, onClose)
  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div ref={dialogRef} tabIndex={-1} className={'modal' + (wide ? ' wide' : '')} role="dialog" aria-modal="true" aria-labelledby={titleId}>
        <div className="modal-head">
          <h3 id={titleId}>{title}</h3>
          <button className="icon-btn" onClick={onClose} aria-label="閉じる">
            <Icon name="x" />
          </button>
        </div>
        <div className="modal-body">{children}</div>
        {footer && <div className="modal-foot">{footer}</div>}
      </div>
    </div>
  )
}

export function ErrorBox({ error, onRetry }: { error: string | null; onRetry?: () => void }) {
  if (!error) return null
  return (
    <div className="error-box" role="alert">
      {error}
      {onRetry && (
        <button className="btn small" onClick={onRetry}>
          再試行
        </button>
      )}
    </div>
  )
}

const CHUNK_ERROR_PATTERNS = ['Failed to fetch dynamically imported module', 'Importing a module script failed', 'error loading dynamically imported module']
const CHUNK_RELOAD_KEY = 'genba.chunk-reload'

/** 描画中の例外で画面全体が落ちないようにする。古いチャンクの読み込み失敗は一度だけ自動リロードする */
export class ErrorBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false }

  static getDerivedStateFromError() {
    return { failed: true }
  }

  componentDidCatch(error: Error, _info: ErrorInfo) {
    const message = error?.message ?? String(error)
    if (!CHUNK_ERROR_PATTERNS.some((p) => message.includes(p))) return
    try {
      // ループ防止: 1セッションで1回だけ自動リロードし、直らなければ下のフォールバックを表示する
      if (!sessionStorage.getItem(CHUNK_RELOAD_KEY)) {
        sessionStorage.setItem(CHUNK_RELOAD_KEY, '1')
        location.reload()
      }
    } catch {
      /* sessionStorage が使えない場合はフォールバックの再読み込みボタンに委ねる */
    }
  }

  render() {
    if (!this.state.failed) return this.props.children
    return (
      <div className="page narrow">
        <div className="error-box" role="alert">
          画面の表示中にエラーが発生しました
          <button className="btn small" onClick={() => location.reload()}>
            再読み込み
          </button>
        </div>
      </div>
    )
  }
}

export function Loading() {
  return (
    <div className="loading" role="status" aria-label="読み込み中">
      <span className="spinner" />
    </div>
  )
}

export function Skeleton({ height = 16, width }: { height?: number; width?: number | string }) {
  return <div className="skeleton" style={{ height, width }} />
}

/** 一覧読み込み中の行プレースホルダー */
export function SkeletonRows({ rows = 6 }: { rows?: number }) {
  return (
    <div className="skeleton-rows" aria-hidden>
      {Array.from({ length: rows }, (_, i) => (
        <Skeleton key={i} height={38} />
      ))}
    </div>
  )
}

export function Tabs<T extends string>({ tabs, value, onChange }: { tabs: [T, string][]; value: T; onChange: (t: T) => void }) {
  return (
    <div className="tabs" role="tablist">
      {tabs.map(([k, label]) => (
        <button key={k} role="tab" aria-selected={value === k} className={value === k ? 'active' : ''} onClick={() => onChange(k)}>
          {label}
        </button>
      ))}
    </div>
  )
}

export function Avatar({ id, size = 24 }: { id: string; size?: number }) {
  const { userName } = useTenant()
  const name = userName(id)
  let h = 0
  for (const c of id) h = (h * 31 + c.charCodeAt(0)) % 360
  return (
    <span className="avatar" title={name} style={{ width: size, height: size, fontSize: size * 0.45, background: `hsl(${h} 55% 50%)` }}>
      {name.slice(0, 1)}
    </span>
  )
}

export function UserChip({ id }: { id: string }) {
  const { userName } = useTenant()
  return (
    <span className="user-chip">
      <Avatar id={id} size={18} />
      {userName(id)}
    </span>
  )
}

/** 複数ユーザー選択 */
export function UserPicker({ value, onChange, placeholder }: { value: string[]; onChange: (v: string[]) => void; placeholder?: string }) {
  const { members } = useTenant()
  const rest = members.filter((m) => !value.includes(m.id))
  return (
    <div className="user-picker">
      {value.map((id) => (
        <span key={id} className="user-chip removable">
          <Avatar id={id} size={18} />
          {members.find((m) => m.id === id)?.name ?? id}
          <button type="button" onClick={() => onChange(value.filter((x) => x !== id))} aria-label="削除">✕</button>
        </span>
      ))}
      {rest.length > 0 && (
        <select
          value=""
          onChange={(e) => e.target.value && onChange([...value, e.target.value])}
          aria-label={placeholder ?? 'ユーザーを追加'}
        >
          <option value="">{placeholder ?? '＋ ユーザーを追加'}</option>
          {rest.map((m) => (
            <option key={m.id} value={m.id}>
              {m.name}{m.email.endsWith(".invalid") ? "" : `（${m.email}）`}
            </option>
          ))}
        </select>
      )}
    </div>
  )
}

export function Empty({ children, icon = 'inbox' }: { children: ReactNode; icon?: string }) {
  return (
    <div className="empty">
      <span className="empty-icon">
        <Icon name={icon} size={28} />
      </span>
      <div>{children}</div>
    </div>
  )
}
