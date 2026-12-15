// 自動化（ワークフロー）: 一覧・テンプレート・エディター・実行履歴
// トリガー → 条件 → ステップ の縦のフローで組み立てる（Home Assistant / n8n / Prefect を参考）
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { del, errorMessage, get, post, put } from '../api'
import { FilterEditor } from '../components/FilterEditor'
import { Icon } from '../components/icons'
import { Empty, ErrorBox, Loading, Modal } from '../components/ui'
import { confirmDialog, toast } from '../feedback'
import { fmtDateTime, fmtRelative } from '../format'
import { navigate } from '../router'
import { useTenant } from '../session'
import type { AppDef, Automation, Condition, Field, RunLog, Step, Trigger } from '../types'
import { ConnectorStepConfig } from './Integrations'
import { EXTRA_BLUEPRINTS } from './blueprints'

// ============================================================ 定義

export const TRIGGERS: { type: string; label: string; icon: string; desc: string; record: boolean }[] = [
  { type: 'record.created', label: 'レコードが追加されたとき', icon: 'plus', desc: '新しいレコードが登録された直後に実行', record: true },
  { type: 'record.updated', label: 'レコードが更新されたとき', icon: 'edit', desc: '特定の項目が変わったときだけに絞れます', record: true },
  { type: 'record.status', label: 'ステータスが変わったとき', icon: 'chevronRight', desc: 'プロセス管理のステータスが進んだとき', record: true },
  { type: 'record.deleted', label: 'レコードが削除されたとき', icon: 'trash', desc: '削除されたレコードの値を使えます', record: false },
  { type: 'schedule', label: 'スケジュール', icon: 'clock', desc: '毎日決まった時刻や、N 分ごとに実行', record: false },
  { type: 'manual', label: 'ボタンで手動実行', icon: 'zap', desc: 'レコード詳細画面にボタンを表示', record: true },
  { type: 'webhook', label: '外部から呼び出し（受信 Webhook）', icon: 'link', desc: '専用 URL に POST されたら実行', record: false },
]

export const STEPS: { type: string; label: string; icon: string; desc: string; record?: boolean }[] = [
  { type: 'filter', label: '条件で絞り込む', icon: 'filter', desc: '条件に合わなければここで終了', record: true },
  { type: 'update_record', label: 'レコードを更新', icon: 'edit', desc: '対象レコードの項目を書き換える', record: true },
  { type: 'create_record', label: 'レコードを作成', icon: 'plus', desc: 'このアプリや別のアプリに登録' },
  { type: 'add_comment', label: 'コメントを追加', icon: 'message', desc: '対象レコードにコメントを書く', record: true },
  { type: 'notify', label: '通知を送る', icon: 'bell', desc: '作成者・作業者・指定ユーザーにアプリ内通知（＋メール）' },
  { type: 'http_request', label: 'HTTP リクエスト', icon: 'send', desc: 'Slack / Teams / 外部 API へ送信' },
  { type: 'ai', label: 'AI に依頼', icon: 'sparkles', desc: '要約・分類・下書き作成。結果を項目に保存も可' },
  { type: 'run_action', label: 'プロセスを進める', icon: 'chevronRight', desc: '承認フローのアクションを実行', record: true },
  { type: 'count_records', label: '件数を数える', icon: 'chart', desc: '条件に合うレコード数を後のステップで使う' },
  { type: 'connector', label: '外部サービス連携', icon: 'plug', desc: 'Chatwork・LINE・kintone・Backlog・MCP サーバーなど登録済みの連携先を使う' },
]

const STATUS_LABEL: Record<string, string> = { success: '成功', failed: '失敗', skipped: '中止', running: '実行中' }
const EVENT_LABEL: Record<string, string> = {
  rerun: '再実行',
  'record.created': '追加',
  'record.updated': '更新',
  'record.status': 'ステータス変更',
  'record.deleted': '削除',
  schedule: 'スケジュール',
  manual: '手動',
  webhook: '受信 Webhook',
  test: 'テスト実行',
}

const WEEK = ['月', '火', '水', '木', '金', '土', '日']
export function daysLabel(days?: number[]) {
  if (!days?.length || days.length === 7) return '毎日'
  const k = [...days].sort().join(',')
  if (k === '1,2,3,4,5') return '平日'
  if (k === '6,7') return '土日'
  return '毎週' + [...days].sort().map((d) => WEEK[d - 1]).join('・')
}

export function triggerSummary(t: Trigger, app?: AppDef | null) {
  const base = TRIGGERS.find((x) => x.type === t.type)?.label ?? t.type
  if (t.type === 'record.updated' && t.fields?.length)
    return `${t.fields.map((f) => app?.fields.find((x) => x.code === f)?.label ?? f).join('・')} が変わったとき`
  if (t.type === 'record.status' && t.to_status) return `ステータスが「${t.to_status}」になったとき`
  if (t.type === 'schedule') return t.at ? `${daysLabel(t.days)} ${t.at}` : `${t.every_minutes} 分ごと`
  return base
}

export function StatusBadge({ status }: { status: string | null | undefined }) {
  if (!status) return <span className="run-badge none">未実行</span>
  return <span className={'run-badge ' + status}>{STATUS_LABEL[status] ?? status}</span>
}

// ============================================================ 設定チェック・次回実行・要対応度

export interface Issue {
  level: 'error' | 'warn'
  text: string
  /** 該当ステップ（1始まり）。トリガー全体の問題なら undefined */
  step?: number
}

const empty = (v: unknown) => v === undefined || v === null || (typeof v === 'string' && !v.trim()) || (typeof v === 'object' && !Object.keys(v as object).length)

