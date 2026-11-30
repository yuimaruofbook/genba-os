import { useState } from 'react'
import { errorMessage, post } from '../api'
import { ErrorBox } from '../components/ui'
import { toast } from '../feedback'
import { navigate } from '../router'
import { useTenant } from '../session'
import { TEMPLATES } from '../templates'

export function AppNew() {
  const { tid, reloadApps } = useTenant()
  const [sel, setSel] = useState(TEMPLATES[0])
  const [name, setName] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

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
      await reloadApps()
      toast.success('アプリを作成しました')
      navigate(sel.key === 'blank' ? `/t/${tid}/apps/${r.id}/settings` : `/t/${tid}/apps/${r.id}`)
    } catch (e) {
      setError(errorMessage(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="page narrow">
      <div className="breadcrumb">
        <a href={`#/t/${tid}`}>ホーム</a> › アプリを作成
      </div>
      <h1>アプリを作成</h1>
      <p className="muted">テンプレートを選ぶと数秒で使い始められます。あとからフォームや設定を自由に変更できます。</p>
      <ErrorBox error={error} />
      <div className="template-grid">
        {TEMPLATES.map((t) => (
          <button key={t.key} className={'template-card' + (sel.key === t.key ? ' selected' : '')} onClick={() => setSel(t)}>
            <div className="app-icon">{t.icon}</div>
            <div>
              <div className="app-name">{t.name}</div>
              <div className="app-desc">{t.description}</div>
              {t.fields.length > 0 && <div className="muted small">{t.fields.filter((f) => f.type !== 'section').length}項目</div>}
            </div>
          </button>
        ))}
      </div>
      <div className="panel stack">
        <label>
          アプリ名
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder={sel.key === 'blank' ? '新しいアプリ' : sel.name.replace(/（.*）/, '')} maxLength={100} />
        </label>
        <div className="row end">
          <a className="btn ghost" href={`#/t/${tid}`}>キャンセル</a>
          <button className="btn primary" onClick={create} disabled={busy}>
            {busy ? '作成中…' : sel.key === 'blank' ? '作成してフォームを編集' : '作成する'}
          </button>
        </div>
      </div>
    </div>
  )
}
