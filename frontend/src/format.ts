import type { Field } from './types'

export function fmtDateTime(s: string | null | undefined): string {
  if (!s) return ''
  const d = new Date(s)
  if (Number.isNaN(d.getTime())) return s
  const p = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`
}

export function fmtRelative(s: string): string {
  const d = new Date(s).getTime()
  const diff = (Date.now() - d) / 1000
  if (diff < 60) return 'たった今'
  if (diff < 3600) return `${Math.floor(diff / 60)}分前`
  if (diff < 86400) return `${Math.floor(diff / 3600)}時間前`
  if (diff < 86400 * 7) return `${Math.floor(diff / 86400)}日前`
  return fmtDateTime(s)
}

export function fmtNumber(v: unknown, f?: Field): string {
  if (v === null || v === undefined || v === '') return ''
  const n = typeof v === 'number' ? v : Number(v)
  if (Number.isNaN(n)) return String(v)
  const s = n.toLocaleString('ja-JP', { maximumFractionDigits: f?.decimals ?? 10 })
  return f?.unit ? `${s} ${f.unit}` : s
}

export function fmtSize(n: number): string {
  if (n < 1024) return `${n} B`
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`
  return `${(n / 1024 / 1024).toFixed(1)} MB`
}

export const FIELD_TYPE_LABELS: Record<string, string> = {
  text: '文字列（1行）',
  textarea: '文字列（複数行）',
  number: '数値',
  date: '日付',
  datetime: '日時',
  radio: 'ラジオボタン',
  checkbox: 'チェックボックス',
  dropdown: 'ドロップダウン',
  user: 'ユーザー選択',
  file: '添付ファイル',
  lookup: 'ルックアップ',
  calc: '計算',
  section: 'グループ見出し',
  table: 'テーブル（明細）',
  link: 'リンク（URL）',
  email: 'メールアドレス',
  phone: '電話番号',
  autonumber: '自動採番',
  related: '関連レコード一覧',
}

export const FIELD_TYPE_ICONS: Record<string, string> = {
  text: 'Aa',
  textarea: '¶',
  number: '12',
  date: '📅',
  datetime: '🕒',
  radio: '◉',
  checkbox: '☑',
  dropdown: '▾',
  user: '👤',
  file: '📎',
  lookup: '🔗',
  calc: 'ƒx',
  section: '§',
  table: '▦',
  link: '🌐',
  email: '✉',
  phone: '☎',
  autonumber: '#',
  related: '📇',
}

export const SYSTEM_FIELDS = [
  { code: '$id', label: 'レコード番号', kind: 'num' },
  { code: '$status', label: 'ステータス', kind: 'str' },
  { code: '$assignee', label: '作業者', kind: 'user' },
  { code: '$created_by', label: '作成者', kind: 'user1' },
  { code: '$created_at', label: '作成日時', kind: 'date' },
  { code: '$updated_by', label: '更新者', kind: 'user1' },
  { code: '$updated_at', label: '更新日時', kind: 'date' },
] as const

export function recordTitle(fields: Field[], titleField: string | null | undefined, values: Record<string, any>, id: number) {
  const f =
    fields.find((x) => x.code === titleField) ??
    fields.find((x) => x.type === 'text' || x.type === 'lookup')
  const v = f ? values[f.code] : ''
  return v ? String(v) : `レコード #${id}`
}

/** ステータスの色分け: 最初=下書き（灰）、差し戻し系=赤、最後=完了（緑）、それ以外=進行中（橙） */
export function statusTone(statuses: { name: string }[], name: string): string {
  if (/差し?戻|却下|否認|不可|NG|中止/.test(name)) return 'status tone-bad'
  const i = statuses.findIndex((s) => s.name === name)
  if (i === statuses.length - 1 && i > 0) return 'status tone-done'
  if (i === 0) return 'status tone-draft'
  return 'status tone-wip'
}
