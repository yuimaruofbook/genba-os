// テンプレート定義の型と、定義を短く書くための部品
import type { AppSettings, Condition, Field, StatusDef, ActionDef, Values, ViewDef } from '../types'

export interface TemplateView {
  name: string
  kind: ViewDef['kind']
  config: Partial<ViewDef['config']> & { columns: string[]; filters: Condition[] }
}

export interface TemplateAutomation {
  name: string
  description?: string
  enabled: boolean
  trigger: Record<string, unknown> & { type: string }
  conditions?: Condition[]
  steps: { type: string; name: string; config: Record<string, unknown> }[]
}

/** サンプルデータ1件: 登録後に順に実行するプロセスのアクション */
export interface TemplateSample {
  values: Values
  actions?: (string | { id: string; comment: string })[]
}

export const CATEGORIES = ['おすすめ', '総務・バックオフィス', '経理・財務', '給与・社会保険', '法務・コンプライアンス', '営業・顧客', 'サポート・CS', '建設・現場', '製造・品質', '人事・労務', '店舗・サービス'] as const
export type Category = (typeof CATEGORIES)[number]

export interface Template {
  key: string
  name: string
  icon: string
  description: string
  /** テンプレート一覧の分類（おすすめは自動で集める） */
  category?: Exclude<Category, 'おすすめ'>
  /** 「おすすめ」にも表示する */
  featured?: boolean
  fields: Field[]
  settings?: Partial<AppSettings>
  /** カードに表示する特長 */
  highlights?: string[]
  /** 作成時に一緒に作るビュー（共有） */
  views?: TemplateView[]
  /** 作成時に一緒に作る自動化 */
  automations?: TemplateAutomation[]
  /** サンプルデータ（me = 作成者のユーザーID） */
  samples?: (me: string) => TemplateSample[]
}

// ---------------------------------------------------------------- 日付

const pad = (n: number) => String(n).padStart(2, '0')
/** 今日から n 日後（負なら前）の YYYY-MM-DD */
export function day(n = 0): string {
  const t = new Date()
  const d = new Date(t.getFullYear(), t.getMonth(), t.getDate() + n)
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`
}
/** 今日から n 日後の HH:MM の日時 */
export function at(n: number, hhmm = '10:00'): string {
  return `${day(n)}T${hhmm}`
}
/** 今日から遡って n 番目の平日（1 = 直近の平日） */
export function bizDay(n: number): string {
  const t = new Date()
  let k = 0
  for (let back = 1; back < 400; back++) {
    const d = new Date(t.getFullYear(), t.getMonth(), t.getDate() - back)
    if (d.getDay() === 0 || d.getDay() === 6) continue
    if (++k === n) return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`
  }
  return day(-n)
}

// ---------------------------------------------------------------- フィールド

type Opt = Partial<Field>
export const f = {
  sec: (code: string, label: string): Field => ({ code, label, type: 'section' }),
  text: (code: string, label: string, o: Opt = {}): Field => ({ code, label, type: 'text', ...o }),
  area: (code: string, label: string, o: Opt = {}): Field => ({ code, label, type: 'textarea', ...o }),
  num: (code: string, label: string, o: Opt = {}): Field => ({ code, label, type: 'number', ...o }),
  yen: (code: string, label: string, o: Opt = {}): Field => ({ code, label, type: 'number', unit: '円', decimals: 0, ...o }),
  date: (code: string, label: string, o: Opt = {}): Field => ({ code, label, type: 'date', ...o }),
  dt: (code: string, label: string, o: Opt = {}): Field => ({ code, label, type: 'datetime', ...o }),
  drop: (code: string, label: string, options: string[], o: Opt = {}): Field => ({ code, label, type: 'dropdown', options, ...o }),
  radio: (code: string, label: string, options: string[], o: Opt = {}): Field => ({ code, label, type: 'radio', options, ...o }),
  check: (code: string, label: string, options: string[], o: Opt = {}): Field => ({ code, label, type: 'checkbox', options, ...o }),
  user: (code: string, label: string, o: Opt = {}): Field => ({ code, label, type: 'user', ...o }),
  file: (code: string, label: string, o: Opt = {}): Field => ({ code, label, type: 'file', ...o }),
  calc: (code: string, label: string, expression: string, o: Opt = {}): Field => ({ code, label, type: 'calc', expression, ...o }),
  table: (code: string, label: string, fields: Field[], o: Opt = {}): Field => ({ code, label, type: 'table', fields, ...o }),
}
export const half: Opt = { width: 'half' }
export const req: Opt = { required: true }
export const reqHalf: Opt = { required: true, width: 'half' }

