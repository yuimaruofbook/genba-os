// 自動化テンプレート（追加分）: アプリの項目・プロセス管理を見て、合う項目・ステータス・アクションを自動で選ぶ。
// 合う項目が見つからない部分は空のまま作り、エディター右側の「設定のチェック」で未完了として知らせる。
import type { AppDef, Condition, Field, Step } from '../types'
import type { Blueprint } from './Automations'

// ============================================================ アプリを読み解く小さな部品

const title = (app: AppDef) => app.fields.find((f) => f.code === app.settings.title_field) ?? app.fields.find((f) => f.type === 'text') ?? app.fields[0]
const titleRef = (app: AppDef) => `{{record.${title(app)?.code ?? '$id'}}}`
const valued = (app: AppDef) => app.fields.filter((f) => !['section', 'related', 'file', 'table'].includes(f.type))
const texts = (app: AppDef) => app.fields.filter((f) => ['text', 'textarea', 'dropdown', 'radio'].includes(f.type))
const longText = (app: AppDef) => app.fields.find((f) => f.type === 'textarea')
const byLabel = (app: AppDef, re: RegExp, types?: string[]) => app.fields.find((f) => re.test(f.label + ' ' + f.code) && (!types || types.includes(f.type)))
const dueField = (app: AppDef) => byLabel(app, /期限|期日|納期|締切|予定日|満了/, ['date', 'datetime']) ?? app.fields.find((f) => f.type === 'date')
/** 金額の項目（金額らしい名前のものだけ。時間・数量を金額と取り違えないように） */
const numField = (app: AppDef) => byLabel(app, /金額|合計|総額|費用|代金|価格|単価|予算|[^数]額/, ['number', 'calc'])
const fileField = (app: AppDef) => app.fields.find((f) => f.type === 'file')
const userField = (app: AppDef) => app.fields.find((f) => f.type === 'user')
/** 「高・中・低」のような選択肢を持つ項目（優先度・重要度・緊急度） */
const levelField = (app: AppDef) => app.fields.find((f) => ['dropdown', 'radio'].includes(f.type) && /優先|重要度|緊急/.test(f.label) && (f.options?.length ?? 0) >= 2)
const highOpt = (f?: Field) => f?.options?.find((o) => /^(高|至急|緊急|A)/.test(o)) ?? f?.options?.[0] ?? ''
const normalOpt = (f?: Field) => f?.options?.find((o) => /^(中|通常|普通|B)/.test(o)) ?? f?.options?.at(-1) ?? ''

const wf = (app: AppDef) => app.settings.workflow
const lastStatus = (app: AppDef) => (wf(app).enabled ? wf(app).statuses.at(-1)?.name : undefined)
const notDone = (app: AppDef): Condition[] => (lastStatus(app) ? [{ field: '$status', op: 'ne', value: lastStatus(app)! }] : [])
/** 承認待ちのステータス（承認・確認・審査…を待つもの） */
const waitingStatus = (app: AppDef) => wf(app).statuses.find((s) => /承認待|確認待|審査|決裁|待ち/.test(s.name))?.name ?? wf(app).statuses[1]?.name ?? null
const approveAction = (app: AppDef) => wf(app).actions.find((a) => /承認|確認する|決裁|OK/.test(a.name) && a.from === waitingStatus(app))
const rejectAction = (app: AppDef) => wf(app).actions.find((a) => /差し?戻|却下|否認/.test(a.name) && a.from === waitingStatus(app))
const lines = (fs: Field[]) => fs.map((f) => `${f.label}: {{record.${f.code}}}`).join('\n')

type Draft = ReturnType<Blueprint['make']>
const base = (app: AppDef, name: string, trigger: Draft['trigger'], steps: Step[], o: Partial<Draft> = {}): Draft => ({
  app_id: app.id,
  name,
  description: '',
  enabled: false,
  trigger,
  conditions: [],
  steps,
  ...o,
})
const WEEKDAYS = [1, 2, 3, 4, 5]

