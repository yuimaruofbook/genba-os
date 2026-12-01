// AI アシスタント: 会話しながらアプリのデータを調べ・登録・更新する（Paca のプロジェクト AI チャット / Dify のエージェントに相当）
// サーバー側のエージェントが MCP と同じツール（list_apps, search_records, aggregate, create_record など）を使う。
import { useEffect, useRef, useState } from 'react'
import { errorMessage, post } from '../api'
import { useTenant } from '../session'
import { Icon } from './icons'

interface Msg {
  role: 'user' | 'assistant'
  content: string
  steps?: { tool: string; args: any; ok: boolean; result: string }[]
  error?: boolean
}

const TOOL_LABEL: Record<string, string> = {
  list_apps: 'アプリ一覧を確認',
  describe_app: 'アプリの項目を確認',
  search_records: 'レコードを検索',
  get_record: 'レコードを取得',
  aggregate: '集計',
  create_record: 'レコードを登録',
  update_record: 'レコードを更新',
  add_comment: 'コメントを追加',
  run_process_action: 'プロセスを実行',
}

const EXAMPLES = ['今月登録されたレコードを要約して', '金額が一番大きい案件はどれ？', '未完了のタスクを担当者ごとに数えて']

const STORE = 'genba.assistant'

/** 応答の **太字** と見出し記号だけを整える（HTML は解釈しない） */
function Rich({ text }: { text: string }) {
  const clean = text.replace(/^#{1,6}\s+/gm, '')
  return (
    <>
      {clean.split(/(\*\*[^*\n]+\*\*)/g).map((p, i) => (p.startsWith('**') && p.endsWith('**') && p.length > 4 ? <b key={i}>{p.slice(2, -2)}</b> : p))}
    </>
  )
}

export function Assistant({ onClose }: { onClose: () => void }) {
  const { tid } = useTenant()
  const [msgs, setMsgs] = useState<Msg[]>(() => {
    try {
      return JSON.parse(sessionStorage.getItem(`${STORE}.${tid}`) ?? '[]')
    } catch {
      return []
    }
  })
  const [input, setInput] = useState('')
  const [busy, setBusy] = useState(false)
  const end = useRef<HTMLDivElement>(null)
  const box = useRef<HTMLTextAreaElement>(null)

  useEffect(() => {
    try {
      sessionStorage.setItem(`${STORE}.${tid}`, JSON.stringify(msgs.slice(-30)))
    } catch {
      /* 保存できなくても会話は続けられる */
    }
    end.current?.scrollIntoView({ block: 'end' })
  }, [msgs, tid])
  useEffect(() => box.current?.focus(), [])
  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', k)
    return () => window.removeEventListener('keydown', k)
  }, [onClose])

  const send = async (text: string) => {
    const q = text.trim()
    if (!q || busy) return
    const next: Msg[] = [...msgs, { role: 'user', content: q }]
    setMsgs(next)
    setInput('')
    setBusy(true)
    try {
      const history = next.filter((m) => !m.error).map((m) => ({ role: m.role, content: m.content }))
      const r = await post(`/t/${tid}/ai/chat`, { messages: history.slice(-20) })
      setMsgs((m) => [...m, { role: 'assistant', content: r.reply, steps: r.steps }])
    } catch (e) {
      setMsgs((m) => [...m, { role: 'assistant', content: errorMessage(e), error: true }])
    } finally {
      setBusy(false)
    }
  }

  return (
    <aside className="assistant" role="dialog" aria-label="AI アシスタント">
      <header className="assistant-head">
        <Icon name="sparkles" size={18} />
        <b className="grow">AI アシスタント</b>
        {msgs.length > 0 && (
          <button className="link-btn small" onClick={() => setMsgs([])}>
            新しい会話
          </button>
        )}
        <button className="icon-btn" onClick={onClose} aria-label="閉じる">
          <Icon name="x" size={16} />
        </button>
      </header>
      <div className="assistant-body">
        {msgs.length === 0 && (
          <div className="assistant-empty">
            <p className="muted small">アプリのデータを調べたり、登録・更新したりできます。あなたの権限の範囲で動き、行った操作は下に表示されます。</p>
            {EXAMPLES.map((e) => (
              <button key={e} className="chip-btn" onClick={() => send(e)}>
                {e}
              </button>
            ))}
          </div>
        )}
        {msgs.map((m, i) => (
          <div key={i} className={'bubble ' + m.role + (m.error ? ' error' : '')}>
            {m.steps && m.steps.length > 0 && (
              <details className="tool-steps">
                <summary>
                  <Icon name="zap" size={12} /> {m.steps.length}件の操作: {[...new Set(m.steps.map((s) => TOOL_LABEL[s.tool] ?? s.tool))].join('・')}
                </summary>
                <ol>
                  {m.steps.map((s, j) => (
                    <li key={j} className={s.ok ? '' : 'failed'}>
                      <b>{TOOL_LABEL[s.tool] ?? s.tool}</b> <code>{JSON.stringify(s.args)}</code>
                    </li>
                  ))}
                </ol>
              </details>
            )}
            <div className="bubble-text">{m.role === 'assistant' ? <Rich text={m.content} /> : m.content}</div>
          </div>
        ))}
        {busy && (
          <div className="bubble assistant thinking">
            <span className="dots">
              <i />
              <i />
              <i />
            </span>
            考えています…
          </div>
        )}
        <div ref={end} />
      </div>
      <form
        className="assistant-input"
        onSubmit={(e) => {
          e.preventDefault()
          send(input)
        }}
      >
        <textarea
          ref={box}
          value={input}
          rows={2}
          placeholder="質問や依頼を入力（Enter で送信、Shift+Enter で改行）"
          onChange={(e) => setInput(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault()
              send(input)
            }
          }}
        />
        <button className="btn primary" disabled={busy || !input.trim()} aria-label="送信">
          <Icon name="send" size={16} />
        </button>
      </form>
    </aside>
  )
}