/** 保存はできても「このままでは期待どおり動かない」設定を洗い出す（テンプレートの仮の値など） */
export function automationIssues(a: Pick<Automation, 'trigger' | 'steps'>, aiEnabled: boolean, app?: AppDef | null): Issue[] {
  const out: Issue[] = []
  const recordBased = TRIGGERS.find((t) => t.type === a.trigger.type)?.record ?? false
  if (!a.steps.length) out.push({ level: 'error', text: 'ステップがありません' })
  else if (a.steps.every((s) => s.disabled)) out.push({ level: 'error', text: 'すべてのステップが無効化されています' })
  if (a.trigger.type === 'record.status' && app && !app.settings.workflow.enabled) out.push({ level: 'error', text: 'このアプリはプロセス管理が無効なので、ステータス変更では起動しません' })
  a.steps.forEach((s, i) => {
    if (s.disabled) return
    const n = i + 1
    const c = s.config ?? {}
    const add = (level: Issue['level'], text: string) => out.push({ level, text: `ステップ${n}: ${text}`, step: n })
    if (STEPS.find((x) => x.type === s.type)?.record && !recordBased) add('error', 'このトリガーには対象レコードが無いため使えません')
    switch (s.type) {
      case 'http_request':
        if (empty(c.url)) add('error', '送信先 URL が未入力です')
        else if (/X{4}/.test(String(c.url))) add('error', '送信先 URL がテンプレートの仮の値（XXXX）のままです')
        break
      case 'update_record':
        if (empty(c.values)) add('error', '書き換える項目が未設定です')
        break
      case 'create_record':
        if (empty(c.values)) add('warn', '登録する値が未設定です（空のレコードが作られます）')
        break
      case 'add_comment':
        if (empty(c.body)) add('error', 'コメント本文が未入力です')
        break
      case 'notify':
        if (!c.to?.length) add('error', '通知先が選ばれていません')
        if (empty(c.title)) add('warn', '件名が未入力です')
        break
      case 'ai':
        if (empty(c.prompt)) add('error', 'AI への依頼文が未入力です')
        if (!aiEnabled) add('error', 'AI 連携が未設定です（管理 → AI 設定）')
        break
      case 'run_action':
        if (empty(c.action_id)) add('error', '実行するアクションが選ばれていません')
        break
      case 'filter':
        if (!c.conditions?.length) add('warn', '条件が空のため、常に次へ進みます')
        break
      case 'connector':
        if (!c.connection_id) add('error', '連携先が選ばれていません（外部連携で登録した接続を選びます）')
        else if (empty(c.op)) add('error', '実行する操作が選ばれていません')
        else {
          const blank = Object.entries(c.args ?? {}).filter(([, v]) => v === '' || v === null).map(([k]) => k)
          if (blank.length) add('warn', `空のパラメーターがあります（${blank.join('・')}）。必須のものは入力してください`)
        }
        break
    }
    // {{steps.N.…}} が自分より後ろ・存在しないステップを指していないか
    const refs = [...JSON.stringify(c).matchAll(/\{\{\s*steps\.(\d+)\./g)].map((m) => Number(m[1]))
    const bad = [...new Set(refs.filter((r) => r >= n || r < 1))]
    if (bad.length) add('warn', `まだ実行されていないステップ（${bad.join('・')}）の結果を参照しています`)
  })
  return out
}

/** スケジュールの次回実行時刻（サーバーのローカル時刻 ≒ この PC の時刻として計算） */
export function nextRunAt(t: Trigger, lastRunAt: string | null, now = new Date()): Date | null {
  if (t.type !== 'schedule') return null
  if (t.at) {
    const [h, m] = t.at.split(':').map(Number)
    for (let d = 0; d <= 7; d++) {
      const c = new Date(now.getFullYear(), now.getMonth(), now.getDate() + d, h, m)
      const iso = ((c.getDay() + 6) % 7) + 1 // 月=1 … 日=7
      if (c > now && (!t.days?.length || t.days.includes(iso))) return c
    }
    return null
  }
  if (t.every_minutes) {
    const base = lastRunAt ? new Date(lastRunAt).getTime() + t.every_minutes * 60000 : now.getTime()
    return new Date(Math.max(base, now.getTime()))
  }
  return null
}

export function fmtNextRun(d: Date, now = new Date()) {
  const day = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime()
  const diff = Math.round((day(d) - day(now)) / 86400000)
  const hm = `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
  const mins = Math.round((d.getTime() - now.getTime()) / 60000)
  if (mins < 60) return mins <= 1 ? 'まもなく' : `${mins}分後（${hm}）`
  if (diff === 0) return `今日 ${hm}`
  if (diff === 1) return `明日 ${hm}`
  return `${d.getMonth() + 1}/${d.getDate()}(${WEEK[(d.getDay() + 6) % 7]}) ${hm}`
}

type Tone = 'danger' | 'warn' | 'info'
interface Attention {
  score: number
  reasons: { tone: Tone; text: string }[]
  next: Date | null
  issues: Issue[]
}

/** 「今すぐ手を付けるべきか」を点数化する。大きいほど上に並ぶ */
export function attentionOf(a: Automation, aiEnabled: boolean, now = new Date()): Attention {
  const issues = automationIssues(a, aiEnabled)
  const errors = issues.filter((i) => i.level === 'error').length
  const next = a.enabled ? nextRunAt(a.trigger, a.last_run_at, now) : null
  const soon = next ? (next.getTime() - now.getTime()) / 60000 : Infinity
  const reasons: Attention['reasons'] = []
  let score = 0
  if (a.last_status === 'failed') {
    score += 100
    reasons.push({ tone: 'danger', text: '前回の実行が失敗' })
  }
  if (a.failed_24h) {
    score += 40 + Math.min(a.failed_24h, 50)
    reasons.push({ tone: 'danger', text: `24時間で失敗 ${a.failed_24h} 件` })
  }
  if (errors) {
    // 有効なのに設定が未完了 → 次の起動で必ず失敗するので最優先
    score += a.enabled ? 90 + (soon < 60 ? 30 : 0) : 30
    reasons.push({ tone: a.enabled ? 'danger' : 'warn', text: `設定が未完了（${errors}件）` })
  } else if (issues.length) {
    score += 8
    reasons.push({ tone: 'warn', text: `確認したい設定 ${issues.length} 件` })
  }
  if (!a.enabled && a.run_count === 0) {
    score += 12
    reasons.push({ tone: 'info', text: '作成後まだ有効にしていません' })
  }
  // 次回実行が近いものは、同点なら上に（要対応扱いにはしない）
  if (soon < 24 * 60) score += (24 * 60 - soon) / (24 * 60)
  return { score, reasons, next, issues }
}

/** ステップの並べ替え時に {{steps.N.…}} の番号を付け直す */
export function reorderSteps(steps: Step[], order: (number | Step)[]): Step[] {
  const map = new Map<number, number>()
  order.forEach((o, j) => typeof o === 'number' && !map.has(o + 1) && map.set(o + 1, j + 1))
  const remap = (v: any): any =>
    typeof v === 'string'
      ? v.replace(/(\{\{\s*steps\.)(\d+)(\.)/g, (all, a, n, b) => (map.has(Number(n)) ? `${a}${map.get(Number(n))}${b}` : all))
      : Array.isArray(v)
        ? v.map(remap)
        : v && typeof v === 'object'
          ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, remap(x)]))
          : v
  return order.map((o) => {
    const s = typeof o === 'number' ? steps[o] : o
    return { ...s, config: remap(s.config) }
  })
}

// ============================================================ テンプレート（ブループリント）

export const BP_CATS = ['通知・リマインド', '承認・プロセス', 'データ自動入力', '定期実行', '外部連携', 'AI'] as const

export interface Blueprint {
  key: string
  name: string
  icon: string
  desc: string
  /** ギャラリーの見出し */
  cat: (typeof BP_CATS)[number]
  make: (app: AppDef) => Omit<Automation, 'id' | 'created_by' | 'created_at' | 'updated_at' | 'last_run_at' | 'last_status' | 'run_count' | 'hook_url'>
}

const titleField = (app: AppDef) =>
  app.fields.find((f) => f.code === app.settings.title_field) ?? app.fields.find((f) => f.type === 'text') ?? app.fields[0]
const textFields = (app: AppDef) => app.fields.filter((f) => ['text', 'textarea', 'dropdown', 'radio'].includes(f.type))

const BASE_BLUEPRINTS: Blueprint[] = [
  {
    key: 'chat',
    cat: '外部連携',
    name: '新しいレコードをチャットに投稿',
    icon: 'send',
    desc: 'Slack / Teams / Discord の Incoming Webhook に送る',
    make: (app) => ({
      app_id: app.id,
      name: '新規レコードをチャットに投稿',
      description: '',
      enabled: false,
      trigger: { type: 'record.created' },
      conditions: [],
      steps: [
        {
          type: 'http_request',
          name: 'チャットに投稿',
          config: { method: 'POST', url: 'https://hooks.slack.com/services/XXXX', body: { text: `【{{app.name}}】{{record.${titleField(app)?.code ?? '$id'}}} が登録されました` } },
        },
      ],
    }),
  },
  {
    key: 'ai-summary',
    cat: 'AI',
    name: 'AI で要約してコメント',
    icon: 'sparkles',
    desc: 'ボタン1つでレコードの内容を要約し、コメントに残す',
    make: (app) => ({
      app_id: app.id,
      name: 'AI で要約',
      description: '',
      enabled: true,
      trigger: { type: 'manual' },
      conditions: [],
      steps: [
        { type: 'ai', name: '要約する', config: { prompt: `次の内容を3行で要約してください。\n${textFields(app).map((f) => `${f.label}: {{record.${f.code}}}`).join('\n')}` } },
        { type: 'add_comment', name: 'コメントに残す', config: { body: '🤖 AI 要約\n{{steps.1.text}}' } },
      ],
    }),
  },
  {
    key: 'ai-classify',
    cat: 'AI',
    name: 'AI で自動分類',
    icon: 'zap',
    desc: '登録された内容を AI が読み、分類を項目に書き込む',
    make: (app) => {
      const target = app.fields.find((f) => f.type === 'dropdown' || f.type === 'radio') ?? app.fields.find((f) => f.type === 'text')
      const opts = target?.options?.length ? `「${target.options.join('」「')}」のどれか` : '短い分類名'
      return {
        app_id: app.id,
        name: 'AI で自動分類',
        description: '',
        enabled: false,
        trigger: { type: 'record.created' },
        conditions: [],
        steps: [
          {
            type: 'ai',
            name: '分類する',
            config: { prompt: `次の内容を${opts}1語だけで答えてください。\n${textFields(app).filter((f) => f !== target).map((f) => `{{record.${f.code}}}`).join('\n')}`, save_to: target?.code ?? '' },
          },
        ],
      }
    },
  },
  {
    key: 'done-date',
    cat: 'データ自動入力',
    name: '完了したら日付を記録',
    icon: 'check',
    desc: 'ステータスが最後の段階になったら日付項目に今日を入れる',
    make: (app) => {
      const last = app.settings.workflow.statuses.at(-1)?.name
      const date = app.fields.find((f) => f.type === 'date')
      return {
        app_id: app.id,
        name: '完了日を記録',
        description: '',
        enabled: false,
        trigger: { type: 'record.status', to_status: last ?? null },
        conditions: [],
        steps: [{ type: 'update_record', name: '今日の日付を入れる', config: { values: date ? { [date.code]: '{{today}}' } : {} } }],
      }
    },
  },
  {
    key: 'daily',
    cat: '定期実行',
    name: '毎朝、未対応件数を通知',
    icon: 'clock',
    desc: '平日 9:00 に完了していない件数を数えて管理者に通知',
    make: (app) => ({
      app_id: app.id,
      name: '毎朝の未対応件数',
      description: '',
      enabled: false,
      trigger: { type: 'schedule', at: '09:00', days: [1, 2, 3, 4, 5] },
      conditions: [],
      steps: [
        { type: 'count_records', name: '未対応を数える', config: { filters: app.settings.workflow.enabled ? [{ field: '$status', op: 'ne', value: app.settings.workflow.statuses.at(-1)?.name ?? '' }] : [] } },
        { type: 'notify', name: '通知する', config: { to: ['admins'], title: `【{{app.name}}】未対応 {{steps.1.count}} 件`, body: '{{today}} 9:00 時点' } },
      ],
    }),
  },
  {
    key: 'inbound',
    cat: '外部連携',
    name: '外部フォームからレコード登録',
    icon: 'link',
    desc: 'Google フォーム・問い合わせフォーム等から専用 URL に POST',
    make: (app) => ({
      app_id: app.id,
      name: '外部から登録',
      description: '',
      enabled: true,
      trigger: { type: 'webhook' },
      conditions: [],
      steps: [
        {
          type: 'create_record',
          name: 'レコードを登録',
          config: { values: Object.fromEntries(app.fields.filter((f) => f.type !== 'section' && f.type !== 'related' && f.type !== 'calc').slice(0, 4).map((f) => [f.code, `{{trigger.body.${f.code}}}`])) },
        },
      ],
    }),
  },
  // ---------------- 通知・リマインド
  {
    key: 'notify-new',
    cat: '通知・リマインド',
    name: '新しいレコードを管理者に通知',
    icon: 'bell',
    desc: '登録されたらすぐ管理者に知らせる（申請・問い合わせの見落とし防止）',
    make: (app) => ({
      app_id: app.id,
      name: '新規登録を管理者に通知',
      description: '',
      enabled: true,
      trigger: { type: 'record.created' },
      conditions: [],
      steps: [{ type: 'notify', name: '管理者に通知', config: { to: ['admins'], title: `【{{app.name}}】新しい登録: {{record.${titleField(app)?.code ?? '$id'}}}`, body: '登録日時: {{now}}' } }],
    }),
  },
  {
    key: 'notify-assignee',
    cat: '通知・リマインド',
    name: '自分の番になったら作業者に通知',
    icon: 'user',
    desc: 'ステータスが変わったら、次に対応する人（作業者）に知らせる',
    make: (app) => ({
      app_id: app.id,
      name: '作業者に「あなたの番です」と通知',
      description: '',
      enabled: true,
      trigger: { type: 'record.status' },
      conditions: [],
      steps: [{ type: 'notify', name: '作業者に通知', config: { to: ['assignees'], title: `【{{app.name}}】「{{record.$status}}」になりました`, body: `{{record.${titleField(app)?.code ?? '$id'}}} の対応をお願いします` } }],
    }),
  },
  {
    key: 'notify-reject',
    cat: '通知・リマインド',
    name: '差し戻されたら作成者に通知',
    icon: 'message',
    desc: '差し戻し・却下のステータスになったら、作成者に理由確認を促す',
    make: (app) => {
      const st = app.settings.workflow.statuses.find((s) => /差し?戻|却下|否認|NG/.test(s.name))?.name ?? app.settings.workflow.statuses[0]?.name ?? null
      return {
        app_id: app.id,
        name: '差し戻しを作成者に通知',
        description: '',
        enabled: true,
        trigger: { type: 'record.status', to_status: st },
        conditions: [],
        steps: [
          { type: 'notify', name: '作成者に通知', config: { to: ['creator'], title: `【{{app.name}}】差し戻されました`, body: 'コメントを確認して修正・再提出してください' } },
        ],
      }
    },
  },
  {
    key: 'threshold',
    cat: '通知・リマインド',
    name: '金額・数値がしきい値を超えたら通知',
    icon: 'chart',
    desc: '数値項目が基準値以上の登録・更新を管理者にすぐ知らせる',
    make: (app) => {
      const num = app.fields.find((f) => f.type === 'number' || f.type === 'calc')
      return {
        app_id: app.id,
        name: `${num?.label ?? '数値'}が基準値以上なら通知`,
        description: '',
        enabled: false,
        trigger: { type: 'record.created' },
        conditions: [],
        steps: [
          { type: 'filter', name: '基準値以上だけ', config: { conditions: num ? [{ field: num.code, op: 'gte', value: '100000' }] : [] } },
          { type: 'notify', name: '管理者に通知', config: { to: ['admins'], title: `【{{app.name}}】${num?.label ?? '数値'} {{record.${num?.code ?? '$id'}}} の登録があります`, body: '確認してください' } },
        ],
      }
    },
  },
  {
    key: 'overdue',
    cat: '通知・リマインド',
    name: '期限切れを毎朝リマインド',
    icon: 'clock',
    desc: '平日 9:00、期限日を過ぎて完了していない件数を全員に知らせる',
    make: (app) => {
      const due = app.fields.find((f) => f.type === 'date' && /期限|期日|納期|締切|予定/.test(f.label)) ?? app.fields.find((f) => f.type === 'date')
      const last = app.settings.workflow.statuses.at(-1)?.name
      const filters = [
        ...(due ? [{ field: due.code, op: 'lt', value: '$today' }] : []),
        ...(app.settings.workflow.enabled && last ? [{ field: '$status', op: 'ne', value: last }] : []),
      ]
      return {
        app_id: app.id,
        name: '期限切れリマインド',
        description: '',
        enabled: false,
        trigger: { type: 'schedule', at: '09:00', days: [1, 2, 3, 4, 5] },
        conditions: [],
        steps: [
          { type: 'count_records', name: '期限切れを数える', config: { filters } },
          { type: 'notify', name: '全員に通知', config: { to: ['all'], title: `【{{app.name}}】期限切れ {{steps.1.count}} 件`, body: `${due?.label ?? '期限'}を過ぎた未完了のレコードがあります（{{today}} 時点）` } },
        ],
      }
    },
  },
  {
    key: 'submit-reminder',
    cat: '通知・リマインド',
    name: '夕方に提出リマインド（平日）',
    icon: 'bell',
    desc: '平日 17:30 に全員へ「今日の分を登録しましょう」と知らせる（日報・作業記録向け）',
    make: (app) => ({
      app_id: app.id,
      name: '提出リマインド',
      description: '',
      enabled: false,
      trigger: { type: 'schedule', at: '17:30', days: [1, 2, 3, 4, 5] },
      conditions: [],
      steps: [{ type: 'notify', name: '全員に通知', config: { to: ['all'], title: `【{{app.name}}】本日分の登録をお願いします`, body: '{{today}} の分がまだの方は登録してください' } }],
    }),
  },
  // ---------------- データ自動入力
  {
    key: 'auto-ack',
    cat: 'データ自動入力',
    name: '受付コメントを自動で残す',
    icon: 'message',
    desc: '登録されたら「受け付けました」とコメントし、受付日時を記録に残す',
    make: (app) => ({
      app_id: app.id,
      name: '受付コメント',
      description: '',
      enabled: true,
      trigger: { type: 'record.created' },
      conditions: [],
      steps: [{ type: 'add_comment', name: '受付コメント', config: { body: '✅ {{now}} に受け付けました。担当者から連絡します。' } }],
    }),
  },
  {
    key: 'set-owner',
    cat: 'データ自動入力',
    name: '担当者が空なら作成者を入れる',
    icon: 'users',
    desc: 'ユーザー項目が未入力のまま登録されたら、登録した人を自動で入れる',
    make: (app) => {
      const u = app.fields.find((f) => f.type === 'user')
      return {
        app_id: app.id,
        name: `${u?.label ?? '担当者'}を自動設定`,
        description: '',
        enabled: false,
        trigger: { type: 'record.created' },
        conditions: [],
        steps: [
          { type: 'filter', name: '未入力のときだけ', config: { conditions: u ? [{ field: u.code, op: 'empty', value: '' }] : [] } },
          { type: 'update_record', name: '作成者を入れる', config: { values: u ? { [u.code]: '{{record.$created_by}}' } : {} } },
        ],
      }
    },
  },
  {
    key: 'copy-on-done',
    cat: 'データ自動入力',
    name: '完了したら別アプリに転記',
    icon: 'copy',
    desc: '最後のステータスになったら、別のアプリ（台帳・請求など）にレコードを作る',
    make: (app) => ({
      app_id: app.id,
      name: '完了時に転記',
      description: '',
      enabled: false,
      trigger: { type: 'record.status', to_status: app.settings.workflow.statuses.at(-1)?.name ?? null },
      conditions: [],
      steps: [
        {
          type: 'create_record',
          name: '転記先に登録',
          config: { app_id: app.id, values: Object.fromEntries(app.fields.filter((f) => !['section', 'related', 'calc', 'file', 'table'].includes(f.type)).slice(0, 4).map((f) => [f.code, `{{record.${f.code}}}`])) },
        },
        { type: 'add_comment', name: '転記したことを残す', config: { body: '📄 {{today}} に転記しました（レコード {{steps.1.record_id}}）' } },
      ],
    }),
  },
  {
    key: 'stamp-update',
    cat: 'データ自動入力',
    name: '項目が変わったら日時を記録',
    icon: 'history',
    desc: '指定した項目が更新されたら、日時項目に更新日時を入れる',
    make: (app) => {
      const dt = app.fields.find((f) => f.type === 'datetime') ?? app.fields.find((f) => f.type === 'date')
      const watch = app.fields.find((f) => f.type === 'dropdown' || f.type === 'radio')
      return {
        app_id: app.id,
        name: '変更日時を記録',
        description: '',
        enabled: false,
        trigger: { type: 'record.updated', fields: watch ? [watch.code] : [] },
        conditions: [],
        steps: [{ type: 'update_record', name: '日時を入れる', config: { values: dt ? { [dt.code]: dt.type === 'datetime' ? '{{now}}' : '{{today}}' } : {} } }],
      }
    },
  },
  {
    key: 'auto-advance',
    cat: 'データ自動入力',
    name: '登録したら自動で次のステータスへ',
    icon: 'zap',
    desc: '下書きを経ずにすぐ申請・提出状態にする（最初のアクションを自動実行）',
    make: (app) => ({
      app_id: app.id,
      name: '自動で提出',
      description: '',
      enabled: false,
      trigger: { type: 'record.created' },
      conditions: [],
      steps: [{ type: 'run_action', name: '最初のアクションを実行', config: { action_id: app.settings.workflow.actions[0]?.id ?? '' } }],
    }),
  },
  // ---------------- 定期実行
  {
    key: 'weekly-summary',
    cat: '定期実行',
    name: '毎週月曜に先週の件数を報告',
    icon: 'chart',
    desc: '月曜 9:00 に直近7日の登録件数を数えて全員に共有',
    make: (app) => ({
      app_id: app.id,
      name: '週次レポート',
      description: '',
      enabled: false,
      trigger: { type: 'schedule', at: '09:00', days: [1] },
      conditions: [],
      steps: [
        { type: 'count_records', name: '直近7日を数える', config: { filters: [{ field: '$created_at', op: 'gte', value: '$today-7' }] } },
        { type: 'notify', name: '全員に共有', config: { to: ['all'], title: `【{{app.name}}】先週の登録 {{steps.1.count}} 件`, body: '{{today}} 時点の直近7日間の集計です' } },
      ],
    }),
  },
  {
    key: 'recurring',
    cat: '定期実行',
    name: '毎週決まったレコードを自動作成',
    icon: 'calendar',
    desc: '定例点検・定例会議など、毎週同じ曜日にレコードを作って作業を始める',
    make: (app) => {
      const d = app.fields.find((f) => f.type === 'date')
      const t = titleField(app)
      return {
        app_id: app.id,
        name: '定例レコードを作成',
        description: '',
        enabled: false,
        trigger: { type: 'schedule', at: '08:00', days: [1] },
        conditions: [],
        steps: [
          {
            type: 'create_record',
            name: 'レコードを作成',
            config: { app_id: app.id, values: { ...(t && t.type === 'text' ? { [t.code]: '定例（{{today}}）' } : {}), ...(d ? { [d.code]: '{{today}}' } : {}) } },
          },
        ],
      }
    },
  },
  {
    key: 'month-end',
    cat: '定期実行',
    name: '金曜夕方に未完了を担当へ一斉通知',
    icon: 'inbox',
    desc: '週末前に、まだ完了していない件数を管理者に知らせて取りこぼしを防ぐ',
    make: (app) => ({
      app_id: app.id,
      name: '週末前の未完了チェック',
      description: '',
      enabled: false,
      trigger: { type: 'schedule', at: '16:00', days: [5] },
      conditions: [],
      steps: [
        { type: 'count_records', name: '未完了を数える', config: { filters: app.settings.workflow.enabled ? [{ field: '$status', op: 'ne', value: app.settings.workflow.statuses.at(-1)?.name ?? '' }] : [] } },
        { type: 'notify', name: '管理者に通知', config: { to: ['admins'], title: `【{{app.name}}】未完了 {{steps.1.count}} 件`, body: '週明けに持ち越す前に確認してください' } },
      ],
    }),
  },
  // ---------------- 外部連携
  {
    key: 'status-chat',
    cat: '外部連携',
    name: 'ステータス変更をチャットに投稿',
    icon: 'send',
    desc: '承認・完了などの進捗を Slack / Teams / Google Chat に流す',
    make: (app) => ({
      app_id: app.id,
      name: '進捗をチャットに投稿',
      description: '',
      enabled: false,
      trigger: { type: 'record.status' },
      conditions: [],
      steps: [
        {
          type: 'http_request',
          name: 'チャットに投稿',
          config: { method: 'POST', url: 'https://hooks.slack.com/services/XXXX', body: { text: `【{{app.name}}】{{record.${titleField(app)?.code ?? '$id'}}} が「{{record.$status}}」になりました` } },
        },
      ],
    }),
  },
  // ---------------- 外部連携（登録済みの連携先を使う）
  {
    key: 'chatwork-new',
    cat: '外部連携',
    name: '新しいレコードを Chatwork に投稿',
    icon: 'message',
    desc: '登録された内容をルームに [info] 形式で投稿',
    make: (app) => ({
      app_id: app.id,
      name: '新規レコードを Chatwork に投稿',
      description: '',
      enabled: false,
      trigger: { type: 'record.created' },
      conditions: [],
      steps: [
        {
          type: 'connector',
          name: 'Chatwork に投稿',
          config: {
            connector: 'chatwork',
            op: 'send_message',
            args: { room_id: '', body: `[info][title]【{{app.name}}】新しい登録[/title]${textFields(app).slice(0, 4).map((f) => `${f.label}: {{record.${f.code}}}`).join('\n')}[/info]` },
          },
        },
      ],
    }),
  },
  {
    key: 'line-status',
    cat: '外部連携',
    name: 'ステータスの変化を LINE で知らせる',
    icon: 'message',
    desc: 'LINE 公式アカウントからプッシュ送信（LINE Notify の代わり）',
    make: (app) => ({
      app_id: app.id,
      name: 'ステータス変更を LINE で通知',
      description: '',
      enabled: false,
      trigger: { type: 'record.status' },
      conditions: [],
      steps: [
        {
          type: 'connector',
          name: 'LINE に送信',
          config: { connector: 'line', op: 'push_text', args: { to: '', text: `【{{app.name}}】{{record.${titleField(app)?.code ?? '$id'}}} が「{{record.$status}}」になりました` } },
        },
      ],
    }),
  },
  {
    key: 'teams-weekday',
    cat: '外部連携',
    name: '平日の朝に未完了件数を Teams へ（祝日は休み）',
    icon: 'calendar',
    desc: '日本の祝日なら送らない。営業日だけのリマインドに',
    make: (app) => ({
      app_id: app.id,
      name: '営業日の朝に未完了件数を Teams へ',
      description: '',
      enabled: false,
      trigger: { type: 'schedule', at: '09:00', days: [1, 2, 3, 4, 5] },
      conditions: [],
      steps: [
        { type: 'connector', name: '祝日なら終了', config: { connector: 'holidays', op: 'check', args: { date: '{{today}}', weekend: 'はい', stop: 'はい' } } },
        { type: 'count_records', name: '未完了を数える', config: { filters: app.settings.workflow.enabled ? [{ field: '$status', op: 'ne', value: app.settings.workflow.statuses.at(-1)?.name ?? '' }] : [] } },
        { type: 'connector', name: 'Teams に投稿', config: { connector: 'teams', op: 'send_card', args: { title: '{{app.name}}', text: '未完了が {{steps.2.count}} 件あります（{{today}}）' } } },
      ],
    }),
  },
  {
    key: 'zip-address',
    cat: 'データ自動入力',
    name: '郵便番号から住所を自動入力',
    icon: 'search',
    desc: '郵便番号を入れたら都道府県・市区町村・町域を住所欄に入れる（無料・登録不要）',
    make: (app) => {
      const zip = app.fields.find((f) => /郵便|zip/i.test(f.label + f.code))
      const addr = app.fields.find((f) => /住所|所在地|address/i.test(f.label + f.code) && f !== zip)
      return {
        app_id: app.id,
        name: '郵便番号から住所を入力',
        description: '',
        enabled: false,
        trigger: { type: 'record.updated', fields: zip ? [zip.code] : [] },
        conditions: zip ? [{ field: zip.code, op: 'not_empty', value: '' }] : [],
        steps: [
          { type: 'connector', name: '住所を調べる', config: { connector: 'zipcode', op: 'lookup', args: { zipcode: zip ? `{{record.${zip.code}}}` : '' } } },
          { type: 'update_record', name: '住所に入れる', config: { values: addr ? { [addr.code]: '{{steps.1.address}}' } : {} } },
        ],
      }
    },
  },
  // ---------------- AI
  {
    key: 'ai-reply',
    cat: 'AI',
    name: 'AI で返信文の下書きを作成',
    icon: 'sparkles',
    desc: '問い合わせ・クレームの内容から、丁寧な返信文案をコメントに残す',
    make: (app) => ({
      app_id: app.id,
      name: 'AI 返信下書き',
      description: '',
      enabled: true,
      trigger: { type: 'manual' },
      conditions: [],
      steps: [
        { type: 'ai', name: '下書きを作る', config: { prompt: `次の内容に対するビジネスメールの返信文を、丁寧な日本語で200字程度で書いてください。\n${textFields(app).map((f) => `${f.label}: {{record.${f.code}}}`).join('\n')}` } },
        { type: 'add_comment', name: 'コメントに残す', config: { body: '🤖 返信文の下書き\n{{steps.1.text}}' } },
      ],
    }),
  },
]

/** ギャラリーに出す自動化テンプレート（基本 + 追加分） */
export const BLUEPRINTS: Blueprint[] = [...BASE_BLUEPRINTS, ...EXTRA_BLUEPRINTS]

// ============================================================ 一覧

type SortKey = 'attention' | 'next' | 'recent' | 'failed' | 'updated' | 'name'
const SORTS: { key: SortKey; label: string }[] = [
  { key: 'attention', label: '要対応順（今やるべきもの）' },
  { key: 'next', label: '次回実行が近い順' },
  { key: 'failed', label: '失敗が多い順' },
  { key: 'recent', label: '最近実行した順' },
  { key: 'updated', label: '最近編集した順' },
  { key: 'name', label: '名前順' },
]

export function AutomationList({ query }: { query: URLSearchParams }) {
  const { tid, apps, aiEnabled } = useTenant()
  const appFilter = query.get('app') ? Number(query.get('app')) : null
  const [list, setList] = useState<Automation[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [pick, setPick] = useState(false)

  const load = useCallback(() => {
    get(`/t/${tid}/automations${appFilter ? `?app_id=${appFilter}` : ''}`)
      .then((r) => setList(r.automations))
      .catch((e) => setError(errorMessage(e)))
  }, [tid, appFilter])
  useEffect(load, [load])

  const toggle = async (a: Automation) => {
    try {
      await put(`/t/${tid}/automations/${a.id}`, { ...a, enabled: !a.enabled })
      toast.success(a.enabled ? `「${a.name}」を停止しました` : `「${a.name}」を有効にしました`)
      load()
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }

  const duplicate = async (a: Automation) => {
    try {
      const r: Automation = await post(`/t/${tid}/automations`, {
        app_id: a.app_id,
        name: `${a.name}（コピー）`.slice(0, 100),
        description: a.description,
        enabled: false,
        trigger: a.trigger,
        conditions: a.conditions,
        steps: a.steps,
      })
      toast.success('複製しました。停止中の状態で作成したので、内容を確認してから有効にしてください')
      navigate(`/t/${tid}/automations/${r.id}`)
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }
  const remove = async (a: Automation) => {
    if (!(await confirmDialog({ title: `自動化「${a.name}」を削除しますか？`, message: '実行履歴も削除されます。', confirmLabel: '削除する', danger: true }))) return
    try {
      await del(`/t/${tid}/automations/${a.id}`)
      toast.success('削除しました')
      load()
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }

  // 並べ替え・絞り込み（並べ替えはこのブラウザに記憶）
  const [sort, setSortState] = useState<SortKey>(() => {
    try {
      const v = localStorage.getItem('auto-sort') as SortKey | null
      return v && SORTS.some((s) => s.key === v) ? v : 'attention'
    } catch {
      return 'attention'
    }
  })
  const setSort = (v: SortKey) => {
    setSortState(v)
    try {
      localStorage.setItem('auto-sort', v)
    } catch {
      /* 保存できなくても動作には影響しない */
    }
  }
  const [show, setShow] = useState<'all' | 'todo' | 'on' | 'off'>('all')
  const [q, setQ] = useState('')
  const [now, setNow] = useState(() => new Date())
  useEffect(() => {
    const t = setInterval(() => setNow(new Date()), 60000)
    return () => clearInterval(t)
  }, [])

  const rows = useMemo(() => (list ?? []).map((a) => ({ a, att: attentionOf(a, aiEnabled, now) })), [list, aiEnabled, now])
  const todoCount = rows.filter((r) => r.att.score >= 10).length
  const shown = useMemo(() => {
    const kw = q.trim().toLowerCase()
    const time = (s: string | null) => (s ? new Date(s).getTime() : 0)
    const cmp: Record<SortKey, (x: (typeof rows)[number], y: (typeof rows)[number]) => number> = {
      attention: (x, y) => y.att.score - x.att.score || time(y.a.last_run_at) - time(x.a.last_run_at),
      next: (x, y) => (x.att.next?.getTime() ?? Infinity) - (y.att.next?.getTime() ?? Infinity) || y.att.score - x.att.score,
      recent: (x, y) => time(y.a.last_run_at) - time(x.a.last_run_at),
      failed: (x, y) => (y.a.failed_24h ?? 0) - (x.a.failed_24h ?? 0) || Number(y.a.last_status === 'failed') - Number(x.a.last_status === 'failed'),
      updated: (x, y) => time(y.a.updated_at) - time(x.a.updated_at),
      name: (x, y) => x.a.name.localeCompare(y.a.name, 'ja'),
    }
    return rows
      .filter(({ a, att }) => (show === 'todo' ? att.score >= 10 : show === 'on' ? a.enabled : show === 'off' ? !a.enabled : true))
      .filter(({ a }) => !kw || `${a.name} ${a.description} ${a.app_name ?? ''}`.toLowerCase().includes(kw))
      .sort(cmp[sort])
  }, [rows, sort, show, q])

  const manageable = (apps ?? []).filter((a) => a.perms.manage)
  return (
    <div className="page wide">
      <div className="page-head">
        <div>
          <h1>
            <Icon name="zap" size={22} /> 自動化
          </h1>
          <p className="muted">レコードの追加・更新・ステータス変更、時刻、外部からの呼び出しをきっかけに、更新・通知・外部連携・AI 処理を自動で実行します。</p>
        </div>
        <div className="row">
          {appFilter && (
            <a className="btn ghost" href={`#/t/${tid}/automations`}>
              すべてのアプリ
            </a>
          )}
          <button className="btn primary" onClick={() => setPick(true)} disabled={!manageable.length}>
            <Icon name="plus" size={16} /> 自動化を作成
          </button>
        </div>
      </div>
      <ErrorBox error={error} />
      {list === null ? (
        <Loading />
      ) : list.length === 0 ? (
        <Empty icon="zap">
          <p>まだ自動化がありません。</p>
          <p className="small">テンプレートから作ると、数クリックで動かせます。</p>
          {manageable.length > 0 && (
            <button className="btn primary" onClick={() => setPick(true)}>
              テンプレートから作成
            </button>
          )}
        </Empty>
      ) : (
        <>
          <div className="toolbar auto-toolbar">
            <div className="seg" role="group" aria-label="表示する自動化">
              {(
                [
                  ['all', `すべて（${rows.length}）`],
                  ['todo', `要対応（${todoCount}）`],
                  ['on', '有効'],
                  ['off', '停止中'],
                ] as const
              ).map(([k, label]) => (
                <button key={k} className={(show === k ? 'selected' : '') + (k === 'todo' && todoCount ? ' has-todo' : '')} aria-pressed={show === k} onClick={() => setShow(k)}>
                  {label}
                </button>
              ))}
            </div>
            <div className="search-form">
              <Icon name="search" size={16} />
              <input className="search" type="search" placeholder="名前・アプリで検索" value={q} onChange={(e) => setQ(e.target.value)} aria-label="自動化を検索" />
            </div>
            <div className="spacer" />
            <label className="inline-field small">
              <span className="muted">並べ替え</span>
              <select value={sort} onChange={(e) => setSort(e.target.value as SortKey)} aria-label="並べ替え">
                {SORTS.map((s) => (
                  <option key={s.key} value={s.key}>
                    {s.label}
                  </option>
                ))}
              </select>
            </label>
          </div>
          {sort === 'attention' && show !== 'todo' && (
            <p className="muted small auto-hint">
              {todoCount
                ? `手を付ける必要がある自動化が ${todoCount} 件あります（失敗・設定未完了・未使用のもの）。上から順に確認してください。`
                : 'いま対応が必要な自動化はありません。'}
            </p>
          )}
          {shown.length === 0 ? (
            <Empty icon="zap">
              <p>{show === 'todo' ? '対応が必要な自動化はありません。' : '条件に合う自動化がありません。'}</p>
            </Empty>
          ) : (
            <div className="auto-list">
              {shown.map(({ a, att }) => (
                <div key={a.id} className={'auto-card' + (a.enabled ? '' : ' off') + (att.score >= 90 ? ' urgent' : att.score >= 10 ? ' todo' : '')}>
                  <a className="auto-main" href={`#/t/${tid}/automations/${a.id}`}>
                    <span className="auto-icon">
                      <Icon name={TRIGGERS.find((t) => t.type === a.trigger.type)?.icon ?? 'zap'} />
                    </span>
                    <span className="grow">
                      <b>{a.name}</b>
                      <span className="muted small block">
                        {a.app_icon || '📄'} {a.app_name} ・ {triggerSummary(a.trigger)} → {a.steps.filter((s) => !s.disabled).length}ステップ
                      </span>
                      {(att.reasons.length > 0 || att.next) && (
                        <span className="auto-reasons">
                          {att.reasons.map((r) => (
                            <span key={r.text} className={'reason ' + r.tone}>
                              {r.text}
                            </span>
                          ))}
                          {att.next && (
                            <span className="reason next">
                              <Icon name="clock" size={12} /> 次回 {fmtNextRun(att.next, now)}
                            </span>
                          )}
                        </span>
                      )}
                    </span>
                  </a>
                  <span className="auto-stats small">
                    <StatusBadge status={a.last_status} />
                    <span className="muted">{a.last_run_at ? fmtRelative(a.last_run_at) : ''}</span>
                    {(a.success_24h ?? 0) + (a.failed_24h ?? 0) > 0 && (
                      <span className="muted">
                        24h: <span className="ok-text">{a.success_24h}</span> / <span className={a.failed_24h ? 'field-error' : ''}>{a.failed_24h}</span>
                      </span>
                    )}
                  </span>
                  {a.can_manage && (
                    <span className="auto-actions">
                      <a className="icon-btn" href={`#/t/${tid}/automations/${a.id}`} title="編集" aria-label={`「${a.name}」を編集`}>
                        <Icon name="edit" size={15} />
                      </a>
                      <button className="icon-btn" onClick={() => duplicate(a)} title="複製して編集（停止中で作成）" aria-label={`「${a.name}」を複製`}>
                        <Icon name="copy" size={15} />
                      </button>
                      <button className="icon-btn" onClick={() => remove(a)} title="削除" aria-label={`「${a.name}」を削除`}>
                        <Icon name="trash" size={15} />
                      </button>
                      <label className="switch" title={a.enabled ? '有効（クリックで停止）' : '停止中（クリックで有効化）'}>
                        <input type="checkbox" checked={a.enabled} onChange={() => toggle(a)} />
                        <span />
                      </label>
                    </span>
                  )}
                </div>
              ))}
            </div>
          )}
        </>
      )}
      {pick && <NewAutomationModal onClose={() => setPick(false)} defaultApp={appFilter} />}
    </div>
  )
}

