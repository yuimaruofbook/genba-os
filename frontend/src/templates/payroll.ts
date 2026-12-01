// 給与・社会保険: 月次給与・賞与・年末調整・住民税・社会保険の届出（随時改定・算定基礎）・退職・産休育休・労災・勤怠修正
// 料率は年度ごとに変わるため入力項目にし、ヘルプに改定時期を書いている
import { act, approvalFlow, auto, cmp, day, eq, f, flow, half, isStatus, mine, myTasks, notStatus, req, reqHalf, st, stageFlow, u, v, type Template, type TemplateAutomation } from './kit'

const DEPTS = ['営業部', '工事部', '設計部', '製造部', '総務部', '経理部', 'その他']
const CAT = '給与・社会保険' as const

const pad = (n: number) => String(n).padStart(2, '0')
function ym(back = 0): string {
  const t = new Date()
  const x = new Date(t.getFullYear(), t.getMonth() - back, 1)
  return `${x.getFullYear()}年${x.getMonth() + 1}月`
}
/** n か月後（負で前）の d 日 */
function monthDay(n: number, d: number): string {
  const t = new Date()
  const x = new Date(t.getFullYear(), t.getMonth() + n, d)
  return `${x.getFullYear()}-${pad(x.getMonth() + 1)}-${pad(x.getDate())}`
}
const thisYear = new Date().getFullYear()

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

/** 社会保険料の被保険者負担分: 50銭以下切り捨て、50銭超切り上げ（給与から控除する場合） */
const half50 = (x: string) => `CEIL(${x} - 0.5)`

