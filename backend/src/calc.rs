//! 計算フィールド用の小さな式言語。
//!   式   := 項 (('+' | '-') 項)*
//!   項   := 単項 (('*' | '/') 単項)*
//!   単項 := '-' 単項 | 基本
//!   基本 := 数値 | フィールドコード | 関数名 '(' 引数, ... ')' | '(' 式 ')'
//! 関数: SUM, MIN, MAX, ABS, ROUND(x[, 桁]), FLOOR, CEIL
//! 空のフィールドは 0 として扱う。0除算などは結果が空になる。
//! `テーブルコード.列コード` はテーブル全行のその列の合計を表す（例: `SUM(items.amount)` や `items.amount * 1.1`）。

#[derive(Debug, Clone)]
pub enum Expr {
    Num(f64),
    Ref(String),
    Neg(Box<Expr>),
    Bin(u8, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

const FUNCS: &[&str] = &["SUM", "MIN", "MAX", "ABS", "ROUND", "FLOOR", "CEIL"];

struct P<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> P<'a> {
    fn ws(&mut self) {
        while self.i < self.s.len() && (self.s[self.i] as char).is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.s.get(self.i).copied()
    }
    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn expr(&mut self, depth: usize) -> Result<Expr, String> {
        if depth > 64 {
            return Err("式が深すぎます".into());
        }
        let mut l = self.term(depth)?;
        loop {
            match self.peek() {
                Some(op @ (b'+' | b'-')) => {
                    self.i += 1;
                    let r = self.term(depth)?;
                    l = Expr::Bin(op, Box::new(l), Box::new(r));
                }
                _ => return Ok(l),
            }
        }
    }
    fn term(&mut self, depth: usize) -> Result<Expr, String> {
        let mut l = self.unary(depth)?;
        loop {
            match self.peek() {
                Some(op @ (b'*' | b'/')) => {
                    self.i += 1;
                    let r = self.unary(depth)?;
                    l = Expr::Bin(op, Box::new(l), Box::new(r));
                }
                _ => return Ok(l),
            }
        }
    }
    fn unary(&mut self, depth: usize) -> Result<Expr, String> {
        if self.eat(b'-') {
            return Ok(Expr::Neg(Box::new(self.unary(depth + 1)?)));
        }
        if self.eat(b'+') {
            return self.unary(depth + 1);
        }
        self.primary(depth)
    }
    fn primary(&mut self, depth: usize) -> Result<Expr, String> {
        match self.peek() {
            Some(b'(') => {
                self.i += 1;
                let e = self.expr(depth + 1)?;
                if !self.eat(b')') {
                    return Err("')' がありません".into());
                }
                Ok(e)
            }
            Some(c) if c.is_ascii_digit() || c == b'.' => {
                let st = self.i;
                while self.i < self.s.len() && (self.s[self.i].is_ascii_digit() || self.s[self.i] == b'.') {
                    self.i += 1;
                }
                let t = std::str::from_utf8(&self.s[st..self.i]).unwrap_or("");
                t.parse::<f64>().map(Expr::Num).map_err(|_| format!("数値が不正です: {t}"))
            }
            Some(c) if c.is_ascii_alphabetic() || c == b'_' => {
                let st = self.i;
                while self.i < self.s.len()
                    && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_' || self.s[self.i] == b'.')
                {
                    self.i += 1;
                }
                let name = std::str::from_utf8(&self.s[st..self.i]).unwrap_or("").to_string();
                if self.peek() == Some(b'(') {
                    self.i += 1;
                    let upper = name.to_ascii_uppercase();
                    if !FUNCS.contains(&upper.as_str()) {
                        return Err(format!("未対応の関数です: {name}"));
                    }
                    let mut args = Vec::new();
                    if !self.eat(b')') {
                        loop {
                            args.push(self.expr(depth + 1)?);
                            if self.eat(b',') {
                                continue;
                            }
                            if self.eat(b')') {
                                break;
                            }
                            return Err("関数の引数が不正です".into());
                        }
                    }
                    let ok = match upper.as_str() {
                        "ABS" | "FLOOR" | "CEIL" => args.len() == 1,
                        "ROUND" => args.len() == 1 || args.len() == 2,
                        _ => !args.is_empty(),
                    };
                    if !ok {
                        return Err(format!("{upper} の引数の数が不正です"));
                    }
                    Ok(Expr::Call(upper, args))
                } else {
                    Ok(Expr::Ref(name))
                }
            }
            Some(c) => Err(format!("予期しない文字: '{}'", c as char)),
            None => Err("式が途中で終わっています".into()),
        }
    }
}

pub fn parse(src: &str) -> Result<Expr, String> {
    if !src.is_ascii() {
        return Err("式には半角文字のみ使用できます（フィールドコードで参照してください）".into());
    }
    if src.trim().is_empty() {
        return Err("式が空です".into());
    }
    let mut p = P { s: src.as_bytes(), i: 0 };
    let e = p.expr(0)?;
    if p.peek().is_some() {
        return Err(format!("式の {} 文字目以降が解釈できません", p.i + 1));
    }
    Ok(e)
}

pub fn refs(e: &Expr, out: &mut Vec<String>) {
    match e {
        Expr::Num(_) => {}
        Expr::Ref(r) => out.push(r.clone()),
        Expr::Neg(a) => refs(a, out),
        Expr::Bin(_, a, b) => {
            refs(a, out);
            refs(b, out);
        }
        Expr::Call(_, args) => args.iter().for_each(|a| refs(a, out)),
    }
}

pub fn eval(e: &Expr, get: &dyn Fn(&str) -> f64) -> Option<f64> {
    let v = match e {
        Expr::Num(n) => *n,
        Expr::Ref(r) => get(r),
        Expr::Neg(a) => -eval(a, get)?,
        Expr::Bin(op, a, b) => {
            let (x, y) = (eval(a, get)?, eval(b, get)?);
            match op {
                b'+' => x + y,
                b'-' => x - y,
                b'*' => x * y,
                _ => {
                    if y == 0.0 {
                        return None;
                    }
                    x / y
                }
            }
        }
        Expr::Call(f, args) => {
            let vals: Option<Vec<f64>> = args.iter().map(|a| eval(a, get)).collect();
            let vals = vals?;
            match f.as_str() {
                "SUM" => vals.iter().sum(),
                "MIN" => vals.iter().cloned().fold(f64::INFINITY, f64::min),
                "MAX" => vals.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
                "ABS" => vals[0].abs(),
                "FLOOR" => vals[0].floor(),
                "CEIL" => vals[0].ceil(),
                "ROUND" => {
                    let d = vals.get(1).copied().unwrap_or(0.0).clamp(-10.0, 10.0) as i32;
                    round_to(vals[0], d)
                }
                _ => return None,
            }
        }
    };
    if v.is_finite() {
        Some(v)
    } else {
        None
    }
}

pub fn round_to(v: f64, digits: i32) -> f64 {
    let m = 10f64.powi(digits);
    (v * m).round() / m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic() {
        let e = parse("price * qty + ROUND(tax, 1) - -2").unwrap();
        let get = |k: &str| match k {
            "price" => 100.0,
            "qty" => 3.0,
            "tax" => 1.26,
            _ => 0.0,
        };
        assert!((eval(&e, &get).unwrap() - 303.3).abs() < 1e-9);
        assert!(parse("1 +").is_err());
        assert!(parse("FOO(1)").is_err());
        assert_eq!(eval(&parse("1/0").unwrap(), &get), None);
        assert_eq!(eval(&parse("SUM(1,2,3) * (2+1)").unwrap(), &get), Some(18.0));
        let mut rs = Vec::new();
        refs(&parse("SUM(items.amount) * 1.1").unwrap(), &mut rs);
        assert_eq!(rs, vec!["items.amount".to_string()]);
    }
}