// ---------------------------------------------------------------- プロセス管理

export const everyone = [{ type: 'everyone' as const, view: true, add: true, edit: true, delete: true, manage: false }]

/**
 * 申請 → 承認（差し戻しは理由必須）→ 完了 の標準フロー。
 * approver: 承認者を入れるユーザー項目のコード
 */
export function approvalFlow(o: {
  approver: string
  draft?: string
  waiting?: string
  done?: string
  submit?: string
  approve?: string
  /** 承認後に処理担当へ回す中間ステータス（例: 経理処理待ち） */
  after?: { name: string; assigneeField?: string; action: string }
}): AppSettings['workflow'] {
  const draft = o.draft ?? '下書き'
  const waiting = o.waiting ?? '承認待ち'
  const done = o.done ?? '承認済み'
  const statuses: StatusDef[] = [
    { name: draft, assignee: { type: 'creator' } },
    { name: waiting, assignee: { type: 'field', value: o.approver } },
    { name: '差し戻し', assignee: { type: 'creator' } },
  ]
  const actions: ActionDef[] = [
    { id: 'submit', name: o.submit ?? '申請する', from: draft, to: waiting, executor: 'assignee' },
    { id: 'reject', name: '差し戻す', from: waiting, to: '差し戻し', executor: 'assignee', comment: 'required' },
    { id: 'resubmit', name: '再申請する', from: '差し戻し', to: waiting, executor: 'assignee' },
  ]
  if (o.after) {
    statuses.push({ name: o.after.name, assignee: o.after.assigneeField ? { type: 'field', value: o.after.assigneeField } : { type: 'none' } })
    actions.splice(1, 0, { id: 'approve', name: o.approve ?? '承認する', from: waiting, to: o.after.name, executor: 'assignee', comment: 'optional' })
    actions.push({ id: 'finish', name: o.after.action, from: o.after.name, to: done, executor: o.after.assigneeField ? 'assignee' : 'anyone' })
  } else {
    actions.splice(1, 0, { id: 'approve', name: o.approve ?? '承認する', from: waiting, to: done, executor: 'assignee', comment: 'optional' })
  }
  statuses.push({ name: done, assignee: { type: 'none' } })
  return { enabled: true, statuses, actions }
}

/**
 * 段階を順に進めるだけのフロー（受付 → 対応中 → 完了 など）。
 * steps: [ステータス名, 進めるボタン名, 担当者のユーザー項目コード?]
 * 最後の段階から最初の作業段階へ「再開」できる。
 */
export function stageFlow(steps: [string, string, string?][], reopen = true): AppSettings['workflow'] {
  const statuses: StatusDef[] = steps.map(([name, , fld]) => ({ name, assignee: fld ? { type: 'field', value: fld } : { type: 'none' } }))
  const actions: ActionDef[] = []
  for (let i = 0; i < steps.length - 1; i++)
    actions.push({ id: `next${i + 1}`, name: steps[i][1], from: steps[i][0], to: steps[i + 1][0], executor: steps[i][2] ? 'assignee' : 'anyone' })
  if (reopen && steps.length > 2) actions.push({ id: 'reopen', name: '再開する', from: steps[steps.length - 1][0], to: steps[1][0], executor: 'anyone', comment: 'optional' })
  return { enabled: true, statuses, actions }
}

/** 自由な形のフロー用: ステータス（who = 'creator' / ユーザー項目コード / 省略で担当者なし） */
export const st = (name: string, who?: string): StatusDef => ({
  name,
  assignee: who === 'creator' ? { type: 'creator' } : who ? { type: 'field', value: who } : { type: 'none' },
})
/** 自由な形のフロー用: アクション（既定は担当者が実行） */
export const act = (id: string, name: string, from: string, to: string, o: Partial<ActionDef> = {}): ActionDef => ({ id, name, from, to, executor: 'assignee', ...o })
export const flow = (statuses: StatusDef[], actions: ActionDef[]): AppSettings['workflow'] => ({ enabled: true, statuses, actions })
/** 既存フローの特定アクションに実行条件を付ける */
export function withCondition(wf: AppSettings['workflow'], actionId: string, condition: Condition): AppSettings['workflow'] {
  return { ...wf, actions: wf.actions.map((a) => (a.id === actionId ? { ...a, condition } : a)) }
}

// ---------------------------------------------------------------- ビュー

