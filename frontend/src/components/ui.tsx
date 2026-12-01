import { useEffect, type ReactNode } from 'react'
import { useTenant } from '../session'
import { Icon } from './icons'

export function Modal({ title, onClose, children, footer, wide }: { title: string; onClose: () => void; children: ReactNode; footer?: ReactNode; wide?: boolean }) {
  useEffect(() => {
    const on = (e: KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', on)
    return () => window.removeEventListener('keydown', on)
  }, [onClose])
  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className={'modal' + (wide ? ' wide' : '')} role="dialog" aria-label={title}>
        <div className="modal-head">
          <h3>{title}</h3>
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

export function ErrorBox({ error }: { error: string | null }) {
  if (!error) return null
  return <div className="error-box">{error}</div>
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
