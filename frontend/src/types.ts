export type FieldType =
  | 'text' | 'textarea' | 'number' | 'date' | 'datetime'
  | 'radio' | 'checkbox' | 'dropdown' | 'user' | 'file'
  | 'lookup' | 'calc' | 'section' | 'table'

export interface LookupCfg {
  app_id: number
  key_field: string
  copies: { from: string; to: string }[]
}

export interface Field {
  code: string
  label: string
  type: FieldType
  required?: boolean
  unique?: boolean
  options?: string[]
  default?: unknown
  expression?: string
  lookup?: LookupCfg
  width?: 'full' | 'half'
  help?: string
  decimals?: number
  unit?: string
  /** テーブル（明細）の列 */
  fields?: Field[]
}

export interface PermEntry {
  type: 'everyone' | 'group' | 'user'
  id?: string | null
  view: boolean
  add: boolean
  edit: boolean
  delete: boolean
  manage: boolean
}

export interface Condition {
  field: string
  op: string
  value: unknown
}

export interface StatusDef {
  name: string
  assignee: { type: string; value?: string | null }
}

export interface ActionDef {
  id: string
  name: string
  from: string
  to: string
  condition?: Condition | null
  executor: string
}

export interface Workflow {
  enabled: boolean
  statuses: StatusDef[]
  actions: ActionDef[]
}

export interface AppSettings {
  permissions: PermEntry[]
  record_access: 'all' | 'creator' | 'creator_group'
  workflow: Workflow
  title_field?: string | null
  webhooks?: Webhook[]
}

export interface Webhook {
  id: string
  url: string
  events: string[]
  enabled: boolean
  secret?: string
}

export interface Perms {
  view: boolean
  add: boolean
  edit: boolean
  delete: boolean
  manage: boolean
}

export interface AppDef {
  id: number
  name: string
  description: string
  icon: string
  fields: Field[]
  settings: AppSettings
  published: boolean
  created_by: string
  created_at: string
  updated_at: string
  revision: number
  perms: Perms
}

export interface AppSummary {
  id: number
  name: string
  description: string
  icon: string
  published: boolean
  updated_at: string
  perms: Perms
  field_count: number
}

export type Values = Record<string, any>

export interface RecordData {
  id: number
  app_id: number
  values: Values
  status: string | null
  assignees: string[]
  created_by: string
  updated_by: string
  created_at: string
  updated_at: string
  revision: number
}

export interface RecordDetail {
  record: RecordData
  actions: { id: string; name: string; to: string }[]
  perms: Perms
}

export interface Member {
  id: string
  name: string
  email: string
  role: 'owner' | 'admin' | 'member'
}

export interface Group {
  id: string
  name: string
  members: string[]
}

export interface ViewConfig {
  columns: string[]
  filters: Condition[]
  sort?: { field: string; dir: string } | null
  card_fields?: string[]
  group_field?: string | null
  date_field?: string | null
}

export interface ViewDef {
  id: number
  name: string
  kind: 'list' | 'card' | 'kanban' | 'calendar'
  config: ViewConfig
  shared: boolean
  owner_id: string
}

export interface TenantRef {
  id: string
  name: string
  role: 'owner' | 'admin' | 'member'
}

export interface Me {
  user: { id: string; email: string; name: string; created_at: string }
  tenants: TenantRef[]
  csrf?: string
  /** none: ログインなし（ローカル利用） / password: メール＋パスワード */
  auth_mode?: 'none' | 'password'
}

export interface FileRef {
  id: string
  name: string
  size: number
  mime?: string
}
