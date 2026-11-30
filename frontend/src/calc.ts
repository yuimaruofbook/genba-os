// バックエンド (backend/src/calc.rs) と同じ文法の計算式。入力中のプレビュー表示に使う。
type Expr =
  | { k: 'num'; v: number }
  | { k: 'ref'; v: string }
  | { k: 'neg'; a: Expr }
  | { k: 'bin'; op: string; a: Expr; b: Expr }
  | { k: 'call'; f: string; args: Expr[] }

const FUNCS = ['SUM', 'MIN', 'MAX', 'ABS', 'ROUND', 'FLOOR', 'CEIL']

export function parseExpr(src: string): Expr {
  let i = 0
  const s = src
  const ws = () => {
    while (i < s.length && /\s/.test(s[i])) i++
  }
  const peek = () => {
    ws()
    return s[i]
  }
  const eat = (c: string) => {
    if (peek() === c) {
      i++
      return true
    }
    return false
  }
  const expr = (): Expr => {
    let l = term()
    for (;;) {
      const c = peek()
      if (c === '+' || c === '-') {
        i++
        l = { k: 'bin', op: c, a: l, b: term() }
      } else return l
    }
  }
  const term = (): Expr => {
    let l = unary()
    for (;;) {
      const c = peek()
      if (c === '*' || c === '/') {
        i++
        l = { k: 'bin', op: c, a: l, b: unary() }
      } else return l
    }
  }
  const unary = (): Expr => {
    if (eat('-')) return { k: 'neg', a: unary() }
    if (eat('+')) return unary()
    return primary()
  }
  const primary = (): Expr => {
    const c = peek()
    if (c === undefined) throw new Error('式が途中で終わっています')
    if (c === '(') {
      i++
      const e = expr()
      if (!eat(')')) throw new Error("')' がありません")
      return e
    }
    if (/[0-9.]/.test(c)) {
      const st = i
      while (i < s.length && /[0-9.]/.test(s[i])) i++
      const n = Number(s.slice(st, i))
      if (Number.isNaN(n)) throw new Error('数値が不正です')
      return { k: 'num', v: n }
    }
    if (/[A-Za-z_]/.test(c)) {
      const st = i
      while (i < s.length && /[A-Za-z0-9_.]/.test(s[i])) i++
      const name = s.slice(st, i)
      if (peek() === '(') {
        i++
        const f = name.toUpperCase()
        if (!FUNCS.includes(f)) throw new Error(`未対応の関数です: ${name}`)
        const args: Expr[] = []
        if (!eat(')')) {
          for (;;) {
            args.push(expr())
            if (eat(',')) continue
            if (eat(')')) break
            throw new Error('関数の引数が不正です')
          }
        }
        return { k: 'call', f, args }
      }
      return { k: 'ref', v: name }
    }
    throw new Error(`予期しない文字: '${c}'`)
  }
  if (!src.trim()) throw new Error('式が空です')
  const e = expr()
  if (peek() !== undefined) throw new Error('式の末尾が解釈できません')
  return e
}

export function evalExpr(e: Expr, get: (code: string) => number): number | null {
  const ev = (x: Expr): number | null => {
    switch (x.k) {
      case 'num':
        return x.v
      case 'ref':
        return get(x.v)
      case 'neg': {
        const a = ev(x.a)
        return a === null ? null : -a
      }
      case 'bin': {
        const a = ev(x.a)
        const b = ev(x.b)
        if (a === null || b === null) return null
        if (x.op === '+') return a + b
        if (x.op === '-') return a - b
        if (x.op === '*') return a * b
        return b === 0 ? null : a / b
      }
      case 'call': {
        const vs = x.args.map(ev)
        if (vs.some((v) => v === null)) return null
        const n = vs as number[]
        switch (x.f) {
          case 'SUM':
            return n.reduce((s, v) => s + v, 0)
          case 'MIN':
            return Math.min(...n)
          case 'MAX':
            return Math.max(...n)
          case 'ABS':
            return Math.abs(n[0])
          case 'FLOOR':
            return Math.floor(n[0])
          case 'CEIL':
            return Math.ceil(n[0])
          case 'ROUND':
            return roundTo(n[0], n[1] ?? 0)
        }
        return null
      }
    }
  }
  const v = ev(e)
  return v !== null && Number.isFinite(v) ? v : null
}

export function roundTo(v: number, d: number) {
  const m = 10 ** Math.max(-10, Math.min(10, Math.trunc(d)))
  return Math.round(v * m) / m
}

export function exprRefs(src: string): string[] {
  try {
    const out: string[] = []
    const walk = (e: Expr) => {
      if (e.k === 'ref') out.push(e.v)
      else if (e.k === 'neg') walk(e.a)
      else if (e.k === 'bin') {
        walk(e.a)
        walk(e.b)
      } else if (e.k === 'call') e.args.forEach(walk)
    }
    walk(parseExpr(src))
    return out
  } catch {
    return []
  }
}

/** 行内の計算（テーブルの計算列） */
export function rowCalc(expr: string | undefined, row: Record<string, unknown>, decimals?: number): number | null {
  try {
    let r = evalExpr(parseExpr(expr ?? ''), (c) => {
      const n = Number(String(row[c] ?? '').replace(/,/g, ''))
      return Number.isNaN(n) ? 0 : n
    })
    if (r !== null && decimals !== undefined && decimals !== null) r = roundTo(r, decimals)
    return r
  } catch {
    return null
  }
}
