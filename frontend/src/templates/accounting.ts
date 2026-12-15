// 経理・財務（日常の経理業務）/ 総務・バックオフィス（事務）
// 小口現金・仮払金・交際費・法人カード・月次決算・予実・資金繰り・税務カレンダー・請求（適格請求書）
import { act, approvalFlow, at, auto, cmp, day, eq, f, flow, half, isStatus, mine, myTasks, ne, notStatus, pick, req, reqHalf, st, stageFlow, u, v, type Template, type TemplateAutomation, type TemplateSample } from './kit'

const DEPTS = ['営業部', '工事部', '設計部', '製造部', '総務部', '経理部', 'その他']
const ACCOUNTS = ['旅費交通費', '会議費', '交際費', '消耗品費', '事務用品費', '通信費', '荷造運賃', '支払手数料', '租税公課', '福利厚生費', '新聞図書費', '修繕費', '雑費']

const pad = (n: number) => String(n).padStart(2, '0')
/** 今日以降で最初に来る m月d日（YYYY-MM-DD） */
function next(m: number, d: number): string {
  const t = new Date()
  let y = t.getFullYear()
  if (new Date(y, m - 1, d) < new Date(t.getFullYear(), t.getMonth(), t.getDate())) y++
  return `${y}-${pad(m)}-${pad(d)}`
}
/** 今日以降で最初に来る毎月 d 日 */
function nextDay(d: number): string {
  const t = new Date()
  const x = t.getDate() <= d ? new Date(t.getFullYear(), t.getMonth(), d) : new Date(t.getFullYear(), t.getMonth() + 1, d)
  return `${x.getFullYear()}-${pad(x.getMonth() + 1)}-${pad(x.getDate())}`
}
/** n か月前（負で先）の「YYYY年M月」 */
function ym(back = 0): string {
  const t = new Date()
  const x = new Date(t.getFullYear(), t.getMonth() - back, 1)
  return `${x.getFullYear()}年${x.getMonth() + 1}月`
}

/** ステータスがこれになったとき、条件に合えば通知 */
function alertOnStatus(name: string, to: string, filter: Parameters<typeof auto.alertOnCreate>[1], notifyTo: string[], title: string, body = ''): TemplateAutomation {
  return {
    name,
    enabled: true,
    trigger: { type: 'record.status', to_status: to },
    steps: [
      { type: 'filter', name: '条件に合うときだけ', config: { conditions: filter } },
      { type: 'notify', name: '通知', config: { to: notifyTo, title, body } },
    ],
  }
}