function NewAutomationModal({ onClose, defaultApp }: { onClose: () => void; defaultApp: number | null }) {
  const { tid, apps } = useTenant()
  const manageable = (apps ?? []).filter((a) => a.perms.manage)
  const [appId, setAppId] = useState<number>(defaultApp ?? manageable[0]?.id ?? 0)
  const go = (bp: string) => navigate(`/t/${tid}/automations/new?app=${appId}&bp=${bp}`)
  return (
    <Modal title="自動化を作成" onClose={onClose} wide>
      <div className="stack">
        <label>
          対象のアプリ
          <select value={appId} onChange={(e) => setAppId(Number(e.target.value))}>
            {manageable.map((a) => (
              <option key={a.id} value={a.id}>
                {a.icon} {a.name}
              </option>
            ))}
          </select>
        </label>
        <div className="label-like">テンプレートから選ぶ</div>
        <div className="bp-grid">
          <button className="bp-card blank" onClick={() => go('')}>
            <Icon name="plus" />
            <b>空の自動化</b>
            <span className="muted small">トリガーとステップを自分で組み立てる</span>
          </button>
        </div>
        {BP_CATS.map((cat) => (
          <div key={cat} className="stack tight">
            <div className="bp-cat">{cat}</div>
            <div className="bp-grid">
              {BLUEPRINTS.filter((b) => b.cat === cat).map((b) => (
                <button key={b.key} className="bp-card" onClick={() => go(b.key)}>
                  <Icon name={b.icon} />
                  <b>{b.name}</b>
                  <span className="muted small">{b.desc}</span>
                </button>
              ))}
            </div>
          </div>
        ))}
      </div>
    </Modal>
  )
}

