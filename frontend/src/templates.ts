// アプリテンプレート（分類ごとのファイルにまとめている）
import { CATEGORIES, type Category, type Template } from './templates/kit'
import { OFFICE } from './templates/office'
import { SALES, SUPPORT } from './templates/sales'
import { SITE, FACTORY } from './templates/site'
import { HR, SERVICE } from './templates/people'
import { FINANCE, LEGAL, OFFICE2 } from './templates/finance'
import { LABOR } from './templates/labor'
import { ACCOUNTING, CLERICAL, INVOICE } from './templates/accounting'
import { PAYROLL } from './templates/payroll'
import { SITE2, FACTORY2, SERVICE2 } from './templates/genba'

export type { Template, TemplateAutomation, TemplateSample, TemplateView, Category } from './templates/kit'
export { CATEGORIES }

const BLANK: Template = {
  key: 'blank',
  name: '空のアプリ',
  icon: '📄',
  description: 'フォームを一から作成します',
  fields: [],
}

export const TEMPLATES: Template[] = [
  BLANK,
  ...OFFICE, ...OFFICE2, ...CLERICAL,
  ...FINANCE, INVOICE, ...ACCOUNTING,
  ...PAYROLL,
  ...LEGAL,
  ...SALES, ...SUPPORT,
  ...SITE, ...SITE2,
  ...FACTORY, ...FACTORY2,
  ...HR, ...LABOR,
  ...SERVICE, ...SERVICE2,
]

/** 分類で絞り込む（「おすすめ」は featured のもの） */
export function templatesIn(cat: Category): Template[] {
  return cat === 'おすすめ' ? TEMPLATES.filter((t) => t.featured) : TEMPLATES.filter((t) => t.category === cat)
}
