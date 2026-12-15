import { useMemo, useState } from 'react'
import { errorMessage, post } from '../api'
import { Icon } from '../components/icons'
import { ErrorBox } from '../components/ui'
import { toast } from '../feedback'
import { FIELD_TYPE_LABELS } from '../format'
import { navigate } from '../router'
import { useSession, useTenant } from '../session'
import { CATEGORIES, TEMPLATES, templatesIn, type Category, type Template } from '../templates'

const AI_EXAMPLES = ['建設現場の安全パトロール記録', '社用車の予約と走行記録', '備品の貸出管理（返却期限あり）', '採用候補者の選考管理']

export function AppNew() {
  const { tid, reloadApps, aiEnabled, isAdmin } = useTenant()
  const { me } = useSession()
  const [sel, setSel] = useState<Template>(TEMPLATES[0])
  const [cat, setCat] = useState<Category>('おすすめ')
  const [q, setQ] = useState('')
  const shown = useMemo(() => {
    const k = q.trim().toLowerCase()
    if (!k) return [TEMPLATES[0], ...templatesIn(cat)]
    return TEMPLATES.filter((t) => [t.name, t.description, t.category ?? '', ...(t.highlights ?? []), ...t.fields.map((f) => f.label)].join(' ').toLowerCase().includes(k))
  }, [cat, q])
  const [withSamples, setWithSamples] = useState(true)
  const [progress, setProgress] = useState<string | null>(null)
  const [name, setName] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [desc, setDesc] = useState('')
  const [aiBusy, setAiBusy] = useState(false)
  const [aiTpl, setAiTpl] = useState<Template | null>(null)

  const generate = async () => {
    setAiBusy(true)
    setError(null)
    try {
      const r = await post(`/t/${tid}/ai/generate-app`, { description: desc })
      const t: Template = { key: 'ai', name: r.name ?? 'AI が設計したアプリ', icon: r.icon ?? '🤖', description: r.description ?? desc, fields: r.fields ?? [] }
      setAiTpl(t)
      setSel(t)
      setName(t.name)
      toast.success(`AI が ${t.fields.length} 項目のフォームを設計しました`)
    } catch (e) {
      setError(errorMessage(e))
    } finally {
      setAiBusy(false)
    }
  }

  const create = async () => {
    setBusy(true)
    setError(null)
    try {
      const r = await post(`/t/${tid}/apps`, {
        name: name.trim() || (sel.key === 'blank' ? '新しいアプリ' : sel.name.replace(/（.*）/, '')),
        icon: sel.icon,
        description: sel.key === 'blank' ? '' : sel.description,
        fields: sel.fields,
        settings: sel.settings
          ? {
              permissions: [{ type: 'everyone', view: true, add: true, edit: true, delete: true, manage: false }],
              record_access: 'all',
              workflow: { enabled: false, statuses: [], actions: [] },
              ...sel.settings,
            }
          : undefined,
      })
      const appId: number = r.id
      // テンプレートに含まれるビュー・自動化・サンプルデータも作る（失敗しても続行し、最後にまとめて知らせる）
      const problems: string[] = []
      for (const v of sel.views ?? []) {
        setProgress(`ビュー「${v.name}」を作成中…`)
        await post(`/t/${tid}/apps/${appId}/views`, { name: v.name, kind: v.kind, shared: true, config: v.config }).catch((e) => problems.push(`ビュー「${v.name}」: ${errorMessage(e)}`))
      }
      for (const a of sel.automations ?? []) {
        setProgress(`自動化「${a.name}」を作成中…`)
        await post(`/t/${tid}/automations`, { app_id: appId, description: '', conditions: [], ...a }).catch((e) => problems.push(`自動化「${a.name}」: ${errorMessage(e)}`))
      }
      if (withSamples && sel.samples && me) {
        const samples = sel.samples(me.user.id)
        for (const [i, smp] of samples.entries()) {
          setProgress(`サンプルデータを登録中…（${i + 1} / ${samples.length}）`)
          try {
            const d = await post(`/t/${tid}/apps/${appId}/records`, { values: smp.values })
            for (const act of smp.actions ?? [])
              await post(`/t/${tid}/apps/${appId}/records/${d.record.id}/actions`, typeof act === 'string' ? { action_id: act } : { action_id: act.id, comment: act.comment })
          } catch (e) {
            problems.push(`サンプル${i + 1}: ${errorMessage(e)}`)
          }
        }
      }
      await reloadApps()
      if (problems.length) toast.error(`一部を作成できませんでした\n${problems.slice(0, 3).join('\n')}`)
      else toast.success('アプリを作成しました')
      const firstView = sel.views?.length ? '' : ''
      navigate(sel.key === 'blank' ? `/t/${tid}/apps/${appId}/settings` : `/t/${tid}/apps/${appId}${firstView}`)
    } catch (e) {
      setError(errorMessage(e))
    } finally {
      setBusy(false)
      setProgress(null)
    }
  }

  return (
    <div className="page narrow">
      <div className="breadcrumb">
        <a href={`#/t/${tid}`}>ホーム</a> › アプリを作成
      </div>
      <h1>アプリを作成</h1>
      <p className="muted">AI に説明するか、テンプレートを選ぶと数秒で使い始められます。あとからフォームや設定を自由に変更できます。</p>
      <ErrorBox error={error} />

      <section className={'panel ai-create' + (aiEnabled ? '' : ' disabled')}>
        <div className="row">
          <Icon name="sparkles" />
          <b className="grow">AI に作ってもらう</b>
          {!aiEnabled && (isAdmin ? <a href={`#/t/${tid}/admin?tab=ai`} className="small">AI を設定する</a> : <span className="muted small">管理者が AI を設定すると使えます</span>)}
        </div>
        <textarea
          rows={2}
          value={desc}
          onChange={(e) => setDesc(e.target.value)}
          placeholder="どんな業務を管理したいかを書いてください（例: 現場ごとの日々の作業時間と使った資材を記録したい）"
          disabled={!aiEnabled}
          maxLength={2000}
        />
        <div className="row wrap">
          {AI_EXAMPLES.map((x) => (
            <button key={x} className="chip-btn" onClick={() => setDesc(x)} disabled={!aiEnabled}>
              {x}
            </button>
          ))}
          <div className="spacer" />
          <button className="btn primary" onClick={generate} disabled={!aiEnabled || aiBusy || !desc.trim()}>
            <Icon name="sparkles" size={15} /> {aiBusy ? 'AI が設計中…' : 'フォームを設計'}
          </button>
        </div>
        {aiBusy && <p className="muted small">AI がフォームを考えています。ローカルの大きなモデルでは1〜2分かかることがあります。</p>}
        {aiTpl && sel.key === 'ai' && (
          <div className="ai-preview">
            <div className="row">
              <span className="app-icon small">{aiTpl.icon}</span>
              <b className="grow">{aiTpl.name}</b>
              <span className="muted small">{aiTpl.fields.length}項目</span>
            </div>
            <ul>
              {aiTpl.fields.map((f) => (
                <li key={f.code}>
                  <span>{f.label}</span>
                  <span className="muted small">
                    {FIELD_TYPE_LABELS[f.type] ?? f.type}
                    {f.required ? '・必須' : ''}
                    {f.options?.length ? `（${f.options.join(' / ')}）` : ''}
                  </span>
                </li>
              ))}
            </ul>
          </div>
        )}
      </section>

      <div className="label-like">テンプレートから選ぶ（{TEMPLATES.length - 1}種類）</div>
      <div className="tpl-filter">
        <div className="view-tabs" role="tablist" aria-label="テンプレートの分類">
          {CATEGORIES.map((c) => (
            <button key={c} role="tab" aria-selected={cat === c && !q} className={'view-tab' + (cat === c && !q ? ' active' : '')} onClick={() => { setCat(c); setQ('') }}>
              {c}
              <span className="tag">{templatesIn(c).length}</span>
            </button>
          ))}
        </div>
        <input type="search" value={q} onChange={(e) => setQ(e.target.value)} placeholder="テンプレートを検索（例: 承認、在庫、安全）" aria-label="テンプレートを検索" />
      </div>
      <div className="template-grid">
        {shown.length === 0 && <p className="muted">「{q}」に合うテンプレートはありません。空のアプリから作るか、AI に作ってもらえます。</p>}
        {shown.map((t) => (
          <button key={t.key} className={'template-card' + (sel.key === t.key ? ' selected' : '')} onClick={() => setSel(t)}>
            <div className="app-icon">{t.icon}</div>
            <div>
              <div className="app-name">{t.name}</div>
              <div className="app-desc">{t.description}</div>
              {t.fields.length > 0 && (
                <div className="tpl-meta">
                  <span>{t.fields.filter((f) => f.type !== 'section' && f.type !== 'related').length}項目</span>
                  {t.settings?.workflow?.enabled && <span>承認フロー</span>}
                  {!!t.views?.length && <span>ビュー{t.views.length}</span>}
                  {!!t.automations?.length && <span>自動化{t.automations.length}</span>}
                  {t.samples && <span>サンプル付き</span>}
                </div>
              )}
            </div>
          </button>
        ))}
      </div>
      <div className="panel stack">
        {sel.highlights && (
          <div className="tpl-highlights">
            <b>
              {sel.icon} {sel.name} でできること
            </b>
            <ul>
              {sel.highlights.map((h) => (
                <li key={h}>
                  <Icon name="check" size={14} /> {h}
                </li>
              ))}
            </ul>
          </div>
        )}
        {sel.samples && (
          <label className="check">
            <input type="checkbox" checked={withSamples} onChange={(e) => setWithSamples(e.target.checked)} />
            サンプルデータも入れて、すぐに使い方を確かめる（あとで削除できます）
          </label>
        )}
        <label>
          アプリ名
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder={sel.key === 'blank' ? '新しいアプリ' : sel.name.replace(/（.*）/, '')} maxLength={100} />
        </label>
        <div className="row end">
          <a className="btn ghost" href={`#/t/${tid}`}>
            キャンセル
          </a>
          <button className="btn primary" onClick={create} disabled={busy}>
            {busy ? '作成中…' : sel.key === 'blank' ? '作成してフォームを編集' : sel.key === 'ai' ? 'AI の設計で作成' : '作成する'}
          </button>
        </div>
        {progress && <p className="muted small">{progress}</p>}
      </div>
    </div>
  )
}
