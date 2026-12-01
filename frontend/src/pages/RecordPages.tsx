import { useCallback, useEffect, useState } from 'react'
import { del, errorMessage, get, post } from '../api'
import { FieldValue } from '../components/fields'
import { initialValues, RecordForm, sections } from '../components/RecordForm'
import { Avatar, ErrorBox, Loading, Modal, Tabs, UserChip, UserPicker } from '../components/ui'
import { fmtDateTime, fmtRelative, recordTitle } from '../format'
import { confirmDialog, toast } from '../feedback'
import { Icon } from '../components/icons'
import { isTyping } from '../keys'
import { navigate } from '../router'
import { listContext, rememberApp } from '../theme'
import { useSession, useTenant } from '../session'
import type { AppDef, RecordDetail as Detail, Values } from '../types'

/** 前回の内容を引き継ぐときに持ち越さない項目（日付・日時・添付・自動入力のある項目） */
function carryOver(app: AppDef, values: Values): Values {
  const out: Values = {}
  for (const f of app.fields) {
    // 日付・添付・長文（その日だけの成果や上長コメント）は引き継がない。現場・部署・作業明細など毎回似る項目だけ
    if (['section', 'calc', 'date', 'datetime', 'file', 'textarea', 'richtext'].includes(f.type)) continue
    if (typeof f.default === 'string' && f.default.startsWith('$')) continue
    if (f.code in values) out[f.code] = values[f.code]
  }
  return out
}

export function RecordNew({ aid, copyFrom }: { aid: number; copyFrom?: number }) {
  const { tid } = useTenant()
  const { me } = useSession()
  const meId = me?.user.id
  const [app, setApp] = useState<AppDef | null>(null)
  const [init, setInit] = useState<Values | null>(null)
  const [formKey, setFormKey] = useState(0)
  const [lastId, setLastId] = useState<number | null>(null)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    ;(async () => {
      const a = await get<AppDef>(`/t/${tid}/apps/${aid}`)
      let from: Values | undefined
      if (copyFrom) from = (await get<Detail>(`/t/${tid}/apps/${aid}/records/${copyFrom}`)).record.values
      setApp(a)
      setInit(initialValues(a, from, meId))
      // 自分の直近のレコード（「前回の内容から入力」用）
      if (!copyFrom) {
        const r = await get(`/t/${tid}/apps/${aid}/records?limit=1&filters=${encodeURIComponent(JSON.stringify([{ field: '$created_by', op: 'eq', value: '$me' }]))}`)
        setLastId(r.records[0]?.id ?? null)
      }
    })().catch((e) => setError(errorMessage(e)))
  }, [tid, aid, copyFrom, meId])
  if (error) return <ErrorBox error={error} />
  if (!app || !init) return <Loading />

  const fillFromLast = async () => {
    if (!lastId) return
    try {
      const prev = (await get<Detail>(`/t/${tid}/apps/${aid}/records/${lastId}`)).record.values
      setInit({ ...initialValues(app, undefined, meId), ...carryOver(app, prev) })
      setFormKey((k) => k + 1)
      toast.success(`前回（#${lastId}）の内容を入れました。日付などは今日の値のままです`)
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }

  return (
    <div className="page">
      <div className="breadcrumb">
        <a href={`#/t/${tid}`}>ホーム</a> › <a href={`#/t/${tid}/apps/${aid}`}>{app.name}</a> › 新規レコード
      </div>
      <div className="page-head">
        <h1>
          <span className="app-icon small">{app.icon || '📄'}</span>
          {copyFrom ? `レコードを複製（#${copyFrom} から）` : `${app.name}を追加`}
        </h1>
        {lastId && (
          <button className="btn ghost" onClick={fillFromLast} title="自分が前回登録した内容を引き継ぎます（日付・添付は除く）">
            <Icon name="copy" size={16} /> 前回の内容から入力
          </button>
        )}
      </div>
      {app.fields.length === 0 ? (
        <p>
          フォームにフィールドがありません。{app.perms.manage && <a href={`#/t/${tid}/apps/${aid}/settings`}>フォームを編集する</a>}
        </p>
      ) : (
        <div className="panel">
          <RecordForm
            key={formKey}
            app={app}
            initial={init}
            onSaved={(d) => {
              toast.success(`レコード #${d.record.id} を追加しました`)
              navigate(`/t/${tid}/apps/${aid}/records/${d.record.id}`)
            }}
            onCancel={() => history.back()}
          />
        </div>
      )}
    </div>
  )
}