// ============================================================ テンプレート

export const EXTRA_BLUEPRINTS: Blueprint[] = [
  // ---------------------------------------------------------------- 通知・リマインド
  {
    key: 'due-soon',
    cat: '通知・リマインド',
    name: '期限の3日前から毎朝リマインド',
    icon: 'clock',
    desc: '期限日が今日〜3日後で未完了のものの件数を、平日 8:30 に知らせる',
    make: (app) => {
      const due = dueField(app)
      return base(app, `${due?.label ?? '期限'}が近いものをリマインド`, { type: 'schedule', at: '08:30', days: WEEKDAYS }, [
        { type: 'count_records', name: '期限が近いものを数える', config: { filters: [...(due ? [{ field: due.code, op: 'gte', value: '$today' }, { field: due.code, op: 'lte', value: '$today+3' }] : []), ...notDone(app)] } },
        { type: 'notify', name: '全員に通知', config: { to: ['all'], title: `【{{app.name}}】${due?.label ?? '期限'}が3日以内のものが {{steps.1.count}} 件あります`, body: '一覧で確認してください。' }, when: [] },
      ])
    },
  },
  {
    key: 'stale',
    cat: '通知・リマインド',
    name: '1週間動きのないものを知らせる',
    icon: 'history',
    desc: '7日以上更新されていない未完了の件数を、毎週月曜に管理者へ（放置・抜け漏れの発見）',
    make: (app) =>
      base(app, '1週間動きのないものを通知', { type: 'schedule', at: '09:00', days: [1] }, [
        { type: 'count_records', name: '放置されているものを数える', config: { filters: [{ field: '$updated_at', op: 'lte', value: '$today-7' }, ...notDone(app)] } },
        { type: 'notify', name: '管理者に通知', config: { to: ['admins'], title: '【{{app.name}}】7日以上更新のない未完了が {{steps.1.count}} 件', body: '担当者・状況を確認してください。' } },
      ]),
  },
  {
    key: 'done-notify-creator',
    cat: '通知・リマインド',
    name: '完了・承認されたら申請者に知らせる',
    icon: 'check',
    desc: '最後のステータスになったら、登録した人に結果を通知',
    make: (app) =>
      base(app, '完了を申請者に通知', { type: 'record.status', to_status: lastStatus(app) ?? null }, [
        { type: 'notify', name: '申請者に通知', config: { to: ['creator'], title: `【{{app.name}}】${titleRef(app)} が「{{record.$status}}」になりました`, body: '' } },
      ]),
  },
  {
    key: 'user-field-notify',
    cat: '通知・リマインド',
    name: '指名された人に知らせる',
    icon: 'user',
    desc: 'ユーザー選択の項目（担当者・承認者など）に入った人へ、登録時に通知',
    make: (app) => {
      const uf = userField(app)
      return base(app, `${uf?.label ?? '担当者'}に通知`, { type: 'record.created' }, [
        { type: 'notify', name: `${uf?.label ?? '担当者'}に通知`, config: { to: uf ? [`field:${uf.code}`] : [], title: `【{{app.name}}】${titleRef(app)} の${uf?.label ?? '担当'}になりました`, body: lines(texts(app).slice(0, 3)) } },
      ], { enabled: !!uf })
    },
  },
  {
    key: 'deleted-alert',
    cat: '通知・リマインド',
    name: '削除されたら管理者に知らせる',
    icon: 'trash',
    desc: '誤削除・不正の早期発見。削除前の内容を通知に残す（変更履歴から復元の判断に）',
    make: (app) =>
      base(app, '削除を管理者に通知', { type: 'record.deleted' }, [
        { type: 'notify', name: '管理者に通知', config: { to: ['admins'], title: `【{{app.name}}】レコード {{record.$id}}（${titleRef(app)}）が削除されました`, body: lines(valued(app).slice(0, 5)) } },
      ], { enabled: true }),
  },
  {
    key: 'friday-carryover',
    cat: '定期実行',
    name: '金曜夕方に「来週への持ち越し」を共有',
    icon: 'calendar',
    desc: '毎週金曜 17:00、未完了の件数を全員に共有して週の締めに',
    make: (app) =>
      base(app, '金曜の持ち越し件数', { type: 'schedule', at: '17:00', days: [5] }, [
        { type: 'count_records', name: '未完了を数える', config: { filters: notDone(app) } },
        { type: 'count_records', name: '今週完了したものを数える', config: { filters: lastStatus(app) ? [{ field: '$status', op: 'eq', value: lastStatus(app)! }, { field: '$updated_at', op: 'gte', value: '$today-4' }] : [{ field: '$created_at', op: 'gte', value: '$today-4' }] } },
        { type: 'notify', name: '全員に共有', config: { to: ['all'], title: '【{{app.name}}】今週の完了 {{steps.2.count}} 件 / 来週への持ち越し {{steps.1.count}} 件', body: 'お疲れさまでした。' } },
      ]),
  },

  // ---------------------------------------------------------------- 承認・プロセス
  {
    key: 'auto-approve-small',
    cat: '承認・プロセス',
    name: '少額は自動で承認する',
    icon: 'zap',
    desc: '承認待ちになったとき、金額が基準未満（かつ添付あり）なら自動で承認アクションを実行（承認者の手間を削減）',
    make: (app) => {
      const n = numField(app)
      const ff = fileField(app)
      const ap = approveAction(app)
      return base(app, `${n?.label ?? '金額'}が少額なら自動承認`, { type: 'record.status', to_status: waitingStatus(app) }, [
        // 添付（領収書など）がない申請は自動承認しない（「添付のない申請を自動で差し戻す」と一緒に使える）
        { type: 'filter', name: '基準未満で添付ありだけ', config: { conditions: [...(n ? [{ field: n.code, op: 'lt', value: 10000 }] : []), ...(ff ? [{ field: ff.code, op: 'not_empty', value: '' }] : [])] } },
        { type: 'run_action', name: '自動で承認', config: { action_id: ap?.id ?? '' } },
        { type: 'add_comment', name: '記録を残す', config: { body: `${n?.label ?? '金額'} {{record.${n?.code ?? '$id'}}} 円のため、規程により自動承認しました。` } },
      ])
    },
  },
  {
    key: 'reject-no-attachment',
    cat: '承認・プロセス',
    name: '添付のない申請を自動で差し戻す',
    icon: 'paperclip',
    desc: '承認待ちになったとき、領収書・見積書などの添付が空なら理由をコメントして差し戻す',
    make: (app) => {
      const ff = fileField(app)
      const rj = rejectAction(app)
      const empty: Condition[] = ff ? [{ field: ff.code, op: 'empty', value: '' }] : []
      return base(app, `${ff?.label ?? '添付'}がなければ差し戻す`, { type: 'record.status', to_status: waitingStatus(app) }, [
        { type: 'filter', name: '添付が空のときだけ', config: { conditions: empty } },
        { type: 'add_comment', name: '理由をコメント', config: { body: `「${ff?.label ?? '添付ファイル'}」が添付されていないため、自動で差し戻しました。添付して再申請してください。` } },
        { type: 'run_action', name: '差し戻す', config: { action_id: rj?.id ?? '' } },
      ])
    },
  },
  {
    key: 'escalate',
    cat: '承認・プロセス',
    name: '承認待ちが3日続いたら管理者へエスカレーション',
    icon: 'arrowUp',
    desc: '平日 9:00、3日以上止まっている承認待ちの件数を管理者に知らせる',
    make: (app) =>
      base(app, '承認の停滞をエスカレーション', { type: 'schedule', at: '09:00', days: WEEKDAYS }, [
        { type: 'count_records', name: '止まっている承認待ちを数える', config: { filters: [{ field: '$status', op: 'eq', value: waitingStatus(app) ?? '' }, { field: '$updated_at', op: 'lte', value: '$today-3' }] } },
        { type: 'notify', name: '管理者に通知', config: { to: ['admins'], title: '【{{app.name}}】3日以上止まっている「{{steps.1.count}}」件の承認待ちがあります', body: '承認者の不在・確認漏れがないか確認してください。' } },
      ]),
  },
  {
    key: 'high-amount-comment',
    cat: '承認・プロセス',
    name: '高額の申請に注意コメントと管理者通知',
    icon: 'chart',
    desc: '承認待ちになったとき、金額が基準以上なら決裁権限の確認をコメントし管理者にも知らせる',
    make: (app) => {
      const n = numField(app)
      return base(app, `${n?.label ?? '金額'}が高額なら管理者に回す`, { type: 'record.status', to_status: waitingStatus(app) }, [
        { type: 'filter', name: '基準以上だけ', config: { conditions: n ? [{ field: n.code, op: 'gte', value: 300000 }] : [] } },
        { type: 'add_comment', name: '注意コメント', config: { body: `${n?.label ?? '金額'}が30万円以上です。決裁権限規程の上位者の承認が必要か確認してください。` } },
        { type: 'notify', name: '管理者に通知', config: { to: ['admins'], title: `【{{app.name}}】高額の申請: ${titleRef(app)}（{{record.${n?.code ?? '$id'}}}）`, body: '' } },
      ])
    },
  },

  // ---------------------------------------------------------------- データ自動入力
  {
    key: 'priority-by-amount',
    cat: 'データ自動入力',
    name: '金額に応じて優先度を自動で設定',
    icon: 'filter',
    desc: '登録・更新時に、金額が基準以上なら優先度を「高」、未満なら「中（通常）」に',
    make: (app) => {
      const n = numField(app)
      const lv = levelField(app)
      const hi: Condition[] = n ? [{ field: n.code, op: 'gte', value: 100000 }] : []
      const lo: Condition[] = n ? [{ field: n.code, op: 'lt', value: 100000 }] : []
      return base(app, `${n?.label ?? '金額'}で${lv?.label ?? '優先度'}を設定`, { type: 'record.updated', fields: n ? [n.code] : [] }, [
        { type: 'update_record', name: `${lv?.label ?? '優先度'}を高に`, config: { values: lv ? { [lv.code]: highOpt(lv) } : {} }, when: hi },
        { type: 'update_record', name: `${lv?.label ?? '優先度'}を通常に`, config: { values: lv ? { [lv.code]: normalOpt(lv) } : {} }, when: lo },
      ])
    },
  },
  {
    key: 'ai-extract',
    cat: 'AI',
    name: 'AI で本文から項目を自動入力',
    icon: 'sparkles',
    desc: 'メール・問い合わせの本文から、会社名・日付・金額などを読み取って空の項目に入れる',
    make: (app) => {
      const src = longText(app)
      const targets = valued(app).filter((f) => f !== src && ['text', 'number', 'date', 'dropdown', 'radio'].includes(f.type)).slice(0, 5)
      const spec = targets.map((f) => `"${f.code}": ${f.label}${f.type === 'date' ? '（YYYY-MM-DD）' : f.type === 'number' ? '（数値のみ）' : f.options?.length ? `（${f.options.join(' / ')} のどれか）` : ''}`).join('\n')
      return base(app, 'AI で項目を自動入力', { type: 'record.created' }, [
        {
          type: 'ai',
          name: '本文から読み取る',
          config: { json: true, prompt: `次の文章から情報を読み取り、JSON だけで答えてください。分からない項目は空文字にしてください。\n\nキー:\n${spec}\n\n文章:\n{{record.${src?.code ?? '$id'}}}` },
        },
        { type: 'update_record', name: '項目に入れる', config: { values: Object.fromEntries(targets.map((f) => [f.code, `{{steps.1.json.${f.code}}}`])) }, continue_on_error: true },
      ])
    },
  },
  {
    key: 'followup-record',
    cat: 'データ自動入力',
    name: '完了したらフォローアップを自動作成',
    icon: 'plus',
    desc: '完了したレコードをもとに、同じアプリへ「フォロー：〜」のレコードを作成（定期点検・アフターフォローに）',
    make: (app) => {
      const t = title(app)
      return base(app, '完了したらフォローアップを作成', { type: 'record.status', to_status: lastStatus(app) ?? null }, [
        { type: 'create_record', name: 'フォローを作成', config: { app_id: app.id, values: t ? { [t.code]: `フォロー：{{record.${t.code}}}` } : {} } },
        { type: 'add_comment', name: 'リンクを残す', config: { body: 'フォローアップのレコード {{steps.1.record_id}} を作成しました。' } },
      ])
    },
  },

  // ---------------------------------------------------------------- 外部連携（「外部連携」で登録した連携先を使う）
  {
    key: 'slack-bot-new',
    cat: '外部連携',
    name: '新しいレコードを Slack のチャンネルに投稿（Bot）',
    icon: 'send',
    desc: 'Bot トークンで指定チャンネルへ。Webhook より送り分けが柔軟',
    make: (app) =>
      base(app, '新規レコードを Slack に投稿', { type: 'record.created' }, [
        { type: 'connector', name: 'Slack に投稿', config: { connector: 'slack_bot', op: 'post_message', args: { channel: '', text: `*【{{app.name}}】新しい登録*\n${lines(texts(app).slice(0, 4))}` } } },
      ]),
  },
  {
    key: 'gchat-status',
    cat: '外部連携',
    name: 'ステータスの変化を Google Chat に投稿',
    icon: 'send',
    desc: 'Google Workspace のスペースに進捗を共有',
    make: (app) =>
      base(app, 'ステータスを Google Chat に投稿', { type: 'record.status' }, [
        { type: 'connector', name: 'Google Chat に投稿', config: { connector: 'google_chat', op: 'send_text', args: { text: `【{{app.name}}】${titleRef(app)} が「{{record.$status}}」になりました` } } },
      ]),
  },
  {
    key: 'sheet-append',
    cat: '外部連携',
    name: '完了したらスプレッドシートに1行追加',
    icon: 'grid',
    desc: 'Google スプレッドシート（Apps Script）に日付と主な項目を追記。集計・グラフ・社外共有に',
    make: (app) =>
      base(app, '完了をスプレッドシートに記録', { type: 'record.status', to_status: lastStatus(app) ?? null }, [
        { type: 'connector', name: 'シートに追加', config: { connector: 'gas_sheet', op: 'append_row', args: { sheet: app.name.slice(0, 30), row: ['{{today}}', '{{record.$id}}', ...valued(app).slice(0, 6).map((f) => `{{record.${f.code}}}`)] } } },
      ]),
  },
  {
    key: 'kintone-copy',
    cat: '外部連携',
    name: '登録したら kintone にも登録',
    icon: 'grid',
    desc: 'kintone と並行運用・移行するときに。同じフィールドコードで転記',
    make: (app) =>
      base(app, 'kintone に転記', { type: 'record.created' }, [
        { type: 'connector', name: 'kintone に登録', config: { connector: 'kintone', op: 'add_record', args: { app: '', record: Object.fromEntries(valued(app).slice(0, 8).map((f) => [f.code, `{{record.${f.code}}}`])) } } },
        { type: 'add_comment', name: '番号を残す', config: { body: 'kintone に登録しました（レコード番号 {{steps.1.body.id}}）' } },
      ]),
  },
  {
    key: 'backlog-issue',
    cat: '外部連携',
    name: '不具合・依頼を Backlog の課題にする',
    icon: 'kanban',
    desc: '登録された内容で Backlog に課題を起票し、課題キーをコメントに残す',
    make: (app) =>
      base(app, 'Backlog に課題を起票', { type: 'record.created' }, [
        { type: 'connector', name: 'Backlog に課題を追加', config: { connector: 'backlog', op: 'add_issue', args: { projectId: '', issueTypeId: '', summary: `【{{app.name}}】${titleRef(app)}`, description: lines(texts(app).slice(0, 6)), priorityId: '3:中' } } },
        { type: 'add_comment', name: '課題キーを残す', config: { body: 'Backlog に起票しました: {{steps.1.body.issueKey}}' } },
      ]),
  },
  {
    key: 'github-issue',
    cat: '外部連携',
    name: '改善要望を GitHub の Issue にする（手動ボタン）',
    icon: 'list',
    desc: 'レコード画面のボタンで Issue を作成し、URL をコメントに残す',
    make: (app) =>
      base(app, 'GitHub に Issue を作成', { type: 'manual' }, [
        { type: 'connector', name: 'Issue を作成', config: { connector: 'github', op: 'create_issue', args: { owner: '', repo: '', title: titleRef(app), body: lines(texts(app).slice(0, 6)) } } },
        { type: 'add_comment', name: 'URL を残す', config: { body: 'GitHub に Issue を作成しました: {{steps.1.body.html_url}}' } },
      ], { enabled: true }),
  },
  {
    key: 'notion-page',
    cat: '外部連携',
    name: 'Notion のデータベースにページを追加',
    icon: 'card',
    desc: '議事録・ナレッジ・日報を Notion にも残す',
    make: (app) =>
      base(app, 'Notion にページを追加', { type: 'record.created' }, [
        { type: 'connector', name: 'Notion に追加', config: { connector: 'notion', op: 'create_page', args: { database_id: '', title_property: '名前', title: titleRef(app) } } },
      ]),
  },
  {
    key: 'invoice-check',
    cat: '外部連携',
    name: 'インボイス登録番号を国税庁のデータで確認',
    icon: 'search',
    desc: '登録番号を入れたら、名称・所在地・登録日を照会してコメントに残す（無料の公表 Web-API）',
    make: (app) => {
      const nf = byLabel(app, /登録番号|インボイス|適格/, ['text'])
      return base(app, 'インボイス登録番号を確認', { type: 'record.updated', fields: nf ? [nf.code] : [] }, [
        { type: 'connector', name: '国税庁で照会', config: { connector: 'invoice', op: 'lookup', args: { number: nf ? `{{record.${nf.code}}}` : '' } } },
        { type: 'add_comment', name: '結果を残す', config: { body: '🧾 登録番号の確認（国税庁 公表サイト）\n見つかった: {{steps.1.found}}\n名称: {{steps.1.name}}\n所在地: {{steps.1.address}}\n登録日: {{steps.1.registration_date}}\n失効日: {{steps.1.disposal_date}}' } },
      ], { conditions: nf ? [{ field: nf.code, op: 'not_empty', value: '' }] : [] })
    },
  },
  {
    key: 'line-overdue',
    cat: '外部連携',
    name: '期限切れを毎朝 LINE で知らせる（祝日は休み）',
    icon: 'message',
    desc: '営業日の朝、期限を過ぎた未完了の件数を LINE 公式アカウントから送る',
    make: (app) => {
      const due = dueField(app)
      return base(app, '期限切れを LINE で通知', { type: 'schedule', at: '08:00', days: WEEKDAYS }, [
        { type: 'connector', name: '祝日なら終了', config: { connector: 'holidays', op: 'check', args: { date: '{{today}}', weekend: 'はい', stop: 'はい' } } },
        { type: 'count_records', name: '期限切れを数える', config: { filters: [...(due ? [{ field: due.code, op: 'lt', value: '$today' }] : []), ...notDone(app)] } },
        { type: 'connector', name: 'LINE に送信', config: { connector: 'line', op: 'push_text', args: { to: '', text: '【{{app.name}}】期限切れが {{steps.2.count}} 件あります（{{today}}）' } } },
      ])
    },
  },
  {
    key: 'holiday-daily',
    cat: '定期実行',
    name: '営業日だけ毎朝、未対応件数を通知（祝日は休み）',
    icon: 'calendar',
    desc: '「日本の祝日」連携で祝日・土日を判定。年末年始やGWに通知が飛ばない',
    make: (app) =>
      base(app, '営業日の朝に未対応件数', { type: 'schedule', at: '09:00', days: WEEKDAYS }, [
        { type: 'connector', name: '祝日なら終了', config: { connector: 'holidays', op: 'check', args: { date: '{{today}}', weekend: 'はい', stop: 'はい' } } },
        { type: 'count_records', name: '未対応を数える', config: { filters: notDone(app) } },
        { type: 'notify', name: '全員に通知', config: { to: ['all'], title: '【{{app.name}}】未対応 {{steps.2.count}} 件', body: '' } },
      ]),
  },
  {
    key: 'mcp-tool',
    cat: '外部連携',
    name: '外部の MCP ツールを呼んで結果をコメント（手動ボタン）',
    icon: 'sparkles',
    desc: 'freee・kintone・Backlog などの MCP サーバーのツールを、レコードの値を渡して実行',
    make: (app) =>
      base(app, 'MCP ツールを実行', { type: 'manual' }, [
        { type: 'connector', name: 'MCP ツールを実行', config: { op: '', args: {} } },
        { type: 'add_comment', name: '結果を残す', config: { body: '🔧 実行結果\n{{steps.1.text}}' } },
      ], { enabled: true }),
  },

  // ---------------------------------------------------------------- AI
  {
    key: 'ai-priority',
    cat: 'AI',
    name: 'AI で緊急度を判定して項目に保存',
    icon: 'sparkles',
    desc: '内容を読んで優先度・緊急度の選択肢から1つを選び、そのまま項目に入れる',
    make: (app) => {
      const lv = levelField(app)
      return base(app, `AI で${lv?.label ?? '優先度'}を判定`, { type: 'record.created' }, [
        {
          type: 'ai',
          name: '判定する',
          config: { save_to: lv?.code ?? '', prompt: `次の内容の${lv?.label ?? '優先度'}を「${(lv?.options ?? ['高', '中', '低']).join('」「')}」のどれか1つだけで答えてください。説明は不要です。業務が止まっている・安全に関わる・お客様の損害が出るものは高くしてください。\n\n${lines(texts(app).filter((f) => f !== lv).slice(0, 5))}` },
        },
      ])
    },
  },
  {
    key: 'ai-translate',
    cat: 'AI',
    name: 'AI で英語・やさしい日本語に翻訳（手動ボタン）',
    icon: 'message',
    desc: '外国人スタッフ・海外の取引先向けに、内容を英語とやさしい日本語にしてコメントに残す',
    make: (app) =>
      base(app, 'AI で翻訳', { type: 'manual' }, [
        { type: 'ai', name: '翻訳する', config: { prompt: `次の内容を (1) 英語 (2) やさしい日本語（ふりがなは不要、短い文で）に訳してください。見出しは「English」「やさしい日本語」。\n\n${lines(texts(app).slice(0, 6))}` } },
        { type: 'add_comment', name: 'コメントに残す', config: { body: '🌐 翻訳\n{{steps.1.text}}' } },
      ], { enabled: true }),
  },
  {
    key: 'ai-next-steps',
    cat: 'AI',
    name: 'AI で対応手順の案を作る',
    icon: 'list',
    desc: '登録された問題・依頼に対して、確認事項と対応手順のチェックリスト案をコメントに残す',
    make: (app) =>
      base(app, 'AI で対応手順の案', { type: 'record.created' }, [
        { type: 'ai', name: '手順を考える', config: { prompt: `あなたは日本企業の業務に詳しい担当者です。次の内容について、(1) まず確認すべきこと (2) 対応手順 を、それぞれ3〜6個の箇条書きで簡潔に書いてください。法令や安全に関わる場合はその旨を一言添えてください。\n\n${lines(texts(app).slice(0, 6))}` } },
        { type: 'add_comment', name: 'コメントに残す', config: { body: '🤖 対応手順の案（AI）\n{{steps.1.text}}' } },
      ]),
  },
]