export const PAYROLL: Template[] = [
  // ------------------------------------------------------------ 月次給与計算
  {
    key: 'payroll_run',
    category: CAT,
    featured: true,
    name: '月次給与計算（締め → 計算 → ダブルチェック → 振込 → 納付）',
    icon: '🧮',
    description: '毎月の給与計算を工程ごとのチェックリストで進め、総支給・控除・差引支給と前月差を記録。ダブルチェックと承認を経て振込、源泉所得税・住民税の納付まで',
    highlights: ['締め前・計算後・支給・納付の4段階のチェックリスト', '控除合計・差引支給額・前月差（%）を自動計算', '前月から10%以上の増減はダブルチェック時に通知', '支給日3日前までに振込できていないと通知', '担当 → ダブルチェック → 承認 → 振込 → 納付完了'],
    fields: [
      f.sec('sec_basic', '対象'),
      f.text('pay_month', '給与の月', { ...reqHalf, help: '例: 2026年12月分' }),
      f.radio('pay_kind', '区分', ['月給・日給月給', '時給（パート・アルバイト）', '役員報酬'], { ...half, default: '月給・日給月給' }),
      f.date('close_on', '締め日', half),
      f.date('pay_on', '支給日', reqHalf),
      f.num('headcount', '支給人数', { ...half, unit: '名' }),
      f.num('joiners', 'うち入社', { ...half, unit: '名', default: 0 }),
      f.num('leavers', 'うち退職', { ...half, unit: '名', default: 0 }),
      f.sec('sec_pre', '① 締め前'),
      f.check('c_pre', '締め前の確認', ['勤怠の締め（残業・休日・深夜・欠勤・遅刻早退）', '入社・退職・休職・復職の反映', '昇給・手当の変更（給与変更届）の反映', '通勤手当の変更の反映', '社会保険料の改定（随時改定・定時決定は9月分から）', '住民税の月額（6月分から新年度）', '雇用保険料率の改定（4月分から）', '扶養人数の変更（源泉所得税の税額表）']),
      f.sec('sec_amount', '② 計算結果（合計）'),
      f.yen('gross', '総支給額', reqHalf),
      f.yen('overtime_pay', 'うち時間外・休日・深夜手当', half),
      f.yen('social', '健康保険・介護・厚生年金・子ども子育て支援金（本人分）', half),
      f.yen('emp_ins', '雇用保険料（本人分）', half),
      f.yen('income_tax', '源泉所得税', half),
      f.yen('resident_tax', '住民税', half),
      f.yen('other_ded', 'その他の控除（社宅・積立・組合費など）', { ...half, default: 0, help: '賃金控除の労使協定（24協定）が必要' }),
      f.calc('deductions', '控除合計', 'social + emp_ins + income_tax + resident_tax + other_ded', { unit: '円', decimals: 0, ...half }),
      f.calc('net', '差引支給額（振込額）', 'gross - deductions', { unit: '円', decimals: 0, ...half }),
      f.yen('prev_gross', '前月の総支給額', half),
      f.calc('diff_rate', '前月比（総支給）', 'ROUND((gross - prev_gross) / prev_gross * 100, 1)', { unit: '%', decimals: 1, ...half }),
      f.calc('diff_abs', '前月比（増減の大きさ）', 'ABS(diff_rate)', { unit: '%', decimals: 1, ...half }),
      f.sec('sec_check', '③ 計算後のチェック'),
      f.check('c_post', '計算後の確認', ['前月から増減の大きい人の内訳確認', '最低賃金を下回っていないか（時間給換算）', '割増賃金（時間外25%・月60時間超50%・休日35%・深夜25%）', '欠勤・遅刻の控除額', '固定残業代を超えた分の支給', '社会保険の資格取得・喪失月の保険料', '担当者以外によるダブルチェック']),
      f.sec('sec_pay', '④ 支給・納付'),
      f.check('c_pay', '支給・納付', ['振込データの送信（支給日の3営業日前まで）', '給与明細の交付（Web明細の公開）', '給与仕訳・預り金の計上', '源泉所得税の納付（翌月10日 / 納期の特例は7月10日・1月20日）', '住民税の納付（翌月10日）', '社会保険料の口座振替額の確認（翌月末）']),
      f.date('transferred_on', '振込データ送信日', half),
      f.area('memo', '特記事項（遡及精算・手当の新設など）'),
      f.file('files', '給与一覧表・振込データ控え'),
      f.sec('sec_ap', '担当'),
      f.user('owner', '給与担当', { ...reqHalf, default: '$me' }),
      f.user('checker', 'ダブルチェック担当', reqHalf),
      f.user('approver', '承認者', reqHalf),
    ],
    settings: {
      title_field: 'pay_month',
      workflow: flow(
        [st('勤怠締め', 'owner'), st('計算中', 'owner'), st('ダブルチェック', 'checker'), st('承認待ち', 'approver'), st('振込済み', 'owner'), st('納付完了')],
        [
          act('closed', '勤怠を締めた', '勤怠締め', '計算中'),
          act('calc', 'ダブルチェックに回す', '計算中', 'ダブルチェック'),
          act('ng', '計算の修正を依頼', 'ダブルチェック', '計算中', { comment: 'required' }),
          act('ok', 'チェックOK（承認へ）', 'ダブルチェック', '承認待ち'),
          act('approve', '支給を承認', '承認待ち', '振込済み', { comment: 'optional' }),
          act('back', '差し戻す', '承認待ち', '計算中', { comment: 'required' }),
          act('paid', '源泉・住民税を納付した', '振込済み', '納付完了'),
        ],
      ),
    },
    views: [
      v.list('給与計算の推移', ['pay_month', 'pay_on', 'headcount', 'gross', 'deductions', 'net', 'diff_rate', '$status'], [], { field: 'pay_on', dir: 'desc' }),
      v.list('作業中（自分宛て）', ['pay_month', 'pay_on', '$status'], [myTasks]),
      v.list('支給日が近い未振込', ['pay_on', 'pay_month', '$status'], [cmp('$status', 'in', ['勤怠締め', '計算中', 'ダブルチェック', '承認待ち']), cmp('pay_on', 'lte', '$today+5')], { field: 'pay_on', dir: 'asc' }),
      v.board('工程ボード', '$status', ['pay_month', 'pay_on']),
    ],
    automations: [
      auto.notifyOnStatus('ダブルチェックを依頼', 'ダブルチェック', ['field:checker'], '【給与】{{record.pay_month}} のダブルチェック依頼', '総支給 {{record.gross}}円 / 差引支給 {{record.net}}円 / 前月比 {{record.diff_rate}}%'),
      alertOnStatus('前月から10%以上の増減を通知', 'ダブルチェック', [cmp('diff_abs', 'gte', 10)], ['field:checker', 'admins'], '【給与】{{record.pay_month}} 総支給が前月比 {{record.diff_rate}}%', '入退社・賞与月・遡及精算など、増減の理由を確認してください。'),
      auto.notifyOnStatus('承認を依頼', '承認待ち', ['field:approver'], '【給与】{{record.pay_month}} 支給の承認依頼', '振込額 {{record.net}}円 / 支給日 {{record.pay_on}}'),
      auto.stampOnStatus('振込データ送信日を記録', '振込済み', 'transferred_on'),
      auto.dailyCount('支給日3日以内の未振込を毎朝通知', '09:00', [cmp('$status', 'in', ['勤怠締め', '計算中', 'ダブルチェック', '承認待ち']), cmp('pay_on', 'lte', '$today+3')], ['admins'], '【給与】支給日まで3日以内で振込が済んでいない給与 {{steps.1.count}} 件', '銀行の振込データの受付期限（通常は支給日の2〜3営業日前）に注意してください。'),
    ],
    samples: (me) => {
      const p = { owner: u(me), checker: u(me), approver: u(me) }
      return [
        { values: { ...p, pay_month: `${ym(1)}分`, close_on: monthDay(-1, 0), pay_on: monthDay(-1, 25), headcount: 48, gross: 15820000, overtime_pay: 1240000, social: 2290000, emp_ins: 87000, income_tax: 512000, resident_tax: 806000, other_ded: 120000, prev_gross: 15610000, c_pre: ['勤怠の締め（残業・休日・深夜・欠勤・遅刻早退）', '入社・退職・休職・復職の反映', '昇給・手当の変更（給与変更届）の反映'], c_post: ['前月から増減の大きい人の内訳確認', '最低賃金を下回っていないか（時間給換算）', '担当者以外によるダブルチェック'], c_pay: ['振込データの送信（支給日の3営業日前まで）', '給与明細の交付（Web明細の公開）', '給与仕訳・預り金の計上', '住民税の納付（翌月10日）'] }, actions: ['closed', 'calc', 'ok', 'approve', 'paid'] },
        { values: { ...p, pay_month: `${ym(0)}分`, close_on: day(-1), pay_on: day(3), headcount: 49, joiners: 1, gross: 17950000, overtime_pay: 1660000, social: 2330000, emp_ins: 98000, income_tax: 590000, resident_tax: 806000, other_ded: 120000, prev_gross: 15820000, memo: '12月は年末調整の還付を含む。新入社員1名（日割計算）。', c_pre: ['勤怠の締め（残業・休日・深夜・欠勤・遅刻早退）', '入社・退職・休職・復職の反映'] }, actions: ['closed', 'calc'] },
      ]
    },
  },

  // ------------------------------------------------------------ 賞与計算
  {
    key: 'bonus',
    category: CAT,
    name: '賞与計算と賞与支払届',
    icon: '🎁',
    description: '賞与額から標準賞与額（千円未満切り捨て）、健康保険・介護・厚生年金・子ども子育て支援金・雇用保険、源泉所得税、差引支給額までを自動計算。支払日から5日以内の賞与支払届まで管理',
    highlights: ['標準賞与額（千円未満切り捨て・厚生年金は1回150万円上限）を自動計算', '料率を入れると保険料（50銭以下切り捨て）を自動計算', '「賞与に対する源泉徴収税額の算出率」から源泉所得税を自動計算', '差引支給額を自動計算', '支払日から5日以内の賞与支払届を通知'],
    fields: [
      f.sec('sec_basic', '対象'),
      f.user('employee', '社員', reqHalf),
      f.text('bonus_name', '賞与', { ...reqHalf, default: `${thisYear}年 冬季賞与` }),
      f.date('pay_on', '支給日', reqHalf),
      f.num('age', '支給月の年齢', { ...half, unit: '歳', help: '40〜64歳は介護保険料がかかる' }),
      f.yen('gross', '賞与額（総支給）', reqHalf),
      f.calc('std_bonus', '標準賞与額（健康保険）', 'FLOOR(gross / 1000) * 1000', { unit: '円', ...half, help: '年度（4月〜翌3月）の累計573万円が上限' }),
      f.calc('std_bonus_p', '標準賞与額（厚生年金）', 'MIN(std_bonus, 1500000)', { unit: '円', ...half, help: '1回（同じ月）150万円が上限' }),
      f.sec('sec_rate', '料率（本人負担分・%）'),
      f.num('health_rate', '健康保険', { ...half, unit: '%', decimals: 3, default: 4.955, help: '協会けんぽは都道府県ごとに毎年3月分から改定（例: 東京 2025年度 9.91% の折半）。健保組合は組合の料率' }),
      f.num('care_rate', '介護保険（40〜64歳のみ）', { ...half, unit: '%', decimals: 3, default: 0, help: '対象者だけ入力（例: 2025年度 1.59% の折半 → 0.795）' }),
      f.num('pension_rate', '厚生年金', { ...half, unit: '%', decimals: 3, default: 9.15, help: '18.3% の折半（固定）' }),
      f.num('kodomo_rate', '子ども・子育て支援金', { ...half, unit: '%', decimals: 3, default: 0.115, help: '2026年4月分の保険料から徴収開始。料率は年度ごとに国が決定（要確認）' }),
      f.num('emp_rate', '雇用保険（‰）', { ...half, unit: '‰', decimals: 1, default: 5.5, help: '業種・年度で異なる（4月改定）。雇用保険は標準賞与額ではなく賞与額に掛ける' }),
      f.sec('sec_ded', '控除額'),
      f.calc('health_amt', '健康保険料＋介護保険料', half50('std_bonus * (health_rate + care_rate) / 100'), { unit: '円', ...half }),
      f.calc('pension_amt', '厚生年金保険料', half50('std_bonus_p * pension_rate / 100'), { unit: '円', ...half }),
      f.calc('kodomo_amt', '子ども・子育て支援金', half50('std_bonus * kodomo_rate / 100'), { unit: '円', ...half }),
      f.calc('emp_amt', '雇用保険料', half50('gross * emp_rate / 1000'), { unit: '円', ...half }),
      f.calc('social_total', '社会保険料 合計', 'health_amt + pension_amt + kodomo_amt + emp_amt', { unit: '円', decimals: 0, ...half }),
      f.calc('taxable', '社会保険料控除後の賞与額', 'gross - social_total', { unit: '円', decimals: 0, ...half }),
      f.num('tax_rate', '源泉徴収の算出率', { ...half, unit: '%', decimals: 3, help: '前月の給与（社会保険料控除後）と扶養親族等の数で「賞与に対する源泉徴収税額の算出率の表」から。前月の給与がない場合は月額表で計算' }),
      f.calc('income_tax', '源泉所得税', 'FLOOR(taxable * tax_rate / 100)', { unit: '円', ...half }),
      f.yen('resident_tax', '住民税', { ...half, default: 0, help: '賞与からは通常控除しない（一括徴収の場合のみ）' }),
      f.calc('net', '差引支給額', 'gross - social_total - income_tax - resident_tax', { unit: '円', decimals: 0, ...half }),
      f.sec('sec_proc', '手続き'),
      f.date('report_on', '賞与支払届の提出日', { ...half, help: '支払日から5日以内（年金事務所・健保組合）' }),
      f.user('owner', '給与担当', { ...reqHalf, default: '$me' }),
      f.user('checker', 'チェック担当', reqHalf),
    ],
    settings: {
      title_field: 'bonus_name',
      record_access: 'creator',
      workflow: flow(
        [st('計算中', 'owner'), st('チェック', 'checker'), st('支給待ち', 'owner'), st('届出待ち', 'owner'), st('完了')],
        [
          act('check', 'チェックに回す', '計算中', 'チェック'),
          act('ng', '修正を依頼', 'チェック', '計算中', { comment: 'required' }),
          act('ok', 'チェックOK', 'チェック', '支給待ち'),
          act('paid', '支給した', '支給待ち', '届出待ち'),
          act('report', '賞与支払届を提出した', '届出待ち', '完了'),
        ],
      ),
    },
    views: [
      v.list('賞与一覧', ['bonus_name', 'employee', 'gross', 'social_total', 'income_tax', 'net', '$status'], [], { field: 'gross', dir: 'desc' }),
      v.list('賞与支払届が未提出', ['pay_on', 'bonus_name', 'employee', 'std_bonus'], [isStatus('届出待ち')], { field: 'pay_on', dir: 'asc' }),
      v.list('介護保険の対象（40〜64歳）', ['employee', 'age', 'care_rate', 'health_amt'], [cmp('age', 'gte', 40), cmp('age', 'lt', 65)]),
      v.board('工程', '$status', ['employee', 'net']),
    ],
    automations: [
      auto.dailyCount('賞与支払届の期限（支払日から5日）を通知', '09:00', [isStatus('届出待ち'), cmp('pay_on', 'lte', '$today-3')], ['admins'], '【賞与】賞与支払届が未提出 {{steps.1.count}} 名分', '支払日から5日以内に提出が必要です。'),
      alertOnStatus('40〜64歳で介護保険料率が0なら通知', 'チェック', [cmp('age', 'gte', 40), cmp('age', 'lt', 65), eq('care_rate', 0)], ['field:checker'], '【賞与】介護保険料の入力漏れの可能性', '{{record.employee}}（{{record.age}}歳）'),
      auto.stampOnStatus('届出日を記録', '完了', 'report_on'),
    ],
    samples: (me) => {
      const p = { employee: u(me), owner: u(me), checker: u(me), bonus_name: `${thisYear}年 冬季賞与`, pay_on: day(-6) }
      return [
        { values: { ...p, age: 45, gross: 652340, care_rate: 0.795, tax_rate: 6.126 }, actions: ['check', 'ok', 'paid'] },
        { values: { ...p, age: 29, gross: 418900, tax_rate: 4.084 }, actions: ['check', 'ok', 'paid', 'report'] },
        { values: { ...p, age: 52, gross: 1820000, care_rate: 0, tax_rate: 16.336, pay_on: day(8) } },
      ]
    },
  },

  // ------------------------------------------------------------ 年末調整
  {
    key: 'year_end',
    category: CAT,
    featured: true,
    name: '年末調整（書類回収 → 計算 → 還付・徴収）',
    icon: '🧾',
    description: '社員ごとに年末調整の申告書と控除証明書の回収状況、各控除額、年税額と過不足を管理。本人の提出 → 担当の確認 → 計算 → 12月（または1月）の給与で精算',
    highlights: ['必要な申告書・控除証明書をチェックリストで回収', '生命保険料・地震保険料・iDeCo・住宅ローン控除などを記録', '年間の源泉徴収額と年税額から還付 / 徴収額を自動計算', '未提出者を毎週通知', '本人と給与担当だけが閲覧'],
    fields: [
      f.sec('sec_basic', '対象'),
      f.user('employee', '社員', reqHalf),
      f.text('year', '対象年', { ...reqHalf, default: `${thisYear}年分` }),
      f.date('submit_by', '提出期限', { ...reqHalf, default: '$today+14' }),
      f.radio('target', '年末調整の対象', ['対象', '対象外（年収2,000万円超）', '対象外（乙欄・年の途中で退職）'], { ...half, default: '対象' }),
      f.sec('sec_docs', '提出書類'),
      f.check('docs', '提出された書類', ['扶養控除等（異動）申告書（翌年分）', '基礎控除・配偶者控除等・所得金額調整控除・特定親族特別控除の申告書', '保険料控除申告書', '生命保険料控除証明書', '地震保険料控除証明書', '小規模企業共済等掛金（iDeCo）の証明書', '国民年金保険料の控除証明書', '住宅借入金等特別控除申告書・残高証明書', '前職の源泉徴収票']),
      f.sec('sec_ded', '控除の内容'),
      f.radio('spouse', '配偶者', ['なし', '配偶者控除', '配偶者特別控除', '控除の対象外（所得超過）'], half),
      f.num('dependents', '扶養親族の数', { ...half, unit: '人', help: '2025年分から扶養親族の所得要件は58万円以下（給与収入なら123万円以下）。19〜22歳で超える場合は特定親族特別控除を確認' }),
      f.yen('life_ins', '生命保険料控除額', { ...half, help: '一般・介護医療・個人年金の合計で最高12万円' }),
      f.yen('quake_ins', '地震保険料控除額', { ...half, help: '最高5万円' }),
      f.yen('social_self', '本人が支払った社会保険料', { ...half, help: '国民年金・国民健康保険（家族分を含む）' }),
      f.yen('ideco', '小規模企業共済等掛金（iDeCo）', half),
      f.yen('housing_loan', '住宅借入金等特別控除額', half),
      f.sec('sec_calc', '計算'),
      f.yen('income', '給与の支払金額（年間）', half),
      f.yen('withheld', '年間の源泉徴収税額（12月の給与まで）', half),
      f.yen('annual_tax', '年調年税額', { ...half, help: '給与計算ソフトで計算した年税額（復興特別所得税を含む・100円未満切り捨て）' }),
      f.calc('refund', '過不足額（＋還付 / −徴収）', 'withheld - annual_tax', { unit: '円', decimals: 0, ...half }),
      f.radio('settle_in', '精算する給与', ['12月の給与', '1月の給与'], { ...half, default: '12月の給与' }),
      f.area('note', '確認事項・本人への質問'),
      f.user('hr', '給与担当', { ...reqHalf, default: '$me' }),
    ],
    settings: {
      title_field: 'year',
      record_access: 'creator',
      workflow: flow(
        [st('提出待ち', 'employee'), st('確認中', 'hr'), st('計算済み', 'hr'), st('精算済み')],
        [
          act('submit', '書類を提出した', '提出待ち', '確認中'),
          act('ask', '不備を連絡', '確認中', '提出待ち', { comment: 'required' }),
          act('calc', '年税額を計算した', '確認中', '計算済み'),
          act('settle', '給与で精算した', '計算済み', '精算済み'),
        ],
      ),
    },
    views: [
      v.list('未提出（期限順）', ['submit_by', 'employee', 'docs'], [isStatus('提出待ち')], { field: 'submit_by', dir: 'asc' }),
      v.list('還付・徴収の一覧', ['employee', 'withheld', 'annual_tax', 'refund', 'settle_in', '$status'], [cmp('$status', 'in', ['計算済み', '精算済み'])], { field: 'refund', dir: 'asc' }),
      v.list('住宅ローン控除の対象', ['employee', 'housing_loan', 'annual_tax'], [cmp('housing_loan', 'gt', 0)]),
      v.list('自分の年末調整', ['year', 'docs', 'refund', '$status'], [mine('employee')]),
      v.board('進み具合', '$status', ['employee', 'submit_by']),
    ],
    automations: [
      auto.notifyOnCreate('社員に提出を依頼', ['field:employee'], '【年末調整】{{record.year}} の書類を提出してください（期限 {{record.submit_by}}）', '扶養控除等申告書（翌年分）と、保険料の控除証明書などを添付してください。'),
      auto.dailyCount('未提出者を毎週通知', '09:00', [isStatus('提出待ち')], ['admins'], '【年末調整】書類の未提出 {{steps.1.count}} 名', '', [1]),
      alertOnStatus('徴収（不足）になった人を通知', '計算済み', [cmp('refund', 'lt', 0)], ['field:hr'], '【年末調整】不足額の徴収: {{record.employee}}（{{record.refund}}円）', '徴収額が大きい場合は、翌年1月以降の給与で分割できる場合があります。'),
    ],
    samples: (me) => {
      const p = { employee: u(me), hr: u(me), year: `${thisYear}年分`, submit_by: day(10) }
      return [
        { values: { ...p, docs: ['扶養控除等（異動）申告書（翌年分）', '基礎控除・配偶者控除等・所得金額調整控除・特定親族特別控除の申告書', '保険料控除申告書', '生命保険料控除証明書', '住宅借入金等特別控除申告書・残高証明書'], spouse: '配偶者控除', dependents: 2, life_ins: 120000, quake_ins: 30000, housing_loan: 182000, income: 6240000, withheld: 172800, annual_tax: 0, settle_in: '12月の給与' }, actions: ['submit', 'calc'] },
        { values: { ...p, docs: ['扶養控除等（異動）申告書（翌年分）', '基礎控除・配偶者控除等・所得金額調整控除・特定親族特別控除の申告書', '前職の源泉徴収票'], spouse: 'なし', dependents: 0, income: 3980000, withheld: 82300, annual_tax: 91500, note: '前職の源泉徴収票で年税額が増加' }, actions: ['submit', 'calc'] },
        { values: { ...p, docs: ['扶養控除等（異動）申告書（翌年分）'] } },
      ]
    },
  },

  // ------------------------------------------------------------ 住民税 特別徴収
  {
    key: 'resident_tax',
    category: CAT,
    name: '住民税（特別徴収）の税額と異動の管理',
    icon: '🏛️',
    description: '5月に届く特別徴収税額決定通知書から、社員ごとの年税額と6月分・7月以降の月額を自動計算。退職・転勤時の異動届、一括徴収、普通徴収への切替まで記録',
    highlights: ['年税額から7月以降の月額（100円未満切り捨て）と6月分を自動計算', '市区町村ごとの一覧', '退職・転勤の異動届（翌月10日まで）を通知', '1〜5月の退職は一括徴収の要否を記録', '給与システムへの登録を確認'],
    fields: [
      f.user('employee', '社員', reqHalf),
      f.text('fiscal_year', '年度', { ...reqHalf, default: `${thisYear}年度（${thisYear}年6月〜${thisYear + 1}年5月）` }),
      f.text('city', '市区町村', reqHalf),
      f.text('payee_no', '特別徴収義務者 指定番号', half),
      f.text('tax_no', '宛名番号', half),
      f.yen('annual', '年税額', reqHalf),
      f.calc('monthly', '7月〜翌5月の月額', 'FLOOR(annual / 12 / 100) * 100', { unit: '円', ...half }),
      f.calc('june', '6月分', 'annual - monthly * 11', { unit: '円', decimals: 0, ...half, help: '100円未満の端数は6月分に加える' }),
      f.check('registered', '登録', ['給与システムに月額を登録', '通知書（納税義務者用）を本人に配布']),
      f.file('notice', '税額決定通知書（特別徴収義務者用）'),
      f.sec('sec_change', '異動'),
      f.radio('change', '異動', ['なし', '退職', '転勤・転居（市区町村の変更）', '休職（普通徴収へ切替）', '税額の変更通知'], { ...half, default: 'なし' }),
      f.date('change_on', '異動の日', half),
      f.radio('lump', '一括徴収', ['しない（普通徴収へ切替）', 'する（最後の給与・退職金から）'], { ...half, help: '1月〜5月の退職は、最後の給与等が残りの税額より多ければ原則一括徴収' }),
      f.yen('remaining', '未徴収の税額', half),
      f.date('report_on', '異動届の提出日', { ...half, help: '異動のあった翌月10日まで' }),
      f.user('hr', '給与担当', { ...reqHalf, default: '$me' }),
    ],
    settings: {
      title_field: 'city',
      workflow: flow(
        [st('登録待ち', 'hr'), st('徴収中', 'hr'), st('異動届待ち', 'hr'), st('終了')],
        [
          act('register', '給与に登録した', '登録待ち', '徴収中'),
          act('change', '異動が発生', '徴収中', '異動届待ち', { comment: 'optional' }),
          act('reported', '異動届を提出した', '異動届待ち', '終了'),
          act('end', '年度の徴収が終了', '徴収中', '終了'),
        ],
      ),
    },
    views: [
      v.list('市区町村別', ['city', 'employee', 'annual', 'june', 'monthly', '$status'], [], { field: 'city', dir: 'asc' }),
      v.list('給与への登録待ち', ['employee', 'city', 'annual'], [isStatus('登録待ち')]),
      v.list('異動届が未提出', ['change_on', 'employee', 'change', 'lump', 'remaining'], [isStatus('異動届待ち')], { field: 'change_on', dir: 'asc' }),
    ],
    automations: [
      auto.dailyCount('異動届の未提出を毎週通知', '09:00', [isStatus('異動届待ち')], ['admins'], '【住民税】異動届が未提出 {{steps.1.count}} 件', '異動のあった翌月10日までに市区町村へ提出してください。', [1]),
      auto.stampOnStatus('異動届の提出日を記録', '終了', 'report_on'),
      auto.dailyCount('税額の登録漏れを通知（毎週月曜）', '09:00', [isStatus('登録待ち')], ['admins'], '【住民税】給与システムへの登録待ち {{steps.1.count}} 件', '6月分の給与から新しい税額で控除します。', [1]),
    ],
    samples: (me) => [
      { values: { employee: u(me), city: '東京都江東区', annual: 186500, hr: u(me), registered: ['給与システムに月額を登録', '通知書（納税義務者用）を本人に配布'] }, actions: ['register'] },
      { values: { employee: u(me), city: 'さいたま市', annual: 243100, hr: u(me), change: '退職', change_on: day(-12), lump: 'する（最後の給与・退職金から）', remaining: 101500 }, actions: ['register', 'change'] },
      { values: { employee: u(me), city: '川崎市', annual: 98700, hr: u(me) } },
    ],
  },

  // ------------------------------------------------------------ 給与変更・随時改定
  {
    key: 'pay_change',
    category: CAT,
    name: '給与変更と随時改定（月額変更届）の判定',
    icon: '📊',
    description: '昇給・降給・手当の変更を記録し、変動月から3か月の報酬と支払基礎日数で随時改定を判定。平均額と現在の標準報酬月額との差を自動計算し、月額変更届まで管理',
    highlights: ['固定的賃金の変動（基本給・手当・単価）を記録', '3か月の報酬の平均と現在の標準報酬月額との差（%）を自動計算', '3か月とも支払基礎日数17日以上か確認', '判定が「該当」なら月額変更届の提出を通知', '改定は変動月から4か月目の保険料から'],
    fields: [
      f.sec('sec_change', '給与の変更'),
      f.user('employee', '社員', reqHalf),
      f.text('change_month', '変動月（変更後の給与を初めて支払った月）', { ...reqHalf, help: '例: 2026年10月' }),
      f.check('items', '変更の内容', ['基本給（昇給・降給）', '役職手当', '家族手当', '住宅手当', '通勤手当', '時給・日給の変更', '固定残業代', '給与体系の変更'], req),
      f.yen('before', '変更前の固定的賃金（月額）', half),
      f.yen('after', '変更後の固定的賃金（月額）', half),
      f.calc('fixed_diff', '固定的賃金の増減', 'after - before', { unit: '円', decimals: 0, ...half }),
      f.area('reason', '変更の理由'),
      f.sec('sec_3m', '変動月から3か月の報酬（残業代など非固定的賃金を含む）'),
      f.yen('m1', '1か月目の報酬', half),
      f.num('d1', '1か月目 支払基礎日数', { ...half, unit: '日' }),
      f.yen('m2', '2か月目の報酬', half),
      f.num('d2', '2か月目 支払基礎日数', { ...half, unit: '日' }),
      f.yen('m3', '3か月目の報酬', half),
      f.num('d3', '3か月目 支払基礎日数', { ...half, unit: '日', help: '3か月とも17日以上（短時間労働者は11日以上）が必要' }),
      f.calc('avg', '3か月の平均', 'FLOOR((m1 + m2 + m3) / 3)', { unit: '円', ...half }),
      f.calc('min_days', '支払基礎日数の最小', 'MIN(d1, d2, d3)', { unit: '日', ...half }),
      f.yen('current_std', '現在の標準報酬月額', half),
      f.calc('std_diff', '現在の標準報酬月額との差', 'ROUND((avg - current_std) / current_std * 100, 1)', { unit: '%', decimals: 1, ...half, help: '等級表で2等級以上の差になるか確認（固定的賃金が上がって平均が下がった場合などは対象外）' }),
      f.sec('sec_judge', '判定・届出'),
      f.radio('judgement', '随時改定', ['該当（月額変更届を提出）', '非該当', '判定中'], { ...half, default: '判定中' }),
      f.yen('new_std', '改定後の標準報酬月額', half),
      f.text('apply_month', '改定する月', { ...half, help: '変動月から4か月目（例: 10月変動 → 1月分の保険料から）' }),
      f.date('report_on', '月額変更届の提出日', half),
      f.user('hr', '給与担当', { ...reqHalf, default: '$me' }),
    ],
    settings: {
      title_field: 'change_month',
      record_access: 'creator',
      workflow: flow(
        [st('3か月待ち', 'hr'), st('判定', 'hr'), st('届出待ち', 'hr'), st('完了')],
        [
          act('ready', '3か月の報酬がそろった', '3か月待ち', '判定'),
          act('yes', '該当（届出へ）', '判定', '届出待ち', { condition: eq('judgement', '該当（月額変更届を提出）') }),
          act('no', '非該当で完了', '判定', '完了', { condition: eq('judgement', '非該当') }),
          act('reported', '月額変更届を提出した', '届出待ち', '完了'),
        ],
      ),
    },
    views: [
      v.list('判定待ち', ['change_month', 'employee', 'fixed_diff', 'avg', 'current_std', 'std_diff', 'min_days'], [isStatus('判定')]),
      v.list('3か月待ち', ['change_month', 'employee', 'items', 'fixed_diff'], [isStatus('3か月待ち')]),
      v.list('月額変更届の対象', ['change_month', 'employee', 'current_std', 'new_std', 'apply_month', 'report_on'], [eq('judgement', '該当（月額変更届を提出）')]),
    ],
    automations: [
      alertOnStatus('平均が15%以上変わったら判定を促す', '判定', [cmp('std_diff', 'gte', 15)], ['field:hr'], '【随時改定】2等級以上の差になる可能性: 平均 {{record.avg}}円（{{record.std_diff}}%）', '支払基礎日数の最小 {{record.min_days}}日。等級表で確認してください。'),
      auto.notifyOnStatus('月額変更届の提出を通知', '届出待ち', ['field:hr', 'admins'], '【随時改定】月額変更届を提出してください', '改定後 {{record.new_std}}円 / {{record.apply_month}} から'),
      auto.stampOnStatus('提出日を記録', '完了', 'report_on'),
    ],
    samples: (me) => [
      { values: { employee: u(me), change_month: ym(3), items: ['基本給（昇給・降給）', '役職手当'], before: 300000, after: 340000, reason: '主任に昇格', m1: 372000, d1: 31, m2: 365000, d2: 30, m3: 381000, d3: 31, current_std: 320000, judgement: '該当（月額変更届を提出）', new_std: 380000, apply_month: ym(-1), hr: u(me) }, actions: ['ready', 'yes'] },
      { values: { employee: u(me), change_month: ym(1), items: ['通勤手当'], before: 285000, after: 292100, reason: '転居による通勤手当の変更', m1: 301000, d1: 30, hr: u(me) } },
      { values: { employee: u(me), change_month: ym(4), items: ['家族手当'], before: 260000, after: 270000, m1: 274000, d1: 30, m2: 268000, d2: 31, m3: 271000, d3: 30, current_std: 260000, judgement: '非該当', hr: u(me) }, actions: ['ready', 'no'] },
    ],
  },

  // ------------------------------------------------------------ 算定基礎届
  {
    key: 'santei',
    category: CAT,
    name: '算定基礎届（定時決定）',
    icon: '🗃️',
    description: '4〜6月の報酬と支払基礎日数を社員ごとに記録し、平均額を自動計算。17日未満の月の除外・保険者算定・随時改定の対象者をチェックし、7月10日までに提出',
    highlights: ['4・5・6月の報酬と支払基礎日数を記録', '17日以上の月だけの平均も手入力で比較', '平均と現在の標準報酬月額との差を自動計算', '特殊なケース（休職・育休・昇給月）をチェック', '新しい標準報酬月額は9月分の保険料から'],
    fields: [
      f.user('employee', '社員', reqHalf),
      f.text('year', '年', { ...reqHalf, default: `${thisYear}年` }),
      f.radio('worker', '区分', ['一般', '短時間労働者（11日以上で算定）', 'パート（15日以上の月で算定する場合あり）'], { ...half, default: '一般' }),
      f.yen('current_std', '現在の標準報酬月額', half),
      f.yen('apr', '4月の報酬', half),
      f.num('apr_d', '4月 支払基礎日数', { ...half, unit: '日' }),
      f.yen('may', '5月の報酬', half),
      f.num('may_d', '5月 支払基礎日数', { ...half, unit: '日' }),
      f.yen('jun', '6月の報酬', half),
      f.num('jun_d', '6月 支払基礎日数', { ...half, unit: '日' }),
      f.calc('avg3', '3か月の平均', 'FLOOR((apr + may + jun) / 3)', { unit: '円', ...half }),
      f.calc('min_days', '支払基礎日数の最小', 'MIN(apr_d, may_d, jun_d)', { unit: '日', ...half, help: '17日未満の月がある場合は、その月を除いて平均を計算' }),
      f.yen('avg_used', '算定に使う平均額', { ...half, help: '17日未満の月を除いた平均、または保険者算定の額' }),
      f.calc('diff', '現在の標準報酬月額との差', 'ROUND((avg3 - current_std) / current_std * 100, 1)', { unit: '%', decimals: 1, ...half }),
      f.check('cases', '確認事項', ['支払基礎日数17日未満の月を除外した', '4〜6月に昇給・降給があった（随時改定の可能性）', '休職・育児休業・産休中', '4〜6月が繁忙期で年間平均との差が大きい（保険者算定の申立て）', '6月1日以降の資格取得（対象外）', '7〜9月に随時改定の予定（対象外）']),
      f.yen('new_std', '決定後の標準報酬月額', half),
      f.date('submit_on', '提出日', { ...half, help: '7月1日〜10日' }),
      f.file('notice', '決定通知書'),
      f.user('hr', '給与担当', { ...reqHalf, default: '$me' }),
    ],
    settings: { title_field: 'year', record_access: 'creator', workflow: stageFlow([['集計中', '提出した', 'hr'], ['提出済み', '決定通知を受け取った', 'hr'], ['決定', '']], false) },
    views: [
      v.list('算定の一覧', ['employee', 'apr', 'may', 'jun', 'avg3', 'min_days', 'current_std', 'diff', 'new_std'], [], { field: 'diff', dir: 'desc' }),
      v.list('日数17日未満の月がある', ['employee', 'apr_d', 'may_d', 'jun_d', 'avg_used'], [cmp('min_days', 'lt', 17)]),
      v.list('大きく変わる人（±10%以上）', ['employee', 'current_std', 'avg3', 'diff'], [cmp('diff', 'gte', 10)]),
      v.board('進み具合', '$status', ['employee', 'avg3']),
    ],
    automations: [
      auto.dailyCount('算定基礎届の集計状況を毎週通知', '09:00', [isStatus('集計中')], ['admins'], '【算定基礎届】集計中 {{steps.1.count}} 名', '提出期限は7月10日です。', [1]),
      auto.stampOnStatus('提出日を記録', '提出済み', 'submit_on'),
    ],
    samples: (me) => [
      { values: { employee: u(me), current_std: 320000, apr: 331000, apr_d: 31, may: 342000, may_d: 30, jun: 336000, jun_d: 31, avg_used: 336333, new_std: 340000, hr: u(me) }, actions: ['next1', 'next2'] },
      { values: { employee: u(me), worker: 'パート（15日以上の月で算定する場合あり）', current_std: 142000, apr: 151000, apr_d: 18, may: 98000, may_d: 12, jun: 148000, jun_d: 17, avg_used: 149500, cases: ['支払基礎日数17日未満の月を除外した'], hr: u(me) } },
      { values: { employee: u(me), current_std: 410000, apr: 520000, apr_d: 30, may: 498000, may_d: 31, jun: 505000, jun_d: 30, cases: ['4〜6月が繁忙期で年間平均との差が大きい（保険者算定の申立て）'], hr: u(me) } },
    ],
  },

  // ------------------------------------------------------------ 退職手続き
  {
    key: 'retirement',
    category: CAT,
    name: '退職の手続き（社会保険・雇用保険・税・最終給与）',
    icon: '🚪',
    description: '退職届の受理から、資格喪失届（5日以内）・離職票（10日以内）・源泉徴収票（1か月以内）・住民税の異動届、最終給与・有給の精算、貸与物の回収まで',
    highlights: ['社会保険・雇用保険・税・給与・貸与物・アカウントのチェックリスト', '59歳以上は離職票が必須の旨を通知', '退職日から5日を過ぎた未完了を毎朝通知', '有給休暇の残日数と退職金を記録', '手続きは人事と担当者だけが閲覧'],
    fields: [
      f.sec('sec_basic', '退職者'),
      f.user('employee', '退職者', reqHalf),
      f.drop('department', '部署', DEPTS, half),
      f.date('retire_on', '退職日', reqHalf),
      f.date('last_work_on', '最終出社日', half),
      f.drop('reason', '退職の理由', ['自己都合', '定年', '契約期間の満了', '会社都合（解雇・退職勧奨）', '転籍', '死亡'], reqHalf),
      f.num('age', '退職日の年齢', { ...half, unit: '歳' }),
      f.num('years', '勤続年数', { ...half, unit: '年', decimals: 1 }),
      f.file('letter', '退職届'),
      f.sec('sec_ins', '社会保険・雇用保険'),
      f.check('c_social', '社会保険', ['健康保険・厚生年金 資格喪失届（退職日の翌日から5日以内）', '保険証・資格確認書の回収（家族分も）', '任意継続・国民健康保険の案内', '退職月の保険料（月末退職は2か月分）を確認']),
      f.check('c_emp', '雇用保険', ['資格喪失届・離職証明書（退職日の翌日から10日以内）', '離職票の交付（本人の希望を確認）', '離職理由の本人確認']),
      f.radio('want_rishoku', '離職票', ['希望する', '希望しない（転職先が決定）', '59歳以上のため必ず交付'], half),
      f.sec('sec_tax', '税・給与'),
      f.check('c_tax', '税', ['源泉徴収票の交付（退職後1か月以内）', '住民税 特別徴収の異動届（翌月10日まで）', '住民税の一括徴収 / 普通徴収への切替', '退職所得の受給に関する申告書（退職金がある場合）']),
      f.check('c_pay', '最終給与', ['最終給与の日割計算', '有給休暇の残日数の確認', '未払いの立替経費・仮払金の精算', '社宅・貸付金などの精算']),
      f.num('leave_left', '有給休暇の残日数', { ...half, unit: '日', decimals: 1 }),
      f.yen('severance', '退職金', half),
      f.sec('sec_return', '貸与物・アカウント'),
      f.check('c_return', '回収・停止', ['PC・スマホ・タブレット', '社員証・入館証・鍵', '制服・保護具', '名刺', '法人カード・ETCカード', 'メール・各システムのアカウント停止（「ITアカウント申請」で）', '秘密保持誓約書の提出']),
      f.area('note', '引継ぎ・特記事項'),
      f.user('hr', '人事・給与担当', { ...reqHalf, default: '$me' }),
    ],
    settings: { title_field: 'reason', record_access: 'creator', workflow: stageFlow([['受付', '手続きを始める', 'hr'], ['手続き中', 'すべて完了', 'hr'], ['完了', '']], false) },
    views: [
      v.list('手続き中（退職日順）', ['retire_on', 'employee', 'reason', 'c_social', 'c_emp', 'c_tax'], [notStatus('完了')], { field: 'retire_on', dir: 'asc' }),
      v.cal('退職カレンダー', 'retire_on'),
      v.list('退職者の記録', ['retire_on', 'employee', 'department', 'reason', 'years'], [], { field: 'retire_on', dir: 'desc' }),
    ],
    automations: [
      auto.alertOnCreate('59歳以上は離職票が必須', [cmp('age', 'gte', 59)], ['field:hr'], '【退職】59歳以上のため離職票の交付が必要です', '本人の希望にかかわらず離職証明書を提出してください（{{record.retire_on}} 退職）。'),
      auto.dailyCount('退職日から5日を過ぎた未完了を毎朝通知', '09:00', [notStatus('完了'), cmp('retire_on', 'lte', '$today-5')], ['admins'], '【退職】退職日から5日以上たった未完了の手続き {{steps.1.count}} 件', '資格喪失届は5日以内、離職証明書は10日以内です。'),
      auto.notifyOnCreate('退職の受付を管理者に通知', ['admins'], '【退職】退職届を受け付けました（{{record.retire_on}} 退職）', '理由: {{record.reason}}'),
    ],
    samples: (me) => [
      { values: { employee: u(me), department: '工事部', retire_on: day(4), last_work_on: day(-6), reason: '自己都合', age: 34, years: 6.5, want_rishoku: '希望しない（転職先が決定）', leave_left: 8, c_social: ['任意継続・国民健康保険の案内'], c_return: ['名刺'], hr: u(me), note: '有給8日を消化して退職。後任へ担当現場の引継ぎ済み' }, actions: ['next1'] },
      { values: { employee: u(me), department: '製造部', retire_on: day(-8), reason: '定年', age: 65, years: 42, want_rishoku: '59歳以上のため必ず交付', severance: 18500000, c_social: ['健康保険・厚生年金 資格喪失届（退職日の翌日から5日以内）', '保険証・資格確認書の回収（家族分も）'], c_emp: ['資格喪失届・離職証明書（退職日の翌日から10日以内）'], c_tax: ['退職所得の受給に関する申告書（退職金がある場合）'], hr: u(me) }, actions: ['next1'] },
    ],
  },

  // ------------------------------------------------------------ 産休・育休
  {
    key: 'maternity',
    category: CAT,
    name: '産前産後休業・育児休業の手続き',
    icon: '👶',
    description: '出産予定日から産前（6週）・産後（8週）の期間、育児休業・産後パパ育休を記録し、社会保険料の免除・出産手当金・育児休業給付の申請、復職時の月額変更まで管理',
    highlights: ['社会保険料の免除・給付の申請をチェックリストで', '出産手当金（日額の3分の2）と育児休業給付（67%）の目安を自動計算', '産後パパ育休・出生後休業支援給付（2025年4月〜）にも対応', '復職予定日が近づいたら通知', '本人と人事だけが閲覧'],
    fields: [
      f.sec('sec_basic', '対象'),
      f.user('employee', '社員', reqHalf),
      f.radio('kind', '休業の種類', ['産前産後休業 → 育児休業', '育児休業のみ', '出生時育児休業（産後パパ育休）', '育児休業の延長'], { ...req, default: '産前産後休業 → 育児休業' }),
      f.date('due_on', '出産予定日', half),
      f.date('born_on', '出産日', half),
      f.text('child', '子の氏名', half),
      f.radio('multiple', '多胎', ['単胎', '多胎（産前14週）'], { ...half, default: '単胎' }),
      f.date('leave_start', '休業の開始日', reqHalf),
      f.date('leave_end', '休業の終了予定日', reqHalf),
      f.date('return_on', '復職予定日', half),
      f.sec('sec_money', '給付の目安'),
      f.yen('std_monthly', '標準報酬月額', { ...half, help: '出産手当金は支給開始日以前12か月の平均で計算' }),
      f.calc('maternity_daily', '出産手当金（日額の目安）', 'ROUND(std_monthly / 30 * 2 / 3)', { unit: '円', ...half }),
      f.yen('wage_daily', '休業開始時の賃金日額', { ...half, help: '休業前6か月の賃金 ÷ 180' }),
      f.calc('ikukyu_month', '育児休業給付（月額の目安・最初の180日）', 'ROUND(wage_daily * 30 * 0.67)', { unit: '円', ...half, help: '181日目からは50%。上限額あり' }),
      f.sec('sec_proc', '手続き'),
      f.check('c_birth', '産前産後', ['産前産後休業取得者申出書（社会保険料の免除）', '出産手当金の申請（健康保険）', '出産育児一時金（直接支払制度の確認）', '子の健康保険 被扶養者異動届', '産前産後休業終了時報酬月額変更届']),
      f.check('c_ikukyu', '育児休業', ['育児休業等取得者申出書（社会保険料の免除）', '育児休業給付 受給資格確認・初回申請（2か月ごと）', '出生後休業支援給付（両親とも14日以上の取得）', '育児休業等終了時報酬月額変更届', '養育期間標準報酬月額特例申出書（厚生年金）']),
      f.check('c_company', '社内', ['育児休業申出書の受理（1か月前まで）', '休業中の連絡方法の確認', '住民税の扱い（普通徴収・徴収猶予）', '復職面談・短時間勤務の希望確認']),
      f.area('note', '連絡事項'),
      f.user('hr', '人事担当', { ...reqHalf, default: '$me' }),
    ],
    settings: { title_field: 'kind', record_access: 'creator', workflow: stageFlow([['申出受付', '休業を開始', 'hr'], ['休業中', '復職の準備へ', 'hr'], ['復職準備', '復職した', 'hr'], ['復職・完了', '']], false) },
    views: [
      v.list('休業中', ['employee', 'kind', 'leave_start', 'leave_end', 'return_on'], [isStatus('休業中')], { field: 'leave_end', dir: 'asc' }),
      v.list('復職が近い（60日以内）', ['return_on', 'employee', 'kind'], [cmp('$status', 'in', ['休業中', '復職準備']), cmp('return_on', 'lte', '$today+60')], { field: 'return_on', dir: 'asc' }),
      v.cal('休業カレンダー', 'leave_start'),
      v.board('進み具合', '$status', ['employee', 'kind']),
    ],
    automations: [
      auto.notifyOnCreate('申出を人事へ通知', ['field:hr'], '【産休・育休】申出を受け付けました（{{record.kind}}）', '出産予定日 {{record.due_on}} / 休業 {{record.leave_start}}〜{{record.leave_end}}'),
      auto.dailyCount('復職が近い人を毎週通知', '09:00', [isStatus('休業中'), cmp('return_on', 'lte', '$today+60')], ['admins'], '【育休】60日以内に復職予定 {{steps.1.count}} 名', '復職面談・保育園の状況・短時間勤務の希望を確認してください。', [1]),
    ],
    samples: (me) => [
      { values: { employee: u(me), kind: '産前産後休業 → 育児休業', due_on: day(20), leave_start: day(-22), leave_end: day(380), return_on: day(381), std_monthly: 280000, wage_daily: 9300, c_birth: ['産前産後休業取得者申出書（社会保険料の免除）'], c_company: ['育児休業申出書の受理（1か月前まで）', '休業中の連絡方法の確認'], hr: u(me) }, actions: ['next1'] },
      { values: { employee: u(me), kind: '出生時育児休業（産後パパ育休）', born_on: day(-10), child: '山田 陽向', leave_start: day(-5), leave_end: day(9), return_on: day(10), wage_daily: 13200, c_ikukyu: ['育児休業等取得者申出書（社会保険料の免除）', '出生後休業支援給付（両親とも14日以上の取得）'], hr: u(me) }, actions: ['next1'] },
    ],
  },

  // ------------------------------------------------------------ 労災
  {
    key: 'rousai',
    category: CAT,
    name: '労災（業務災害・通勤災害）の手続き',
    icon: '🩹',
    description: '労災の発生から、療養・休業補償の請求書、労働者死傷病報告（休業4日以上は遅滞なく）、待期3日間の休業補償、給付の記録まで',
    highlights: ['業務災害 / 通勤災害で使う様式をチェックリストで', '休業4日以上は労働者死傷病報告の提出を通知', '平均賃金から休業補償（60%）・特別支給金（20%）を自動計算', '待期3日間の会社負担（業務災害のみ）を記録', '第三者行為（交通事故など）の届出'],
    fields: [
      f.sec('sec_what', '発生状況'),
      f.user('injured', '被災者', reqHalf),
      f.radio('kind', '区分', ['業務災害', '通勤災害'], { ...reqHalf, default: '業務災害' }),
      f.dt('occurred_at', '発生日時', reqHalf),
      f.text('place', '発生場所', half),
      f.text('injury', '傷病名・部位', reqHalf),
      f.radio('third_party', '第三者の行為による災害', ['いいえ', 'はい（交通事故など）'], { ...half, default: 'いいえ', help: '「はい」の場合は第三者行為災害届を提出' }),
      f.area('situation', '災害発生の状況', { ...req, help: 'どのような場所で・どのような作業をしているときに・どのような物で・どのような災害が発生したか' }),
      f.text('hospital', '受診した医療機関', half),
      f.radio('designated', '労災指定医療機関', ['指定（窓口負担なし）', '指定外（いったん立替）'], half),
      f.num('rest_days', '休業の見込み日数', { ...half, unit: '日' }),
      f.sec('sec_form', '請求・報告'),
      f.check('forms', '提出する書類', ['療養補償給付たる療養の給付請求書（様式第5号）', '療養補償給付たる療養の費用請求書（様式第7号）', '休業補償給付支給請求書（様式第8号）', '通勤災害の療養給付請求書（様式第16号の3）', '通勤災害の休業給付支給請求書（様式第16号の6）', '労働者死傷病報告（休業4日以上・遅滞なく）', '労働者死傷病報告（休業4日未満・四半期ごと）', '第三者行為災害届']),
      f.date('report_on', '労働者死傷病報告の提出日', { ...half, help: '2025年1月から原則電子申請' }),
      f.sec('sec_pay', '休業補償'),
      f.yen('avg_wage', '平均賃金（給付基礎日額）', { ...half, help: '災害発生日以前3か月の賃金総額 ÷ その期間の暦日数' }),
      f.calc('daily_comp', '休業補償給付（日額）', 'FLOOR(avg_wage * 0.6)', { unit: '円', ...half, help: '休業4日目から' }),
      f.calc('daily_special', '休業特別支給金（日額）', 'FLOOR(avg_wage * 0.2)', { unit: '円', ...half }),
      f.calc('waiting', '待期3日間の会社の補償', 'FLOOR(avg_wage * 0.6) * 3', { unit: '円', ...half, help: '業務災害の場合、最初の3日間は事業主が平均賃金の60%以上を補償（通勤災害は不要）' }),
      f.area('prevention', '再発防止策'),
      f.user('hr', '労務担当', { ...reqHalf, default: '$me' }),
    ],
    settings: { title_field: 'injury', record_access: 'creator', workflow: stageFlow([['発生報告', '請求の準備へ', 'hr'], ['請求中', '給付が決定', 'hr'], ['給付中', '終了', 'hr'], ['終了', '']], false) },
    views: [
      v.list('対応中', ['occurred_at', 'injured', 'kind', 'injury', 'rest_days', '$status'], [notStatus('終了')], { field: 'occurred_at', dir: 'desc' }),
      v.list('休業4日以上（死傷病報告）', ['occurred_at', 'injured', 'rest_days', 'report_on'], [cmp('rest_days', 'gte', 4)], { field: 'occurred_at', dir: 'desc' }),
      v.list('記録（再発防止）', ['occurred_at', 'kind', 'place', 'injury', 'prevention'], [], { field: 'occurred_at', dir: 'desc' }),
    ],
    automations: [
      auto.notifyOnCreate('発生を管理者へ通知', ['admins', 'field:hr'], '【労災】{{record.kind}}の発生: {{record.injury}}', '{{record.occurred_at}} / {{record.place}}'),
      auto.alertOnCreate('休業4日以上は死傷病報告を通知', [cmp('rest_days', 'gte', 4)], ['field:hr', 'admins'], '【労災】休業4日以上の見込み: 労働者死傷病報告を遅滞なく提出', '労働基準監督署へ電子申請。休業補償は4日目から（最初の3日間は会社が補償）。'),
      auto.alertOnCreate('第三者行為は届出を通知', [eq('third_party', 'はい（交通事故など）')], ['field:hr'], '【労災】第三者行為災害届が必要です', '相手方の連絡先・保険会社・事故証明を確認してください。'),
    ],
    samples: (me) => [
      { values: { injured: u(me), kind: '業務災害', occurred_at: `${day(-5)}T10:30`, place: 'A邸 新築工事 2階', injury: '左足首の捻挫', situation: '2階床で合板を運搬中、養生シートの端につまずいて転倒した。', hospital: '中央整形外科', designated: '指定（窓口負担なし）', rest_days: 7, forms: ['療養補償給付たる療養の給付請求書（様式第5号）', '休業補償給付支給請求書（様式第8号）', '労働者死傷病報告（休業4日以上・遅滞なく）'], avg_wage: 14200, prevention: '養生シートの端部をテープで固定。資材運搬の通路を確保。', hr: u(me) }, actions: ['next1'] },
      { values: { injured: u(me), kind: '通勤災害', occurred_at: `${day(-20)}T07:50`, place: '自宅近くの交差点', injury: '右手首の打撲', third_party: 'はい（交通事故など）', situation: '自転車で通勤中、交差点で右折してきた車と接触した。', designated: '指定外（いったん立替）', rest_days: 2, forms: ['通勤災害の療養給付請求書（様式第16号の3）', '第三者行為災害届'], avg_wage: 11800, hr: u(me) }, actions: ['next1', 'next2'] },
    ],
  },

  // ------------------------------------------------------------ 勤怠修正
  {
    key: 'attendance_fix',
    category: CAT,
    name: '勤怠の修正・打刻漏れの申請',
    icon: '🕘',
    description: '打刻漏れ・打刻ミス・直行直帰・休憩の修正を申請し、上長が承認。給与の締め前に未承認の申請を通知して、勤怠締めの遅れを防ぐ',
    highlights: ['修正後の出勤・退勤・休憩を記録', '理由と根拠（業務日報・入退室記録）を残す', '上長承認 → 勤怠担当が反映', '毎月の締め前に未承認件数を通知', '修正が多い人を把握できる一覧'],
    fields: [
      f.user('applicant', '申請者', { ...reqHalf, default: '$me' }),
      f.date('work_date', '対象日', reqHalf),
      f.radio('kind', '修正の種類', ['出勤の打刻漏れ', '退勤の打刻漏れ', '打刻時刻の誤り', '直行・直帰', '休憩時間の修正', '勤務区分の誤り（休日出勤など）'], req),
      f.text('in_time', '正しい出勤時刻', { ...half, help: '例: 08:00' }),
      f.text('out_time', '正しい退勤時刻', { ...half, help: '例: 18:30' }),
      f.num('break_min', '休憩時間', { ...half, unit: '分', default: 60 }),
      f.text('place', '勤務場所（直行・直帰の場合）', half),
      f.area('reason', '理由', req),
      f.file('evidence', '根拠（日報・入退室記録・メール送信記録など）'),
      f.user('approver', '承認者（上長）', reqHalf),
      f.user('timekeeper', '勤怠担当', reqHalf),
    ],
    settings: { title_field: 'work_date', workflow: approvalFlow({ approver: 'approver', after: { name: '勤怠に反映待ち', assigneeField: 'timekeeper', action: '勤怠に反映した' }, done: '反映済み' }) },
    views: [
      v.list('承認待ち（自分宛て）', ['work_date', 'applicant', 'kind', 'in_time', 'out_time', 'reason'], [myTasks, isStatus('承認待ち')], { field: 'work_date', dir: 'asc' }),
      v.list('勤怠への反映待ち', ['work_date', 'applicant', 'kind', 'in_time', 'out_time', 'break_min'], [isStatus('勤怠に反映待ち')], { field: 'work_date', dir: 'asc' }),
      v.list('自分の申請', ['work_date', 'kind', '$status'], [mine('applicant')], { field: 'work_date', dir: 'desc' }),
      v.list('直近30日の修正', ['work_date', 'applicant', 'kind'], [cmp('work_date', 'gte', '$today-30')], { field: 'work_date', dir: 'desc' }),
    ],
    automations: [
      auto.dailyCount('締め前に未承認を通知（平日）', '10:00', [cmp('$status', 'in', ['下書き', '承認待ち', '差し戻し'])], ['admins'], '【勤怠】未承認の修正申請 {{steps.1.count}} 件', '給与の締めまでに承認と反映をお願いします。'),
      auto.notifyOnStatus('承認されたら勤怠担当へ通知', '勤怠に反映待ち', ['field:timekeeper'], '【勤怠】修正の反映: {{record.work_date}} {{record.kind}}', '{{record.in_time}}〜{{record.out_time}} / 休憩 {{record.break_min}}分'),
    ],
    samples: (me) => {
      const p = { applicant: u(me), approver: u(me), timekeeper: u(me) }
      return [
        { values: { ...p, work_date: day(-2), kind: '退勤の打刻漏れ', in_time: '08:00', out_time: '19:10', reason: 'A邸の施主打合せ後、そのまま帰宅し打刻を忘れた', break_min: 60 }, actions: ['submit'] },
        { values: { ...p, work_date: day(-6), kind: '直行・直帰', in_time: '07:30', out_time: '17:00', place: 'C現場', reason: '現場に直行・直帰', break_min: 60 }, actions: ['submit', 'approve'] },
        { values: { ...p, work_date: day(-9), kind: '休憩時間の修正', in_time: '08:00', out_time: '17:00', break_min: 45, reason: 'コンクリート打設の立会いで休憩が45分しか取れなかった' }, actions: ['submit', 'approve', 'finish'] },
      ]
    },
  },
]