// ============================================================ エディター

type Draft = Omit<Automation, 'id' | 'created_by' | 'created_at' | 'updated_at' | 'last_run_at' | 'last_status' | 'run_count' | 'hook_url'>

/** React の制御入力にカーソル位置で文字を差し込む（変数チップ用） */
function insertAtCursor(el: HTMLInputElement | HTMLTextAreaElement, text: string) {
  const start = el.selectionStart ?? el.value.length
  const end = el.selectionEnd ?? el.value.length
  const next = el.value.slice(0, start) + text + el.value.slice(end)
  const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype
  Object.getOwnPropertyDescriptor(proto, 'value')?.set?.call(el, next)
  el.dispatchEvent(new Event('input', { bubbles: true }))
  el.focus()
  el.setSelectionRange(start + text.length, start + text.length)
}

export function AutomationEditor({ id, query }: { id: number | null; query: URLSearchParams }) {
  const { tid, apps, aiEnabled } = useTenant()
  const [saved, setSaved] = useState<Automation | null>(null)
  const [draft, setDraft] = useState<Draft | null>(null)
  const [app, setApp] = useState<AppDef | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  /** ステップを差し込む位置（null: ピッカーを閉じている） */
  const [inserting, setInserting] = useState<number | null>(null)
  const [runsKey, setRunsKey] = useState(0)
  const lastFocus = useRef<HTMLInputElement | HTMLTextAreaElement | null>(null)
  const saveRef = useRef<() => void>(() => {})
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
        e.preventDefault()
        saveRef.current()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  // 読み込み（既存 or 新規＋テンプレート）
  useEffect(() => {
    ;(async () => {
      if (id) {
        const a: Automation = await get(`/t/${tid}/automations/${id}`)
        setSaved(a)
        setDraft({ app_id: a.app_id, name: a.name, description: a.description, enabled: a.enabled, trigger: a.trigger, conditions: a.conditions, steps: a.steps })
      } else {
        const appId = Number(query.get('app'))
        const ap: AppDef = await get(`/t/${tid}/apps/${appId}`)
        const bp = BLUEPRINTS.find((b) => b.key === query.get('bp'))
        setDraft(bp ? bp.make(ap) : { app_id: appId, name: '新しい自動化', description: '', enabled: true, trigger: { type: 'record.created' }, conditions: [], steps: [] })
      }
    })().catch((e) => setError(errorMessage(e)))
  }, [tid, id, query])

  useEffect(() => {
    if (!draft?.app_id) return
    get<AppDef>(`/t/${tid}/apps/${draft.app_id}`).then(setApp).catch((e) => setError(errorMessage(e)))
  }, [tid, draft?.app_id])

  const dirty = useMemo(() => {
    if (!draft) return false
    if (!saved) return true
    const { app_id, name, description, enabled, trigger, conditions, steps } = saved
    return JSON.stringify({ app_id, name, description, enabled, trigger, conditions, steps }) !== JSON.stringify(draft)
  }, [draft, saved])

  if (error && !draft) return <ErrorBox error={error} />
  if (!draft || !app) return <Loading />

  const set = (p: Partial<Draft>) => setDraft({ ...draft, ...p })
  const trig = TRIGGERS.find((t) => t.type === draft.trigger.type)
  const recordBased = trig?.record ?? false
  const setStep = (i: number, s: Partial<Step>) => set({ steps: draft.steps.map((x, j) => (j === i ? { ...x, ...s } : x)) })
  // 並べ替え・挿入・削除のたびに {{steps.N.…}} の番号を付け直す
  const idx = draft.steps.map((_, j) => j)
  const moveStep = (i: number, d: number) => {
    const o: (number | Step)[] = [...idx]
    const [x] = o.splice(i, 1)
    o.splice(i + d, 0, x)
    set({ steps: reorderSteps(draft.steps, o) })
  }
  const removeStep = (i: number) => set({ steps: reorderSteps(draft.steps, idx.filter((j) => j !== i)) })
  const insertStep = (at: number, step: Step) => {
    const o: (number | Step)[] = [...idx]
    o.splice(at, 0, step)
    set({ steps: reorderSteps(draft.steps, o) })
  }
  const duplicateStep = (i: number) => insertStep(i + 1, { ...structuredClone(draft.steps[i]), name: draft.steps[i].name ? `${draft.steps[i].name}（コピー）` : '' })
  const issues = automationIssues(draft, aiEnabled, app)
  const stepIssues = (n: number) => issues.filter((x) => x.step === n)

  const save = async () => {
    if (saving || !dirty || draft.steps.length === 0) return
    setSaving(true)
    setError(null)
    try {
      const r: Automation = saved ? await put(`/t/${tid}/automations/${saved.id}`, draft) : await post(`/t/${tid}/automations`, draft)
      setSaved(r)
      setDraft({ app_id: r.app_id, name: r.name, description: r.description, enabled: r.enabled, trigger: r.trigger, conditions: r.conditions, steps: r.steps })
      toast.success('自動化を保存しました')
      if (!saved) navigate(`/t/${tid}/automations/${r.id}`)
    } catch (e) {
      setError(errorMessage(e))
    } finally {
      setSaving(false)
    }
  }
  saveRef.current = save
  const duplicateAll = async () => {
    if (!saved) return
    if (dirty && !(await confirmDialog({ title: '保存していない変更があります', message: '画面の内容（未保存の変更を含む）で複製します。元の自動化には反映されません。', confirmLabel: '複製する' }))) return
    try {
      const r: Automation = await post(`/t/${tid}/automations`, { ...draft, name: `${draft.name}（コピー）`.slice(0, 100), enabled: false })
      toast.success('複製しました（停止中）')
      navigate(`/t/${tid}/automations/${r.id}`)
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }
  const remove = async () => {
    if (!saved) return
    if (!(await confirmDialog({ title: `自動化「${saved.name}」を削除しますか？`, message: '実行履歴も削除されます。', confirmLabel: '削除する', danger: true }))) return
    await del(`/t/${tid}/automations/${saved.id}`)
    toast.success('削除しました')
    navigate(`/t/${tid}/automations`)
  }

  // 変数の候補
  const vars: { label: string; value: string }[] = [
    ...(recordBased || draft.trigger.type === 'record.deleted'
      ? [
          ...app.fields.filter((f) => f.type !== 'section' && f.type !== 'related').map((f) => ({ label: f.label, value: `{{record.${f.code}}}` })),
          { label: 'レコード番号', value: '{{record.$id}}' },
          ...(app.settings.workflow.enabled ? [{ label: 'ステータス', value: '{{record.$status}}' }] : []),
        ]
      : []),
    ...(draft.trigger.type === 'webhook' ? [{ label: '受信した値', value: '{{trigger.body.項目名}}' }] : []),
    { label: '今日', value: '{{today}}' },
    { label: '現在日時', value: '{{now}}' },
    { label: 'アプリ名', value: '{{app.name}}' },
    ...draft.steps.flatMap((s, i) => {
      const n = i + 1
      const out: Record<string, [string, string][]> = {
        ai: [['AIの回答', 'text']],
        http_request: [['応答', 'body'], ['ステータス', 'status']],
        create_record: [['作成した番号', 'record_id']],
        count_records: [['件数', 'count']],
        connector: [['応答', 'body'], ['テキスト（MCP）', 'text'], ['JSON（MCP）', 'json']],
      }
      return (out[s.type] ?? []).map(([l, k]) => ({ label: `ステップ${n}: ${l}`, value: `{{steps.${n}.${k}}}` }))
    }),
  ]

  return (
    <div
      className="page wide"
      onFocusCapture={(e) => {
        const t = e.target as HTMLElement
        if ((t instanceof HTMLInputElement && (t.type === 'text' || t.type === 'url' || t.type === '')) || t instanceof HTMLTextAreaElement) {
          if (t.closest('.flow')) lastFocus.current = t as HTMLInputElement
        }
      }}
    >
      <div className="breadcrumb">
        <a href={`#/t/${tid}/automations`}>自動化</a> › {saved?.name ?? '新規'}
      </div>
      <div className="page-head">
        <input className="title-input" value={draft.name} onChange={(e) => set({ name: e.target.value })} aria-label="自動化の名前" maxLength={100} />
        <div className="row wrap">
          <label className="switch-label">
            <span className="switch">
              <input type="checkbox" checked={draft.enabled} onChange={(e) => set({ enabled: e.target.checked })} />
              <span />
            </span>
            {draft.enabled ? '有効' : '停止中'}
          </label>
          {saved && (
            <button className="btn ghost" onClick={duplicateAll} title="この内容をもとに別の自動化を作る（停止中で作成）">
              <Icon name="copy" size={16} /> 複製
            </button>
          )}
          {saved && (
            <button className="btn ghost danger" onClick={remove}>
              <Icon name="trash" size={16} /> 削除
            </button>
          )}
          <button className="btn primary" onClick={save} disabled={saving || !dirty || draft.steps.length === 0} title="Ctrl+S でも保存できます">
            {saving ? '保存中…' : dirty ? '保存' : '保存済み'}
          </button>
        </div>
      </div>
      <textarea
        className="auto-desc"
        rows={draft.description ? 2 : 1}
        value={draft.description}
        maxLength={1000}
        onChange={(e) => set({ description: e.target.value })}
        placeholder="メモ（何のための自動化か、担当者、注意点など）"
        aria-label="自動化の説明"
      />
      <ErrorBox error={error} />

      <div className="auto-layout">
        <div className="flow">
          {/* ---- トリガー ---- */}
          <section className="flow-card trigger">
            <div className="flow-head">
              <span className="flow-kind">トリガー</span>
              <select
                value={app.id}
                onChange={(e) => set({ app_id: Number(e.target.value), conditions: [], steps: [] })}
                disabled={!!saved}
                aria-label="対象アプリ"
                title={saved ? '保存後は対象アプリを変更できません' : ''}
              >
                {(apps ?? [])
                  .filter((a) => a.perms.manage)
                  .map((a) => (
                    <option key={a.id} value={a.id}>
                      {a.icon} {a.name}
                    </option>
                  ))}
              </select>
            </div>
            <div className="trigger-grid">
              {TRIGGERS.map((t) => (
                <button
                  key={t.type}
                  className={'trigger-opt' + (draft.trigger.type === t.type ? ' selected' : '')}
                  onClick={() => set({ trigger: { type: t.type, mode: draft.trigger.mode, ...(t.type === 'schedule' ? { at: '09:00' } : {}) } })}
                >
                  <Icon name={t.icon} size={16} />
                  <span>
                    <b>{t.label}</b>
                    <span className="muted small">{t.desc}</span>
                  </span>
                </button>
              ))}
            </div>
            <TriggerOptions app={app} trigger={draft.trigger} onChange={(trigger) => set({ trigger: { ...trigger, mode: draft.trigger.mode } })} hookUrl={saved?.hook_url ?? null} />
            <label className="inline-field small mode-row" title="Home Assistant の実行モードに相当">
              <span className="muted">同時に起動されたとき</span>
              <select value={draft.trigger.mode ?? 'parallel'} onChange={(e) => set({ trigger: { ...draft.trigger, mode: e.target.value === 'single' ? 'single' : null } })}>
                <option value="parallel">毎回すぐ実行する</option>
                <option value="single">実行中なら新しい実行をスキップ</option>
              </select>
            </label>
          </section>

          {/* ---- 条件 ---- */}
          {recordBased && (
            <section className="flow-card">
              <div className="flow-head">
                <span className="flow-kind">条件（任意）</span>
                <span className="muted small">すべて満たすときだけ実行</span>
              </div>
              <FilterEditor app={app} value={draft.conditions} onChange={(conditions: Condition[]) => set({ conditions })} />
            </section>
          )}

          {/* ---- ステップ ---- */}
          {draft.steps.map((s, i) => (
            <div key={i} className="flow-item">
            {inserting === i ? (
              <StepPicker recordBased={recordBased} onPick={(st) => (insertStep(i, st), setInserting(null))} onCancel={() => setInserting(null)} />
            ) : (
              <button className="flow-insert" onClick={() => setInserting(i)} title={`ステップ${i + 1}の前に追加`} aria-label={`ステップ${i + 1}の前にステップを追加`}>
                <Icon name="plus" size={13} />
              </button>
            )}
            <section id={`step-${i + 1}`} className={'flow-card step' + (s.disabled ? ' step-off' : '') + (stepIssues(i + 1).some((x) => x.level === 'error') ? ' invalid-card' : '')}>
              <div className="flow-head">
                <span className="step-num">{i + 1}</span>
                <Icon name={STEPS.find((x) => x.type === s.type)?.icon ?? 'zap'} size={16} />
                <input className="step-name" value={s.name} placeholder={STEPS.find((x) => x.type === s.type)?.label} onChange={(e) => setStep(i, { name: e.target.value })} />
                {s.disabled && <span className="tag">無効化中</span>}
                <label className="switch small-switch" title={s.disabled ? 'このステップは飛ばします（クリックで有効化）' : '有効（クリックで一時的に無効化）'}>
                  <input type="checkbox" checked={!s.disabled} onChange={(e) => setStep(i, { disabled: !e.target.checked || undefined })} aria-label={`ステップ${i + 1}を実行する`} />
                  <span />
                </label>
                <button className="icon-btn" onClick={() => duplicateStep(i)} title="このステップを複製" aria-label="複製">
                  <Icon name="copy" size={15} />
                </button>
                <button className="icon-btn" onClick={() => moveStep(i, -1)} disabled={i === 0} aria-label="上へ">
                  <Icon name="arrowUp" size={15} />
                </button>
                <button className="icon-btn" onClick={() => moveStep(i, 1)} disabled={i === draft.steps.length - 1} aria-label="下へ">
                  <Icon name="arrowDown" size={15} />
                </button>
                <button className="icon-btn" onClick={() => removeStep(i)} aria-label="削除">
                  <Icon name="x" size={15} />
                </button>
              </div>
              {stepIssues(i + 1).map((x) => (
                <p key={x.text} className={(x.level === 'error' ? 'field-error' : 'warn-text') + ' small'}>
                  {x.text.replace(/^ステップ\d+: /, '')}
                </p>
              ))}
              <StepConfig step={s} app={app} recordBased={recordBased} aiEnabled={aiEnabled} onChange={(config) => setStep(i, { config })} />
              <details className="step-adv" open={!!(s.when?.length || s.retries)}>
                <summary>
                  詳細設定
                  {s.when?.length ? <span className="tag">実行条件 {s.when.length}</span> : null}
                  {s.retries ? <span className="tag">再試行 {s.retries}回</span> : null}
                  {s.continue_on_error ? <span className="tag">失敗しても続行</span> : null}
                </summary>
                {recordBased && (
                  <div className="step-adv-row">
                    <span className="muted small">このステップを実行する条件（満たさなければ、このステップだけ飛ばします）</span>
                    <FilterEditor app={app} value={s.when ?? []} onChange={(when: Condition[]) => setStep(i, { when })} />
                  </div>
                )}
                <div className="step-adv-opts small">
                  <label className="inline-field">
                    失敗したら
                    <select value={s.retries ?? 0} onChange={(e) => setStep(i, { retries: Number(e.target.value) })}>
                      {[0, 1, 2, 3, 4, 5].map((n) => (
                        <option key={n} value={n}>
                          {n === 0 ? '再試行しない' : `${n}回まで再試行`}
                        </option>
                      ))}
                    </select>
                  </label>
                  {!!s.retries && (
                    <label className="inline-field">
                      間隔
                      <input type="number" min={0} max={300} value={s.retry_delay ?? 0} onChange={(e) => setStep(i, { retry_delay: Math.max(0, Math.min(300, Number(e.target.value))) })} style={{ width: 70 }} /> 秒
                    </label>
                  )}
                  <label className="check">
                    <input type="checkbox" checked={!!s.continue_on_error} onChange={(e) => setStep(i, { continue_on_error: e.target.checked })} /> 失敗しても次のステップに進む
                  </label>
                </div>
              </details>
            </section>
            </div>
          ))}

          <div className="flow-add">
            {inserting === draft.steps.length ? (
              <StepPicker recordBased={recordBased} onPick={(st) => (insertStep(draft.steps.length, st), setInserting(null))} onCancel={() => setInserting(null)} />
            ) : (
              <button className="btn" onClick={() => setInserting(draft.steps.length)}>
                <Icon name="plus" size={16} /> ステップを追加
              </button>
            )}
          </div>
        </div>

        <aside className="auto-side">
          <div className={'panel check-panel' + (issues.some((x) => x.level === 'error') ? ' has-error' : issues.length ? ' has-warn' : ' ok')}>
            <h3>設定のチェック</h3>
            {issues.length === 0 ? (
              <p className="small ok-text">
                <Icon name="check" size={14} /> このまま動かせる状態です
              </p>
            ) : (
              <ul className="issue-list">
                {issues.map((x) => (
                  <li key={x.text} className={x.level}>
                    {x.step ? (
                      <button className="link-btn" onClick={() => document.getElementById(`step-${x.step}`)?.scrollIntoView({ behavior: 'smooth', block: 'center' })}>
                        {x.text}
                      </button>
                    ) : (
                      x.text
                    )}
                  </li>
                ))}
              </ul>
            )}
          </div>
          <div className="panel">
            <h3>変数</h3>
            <p className="muted small">クリックすると、最後に選んだ入力欄に差し込みます。</p>
            <div className="var-chips">
              {vars.map((v) => (
                <button
                  key={v.value}
                  className="var-chip"
                  title={v.value}
                  onClick={() => {
                    if (lastFocus.current && document.body.contains(lastFocus.current)) insertAtCursor(lastFocus.current, v.value)
                    else navigator.clipboard?.writeText(v.value).then(() => toast.info(`${v.value} をコピーしました`))
                  }}
                >
                  {v.label}
                </button>
              ))}
            </div>
          </div>
          {saved && <TestPanel auto={saved} dirty={dirty} onRun={() => setRunsKey((k) => k + 1)} />}
          {saved && <RecentRuns key={runsKey} automationId={saved.id} />}
        </aside>
      </div>
    </div>
  )
}

function StepPicker({ recordBased, onPick, onCancel }: { recordBased: boolean; onPick: (s: Step) => void; onCancel: () => void }) {
  return (
    <div className="step-picker">
      {STEPS.filter((s) => !s.record || recordBased).map((s) => (
        <button key={s.type} onClick={() => onPick({ type: s.type, name: '', config: defaultConfig(s.type) })}>
          <Icon name={s.icon} />
          <span>
            <b>{s.label}</b>
            <span className="muted small">{s.desc}</span>
          </span>
        </button>
      ))}
      <button className="ghost-cancel" onClick={onCancel}>
        キャンセル
      </button>
    </div>
  )
}

function defaultConfig(type: string): any {
  switch (type) {
    case 'filter':
      return { conditions: [] }
    case 'update_record':
    case 'create_record':
      return { values: {} }
    case 'notify':
      return { to: ['creator'], title: '', body: '' }
    case 'http_request':
      return { method: 'POST', url: '', headers: {}, body: { text: '' } }
    case 'ai':
      return { prompt: '', save_to: '' }
    case 'count_records':
      return { filters: [] }
    case 'connector':
      return { op: '', args: {} }
    default:
      return {}
  }
}

function TriggerOptions({ app, trigger, onChange, hookUrl }: { app: AppDef; trigger: Trigger; onChange: (t: Trigger) => void; hookUrl: string | null }) {
  const fields = app.fields.filter((f) => f.type !== 'section' && f.type !== 'related')
  if (trigger.type === 'record.updated')
    return (
      <div className="sub-panel stack">
        <span className="small">この項目のどれかが変わったときだけ（未選択ならすべての更新）</span>
        <div className="col-picker">
          {fields.map((f) => {
            const on = trigger.fields?.includes(f.code)
            return (
              <button key={f.code} className={on ? 'selected' : ''} onClick={() => onChange({ ...trigger, fields: on ? trigger.fields!.filter((x) => x !== f.code) : [...(trigger.fields ?? []), f.code] })}>
                {f.label}
              </button>
            )
          })}
        </div>
      </div>
    )
  if (trigger.type === 'record.status')
    return (
      <div className="sub-panel">
        <label>
          変わった先のステータス
          <select value={trigger.to_status ?? ''} onChange={(e) => onChange({ ...trigger, to_status: e.target.value || null })}>
            <option value="">どのステータスでも</option>
            {app.settings.workflow.statuses.map((s) => (
              <option key={s.name}>{s.name}</option>
            ))}
          </select>
        </label>
        {!app.settings.workflow.enabled && <p className="warn-text">このアプリはプロセス管理が無効です</p>}
      </div>
    )
  if (trigger.type === 'schedule')
    return (
      <div className="sub-panel row wrap">
        <label className="check">
          <input type="radio" checked={!!trigger.at} onChange={() => onChange({ type: 'schedule', at: '09:00' })} /> 時刻を指定
        </label>
        {trigger.at && <input type="time" value={trigger.at} onChange={(e) => onChange({ ...trigger, at: e.target.value })} />}
        {trigger.at && (
          <span className="day-picker" role="group" aria-label="曜日">
            {WEEK.map((w, i) => {
              const d = i + 1
              const on = trigger.days?.includes(d)
              return (
                <button key={d} type="button" className={on ? 'selected' : ''} aria-pressed={!!on} onClick={() => onChange({ ...trigger, days: on ? trigger.days!.filter((x) => x !== d) : [...(trigger.days ?? []), d].sort() })}>
                  {w}
                </button>
              )
            })}
            <button type="button" className="link-btn small" onClick={() => onChange({ ...trigger, days: [1, 2, 3, 4, 5] })}>平日のみ</button>
            <span className="muted small">{daysLabel(trigger.days)}</span>
          </span>
        )}
        <label className="check">
          <input type="radio" checked={!trigger.at} onChange={() => onChange({ type: 'schedule', every_minutes: 60 })} /> 一定間隔
        </label>
        {!trigger.at && (
          <span className="row tight">
            <input type="number" min={5} max={10080} value={trigger.every_minutes ?? 60} onChange={(e) => onChange({ type: 'schedule', every_minutes: Number(e.target.value) })} style={{ width: 90 }} /> 分ごと
          </span>
        )}
      </div>
    )
  if (trigger.type === 'webhook')
    return (
      <div className="sub-panel stack">
        {hookUrl ? (
          <>
            <span className="small">この URL に JSON を POST すると実行されます。受け取った値は {'{{trigger.body.名前}}'} で使えます。</span>
            <CopyField value={hookUrl} />
            <code className="block-code">{`curl -X POST -H "Content-Type: application/json" -d '{"name":"山田"}' ${hookUrl}`}</code>
          </>
        ) : (
          <span className="small muted">保存すると専用の URL が発行されます。</span>
        )}
      </div>
    )
  if (trigger.type === 'manual') return <div className="sub-panel small muted">レコード詳細画面の上部に「▶ {'名前'}」ボタンが表示されます（編集権限のある人が実行できます）。</div>
  return null
}

export function CopyField({ value }: { value: string }) {
  return (
    <div className="copy-field">
      <code>{value}</code>
      <button
        className="btn small"
        onClick={() =>
          navigator.clipboard
            .writeText(value)
            .then(() => toast.success('コピーしました'))
            .catch(() => toast.error('コピーできませんでした'))
        }
      >
        <Icon name="copy" size={14} /> コピー
      </button>
    </div>
  )
}

function ValueRows({ fields, values, onChange }: { fields: Field[]; values: Record<string, any>; onChange: (v: Record<string, any>) => void }) {
  const editable = fields.filter((f) => !['section', 'related', 'calc', 'file'].includes(f.type))
  const entries = Object.entries(values ?? {})
  const unused = editable.filter((f) => !(f.code in (values ?? {})))
  return (
    <div className="stack tight">
      {entries.map(([code, v]) => {
        const f = editable.find((x) => x.code === code)
        return (
          <div key={code} className="value-row">
            <span className="value-label">{f?.label ?? code}</span>
            {f && (f.type === 'dropdown' || f.type === 'radio') && !String(v).includes('{{') ? (
              <select value={String(v ?? '')} onChange={(e) => onChange({ ...values, [code]: e.target.value })}>
                <option value=""></option>
                {f.options?.map((o) => (
                  <option key={o}>{o}</option>
                ))}
              </select>
            ) : (
              <input type="text" value={typeof v === 'string' ? v : JSON.stringify(v)} placeholder="値 または {{変数}}" onChange={(e) => onChange({ ...values, [code]: e.target.value })} />
            )}
            <button
              className="icon-btn"
              onClick={() => {
                const n = { ...values }
                delete n[code]
                onChange(n)
              }}
              aria-label="削除"
            >
              <Icon name="x" size={14} />
            </button>
          </div>
        )
      })}
      {unused.length > 0 && (
        <select value="" onChange={(e) => e.target.value && onChange({ ...values, [e.target.value]: '' })} className="add-select">
          <option value="">＋ 項目を追加</option>
          {unused.map((f) => (
            <option key={f.code} value={f.code}>
              {f.label}
            </option>
          ))}
        </select>
      )}
    </div>
  )
}

function StepConfig({ step, app, recordBased, aiEnabled, onChange }: { step: Step; app: AppDef; recordBased: boolean; aiEnabled: boolean; onChange: (c: any) => void }) {
  const { tid, apps, members, groups } = useTenant()
  const c = step.config ?? {}
  const set = (p: any) => onChange({ ...c, ...p })
  const [target, setTarget] = useState<AppDef | null>(null)
  const targetId = c.app_id ?? app.id
  useEffect(() => {
    if (step.type !== 'create_record' && step.type !== 'count_records') return
    if (targetId === app.id) return setTarget(app)
    get<AppDef>(`/t/${tid}/apps/${targetId}`).then(setTarget).catch(() => setTarget(null))
  }, [step.type, targetId, app, tid])

  const needRecord = STEPS.find((s) => s.type === step.type)?.record && !recordBased
  const warn = needRecord ? <p className="field-error small">このトリガーには対象レコードが無いため、このステップは使えません</p> : null

  switch (step.type) {
    case 'filter':
      return (
        <>
          {warn}
          <FilterEditor app={app} value={c.conditions ?? []} onChange={(conditions) => set({ conditions })} />
        </>
      )
    case 'update_record':
      return (
        <>
          {warn}
          <ValueRows fields={app.fields} values={c.values} onChange={(values) => set({ values })} />
        </>
      )
    case 'create_record':
      return (
        <div className="stack tight">
          <label className="inline-label">
            作成先
            <select value={targetId} onChange={(e) => set({ app_id: Number(e.target.value), values: {} })}>
              {(apps ?? [])
                .filter((a) => a.perms.add)
                .map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.icon} {a.name}
                  </option>
                ))}
            </select>
          </label>
          {target && <ValueRows fields={target.fields} values={c.values} onChange={(values) => set({ values })} />}
        </div>
      )
    case 'add_comment':
      return (
        <>
          {warn}
          <textarea rows={3} value={c.body ?? ''} onChange={(e) => set({ body: e.target.value })} placeholder="コメント本文（{{record.項目}} などを使えます）" />
        </>
      )
    case 'notify': {
      const to: string[] = c.to ?? []
      const toggle = (v: string) => set({ to: to.includes(v) ? to.filter((x) => x !== v) : [...to, v] })
      return (
        <div className="stack tight">
          <div className="row wrap">
            <label className="check small">
              <input type="checkbox" checked={to.includes('all')} onChange={() => toggle('all')} /> メンバー全員
            </label>
            <label className="check small">
              <input type="checkbox" checked={to.includes('admins')} onChange={() => toggle('admins')} /> 管理者
            </label>
            {recordBased && (
              <>
                <label className="check small">
                  <input type="checkbox" checked={to.includes('creator')} onChange={() => toggle('creator')} /> 作成者
                </label>
                <label className="check small">
                  <input type="checkbox" checked={to.includes('assignees')} onChange={() => toggle('assignees')} /> 作業者
                </label>
                {app.fields
                  .filter((f) => f.type === 'user')
                  .map((f) => (
                    <label key={f.code} className="check small">
                      <input type="checkbox" checked={to.includes(`field:${f.code}`)} onChange={() => toggle(`field:${f.code}`)} /> {f.label}
                    </label>
                  ))}
              </>
            )}
            <select value="" onChange={(e) => e.target.value && !to.includes(e.target.value) && set({ to: [...to, e.target.value] })} className="add-select">
              <option value="">＋ ユーザー・グループ</option>
              {members.map((m) => (
                <option key={m.id} value={`user:${m.id}`}>
                  {m.name}
                </option>
              ))}
              {groups.map((g) => (
                <option key={g.id} value={`group:${g.id}`}>
                  グループ: {g.name}
                </option>
              ))}
            </select>
          </div>
          <div className="chips">
            {to
              .filter((t) => t.startsWith('user:') || t.startsWith('group:'))
              .map((t) => (
                <span key={t} className="chip">
                  {t.startsWith('user:') ? members.find((m) => `user:${m.id}` === t)?.name : `グループ: ${groups.find((g) => `group:${g.id}` === t)?.name}`}
                  <button className="link-btn" onClick={() => toggle(t)}>
                    ✕
                  </button>
                </span>
              ))}
          </div>
          <input type="text" value={c.title ?? ''} onChange={(e) => set({ title: e.target.value })} placeholder="件名" />
          <textarea rows={2} value={c.body ?? ''} onChange={(e) => set({ body: e.target.value })} placeholder="本文（任意）" />
        </div>
      )
    }
    case 'http_request': {
      const bodyText = typeof c.body === 'string' ? c.body : JSON.stringify(c.body ?? {}, null, 2)
      return (
        <div className="stack tight">
          <div className="row tight">
            <select value={c.method ?? 'POST'} onChange={(e) => set({ method: e.target.value })} style={{ width: 100 }}>
              {['POST', 'GET', 'PUT', 'PATCH', 'DELETE'].map((m) => (
                <option key={m}>{m}</option>
              ))}
            </select>
            <input type="url" className="grow" value={c.url ?? ''} onChange={(e) => set({ url: e.target.value })} placeholder="https://hooks.slack.com/services/..." />
          </div>
          <details>
            <summary className="small">ヘッダー（{Object.keys(c.headers ?? {}).length}）</summary>
            <ValueHeaders value={c.headers ?? {}} onChange={(headers) => set({ headers })} />
          </details>
          <textarea
            rows={4}
            className="mono"
            defaultValue={bodyText}
            onBlur={(e) => {
              const t = e.target.value
              try {
                set({ body: JSON.parse(t) })
              } catch {
                set({ body: t })
              }
            }}
            placeholder='{"text": "{{record.件名}}"}'
          />
          <span className="help">本文は JSON（またはテキスト）。値の中で {'{{変数}}'} が使えます。Slack なら {'{"text": "..."}'}</span>
        </div>
      )
    }
    case 'ai':
      return (
        <div className="stack tight">
          {!aiEnabled && (
            <p className="warn-text">
              AI 連携が未設定です。<a href={`#/t/${tid}/admin?tab=ai`}>管理 → AI 設定</a>（OpenAI・Claude・ローカルの Ollama など）
            </p>
          )}
          <textarea rows={4} value={c.prompt ?? ''} onChange={(e) => set({ prompt: e.target.value })} placeholder="例: 次の問い合わせを「請求」「技術」「その他」で分類してください: {{record.内容}}" />
          {recordBased && (
            <label className="inline-label">
              回答を保存する項目
              <select value={c.save_to ?? ''} onChange={(e) => set({ save_to: e.target.value })}>
                <option value="">保存しない（後のステップで {'{{steps.N.text}}'} として使う）</option>
                {app.fields
                  .filter((f) => ['text', 'textarea', 'dropdown', 'radio', 'number', 'date'].includes(f.type))
                  .map((f) => (
                    <option key={f.code} value={f.code}>
                      {f.label}
                    </option>
                  ))}
              </select>
            </label>
          )}
          <details>
            <summary className="small">詳細設定</summary>
            <div className="stack tight">
              <textarea rows={2} value={c.system ?? ''} onChange={(e) => set({ system: e.target.value })} placeholder="システムプロンプト（任意）" />
              <label className="check small">
                <input type="checkbox" checked={!!c.json} onChange={(e) => set({ json: e.target.checked })} /> 回答を JSON として解釈する（{'{{steps.N.json.キー}}'}）
              </label>
            </div>
          </details>
        </div>
      )
    case 'run_action':
      return (
        <>
          {warn}
          {!app.settings.workflow.enabled ? (
            <p className="warn-text">このアプリはプロセス管理が無効です</p>
          ) : (
            <select value={c.action_id ?? ''} onChange={(e) => set({ action_id: e.target.value })}>
              <option value="">アクションを選択</option>
              {app.settings.workflow.actions.map((a) => (
                <option key={a.id} value={a.id}>
                  {a.name}（{a.from} → {a.to}）
                </option>
              ))}
            </select>
          )}
        </>
      )
    case 'connector':
      return <ConnectorStepConfig config={c} onChange={onChange} />
    case 'count_records':
      return (
        <div className="stack tight">
          <label className="inline-label">
            数えるアプリ
            <select value={targetId} onChange={(e) => set({ app_id: Number(e.target.value), filters: [] })}>
              {(apps ?? []).map((a) => (
                <option key={a.id} value={a.id}>
                  {a.icon} {a.name}
                </option>
              ))}
            </select>
          </label>
          {target && <FilterEditor app={target} value={c.filters ?? []} onChange={(filters) => set({ filters })} />}
        </div>
      )
  }
  return null
}

