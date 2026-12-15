import { useCallback, useEffect, useState } from 'react'
import { del, errorMessage, get, patch, post, put } from '../api'
import { Avatar, ErrorBox, Loading, Modal, Tabs, UserPicker } from '../components/ui'
import { Icon } from '../components/icons'
import { fmtDateTime } from '../format'
import { confirmDialog, toast } from '../feedback'
import { navigate } from '../router'
import { useSession, useTenant } from '../session'
import type { Group } from '../types'

type Tab = 'members' | 'groups' | 'invites' | 'audit' | 'settings'
const ROLE_LABEL: Record<string, string> = { owner: 'オーナー', admin: '管理者', member: 'メンバー' }

export function Org() {
  const { isAdmin } = useTenant()
  const { noLogin } = useSession()
  const [tab, setTab] = useState<Tab>('members')
  const tabs: [Tab, string][] = [['members', 'メンバー'], ['groups', 'グループ']]
  // ログインなしモードでは他の人が入れないため、招待は出さない
  if (isAdmin) tabs.push(...(noLogin ? [] : ([['invites', '招待']] as [Tab, string][])), ['audit', '監査ログ'], ['settings', '組織設定'])
  return (
    <div className="page">
      <h1>組織</h1>
      <Tabs tabs={tabs} value={tab} onChange={setTab} />
      {tab === 'members' && <Members />}
      {tab === 'groups' && <Groups />}
      {tab === 'invites' && <Invites />}
      {tab === 'audit' && <Audit />}
      {tab === 'settings' && <TenantSettings />}
    </div>
  )
}

