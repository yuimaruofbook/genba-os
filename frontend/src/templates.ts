// アプリテンプレート（分類ごとのファイルにまとめている）
import { CATEGORIES, type Category, type Template } from './templates/kit'
import { OFFICE } from './templates/office'
import { SALES, SUPPORT } from './templates/sales'
import { SITE, FACTORY } from './templates/site'
import { HR, SERVICE } from './templates/people'

export type { Template, TemplateAutomation, TemplateSample, TemplateView, Category } from './templates/kit'
export { CATEGORIES }

const BLANK: Template = {
  key: 'blank',
  name: '空のアプリ',
  icon: '📄',
  description: 'フォームを一から作成します',
  fields: [],
}

export const TEMPLATES: Template[] = [BLANK, ...OFFICE, ...SALES, ...SUPPORT, ...SITE, ...FACTORY, ...HR, ...SERVICE]

/** 分類で絞り込む（「おすすめ」は featured のもの） */
export function templatesIn(cat: Category): Template[] {
  return cat === 'おすすめ' ? TEMPLATES.filter((t) => t.featured) : TEMPLATES.filter((t) => t.category === cat)
}