type Sort = { field: string; dir: 'asc' | 'desc' }
export const v = {
  list: (name: string, columns: string[], filters: Condition[] = [], sort?: Sort): TemplateView => ({ name, kind: 'list', config: { columns, filters, ...(sort ? { sort } : {}) } }),
  card: (name: string, card_fields: string[], filters: Condition[] = [], sort?: Sort): TemplateView => ({ name, kind: 'card', config: { columns: [], filters, card_fields, ...(sort ? { sort } : {}) } }),
  board: (name: string, group_field: string, card_fields: string[], filters: Condition[] = []): TemplateView => ({ name, kind: 'kanban', config: { columns: [], filters, group_field, card_fields } }),
  cal: (name: string, date_field: string, filters: Condition[] = []): TemplateView => ({ name, kind: 'calendar', config: { columns: [], filters, date_field } }),
}
export const mine = (field = '$created_by'): Condition => ({ field, op: 'eq', value: '$me' })
export const myTasks: Condition = { field: '$assignee', op: 'eq', value: '$me' }
export const isStatus = (s: string): Condition => ({ field: '$status', op: 'eq', value: s })
export const notStatus = (s: string): Condition => ({ field: '$status', op: 'ne', value: s })
export const eq = (field: string, value: unknown): Condition => ({ field, op: 'eq', value })
export const ne = (field: string, value: unknown): Condition => ({ field, op: 'ne', value })
export const cmp = (field: string, op: 'gt' | 'gte' | 'lt' | 'lte' | 'contains' | 'in' | 'empty' | 'not_empty', value: unknown = ''): Condition => ({ field, op, value })

// ---------------------------------------------------------------- 自動化

const WEEKDAYS = [1, 2, 3, 4, 5]
export const auto = {
  /** ステータスが to になったら通知 */
  notifyOnStatus: (name: string, to: string, notifyTo: string[], title: string, body = ''): TemplateAutomation => ({
    name,
    enabled: true,
    trigger: { type: 'record.status', to_status: to },
    steps: [{ type: 'notify', name: '通知', config: { to: notifyTo, title, body } }],
  }),
  /** ステータスが to になったら項目に今日/現在日時を記録 */
  stampOnStatus: (name: string, to: string, field: string, value = '{{today}}'): TemplateAutomation => ({
    name,
    enabled: true,
    trigger: { type: 'record.status', to_status: to },
    steps: [{ type: 'update_record', name: '記録する', config: { values: { [field]: value } } }],
  }),
  /** 登録されたら通知 */
  notifyOnCreate: (name: string, notifyTo: string[], title: string, body = ''): TemplateAutomation => ({
    name,
    enabled: true,
    trigger: { type: 'record.created' },
    steps: [{ type: 'notify', name: '通知', config: { to: notifyTo, title, body } }],
  }),
  /** 登録時、条件に合うときだけ通知 */
  alertOnCreate: (name: string, filter: Condition[], notifyTo: string[], title: string, body = ''): TemplateAutomation => ({
    name,
    enabled: true,
    trigger: { type: 'record.created' },
    steps: [
      { type: 'filter', name: '条件に合うときだけ', config: { conditions: filter } },
      { type: 'notify', name: '通知', config: { to: notifyTo, title, body } },
    ],
  }),
  /** 平日（または指定曜日）の決まった時刻に、条件に合う件数を数えて通知 */
  dailyCount: (name: string, hhmm: string, filters: Condition[], notifyTo: string[], title: string, body = '', days = WEEKDAYS): TemplateAutomation => ({
    name,
    enabled: true,
    trigger: { type: 'schedule', at: hhmm, days },
    steps: [
      { type: 'count_records', name: '件数を数える', config: { filters } },
      { type: 'notify', name: '通知', config: { to: notifyTo, title, body } },
    ],
  }),
  /** 決まった時刻にリマインド */
  remind: (name: string, hhmm: string, notifyTo: string[], title: string, body = '', days = WEEKDAYS): TemplateAutomation => ({
    name,
    enabled: true,
    trigger: { type: 'schedule', at: hhmm, days },
    steps: [{ type: 'notify', name: '通知', config: { to: notifyTo, title, body } }],
  }),
  /** 登録されたら受付コメント */
  ackComment: (name: string, body: string): TemplateAutomation => ({
    name,
    enabled: true,
    trigger: { type: 'record.created' },
    steps: [{ type: 'add_comment', name: 'コメント', config: { body } }],
  }),
}

/** samples 内でユーザー項目に入れる値 */
export const u = (me: string) => [me]
/** 配列から i 番目を巡回で取る */
export const pick = <T,>(a: T[], i: number): T => a[i % a.length]
