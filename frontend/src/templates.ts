import type { AppSettings, Field } from './types'

export interface Template {
  key: string
  name: string
  icon: string
  description: string
  fields: Field[]
  settings?: Partial<AppSettings>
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
    name: '日報',
    icon: '📝',
    description: '日々の業務内容・所感を記録',
    fields: [
      { code: 'report_date', label: '日付', type: 'date', required: true, width: 'half' },
      { code: 'author', label: '報告者', type: 'user', required: true, width: 'half' },
      { code: 'title', label: '件名', type: 'text', required: true },
      { code: 'hours', label: '作業時間', type: 'number', unit: '時間', width: 'half' },
      { code: 'category', label: '業務区分', type: 'dropdown', options: ['営業', '開発', '事務', '現場作業', 'その他'], width: 'half' },
      { code: 'body', label: '業務内容', type: 'textarea', required: true },
      { code: 'issues', label: '課題・所感', type: 'textarea' },
      { code: 'photos', label: '写真・添付', type: 'file' },
    ],
    settings: { title_field: 'title' },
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
          { id: 'reject', name: '差し戻す', from: '承認待ち', to: '差し戻し', executor: 'assignee' },
          { id: 'final', name: '最終承認', from: '部長承認待ち', to: '完了', executor: 'assignee' },
          { id: 'reject2', name: '差し戻す', from: '部長承認待ち', to: '差し戻し', executor: 'assignee' },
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