function Members() {
  const { tid, members, reload, isAdmin, role } = useTenant()
  const { me, refresh, noLogin } = useSession()
  const [error, setError] = useState<string | null>(null)
  const changeRole = async (uid: string, r: string) => {
    setError(null)
    try {
      await patch(`/t/${tid}/members/${uid}`, { role: r })
      await reload()
    } catch (e) {
      setError(errorMessage(e))
    }
  }
  const remove = async (uid: string, name: string) => {
    const self = uid === me?.user.id
    if (!(await confirmDialog({ title: self ? 'この組織から脱退しますか？' : `${name} さんを組織から削除しますか？`, message: self ? '再度参加するには招待が必要です。' : 'この組織のアプリやデータにアクセスできなくなります。', confirmLabel: self ? '脱退する' : '削除する', danger: true }))) return
    try {
      await del(`/t/${tid}/members/${uid}`)
      if (self) {
        await refresh()
        navigate('/')
      } else await reload()
    } catch (e) {
      setError(errorMessage(e))
    }
  }
  return (
    <div className="stack">
      <ErrorBox error={error} />
      <div className="table-wrap">
        <table className="table">
          <thead>
            <tr>
              <th>名前</th>
              <th>メールアドレス</th>
              <th>ロール</th>
              <th></th>
            </tr>
          </thead>
          <tbody>
            {members.map((m) => (
              <tr key={m.id}>
                <td>
                  <span className="row tight">
                    <Avatar id={m.id} /> {m.name}
                    {m.id === me?.user.id && <span className="tag">あなた</span>}
                  </span>
                </td>
                <td>{m.email}</td>
                <td>
                  {isAdmin && (m.role !== 'owner' || role === 'owner') ? (
                    <select value={m.role} onChange={(e) => changeRole(m.id, e.target.value)}>
                      {role === 'owner' && <option value="owner">オーナー</option>}
                      <option value="admin">管理者</option>
                      <option value="member">メンバー</option>
                    </select>
                  ) : (
                    ROLE_LABEL[m.role]
                  )}
                </td>
                <td>
                  {(isAdmin || m.id === me?.user.id) && (
                    <button className="btn small ghost danger" onClick={() => remove(m.id, m.name)}>
                      {m.id === me?.user.id ? '脱退' : '削除'}
                    </button>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {isAdmin && !noLogin && <p className="muted small">メンバーを追加するには「招待」タブから招待リンクを発行してください。</p>}
    </div>
  )
}

function Groups() {
  const { tid, groups, reload, isAdmin, userName } = useTenant()
  const [edit, setEdit] = useState<Group | 'new' | null>(null)
  return (
    <div className="stack">
      {isAdmin && (
        <div>
          <button className="btn primary small" onClick={() => setEdit('new')}>＋ グループを作成</button>
        </div>
      )}
      {groups.length === 0 && <p className="muted">グループはまだありません。部署やチームごとにグループを作ると、アクセス権や承認者の指定に使えます。</p>}
      <div className="group-list">
        {groups.map((g) => (
          <div key={g.id} className="group-card panel">
            <div className="row">
              <b className="grow">{g.name}</b>
              <span className="muted small">{g.members.length}人</span>
              {isAdmin && <button className="btn small ghost" onClick={() => setEdit(g)}>編集</button>}
            </div>
            <div className="small muted">{g.members.map(userName).join('、') || 'メンバーなし'}</div>
          </div>
        ))}
      </div>
      {edit && (
        <GroupModal
          tid={tid}
          group={edit === 'new' ? null : edit}
          onClose={() => setEdit(null)}
          onSaved={async () => {
            setEdit(null)
            await reload()
          }}
        />
      )}
    </div>
  )
}

function GroupModal({ tid, group, onClose, onSaved }: { tid: string; group: Group | null; onClose: () => void; onSaved: () => void }) {
  const [name, setName] = useState(group?.name ?? '')
  const [members, setMembers] = useState<string[]>(group?.members ?? [])
  const [error, setError] = useState<string | null>(null)
  const save = async () => {
    try {
      if (group) await put(`/t/${tid}/groups/${group.id}`, { name, members })
      else await post(`/t/${tid}/groups`, { name, members })
      onSaved()
    } catch (e) {
      setError(errorMessage(e))
    }
  }
  const remove = async () => {
    if (!group || !(await confirmDialog({ title: `グループ「${group.name}」を削除しますか？`, message: 'このグループを使ったアクセス権や作業者の設定は無効になります。', confirmLabel: '削除する', danger: true }))) return
    try {
      await del(`/t/${tid}/groups/${group.id}`)
      onSaved()
    } catch (e) {
      setError(errorMessage(e))
    }
  }
  return (
    <Modal
      title={group ? 'グループを編集' : 'グループを作成'}
      onClose={onClose}
      footer={
        <>
          {group && <button className="btn ghost danger" onClick={remove}>削除</button>}
          <div className="spacer" />
          <button className="btn ghost" onClick={onClose}>キャンセル</button>
          <button className="btn primary" onClick={save} disabled={!name.trim()}>保存</button>
        </>
      }
    >
      <div className="stack">
        <ErrorBox error={error} />
        <label>
          グループ名
          <input value={name} onChange={(e) => setName(e.target.value)} maxLength={100} placeholder="例: 営業部" />
        </label>
        <div>
          <div className="label-like">メンバー</div>
          <UserPicker value={members} onChange={setMembers} />
        </div>
      </div>
    </Modal>
  )
}

interface Invite {
  id: string
  role: string
  expires_at: string
  max_uses: number
  uses: number
}

function Invites() {
  const { tid } = useTenant()
  const [list, setList] = useState<Invite[] | null>(null)
  const [role, setRole] = useState('member')
  const [days, setDays] = useState(7)
  const [uses, setUses] = useState(10)
  const [error, setError] = useState<string | null>(null)
  const [copied, setCopied] = useState<string | null>(null)
  // 平文トークンは発行直後の応答でしか返らないため、その場で表示する
  const [created, setCreated] = useState<string | null>(null)
  const load = useCallback(() => {
    get(`/t/${tid}/invites`).then((r) => setList(r.invites)).catch((e) => setError(errorMessage(e)))
  }, [tid])
  useEffect(load, [load])
  const link = (t: string) => `${location.origin}${location.pathname}#/invite/${t}`
  const create = async () => {
    try {
      const r = await post(`/t/${tid}/invites`, { role, days, max_uses: uses })
      setCreated(r.token ?? null)
      setCopied(null)
      load()
    } catch (e) {
      setError(errorMessage(e))
    }
  }
  const copy = async (t: string) => {
    try {
      await navigator.clipboard.writeText(link(t))
      setCopied(t)
      toast.success('招待リンクをコピーしました')
    } catch {
      toast.error('コピーできませんでした。リンクを選択して手動でコピーしてください')
    }
  }
  return (
    <div className="stack">
      <ErrorBox error={error} />
      <div className="panel stack">
        <b>招待リンクを発行</b>
        <p className="muted small">リンクを知っている人は誰でも参加できます。メールやチャットで共有してください。</p>
        <div className="row wrap">
          <label>
            ロール
            <select value={role} onChange={(e) => setRole(e.target.value)}>
              <option value="member">メンバー</option>
              <option value="admin">管理者</option>
            </select>
          </label>
          <label>
            有効期限
            <select value={days} onChange={(e) => setDays(Number(e.target.value))}>
              {[1, 3, 7, 14, 30].map((d) => (
                <option key={d} value={d}>{d}日</option>
              ))}
            </select>
          </label>
          <label>
            利用回数
            <input type="number" min={1} max={1000} value={uses} onChange={(e) => setUses(Number(e.target.value))} />
          </label>
          <button className="btn primary" onClick={create}>発行</button>
        </div>
        {created && (
          <div className="invite-row">
            <code className="grow ellipsis">{link(created)}</code>
            <button className="btn small" onClick={() => copy(created)}>{copied === created ? 'コピーしました' : 'コピー'}</button>
          </div>
        )}
        {created && <p className="muted small">このリンクは今だけ表示されます。コピーして共有してください（一覧からは再表示できません）。</p>}
      </div>
      <p className="muted small">発行済みの招待リンクは再表示できません。紛失した場合は無効化して再発行してください。</p>
      {list === null ? (
        <Loading />
      ) : (
        list.map((i) => (
          <div key={i.id} className="invite-row panel">
            <span className="small muted grow">
              {ROLE_LABEL[i.role]} ・ {i.uses}/{i.max_uses}回 ・ {fmtDateTime(i.expires_at)}まで
            </span>
            <button className="btn small ghost danger" onClick={async () => { await del(`/t/${tid}/invites/${i.id}`); load() }}>無効化</button>
          </div>
        ))
      )}
    </div>
  )
}

function Audit() {
  const { tid, userName } = useTenant()
  const [logs, setLogs] = useState<any[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [more, setMore] = useState(true)
  const load = useCallback(
    async (before?: number) => {
      if (!before) setError(null)
      try {
        const r = await get(`/t/${tid}/audit-logs${before ? `?before=${before}` : ''}`)
        setLogs((l) => (before ? [...(l ?? []), ...r.logs] : r.logs))
        setMore(r.logs.length === 100)
      } catch (e) {
        setError(errorMessage(e))
      }
    },
    [tid],
  )
  useEffect(() => {
    load()
  }, [load])
  if (error && !logs) return <ErrorBox error={error} onRetry={() => load()} />
  if (!logs) return <Loading />
  return (
    <div className="stack">
      <ErrorBox error={error} onRetry={() => load()} />
      <div className="row">
        <a className="btn small ghost" href={`/api/t/${tid}/audit-logs.csv`}>
          <Icon name="download" size={15} /> CSVダウンロード
        </a>
      </div>
      <div className="table-wrap">
        <table className="table">
          <thead>
            <tr>
              <th>日時</th>
              <th>ユーザー</th>
              <th>操作</th>
              <th>対象</th>
              <th>詳細</th>
            </tr>
          </thead>
          <tbody>
            {logs.map((l) => (
              <tr key={l.id}>
                <td className="nowrap">{fmtDateTime(l.created_at)}</td>
                <td>{userName(l.user_id)}</td>
                <td><code>{l.action}</code></td>
                <td>{l.target}</td>
                <td className="small muted ellipsis" title={JSON.stringify(l.detail)}>{JSON.stringify(l.detail)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {more && logs.length > 0 && (
        <button className="btn small ghost" onClick={() => load(logs[logs.length - 1].id)}>さらに読み込む</button>
      )}
    </div>
  )
}

function TenantSettings() {
  const { tid } = useTenant()
  const { me, refresh, noLogin } = useSession()
  const tenant = me?.tenants.find((t) => t.id === tid)
  const [name, setName] = useState(tenant?.name ?? '')
  const [error, setError] = useState<string | null>(null)
  const [confirmName, setConfirmName] = useState('')
  const [deletePw, setDeletePw] = useState('')
  const save = async () => {
    try {
      await patch(`/t/${tid}`, { name })
      await refresh()
      toast.success('組織名を保存しました')
    } catch (e) {
      setError(errorMessage(e))
    }
  }
  const remove = async () => {
    if (!(await confirmDialog({ title: `組織「${tenant?.name}」を削除しますか？`, message: 'すべてのデータが削除されます。元に戻せません。', confirmLabel: '削除する', danger: true }))) return
    setError(null)
    try {
      await del(`/t/${tid}`, { confirm_name: confirmName, ...(noLogin ? {} : { password: deletePw }) })
      await refresh()
      toast.success('組織を削除しました')
      navigate('/')
    } catch (e) {
      setError(errorMessage(e))
    }
  }
  return (
    <>
      <div className="panel stack narrow-form">
        <ErrorBox error={error} />
        <label>
          組織名
          <input value={name} onChange={(e) => setName(e.target.value)} maxLength={100} />
        </label>
        <div>
          <button className="btn primary" onClick={save}>保存</button>
        </div>
        <p className="muted small">組織ID: <code>{tid}</code></p>
      </div>
      {tenant?.role === 'owner' && (
        <div className="danger-zone stack narrow-form">
          <b>組織の削除</b>
          <p className="small">組織とそのすべてのデータが削除されます。元に戻せません。</p>
          <label>
            確認のため組織名「{tenant.name}」を入力
            <input value={confirmName} onChange={(e) => setConfirmName(e.target.value)} />
          </label>
          {!noLogin && me?.user.has_password !== false && (
            <label>
              パスワード
              <input type="password" autoComplete="current-password" value={deletePw} onChange={(e) => setDeletePw(e.target.value)} />
            </label>
          )}
          <div>
            <button className="btn danger" disabled={confirmName !== tenant.name || (!noLogin && me?.user.has_password !== false && !deletePw)} onClick={remove}>組織を削除する</button>
          </div>
        </div>
      )}
    </>
  )
}
