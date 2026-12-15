export type FieldType =
  | 'text' | 'textarea' | 'number' | 'date' | 'datetime'
  | 'radio' | 'checkbox' | 'dropdown' | 'user' | 'file'
  | 'lookup' | 'calc' | 'section' | 'table' | 'related'
  | 'link' | 'email' | 'phone' | 'autonumber'

/** 項目単位の権限（上から順に最初に当てはまった行を使う） */
export interface FieldAccess {
  type: 'everyone' | 'group' | 'user'
  id?: string | null
  level: 'edit' | 'view' | 'none'
}

/** 表示条件 */
export interface ShowIf {
  field: string
  op: string
  value?: unknown
}

export interface FieldPerms {
  hidden: string[]
  readonly: string[]
}

export interface LookupCfg {
  app_id: number
  key_field: string
  copies: { from: string; to: string }[]
}

export interface RelatedCfg {
  /** 参照先のアプリID */
  app_id: number
  /** このアプリ側のフィールドコード */
  this_field: string
  /** 参照先アプリ側のフィールドコード */
  match_field: string
  /** 一覧に表示するフィールドコード */
  show_fields: string[]
  sort?: string
  order?: string
  limit?: number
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
  related?: RelatedCfg
  width?: 'full' | 'half'
  help?: string
  decimals?: number
  unit?: string
  access?: FieldAccess[]
  show_if?: ShowIf
  prefix?: string
  digits?: number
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
  /** 実行時に理由・コメントを求める */
  comment?: 'required' | 'optional' | null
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
  field_perms?: FieldPerms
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
  actions: { id: string; name: string; to: string; comment?: 'required' | 'optional' | null }[]
  perms: Perms
  field_perms?: FieldPerms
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
  user: { id: string; email: string; name: string; created_at: string; totp_enabled?: boolean; has_password?: boolean }
  tenants: TenantRef[]
  csrf?: string
  /** password: メール＋パスワード（既定） / none: ログインなし（ローカル利用） */
  auth_mode?: 'none' | 'password'
}

export interface FileRef {
  id: string
  name: string
  size: number
  mime?: string
}

// ---------- 自動化 ----------
export interface Trigger {
  type: string
  fields?: string[]
  to_status?: string | null
  every_minutes?: number | null
  at?: string | null
  /** スケジュールの曜日（1=月〜7=日）。空なら毎日 */
  days?: number[]
  /** parallel（既定）: 毎回実行 / single: 実行中なら新しい実行をスキップ */
  mode?: 'parallel' | 'single' | null
}

export interface Step {
  type: string
  name: string
  config: any
  continue_on_error?: boolean
  retries?: number
  retry_delay?: number
  when?: Condition[]
  /** 一時的に無効化（設定は残して実行時に飛ばす） */
  disabled?: boolean
}

export interface Automation {
  id: number
  app_id: number
  name: string
  description: string
  enabled: boolean
  trigger: Trigger
  conditions: Condition[]
  steps: Step[]
  created_by: string
  created_at: string
  updated_at: string
  last_run_at: string | null
  last_status: string | null
  run_count: number
  hook_url: string | null
  app_name?: string
  app_icon?: string
  can_manage?: boolean
  can_run?: boolean
  success_24h?: number
  failed_24h?: number
}

export interface StepLog {
  index: number
  type: string
  name: string
  status: 'success' | 'failed' | 'skipped'
  output?: any
  error?: string
  ms: number
  attempts?: number
}

export interface RunLog {
  id: number
  automation_id: number
  automation_name?: string | null
  app_id: number | null
  record_id: number | null
  event: string
  status: 'running' | 'success' | 'failed' | 'skipped'
  started_at: string
  finished_at: string | null
  duration_ms: number | null
  error: string | null
  steps?: StepLog[]
}

// ============================================================ 外部連携

export interface ConnectorField {
  key: string
  label: string
  secret: boolean
  required: boolean
  /** text | url | host | lines */
  kind: string
  placeholder: string
  help: string
}

export interface ConnectorParam {
  key: string
  label: string
  required: boolean
  /** text | textarea | json | select | date | date_unix */
  type: string
  placeholder?: string
  default?: string
  options?: string[]
}

export interface ConnectorDef {
  id: string
  name: string
  category: string
  kind: 'api' | 'mcp'
  transport?: 'http' | 'stdio'
  icon: string
  desc: string
  pricing: string
  docs: string
  setup?: string
  fields: ConnectorField[]
  actions?: { id: string; label: string; params: ConnectorParam[]; readonly?: boolean }[]
}

export interface ConnectionOp {
  id: string
  label: string
  desc?: string
  /** API コネクタの操作 */
  params?: ConnectorParam[]
  /** MCP ツールの入力スキーマ */
  input_schema?: any
  readonly: boolean
}

export interface Connection {
  id: number
  name: string
  connector: string
  connector_name: string
  kind: 'api' | 'mcp'
  transport: 'http' | 'stdio' | null
  icon: string
  config: Record<string, string>
  secrets_set: string[]
  allow_agents: boolean
  operations: ConnectionOp[]
  last_test_at: string | null
  last_test_ok: boolean | null
  last_error: string | null
  created_by: string
  created_at: string
  updated_at: string
}