export const ACCOUNTING: Template[] = [
  // ------------------------------------------------------------ 仕訳・伝票
  {
    key: 'journal_entry',
    category: '経理・財務',
    featured: true,
    name: '仕訳伝票・承認台帳',
    icon: '🧾',
    description: '仕訳を伝票単位で起票し、借方・貸方の一致を確認して承認・計上。証憑と修正理由も履歴に残します',
    highlights: ['伝票内の借方・貸方合計と差額を自動計算', '部門・税区分・取引先・証憑を明細ごとに記録', '起票 → 承認 → 計上の担当別フロー', '不均衡・証憑未添付・承認待ちの一覧', '月別・科目別に仕訳を検索'],
    fields: [
      f.sec('sec_header', '伝票情報'),
      f.text('voucher_no', '伝票番号', { ...reqHalf, unique: true, help: '例: JV-2026-00125' }),
      f.date('entry_date', '仕訳日', { ...reqHalf, default: '$today' }),
      f.text('period', '会計期間', { ...reqHalf, help: '例: 2026年11月' }),
      f.drop('voucher_type', '伝票区分', ['振替伝票', '入金伝票', '出金伝票', '売上仕訳', '仕入仕訳', '給与仕訳', '決算整理'], reqHalf),
      f.text('summary', '摘要', req),
      f.user('preparer', '起票者', { ...reqHalf, default: '$me' }),
      f.sec('sec_lines', '仕訳明細'),
      f.table('debit_lines', '借方明細', [
        f.drop('account', '勘定科目', ['現金', '普通預金', '売掛金', '未収入金', '仮払金', '買掛金', '未払金', '未払費用', '前払費用', '預り金', '借入金', '売上高', '仕入高', '外注費', '給与手当', '法定福利費', '旅費交通費', '消耗品費', '通信費', '支払手数料', '租税公課', '減価償却費', '雑費', 'その他'], req),
        f.yen('amount', '金額', req),
        f.drop('tax', '税区分', ['対象外', '課税売上10%', '課税売上8%（軽減）', '課税仕入10%', '課税仕入8%（軽減）', '非課税', '不課税', '免税'], half),
        f.text('partner', '取引先'),
        f.drop('department', '部門', DEPTS),
        f.text('project', '案件・現場'),
      ]),
      f.calc('debit_amount', '借方合計', 'debit_lines.amount', { unit: '円', decimals: 0, ...half }),
      f.table('credit_lines', '貸方明細', [
        f.drop('credit_account', '勘定科目', ['現金', '普通預金', '売掛金', '未収入金', '仮払金', '買掛金', '未払金', '未払費用', '前払費用', '預り金', '借入金', '売上高', '仕入高', '外注費', '給与手当', '法定福利費', '旅費交通費', '消耗品費', '通信費', '支払手数料', '租税公課', '減価償却費', '雑費', 'その他'], req),
        f.yen('credit_amount_line', '金額', req),
        f.drop('credit_tax', '税区分', ['対象外', '課税売上10%', '課税売上8%（軽減）', '課税仕入10%', '課税仕入8%（軽減）', '非課税', '不課税', '免税'], half),
        f.text('credit_partner', '取引先'),
        f.drop('credit_department', '部門', DEPTS),
        f.text('credit_project', '案件・現場'),
      ]),
      f.calc('credit_amount', '貸方合計', 'credit_lines.credit_amount_line', { unit: '円', decimals: 0, ...half }),
      f.calc('difference', '貸借差額（借方−貸方）', 'debit_amount - credit_amount', { unit: '円', decimals: 0, ...half }),
      f.file('evidence', '証憑・計算資料'),
      f.area('note', '補足・修正理由'),
      f.sec('sec_review', '承認・計上'),
      f.user('reviewer', '承認者', reqHalf),
      f.user('accounting', '計上担当', reqHalf),
      f.date('posted_on', '計上日', half),
    ],
    settings: {
      title_field: 'voucher_no',
      workflow: flow(
        [st('起票中', 'preparer'), st('承認待ち', 'reviewer'), st('差し戻し', 'preparer'), st('計上待ち', 'accounting'), st('計上済み')],
        [
          act('submit', '承認に回す', '起票中', '承認待ち', { condition: eq('difference', 0) }),
          act('reject', '差し戻す', '承認待ち', '差し戻し', { comment: 'required' }),
          act('resubmit', '再申請する', '差し戻し', '承認待ち', { condition: eq('difference', 0) }),
          act('approve', '承認して計上へ', '承認待ち', '計上待ち', { condition: eq('difference', 0), comment: 'optional' }),
          act('post', '計上済みにする', '計上待ち', '計上済み'),
        ],
      ),
    },
    views: [
      v.list('仕訳一覧', ['entry_date', 'voucher_no', 'period', 'voucher_type', 'summary', 'debit_amount', 'credit_amount', '$status'], [], { field: 'entry_date', dir: 'desc' }),
      v.list('自分の起票', ['entry_date', 'voucher_no', 'summary', 'difference', '$status'], [mine('preparer')], { field: 'entry_date', dir: 'desc' }),
      v.list('承認待ち（自分宛て）', ['entry_date', 'voucher_no', 'preparer', 'summary', 'debit_amount', 'credit_amount'], [myTasks, isStatus('承認待ち')], { field: 'entry_date', dir: 'asc' }),
      v.list('貸借不一致', ['entry_date', 'voucher_no', 'summary', 'debit_amount', 'credit_amount', 'difference'], [ne('difference', 0)]),
      v.list('計上待ち', ['entry_date', 'voucher_no', 'summary', 'accounting'], [isStatus('計上待ち')]),
      v.board('仕訳処理状況', '$status', ['entry_date', 'voucher_no', 'preparer', 'debit_amount']),
    ],
    automations: [
      auto.notifyOnStatus('仕訳の承認依頼', '承認待ち', ['field:reviewer'], '【仕訳】承認をお願いします: {{record.voucher_no}}', '{{record.entry_date}} {{record.summary}} / 借方 {{record.debit_amount}}円・貸方 {{record.credit_amount}}円'),
      auto.notifyOnStatus('承認後に計上担当へ通知', '計上待ち', ['field:accounting'], '【仕訳】計上をお願いします: {{record.voucher_no}}', '{{record.entry_date}} {{record.summary}}'),
      auto.stampOnStatus('計上日を記録', '計上済み', 'posted_on'),
      auto.notifyOnStatus('差し戻しを起票者へ通知', '差し戻し', ['creator'], '【仕訳】差し戻されました: {{record.voucher_no}}'),
    ],
    samples: (me) => [
      { values: { voucher_no: 'JV-2026-00125', entry_date: day(-2), period: ym(), voucher_type: '振替伝票', summary: '事務所電気代の未払計上', preparer: u(me), debit_lines: [{ account: 'その他', amount: 38500, tax: '課税仕入10%', department: '総務部' }], credit_lines: [{ credit_account: '未払費用', credit_amount_line: 38500, credit_tax: '対象外', credit_department: '総務部' }], reviewer: u(me), accounting: u(me), evidence: [], note: '請求書受領済み、翌月末支払' }, actions: ['submit', 'approve'] },
      { values: { voucher_no: 'JV-2026-00124', entry_date: day(-3), period: ym(), voucher_type: '給与仕訳', summary: '11月分給与計上', preparer: u(me), debit_lines: [{ account: '給与手当', amount: 3200000, department: '工事部' }], credit_lines: [{ credit_account: '預り金', credit_amount_line: 185000, credit_department: '工事部' }, { credit_account: '未払金', credit_amount_line: 3015000, credit_department: '工事部' }], reviewer: u(me), accounting: u(me), note: '給与台帳との照合済み' }, actions: ['submit', 'approve', 'post'] },
    ],
  },
  // ------------------------------------------------------------ 銀行照合
  {
    key: 'bank_reconciliation',
    category: '経理・財務',
    featured: true,
    name: '銀行口座・預金残高照合',
    icon: '🏧',
    description: '口座ごとに月末の銀行明細と帳簿残高を照合し、未記帳・未達項目の原因と解消状況を記録',
    highlights: ['銀行残高・帳簿残高・差額を口座別に管理', '未記帳・未達明細を取引単位で記録', '差額ゼロと明細確認後にレビュー・確定', '口座別・月別の照合状況ビュー', '照合期限超過を平日朝に通知'],
    fields: [
      f.text('title', '照合名', { ...req, help: '例: 2026年11月 本店 普通預金' }),
      f.text('period', '対象月', reqHalf),
      f.drop('account_name', '銀行口座', ['本店 普通預金', '本店 当座預金', '工事部 普通預金', '給与振込口座', 'その他'], reqHalf),
      f.date('as_of', '基準日', reqHalf),
      f.date('deadline', '照合期限', reqHalf),
      f.yen('bank_balance', '銀行明細の残高', reqHalf),
      f.yen('book_balance', '帳簿残高', reqHalf),
      f.calc('difference', '差額（銀行−帳簿）', 'bank_balance - book_balance', { unit: '円', decimals: 0, ...half }),
      f.table('items', '未達・未記帳明細', [
        f.date('tx_date', '取引日', req),
        f.text('description', '摘要', req),
        f.text('reference', '相手先・参照番号'),
        f.yen('deposit', '入金額'),
        f.yen('withdrawal', '出金額'),
        f.drop('state', '照合状況', ['銀行未達（帳簿記帳済）', '帳簿未記帳（銀行計上済）', '金額差異', '確認済み'], req),
        f.text('resolution', '原因・処理内容'),
      ]),
      f.user('owner', '照合担当', { ...reqHalf, default: '$me' }),
      f.user('reviewer', 'レビュー担当', reqHalf),
      f.date('reconciled_on', '照合完了日', half),
      f.file('statement', '銀行明細・残高証明'),
      f.file('ledger', '総勘定元帳・試算表'),
      f.area('note', '特記事項'),
    ],
    settings: {
      title_field: 'title',
      workflow: flow(
        [st('照合作業中', 'owner'), st('レビュー待ち', 'reviewer'), st('差し戻し', 'owner'), st('照合済み')],
        [
          act('submit', 'レビューに回す', '照合作業中', 'レビュー待ち', { condition: eq('difference', 0) }),
          act('back', '修正を依頼', 'レビュー待ち', '差し戻し', { comment: 'required' }),
          act('resubmit', '再レビューを依頼', '差し戻し', 'レビュー待ち', { condition: eq('difference', 0) }),
          act('approve', '照合を確定', 'レビュー待ち', '照合済み', { condition: eq('difference', 0) }),
        ],
      ),
    },
    views: [
      v.list('口座別照合一覧', ['period', 'account_name', 'as_of', 'bank_balance', 'book_balance', 'difference', '$status'], [], { field: 'as_of', dir: 'desc' }),
      v.list('差額あり', ['period', 'account_name', 'bank_balance', 'book_balance', 'difference', 'owner'], [ne('difference', 0), notStatus('照合済み')]),
      v.list('期限超過・未完了', ['deadline', 'title', 'account_name', 'owner', '$status'], [notStatus('照合済み'), cmp('deadline', 'lt', '$today')], { field: 'deadline', dir: 'asc' }),
      v.list('レビュー待ち（自分宛て）', ['period', 'account_name', 'owner', 'bank_balance', 'book_balance'], [myTasks, isStatus('レビュー待ち')]),
      v.board('口座照合の進捗', '$status', ['period', 'account_name', 'difference', 'deadline']),
    ],
    automations: [
      auto.notifyOnStatus('レビュー依頼を通知', 'レビュー待ち', ['field:reviewer'], '【預金照合】レビューをお願いします: {{record.title}}', '銀行残高 {{record.bank_balance}}円 / 帳簿残高 {{record.book_balance}}円'),
      auto.stampOnStatus('照合完了日を記録', '照合済み', 'reconciled_on'),
      auto.dailyCount('期限超過の照合を通知', '09:15', [notStatus('照合済み'), cmp('deadline', 'lt', '$today')], ['admins'], '【預金照合】期限超過 {{steps.1.count}} 件', '口座ごとの照合作業状況を確認してください。'),
    ],
    samples: (me) => [
      { values: { title: `${ym(1)} 本店 普通預金`, period: ym(1), account_name: '本店 普通預金', as_of: day(-8), deadline: day(-3), bank_balance: 18420500, book_balance: 18420500, items: [{ tx_date: day(-10), description: '振込手数料', deposit: 0, withdrawal: 330, state: '確認済み', resolution: '銀行手数料を仕訳計上済み' }], owner: u(me), reviewer: u(me), statement: [], ledger: [], note: '月末残高一致。明細全件確認済み。' }, actions: ['submit', 'approve'] },
      { values: { title: `${ym()} 工事部 普通預金`, period: ym(), account_name: '工事部 普通預金', as_of: day(0), deadline: day(5), bank_balance: 7623100, book_balance: 7600000, items: [{ tx_date: day(-1), description: 'A社 入金', reference: '振込名義 アオバケンセツ', deposit: 23000, withdrawal: 0, state: '帳簿未記帳（銀行計上済）', resolution: '入金消込・手数料確認待ち' }], owner: u(me), reviewer: u(me), statement: [], ledger: [] } },
    ],
  },
  // ------------------------------------------------------------ 小口現金
  {
    key: 'petty_cash',
    category: '経理・財務',
    name: '小口現金出納帳（金種表つき日次実査）',
    icon: '👛',
    description: '1日ごとに入金・出金を記帳し、前日残高から帳簿残高を自動計算。金種表で実際の現金を数えて差額を出し、上長が確認',
    highlights: ['入金・出金の明細から帳簿残高を自動計算', '金種表（1万円札〜1円玉）で実査額を自動計算', '帳簿と現金の差額を自動計算、差額があれば通知', '領収書の有無と勘定科目を明細ごとに記録', '補充の目安を下回ったら通知'],
    fields: [
      f.sec('sec_basic', '基本'),
      f.date('cash_date', '日付', { ...reqHalf, default: '$today' }),
      f.drop('box', '金庫・事業所', ['本社', '工事部 事務所', '工場'], reqHalf),
      f.yen('prev_balance', '前日残高', { ...reqHalf, help: '前日の帳簿残高' }),
      f.yen('refill_line', '補充の目安', { ...half, default: 30000 }),
      f.sec('sec_in', '入金'),
      f.table('ins', '入金', [f.text('in_desc', '摘要（補充・返金など）', req), f.yen('in_amount', '金額', req)]),
      f.calc('in_total', '入金合計', 'ins.in_amount', { unit: '円', decimals: 0, ...half }),
      f.sec('sec_out', '出金'),
      f.table('outs', '出金', [
        f.text('out_desc', '摘要（支払先・内容）', req),
        f.drop('out_account', '勘定科目', ACCOUNTS),
        f.text('out_person', '使用者'),
        f.drop('out_receipt', '領収書', ['あり', 'レシート', 'なし（出金伝票）']),
        f.yen('out_amount', '金額', req),
      ]),
      f.calc('out_total', '出金合計', 'outs.out_amount', { unit: '円', decimals: 0, ...half }),
      f.calc('book_balance', '帳簿残高', 'prev_balance + in_total - out_total', { unit: '円', decimals: 0, ...half }),
      f.calc('refill_gap', '補充の目安との差', 'book_balance - refill_line', { unit: '円', decimals: 0, ...half }),
      f.sec('sec_count', '金種表（実査）'),
      f.num('c10000', '1万円札', { ...half, unit: '枚', default: 0 }),
      f.num('c5000', '5千円札', { ...half, unit: '枚', default: 0 }),
      f.num('c1000', '千円札', { ...half, unit: '枚', default: 0 }),
      f.num('c500', '500円玉', { ...half, unit: '枚', default: 0 }),
      f.num('c100', '100円玉', { ...half, unit: '枚', default: 0 }),
      f.num('c50', '50円玉', { ...half, unit: '枚', default: 0 }),
      f.num('c10', '10円玉', { ...half, unit: '枚', default: 0 }),
      f.num('c5', '5円玉', { ...half, unit: '枚', default: 0 }),
      f.num('c1', '1円玉', { ...half, unit: '枚', default: 0 }),
      f.calc('actual', '実査額', 'c10000 * 10000 + c5000 * 5000 + c1000 * 1000 + c500 * 500 + c100 * 100 + c50 * 50 + c10 * 10 + c5 * 5 + c1', { unit: '円', decimals: 0, ...half }),
      f.calc('diff', '差額（実査 − 帳簿）', 'actual - book_balance', { unit: '円', decimals: 0, ...half, help: '0 でない場合は原因を記載。原因不明は「現金過不足」で処理' }),
      f.area('diff_reason', '差額の原因'),
      f.file('receipts', '領収書の画像'),
      f.user('keeper', '出納担当', { ...reqHalf, default: '$me' }),
      f.user('checker', '確認者（上長）', reqHalf),
    ],
    settings: { title_field: 'cash_date', workflow: stageFlow([['記帳済み', '確認する', 'checker'], ['確認済み', '']], false) },
    views: [
      v.list('出納帳（日付順）', ['cash_date', 'box', 'prev_balance', 'in_total', 'out_total', 'book_balance', 'diff', '$status'], [], { field: 'cash_date', dir: 'desc' }),
      v.list('差額が出た日', ['cash_date', 'box', 'book_balance', 'actual', 'diff', 'diff_reason'], [ne('diff', 0)], { field: 'cash_date', dir: 'desc' }),
      v.list('確認待ち（自分宛て）', ['cash_date', 'box', 'out_total', 'book_balance', 'diff'], [myTasks]),
      v.board('金庫別', 'box', ['cash_date', 'book_balance', 'diff']),
    ],
    automations: [
      auto.alertOnCreate('実査で差額が出たら通知', [ne('diff', 0)], ['field:checker', 'admins'], '【小口現金】差額 {{record.diff}}円（{{record.box}} {{record.cash_date}}）', '帳簿 {{record.book_balance}}円 / 実査 {{record.actual}}円。出金伝票の記入漏れ・釣銭の誤りを確認してください。'),
      auto.alertOnCreate('補充の目安を下回ったら通知', [cmp('refill_gap', 'lt', 0)], ['admins'], '【小口現金】残高が補充の目安を下回りました（{{record.box}}）', '帳簿残高 {{record.book_balance}}円'),
      auto.remind('小口現金の締めリマインド（平日17:00）', '17:00', ['field:keeper'], '【小口現金】本日の記帳と金種表の実査をお願いします'),
    ],
    samples: (me) => {
      const rows: [number, number, number, [string, string, string, number][], [string, number][]][] = [
        [3, 50000, 0, [['ENEOS 中央SS', '旅費交通費', 'あり', 4200], ['切手 84円×20枚', '通信費', 'あり', 1680]], []],
        [2, 44120, 0, [['コンビニ 来客用お茶', '会議費', 'レシート', 980], ['駐車場代（A邸）', '旅費交通費', 'なし（出金伝票）', 600]], []],
        [1, 42540, 1, [['ホームセンター 養生テープ', '消耗品費', 'あり', 3278]], [['口座から補充', 20000]]],
      ]
      return rows.map(([n, prev, i0, outs, ins], i): TemplateSample => {
        const out = outs.reduce((a, r) => a + r[3], 0)
        const inn = ins.reduce((a, r) => a + r[1], 0)
        let rest = prev + inn - out - (i === 1 ? 100 : 0) // 2件目は100円の不足
        const c10000 = Math.floor(rest / 10000); rest -= c10000 * 10000
        const c1000 = Math.floor(rest / 1000); rest -= c1000 * 1000
        const c100 = Math.floor(rest / 100); rest -= c100 * 100
        const c10 = Math.floor(rest / 10); rest -= c10 * 10
        return {
          values: {
            cash_date: day(-n), box: '本社', prev_balance: prev, refill_line: 30000,
            ins: ins.map(([in_desc, in_amount]) => ({ in_desc, in_amount })),
            outs: outs.map(([out_desc, out_account, out_receipt, out_amount]) => ({ out_desc, out_account, out_receipt, out_amount, out_person: '山田' })),
            c10000, c1000, c100, c10, c1: rest,
            diff_reason: i === 1 ? '駐車場代の出金伝票の金額誤り（700円 → 600円）の可能性。確認中' : '',
            keeper: u(me), checker: u(me),
          },
          actions: i0 ? [] : ['next1'],
        }
      })
    },
  },

  // ------------------------------------------------------------ 仮払金
  {
    key: 'advance',
    category: '経理・財務',
    name: '仮払金の申請・精算',
    icon: '💵',
    description: '出張・現場の立替などで前もって現金を受け取り、使った後に実費で精算。仮払額と実費の差額（返金 / 追加支給）を自動計算し、精算漏れを通知',
    highlights: ['申請 → 承認 → 経理が仮払 → 本人が精算 → 経理確認', '実費の明細から差額（返金・追加支給）を自動計算', '精算予定日を過ぎた未精算を毎朝通知', '仮払残高（未精算）の一覧', '精算日を自動記録'],
    fields: [
      f.sec('sec_req', '申請'),
      f.text('title', '用途', { ...req, help: '例: 大阪出張（11/12〜11/14）の交通費・宿泊費' }),
      f.user('applicant', '申請者', { ...reqHalf, default: '$me' }),
      f.drop('department', '部署', DEPTS, half),
      f.yen('advance', '仮払額', reqHalf),
      f.date('needed_on', '受取希望日', reqHalf),
      f.date('settle_by', '精算予定日', { ...reqHalf, help: '用務終了から1週間以内が目安' }),
      f.radio('how', '受取方法', ['現金', '口座振込'], { ...half, default: '口座振込' }),
      f.area('purpose', '必要な理由・内訳の見込み'),
      f.sec('sec_settle', '精算'),
      f.table('items', '実費の明細', [f.date('used_on', '日付'), f.drop('account', '勘定科目', ACCOUNTS), f.text('detail', '内容'), f.yen('amount', '金額', req)]),
      f.calc('actual', '実費合計', 'items.amount', { unit: '円', decimals: 0, ...half }),
      f.calc('balance', '差額（＋返金 / −追加支給）', 'advance - actual', { unit: '円', decimals: 0, ...half }),
      f.file('receipts', '領収書'),
      f.date('settled_on', '精算日', half),
      f.sec('sec_ap', '承認'),
      f.user('approver', '承認者（上長）', reqHalf),
      f.user('accounting', '経理担当', reqHalf),
    ],
    settings: {
      title_field: 'title',
      workflow: flow(
        [st('下書き', 'creator'), st('承認待ち', 'approver'), st('差し戻し', 'creator'), st('仮払待ち', 'accounting'), st('精算待ち', 'creator'), st('精算確認', 'accounting'), st('精算済み')],
        [
          act('submit', '申請する', '下書き', '承認待ち'),
          act('approve', '承認する', '承認待ち', '仮払待ち', { comment: 'optional' }),
          act('reject', '差し戻す', '承認待ち', '差し戻し', { comment: 'required' }),
          act('resubmit', '再申請する', '差し戻し', '承認待ち'),
          act('pay', '仮払した', '仮払待ち', '精算待ち'),
          act('settle', '精算を提出', '精算待ち', '精算確認'),
          act('back', '精算を差し戻す', '精算確認', '精算待ち', { comment: 'required' }),
          act('done', '精算完了', '精算確認', '精算済み'),
        ],
      ),
    },
    views: [
      v.list('仮払残高（未精算）', ['settle_by', 'applicant', 'title', 'advance', '$status'], [cmp('$status', 'in', ['精算待ち', '精算確認'])], { field: 'settle_by', dir: 'asc' }),
      v.list('精算予定日を過ぎた', ['settle_by', 'applicant', 'title', 'advance'], [isStatus('精算待ち'), cmp('settle_by', 'lt', '$today')], { field: 'settle_by', dir: 'asc' }),
      v.list('処理待ち（自分宛て）', ['title', 'applicant', 'advance', 'actual', 'balance', '$status'], [myTasks]),
      v.list('自分の仮払', ['title', 'advance', 'balance', '$status'], [mine('applicant')]),
      v.board('進捗ボード', '$status', ['applicant', 'advance']),
    ],
    automations: [
      auto.notifyOnStatus('仮払の依頼を経理へ通知', '仮払待ち', ['field:accounting'], '【仮払】支払依頼: {{record.title}}（{{record.advance}}円）', '受取希望日 {{record.needed_on}} / {{record.how}}'),
      auto.dailyCount('精算予定日を過ぎた仮払を毎朝通知', '09:00', [isStatus('精算待ち'), cmp('settle_by', 'lt', '$today')], ['admins'], '【仮払】精算予定日を過ぎた未精算 {{steps.1.count}} 件', '決算期をまたぐ仮払金は残高の確認が必要です。'),
      auto.stampOnStatus('精算日を記録', '精算済み', 'settled_on'),
    ],
    samples: (me) => {
      const p = { applicant: u(me), approver: u(me), accounting: u(me) }
      return [
        { values: { ...p, title: '大阪出張（D工場 打合せ）', department: '工事部', advance: 60000, needed_on: day(-12), settle_by: day(-2), purpose: '新幹線往復・宿泊2泊', items: [{ used_on: day(-10), account: '旅費交通費', detail: '新幹線 東京⇔新大阪', amount: 29440 }, { used_on: day(-10), account: '旅費交通費', detail: 'ホテル 2泊', amount: 21600 }, { used_on: day(-9), account: '旅費交通費', detail: '現地タクシー', amount: 2380 }] }, actions: ['submit', 'approve', 'pay', 'settle'] },
        { values: { ...p, title: 'C現場 資材の現地購入', department: '工事部', advance: 30000, needed_on: day(-6), settle_by: day(-1) }, actions: ['submit', 'approve', 'pay'] },
        { values: { ...p, title: '展示会 出展の雑費', department: '営業部', advance: 20000, needed_on: day(5), settle_by: day(12) }, actions: ['submit'] },
      ]
    },
  },

  // ------------------------------------------------------------ 交際費
  {
    key: 'entertainment',
    category: '経理・財務',
    name: '交際費・会議費の申請（1人1万円基準）',
    icon: '🍶',
    description: '接待・会食・贈答の事前 / 事後申請。参加者と人数から1人あたりの金額を自動計算し、1人1万円以下の飲食費（交際費から除外できる）を判定するための記録を残す',
    highlights: ['1人あたりの飲食費を自動計算', '1万円以下の飲食費に必要な記載事項（参加者・人数・店名）を必須に', '接待飲食・社内飲食・会議費・贈答を区分', '相手先・目的の記録', '1件5万円以上は部長に通知'],
    fields: [
      f.sec('sec_basic', '内容'),
      f.date('held_on', '実施日', reqHalf),
      f.radio('kind', '区分', ['接待飲食（社外の人を含む）', '社内のみの飲食', '会議費（会議中の弁当・茶菓）', '贈答（お中元・お歳暮・手土産）', 'ゴルフ・観劇など'], { ...req, help: '社内の人だけの飲食は1人1万円以下でも交際費（または福利厚生費）。1万円基準は社外の人を含む飲食が対象' }),
      f.radio('timing', '申請のタイミング', ['事前申請', '事後報告'], { ...half, default: '事前申請' }),
      f.text('client', '相手先（会社名）', reqHalf),
      f.area('purpose', '目的', { ...req, help: '例: A邸 竣工の慰労と次期案件（外構）の打合せ' }),
      f.sec('sec_people', '参加者（飲食の場合は必須）'),
      f.table('guests', '相手方の参加者', [f.text('g_name', '氏名', req), f.text('g_title', '役職'), f.text('g_relation', '関係（取引先・施主など）')]),
      f.table('ours', '当社の参加者', [f.text('o_name', '氏名', req), f.text('o_title', '役職')]),
      f.num('n_guests', '相手方の人数', { ...reqHalf, unit: '名' }),
      f.num('n_ours', '当社の人数', { ...reqHalf, unit: '名' }),
      f.calc('persons', '参加人数', 'n_guests + n_ours', { unit: '名', ...half }),
      f.sec('sec_money', '金額・店舗'),
      f.text('shop', '店名', reqHalf),
      f.text('shop_address', '店舗の所在地', half),
      f.yen('amount', '金額（税込）', reqHalf),
      f.calc('per_person', '1人あたり', 'ROUND(amount / persons)', { unit: '円', ...half, help: '税込経理の場合は税込、税抜経理の場合は税抜で判定' }),
      f.radio('payment', '支払方法', ['法人カード', '立替（経費精算）', '請求書払い'], half),
      f.file('receipt', '領収書'),
      f.sec('sec_ap', '承認'),
      f.user('applicant', '申請者', { ...reqHalf, default: '$me' }),
      f.user('approver', '承認者（上長）', reqHalf),
      f.user('accounting', '経理（科目判定）', reqHalf),
      f.radio('account', '経理の科目判定', ['交際費（損金算入限度あり）', '会議費（1人1万円以下の飲食費）', '会議費（会議中の飲食）', '福利厚生費', '広告宣伝費'], half),
    ],
    settings: { title_field: 'client', workflow: approvalFlow({ approver: 'approver', after: { name: '経理確認', assigneeField: 'accounting', action: '科目を確定' }, done: '確定' }) },
    views: [
      v.list('1人1万円以下の接待飲食', ['held_on', 'client', 'shop', 'persons', 'amount', 'per_person'], [eq('kind', '接待飲食（社外の人を含む）'), cmp('per_person', 'lte', 10000)], { field: 'held_on', dir: 'desc' }),
      v.list('交際費になるもの', ['held_on', 'kind', 'client', 'amount', 'per_person', 'account'], [eq('account', '交際費（損金算入限度あり）')], { field: 'held_on', dir: 'desc' }),
      v.list('承認・確認待ち（自分宛て）', ['held_on', 'client', 'kind', 'amount', 'applicant'], [myTasks]),
      v.list('相手先別', ['client', 'held_on', 'kind', 'amount'], [], { field: 'client', dir: 'asc' }),
      v.cal('交際カレンダー', 'held_on'),
    ],
    automations: [
      auto.alertOnCreate('1件5万円以上は管理者に通知', [cmp('amount', 'gte', 50000)], ['admins'], '【交際費】5万円以上の申請: {{record.client}}（{{record.amount}}円）', '目的: {{record.purpose}}'),
      auto.notifyOnStatus('科目判定を経理へ依頼', '経理確認', ['field:accounting'], '【交際費】科目の確認: {{record.client}}', '区分: {{record.kind}} / 1人あたり {{record.per_person}}円'),
    ],
    samples: (me) => {
      const p = { applicant: u(me), approver: u(me), accounting: u(me) }
      return [
        { values: { ...p, held_on: day(-7), kind: '接待飲食（社外の人を含む）', timing: '事後報告', client: '株式会社アオバ建設', purpose: '事務所改修の竣工慰労と次期案件の打合せ', guests: [{ g_name: '青葉 一郎', g_title: '部長', g_relation: '施主' }, { g_name: '緑川 二郎', g_title: '課長', g_relation: '施主' }], ours: [{ o_name: '山田 太郎', o_title: '課長' }], n_guests: 2, n_ours: 1, shop: '和食処 さくら', shop_address: '東京都中央区銀座1-1-1', amount: 26400, payment: '法人カード', account: '会議費（1人1万円以下の飲食費）' }, actions: ['submit', 'approve', 'finish'] },
        { values: { ...p, held_on: day(3), kind: '接待飲食（社外の人を含む）', client: 'ミドリ不動産株式会社', purpose: '共用部塗装の受注御礼', n_guests: 3, n_ours: 2, shop: '割烹 みなと', amount: 75000, payment: '請求書払い' }, actions: ['submit'] },
        { values: { ...p, held_on: day(-20), kind: '贈答（お中元・お歳暮・手土産）', client: '東邦自動車部品', purpose: 'お歳暮', n_guests: 0, n_ours: 0, shop: '日本橋 百貨店', amount: 5400, payment: '立替（経費精算）', account: '交際費（損金算入限度あり）' }, actions: ['submit', 'approve', 'finish'] },
      ]
    },
  },

  // ------------------------------------------------------------ 法人カード
  {
    key: 'corp_card',
    category: '経理・財務',
    name: '法人カード 利用明細の照合',
    icon: '💳',
    description: '月ごとのカード利用明細を、利用者が用途・勘定科目・領収書とともに報告。カード会社の請求額との差額を自動で出して、経理が照合',
    highlights: ['利用ごとに用途・勘定科目・領収書の有無', '利用合計とカード会社の請求額の差額を自動計算', '領収書のない利用は理由を記載', '利用者 → 上長承認 → 経理照合', '毎週月曜に未報告を通知'],
    fields: [
      f.text('month', '利用月', { ...reqHalf, help: '例: 2026年11月' }),
      f.text('card', 'カード（管理名）', { ...reqHalf, help: 'カード番号は入力しないでください。例: 営業部カード③' }),
      f.user('holder', '利用者', { ...reqHalf, default: '$me' }),
      f.drop('department', '部署', DEPTS, half),
      f.table('uses', '利用明細', [f.date('used_on', '利用日', req), f.text('shop', '利用先', req), f.drop('account', '勘定科目', ACCOUNTS), f.text('purpose', '用途・案件'), f.drop('receipt', '領収書', ['あり', 'なし（理由を備考に）']), f.yen('amount', '金額', req)]),
      f.calc('total', '利用合計', 'uses.amount', { unit: '円', decimals: 0, ...half }),
      f.yen('statement', 'カード会社の請求額', { ...half, help: '利用明細書（Web明細）の金額' }),
      f.calc('diff', '差額', 'statement - total', { unit: '円', decimals: 0, ...half, help: '0 になるまで報告漏れ・二重計上を確認' }),
      f.area('note', '備考（領収書がない理由など）'),
      f.file('statement_file', '利用明細書'),
      f.file('receipts', '領収書'),
      f.user('approver', '承認者（上長）', reqHalf),
      f.user('accounting', '経理担当', reqHalf),
    ],
    settings: { title_field: 'month', workflow: approvalFlow({ approver: 'approver', submit: '報告する', after: { name: '経理照合', assigneeField: 'accounting', action: '照合完了' }, done: '照合済み' }) },
    views: [
      v.list('差額がある報告', ['month', 'card', 'holder', 'total', 'statement', 'diff'], [ne('diff', 0)]),
      v.list('処理待ち（自分宛て）', ['month', 'card', 'holder', 'total', '$status'], [myTasks]),
      v.list('月別', ['month', 'card', 'holder', 'total', '$status'], [], { field: 'month', dir: 'desc' }),
      v.board('照合の状況', '$status', ['card', 'holder', 'total']),
    ],
    automations: [
      auto.dailyCount('未報告・差し戻しを毎週通知', '09:00', [cmp('$status', 'in', ['下書き', '差し戻し'])], ['admins'], '【法人カード】未報告 {{steps.1.count}} 件', '締め日までに利用明細の報告をお願いします。', [1]),
      alertOnStatus('差額が残ったまま経理に回ったら通知', '経理照合', [ne('diff', 0)], ['field:accounting'], '【法人カード】請求額との差額 {{record.diff}}円: {{record.card}}（{{record.month}}）'),
    ],
    samples: (me) => {
      const p = { holder: u(me), approver: u(me), accounting: u(me) }
      return [
        { values: { ...p, month: ym(1), card: '営業部カード①', department: '営業部', uses: [{ used_on: day(-35), shop: 'JR東海', account: '旅費交通費', purpose: '大阪出張', receipt: 'あり', amount: 29440 }, { used_on: day(-30), shop: 'Amazon', account: '事務用品費', purpose: 'トナー', receipt: 'あり', amount: 9800 }, { used_on: day(-28), shop: '和食処 さくら', account: '交際費', purpose: 'アオバ建設 会食', receipt: 'あり', amount: 26400 }], statement: 65640 }, actions: ['submit', 'approve'] },
        { values: { ...p, month: ym(1), card: '工事部カード②', department: '工事部', uses: [{ used_on: day(-33), shop: 'ENEOS', account: '旅費交通費', purpose: 'C現場', receipt: 'あり', amount: 6200 }, { used_on: day(-25), shop: 'コインパーキング', account: '旅費交通費', purpose: 'A邸', receipt: 'なし（理由を備考に）', amount: 800 }], statement: 9200, note: '駐車場は精算機の領収書が出なかったため' }, actions: ['submit'] },
      ]
    },
  },

  // ------------------------------------------------------------ 月次決算
  {
    key: 'monthly_close',
    category: '経理・財務',
    featured: true,
    name: '月次決算チェックリスト',
    icon: '📒',
    description: '月次決算の作業（現預金・債権債務・損益の計上・給与と税・報告）をチェックリストで進め、主要な数値と前月差を記録。レビュー → 確定まで',
    highlights: ['5分野・約20項目の締め作業をチェックリストで', '売上・粗利・営業利益と利益率を自動計算', '前年同月比を自動計算', '締め期限（第5営業日など）を過ぎたら通知', '担当者 → レビュー → 確定'],
    fields: [
      f.text('period', '対象月', { ...reqHalf, help: '例: 2026年11月' }),
      f.date('deadline', '締め期限', { ...reqHalf, help: '例: 翌月第5営業日' }),
      f.user('owner', '担当者', { ...reqHalf, default: '$me' }),
      f.user('reviewer', 'レビュー担当', reqHalf),
      f.sec('sec_cash', '現預金'),
      f.check('c_cash', '現預金', ['預金残高と通帳・Web明細の照合', '小口現金の実査', '入金の消込（売掛金）', '借入金残高と返済予定表の照合']),
      f.sec('sec_ar', '債権・債務'),
      f.check('c_arap', '債権・債務', ['売掛金の残高確認・滞留（60日超）のチェック', '請求書の未着（買掛金・未払金）の確認', '仮払金・立替金の残高確認', '前払金・前受金の確認']),
      f.sec('sec_pl', '損益の計上'),
      f.check('c_pl', '損益', ['売上の計上（出荷・検収・工事進行基準）', '仕入・外注費の計上（検収分）', '棚卸資産・未成工事支出金の計上', '経過勘定（前払費用・未払費用・未収収益）', '減価償却費の月割計上', '賞与引当金・退職給付費用の月割計上']),
      f.sec('sec_tax', '給与・税'),
      f.check('c_tax', '給与・税', ['給与・社会保険料の仕訳', '源泉所得税・住民税（預り金）の残高確認', '消費税（仮受・仮払）と税区分の確認', '法人税等の月割計上（任意）']),
      f.sec('sec_rep', '報告'),
      f.check('c_rep', '報告', ['試算表の作成', '前月・前年同月との増減分析', '部門別損益の作成', '経営会議資料の提出']),
      f.sec('sec_num', '主要な数値'),
      f.yen('sales', '売上高', half),
      f.yen('gross', '売上総利益（粗利）', half),
      f.yen('op_profit', '営業利益', half),
      f.yen('sales_ly', '前年同月の売上高', half),
      f.calc('gross_rate', '粗利率', 'ROUND(gross / sales * 100, 1)', { unit: '%', decimals: 1, ...half }),
      f.calc('op_rate', '営業利益率', 'ROUND(op_profit / sales * 100, 1)', { unit: '%', decimals: 1, ...half }),
      f.calc('yoy', '売上 前年同月比', 'ROUND(sales / sales_ly * 100, 1)', { unit: '%', decimals: 1, ...half }),
      f.yen('cash_end', '月末の現預金残高', half),
      f.area('analysis', '増減の要因・特記事項'),
      f.area('review_comment', 'レビューのコメント'),
      f.file('files', '試算表・資料'),
    ],
    settings: {
      title_field: 'period',
      workflow: flow(
        [st('作業中', 'owner'), st('レビュー待ち', 'reviewer'), st('確定')],
        [act('review', 'レビューに回す', '作業中', 'レビュー待ち'), act('back', '修正を依頼', 'レビュー待ち', '作業中', { comment: 'required' }), act('fix', '確定する', 'レビュー待ち', '確定', { comment: 'optional' })],
      ),
    },
    views: [
      v.list('月次の推移', ['period', 'sales', 'gross_rate', 'op_profit', 'op_rate', 'yoy', 'cash_end', '$status'], [], { field: 'period', dir: 'desc' }),
      v.list('締め期限を過ぎた', ['period', 'deadline', 'owner', '$status'], [notStatus('確定'), cmp('deadline', 'lt', '$today')]),
      v.list('レビュー待ち（自分宛て）', ['period', 'owner', 'sales', 'op_profit'], [myTasks, isStatus('レビュー待ち')]),
      v.board('進捗', '$status', ['period', 'deadline']),
    ],
    automations: [
      auto.dailyCount('締め期限を過ぎた月次決算を通知', '09:00', [notStatus('確定'), cmp('deadline', 'lt', '$today')], ['admins'], '【月次決算】締め期限を過ぎています（{{steps.1.count}} 件）'),
      auto.notifyOnStatus('レビューの依頼を通知', 'レビュー待ち', ['field:reviewer'], '【月次決算】{{record.period}} のレビュー依頼', '売上 {{record.sales}}円 / 営業利益 {{record.op_profit}}円（{{record.op_rate}}%）'),
      auto.notifyOnStatus('確定を管理者へ通知', '確定', ['admins'], '【月次決算】{{record.period}} が確定しました', '売上 {{record.sales}}円 / 営業利益 {{record.op_profit}}円 / 前年同月比 {{record.yoy}}%'),
    ],
    samples: (me) => {
      const all = {
        c_cash: ['預金残高と通帳・Web明細の照合', '小口現金の実査', '入金の消込（売掛金）', '借入金残高と返済予定表の照合'],
        c_arap: ['売掛金の残高確認・滞留（60日超）のチェック', '請求書の未着（買掛金・未払金）の確認', '仮払金・立替金の残高確認', '前払金・前受金の確認'],
        c_pl: ['売上の計上（出荷・検収・工事進行基準）', '仕入・外注費の計上（検収分）', '棚卸資産・未成工事支出金の計上', '経過勘定（前払費用・未払費用・未収収益）', '減価償却費の月割計上', '賞与引当金・退職給付費用の月割計上'],
        c_tax: ['給与・社会保険料の仕訳', '源泉所得税・住民税（預り金）の残高確認', '消費税（仮受・仮払）と税区分の確認'],
        c_rep: ['試算表の作成', '前月・前年同月との増減分析', '部門別損益の作成', '経営会議資料の提出'],
      }
      return [
        { values: { ...all, period: ym(2), deadline: day(-28), owner: u(me), reviewer: u(me), sales: 48200000, gross: 10120000, op_profit: 3150000, sales_ly: 44100000, cash_end: 63500000, analysis: 'A邸・B社の完成工事で売上増。資材高騰で粗利率は前年比 −1.2pt。' }, actions: ['review', 'fix'] },
        { values: { period: ym(1), deadline: day(3), owner: u(me), reviewer: u(me), c_cash: all.c_cash, c_arap: all.c_arap.slice(0, 2), c_pl: all.c_pl.slice(0, 3), sales: 39800000, gross: 8600000, sales_ly: 41000000 } },
      ]
    },
  },

  // ------------------------------------------------------------ 予実管理
  {
    key: 'budget',
    category: '経理・財務',
    name: '部門別 予算実績管理（予実）',
    icon: '📈',
    description: '部門・月ごとに売上と経費の予算と実績を入力し、差異・達成率・営業利益を自動計算。差異の大きい科目の要因と対策を記録',
    highlights: ['収益と経費を科目ごとに予算・実績・差異', '売上達成率・経費消化率・部門利益を自動計算', '部門利益が予算を下回ったら通知', '部門別・月別の一覧', '部門長が要因と対策を記入 → 経営企画が確認'],
    fields: [
      f.text('period', '対象月', { ...reqHalf, help: '例: 2026年11月' }),
      f.drop('department', '部門', DEPTS, reqHalf),
      f.user('manager', '部門長', { ...reqHalf, default: '$me' }),
      f.user('planner', '経営企画・経理', reqHalf),
      f.sec('sec_rev', '収益'),
      f.table('revenues', '収益', [f.drop('r_item', '科目', ['売上高（工事）', '売上高（製品）', '売上高（保守・サービス）', 'その他の収益']), f.yen('r_budget', '予算'), f.yen('r_actual', '実績'), f.calc('r_diff', '差異', 'r_actual - r_budget', { unit: '円', decimals: 0 })]),
      f.calc('rev_budget', '収益 予算', 'revenues.r_budget', { unit: '円', decimals: 0, ...half }),
      f.calc('rev_actual', '収益 実績', 'revenues.r_actual', { unit: '円', decimals: 0, ...half }),
      f.calc('rev_rate', '売上達成率', 'ROUND(rev_actual / rev_budget * 100, 1)', { unit: '%', decimals: 1, ...half }),
      f.sec('sec_cost', '原価・経費'),
      f.table('costs', '原価・経費', [f.drop('c_item', '科目', ['材料費', '外注費', '労務費', '人件費（給与・賞与・法定福利）', '旅費交通費', '広告宣伝費', '地代家賃', '減価償却費', '交際費', 'その他経費']), f.yen('c_budget', '予算'), f.yen('c_actual', '実績'), f.calc('c_diff', '差異（＋は超過）', 'c_actual - c_budget', { unit: '円', decimals: 0 })]),
      f.calc('cost_budget', '原価・経費 予算', 'costs.c_budget', { unit: '円', decimals: 0, ...half }),
      f.calc('cost_actual', '原価・経費 実績', 'costs.c_actual', { unit: '円', decimals: 0, ...half }),
      f.calc('cost_rate', '経費の消化率', 'ROUND(cost_actual / cost_budget * 100, 1)', { unit: '%', decimals: 1, ...half }),
      f.sec('sec_profit', '部門利益'),
      f.calc('profit_budget', '部門利益 予算', 'rev_budget - cost_budget', { unit: '円', decimals: 0, ...half }),
      f.calc('profit_actual', '部門利益 実績', 'rev_actual - cost_actual', { unit: '円', decimals: 0, ...half }),
      f.calc('profit_diff', '部門利益の差異', 'profit_actual - profit_budget', { unit: '円', decimals: 0, ...half }),
      f.area('reasons', '差異の要因（科目ごと）', { help: '±10%を超える科目は必ず記入' }),
      f.area('actions', '今後の対策・着地見込み'),
      f.area('planner_comment', '経営企画のコメント'),
    ],
    settings: { title_field: 'department', workflow: stageFlow([['入力中', '要因を記入して提出', 'manager'], ['確認待ち', '確認済みにする', 'planner'], ['確認済み', '']]) },
    views: [
      v.list('部門別（最新月）', ['period', 'department', 'rev_rate', 'cost_rate', 'profit_actual', 'profit_diff', '$status'], [], { field: 'period', dir: 'desc' }),
      v.list('利益が予算未達', ['period', 'department', 'profit_budget', 'profit_actual', 'profit_diff', 'reasons'], [cmp('profit_diff', 'lt', 0)], { field: 'profit_diff', dir: 'asc' }),
      v.board('部門ボード', 'department', ['period', 'rev_rate', 'profit_diff']),
      v.list('確認待ち（自分宛て）', ['period', 'department', 'profit_diff'], [myTasks]),
    ],
    automations: [alertOnStatus('利益が予算未達なら管理者へ通知', '確認待ち', [cmp('profit_diff', 'lt', 0)], ['admins', 'field:planner'], '【予実】{{record.department}} {{record.period}}: 部門利益が予算を {{record.profit_diff}}円 下回り', '要因: {{record.reasons}}')],
    samples: (me) => {
      const mk = (period: string, department: string, r: [string, number, number][], c: [string, number, number][], status: string[], reasons = ''): TemplateSample => ({
        values: { period, department, manager: u(me), planner: u(me), revenues: r.map(([r_item, r_budget, r_actual]) => ({ r_item, r_budget, r_actual })), costs: c.map(([c_item, c_budget, c_actual]) => ({ c_item, c_budget, c_actual })), reasons },
        actions: status,
      })
      return [
        mk(ym(1), '工事部', [['売上高（工事）', 32000000, 29500000]], [['材料費', 9000000, 9600000], ['外注費', 11000000, 10200000], ['労務費', 4000000, 4100000], ['旅費交通費', 300000, 280000]], ['next1'], '材料費: 合板・石膏ボードの値上げ（+6.7%）。売上: B社改装の引渡しが翌月にずれた。'),
        mk(ym(1), '営業部', [['売上高（保守・サービス）', 3500000, 3920000], ['その他の収益', 0, 120000]], [['人件費（給与・賞与・法定福利）', 2100000, 2100000], ['広告宣伝費', 400000, 520000], ['交際費', 150000, 96000]], ['next1', 'next2'], '広告宣伝費: 展示会の追加出展。保守契約の新規3件で売上は予算超過。'),
        mk(ym(0), '製造部', [['売上高（製品）', 18000000, 0]], [['材料費', 7200000, 0], ['労務費', 5100000, 0]], []),
      ]
    },
  },

  // ------------------------------------------------------------ 資金繰り表
  {
    key: 'cash_plan',
    category: '経理・財務',
    name: '資金繰り表（月次の計画・実績）',
    icon: '🏧',
    description: '月ごとに前月繰越・収入・支出・翌月繰越を記録。計画と実績を分けて入力し、安全ラインを下回る月を事前に警告',
    highlights: ['経常収入・経常支出・財務収支の区分', '収入合計・支出合計・翌月繰越を自動計算', '安全ライン（例: 月商1.5か月分）との差を自動計算', '翌月繰越が安全ラインを下回ると通知', '計画 / 実績を分けて推移を確認'],
    fields: [
      f.text('month', '対象月', { ...reqHalf, help: '例: 2027年1月' }),
      f.radio('kind', '区分', ['計画（見込み）', '実績'], { ...reqHalf, default: '計画（見込み）' }),
      f.yen('opening', '前月繰越（月初の現預金）', reqHalf),
      f.yen('safety', '安全ライン', { ...half, help: '最低限手元に残したい資金。例: 月商の1〜1.5か月分 / 固定費の3か月分' }),
      f.sec('sec_in', '収入'),
      f.table('incomes', '収入', [f.drop('i_kind', '区分', ['売掛金の回収', '現金売上', '手形・でんさいの期日入金', '前受金', '借入（財務収入）', '補助金・助成金', 'その他の収入']), f.text('i_note', '内容・相手先'), f.yen('i_amount', '金額', req)]),
      f.calc('in_total', '収入合計', 'incomes.i_amount', { unit: '円', decimals: 0, ...half }),
      f.sec('sec_out', '支出'),
      f.table('outgoes', '支出', [f.drop('o_kind', '区分', ['買掛金・外注費の支払', '給与・賞与', '社会保険料', '源泉所得税・住民税', '法人税・消費税', '家賃・リース料', '水道光熱・通信', '借入金の返済（財務支出）', '設備投資', 'その他の支出']), f.text('o_note', '内容・相手先'), f.yen('o_amount', '金額', req)]),
      f.calc('out_total', '支出合計', 'outgoes.o_amount', { unit: '円', decimals: 0, ...half }),
      f.calc('net', '当月の収支', 'in_total - out_total', { unit: '円', decimals: 0, ...half }),
      f.calc('closing', '翌月繰越', 'opening + net', { unit: '円', decimals: 0, ...half }),
      f.calc('margin', '安全ラインとの差', 'closing - safety', { unit: '円', decimals: 0, ...half }),
      f.area('memo', '資金調達・支払調整の方針'),
      f.user('owner', '担当', { ...half, default: '$me' }),
    ],
    settings: { title_field: 'month', workflow: stageFlow([['作成中', '確定する', 'owner'], ['確定', '']], false) },
    views: [
      v.list('資金繰りの推移', ['month', 'kind', 'opening', 'in_total', 'out_total', 'closing', 'margin'], [], { field: 'month', dir: 'asc' }),
      v.list('安全ラインを下回る月', ['month', 'kind', 'closing', 'safety', 'margin', 'memo'], [cmp('margin', 'lt', 0)], { field: 'month', dir: 'asc' }),
      v.list('計画のみ', ['month', 'closing', 'margin'], [eq('kind', '計画（見込み）')], { field: 'month', dir: 'asc' }),
    ],
    automations: [
      auto.alertOnCreate('安全ラインを下回る見込みを通知', [cmp('margin', 'lt', 0)], ['admins'], '【資金繰り】{{record.month}}（{{record.kind}}）の翌月繰越が安全ラインを下回ります', '翌月繰越 {{record.closing}}円 / 不足 {{record.margin}}円。入金の前倒し・借入・支払条件の調整を検討してください。'),
    ],
    samples: (me) => {
      const base = (month: string, kind: string, opening: number, extraOut: number): TemplateSample => ({
        values: {
          month, kind, opening, safety: 40000000, owner: u(me),
          incomes: [{ i_kind: '売掛金の回収', i_note: '工事代金', i_amount: 36000000 }, { i_kind: '手形・でんさいの期日入金', i_amount: 4500000 }],
          outgoes: [
            { o_kind: '買掛金・外注費の支払', o_note: '材料・外注', o_amount: 21000000 },
            { o_kind: '給与・賞与', o_note: extraOut ? '冬季賞与を含む' : '', o_amount: 9800000 + extraOut },
            { o_kind: '社会保険料', o_amount: 2900000 },
            { o_kind: '源泉所得税・住民税', o_amount: 900000 },
            { o_kind: '家賃・リース料', o_amount: 1200000 },
            { o_kind: '借入金の返済（財務支出）', o_amount: 1500000 },
          ],
          memo: extraOut ? '賞与支給月。B社の工事代金（1,200万円）の入金を前倒しで依頼中。' : '',
        },
        actions: kind === '実績' ? ['next1'] : [],
      })
      return [base(ym(1), '実績', 61000000, 0), base(ym(0), '計画（見込み）', 64200000, 0), base(ym(-1), '計画（見込み）', 67400000, 28000000)]
    },
  },

  // ------------------------------------------------------------ 税務・届出カレンダー
  {
    key: 'tax_calendar',
    category: '経理・財務',
    featured: true,
    name: '税務・社会保険の届出カレンダー',
    icon: '🗓️',
    description: '源泉所得税・住民税の納付、法定調書、償却資産申告、年度更新、算定基礎届、法人税・消費税の申告など、毎月・毎年の期限をカレンダーで管理。期限7日前から通知',
    highlights: ['税務・社会保険・労働保険の主な期限をサンプルで用意', '期限7日以内の未完了を毎朝通知', '電子申告（e-Tax・eLTAX・e-Gov）の利用を記録', '納付額と提出日を記録', '提出控え・受信通知を添付'],
    fields: [
      f.text('title', '手続き', req),
      f.radio('kind', '区分', ['国税', '地方税', '社会保険', '労働保険', '会社法・その他'], { ...reqHalf }),
      f.radio('cycle', '頻度', ['毎月', '年2回', '毎年', '都度'], half),
      f.text('period', '対象期間', { ...half, help: '例: 2026年7月〜12月分' }),
      f.date('due_on', '期限', reqHalf),
      f.text('submit_to', '提出・納付先', half),
      f.radio('channel', '方法', ['電子申告・電子納税', '窓口・郵送', '口座振替', '税理士・社労士に依頼'], half),
      f.yen('amount', '納付額', half),
      f.date('done_on', '完了日', { ...half, help: '完了にすると自動で入ります' }),
      f.area('memo', '手順・注意点'),
      f.file('proof', '控え・受信通知・領収証書'),
      f.user('owner', '担当', { ...reqHalf, default: '$me' }),
    ],
    settings: { title_field: 'title', workflow: stageFlow([['未着手', '準備を始める', 'owner'], ['準備中', '提出・納付した', 'owner'], ['完了', '']], false) },
    views: [
      v.cal('期限カレンダー', 'due_on'),
      v.list('今後の期限', ['due_on', 'title', 'kind', 'period', 'owner', '$status'], [notStatus('完了')], { field: 'due_on', dir: 'asc' }),
      v.list('7日以内', ['due_on', 'title', 'owner', '$status'], [notStatus('完了'), cmp('due_on', 'lte', '$today+7')], { field: 'due_on', dir: 'asc' }),
      v.list('完了履歴', ['done_on', 'title', 'period', 'amount', 'channel'], [isStatus('完了')], { field: 'done_on', dir: 'desc' }),
      v.board('区分別', 'kind', ['due_on', 'title']),
    ],
    automations: [
      auto.dailyCount('期限7日以内の未完了を毎朝通知', '08:45', [notStatus('完了'), cmp('due_on', 'lte', '$today+7')], ['admins'], '【税務・届出】期限7日以内の未完了 {{steps.1.count}} 件', '期限カレンダーで内容を確認してください。'),
      auto.stampOnStatus('完了日を記録', '完了', 'done_on'),
    ],
    samples: (me) => {
      const rows: [string, string, string, string, string, string][] = [
        ['源泉所得税の納付（納期の特例 7月〜12月分）', '国税', '年2回', next(1, 20), '税務署', '納期の特例の承認を受けている場合。1月〜6月分は7月10日'],
        ['住民税（特別徴収）の納付', '地方税', '毎月', nextDay(10), '各市区町村', '給与から天引きした翌月10日まで（土日祝は翌営業日）'],
        ['法定調書合計表・源泉徴収票の提出', '国税', '毎年', next(1, 31), '税務署', '前々年の提出枚数が30枚以上なら電子提出が義務'],
        ['給与支払報告書の提出', '地方税', '毎年', next(1, 31), '従業員の住所地の市区町村', 'eLTAX で一括提出できる'],
        ['償却資産申告', '地方税', '毎年', next(1, 31), '資産所在地の市区町村', '1月1日時点の事業用資産。固定資産台帳と照合'],
        ['労働保険の年度更新', '労働保険', '毎年', next(7, 10), '労働基準監督署・労働局', '6月1日〜7月10日。前年度の確定保険料と当年度の概算保険料'],
        ['算定基礎届（定時決定）', '社会保険', '毎年', next(7, 10), '年金事務所・健保組合', '7月1日〜10日。4〜6月の報酬'],
        ['法人税・消費税の確定申告（3月決算）', '国税', '毎年', next(5, 31), '税務署・都道府県・市区町村', '申告期限の延長の特例がある場合は1か月延長（納付は期限内）'],
        ['法人税・消費税の中間申告（3月決算）', '国税', '毎年', next(11, 30), '税務署', '前期の税額による予定申告'],
        ['年末調整（12月の給与で精算）', '国税', '毎年', next(12, 25), '社内', '「年末調整」アプリで書類回収と還付・徴収を管理'],
      ]
      return rows.map(([title, kind, cycle, due_on, submit_to, memo], i) => ({ values: { title, kind, cycle, due_on, submit_to, memo, owner: u(me), channel: pick(['電子申告・電子納税', '電子申告・電子納税', '税理士・社労士に依頼'], i) }, actions: i === 1 ? ['next1'] : [] }))
    },
  },
]