function ValueHeaders({ value, onChange }: { value: Record<string, string>; onChange: (v: Record<string, string>) => void }) {
  const [k, setK] = useState('')
  return (
    <div className="stack tight">
      {Object.entries(value).map(([key, v]) => (
        <div key={key} className="value-row">
          <span className="value-label mono">{key}</span>
          <input type="text" value={v} onChange={(e) => onChange({ ...value, [key]: e.target.value })} />
          <button
            className="icon-btn"
            onClick={() => {
              const n = { ...value }
              delete n[key]
              onChange(n)
            }}
          >
            <Icon name="x" size={14} />
          </button>
        </div>
      ))}
      <div className="row tight">
        <input type="text" value={k} onChange={(e) => setK(e.target.value)} placeholder="Authorization" />
        <button className="btn small" disabled={!k.trim()} onClick={() => (onChange({ ...value, [k.trim()]: '' }), setK(''))}>
          追加
        </button>
      </div>
    </div>
  )
}

// ============================================================ テスト・実行履歴

function TestPanel({ auto, dirty, onRun }: { auto: Automation; dirty: boolean; onRun: () => void }) {
  const { tid } = useTenant()
  const recordBased = TRIGGERS.find((t) => t.type === auto.trigger.type)?.record
  const [rid, setRid] = useState('')
  const [body, setBody] = useState('{\n  "name": "テスト"\n}')
  const [busy, setBusy] = useState(false)
  const [run, setRun] = useState<RunLog | null>(null)
  const go = async () => {
    setBusy(true)
    try {
      let b: unknown = undefined
      if (auto.trigger.type === 'webhook') b = JSON.parse(body)
      const r: RunLog = await post(`/t/${tid}/automations/${auto.id}/run`, { record_id: rid ? Number(rid) : null, body: b })
      setRun(r)
      onRun()
      if (r.status === 'success') toast.success('テスト実行に成功しました')
      else if (r.status === 'failed') toast.error('テスト実行が失敗しました')
    } catch (e) {
      toast.error(errorMessage(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="panel stack tight">
      <h3>テスト実行</h3>
      <p className="muted small">実際にデータを変更・送信します。</p>
      {recordBased && <input type="number" value={rid} onChange={(e) => setRid(e.target.value)} placeholder="対象のレコード番号" />}
      {auto.trigger.type === 'webhook' && <textarea rows={3} className="mono" value={body} onChange={(e) => setBody(e.target.value)} />}
      <button className="btn primary" onClick={go} disabled={busy || dirty} title={dirty ? '保存してから実行できます' : ''}>
        <Icon name="zap" size={16} /> {busy ? '実行中…' : '今すぐ実行'}
      </button>
      {run && <RunView run={run} />}
    </div>
  )
}

function RecentRuns({ automationId }: { automationId: number }) {
  const { tid } = useTenant()
  const [runs, setRuns] = useState<RunLog[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [open, setOpen] = useState<number | null>(null)
  const load = useCallback(() => {
    setError(null)
    get(`/t/${tid}/automation-runs?automation_id=${automationId}`)
      .then((r) => setRuns(r.runs))
      .catch((e) => setError(errorMessage(e)))
  }, [tid, automationId])
  useEffect(() => {
    load()
    const t = setInterval(load, 10000)
    return () => clearInterval(t)
  }, [load])
  return (
    <div className="panel">
      <div className="row">
        <h3 className="grow">実行履歴</h3>
        <button className="icon-btn" onClick={load} aria-label="更新">
          <Icon name="history" size={15} />
        </button>
      </div>
      <ErrorBox error={error} onRetry={load} />
      {runs === null ? (
        !error && <Loading />
      ) : runs.length === 0 ? (
        <p className="muted small">まだ実行されていません</p>
      ) : (
        <ul className="run-list">
          {runs.slice(0, 15).map((r) => (
            <li key={r.id}>
              <button onClick={() => setOpen(r.id)}>
                <StatusBadge status={r.status} />
                <span className="grow small">
                  {EVENT_LABEL[r.event] ?? r.event}
                  {r.record_id ? ` #${r.record_id}` : ''}
                </span>
                <span className="muted small">{fmtRelative(r.started_at)}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
      {open && <RunModal runId={open} onClose={() => setOpen(null)} />}
    </div>
  )
}

export function RunModal({ runId, onClose }: { runId: number; onClose: () => void }) {
  const { tid } = useTenant()
  const [run, setRun] = useState<RunLog | null>(null)
  const [error, setError] = useState<string | null>(null)
  const load = useCallback(() => {
    setError(null)
    get(`/t/${tid}/automation-runs/${runId}`)
      .then(setRun)
      .catch((e) => setError(errorMessage(e)))
  }, [tid, runId])
  useEffect(load, [load])
  return (
    <Modal title={`実行 #${run?.id ?? runId}`} onClose={onClose} wide>
      {error ? <ErrorBox error={error} onRetry={load} /> : run ? <RunView run={run} onReplace={setRun} /> : <Loading />}
    </Modal>
  )
}

/** Prefect 風の実行タイムライン */
export function RunView({ run, onReplace }: { run: RunLog; onReplace?: (r: RunLog) => void }) {
  const { tid } = useTenant()
  const [busy, setBusy] = useState(false)
  const rerun = async () => {
    setBusy(true)
    try {
      const r: RunLog = await post(`/t/${tid}/automation-runs/${run.id}/rerun`)
      toast.success(r.status === 'success' ? 'もう一度実行しました' : `再実行の結果: ${r.status}`)
      onReplace?.(r)
    } catch (e) {
      toast.error(errorMessage(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="run-view">
      <div className="row wrap small">
        <StatusBadge status={run.status} />
        <span>{EVENT_LABEL[run.event] ?? run.event}</span>
        {run.record_id && run.app_id && <a href={`#/t/${tid}/apps/${run.app_id}/records/${run.record_id}`}>レコード #{run.record_id}</a>}
        <span className="muted">{fmtDateTime(run.started_at)}</span>
        {run.duration_ms !== null && <span className="muted">{run.duration_ms} ms</span>}
        {onReplace && run.status !== 'running' && (
          <button className="btn small" onClick={rerun} disabled={busy} title="同じ対象でもう一度実行します（Prefect / n8n の Retry）">
            <Icon name="history" size={14} /> {busy ? '実行中…' : 'もう一度実行'}
          </button>
        )}
      </div>
      {run.error && <div className={run.status === 'skipped' ? 'info-box small' : 'error-box small'}>{run.error}</div>}
      <ol className="timeline">
        {(run.steps ?? []).map((s) => (
          <li key={s.index} className={s.status}>
            <div className="row tight">
              <span className="tl-dot" />
              <b className="grow">
                {s.index}. {s.name}
              </b>
              {(s.attempts ?? 1) > 1 && <span className="tag">{s.attempts}回目で{s.status === 'success' ? '成功' : '失敗'}</span>}
              <span className="muted small">{s.ms} ms</span>
            </div>
            {s.error && <div className={(s.status === 'skipped' ? 'muted' : 'field-error') + ' small pre'}>{s.error}</div>}
            {s.output !== undefined && s.output !== null && (
              <details>
                <summary className="small muted">出力</summary>
                <pre className="output">{typeof s.output === 'string' ? s.output : JSON.stringify(s.output, null, 2)}</pre>
              </details>
            )}
          </li>
        ))}
      </ol>
    </div>
  )
}