interface Comment {
  id: number
  user_id: string
  body: string
  mentions: string[]
  created_at: string
}

interface HistoryItem {
  id: number
  user_id: string
  action: string
  detail: any
  created_at: string
}

export function RecordDetailPage({ aid, rid }: { aid: number; rid: number }) {
  const { tid, refreshUnread } = useTenant()
  const [app, setApp] = useState<AppDef | null>(null)
  const [d, setD] = useState<Detail | null>(null)
  const [editing, setEditing] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [reason, setReason] = useState<{ act: Detail['actions'][number]; text: string } | null>(null)
  const [side, setSide] = useState<'comments' | 'history'>('comments')
  const [reloadKey, setReloadKey] = useState(0)
  const [manual, setManual] = useState<{ id: number; name: string; description: string }[]>([])
  const [running, setRunning] = useState<number | null>(null)
  useEffect(() => {
    get(`/t/${tid}/apps/${aid}/manual-automations`)
      .then((r) => setManual(r.automations))
      .catch(() => setManual([]))
  }, [tid, aid])
  const runManual = async (a: { id: number; name: string }) => {
    setRunning(a.id)
    try {
      const r = await post(`/t/${tid}/automations/${a.id}/run`, { record_id: rid })
      if (r.status === 'success') toast.success(`「${a.name}」を実行しました`)
      else if (r.status === 'skipped') toast.info(r.error ?? '条件に合わないため実行しませんでした')
      else toast.error(`「${a.name}」が失敗しました: ${r.error ?? ''}`)
      await load()
      setReloadKey((k) => k + 1)
    } catch (e) {
      toast.error(errorMessage(e))
    } finally {
      setRunning(null)
    }
  }

  const load = useCallback(async () => {
    const [a, r] = await Promise.all([get<AppDef>(`/t/${tid}/apps/${aid}`), get<Detail>(`/t/${tid}/apps/${aid}/records/${rid}`)])
    setApp(a)
    setD(r)
  }, [tid, aid, rid])

  useEffect(() => {
    setEditing(false)
    load().catch((e) => setError(errorMessage(e)))
    // 該当レコードの通知を既読にする
    get(`/t/${tid}/notifications?unread=true`)
      .then((n) => {
        const ids = n.notifications.filter((x: any) => x.link?.app_id === aid && x.link?.record_id === rid).map((x: any) => x.id)
        if (ids.length) post(`/t/${tid}/notifications/read`, { ids }).then(refreshUnread)
      })
      .catch(() => {})
  }, [load, tid, aid, rid, refreshUnread])

  // 一覧で見ていた並びから前後のレコードを求める
  const ctx = listContext(aid)
  const pos = ctx ? ctx.ids.indexOf(rid) : -1
  const prevId = pos > 0 ? ctx!.ids[pos - 1] : null
  const nextId = pos >= 0 && pos < (ctx?.ids.length ?? 0) - 1 ? ctx!.ids[pos + 1] : null
  const backHref = ctx?.query ?? `#/t/${tid}/apps/${aid}`

  useEffect(() => {
    rememberApp(tid, aid)
    const on = (e: KeyboardEvent) => {
      if (isTyping(e) || e.ctrlKey || e.metaKey || e.altKey || editing) return
      const k = e.key.toLowerCase()
      if (k === 'e' && d?.perms.edit) {
        e.preventDefault()
        setEditing(true)
      } else if (k === 'j' && nextId) navigate(`/t/${tid}/apps/${aid}/records/${nextId}`)
      else if (k === 'k' && prevId) navigate(`/t/${tid}/apps/${aid}/records/${prevId}`)
    }
    window.addEventListener('keydown', on)
    return () => window.removeEventListener('keydown', on)
  }, [tid, aid, d, editing, nextId, prevId])

  if (error && !d) return <ErrorBox error={error} />
  if (!app || !d) return <Loading />
  const r = d.record
  const title = recordTitle(app.fields, app.settings.title_field, r.values, r.id)

  const runAction = async (id: string, comment?: string) => {
    const act = d.actions.find((a) => a.id === id)
    if (act?.comment && comment === undefined) {
      setReason({ act, text: '' })
      return
    }
    setBusy(true)
    setError(null)
    try {
      const nd = await post<Detail>(`/t/${tid}/apps/${aid}/records/${rid}/actions`, { action_id: id, comment })
      setReason(null)
      setD(nd)
      setReloadKey((k) => k + 1)
      // 自動化（差し戻しコメント・確認日時の記入など）は少し遅れて反映されるので、もう一度読み直す
      setTimeout(() => {
        setReloadKey((k) => k + 1)
        get<Detail>(`/t/${tid}/apps/${aid}/records/${rid}`).then(setD).catch(() => {})
      }, 1500)
      toast.success(`「${nd.record.status}」に進めました`)
    } catch (e) {
      setError(errorMessage(e))
    } finally {
      setBusy(false)
    }
  }
  const reasonDialog = reason && (
    <Modal
      title={reason.act.name}
      onClose={() => setReason(null)}
      footer={
        <>
          <button className="btn ghost" onClick={() => setReason(null)}>キャンセル</button>
          <button
            className="btn primary"
            disabled={busy || (reason.act.comment === 'required' && !reason.text.trim())}
            onClick={() => runAction(reason.act.id, reason.text)}
          >
            {reason.act.name}
          </button>
        </>
      }
    >
      <label className="stack tight">
        <span>
          {reason.act.comment === 'required' ? '理由・コメント（必須）' : 'コメント（任意）'}
          <span className="muted small">　「{reason.act.to}」に進め、コメント欄に残します</span>
        </span>
        <textarea
          autoFocus
          rows={4}
          value={reason.text}
          onChange={(e) => setReason({ ...reason, text: e.target.value })}
          placeholder={reason.act.comment === 'required' ? '例: 作業時間の合計が勤怠と合っていません。確認して再提出してください。' : ''}
        />
      </label>
    </Modal>
  )
  const remove = async () => {
    if (!(await confirmDialog({ title: `レコード #${r.id} を削除しますか？`, message: 'コメント・履歴・添付ファイルも削除され、元に戻せません。', confirmLabel: '削除する', danger: true }))) return
    try {
      await del(`/t/${tid}/apps/${aid}/records/${rid}`)
      toast.success(`レコード #${r.id} を削除しました`)
      navigate(`/t/${tid}/apps/${aid}`)
    } catch (e) {
      setError(errorMessage(e))
    }
  }

  return (
    <div className="page wide">
      <div className="detail-top">
        <div className="breadcrumb">
          <a href={`#/t/${tid}`}>ホーム</a> › <a href={backHref}>{app.name}</a> › #{r.id}
        </div>
        {ctx && pos >= 0 && (
          <div className="pager-mini">
            <a className={'icon-btn' + (prevId ? '' : ' disabled')} href={prevId ? `#/t/${tid}/apps/${aid}/records/${prevId}` : undefined} aria-label="前のレコード（K）" title="前のレコード（K）">
              <Icon name="chevronLeft" />
            </a>
            <span className="muted small">
              {pos + 1} / {ctx.ids.length}
            </span>
            <a className={'icon-btn' + (nextId ? '' : ' disabled')} href={nextId ? `#/t/${tid}/apps/${aid}/records/${nextId}` : undefined} aria-label="次のレコード（J）" title="次のレコード（J）">
              <Icon name="chevronRight" />
            </a>
          </div>
        )}
      </div>
      <div className="page-head">
        <h1 className="record-title">
          <span className="app-icon small">{app.icon || '📄'}</span>
          {title}
          <span className="record-no">#{r.id}</span>
        </h1>
        {!editing && (
          <div className="row wrap">
            {manual.map((a) => (
              <button key={a.id} className="btn auto-btn" onClick={() => runManual(a)} disabled={running !== null} title={a.description || '自動化を実行'}>
                <Icon name="zap" size={15} /> {running === a.id ? '実行中…' : a.name}
              </button>
            ))}
            {d.perms.edit && (
              <button className="btn primary" onClick={() => setEditing(true)} title="ショートカット: E">
                <Icon name="edit" size={16} /> 編集
              </button>
            )}
            {d.perms.add && (
              <a className="btn ghost" href={`#/t/${tid}/apps/${aid}/records/new?copy=${r.id}`}>
                <Icon name="copy" size={16} /> 複製
              </a>
            )}
            {d.perms.delete && (
              <button className="btn ghost danger" onClick={remove}>
                <Icon name="trash" size={16} /> 削除
              </button>
            )}
          </div>
        )}
      </div>
      <ErrorBox error={error} />

      {app.settings.workflow.enabled && r.status && (
        <div className="workflow-bar">
          <div className="wf-steps">
            {app.settings.workflow.statuses.map((s) => (
              <span key={s.name} className={'wf-step' + (s.name === r.status ? ' current' : '')}>{s.name}</span>
            ))}
          </div>
          <div className="row wrap">
            {r.assignees.length > 0 && (
              <span className="small">
                作業者: {r.assignees.map((a) => <UserChip key={a} id={a} />)}
              </span>
            )}
            {d.actions.map((a) => (
              <button key={a.id} className="btn primary small" disabled={busy || editing} onClick={() => runAction(a.id)} title={`→ ${a.to}`}>
                {a.name}
              </button>
            ))}
          </div>
        </div>
      )}

      {reasonDialog}
      <div className="detail-layout">
        <div className="detail-main panel">
          {editing ? (
            <RecordForm
              app={app}
              initial={initialValues(app, r.values)}
              recordId={r.id}
              revision={r.revision}
              onSaved={(nd) => {
                setD(nd)
                setEditing(false)
                setReloadKey((k) => k + 1)
                toast.success('保存しました')
              }}
              onCancel={() => setEditing(false)}
            />
          ) : (
            <>
              {sections(app.fields).map((s, i) => (
                <div key={i} className="form-section">
                  {s.title && <h3 className="section-title">{s.title}</h3>}
                  <dl className="detail-grid">
                    {s.fields.map((f) => (
                      <div key={f.code} className={'detail-item' + (f.width === 'half' ? ' half' : '')}>
                        <dt>{f.label}</dt>
                        <dd>
                          <FieldValue field={f} value={r.values[f.code]} />
                        </dd>
                      </div>
                    ))}
                  </dl>
                </div>
              ))}
              <MetaLine r={r} />
            </>
          )}
        </div>
        <aside className="detail-side panel">
          <Tabs<'comments' | 'history'> tabs={[['comments', 'コメント'], ['history', '変更履歴']]} value={side} onChange={setSide} />
          {side === 'comments' ? <Comments key={reloadKey} aid={aid} rid={rid} /> : <History
              app={app}
              aid={aid}
              rid={rid}
              key={reloadKey}
              canEdit={!!d.perms.edit}
              onChanged={() => {
                load().catch(() => {})
                setReloadKey((k) => k + 1)
              }}
            />}
        </aside>
      </div>
    </div>
  )
}