// ------------------------------------------------------------ 請求（適格請求書）・入金消込
/** 既存の「請求・入金管理」を置き換える。key は互換のため invoice のまま */
export const INVOICE: Template = {
  key: 'invoice',
  category: '経理・財務',
  name: '請求書発行・入金消込（適格請求書）',
  icon: '💰',
  description: '適格請求書の記載事項（登録番号・税率ごとの合計と消費税）を満たす請求を作成し、入金・振込手数料・一部入金を消し込み。未入金は督促まで管理',
  highlights: ['10%対象と8%（軽減）対象を分けて、税率ごとに消費税を1回だけ端数処理', '請求額・入金額・振込手数料から残高を自動計算', '残高が0にならないと入金済みにできない', '入金予定日を過ぎたら毎朝通知 → 督促', '発行した請求書データを保存（電子帳簿保存法）'],
  fields: [
    f.sec('sec_inv', '請求'),
    f.text('invoice_no', '請求番号', { ...reqHalf, unique: true, help: '例: INV-2026-0301' }),
    f.date('billing_date', '請求日', { ...reqHalf, default: '$today' }),
    f.text('customer', '請求先', reqHalf),
    f.text('customer_person', 'ご担当者', half),
    f.text('title', '件名', req),
    f.text('our_reg_no', '当社の登録番号', { ...half, help: 'T + 13桁。請求書に必ず記載' }),
    f.date('due_date', '入金予定日（支払期日）', reqHalf),
    f.table('items10', '明細（10%対象）', [f.text('item', '品名・内容', req), f.num('qty', '数量'), f.text('unit', '単位'), f.yen('unit_price', '単価（税抜）'), f.calc('subtotal', '金額', 'qty * unit_price', { unit: '円', decimals: 0 })]),
    f.table('items8', '明細（8%対象・軽減税率）', [f.text('item8', '品名・内容', req), f.num('qty8', '数量'), f.yen('unit_price8', '単価（税抜）'), f.calc('subtotal8', '金額', 'qty8 * unit_price8', { unit: '円', decimals: 0 })]),
    f.calc('net10', '10%対象 合計（税抜）', 'items10.subtotal', { unit: '円', decimals: 0, ...half }),
    f.calc('tax10', '消費税（10%）', 'FLOOR(net10 * 0.1)', { unit: '円', ...half }),
    f.calc('net8', '8%対象 合計（税抜）', 'items8.subtotal8', { unit: '円', decimals: 0, ...half }),
    f.calc('tax8', '消費税（8%）', 'FLOOR(net8 * 0.08)', { unit: '円', ...half }),
    f.calc('total', '請求額（税込）', 'net10 + tax10 + net8 + tax8', { unit: '円', decimals: 0, ...half }),
    f.text('bank', '振込先', { ...half, default: '○○銀行 本店 普通 1234567' }),
    f.file('pdf', '発行した請求書（PDF）'),
    f.sec('sec_pay', '入金・消込'),
    f.date('paid_on', '入金日', half),
    f.yen('paid_amount', '入金額', { ...half, default: 0 }),
    f.yen('fee', '差し引かれた振込手数料', { ...half, default: 0, help: '先方負担の取り決めなら差額として請求' }),
    f.calc('balance', '未入金の残高', 'total - paid_amount - fee', { unit: '円', decimals: 0, ...half }),
    f.date('dunned_on', '督促日', half),
    f.area('note', '備考・督促の経過'),
    f.user('owner', '担当', { ...reqHalf, default: '$me' }),
  ],
  settings: {
    title_field: 'title',
    workflow: flow(
      [st('未請求', 'owner'), st('請求済み', 'owner'), st('督促中', 'owner'), st('入金済み')],
      [
        act('bill', '請求書を送付した', '未請求', '請求済み'),
        act('paid', '入金を消し込む', '請求済み', '入金済み', { condition: cmp('balance', 'lte', 0) }),
        act('dun', '督促する', '請求済み', '督促中', { comment: 'required' }),
        act('paid2', '入金を消し込む', '督促中', '入金済み', { condition: cmp('balance', 'lte', 0) }),
      ],
    ),
  },
  views: [
    v.list('入金遅れ', ['due_date', 'invoice_no', 'customer', 'total', 'balance', 'owner', '$status'], [cmp('$status', 'in', ['請求済み', '督促中']), cmp('due_date', 'lt', '$today')], { field: 'due_date', dir: 'asc' }),
    v.list('一部入金（残高あり）', ['invoice_no', 'customer', 'total', 'paid_amount', 'fee', 'balance'], [cmp('paid_amount', 'gt', 0), cmp('balance', 'gt', 0)]),
    v.list('売掛金（未入金の一覧）', ['customer', 'invoice_no', 'billing_date', 'due_date', 'balance'], [cmp('$status', 'in', ['請求済み', '督促中'])], { field: 'customer', dir: 'asc' }),
    v.cal('入金予定', 'due_date', [cmp('$status', 'in', ['請求済み', '督促中'])]),
    v.board('請求の状況', '$status', ['customer', 'total', 'due_date']),
  ],
  automations: [
    auto.dailyCount('入金遅れを毎朝通知', '09:00', [cmp('$status', 'in', ['請求済み', '督促中']), cmp('due_date', 'lt', '$today')], ['admins'], '【請求】入金予定日を過ぎた請求 {{steps.1.count}} 件', '入金の確認と督促をお願いします。'),
    auto.stampOnStatus('督促日を記録', '督促中', 'dunned_on'),
    auto.stampOnStatus('入金日を記録', '入金済み', 'paid_on'),
  ],
  samples: (me) => [
    { values: { invoice_no: 'INV-0301', customer: '株式会社アオバ建設', title: '事務所内装改修（第1回 出来高）', our_reg_no: 'T1111222233334', billing_date: day(-40), due_date: day(-10), items10: [{ item: '内装改修工事 出来高', qty: 1, unit: '式', unit_price: 1800000 }], owner: u(me) }, actions: ['bill'] },
    { values: { invoice_no: 'INV-0302', customer: 'ひまわり介護サービス', title: '手すり設置工事', our_reg_no: 'T1111222233334', billing_date: day(-20), due_date: day(10), items10: [{ item: '手すり（L=1.2m）', qty: 18, unit: '本', unit_price: 12000 }, { item: '取付工事', qty: 1, unit: '式', unit_price: 50000 }], owner: u(me) }, actions: ['bill'] },
    { values: { invoice_no: 'INV-0299', customer: 'ミドリ不動産株式会社', title: '定期点検（10月）', our_reg_no: 'T1111222233334', billing_date: day(-60), due_date: day(-30), items10: [{ item: '定期点検', qty: 1, unit: '式', unit_price: 80000 }], paid_amount: 87340, fee: 660, owner: u(me) }, actions: ['bill', 'paid'] },
    { values: { invoice_no: 'INV-0304', customer: '株式会社グリーンフーズ', title: '社員食堂 改修と備品', our_reg_no: 'T1111222233334', billing_date: day(-50), due_date: day(-20), items10: [{ item: '厨房 改修工事', qty: 1, unit: '式', unit_price: 900000 }], items8: [{ item8: '竣工式 弁当', qty8: 30, unit_price8: 1200 }], paid_amount: 500000, owner: u(me), note: '一部入金。残額は翌月払いとの連絡あり' }, actions: ['bill', { id: 'dun', comment: '残額の支払予定日を確認。翌月末とのこと' }] },
  ],
}

