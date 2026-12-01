import type { AppSettings, Condition, Field, Values, ViewDef } from './types'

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

export interface Template {
  key: string
  name: string
  icon: string
  description: string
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

const everyone = [{ type: 'everyone' as const, view: true, add: true, edit: true, delete: true, manage: false }]

export const TEMPLATES: Template[] = [
  {
    key: 'blank',
    name: '空のアプリ',
    icon: '📄',
    description: 'フォームを一から作成します',
    fields: [],
  },
  {
    key: 'daily',
    name: '日報（提出・上長確認つき）',
    icon: '📝',
    description: '作業明細と合計時間、提出 → 上長確認 / 差し戻し、未提出リマインドまで揃った日報',
    highlights: ['日付・報告者は自動入力', '作業明細から合計時間を自動計算', '提出 → 上長が確認 / 差し戻し', '今日の日報・自分の日報・確認待ち・カレンダー', '平日17:30に提出リマインド'],
    fields: [
      { code: 'sec_basic', label: '基本情報', type: 'section' },
      { code: 'report_date', label: '日付', type: 'date', required: true, width: 'half', default: '$today' },
      { code: 'reporter', label: '報告者', type: 'user', required: true, width: 'half', default: '$me' },
      { code: 'department', label: '部署', type: 'dropdown', options: ['営業部', '工事部', '設計部', '総務部', 'その他'], width: 'half' },
      { code: 'place', label: '主な現場・訪問先', type: 'text', width: 'half', help: '複数ある場合は代表的なものを1つ' },
      { code: 'sec_work', label: '本日の作業', type: 'section' },
      {
        code: 'items',
        label: '作業明細',
        type: 'table',
        fields: [
          { code: 'project', label: '案件・現場', type: 'text', required: true },
          { code: 'task', label: '作業内容', type: 'text' },
          { code: 'hours', label: '時間', type: 'number', unit: 'h', decimals: 1 },
        ],
      },
      { code: 'total_hours', label: '合計作業時間', type: 'calc', expression: 'items.hours', unit: '時間', decimals: 1, width: 'half' },
      { code: 'achievements', label: '本日の成果', type: 'textarea', required: true, help: '完了したこと・進んだことを具体的に' },
      { code: 'tomorrow', label: '明日の予定', type: 'textarea' },
      { code: 'issues', label: '課題・相談したいこと', type: 'textarea' },
      { code: 'photos', label: '写真・資料', type: 'file' },
      { code: 'sec_check', label: '上長確認', type: 'section' },
      { code: 'approver', label: '確認者（上長）', type: 'user', required: true, width: 'half' },
      { code: 'checked_at', label: '確認日時', type: 'datetime', width: 'half', help: '確認済みにすると自動で入ります' },
      { code: 'feedback', label: '上長コメント', type: 'textarea', help: '差し戻すときは理由を書いてください' },
    ],
    settings: {
      title_field: 'report_date',
      record_access: 'all',
      workflow: {
        enabled: true,
        statuses: [
          { name: '下書き', assignee: { type: 'creator' } },
          { name: '確認待ち', assignee: { type: 'field', value: 'approver' } },
          { name: '差し戻し', assignee: { type: 'creator' } },
          { name: '確認済み', assignee: { type: 'none' } },
        ],
        actions: [
          { id: 'submit', name: '提出する', from: '下書き', to: '確認待ち', executor: 'assignee' },
          { id: 'approve', name: '確認済みにする', from: '確認待ち', to: '確認済み', executor: 'assignee' },
          { id: 'reject', name: '差し戻す', from: '確認待ち', to: '差し戻し', executor: 'assignee', comment: 'required' },
          { id: 'resubmit', name: '再提出する', from: '差し戻し', to: '確認待ち', executor: 'assignee' },
        ],
      },
    },
    views: [
      { name: '今日の日報', kind: 'list', config: { columns: ['reporter', 'department', 'total_hours', '$status', 'achievements'], filters: [{ field: 'report_date', op: 'eq', value: '$today' }], sort: { field: 'reporter', dir: 'asc' } } },
      { name: '自分の日報', kind: 'card', config: { columns: [], filters: [{ field: 'reporter', op: 'eq', value: '$me' }], sort: { field: 'report_date', dir: 'desc' }, card_fields: ['total_hours', '$status', 'achievements'] } },
      { name: '確認待ち（自分宛て）', kind: 'list', config: { columns: ['report_date', 'reporter', 'department', 'total_hours', 'achievements'], filters: [{ field: '$assignee', op: 'eq', value: '$me' }, { field: '$status', op: 'eq', value: '確認待ち' }], sort: { field: 'report_date', dir: 'asc' } } },
      { name: '直近7日', kind: 'list', config: { columns: ['report_date', 'reporter', 'department', 'total_hours', '$status'], filters: [{ field: 'report_date', op: 'gte', value: '$today-6' }], sort: { field: 'report_date', dir: 'desc' } } },
      { name: 'カレンダー', kind: 'calendar', config: { columns: [], filters: [], date_field: 'report_date' } },
      { name: '提出状況ボード', kind: 'kanban', config: { columns: [], filters: [{ field: 'report_date', op: 'gte', value: '$today-6' }], group_field: '$status', card_fields: ['reporter', 'total_hours'] } },
    ],
    automations: [
      {
        name: '日報の提出リマインド（平日17:30）',
        description: '平日の17:30に、全員へ「本日の日報を提出しましょう」と通知します。',
        enabled: true,
        trigger: { type: 'schedule', at: '17:30', days: [1, 2, 3, 4, 5] },
        steps: [{ type: 'notify', name: '全員に通知', config: { to: ['all'], title: '【日報】本日の日報を提出しましょう', body: '{{today}} の日報がまだの方は、退勤前に提出してください。' } }],
      },
      {
        name: '差し戻されたら本人にコメント',
        description: '差し戻しになったとき、上長コメントを引用してコメントを残し、作成者に通知します。',
        enabled: true,
        trigger: { type: 'record.status', to_status: '差し戻し' },
        steps: [
          { type: 'add_comment', name: 'コメントを残す', config: { body: '差し戻されました。上長コメントを確認し、修正して再提出してください。\n\n上長コメント: {{record.feedback}}' } },
          { type: 'notify', name: '作成者に通知', config: { to: ['creator'], title: '日報が差し戻されました（{{record.report_date}}）', body: '{{record.feedback}}' } },
        ],
      },
      {
        name: '確認済みになったら確認日時を記録',
        description: '上長が「確認済みにする」を押した日時を自動で記録します。',
        enabled: true,
        trigger: { type: 'record.status', to_status: '確認済み' },
        steps: [{ type: 'update_record', name: '確認日時を入れる', config: { values: { checked_at: '{{now}}' } } }],
      },
      {
        name: '確認待ちの件数を毎朝通知（平日9:00）',
        description: '平日の朝9時に、確認待ちの日報の件数を管理者に知らせます。',
        enabled: true,
        trigger: { type: 'schedule', at: '09:00', days: [1, 2, 3, 4, 5] },
        steps: [
          { type: 'count_records', name: '確認待ちを数える', config: { filters: [{ field: '$status', op: 'eq', value: '確認待ち' }] } },
          { type: 'notify', name: '管理者に通知', config: { to: ['admins'], title: '【日報】確認待ち {{steps.1.count}} 件', body: '{{today}} 9:00 時点で確認待ちの日報が {{steps.1.count}} 件あります。' } },
        ],
      },
    ],
    samples: (me) => {
      const projects = ['A邸 新築工事', 'B社 店舗改装', 'C現場 外構工事', '社内 見積作成', 'D社 打合せ']
      const tasks = ['墨出し・下地確認', '内装クロス貼り', '資材搬入・段取り', '見積書作成', '施主打合せ', '安全パトロール', '是正工事']
      const out: TemplateSample[] = []
      const day = new Date()
      let n = 0
      for (let back = 1; out.length < 8 && back < 20; back++) {
        const d = new Date(day.getFullYear(), day.getMonth(), day.getDate() - back)
        if (d.getDay() === 0 || d.getDay() === 6) continue
        const ymd = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
        const p1 = projects[n % projects.length]
        const p2 = projects[(n + 2) % projects.length]
        out.push({
          values: {
            report_date: ymd,
            reporter: [me],
            department: n % 3 === 0 ? '営業部' : '工事部',
            place: p1,
            items: [
              { project: p1, task: tasks[n % tasks.length], hours: 4 + (n % 3) * 0.5 },
              { project: p2, task: tasks[(n + 3) % tasks.length], hours: 3 },
              { project: '社内', task: '日報作成・翌日段取り', hours: 0.5 },
            ],
            achievements: `${p1}の${tasks[n % tasks.length]}を完了。${p2}は予定どおり進捗。`,
            tomorrow: `${p2}の続き。午後は${projects[(n + 1) % projects.length]}の打合せ。`,
            issues: n % 4 === 1 ? '資材の納期が2日遅れる見込み。工程調整について相談したいです。' : '',
            approver: [me],
            feedback: n === 2 ? '工程表の更新もお願いします。' : '',
          },
          actions: n === 0 ? ['submit'] : n === 2 ? ['submit', { id: 'reject', comment: '作業明細の時間が実績と合っていません。C現場の作業時間を確認して再提出してください。' }] : ['submit', 'approve'],
        })
        n++
      }
      return out
    },
  },
  {
    key: 'crm',
    name: '顧客管理',
    icon: '🏢',
    description: '顧客の基本情報と対応状況を管理',
    fields: [
      { code: 'company', label: '会社名', type: 'text', required: true, unique: true },
      { code: 'contact', label: '担当者名', type: 'text', width: 'half' },
      { code: 'phone', label: '電話番号', type: 'text', width: 'half' },
      { code: 'email', label: 'メールアドレス', type: 'text', width: 'half' },
      { code: 'rank', label: 'ランク', type: 'radio', options: ['A', 'B', 'C'], width: 'half' },
      { code: 'industry', label: '業種', type: 'dropdown', options: ['製造', '建設', '小売', 'IT', 'サービス', 'その他'], width: 'half' },
      { code: 'owner', label: '社内担当', type: 'user', width: 'half' },
      { code: 'address', label: '住所', type: 'text' },
      { code: 'memo', label: 'メモ', type: 'textarea' },
    ],
    settings: { title_field: 'company' },
  },
  {
    key: 'expense',
    name: '経費精算（承認フロー付き）',
    icon: '💴',
    description: '申請 → 承認（10万円以上は部長承認）→ 完了',
    fields: [
      { code: 'title', label: '件名', type: 'text', required: true },
      { code: 'used_on', label: '利用日', type: 'date', required: true, width: 'half' },
      { code: 'category', label: '費目', type: 'dropdown', options: ['交通費', '宿泊費', '会議費', '交際費', '消耗品費', 'その他'], required: true, width: 'half' },
      { code: 'unit_price', label: '単価', type: 'number', unit: '円', width: 'half', required: true },
      { code: 'qty', label: '数量', type: 'number', width: 'half', default: 1 },
      { code: 'amount', label: '金額', type: 'calc', expression: 'unit_price * qty', unit: '円', decimals: 0 },
      { code: 'detail', label: '内容', type: 'textarea' },
      { code: 'receipt', label: '領収書', type: 'file' },
      { code: 'sec_approval', label: '承認者', type: 'section' },
      { code: 'approver', label: '承認者', type: 'user', required: true, width: 'half' },
      { code: 'manager', label: '部長（10万円以上）', type: 'user', width: 'half' },
    ],
    settings: {
      title_field: 'title',
      permissions: everyone,
      record_access: 'creator',
      workflow: {
        enabled: true,
        statuses: [
          { name: '未申請', assignee: { type: 'creator' } },
          { name: '承認待ち', assignee: { type: 'field', value: 'approver' } },
          { name: '部長承認待ち', assignee: { type: 'field', value: 'manager' } },
          { name: '差し戻し', assignee: { type: 'creator' } },
          { name: '完了', assignee: { type: 'none' } },
        ],
        actions: [
          { id: 'submit', name: '申請する', from: '未申請', to: '承認待ち', executor: 'assignee' },
          { id: 'approve', name: '承認する', from: '承認待ち', to: '完了', executor: 'assignee', condition: { field: 'amount', op: 'lt', value: 100000 } },
          { id: 'approve_big', name: '承認する（部長へ）', from: '承認待ち', to: '部長承認待ち', executor: 'assignee', condition: { field: 'amount', op: 'gte', value: 100000 } },
          { id: 'reject', name: '差し戻す', from: '承認待ち', to: '差し戻し', executor: 'assignee', comment: 'required' },
          { id: 'final', name: '最終承認', from: '部長承認待ち', to: '完了', executor: 'assignee' },
          { id: 'reject2', name: '差し戻す', from: '部長承認待ち', to: '差し戻し', executor: 'assignee', comment: 'required' },
          { id: 'resubmit', name: '再申請する', from: '差し戻し', to: '承認待ち', executor: 'assignee' },
        ],
      },
    },
  },
  {
    key: 'quote',
    name: '見積書（明細テーブル付き）',
    icon: '🧾',
    description: '明細行の小計を自動計算し、税込合計まで算出',
    fields: [
      { code: 'title', label: '件名', type: 'text', required: true },
      { code: 'customer', label: '宛先', type: 'text', required: true, width: 'half' },
      { code: 'issued_on', label: '発行日', type: 'date', width: 'half' },
      {
        code: 'items',
        label: '明細',
        type: 'table',
        fields: [
          { code: 'item', label: '品名', type: 'text', required: true },
          { code: 'qty', label: '数量', type: 'number' },
          { code: 'unit_price', label: '単価', type: 'number', unit: '円' },
          { code: 'subtotal', label: '小計', type: 'calc', expression: 'qty * unit_price', unit: '円', decimals: 0 },
        ],
      },
      { code: 'net', label: '小計', type: 'calc', expression: 'items.subtotal', unit: '円', decimals: 0, width: 'half' },
      { code: 'total', label: '税込合計（10%）', type: 'calc', expression: 'ROUND(net * 1.1)', unit: '円', width: 'half' },
      { code: 'status', label: '状況', type: 'dropdown', options: ['作成中', '提出済み', '受注', '失注'], default: '作成中' },
      { code: 'note', label: '備考', type: 'textarea' },
    ],
    settings: { title_field: 'title' },
  },
  {
    key: 'project',
    name: '案件管理',
    icon: '📊',
    description: '案件の進捗・金額・担当を一覧で把握',
    fields: [
      { code: 'name', label: '案件名', type: 'text', required: true },
      { code: 'customer', label: '顧客名', type: 'text', width: 'half' },
      { code: 'owner', label: '担当者', type: 'user', width: 'half' },
      { code: 'stage', label: '進捗', type: 'dropdown', options: ['見込み', '提案中', '見積提出', '受注', '失注'], required: true, width: 'half', default: '見込み' },
      { code: 'amount', label: '見込み金額', type: 'number', unit: '円', width: 'half' },
      { code: 'due', label: '受注予定日', type: 'date', width: 'half' },
      { code: 'probability', label: '確度', type: 'radio', options: ['高', '中', '低'], width: 'half' },
      { code: 'note', label: '備考', type: 'textarea' },
    ],
    settings: { title_field: 'name' },
  },
  {
    key: 'inquiry',
    name: '問い合わせ管理',
    icon: '📮',
    description: '受付 → 対応中 → 完了 のシンプルなフロー',
    fields: [
      { code: 'subject', label: '件名', type: 'text', required: true },
      { code: 'customer', label: 'お客様名', type: 'text', width: 'half' },
      { code: 'channel', label: '受付経路', type: 'dropdown', options: ['電話', 'メール', 'Webフォーム', '来店'], width: 'half' },
      { code: 'received_at', label: '受付日時', type: 'datetime', width: 'half' },
      { code: 'priority', label: '優先度', type: 'radio', options: ['高', '中', '低'], default: '中', width: 'half' },
      { code: 'handler', label: '対応者', type: 'user' },
      { code: 'content', label: '問い合わせ内容', type: 'textarea', required: true },
      { code: 'answer', label: '回答内容', type: 'textarea' },
    ],
    settings: {
      title_field: 'subject',
      workflow: {
        enabled: true,
        statuses: [
          { name: '受付', assignee: { type: 'none' } },
          { name: '対応中', assignee: { type: 'field', value: 'handler' } },
          { name: '完了', assignee: { type: 'none' } },
        ],
        actions: [
          { id: 'start', name: '対応開始', from: '受付', to: '対応中', executor: 'anyone' },
          { id: 'done', name: '完了にする', from: '対応中', to: '完了', executor: 'assignee' },
          { id: 'reopen', name: '再オープン', from: '完了', to: '対応中', executor: 'anyone' },
        ],
      },
    },
  },
]