function MetaLine({ r }: { r: Detail['record'] }) {
  const { userName } = useTenant()
  return (
    <div className="meta-line muted small">
      作成: {userName(r.created_by)}（{fmtDateTime(r.created_at)}） ／ 更新: {userName(r.updated_by)}（{fmtDateTime(r.updated_at)}）
    </div>
  )
}

function Comments({ aid, rid }: { aid: number; rid: number }) {
  const { tid, userName } = useTenant()
  const [list, setList] = useState<Comment[] | null>(null)
  const [body, setBody] = useState('')
  const [mentions, setMentions] = useState<string[]>([])
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const load = useCallback(() => {
    get(`/t/${tid}/apps/${aid}/records/${rid}/comments`)
      .then((r) => setList(r.comments))
      .catch((e) => setError(errorMessage(e)))
  }, [tid, aid, rid])
  useEffect(load, [load])
  const submit = async (e: React.FormEvent) => {
    e.preventDefault()
    if (!body.trim()) return
    setBusy(true)
    try {
      await post(`/t/${tid}/apps/${aid}/records/${rid}/comments`, { body, mentions })
      setBody('')
      setMentions([])
      load()
    } catch (err) {
      setError(errorMessage(err))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="comments">
      <form onSubmit={submit} className="stack comment-form">
        <textarea rows={3} value={body} onChange={(e) => setBody(e.target.value)} placeholder="コメントを書く" maxLength={10000} />
        <UserPicker value={mentions} onChange={setMentions} placeholder="＠ 通知する人を追加" />
        <div className="row end">
          <button className="btn small primary" disabled={busy || !body.trim()}>投稿</button>
        </div>
      </form>
      <ErrorBox error={error} />
      {list === null ? (
        <Loading />
      ) : list.length === 0 ? (
        <p className="muted small">コメントはまだありません</p>
      ) : (
        list.map((c) => (
          <div key={c.id} className="comment">
            <div className="comment-head">
              <Avatar id={c.user_id} />
              <b>{userName(c.user_id)}</b>
              <span className="muted small" title={fmtDateTime(c.created_at)}>{fmtRelative(c.created_at)}</span>
            </div>
            {c.mentions.length > 0 && (
              <div className="small mention">{c.mentions.map((m) => '@' + userName(m)).join(' ')}</div>
            )}
            <div className="pre">{c.body}</div>
          </div>
        ))
      )}
    </div>
  )
}

function History({ app, aid, rid, canEdit, onChanged }: { app: AppDef; aid: number; rid: number; canEdit: boolean; onChanged: () => void }) {
  const { tid, userName } = useTenant()
  const revert = async (h: HistoryItem) => {
    const n = Object.keys(h.detail.changes ?? {}).length
    if (!(await confirmDialog({ title: 'この変更を取り消しますか？', message: `${n}個の項目を変更前の値に戻します。取り消しも変更履歴に残ります。`, confirmLabel: '取り消す' }))) return
    try {
      await post(`/t/${tid}/apps/${aid}/records/${rid}/history/${h.id}/revert`)
      toast.success('変更を取り消しました')
      onChanged()
    } catch (e) {
      toast.error(errorMessage(e))
    }
  }
  const [list, setList] = useState<HistoryItem[] | null>(null)
  useEffect(() => {
    get(`/t/${tid}/apps/${aid}/records/${rid}/history`)
      .then((r) => setList(r.history))
      .catch(() => setList([]))
  }, [tid, aid, rid])
  if (!list) return <Loading />
  const label = (code: string) => app.fields.find((f) => f.code === code)?.label ?? code
  const show = (code: string, v: any): string => {
    const f = app.fields.find((x) => x.code === code)
    if (v === null || v === undefined || v === '' || (Array.isArray(v) && !v.length)) return '（空）'
    if (f?.type === 'user') return (v as string[]).map(userName).join(', ')
    if (f?.type === 'file') return (v as { name: string }[]).map((x) => x.name).join(', ')
    if (f?.type === 'table') return `${(v as unknown[]).length}行`
    if (Array.isArray(v)) return v.join(', ')
    const s = String(v)
    return s.length > 80 ? s.slice(0, 80) + '…' : s
  }
  return (
    <ul className="history">
      {list.map((h) => (
        <li key={h.id}>
          <div className="small row tight">
            <span className="grow">
              <b>{userName(h.user_id)}</b> <span className="muted">{fmtDateTime(h.created_at)}</span>
              {h.detail?.via && <span className="tag">自動化: {h.detail.via}</span>}
            </span>
            {canEdit && h.action === 'update' && (
              <button className="link-btn small" onClick={() => revert(h)} title="この変更の前の値に戻す">
                取り消す
              </button>
            )}
          </div>
          {h.action === 'create' && <div>レコードを作成しました</div>}
          {h.action === 'status' && (
            <div>
              「{h.detail.action}」を実行: {h.detail.from} → <b>{h.detail.to}</b>
            </div>
          )}
          {h.action === 'update' && (
            <ul className="changes">
              {Object.entries(h.detail.changes ?? {}).map(([k, c]: [string, any]) => (
                <li key={k}>
                  <b>{label(k)}</b>: <span className="muted">{show(k, c.from)}</span> → {show(k, c.to)}
                </li>
              ))}
            </ul>
          )}
        </li>
      ))}
    </ul>
  )
}