// ------------------------------------------------------------ 事務
export const CLERICAL: Template[] = [
  {
    key: 'phone_memo',
    category: '総務・バックオフィス',
    name: '電話伝言メモ',
    icon: '☎️',
    description: '不在者への電話を受けて伝言を登録すると、宛先の社員にすぐ通知。折り返しの要否と急ぎ度、対応済みまで記録',
    highlights: ['登録すると宛先の社員に通知', '「至急」は管理者にも通知', '折り返し・再度電話・伝言を区分', '対応済みにすると日時を記録', '自分宛ての未対応を一覧'],
    fields: [
      f.dt('received_at', '受けた日時', { ...reqHalf, default: '$now' }),
      f.user('to', '宛先', reqHalf),
      f.text('company', '会社名', half),
      f.text('caller', 'お名前', reqHalf),
      f.text('tel', '電話番号', half),
      f.radio('request', 'ご用件', ['折り返しお電話ください', 'また電話します', '伝言があります', '用件のみ（対応不要）'], { ...req, default: '折り返しお電話ください' }),
      f.radio('urgency', '急ぎ度', ['至急', '本日中', '急ぎではない'], { ...half, default: '本日中' }),
      f.text('time_ok', '連絡のつく時間', half),
      f.area('message', '伝言の内容'),
      f.user('taker', '受けた人', { ...half, default: '$me' }),
      f.dt('handled_at', '対応日時', half),
    ],
    settings: { title_field: 'caller', workflow: stageFlow([['未対応', '対応した', 'to'], ['対応済み', '']], false) },
    views: [
      v.list('自分宛ての未対応', ['received_at', 'company', 'caller', 'request', 'urgency', 'message'], [mine('to'), isStatus('未対応')], { field: 'received_at', dir: 'asc' }),
      v.list('今日の電話', ['received_at', 'to', 'company', 'caller', 'request', '$status'], [cmp('received_at', 'gte', '$today')], { field: 'received_at', dir: 'desc' }),
      v.list('未対応（全員）', ['received_at', 'to', 'company', 'caller', 'urgency'], [isStatus('未対応')], { field: 'received_at', dir: 'asc' }),
    ],
    automations: [
      auto.notifyOnCreate('宛先の社員に通知', ['field:to'], '【電話】{{record.company}} {{record.caller}} 様（{{record.request}}）', '{{record.tel}} / {{record.urgency}}\n{{record.message}}'),
      auto.alertOnCreate('至急は管理者にも通知', [eq('urgency', '至急')], ['admins'], '【至急の電話】{{record.company}} {{record.caller}} 様 → {{record.to}}', '{{record.message}}'),
      auto.stampOnStatus('対応日時を記録', '対応済み', 'handled_at', '{{now}}'),
    ],
    samples: (me) => [
      { values: { received_at: at(0, '10:20'), to: u(me), company: '株式会社アオバ建設', caller: '青葉', tel: '03-1234-5678', request: '折り返しお電話ください', urgency: '至急', message: '明日の打合せの時間を変更したいとのこと', taker: u(me) } },
      { values: { received_at: at(0, '13:05'), to: u(me), company: 'ミナト資材', caller: '湊', request: 'また電話します', urgency: '急ぎではない', message: '見積の件で。15時ごろ再度お電話いただけるそうです', taker: u(me) } },
      { values: { received_at: at(-1, '16:40'), to: u(me), company: '東京法務局', caller: '登記部門', tel: '03-0000-0000', request: '伝言があります', urgency: '本日中', message: '変更登記の補正について', taker: u(me) }, actions: ['next1'] },
    ],
  },
  {
    key: 'cert_request',
    category: '総務・バックオフィス',
    name: '証明書の発行依頼（在職・就労・給与・源泉徴収票）',
    icon: '📜',
    description: '在職証明書・保育園の就労証明書・収入証明・退職証明書・源泉徴収票の再発行などを依頼。総務が作成 → 発行して受け渡し',
    highlights: ['よく使う証明書の種類を選ぶだけ', '自治体指定の様式（就労証明書など）を添付', '提出期限の近い依頼から一覧', '発行したら依頼者に通知', '退職証明書は遅滞なく交付（労働基準法第22条）'],
    fields: [
      f.user('applicant', '依頼者', { ...reqHalf, default: '$me' }),
      f.drop('kind', '証明書の種類', ['在職証明書', '就労証明書（保育所等の入所用）', '給与（収入）証明書', '源泉徴収票の再発行', '退職証明書', '雇用契約書・労働条件通知書の写し', '健康保険の資格確認', 'その他'], reqHalf),
      f.text('purpose', '用途', { ...reqHalf, help: '例: 保育園の入園申込み / 住宅ローンの審査' }),
      f.text('submit_to', '提出先', half),
      f.num('copies', '部数', { ...half, unit: '部', default: 1 }),
      f.date('needed_by', '必要な日', reqHalf),
      f.radio('delivery', '受け取り方法', ['手渡し', '郵送（自宅）', 'PDF'], { ...half, default: '手渡し' }),
      f.radio('seal', '社印', ['必要', '不要'], { ...half, default: '必要' }),
      f.text('target_year', '対象の年・期間', { ...half, help: '源泉徴収票・収入証明の場合（例: 2025年分）' }),
      f.file('form', '指定の様式'),
      f.area('note', '記載してほしい事項・補足'),
      f.user('ga', '総務担当', reqHalf),
      f.file('issued', '発行した証明書（控え）'),
      f.date('issued_on', '発行日', half),
    ],
    settings: { title_field: 'kind', record_access: 'creator', workflow: stageFlow([['依頼', '作成を始める', 'ga'], ['作成中', '発行した', 'ga'], ['発行済み', '']], false) },
    views: [
      v.list('対応中（期限順）', ['needed_by', 'applicant', 'kind', 'delivery', '$status'], [notStatus('発行済み')], { field: 'needed_by', dir: 'asc' }),
      v.list('自分の依頼', ['kind', 'needed_by', '$status'], [mine('applicant')]),
      v.list('発行履歴', ['issued_on', 'applicant', 'kind', 'submit_to'], [isStatus('発行済み')], { field: 'issued_on', dir: 'desc' }),
    ],
    automations: [
      auto.notifyOnCreate('依頼を総務へ通知', ['field:ga'], '【証明書】発行依頼: {{record.kind}}', '必要な日: {{record.needed_by}} / {{record.delivery}}'),
      auto.stampOnStatus('発行日を記録', '発行済み', 'issued_on'),
      auto.notifyOnStatus('発行を依頼者へ通知', '発行済み', ['field:applicant'], '【証明書】{{record.kind}} を発行しました', '受け取り方法: {{record.delivery}}'),
    ],
    samples: (me) => [
      { values: { applicant: u(me), kind: '就労証明書（保育所等の入所用）', purpose: '保育園の入園申込み', submit_to: 'さいたま市', needed_by: day(6), delivery: 'PDF', seal: '必要', ga: u(me), note: '月の就労日数・時間、育休の復職予定日の記入が必要' }, actions: ['next1'] },
      { values: { applicant: u(me), kind: '源泉徴収票の再発行', purpose: '住宅ローンの審査', submit_to: '○○銀行', needed_by: day(3), target_year: '2025年分', delivery: '手渡し', seal: '不要', ga: u(me) } },
      { values: { applicant: u(me), kind: '在職証明書', purpose: 'ビザの更新', copies: 2, needed_by: day(-5), delivery: '郵送（自宅）', ga: u(me) }, actions: ['next1', 'next2'] },
    ],
  },
  {
    key: 'account_request',
    category: '総務・バックオフィス',
    name: 'ITアカウント・アクセス権限の申請',
    icon: '🔑',
    description: 'メール・社内システム・共有フォルダ・VPN などのアカウント発行 / 権限変更 / 停止を申請。上長承認 → 情報システム担当が設定。期限付き権限の棚卸しにも',
    highlights: ['新規発行・権限変更・削除（停止）を区分', '管理者権限・会計 / 給与システムの申請は管理者に通知', '利用期限（外部委託先・派遣など）を管理し期限切れを通知', '承認 → IT作業 → 完了で作業日を記録', '対象者ごとの権限の履歴'],
    fields: [
      f.radio('req_type', '申請の種類', ['新規発行', '権限の変更', '削除・停止（退職・異動）'], { ...req, default: '新規発行' }),
      f.text('target', '対象者（氏名・所属）', { ...reqHalf, help: '社外の人は会社名も' }),
      f.radio('target_kind', '対象者の区分', ['正社員', '契約・パート', '派遣社員', '外部委託先'], half),
      f.check('systems', '対象のシステム', ['メールアドレス・グループウェア', '共有フォルダ・ファイルサーバー', 'クラウドストレージ', 'VPN・リモートアクセス', '会計システム', '給与・人事システム', '販売・購買システム', 'このアプリ（現場OS）'], req),
      f.radio('privilege', '権限', ['閲覧のみ', '編集', '管理者'], { ...half, default: '編集' }),
      f.date('start_on', '利用開始日', reqHalf),
      f.date('end_on', '利用期限', { ...half, help: '派遣・外部委託・期間限定の場合は必須' }),
      f.area('reason', '理由・必要な範囲', { ...req, help: '必要最小限の権限で申請してください' }),
      f.user('applicant', '申請者', { ...half, default: '$me' }),
      f.user('approver', '承認者（上長）', reqHalf),
      f.user('it', '情報システム担当', reqHalf),
      f.text('account_id', '発行したID', half),
      f.date('done_on', '作業日', half),
    ],
    settings: { title_field: 'target', workflow: approvalFlow({ approver: 'approver', after: { name: 'IT作業中', assigneeField: 'it', action: '設定完了' }, done: '完了' }) },
    views: [
      v.list('IT作業待ち', ['start_on', 'req_type', 'target', 'systems', 'privilege'], [isStatus('IT作業中')], { field: 'start_on', dir: 'asc' }),
      v.list('利用期限が30日以内', ['end_on', 'target', 'target_kind', 'systems', 'privilege'], [isStatus('完了'), cmp('end_on', 'lte', '$today+30'), ne('req_type', '削除・停止（退職・異動）')], { field: 'end_on', dir: 'asc' }),
      v.list('管理者権限の付与', ['done_on', 'target', 'systems', 'reason'], [eq('privilege', '管理者')], { field: 'done_on', dir: 'desc' }),
      v.list('承認待ち（自分宛て）', ['target', 'req_type', 'systems', 'privilege'], [myTasks, isStatus('承認待ち')]),
      v.list('対象者別の履歴', ['target', 'done_on', 'req_type', 'systems', 'privilege'], [], { field: 'target', dir: 'asc' }),
    ],
    automations: [
      auto.alertOnCreate('管理者権限・会計 / 給与システムは管理者に通知', [eq('privilege', '管理者')], ['admins'], '【権限申請】管理者権限の申請: {{record.target}}', '対象: {{record.systems}} / 理由: {{record.reason}}'),
      auto.notifyOnStatus('承認されたらIT担当へ通知', 'IT作業中', ['field:it'], '【権限申請】{{record.req_type}}: {{record.target}}', '対象: {{record.systems}} / 権限: {{record.privilege}} / 開始: {{record.start_on}}'),
      auto.stampOnStatus('作業日を記録', '完了', 'done_on'),
      auto.dailyCount('利用期限切れが近いアカウントを毎週通知', '09:00', [isStatus('完了'), cmp('end_on', 'lte', '$today+30'), ne('req_type', '削除・停止（退職・異動）')], ['admins'], '【権限】利用期限が30日以内のアカウント {{steps.1.count}} 件', '延長または停止の申請を確認してください。', [1]),
    ],
    samples: (me) => {
      const p = { applicant: u(me), approver: u(me), it: u(me) }
      return [
        { values: { ...p, req_type: '新規発行', target: '加藤 美咲（総務部）', target_kind: '正社員', systems: ['メールアドレス・グループウェア', '共有フォルダ・ファイルサーバー', '給与・人事システム'], privilege: '編集', start_on: day(10), reason: '入社に伴う発行。給与計算の補助を担当' }, actions: ['submit', 'approve'] },
        { values: { ...p, req_type: '新規発行', target: '株式会社クラウドタイム 導入支援 2名', target_kind: '外部委託先', systems: ['このアプリ（現場OS）'], privilege: '管理者', start_on: day(-60), end_on: day(14), reason: '勤怠システム連携の設定作業' }, actions: ['submit', 'approve', 'finish'] },
        { values: { ...p, req_type: '削除・停止（退職・異動）', target: '井上 拓也（工事部）', target_kind: '正社員', systems: ['メールアドレス・グループウェア', 'VPN・リモートアクセス', '共有フォルダ・ファイルサーバー'], privilege: '閲覧のみ', start_on: day(4), reason: '退職（最終出社日の翌日に停止）' }, actions: ['submit'] },
      ]
    },
  },
  {
    key: 'retention',
    category: '総務・バックオフィス',
    name: '法定保存文書の保存・廃棄管理',
    icon: '📦',
    description: '帳簿・決算書・賃金台帳・契約書などを保存箱ごとに台帳化。法定の保存期間と廃棄可能日を記録し、廃棄は承認 → 溶解・データ消去の証明まで',
    highlights: ['文書の種類ごとに法定保存期間の目安を表示', '保管場所・箱番号・紙 / 電子を記録', '廃棄可能日を過ぎた文書の一覧', '廃棄は承認制、廃棄証明書を添付', '毎年4月に廃棄対象を通知'],
    fields: [
      f.text('title', '文書名・内容', { ...req, help: '例: 2019年度 会計帳簿・証憑（4月〜9月）' }),
      f.drop('doc_type', '文書の種類', ['会計帳簿・証憑（法人税法 7年）', '決算書類・会計帳簿（会社法 10年）', '欠損金のある年度の帳簿（10年）', '賃金台帳・出勤簿・労働者名簿（5年・当分は3年）', '源泉徴収簿・扶養控除等申告書（7年）', '雇用保険の書類（2年 / 被保険者に関するものは4年）', '社会保険の書類（2年）', '健康診断個人票（5年）', '契約書（契約終了後の保存期間は社内規程）', '株主総会・取締役会議事録（10年）', 'その他（社内規程）'], req),
      f.text('fiscal_year', '対象の年度', reqHalf),
      f.radio('medium', '保存の形', ['紙', '電子データ', '紙と電子'], { ...half, default: '紙' }),
      f.text('location', '保管場所', half),
      f.text('box_no', '箱番号・フォルダ', half),
      f.date('retention_start', '保存期間の起算日', { ...half, help: '帳簿は事業年度の確定申告期限の翌日から、賃金台帳は最後の記入日などから' }),
      f.date('dispose_after', '廃棄できる日', reqHalf),
      f.user('owner', '管理部署の担当', { ...half, default: '$me' }),
      f.user('approver', '廃棄の承認者', half),
      f.radio('dispose_method', '廃棄の方法', ['溶解処理（業者）', 'シュレッダー', 'データの完全消去'], half),
      f.date('disposed_on', '廃棄日', half),
      f.file('dispose_proof', '溶解証明書・消去証明'),
      f.area('note', '備考（訴訟・調査中のため保存継続 など）'),
    ],
    settings: {
      title_field: 'title',
      workflow: flow(
        [st('保存中', 'owner'), st('廃棄承認待ち', 'approver'), st('廃棄待ち', 'owner'), st('廃棄済み')],
        [
          act('request', '廃棄を申請', '保存中', '廃棄承認待ち', { comment: 'optional' }),
          act('approve', '承認する', '廃棄承認待ち', '廃棄待ち'),
          act('keep', '保存を継続', '廃棄承認待ち', '保存中', { comment: 'required' }),
          act('dispose', '廃棄した', '廃棄待ち', '廃棄済み'),
        ],
      ),
    },
    views: [
      v.list('廃棄できる文書', ['dispose_after', 'title', 'doc_type', 'location', 'box_no'], [isStatus('保存中'), cmp('dispose_after', 'lte', '$today')], { field: 'dispose_after', dir: 'asc' }),
      v.list('保存文書台帳', ['box_no', 'title', 'doc_type', 'fiscal_year', 'medium', 'location', 'dispose_after'], [notStatus('廃棄済み')], { field: 'box_no', dir: 'asc' }),
      v.board('保管場所別', 'location', ['box_no', 'title', 'dispose_after']),
      v.list('廃棄の記録', ['disposed_on', 'title', 'dispose_method', 'approver'], [isStatus('廃棄済み')], { field: 'disposed_on', dir: 'desc' }),
    ],
    automations: [
      auto.dailyCount('廃棄できる文書を毎週月曜に通知', '09:00', [isStatus('保存中'), cmp('dispose_after', 'lte', '$today')], ['admins'], '【文書管理】保存期間が過ぎた文書 {{steps.1.count}} 件', '廃棄の申請をするか、保存継続の理由を記録してください。', [1]),
      auto.stampOnStatus('廃棄日を記録', '廃棄済み', 'disposed_on'),
    ],
    samples: (me) => [
      { values: { title: '2018年度 会計帳簿・証憑', doc_type: '会計帳簿・証憑（法人税法 7年）', fiscal_year: '2018年度', medium: '紙', location: '本社 書庫B', box_no: 'B-18-01〜06', retention_start: '2019-06-01', dispose_after: '2026-06-01', owner: u(me), approver: u(me) } },
      { values: { title: '2023年 賃金台帳・出勤簿', doc_type: '賃金台帳・出勤簿・労働者名簿（5年・当分は3年）', fiscal_year: '2023年', medium: '電子データ', location: 'ファイルサーバー', box_no: '/人事/賃金台帳/2023', retention_start: '2024-01-10', dispose_after: '2029-01-10', owner: u(me) } },
      { values: { title: '第40期 決算書・総勘定元帳', doc_type: '決算書類・会計帳簿（会社法 10年）', fiscal_year: '2024年度', medium: '紙と電子', location: '本社 書庫A', box_no: 'A-24-01', dispose_after: '2035-06-30', owner: u(me) } },
    ],
  },
]
