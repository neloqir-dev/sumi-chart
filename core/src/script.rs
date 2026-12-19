//! 自作指標スクリプト。Pine Script に近い書き方の小さな言語を、足ごとに順に実行する。
//!
//! 対応: 変数(=, :=, var)、四則・比較・and/or/not、三項演算子、x[n] の過去参照、
//! if/else と for のインデントブロック、1行関数 f(x) => 式、タプル代入、
//! ta.* / math.* の主要関数、input.*、plot / hline / fill / bgcolor / plotshape。

use crate::ta::NAN;
use crate::{Bar, IndicatorOutput, Plot, PlotKind, Rgba};
use std::collections::HashMap;

// ───────────────────────── 字句解析 ─────────────────────────

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Color(Rgba),
    Ident(String),
    Op(&'static str),
    Newline,
    Indent,
    Dedent,
    Eof,
}

const OPS: [&str; 27] = [
    ":=", "=>", "==", "!=", "<=", ">=", "+=", "-=", "*=", "/=", "+", "-", "*", "/", "%", "<", ">", "=", "?", ":", "(", ")", "[", "]", ",", "{", "}",
];

fn lex(src: &str) -> Result<Vec<(Tok, u32)>, String> {
    let mut out = Vec::new();
    let mut indents = vec![0usize];
    let mut depth = 0i32;
    for (ln, raw) in src.lines().enumerate() {
        let line_no = ln as u32 + 1;
        let line = match raw.find("//") {
            Some(p) if !in_string(raw, p) => &raw[..p],
            _ => raw,
        };
        if line.trim().is_empty() {
            continue;
        }
        if depth == 0 {
            let ind = line.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>();
            let cur = *indents.last().unwrap();
            if ind > cur {
                // 前の行が演算子やカンマで終わっていれば、行の続きとみなす
                let cont = matches!(out.iter().rev().find(|(t, _)| *t != Tok::Newline), Some((Tok::Op(o), _)) if !matches!(*o, ")" | "]"));
                if cont {
                    while matches!(out.last(), Some((Tok::Newline, _))) {
                        out.pop();
                    }
                } else {
                    indents.push(ind);
                    out.push((Tok::Indent, line_no));
                }
            } else {
                while ind < *indents.last().unwrap() {
                    indents.pop();
                    out.push((Tok::Dedent, line_no));
                }
            }
        }
        let cs: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < cs.len() {
            let c = cs[i];
            if c.is_whitespace() {
                i += 1;
            } else if c.is_ascii_digit() || (c == '.' && cs.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
                let st = i;
                while i < cs.len() && (cs[i].is_ascii_digit() || cs[i] == '.' || cs[i] == '_') {
                    i += 1;
                }
                if i < cs.len() && (cs[i] == 'e' || cs[i] == 'E') {
                    i += 1;
                    if i < cs.len() && (cs[i] == '-' || cs[i] == '+') {
                        i += 1;
                    }
                    while i < cs.len() && cs[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                let s: String = cs[st..i].iter().filter(|c| **c != '_').collect();
                out.push((Tok::Num(s.parse().map_err(|_| format!("行 {line_no}: 数値 '{s}' を読めません"))?), line_no));
            } else if c.is_alphabetic() || c == '_' {
                let st = i;
                while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '_' || (cs[i] == '.' && cs.get(i + 1).is_some_and(|d| d.is_alphabetic() || *d == '_'))) {
                    i += 1;
                }
                out.push((Tok::Ident(cs[st..i].iter().collect()), line_no));
            } else if c == '"' || c == '\'' {
                let st = i + 1;
                i += 1;
                while i < cs.len() && cs[i] != c {
                    i += 1;
                }
                if i >= cs.len() {
                    return Err(format!("行 {line_no}: 文字列が閉じていません"));
                }
                out.push((Tok::Str(cs[st..i].iter().collect()), line_no));
                i += 1;
            } else if c == '#' {
                let st = i + 1;
                i += 1;
                while i < cs.len() && cs[i].is_ascii_hexdigit() {
                    i += 1;
                }
                let h: String = cs[st..i].iter().collect();
                let b = |k: usize| u8::from_str_radix(&h[k..k + 2], 16).unwrap_or(0);
                match h.len() {
                    6 => out.push((Tok::Color([b(0), b(2), b(4), 255]), line_no)),
                    8 => out.push((Tok::Color([b(0), b(2), b(4), b(6)]), line_no)),
                    _ => return Err(format!("行 {line_no}: 色 '#{h}' は #RRGGBB で書いてください")),
                }
            } else {
                let rest: String = cs[i..(i + 2).min(cs.len())].iter().collect();
                let Some(op) = OPS.iter().find(|o| rest.starts_with(**o)) else {
                    return Err(format!("行 {line_no}: 文字 '{c}' は使えません"));
                };
                match *op {
                    "(" | "[" => depth += 1,
                    ")" | "]" => depth -= 1,
                    _ => {}
                }
                out.push((Tok::Op(op), line_no));
                i += op.chars().count();
            }
        }
        if depth <= 0 {
            depth = 0;
            out.push((Tok::Newline, line_no));
        }
    }
    let last = out.last().map(|t| t.1).unwrap_or(1);
    while indents.len() > 1 {
        indents.pop();
        out.push((Tok::Dedent, last));
    }
    out.push((Tok::Eof, last));
    Ok(out)
}

fn in_string(line: &str, pos: usize) -> bool {
    let mut q: Option<char> = None;
    for (i, c) in line.char_indices() {
        if i >= pos {
            break;
        }
        match q {
            Some(x) if x == c => q = None,
            None if c == '"' || c == '\'' => q = Some(c),
            _ => {}
        }
    }
    q.is_some()
}

// ───────────────────────── 構文木 ─────────────────────────

#[derive(Clone, Debug)]
enum Expr {
    Num(f64),
    Str(String),
    Color(Rgba),
    Ident(String),
    Call { name: String, args: Vec<(Option<String>, Expr)>, id: usize },
    Index { base: Box<Expr>, idx: Box<Expr>, id: usize },
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    Tuple(Vec<Expr>),
}

#[derive(Clone, Debug)]
enum Stmt {
    Assign { name: String, expr: Expr, persist: bool, reassign: bool, op: Option<&'static str> },
    TupleAssign { names: Vec<String>, expr: Expr },
    Expr(Expr),
    If { cond: Expr, then: Vec<(Stmt, u32)>, els: Vec<(Stmt, u32)> },
    For { var: String, from: Expr, to: Expr, body: Vec<(Stmt, u32)> },
}

struct Parser {
    toks: Vec<(Tok, u32)>,
    pos: usize,
    next_id: usize,
    funcs: HashMap<String, (Vec<String>, Expr)>,
}

const TYPE_WORDS: [&str; 6] = ["float", "int", "bool", "color", "string", "series"];

impl Parser {
    fn peek(&self) -> &Tok {
        &self.toks[self.pos].0
    }
    fn peek_at(&self, k: usize) -> &Tok {
        &self.toks[(self.pos + k).min(self.toks.len() - 1)].0
    }
    fn line(&self) -> u32 {
        self.toks[self.pos].1
    }
    fn next(&mut self) -> Tok {
        let t = self.toks[self.pos].0.clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }
    fn is_op(&self, op: &str) -> bool {
        matches!(self.peek(), Tok::Op(o) if *o == op)
    }
    fn is_word(&self, w: &str) -> bool {
        matches!(self.peek(), Tok::Ident(s) if s == w)
    }
    fn eat_op(&mut self, op: &str) -> bool {
        let ok = self.is_op(op);
        if ok {
            self.next();
        }
        ok
    }
    fn expect_op(&mut self, op: &str) -> Result<(), String> {
        if self.eat_op(op) {
            Ok(())
        } else {
            Err(format!("行 {}: '{}' が必要です", self.line(), op))
        }
    }
    fn id(&mut self) -> usize {
        self.next_id += 1;
        self.next_id
    }
    fn skip_newlines(&mut self) {
        while matches!(self.peek(), Tok::Newline) {
            self.next();
        }
    }

    fn block(&mut self) -> Result<Vec<(Stmt, u32)>, String> {
        self.skip_newlines();
        if !matches!(self.peek(), Tok::Indent) {
            return Err(format!("行 {}: 字下げしたブロックが必要です", self.line()));
        }
        self.next();
        let mut out = Vec::new();
        loop {
            self.skip_newlines();
            if matches!(self.peek(), Tok::Dedent | Tok::Eof) {
                break;
            }
            let ln = self.line();
            if let Some(s) = self.stmt()? {
                out.push((s, ln));
            }
        }
        if matches!(self.peek(), Tok::Dedent) {
            self.next();
        }
        Ok(out)
    }

    /// 関数定義は None を返し、self.funcs に入れる
    fn stmt(&mut self) -> Result<Option<Stmt>, String> {
        if self.is_word("if") {
            self.next();
            let cond = self.expr()?;
            let then = self.block()?;
            self.skip_newlines();
            let mut els = Vec::new();
            if self.is_word("else") {
                self.next();
                if self.is_word("if") {
                    let ln = self.line();
                    if let Some(s) = self.stmt()? {
                        els.push((s, ln));
                    }
                } else {
                    els = self.block()?;
                }
            }
            return Ok(Some(Stmt::If { cond, then, els }));
        }
        if self.is_word("for") {
            self.next();
            let Tok::Ident(var) = self.next() else { return Err(format!("行 {}: for の変数名が必要です", self.line())) };
            self.expect_op("=")?;
            let from = self.expr()?;
            if !self.is_word("to") {
                return Err(format!("行 {}: 'to' が必要です", self.line()));
            }
            self.next();
            let to = self.expr()?;
            let body = self.block()?;
            return Ok(Some(Stmt::For { var, from, to, body }));
        }
        // [a, b, c] = 式
        if self.is_op("[") {
            let save = self.pos;
            self.next();
            let mut names = Vec::new();
            let mut ok = true;
            loop {
                match self.next() {
                    Tok::Ident(s) => names.push(s),
                    _ => {
                        ok = false;
                        break;
                    }
                }
                if self.eat_op("]") {
                    break;
                }
                if !self.eat_op(",") {
                    ok = false;
                    break;
                }
            }
            if ok && self.eat_op("=") {
                let expr = self.expr()?;
                return Ok(Some(Stmt::TupleAssign { names, expr }));
            }
            self.pos = save;
        }
        let mut persist = false;
        if (self.is_word("var") || self.is_word("varip")) && matches!(self.peek_at(1), Tok::Ident(_)) {
            self.next();
            persist = true;
        }
        if let (Tok::Ident(t), Tok::Ident(_)) = (self.peek(), self.peek_at(1)) {
            if TYPE_WORDS.contains(&t.as_str()) {
                self.next();
            }
        }
        if let Tok::Ident(name) = self.peek().clone() {
            // 関数定義 f(a, b) => 式
            if matches!(self.peek_at(1), Tok::Op("(")) {
                let mut k = 2;
                let mut params = Vec::new();
                let mut shape = true;
                loop {
                    match self.peek_at(k) {
                        Tok::Ident(p) => params.push(p.clone()),
                        Tok::Op(")") if params.is_empty() => break,
                        _ => {
                            shape = false;
                            break;
                        }
                    }
                    k += 1;
                    match self.peek_at(k) {
                        Tok::Op(",") => k += 1,
                        Tok::Op(")") => break,
                        _ => {
                            shape = false;
                            break;
                        }
                    }
                }
                if shape && matches!(self.peek_at(k + 1), Tok::Op("=>")) {
                    self.pos += k + 2;
                    self.skip_newlines();
                    let indented = matches!(self.peek(), Tok::Indent);
                    if indented {
                        self.next();
                    }
                    let body = self.expr()?;
                    if indented {
                        self.skip_newlines();
                        if !matches!(self.peek(), Tok::Dedent) {
                            return Err(format!("行 {}: 関数の本体は1つの式だけ書けます", self.line()));
                        }
                        self.next();
                    }
                    self.funcs.insert(name, (params, body));
                    return Ok(None);
                }
            }
            if let Tok::Op(op) = self.peek_at(1).clone() {
                if matches!(op, "=" | ":=" | "+=" | "-=" | "*=" | "/=") {
                    self.next();
                    self.next();
                    let expr = self.expr()?;
                    let arith = match op {
                        "+=" => Some("+"),
                        "-=" => Some("-"),
                        "*=" => Some("*"),
                        "/=" => Some("/"),
                        _ => None,
                    };
                    return Ok(Some(Stmt::Assign { name, expr, persist, reassign: op != "=", op: arith }));
                }
            }
        }
        Ok(Some(Stmt::Expr(self.expr()?)))
    }

    fn expr(&mut self) -> Result<Expr, String> {
        let c = self.or()?;
        if self.eat_op("?") {
            let a = self.expr()?;
            self.expect_op(":")?;
            let b = self.expr()?;
            return Ok(Expr::Ternary(Box::new(c), Box::new(a), Box::new(b)));
        }
        Ok(c)
    }
    fn or(&mut self) -> Result<Expr, String> {
        let mut l = self.and()?;
        while self.is_word("or") {
            self.next();
            l = Expr::Binary("or", Box::new(l), Box::new(self.and()?));
        }
        Ok(l)
    }
    fn and(&mut self) -> Result<Expr, String> {
        let mut l = self.not()?;
        while self.is_word("and") {
            self.next();
            l = Expr::Binary("and", Box::new(l), Box::new(self.not()?));
        }
        Ok(l)
    }
    fn not(&mut self) -> Result<Expr, String> {
        if self.is_word("not") {
            self.next();
            return Ok(Expr::Unary("not", Box::new(self.not()?)));
        }
        self.cmp()
    }
    fn bin(&mut self, ops: &[&'static str], sub: fn(&mut Self) -> Result<Expr, String>) -> Result<Expr, String> {
        let mut l = sub(self)?;
        loop {
            let Some(op) = ops.iter().find(|o| self.is_op(o)) else { return Ok(l) };
            self.next();
            l = Expr::Binary(op, Box::new(l), Box::new(sub(self)?));
        }
    }
    fn cmp(&mut self) -> Result<Expr, String> {
        self.bin(&["==", "!=", "<=", ">=", "<", ">"], Self::add)
    }
    fn add(&mut self) -> Result<Expr, String> {
        self.bin(&["+", "-"], Self::mul)
    }
    fn mul(&mut self) -> Result<Expr, String> {
        self.bin(&["*", "/", "%"], Self::unary)
    }
    fn unary(&mut self) -> Result<Expr, String> {
        if self.eat_op("-") {
            return Ok(Expr::Unary("-", Box::new(self.unary()?)));
        }
        if self.eat_op("+") {
            return self.unary();
        }
        let mut e = self.primary()?;
        while self.eat_op("[") {
            let idx = self.expr()?;
            self.expect_op("]")?;
            e = Expr::Index { base: Box::new(e), idx: Box::new(idx), id: self.id() };
        }
        Ok(e)
    }
    fn primary(&mut self) -> Result<Expr, String> {
        let ln = self.line();
        match self.next() {
            Tok::Num(n) => Ok(Expr::Num(n)),
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::Color(c) => Ok(Expr::Color(c)),
            Tok::Op("(") => {
                let e = self.expr()?;
                self.expect_op(")")?;
                Ok(e)
            }
            Tok::Op("[") => {
                let mut items = Vec::new();
                while !self.is_op("]") {
                    items.push(self.expr()?);
                    if !self.eat_op(",") {
                        break;
                    }
                }
                self.expect_op("]")?;
                Ok(Expr::Tuple(items))
            }
            Tok::Ident(name) => {
                if !self.eat_op("(") {
                    return Ok(Expr::Ident(name));
                }
                let mut args = Vec::new();
                while !self.is_op(")") {
                    if let (Tok::Ident(k), Tok::Op("=")) = (self.peek().clone(), self.peek_at(1)) {
                        self.next();
                        self.next();
                        args.push((Some(k), self.expr()?));
                    } else {
                        args.push((None, self.expr()?));
                    }
                    if !self.eat_op(",") {
                        break;
                    }
                }
                self.expect_op(")")?;
                Ok(Expr::Call { name, args, id: self.id() })
            }
            t => Err(format!("行 {ln}: ここに式が必要です({})", tok_name(&t))),
        }
    }
}

fn tok_name(t: &Tok) -> String {
    match t {
        Tok::Op(o) => format!("'{o}'"),
        Tok::Newline => "行末".into(),
        Tok::Indent | Tok::Dedent => "字下げ".into(),
        Tok::Eof => "末尾".into(),
        other => format!("{other:?}"),
    }
}

// ───────────────────────── 実行 ─────────────────────────

#[derive(Clone, Debug)]
enum Val {
    Num(f64),
    Bool(bool),
    Str(String),
    Color(Rgba),
    Tuple(Vec<Val>),
    Plot(usize),
    Na,
}

impl Val {
    fn num(&self) -> f64 {
        match self {
            Val::Num(n) => *n,
            Val::Bool(b) => *b as i32 as f64,
            _ => NAN,
        }
    }
    fn truthy(&self) -> bool {
        match self {
            Val::Bool(b) => *b,
            Val::Num(n) => !n.is_nan() && *n != 0.0,
            _ => false,
        }
    }
    fn is_na(&self) -> bool {
        matches!(self, Val::Na) || matches!(self, Val::Num(n) if n.is_nan())
    }
}

#[derive(Default)]
struct Site {
    a: Vec<f64>,
    b: Vec<f64>,
    acc: f64,
    acc2: f64,
    cnt: usize,
    flag: bool,
    /// 直前に計算した値。if の中などで足が飛んでも、続きから計算できるように持つ
    last: Option<f64>,
    sub: Vec<Site>,
}

#[derive(Clone, Copy)]
struct At {
    n: usize,
    i: usize,
}

fn rec(v: &mut Vec<f64>, at: At, x: f64) {
    if v.len() != at.n {
        *v = vec![NAN; at.n];
    }
    v[at.i] = x;
}

fn win(v: &[f64], i: usize, n: usize) -> Option<&[f64]> {
    if n == 0 || i + 1 < n {
        return None;
    }
    let w = &v[i + 1 - n..=i];
    if w.iter().any(|x| x.is_nan()) { None } else { Some(w) }
}

impl Site {
    fn sub(&mut self, k: usize) -> &mut Site {
        while self.sub.len() <= k {
            self.sub.push(Site::default());
        }
        &mut self.sub[k]
    }
    fn prev(v: &[f64], at: At, back: usize) -> f64 {
        if at.i >= back && v.len() == at.n { v[at.i - back] } else { NAN }
    }
    fn sma(&mut self, at: At, x: f64, n: usize) -> f64 {
        rec(&mut self.a, at, x);
        win(&self.a, at.i, n).map(|w| w.iter().sum::<f64>() / n as f64).unwrap_or(NAN)
    }
    fn sum(&mut self, at: At, x: f64, n: usize) -> f64 {
        self.sma(at, x, n) * n as f64
    }
    fn stdev(&mut self, at: At, x: f64, n: usize) -> f64 {
        rec(&mut self.a, at, x);
        win(&self.a, at.i, n)
            .map(|w| {
                let m = w.iter().sum::<f64>() / n as f64;
                (w.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / n as f64).sqrt()
            })
            .unwrap_or(NAN)
    }
    fn wma(&mut self, at: At, x: f64, n: usize) -> f64 {
        rec(&mut self.a, at, x);
        win(&self.a, at.i, n)
            .map(|w| w.iter().enumerate().map(|(k, x)| x * (k + 1) as f64).sum::<f64>() / (n * (n + 1)) as f64 * 2.0)
            .unwrap_or(NAN)
    }
    fn highest(&mut self, at: At, x: f64, n: usize) -> f64 {
        rec(&mut self.a, at, x);
        win(&self.a, at.i, n).map(|w| w.iter().copied().fold(f64::MIN, f64::max)).unwrap_or(NAN)
    }
    fn lowest(&mut self, at: At, x: f64, n: usize) -> f64 {
        rec(&mut self.b, at, x);
        win(&self.b, at.i, n).map(|w| w.iter().copied().fold(f64::MAX, f64::min)).unwrap_or(NAN)
    }
    fn ema(&mut self, _at: At, x: f64, n: usize, alpha: f64) -> f64 {
        let prev = self.last.unwrap_or(NAN);
        let v = if x.is_nan() {
            prev
        } else if prev.is_nan() {
            self.acc += x;
            self.cnt += 1;
            if self.cnt == n.max(1) { self.acc / n.max(1) as f64 } else { NAN }
        } else {
            alpha * x + (1.0 - alpha) * prev
        };
        if !v.is_nan() {
            self.last = Some(v);
        }
        v
    }
    fn ema_n(&mut self, at: At, x: f64, n: usize) -> f64 {
        self.ema(at, x, n, 2.0 / (n.max(1) as f64 + 1.0))
    }
    fn rma(&mut self, at: At, x: f64, n: usize) -> f64 {
        self.ema(at, x, n, 1.0 / n.max(1) as f64)
    }
    fn change(&mut self, at: At, x: f64, n: usize) -> f64 {
        rec(&mut self.a, at, x);
        x - Self::prev(&self.a, at, n)
    }
    fn rsi(&mut self, at: At, x: f64, n: usize) -> f64 {
        let ch = self.change(at, x, 1);
        let (up, dn) = if ch.is_nan() { (NAN, NAN) } else { (ch.max(0.0), (-ch).max(0.0)) };
        let u = self.sub(0).rma(at, up, n);
        let d = self.sub(1).rma(at, dn, n);
        if u.is_nan() || d.is_nan() { NAN } else if d == 0.0 { 100.0 } else { 100.0 - 100.0 / (1.0 + u / d) }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct InputDef {
    pub title: String,
    pub default: f64,
    pub is_bool: bool,
    pub is_int: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ScriptResult {
    pub name: String,
    pub overlay: bool,
    pub inputs: Vec<InputDef>,
    pub output: IndicatorOutput,
    /// strategy() で書かれたスクリプトの、売買の検証結果
    pub backtest: Option<Backtest>,
}

/// 1回の売買(建ててから手じまうまで)
#[derive(Clone, Debug, PartialEq)]
pub struct Trade {
    pub long: bool,
    pub entry_i: usize,
    pub entry_t: i64,
    pub entry: f64,
    pub exit_i: usize,
    pub exit_t: i64,
    pub exit: f64,
    pub qty: f64,
    /// 手数料を引いたあとの損益(金額)
    pub pnl: f64,
    /// 建値に対する損益(%)
    pub pct: f64,
    /// まだ手じまっていない(最後の足の終値で評価している)
    pub open: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Backtest {
    pub initial: f64,
    pub trades: Vec<Trade>,
    /// 足ごとの資産(含み損益を入れた額)
    pub equity: Vec<f64>,
    /// 同じ期間を買って持ち続けた場合の損益(%)
    pub buy_hold_pct: f64,
    /// 同じ元手で買って持ち続けた場合の、足ごとの資産
    pub hold: Vec<f64>,
    pub t0: i64,
    pub t1: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub net: f64,
    pub net_pct: f64,
    pub trades: usize,
    pub wins: usize,
    pub win_rate: f64,
    /// 総利益 ÷ 総損失
    pub profit_factor: f64,
    /// 資産の山から谷への最大の下落(%)
    pub max_dd_pct: f64,
    pub avg_pct: f64,
    pub best_pct: f64,
    pub worst_pct: f64,
}

impl Backtest {
    pub fn stats(&self) -> Stats {
        let closed: Vec<&Trade> = self.trades.iter().filter(|t| !t.open).collect();
        let last = self.equity.last().copied().unwrap_or(self.initial);
        let (mut gain, mut loss, mut wins) = (0.0, 0.0, 0);
        for t in &closed {
            if t.pnl > 0.0 {
                gain += t.pnl;
                wins += 1;
            } else {
                loss -= t.pnl;
            }
        }
        let (mut peak, mut dd) = (self.initial, 0.0f64);
        for e in &self.equity {
            peak = peak.max(*e);
            if peak > 0.0 {
                dd = dd.max((peak - e) / peak * 100.0);
            }
        }
        let n = closed.len();
        Stats {
            net: last - self.initial,
            net_pct: if self.initial > 0.0 { (last / self.initial - 1.0) * 100.0 } else { 0.0 },
            trades: n,
            wins,
            win_rate: if n > 0 { wins as f64 / n as f64 * 100.0 } else { 0.0 },
            profit_factor: if loss > 0.0 { gain / loss } else if gain > 0.0 { f64::INFINITY } else { 0.0 },
            max_dd_pct: dd,
            avg_pct: if n > 0 { closed.iter().map(|t| t.pct).sum::<f64>() / n as f64 } else { 0.0 },
            best_pct: closed.iter().map(|t| t.pct).fold(f64::NAN, f64::max),
            worst_pct: closed.iter().map(|t| t.pct).fold(f64::NAN, f64::min),
        }
    }
}

/// 建てる注文。stop も limit も無ければ成行(次の足の始値)
struct Entry {
    id: String,
    long: bool,
    qty: Option<f64>,
    stop: Option<f64>,
    limit: Option<f64>,
    /// 出した足の番号
    at: usize,
    /// strategy.order の注文。反対向きの建玉はその数量だけ減らし、同じ向きなら足す
    net: bool,
}

#[derive(Clone, Copy)]
enum Hit {
    /// strategy.exit の決まりで手じまう
    Exit,
    /// 注文(番号)
    Order(usize),
}

/// strategy.exit の決まり。from が空なら、どの建玉にも効く
struct ExitRule {
    id: String,
    from: String,
    stop: Option<f64>,
    limit: Option<f64>,
    /// 最後に出された足の番号
    at: usize,
    /// いまの建玉に効いているか(まだ約定していない注文のための決まりは false)
    live: bool,
}

/// 売買の帳簿。成行は「出した次の足の始値」で約定する。逆指値・指値は、足の高値・安値が届いたら約定。
/// 同じ足で両方に届いた場合は、不利な側(逆指値)を先に約定させる。足の途中で建てたものの指値の利食いは、
/// 建てたあとに必ず届いたと言えるときだけ約定させる。
struct Strat {
    initial: f64,
    /// 0: 資産の%  1: 数量を固定  2: 金額を固定
    qty_type: u8,
    qty_val: f64,
    /// 片道の手数料(割合)
    comm: f64,
    overlay: bool,
    pos: f64,
    avg: f64,
    /// いまの建玉を作った注文の名前
    pos_id: String,
    entry_i: usize,
    entry_t: i64,
    realized: f64,
    orders: Vec<Entry>,
    exits: Vec<ExitRule>,
    pend_close: bool,
    trades: Vec<Trade>,
    equity: Vec<f64>,
}

impl Strat {
    fn close(&mut self, price: f64, i: usize, t: i64, open: bool) {
        if self.pos == 0.0 {
            return;
        }
        self.close_part(self.pos.abs(), price, i, t, open);
    }

    /// 建玉のうち q だけを手じまう
    fn close_part(&mut self, q: f64, price: f64, i: usize, t: i64, open: bool) {
        let dir = self.pos.signum();
        let pnl = dir * q * (price - self.avg) - self.comm * q * (self.avg + price);
        self.trades.push(Trade { long: self.pos > 0.0, entry_i: self.entry_i, entry_t: self.entry_t, entry: self.avg, exit_i: i, exit_t: t, exit: price, qty: q, pnl, pct: pnl / (q * self.avg) * 100.0, open });
        if !open {
            self.realized += pnl;
            if q < self.pos.abs() {
                self.pos -= dir * q;
                return;
            }
            self.pos = 0.0;
            for x in &mut self.exits {
                x.live = false;
            }
            self.drop_exits();
        }
    }

    /// 効いている建玉も、待っている注文も無い決まりを捨てる。
    /// 注文より前に出された決まりは、前の建玉のものなので残さない
    fn drop_exits(&mut self) {
        let orders = &self.orders;
        self.exits.retain(|x| x.live || orders.iter().any(|o| (x.from.is_empty() || x.from == o.id) && x.at >= o.at));
    }

    /// 注文を約定させる。反対向きの建玉があれば、先に手じまう
    fn fill(&mut self, o: Entry, price: f64, i: usize, t: i64) {
        let same = self.pos != 0.0 && (self.pos > 0.0) == o.long;
        if same && !o.net {
            return;
        }
        // この注文のための決まりを、手じまいで消える前に取り分ける
        let mut mine: Vec<ExitRule> = Vec::new();
        for x in std::mem::take(&mut self.exits) {
            if (x.from.is_empty() || x.from == o.id) && x.at >= o.at { mine.push(x) } else { self.exits.push(x) }
        }
        if !o.net {
            self.close(price, i, t, false);
        }
        let mut q = o.qty.unwrap_or(match self.qty_type {
            0 => self.equity_at(price) * self.qty_val / 100.0 / price,
            1 => self.qty_val,
            _ => self.qty_val / price,
        });
        if !(q > 0.0) || !q.is_finite() {
            return;
        }
        let held = self.pos.abs();
        if same {
            self.avg = (self.avg * held + price * q) / (held + q);
            self.pos += if o.long { q } else { -q };
            for mut x in mine {
                x.live = true;
                self.exits.push(x);
            }
            return;
        }
        if held > 0.0 {
            // 差がごくわずかなら、ぴったり手じまう
            if q < held * (1.0 - 1e-9) {
                return self.close_part(q, price, i, t, false);
            }
            self.close(price, i, t, false);
            q -= held;
            if q <= held * 1e-9 {
                return;
            }
        }
        self.pos = if o.long { q } else { -q };
        self.avg = price;
        self.pos_id = o.id;
        self.entry_i = i;
        self.entry_t = t;
        for mut x in mine {
            x.live = true;
            self.exits.push(x);
        }
    }

    /// 足の計算の前に、前の足までに出ていた注文を約定させる
    fn before_bar(&mut self, i: usize, b: &Bar) {
        if std::mem::take(&mut self.pend_close) {
            self.close(b.o, i, b.t, false);
        }
        // 始値で約定するもの(成行と、始値ですでに届いている逆指値・指値)が先
        let mut k = 0;
        while k < self.orders.len() {
            let o = &self.orders[k];
            let now = match (o.stop, o.limit) {
                (None, None) => true,
                (Some(s), _) => if o.long { b.o >= s } else { b.o <= s },
                (_, Some(l)) => if o.long { b.o <= l } else { b.o >= l },
            };
            if now {
                let o = self.orders.remove(k);
                self.fill(o, b.o, i, b.t);
            } else {
                k += 1;
            }
        }
        // 残りは、足の途中で届いたものを、届く順に1つずつ。cur はいまの値段、
        // up / dn は「このあと必ず届く」と言える高値・安値(先に付いていたかもしれない高値では、利益を確定させない)
        let (mut cur, mut up, mut dn) = (b.o, b.h, b.l);
        while let Some((px, hit)) = self.next_hit(b, cur, up, dn) {
            if px < cur {
                up = b.c.max(px);
            } else if px > cur {
                dn = b.c.min(px);
            }
            cur = px;
            match hit {
                Hit::Exit => self.close(px, i, b.t, false),
                Hit::Order(k) => {
                    let o = self.orders.remove(k);
                    self.fill(o, px, i, b.t);
                }
            }
        }
        // 持っているのと同じ向きの注文は、届いても積み増さずに消える
        if self.pos != 0.0 {
            let long = self.pos > 0.0;
            self.orders.retain(|o| o.net || o.long != long || !o.stop.map(|s| if long { b.h >= s } else { b.l <= s }).or(o.limit.map(|l| if long { b.l <= l } else { b.h >= l })).unwrap_or(true));
        }
        self.drop_exits();
    }

    /// 足の途中で、次に届く注文か手じまい。届く順が分からないときは、不利な側(逆指値)を先にする
    fn next_hit(&self, b: &Bar, cur: f64, up: f64, dn: f64) -> Option<(f64, Hit)> {
        // (値段, 下へ動いて届くものか, 何が)
        let mut c: Vec<(f64, bool, Hit)> = Vec::new();
        // 逆指値は足の幅に入っていれば、指値は「このあと必ず届く」ときだけ、届いたとみなす
        let mut add = |buy: bool, stop: Option<f64>, limit: Option<f64>, hit: Hit| {
            if let Some(s) = stop {
                if buy && (b.h >= s || s <= cur) {
                    c.push((cur.max(s), false, hit));
                } else if !buy && (b.l <= s || s >= cur) {
                    c.push((cur.min(s), true, hit));
                }
            }
            if let Some(l) = limit {
                if buy && (dn <= l || l >= cur) {
                    c.push((cur.min(l), true, hit));
                } else if !buy && (up >= l || l <= cur) {
                    c.push((cur.max(l), false, hit));
                }
            }
        };
        let long = self.pos > 0.0;
        if self.pos != 0.0 {
            for x in self.exits.iter().filter(|x| x.live) {
                add(!long, x.stop, x.limit, Hit::Exit);
            }
        }
        for (k, o) in self.orders.iter().enumerate() {
            if self.pos == 0.0 || o.net || o.long != long {
                add(o.long, o.stop, o.limit, Hit::Order(k));
            }
        }
        // 持っているときは不利な側から。持っていないときは、先に出した注文の側から
        let down = if self.pos != 0.0 { if c.iter().any(|x| x.1 == long) { long } else { !long } } else { c.first()?.1 };
        c.into_iter().filter(|x| x.1 == down).reduce(|x, y| if if down { y.0 > x.0 } else { y.0 < x.0 } { y } else { x }).map(|x| (x.0, x.2))
    }

    /// 含み損益を入れた資産。建てたときの手数料は、手じまう前でも引いておく
    fn equity_at(&self, close: f64) -> f64 {
        self.realized + self.pos * (close - self.avg) - self.comm * self.pos.abs() * self.avg
    }
}

#[derive(Clone, Debug)]
pub struct Script {
    stmts: Vec<(Stmt, u32)>,
    funcs: HashMap<String, (Vec<String>, Expr)>,
}

pub fn compile(src: &str) -> Result<Script, String> {
    let toks = lex(src)?;
    let mut p = Parser { toks, pos: 0, next_id: 0, funcs: HashMap::new() };
    let mut stmts = Vec::new();
    loop {
        p.skip_newlines();
        match p.peek() {
            Tok::Eof => break,
            Tok::Indent | Tok::Dedent => return Err(format!("行 {}: 字下げが合っていません", p.line())),
            _ => {}
        }
        let ln = p.line();
        if let Some(s) = p.stmt()? {
            stmts.push((s, ln));
        }
        let after_block = p.pos > 0 && matches!(p.toks[p.pos - 1].0, Tok::Dedent);
        if !after_block && !matches!(p.peek(), Tok::Newline | Tok::Eof | Tok::Dedent) {
            return Err(format!("行 {}: 余分な記述があります({})", p.line(), tok_name(p.peek())));
        }
    }
    Ok(Script { stmts, funcs: p.funcs })
}

struct Var {
    val: Val,
    hist: Vec<f64>,
    set_bar: usize,
}

struct Interp<'a> {
    bars: &'a [Bar],
    funcs: &'a HashMap<String, (Vec<String>, Expr)>,
    overrides: &'a [f64],
    i: usize,
    vars: HashMap<String, Var>,
    frames: Vec<HashMap<String, Val>>,
    sites: Vec<Site>,
    site_map: HashMap<(u64, usize), usize>,
    prefix: u64,
    res: ScriptResult,
    plot_map: HashMap<(u64, usize), usize>,
    plot_colors: Vec<Vec<Rgba>>,
    input_map: HashMap<(u64, usize), usize>,
    once: HashMap<(u64, usize), ()>,
    bg: Option<Vec<Rgba>>,
    strat: Option<Strat>,
}

struct Args {
    pos: Vec<Val>,
    named: Vec<(String, Val)>,
}

impl Args {
    fn get(&self, idx: usize, name: &str) -> Option<&Val> {
        self.named.iter().find(|(k, _)| k == name).map(|(_, v)| v).or_else(|| self.pos.get(idx))
    }
    fn num(&self, idx: usize, name: &str) -> f64 {
        self.get(idx, name).map(|v| v.num()).unwrap_or(NAN)
    }
    fn num_or(&self, idx: usize, name: &str, d: f64) -> f64 {
        match self.get(idx, name) {
            Some(v) if !v.is_na() => v.num(),
            _ => d,
        }
    }
    /// 対応していない指定が書かれていたら、黙って無視せずに知らせる(値が「効果なし」と同じなら通す)
    fn reject(&self, func: &str, keys: &[(usize, &str, f64)]) -> Result<(), String> {
        for (idx, name, neutral) in keys {
            let used = match self.get(*idx, name) {
                None | Some(Val::Na) => false,
                Some(Val::Str(s)) => !s.is_empty(),
                Some(v) => !v.num().is_nan() && v.num() != *neutral,
            };
            if used {
                return Err(format!("{func}() の {name} にはまだ対応していません。この指定を消すと動きます"));
            }
        }
        Ok(())
    }
    fn len(&self, idx: usize, name: &str) -> usize {
        let n = self.num(idx, name);
        if n.is_nan() { 1 } else { n.max(1.0) as usize }
    }
    fn str(&self, idx: usize, name: &str) -> Option<String> {
        match self.get(idx, name) {
            Some(Val::Str(s)) => Some(s.clone()),
            _ => None,
        }
    }
    fn color(&self, idx: usize, name: &str) -> Option<Option<Rgba>> {
        match self.get(idx, name) {
            Some(Val::Color(c)) => Some(Some(*c)),
            Some(Val::Na) => Some(None),
            _ => None,
        }
    }
}

const COLORS: [(&str, Rgba); 17] = [
    ("red", [226, 88, 62, 255]),
    ("green", [79, 168, 139, 255]),
    ("blue", [63, 127, 191, 255]),
    ("orange", [232, 140, 48, 255]),
    ("yellow", [224, 190, 60, 255]),
    ("purple", [155, 127, 201, 255]),
    ("aqua", [63, 166, 184, 255]),
    ("teal", [50, 140, 130, 255]),
    ("lime", [130, 200, 90, 255]),
    ("fuchsia", [217, 119, 155, 255]),
    ("maroon", [140, 50, 50, 255]),
    ("navy", [40, 60, 120, 255]),
    ("olive", [130, 130, 60, 255]),
    ("gray", [140, 140, 140, 255]),
    ("silver", [190, 190, 190, 255]),
    ("white", [240, 236, 226, 255]),
    ("black", [24, 22, 20, 255]),
];

impl<'a> Interp<'a> {
    fn at(&self) -> At {
        At { n: self.bars.len(), i: self.i }
    }

    fn site(&mut self, id: usize) -> usize {
        let key = (self.prefix, id);
        if let Some(k) = self.site_map.get(&key) {
            return *k;
        }
        self.sites.push(Site::default());
        self.site_map.insert(key, self.sites.len() - 1);
        self.sites.len() - 1
    }

    fn builtin_series(&self, name: &str, i: usize) -> Option<f64> {
        let b = self.bars.get(i)?;
        Some(match name {
            "open" => b.o,
            "high" => b.h,
            "low" => b.l,
            "close" => b.c,
            "volume" => b.v,
            "hl2" => (b.h + b.l) / 2.0,
            "hlc3" => (b.h + b.l + b.c) / 3.0,
            "ohlc4" => (b.o + b.h + b.l + b.c) / 4.0,
            "hlcc4" => (b.h + b.l + b.c + b.c) / 4.0,
            "time" => b.t as f64,
            "bar_index" | "n" => i as f64,
            _ => return None,
        })
    }

    fn ident(&mut self, name: &str) -> Result<Val, String> {
        if let Some(v) = self.frames.last().and_then(|f| f.get(name)) {
            return Ok(v.clone());
        }
        if let Some(v) = self.vars.get(name) {
            // この足でまだ代入されていない普通の変数は、前の足の値ではなく「値なし」
            return Ok(v.val.clone());
        }
        if let Some(x) = self.builtin_series(name, self.i) {
            return Ok(Val::Num(x));
        }
        Ok(match name {
            "na" => Val::Na,
            "true" => Val::Bool(true),
            "false" => Val::Bool(false),
            "last_bar_index" => Val::Num(self.bars.len() as f64 - 1.0),
            "strategy.long" => Val::Str("long".into()),
            "strategy.short" => Val::Str("short".into()),
            "strategy.percent_of_equity" => Val::Str("percent".into()),
            "strategy.fixed" => Val::Str("fixed".into()),
            "strategy.cash" => Val::Str("cash".into()),
            "strategy.commission.percent" => Val::Str("percent".into()),
            "strategy.position_size" => Val::Num(self.strat.as_ref().map(|s| s.pos).unwrap_or(0.0)),
            "strategy.position_avg_price" => Val::Num(self.strat.as_ref().filter(|s| s.pos != 0.0).map(|s| s.avg).unwrap_or(NAN)),
            "strategy.equity" => Val::Num(self.strat.as_ref().map(|s| s.equity_at(self.bars[self.i].c)).unwrap_or(NAN)),
            "strategy.netprofit" => Val::Num(self.strat.as_ref().map(|s| s.realized - s.initial).unwrap_or(0.0)),
            "strategy.initial_capital" => Val::Num(self.strat.as_ref().map(|s| s.initial).unwrap_or(NAN)),
            "strategy.closedtrades" => Val::Num(self.strat.as_ref().map(|s| s.trades.len() as f64).unwrap_or(0.0)),
            "strategy.opentrades" => Val::Num(self.strat.as_ref().map(|s| (s.pos != 0.0) as i32 as f64).unwrap_or(0.0)),
            "barstate.islast" => Val::Bool(self.i + 1 == self.bars.len()),
            "barstate.isfirst" => Val::Bool(self.i == 0),
            "tr" | "ta.tr" => Val::Num(self.true_range(self.i)),
            "obv" | "ta.obv" | "vwap" | "ta.vwap" => {
                return Err(format!("'{name}' は obv() / vwap() のように括弧を付けて呼んでください"));
            }
            "plot.style_line" | "plot.style_linebr" | "plot.style_stepline" => Val::Str("line".into()),
            "plot.style_histogram" | "plot.style_columns" | "plot.style_area" => Val::Str("hist".into()),
            "plot.style_circles" | "plot.style_cross" => Val::Str("dots".into()),
            "location.abovebar" | "location.top" => Val::Str("above".into()),
            "location.belowbar" | "location.bottom" => Val::Str("below".into()),
            _ => {
                if let Some(c) = name.strip_prefix("color.") {
                    if let Some((_, rgba)) = COLORS.iter().find(|(k, _)| *k == c) {
                        return Ok(Val::Color(*rgba));
                    }
                }
                if name.starts_with("shape.") || name.starts_with("size.") || name.starts_with("hline.style") || name.starts_with("display.") {
                    return Ok(Val::Str(name.into()));
                }
                return Err(format!("変数 '{name}' が見つかりません"));
            }
        })
    }

    /// 足ごとに変わる値(close や ta.sma(…) など)を使った式か
    fn moves(&self, e: &Expr) -> bool {
        match e {
            Expr::Ident(n) => self.builtin_series(n, 0).is_some() || self.vars.contains_key(n),
            Expr::Unary(_, x) => self.moves(x),
            Expr::Binary(_, x, y) => self.moves(x) || self.moves(y),
            Expr::Ternary(x, y, z) => self.moves(x) || self.moves(y) || self.moves(z),
            Expr::Index { .. } | Expr::Call { .. } => true,
            _ => false,
        }
    }

    fn true_range(&self, i: usize) -> f64 {
        let b = &self.bars[i];
        if i == 0 {
            b.h - b.l
        } else {
            let pc = self.bars[i - 1].c;
            (b.h - b.l).max((b.h - pc).abs()).max((b.l - pc).abs())
        }
    }

    fn eval(&mut self, e: &Expr) -> Result<Val, String> {
        Ok(match e {
            Expr::Num(n) => Val::Num(*n),
            Expr::Str(s) => Val::Str(s.clone()),
            Expr::Color(c) => Val::Color(*c),
            Expr::Ident(name) => self.ident(name)?,
            Expr::Tuple(items) => Val::Tuple(items.iter().map(|x| self.eval(x)).collect::<Result<_, _>>()?),
            Expr::Unary(op, x) => {
                let v = self.eval(x)?;
                if *op == "not" { Val::Bool(!v.truthy()) } else { Val::Num(-v.num()) }
            }
            Expr::Ternary(c, a, b) => {
                if self.eval(c)?.truthy() { self.eval(a)? } else { self.eval(b)? }
            }
            Expr::Binary(op, l, r) => {
                let a = self.eval(l)?;
                // and / or も両方を計算する。片方を飛ばすと、ta.rsi などの続きの計算に穴があく
                let b = self.eval(r)?;
                if *op == "and" {
                    return Ok(Val::Bool(a.truthy() && b.truthy()));
                }
                if *op == "or" {
                    return Ok(Val::Bool(a.truthy() || b.truthy()));
                }
                if let (Val::Str(x), Val::Str(y), "+") = (&a, &b, *op) {
                    return Ok(Val::Str(format!("{x}{y}")));
                }
                if matches!(*op, "==" | "!=") && matches!((&a, &b), (Val::Str(_), Val::Str(_))) {
                    let same = matches!((&a, &b), (Val::Str(x), Val::Str(y)) if x == y);
                    return Ok(Val::Bool(same == (*op == "==")));
                }
                if let (Val::Color(x), Val::Color(y)) = (&a, &b) {
                    return Ok(Val::Bool((x == y) == (*op == "==")));
                }
                let (x, y) = (a.num(), b.num());
                match *op {
                    "+" => Val::Num(x + y),
                    "-" => Val::Num(x - y),
                    "*" => Val::Num(x * y),
                    "/" => Val::Num(x / y),
                    "%" => Val::Num(x % y),
                    "==" => Val::Bool(x == y),
                    "!=" => Val::Bool(x != y),
                    "<" => Val::Bool(x < y),
                    "<=" => Val::Bool(x <= y),
                    ">" => Val::Bool(x > y),
                    ">=" => Val::Bool(x >= y),
                    _ => return Err(format!("演算子 '{op}' は使えません")),
                }
            }
            Expr::Index { base, idx, id } => {
                let back = self.eval(idx)?.num();
                if back.is_nan() || back < 0.0 {
                    return Ok(Val::Num(NAN));
                }
                let back = back as usize;
                if let Expr::Ident(name) = &**base {
                    let local = self.frames.last().is_some_and(|f| f.contains_key(name.as_str()));
                    if !local {
                        if let Some(v) = self.vars.get(name.as_str()) {
                            return Ok(if back == 0 {
                                v.val.clone()
                            } else if self.i >= back {
                                Val::Num(v.hist[self.i - back])
                            } else {
                                Val::Num(NAN)
                            });
                        }
                        if self.builtin_series(name, 0).is_some() {
                            return Ok(Val::Num(if self.i >= back { self.builtin_series(name, self.i - back).unwrap_or(NAN) } else { NAN }));
                        }
                    }
                }
                let x = self.eval(base)?.num();
                let at = self.at();
                let k = self.site(*id);
                rec(&mut self.sites[k].a, at, x);
                Val::Num(if at.i >= back { self.sites[k].a[at.i - back] } else { NAN })
            }
            Expr::Call { name, args, id } => self.call(name, args, *id)?,
        })
    }

    fn call(&mut self, full: &str, arg_exprs: &[(Option<String>, Expr)], id: usize) -> Result<Val, String> {
        // 自作関数
        if let Some((params, body)) = self.funcs.get(full) {
            if params.len() != arg_exprs.len() {
                return Err(format!("{full}() の引数は {} 個です", params.len()));
            }
            let mut frame = HashMap::new();
            for (p, (_, e)) in params.iter().zip(arg_exprs) {
                frame.insert(p.clone(), self.eval(e)?);
            }
            if self.frames.len() > 40 {
                return Err("関数の呼び出しが深すぎます".into());
            }
            let saved = self.prefix;
            self.prefix = saved.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(id as u64 + 1);
            self.frames.push(frame);
            let r = self.eval(body);
            self.frames.pop();
            self.prefix = saved;
            return r;
        }
        let mut a = Args { pos: Vec::new(), named: Vec::new() };
        for (k, e) in arg_exprs {
            let v = self.eval(e)?;
            match k {
                Some(k) => a.named.push((k.clone(), v)),
                None => a.pos.push(v),
            }
        }
        let name = full.strip_prefix("ta.").or_else(|| full.strip_prefix("math.")).unwrap_or(full);
        let at = self.at();
        let i = self.i;
        let key = (self.prefix, id);
        let n = |x: f64| Ok(Val::Num(x));

        // 状態を持たない関数
        match name {
            "abs" => return n(a.num(0, "number").abs()),
            "sqrt" => return n(a.num(0, "number").sqrt()),
            "log" => return n(a.num(0, "number").ln()),
            "log10" => return n(a.num(0, "number").log10()),
            "exp" => return n(a.num(0, "number").exp()),
            "sign" => {
                let x = a.num(0, "number");
                return n(if x == 0.0 { 0.0 } else { x.signum() });
            }
            "round" => {
                let k = 10f64.powi(a.num_or(1, "precision", 0.0) as i32);
                return n((a.num(0, "number") * k).round() / k);
            }
            "floor" => return n(a.num(0, "number").floor()),
            "ceil" => return n(a.num(0, "number").ceil()),
            "pow" => return n(a.num(0, "base").powf(a.num(1, "exponent"))),
            "sin" => return n(a.num(0, "angle").sin()),
            "cos" => return n(a.num(0, "angle").cos()),
            "tan" => return n(a.num(0, "angle").tan()),
            "max" | "min" => {
                // どれかが「値なし」なら、結果も「値なし」
                let v: Vec<f64> = a.pos.iter().chain(a.named.iter().map(|(_, v)| v)).map(|v| v.num()).collect();
                if v.is_empty() || v.iter().any(|x| x.is_nan()) {
                    return n(NAN);
                }
                return n(v.into_iter().reduce(|x, y| if name == "max" { x.max(y) } else { x.min(y) }).unwrap_or(NAN));
            }
            "avg" => return n(a.pos.iter().map(|v| v.num()).sum::<f64>() / a.pos.len().max(1) as f64),
            "na" => return Ok(Val::Bool(a.get(0, "x").map(|v| v.is_na()).unwrap_or(true))),
            "nz" => {
                let v = a.get(0, "source").cloned().unwrap_or(Val::Na);
                return Ok(if v.is_na() { Val::Num(a.num_or(1, "replacement", 0.0)) } else { v });
            }
            "float" | "int" | "bool" => {
                let v = a.num(0, "x");
                return Ok(match name {
                    "int" => Val::Num(v.trunc()),
                    "bool" => Val::Bool(v != 0.0 && !v.is_nan()),
                    _ => Val::Num(v),
                });
            }
            "str.tostring" | "tostring" => return Ok(Val::Str(format!("{}", a.num(0, "value")))),
            "color.new" => {
                let Some(Some(c)) = a.color(0, "color") else { return Ok(Val::Na) };
                let t = a.num_or(1, "transp", 0.0).clamp(0.0, 100.0);
                return Ok(Val::Color([c[0], c[1], c[2], (255.0 * (1.0 - t / 100.0)) as u8]));
            }
            "color.rgb" => {
                let t = a.num_or(3, "transp", 0.0).clamp(0.0, 100.0);
                let ch = |k: usize, nm: &str| a.num(k, nm).clamp(0.0, 255.0) as u8;
                return Ok(Val::Color([ch(0, "red"), ch(1, "green"), ch(2, "blue"), (255.0 * (1.0 - t / 100.0)) as u8]));
            }
            "indicator" | "study" => {
                if i == 0 {
                    if let Some(t) = a.str(1, "shorttitle").or_else(|| a.str(0, "title")) {
                        self.res.name = t;
                    }
                    self.res.overlay = a.get(2, "overlay").map(|v| v.truthy()).unwrap_or(false);
                }
                return Ok(Val::Na);
            }
            "alertcondition" | "alert" | "barcolor" | "plotchar" | "plotarrow" | "label.new" | "line.new" | "box.new" | "table.new" => {
                return Ok(Val::Na);
            }
            "input" | "input.int" | "input.float" | "input.bool" | "input.source" | "input.string" | "input.color" | "input.price" | "input.timeframe" => {
                let def = a.get(0, "defval").cloned().unwrap_or(Val::Na);
                let is_bool = matches!(def, Val::Bool(_));
                // input(close) のように値動きを渡したものは、数の入力ではなく「どの値を使うか」
                let series = name == "input" && arg_exprs.iter().find(|(k, _)| k.as_deref() == Some("defval")).or(arg_exprs.first().filter(|(k, _)| k.is_none())).is_some_and(|(_, e)| self.moves(e));
                if series || name == "input.source" || !matches!(def, Val::Num(_) | Val::Bool(_)) || (name == "input" && a.pos.len() > 1 && matches!(a.pos[1], Val::Num(_))) {
                    return Ok(def);
                }
                let idx = match self.input_map.get(&key) {
                    Some(k) => *k,
                    None => {
                        let title = a.str(1, "title").unwrap_or_else(|| format!("入力{}", self.res.inputs.len() + 1));
                        self.res.inputs.push(InputDef { title, default: def.num(), is_bool, is_int: name == "input.int" });
                        self.input_map.insert(key, self.res.inputs.len() - 1);
                        self.res.inputs.len() - 1
                    }
                };
                let v = self.overrides.get(idx).copied().filter(|x| x.is_finite()).unwrap_or(def.num());
                return Ok(if is_bool { Val::Bool(v != 0.0) } else { Val::Num(v) });
            }
            "plot" => {
                let v = a.num(0, "series");
                let idx = match self.plot_map.get(&key) {
                    Some(k) => *k,
                    None => {
                        let nth = self.res.output.plots.len();
                        let kind = match a.str(4, "style").as_deref() {
                            Some("hist") => PlotKind::Histogram,
                            Some("dots") => PlotKind::Dots,
                            _ => PlotKind::Line,
                        };
                        let mut p = Plot::line(&a.str(1, "title").unwrap_or_else(|| format!("plot{}", nth + 1)), vec![NAN; at.n], crate::indicators::PALETTE[nth % 8]);
                        p.kind = kind;
                        p.width = a.num_or(3, "linewidth", 1.5) as f32;
                        p.offset = a.num_or(99, "offset", 0.0) as i32;
                        self.res.output.plots.push(p);
                        self.plot_colors.push(Vec::new());
                        self.plot_map.insert(key, nth);
                        nth
                    }
                };
                self.res.output.plots[idx].values[i] = v;
                if let Some(c) = a.color(2, "color") {
                    let base = self.res.output.plots[idx].color;
                    let pc = &mut self.plot_colors[idx];
                    if pc.len() != at.n {
                        *pc = vec![base; at.n];
                        if i == 0 {
                            if let Some(c) = c {
                                self.res.output.plots[idx].color = c;
                            }
                        }
                    }
                    pc[i] = c.unwrap_or([0, 0, 0, 0]);
                }
                return Ok(Val::Plot(idx));
            }
            "plotshape" => {
                let on = a.get(0, "series").map(|v| v.truthy()).unwrap_or(false);
                let idx = match self.plot_map.get(&key) {
                    Some(k) => *k,
                    None => {
                        let nth = self.res.output.plots.len();
                        let below = a.str(3, "location").as_deref() == Some("below");
                        let mut p = Plot::line(&a.str(1, "title").unwrap_or_else(|| format!("shape{}", nth + 1)), vec![NAN; at.n], crate::indicators::PALETTE[nth % 8]);
                        p.kind = if below { PlotKind::MarkBelow } else { PlotKind::MarkAbove };
                        if let Some(Some(c)) = a.color(4, "color") {
                            p.color = c;
                        }
                        self.res.output.plots.push(p);
                        self.plot_colors.push(Vec::new());
                        self.plot_map.insert(key, nth);
                        nth
                    }
                };
                let p = &mut self.res.output.plots[idx];
                p.values[i] = if !on { NAN } else if p.kind == PlotKind::MarkBelow { self.bars[i].l } else { self.bars[i].h };
                return Ok(Val::Na);
            }
            "hline" => {
                if self.once.insert(key, ()).is_none() {
                    let c = a.color(2, "color").flatten().unwrap_or([140, 140, 140, 255]);
                    self.res.output.hlines.push((a.num(0, "price"), c));
                }
                return Ok(Val::Na);
            }
            "fill" => {
                if self.once.insert(key, ()).is_none() {
                    if let (Some(Val::Plot(p1)), Some(Val::Plot(p2))) = (a.get(0, "plot1"), a.get(1, "plot2")) {
                        let c = a.color(2, "color").flatten().unwrap_or([140, 140, 140, 40]);
                        let c = if c[3] == 255 { [c[0], c[1], c[2], 40] } else { c };
                        self.res.output.fills.push((*p1, *p2, c));
                    }
                }
                return Ok(Val::Na);
            }
            "bgcolor" => {
                let c = a.color(0, "color").flatten().unwrap_or([0, 0, 0, 0]);
                let c = if c[3] == 255 { [c[0], c[1], c[2], 40] } else { c };
                self.bg.get_or_insert_with(|| vec![[0, 0, 0, 0]; at.n])[i] = c;
                return Ok(Val::Na);
            }
            _ => {}
        }
        match full {
            "strategy" => {
                if i == 0 {
                    if let Some(t) = a.str(1, "shorttitle").or_else(|| a.str(0, "title")) {
                        self.res.name = t;
                    }
                    let overlay = a.get(2, "overlay").map(|v| v.truthy()).unwrap_or(true);
                    self.res.overlay = overlay;
                    let initial = a.num_or(99, "initial_capital", 1_000_000.0);
                    let qty_type = match a.str(99, "default_qty_type").as_deref() {
                        Some("fixed") => 1,
                        Some("cash") => 2,
                        Some(_) => 0,
                        // 種類を書かずに数だけ書いたときは、Pine と同じく「数量」
                        None => a.get(99, "default_qty_value").is_some() as u8,
                    };
                    let qty_val = a.num_or(99, "default_qty_value", if qty_type == 0 { 100.0 } else { 1.0 });
                    let comm = a.num_or(99, "commission_value", 0.0) / 100.0;
                    self.strat = Some(Strat { initial, qty_type, qty_val, comm, overlay, pos: 0.0, avg: 0.0, entry_i: 0, entry_t: 0, realized: initial, pos_id: String::new(), orders: Vec::new(), exits: Vec::new(), pend_close: false, trades: Vec::new(), equity: Vec::new() });
                }
                a.reject(full, &[(99, "slippage", 0.0)])?;
                if a.num_or(99, "pyramiding", 0.0) > 1.0 {
                    return Err("pyramiding(積み増し)にはまだ対応していません。この指定を消すと動きます".into());
                }
                for k in ["process_orders_on_close", "calc_on_order_fills", "use_bar_magnifier"] {
                    if a.get(99, k).is_some_and(|v| v.truthy()) {
                        return Err(format!("strategy() の {k} にはまだ対応していません。この指定を消すと動きます"));
                    }
                }
                return Ok(Val::Na);
            }
            "strategy.entry" | "strategy.order" | "strategy.close" | "strategy.close_all" | "strategy.exit" | "strategy.cancel" | "strategy.cancel_all" => {
                let Some(st) = self.strat.as_mut() else {
                    return Err("売買の命令を使うには、最初に strategy(\"名前\") を書いてください".into());
                };
                if !a.get(99, "when").map(|v| v.truthy()).unwrap_or(true) {
                    return Ok(Val::Na);
                }
                let pick = |v: f64| Some(v).filter(|x| x.is_finite());
                match full {
                    "strategy.entry" | "strategy.order" => {
                        a.reject(full, &[(5, "oca_name", NAN)])?;
                        let oid = a.str(0, "id").unwrap_or_default();
                        let long = a.str(1, "direction").as_deref() != Some("short");
                        let qty = a.get(2, "qty").filter(|v| !v.is_na()).map(|v| v.num());
                        let (want_limit, want_stop) = (a.get(3, "limit").is_some(), a.get(4, "stop").is_some());
                        let (limit, stop) = (pick(a.num(3, "limit")), pick(a.num(4, "stop")));
                        if limit.is_some() && stop.is_some() {
                            return Err(format!("{full}() で limit と stop を同時に使う注文にはまだ対応していません"));
                        }
                        // 同じ名前の注文は、新しいもので置き換える
                        st.orders.retain(|o| o.id != oid);
                        // 値がまだ決まっていない逆指値・指値を、成行にしてしまわない
                        let ready = !(want_limit || want_stop) || limit.is_some() || stop.is_some();
                        // すでに同じ向きで持っているときは積み増さない
                        let net = full == "strategy.order";
                        if ready && (net || st.pos == 0.0 || (st.pos > 0.0) != long) {
                            st.orders.push(Entry { id: oid, long, qty, stop, limit, at: i, net });
                        }
                    }
                    "strategy.close" | "strategy.close_all" => {
                        a.reject(full, &[(99, "qty", NAN), (99, "qty_percent", 100.0)])?;
                        let all = full == "strategy.close_all";
                        if st.pos != 0.0 && (all || a.str(0, "id").is_none_or(|x| x == st.pos_id)) {
                            st.pend_close = true;
                        }
                    }
                    "strategy.exit" => {
                        a.reject(full, &[(2, "qty", NAN), (3, "qty_percent", 100.0), (4, "profit", NAN), (6, "loss", NAN), (8, "trail_price", NAN), (9, "trail_points", NAN), (10, "trail_offset", NAN)])?;
                        let (xid, from) = (a.str(0, "id").unwrap_or_default(), a.str(1, "from_entry").unwrap_or_default());
                        let hit = |id: &str| from.is_empty() || from == id;
                        let live = st.pos != 0.0 && hit(&st.pos_id);
                        let waiting = st.orders.iter().any(|o| hit(&o.id));
                        st.exits.retain(|x| !(x.id == xid && x.from == from));
                        let (limit, stop) = (pick(a.num(5, "limit")), pick(a.num(7, "stop")));
                        if (live || waiting) && (limit.is_some() || stop.is_some()) {
                            st.exits.push(ExitRule { id: xid, from, stop, limit, at: i, live });
                        }
                    }
                    "strategy.cancel" => {
                        let oid = a.str(0, "id").unwrap_or_default();
                        st.orders.retain(|o| o.id != oid);
                    }
                    _ => st.orders.clear(),
                }
                return Ok(Val::Na);
            }
            _ => {}
        }
        if full.starts_with("strategy.") {
            return Err(format!("{full}() にはまだ対応していません(使えるのは strategy.entry / close / close_all / exit)"));
        }
        if full.starts_with("request.") || full == "security" {
            return Err("request.security(他の銘柄・時間足の参照)にはまだ対応していません".into());
        }

        // 足をまたいで状態を持つ関数
        let k = self.site(id);
        let mut s = std::mem::take(&mut self.sites[k]);
        let bar = self.bars[i];
        let r: Result<Val, String> = (|| {
            Ok(match name {
                "sma" => Val::Num(s.sma(at, a.num(0, "source"), a.len(1, "length"))),
                "ema" => Val::Num(s.ema_n(at, a.num(0, "source"), a.len(1, "length"))),
                "rma" | "smma" => Val::Num(s.rma(at, a.num(0, "source"), a.len(1, "length"))),
                "wma" => Val::Num(s.wma(at, a.num(0, "source"), a.len(1, "length"))),
                "vwma" => {
                    let len = a.len(1, "length");
                    let pv = s.sub(0).sum(at, a.num(0, "source") * bar.v, len);
                    Val::Num(pv / s.sub(1).sum(at, bar.v, len))
                }
                "hma" => {
                    let (x, len) = (a.num(0, "source"), a.len(1, "length").max(2));
                    let d = 2.0 * s.sub(0).wma(at, x, len / 2) - s.sub(1).wma(at, x, len);
                    Val::Num(s.sub(2).wma(at, d, (len as f64).sqrt().floor() as usize))
                }
                "sum" => Val::Num(s.sum(at, a.num(0, "source"), a.len(1, "length"))),
                "dev" => {
                    // 平均からの離れ方(絶対値)の平均。標準偏差ではない
                    let len = a.len(1, "length");
                    rec(&mut s.a, at, a.num(0, "source"));
                    Val::Num(win(&s.a, i, len).map(|w| {
                        let m = w.iter().sum::<f64>() / len as f64;
                        w.iter().map(|x| (x - m).abs()).sum::<f64>() / len as f64
                    }).unwrap_or(NAN))
                }
                "stdev" => Val::Num(s.stdev(at, a.num(0, "source"), a.len(1, "length"))),
                "variance" => Val::Num(s.stdev(at, a.num(0, "source"), a.len(1, "length")).powi(2)),
                "highest" | "lowest" => {
                    // highest(length) は高値、lowest(length) は安値を見る
                    let (x, len) = if a.pos.len() + a.named.len() == 1 {
                        (if name == "highest" { bar.h } else { bar.l }, a.len(0, "length"))
                    } else {
                        (a.num(0, "source"), a.len(1, "length"))
                    };
                    Val::Num(if name == "highest" { s.highest(at, x, len) } else { s.lowest(at, x, len) })
                }
                "change" => Val::Num(s.change(at, a.num(0, "source"), a.num_or(1, "length", 1.0) as usize)),
                "mom" => Val::Num(s.change(at, a.num(0, "source"), a.len(1, "length"))),
                "roc" => {
                    let (x, len) = (a.num(0, "source"), a.len(1, "length"));
                    let ch = s.change(at, x, len);
                    Val::Num(100.0 * ch / (x - ch))
                }
                "rsi" => Val::Num(s.rsi(at, a.num(0, "source"), a.len(1, "length"))),
                "atr" => Val::Num(s.rma(at, self.true_range(i), a.len(0, "length"))),
                "cum" => {
                    let x = a.num(0, "source");
                    if !x.is_nan() {
                        s.acc += x;
                    }
                    Val::Num(s.acc)
                }
                "obv" => {
                    if i > 0 {
                        let pc = self.bars[i - 1].c;
                        s.acc += if bar.c > pc { bar.v } else if bar.c < pc { -bar.v } else { 0.0 };
                    }
                    Val::Num(s.acc)
                }
                "vwap" => {
                    let day = bar.t.div_euclid(86_400_000) as usize;
                    if !s.flag || s.cnt != day {
                        s.flag = true;
                        s.cnt = day;
                        s.acc = 0.0;
                        s.acc2 = 0.0;
                    }
                    let x = if a.get(0, "source").is_some() { a.num(0, "source") } else { (bar.h + bar.l + bar.c) / 3.0 };
                    if !x.is_nan() {
                        s.acc += x * bar.v;
                        s.acc2 += bar.v;
                    }
                    Val::Num(s.acc / s.acc2)
                }
                "crossover" | "crossunder" | "cross" => {
                    let (x, y) = (a.num(0, "source1"), a.num(1, "source2"));
                    let (px, py) = (Site::prev(&s.a, at, 1), Site::prev(&s.b, at, 1));
                    rec(&mut s.a, at, x);
                    rec(&mut s.b, at, y);
                    let over = x > y && px <= py;
                    let under = x < y && px >= py;
                    Val::Bool(match name {
                        "crossover" => over,
                        "crossunder" => under,
                        _ => over || under,
                    })
                }
                "rising" | "falling" => {
                    let (x, len) = (a.num(0, "source"), a.len(1, "length"));
                    rec(&mut s.a, at, x);
                    // いまの値が、前の len 本のどれよりも高い(低い)か。途中で下がっていてもよい
                    let ok = win(&s.a, i, len + 1).is_some_and(|w| w[..len].iter().all(|p| if name == "rising" { x > *p } else { x < *p }));
                    Val::Bool(ok)
                }
                "barssince" => {
                    if a.get(0, "condition").is_some_and(|v| v.truthy()) {
                        s.flag = true;
                        s.cnt = 0;
                    } else {
                        s.cnt += 1;
                    }
                    Val::Num(if s.flag { s.cnt as f64 } else { NAN })
                }
                "valuewhen" => {
                    // 条件が成り立ったときの値をためて、occurrence 回前のものを返す
                    if a.get(0, "condition").is_some_and(|v| v.truthy()) {
                        s.a.push(a.num(1, "source"));
                    }
                    let back = a.num_or(2, "occurrence", 0.0).max(0.0) as usize;
                    Val::Num(s.a.len().checked_sub(back + 1).map(|k| s.a[k]).unwrap_or(NAN))
                }
                "macd" => {
                    let x = a.num(0, "source");
                    let m = s.sub(0).ema_n(at, x, a.len(1, "fastlen")) - s.sub(1).ema_n(at, x, a.len(2, "slowlen"));
                    let sig = s.sub(2).ema_n(at, m, a.len(3, "siglen"));
                    Val::Tuple(vec![Val::Num(m), Val::Num(sig), Val::Num(m - sig)])
                }
                "bb" => {
                    let (x, len, mult) = (a.num(0, "series"), a.len(1, "length"), a.num_or(2, "mult", 2.0));
                    let m = s.sub(0).sma(at, x, len);
                    let sd = s.sub(1).stdev(at, x, len);
                    Val::Tuple(vec![Val::Num(m), Val::Num(m + mult * sd), Val::Num(m - mult * sd)])
                }
                "stoch" => {
                    let len = a.len(3, "length");
                    let hh = s.highest(at, a.num(1, "high"), len);
                    let ll = s.lowest(at, a.num(2, "low"), len);
                    Val::Num(if hh == ll { 50.0 } else { 100.0 * (a.num(0, "source") - ll) / (hh - ll) })
                }
                "cci" => {
                    let (x, len) = (a.num(0, "source"), a.len(1, "length"));
                    rec(&mut s.a, at, x);
                    Val::Num(match win(&s.a, i, len) {
                        Some(w) => {
                            let m = w.iter().sum::<f64>() / len as f64;
                            let dev = w.iter().map(|v| (v - m).abs()).sum::<f64>() / len as f64;
                            if dev == 0.0 { 0.0 } else { (x - m) / (0.015 * dev) }
                        }
                        None => NAN,
                    })
                }
                "mfi" => {
                    let (x, len) = (a.num(0, "series"), a.len(1, "length"));
                    let ch = s.change(at, x, 1);
                    let flow = x * bar.v;
                    let p = s.sub(0).sum(at, if ch.is_nan() { NAN } else if ch > 0.0 { flow } else { 0.0 }, len);
                    let q = s.sub(1).sum(at, if ch.is_nan() { NAN } else if ch < 0.0 { flow } else { 0.0 }, len);
                    Val::Num(if q == 0.0 { 100.0 } else { 100.0 - 100.0 / (1.0 + p / q) })
                }
                "linreg" => {
                    let (x, len) = (a.num(0, "source"), a.len(1, "length").max(2));
                    rec(&mut s.a, at, x);
                    Val::Num(match win(&s.a, i, len) {
                        Some(w) => {
                            let nf = len as f64;
                            let sx = (nf - 1.0) * nf / 2.0;
                            let sxx = (nf - 1.0) * nf * (2.0 * nf - 1.0) / 6.0;
                            let sy: f64 = w.iter().sum();
                            let sxy: f64 = w.iter().enumerate().map(|(k, y)| k as f64 * y).sum();
                            let slope = (nf * sxy - sx * sy) / (nf * sxx - sx * sx);
                            (sy - slope * sx) / nf + slope * (nf - 1.0 - a.num_or(2, "offset", 0.0))
                        }
                        None => NAN,
                    })
                }
                "supertrend" => {
                    let (factor, len) = (a.num_or(0, "factor", 3.0), a.len(1, "atrPeriod"));
                    let atr = s.sub(0).rma(at, self.true_range(i), len);
                    if atr.is_nan() {
                        Val::Tuple(vec![Val::Num(NAN), Val::Num(NAN)])
                    } else {
                        let mid = (bar.h + bar.l) / 2.0;
                        let (bu, bl) = (mid + factor * atr, mid - factor * atr);
                        let pc = if i > 0 { self.bars[i - 1].c } else { bar.c };
                        let first = s.cnt == 0;
                        s.acc = if first || bu < s.acc || pc > s.acc { bu } else { s.acc };
                        s.acc2 = if first || bl > s.acc2 || pc < s.acc2 { bl } else { s.acc2 };
                        let prev_up = if first { bar.c >= mid } else { s.flag };
                        s.flag = if prev_up { bar.c >= s.acc2 } else { bar.c > s.acc };
                        s.cnt = 1;
                        Val::Tuple(vec![Val::Num(if s.flag { s.acc2 } else { s.acc }), Val::Num(if s.flag { -1.0 } else { 1.0 })])
                    }
                }
                "dmi" => {
                    let (len, adx_len) = (a.len(0, "diLength"), a.len(1, "adxSmoothing"));
                    let (up, dn) = if i > 0 { (bar.h - self.bars[i - 1].h, self.bars[i - 1].l - bar.l) } else { (NAN, NAN) };
                    let pdm = if up.is_nan() { NAN } else if up > dn && up > 0.0 { up } else { 0.0 };
                    let mdm = if dn.is_nan() { NAN } else if dn > up && dn > 0.0 { dn } else { 0.0 };
                    let tr = s.sub(0).rma(at, self.true_range(i), len);
                    let plus = 100.0 * s.sub(1).rma(at, pdm, len) / tr;
                    let minus = 100.0 * s.sub(2).rma(at, mdm, len) / tr;
                    let dx = if plus + minus == 0.0 { 0.0 } else { 100.0 * (plus - minus).abs() / (plus + minus) };
                    Val::Tuple(vec![Val::Num(plus), Val::Num(minus), Val::Num(s.sub(3).rma(at, dx, adx_len))])
                }
                _ => return Err(format!("関数 '{full}' は使えません")),
            })
        })();
        self.sites[k] = s;
        r
    }

    fn set(&mut self, name: &str, v: Val) {
        if let Some(f) = self.frames.last_mut() {
            if f.contains_key(name) {
                f.insert(name.into(), v);
                return;
            }
        }
        let (n, i) = (self.bars.len(), self.i);
        let var = self.vars.entry(name.to_string()).or_insert_with(|| Var { val: Val::Na, hist: vec![NAN; n], set_bar: usize::MAX });
        var.val = v;
        var.set_bar = i;
    }

    fn exec(&mut self, stmts: &[(Stmt, u32)]) -> Result<(), String> {
        for (s, ln) in stmts {
            self.exec_one(s).map_err(|e| if e.starts_with("行 ") { e } else { format!("行 {ln}: {e}") })?;
        }
        Ok(())
    }

    fn exec_one(&mut self, s: &Stmt) -> Result<(), String> {
        match s {
            Stmt::Assign { name, expr, persist, reassign, op } => {
                if *persist && self.vars.contains_key(name.as_str()) {
                    return Ok(());
                }
                let mut v = self.eval(expr)?;
                if let Some(op) = op {
                    let cur = self.ident(name)?.num();
                    let x = v.num();
                    v = Val::Num(match *op {
                        "+" => cur + x,
                        "-" => cur - x,
                        "*" => cur * x,
                        _ => cur / x,
                    });
                }
                let _ = reassign;
                self.set(name, v);
            }
            Stmt::TupleAssign { names, expr } => {
                let Val::Tuple(items) = self.eval(expr)? else { return Err("右辺が複数の値を返していません".into()) };
                if items.len() < names.len() {
                    return Err(format!("値は {} 個ですが、受け取る変数が {} 個あります", items.len(), names.len()));
                }
                for (n, v) in names.iter().zip(items) {
                    self.set(n, v);
                }
            }
            Stmt::Expr(e) => {
                self.eval(e)?;
            }
            Stmt::If { cond, then, els } => {
                if self.eval(cond)?.truthy() { self.exec(then)? } else { self.exec(els)? }
            }
            Stmt::For { var, from, to, body } => {
                let (a, b) = (self.eval(from)?.num(), self.eval(to)?.num());
                if a.is_nan() || b.is_nan() {
                    return Ok(());
                }
                let (a, b) = (a as i64, b as i64);
                if (b - a).abs() > 5000 {
                    return Err("for の回数が多すぎます(5000回まで)".into());
                }
                let step = if b >= a { 1 } else { -1 };
                let mut k = a;
                loop {
                    self.set(var, Val::Num(k as f64));
                    self.exec(body)?;
                    if k == b {
                        break;
                    }
                    k += step;
                }
            }
        }
        Ok(())
    }
}

impl Script {
    /// 全部の足に対して実行する。inputs は input() の出現順の上書き値(NaN は既定値)。
    pub fn run(&self, bars: &[Bar], inputs: &[f64]) -> Result<ScriptResult, String> {
        let dummy = [Bar { t: 0, o: 1.0, h: 1.0, l: 1.0, c: 1.0, v: 0.0, buy: None }];
        let empty = bars.is_empty();
        let bars = if empty { &dummy[..] } else { bars };
        let mut it = Interp {
            bars,
            funcs: &self.funcs,
            overrides: inputs,
            i: 0,
            vars: HashMap::new(),
            frames: Vec::new(),
            sites: Vec::new(),
            site_map: HashMap::new(),
            prefix: 0,
            res: ScriptResult { name: "Script".into(), ..Default::default() },
            plot_map: HashMap::new(),
            plot_colors: Vec::new(),
            input_map: HashMap::new(),
            once: HashMap::new(),
            bg: None,
            strat: None,
        };
        for i in 0..bars.len() {
            it.i = i;
            if let Some(st) = it.strat.as_mut() {
                st.before_bar(i, &bars[i]);
            }
            // var で宣言していない変数は、足ごとに「まだ値なし」から始める
            for v in it.vars.values_mut() {
                if v.set_bar != usize::MAX && v.set_bar + 1 == i {
                    // 直前の足の値は hist に入っている。現在値はそのまま引き継ぐ(:= の再代入に必要)
                }
                let _ = v;
            }
            it.exec(&self.stmts)?;
            for v in it.vars.values_mut() {
                v.hist[i] = v.val.num();
            }
            if let Some(st) = it.strat.as_mut() {
                let e = st.equity_at(bars[i].c);
                st.equity.push(e);
            }
        }
        let mut res = it.res;
        if let Some(mut st) = it.strat.take().filter(|_| !empty) {
            let n = bars.len();
            // まだ持っている分は、最後の終値で評価した形で載せる
            st.close(bars[n - 1].c, n - 1, bars[n - 1].t, true);
            if st.overlay {
                // 売買した場所に印を付ける
                let mut marks = [vec![NAN; n], vec![NAN; n], vec![NAN; n], vec![NAN; n]];
                for t in &st.trades {
                    marks[if t.long { 0 } else { 1 }][t.entry_i] = if t.long { bars[t.entry_i].l } else { bars[t.entry_i].h };
                    if !t.open {
                        marks[if t.long { 2 } else { 3 }][t.exit_i] = if t.long { bars[t.exit_i].h } else { bars[t.exit_i].l };
                    }
                }
                let [a, b, c, d] = marks;
                for (name, values, kind, color) in [("買い", a, PlotKind::MarkBelow, [79, 168, 139, 255]), ("売り", b, PlotKind::MarkAbove, [214, 84, 62, 255]), ("買いの決済", c, PlotKind::MarkAbove, [150, 150, 150, 255]), ("売りの決済", d, PlotKind::MarkBelow, [150, 150, 150, 255])] {
                    if values.iter().any(|v| v.is_finite()) {
                        res.output.plots.push(Plot { name: name.into(), values, kind, color, colors: None, width: 1.0, offset: 0 });
                    }
                }
            }
            res.backtest = Some(Backtest { initial: st.initial, trades: st.trades, equity: st.equity, buy_hold_pct: (bars[n - 1].c / bars[0].c - 1.0) * 100.0, hold: bars.iter().map(|b| st.initial * b.c / bars[0].c).collect(), t0: bars[0].t, t1: bars[n - 1].t });
        }
        for (p, colors) in res.output.plots.iter_mut().zip(it.plot_colors) {
            if !colors.is_empty() && colors.iter().any(|c| *c != p.color) {
                p.colors = Some(colors);
            }
        }
        res.output.bg = it.bg;
        if empty {
            for p in &mut res.output.plots {
                p.values.clear();
                p.colors = None;
            }
            res.output.bg = None;
        }
        Ok(res)
    }
}

/// 売買の検証(strategy)の見本
pub const STRATEGY_EXAMPLE: (&str, &str) = (
    "MAクロス売買",
    r#"strategy("MAクロス売買", overlay=true, initial_capital=1000000, commission_value=0.1)
fast = input.int(20, "短期")
slow = input.int(50, "長期")
f = ta.sma(close, fast)
s = ta.sma(close, slow)
plot(f, "短期", color=color.orange)
plot(s, "長期")
// 短期が長期を上に抜けたら買い、下に抜けたら手じまい
if ta.crossover(f, s)
    strategy.entry("買い", strategy.long)
if ta.crossunder(f, s)
    strategy.close("買い")
"#,
);

pub const EXAMPLES: [(&str, &str); 4] = [
    (
        "EMAクロス",
        r#"indicator("EMAクロス", overlay=true)
fast = input.int(9, "短期")
slow = input.int(21, "長期")
f = ta.ema(close, fast)
s = ta.ema(close, slow)
plot(f, "短期EMA", color=color.orange)
plot(s, "長期EMA", color=color.blue)
plotshape(ta.crossover(f, s), "買い", location=location.belowbar, color=color.green)
plotshape(ta.crossunder(f, s), "売り", location=location.abovebar, color=color.red)
bgcolor(f > s ? color.new(color.green, 92) : color.new(color.red, 92))
"#,
    ),
    (
        "RSI + 移動平均",
        r#"indicator("RSI+MA")
len = input.int(14, "RSI期間")
ma = input.int(9, "MA期間")
r = ta.rsi(close, len)
plot(r, "RSI", color=color.purple)
plot(ta.sma(r, ma), "MA", color=color.yellow)
hline(70)
hline(30)
"#,
    ),
    (
        "ボリンジャー%Bと出来高急増",
        r#"indicator("BB %B")
len = input.int(20, "期間")
mult = input.float(2.0, "σ")
[mid, up, lo] = ta.bb(close, len, mult)
pb = (close - lo) / (up - lo)
spike = volume > ta.sma(volume, len) * 2
plot(pb, "%B", color = pb > 1 ? color.red : pb < 0 ? color.blue : color.gray)
hline(1)
hline(0)
bgcolor(spike ? color.new(color.yellow, 85) : na)
"#,
    ),
    (
        "トレーリングストップ(状態を持つ例)",
        r#"indicator("ATRトレーリング", overlay=true)
n = input.int(14, "ATR期間")
k = input.float(3.0, "倍率")
a = ta.atr(n) * k
var stop = close
up = close > stop[1]
if up
    stop := math.max(nz(stop[1], close - a), close - a)
else
    stop := math.min(nz(stop[1], close + a), close + a)
if ta.cross(close, stop[1])
    stop := close > stop[1] ? close - a : close + a
plot(stop, "ストップ", color = close > stop ? color.green : color.red, linewidth=2)
"#,
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ta;

    fn bars(n: usize) -> Vec<Bar> {
        (0..n)
            .map(|i| {
                let x = i as f64;
                let c = 100.0 + (x * 0.2).sin() * 8.0 + x * 0.05;
                Bar { t: i as i64 * 3_600_000, o: c - 0.4, h: c + 1.2, l: c - 1.1, c, v: 5.0 + (x * 0.5).cos().abs() * 9.0, buy: None }
            })
            .collect()
    }

    fn close_enough(a: &[f64], b: &[f64]) {
        assert_eq!(a.len(), b.len());
        for (i, (x, y)) in a.iter().zip(b).enumerate() {
            assert!((x.is_nan() && y.is_nan()) || (x - y).abs() < 1e-9, "足 {i}: {x} と {y}");
        }
    }

    #[test]
    fn matches_native_indicators() {
        let b = bars(300);
        let c: Vec<f64> = b.iter().map(|x| x.c).collect();
        let h: Vec<f64> = b.iter().map(|x| x.h).collect();
        let l: Vec<f64> = b.iter().map(|x| x.l).collect();
        let src = "plot(ta.sma(close, 10))\nplot(ta.ema(close, 12))\nplot(ta.rsi(close, 14))\n[m, s, hh] = ta.macd(close, 12, 26, 9)\nplot(hh)\nplot(ta.atr(14))\nplot(ta.wma(close, 9))\nplot(ta.stdev(close, 20))\nplot(ta.highest(high, 5) - ta.lowest(low, 5))";
        let r = compile(src).unwrap().run(&b, &[]).unwrap();
        let p = &r.output.plots;
        close_enough(&p[0].values, &ta::sma(&c, 10));
        close_enough(&p[1].values, &ta::ema(&c, 12));
        close_enough(&p[2].values, &ta::rsi(&c, 14));
        close_enough(&p[3].values, &ta::macd(&c, 12, 26, 9).2);
        close_enough(&p[4].values, &ta::atr(&h, &l, &c, 14));
        close_enough(&p[5].values, &ta::wma(&c, 9));
        close_enough(&p[6].values, &ta::stdev(&c, 20));
        let hl: Vec<f64> = ta::highest(&h, 5).iter().zip(&ta::lowest(&l, 5)).map(|(a, b)| a - b).collect();
        close_enough(&p[7].values, &hl);
    }

    #[test]
    fn history_state_functions_and_inputs() {
        let b = bars(50);
        let src = "indicator(\"T\", overlay=true)\nn = input.int(3, \"N\")\nvar total = 0.0\ntotal := total + 1\nprev = close[1]\ndbl(x) => ta.sma(x, n) * 2\nplot(total)\nplot(prev)\nplot(dbl(close) - dbl(open))\nx = 0\nfor k = 1 to 4\n    x := x + k\nif close > open\n    x := x * 2\nelse\n    x := -1\nplot(x)";
        let sc = compile(src).unwrap();
        let r = sc.run(&b, &[]).unwrap();
        assert!(r.overlay);
        assert_eq!(r.name, "T");
        assert_eq!(r.inputs, vec![InputDef { title: "N".into(), default: 3.0, is_bool: false, is_int: true }]);
        assert_eq!(r.output.plots[0].values[49], 50.0);
        assert!(r.output.plots[1].values[0].is_nan());
        assert_eq!(r.output.plots[1].values[10], b[9].c);
        // 同じ関数を2か所で呼んでも状態が混ざらない
        let c: Vec<f64> = b.iter().map(|x| x.c).collect();
        let o: Vec<f64> = b.iter().map(|x| x.o).collect();
        let want: Vec<f64> = ta::sma(&c, 3).iter().zip(&ta::sma(&o, 3)).map(|(a, b)| a * 2.0 - b * 2.0).collect();
        close_enough(&r.output.plots[2].values, &want);
        assert_eq!(r.output.plots[3].values[5], 20.0); // 陽線なので (1+2+3+4)*2
        // 入力の上書き
        let r2 = sc.run(&b, &[5.0]).unwrap();
        let want5: Vec<f64> = ta::sma(&c, 5).iter().zip(&ta::sma(&o, 5)).map(|(a, b)| a * 2.0 - b * 2.0).collect();
        close_enough(&r2.output.plots[2].values, &want5);
    }

    #[test]
    fn examples_compile_and_run() {
        let b = bars(200);
        let r = compile(STRATEGY_EXAMPLE.1).unwrap().run(&b, &[]).unwrap();
        assert_eq!(r.backtest.unwrap().equity.len(), b.len());
        compile(STRATEGY_EXAMPLE.1).unwrap().run(&[], &[]).unwrap();
        for (name, src) in EXAMPLES {
            let r = compile(src).unwrap_or_else(|e| panic!("{name}: {e}")).run(&b, &[]).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(!r.output.plots.is_empty(), "{name}");
            assert!(r.output.plots[0].values.iter().any(|v| v.is_finite()), "{name}");
            compile(src).unwrap().run(&[], &[]).unwrap();
        }
    }

    #[test]
    fn strategy_fills_next_open_and_stops() {
        // 終値: 10,10,12,12,9,9。3本目で買い注文 → 4本目の始値12で約定。逆指値10 → 5本目(安値9)で10で手じまい
        let mk = |t: i64, o: f64, h: f64, l: f64, c: f64| Bar { t, o, h, l, c, v: 1.0, buy: None };
        let bars = vec![mk(0, 10.0, 10.0, 10.0, 10.0), mk(1, 10.0, 10.0, 10.0, 10.0), mk(2, 10.0, 12.0, 10.0, 12.0), mk(3, 12.0, 12.5, 11.5, 12.0), mk(4, 11.0, 11.0, 9.0, 9.0), mk(5, 9.0, 9.0, 9.0, 9.0)];
        let src = "strategy(\"t\", initial_capital=1200, default_qty_type=strategy.fixed, default_qty_value=10)\nif close > close[1]\n    strategy.entry(\"L\", strategy.long)\nstrategy.exit(\"x\", \"L\", stop=10)\n";
        let r = compile(src).unwrap().run(&bars, &[]).unwrap();
        let bt = r.backtest.unwrap();
        assert_eq!(bt.trades.len(), 1);
        let t = &bt.trades[0];
        assert_eq!((t.entry_i, t.entry, t.exit_i, t.exit, t.open), (3, 12.0, 4, 10.0, false));
        assert!((t.pnl + 20.0).abs() < 1e-9);
        assert_eq!(bt.equity.len(), 6);
        assert!((bt.equity[5] - 1180.0).abs() < 1e-9);
        let s = bt.stats();
        assert_eq!((s.trades, s.wins), (1, 0));
        assert!((s.max_dd_pct - 20.0 / 1200.0 * 100.0).abs() < 1e-6);
        // 反対向きの注文は、手じまってから建て直す。最後まで持っている分は open として載る
        let src2 = "strategy(\"t\")\nif bar_index == 0\n    strategy.entry(\"L\", strategy.long)\nif bar_index == 2\n    strategy.entry(\"S\", strategy.short)\n";
        let bt2 = compile(src2).unwrap().run(&bars, &[]).unwrap().backtest.unwrap();
        assert_eq!(bt2.trades.len(), 2);
        assert!(bt2.trades[0].long && !bt2.trades[0].open && bt2.trades[0].exit == 12.0);
        assert!(!bt2.trades[1].long && bt2.trades[1].open);
        assert!(compile("strategy.entry(\"L\", strategy.long)").unwrap().run(&bars, &[]).is_err());
    }

    fn held(src: &str, n: usize) -> Vec<(bool, usize, usize)> {
        let b: Vec<Bar> = (0..n).map(|i| {
            let c = 100.0 + (i as f64 * 0.1).sin() * 10.0;
            Bar { t: i as i64 * 3_600_000, o: c - 0.2, h: c + 0.6, l: c - 0.7, c, v: 10.0, buy: None }
        }).collect();
        compile(src).unwrap().run(&b, &[]).unwrap().backtest.unwrap().trades.iter().map(|t| (t.long, t.entry_i, t.exit_i)).collect()
    }
    const CROSS: &str = "strategy(\"x\")\nf = ta.sma(close, 5)\ns = ta.sma(close, 20)\nup = ta.crossover(f, s)\ndn = ta.crossunder(f, s)\n";

    #[test]
    fn exits_belong_to_their_entry() {
        let plain = held(&format!("{CROSS}if up\n    strategy.entry(\"L\", strategy.long)\nif dn\n    strategy.entry(\"S\", strategy.short)\n"), 300);
        // 遠くの損切りは当たらない。買い用と売り用が互いを上書きすると、1本で閉じてしまう
        let far = held(&format!("{CROSS}if up\n    strategy.entry(\"L\", strategy.long)\nif dn\n    strategy.entry(\"S\", strategy.short)\nstrategy.exit(\"XL\", \"L\", stop=close-50)\nstrategy.exit(\"XS\", \"S\", stop=close+50)\n"), 300);
        assert!(plain.len() > 5);
        assert_eq!(plain, far);
        // 反転と同じ足で出した損切りも、新しい建玉に効く(必ず当たる値なので、建てた足で閉じる)
        let hit = held(&format!("{CROSS}if up\n    strategy.entry(\"L\", strategy.long)\n    strategy.exit(\"XL\", \"L\", stop=close+5)\nif dn\n    strategy.entry(\"S\", strategy.short)\n"), 300);
        let longs: Vec<_> = hit.iter().filter(|t| t.0).collect();
        assert!(!longs.is_empty() && longs.iter().all(|t| t.1 == t.2), "{longs:?}");
        // 名前の無い決まりが、次の反対向きの建玉に残らない
        let stale = held(&format!("{CROSS}if up\n    strategy.entry(\"L\", strategy.long)\n    strategy.exit(\"X\", stop=close-50)\nif dn\n    strategy.entry(\"S\", strategy.short)\n"), 300);
        assert_eq!(plain, stale);
        // 別の名前の close は、いまの建玉を閉じない
        let other = held(&format!("{CROSS}if up\n    strategy.entry(\"L\", strategy.long)\nif dn\n    strategy.entry(\"S\", strategy.short)\nif up\n    strategy.close(\"S\")\n"), 300);
        assert_eq!(plain, other);
    }

    #[test]
    fn stop_and_limit_entries() {
        let mk = |t: i64, o: f64, h: f64, l: f64, c: f64| Bar { t, o, h, l, c, v: 1.0, buy: None };
        let bars = vec![mk(0, 10.0, 10.0, 10.0, 10.0), mk(1, 10.0, 11.0, 9.5, 10.0), mk(2, 10.0, 13.0, 10.0, 12.5), mk(3, 12.0, 12.0, 11.0, 11.0), mk(4, 8.0, 9.0, 7.0, 8.0)];
        let run = |src: &str| compile(&format!("strategy(\"t\", default_qty_type=strategy.fixed, default_qty_value=1)\n{src}")).unwrap().run(&bars, &[]).unwrap().backtest.unwrap().trades;
        let t = run("if bar_index == 0\n    strategy.entry(\"L\", strategy.long, stop=12)\n");
        assert_eq!((t.len(), t[0].entry_i, t[0].entry), (1, 2, 12.0));
        // 届かなければ約定しない
        assert!(run("if bar_index == 0\n    strategy.entry(\"L\", strategy.long, stop=99)\n").is_empty());
        // 値が決まっていない逆指値は、成行にならない
        assert!(run("strategy.entry(\"L\", strategy.long, stop=na)\n").is_empty());
        // 指値は、窓を開けて下に始まれば始値で約定する
        let t = run("if bar_index == 2\n    strategy.entry(\"L\", strategy.long, limit=9)\n");
        assert_eq!((t[0].entry_i, t[0].entry), (4, 8.0));
        // 取り消した注文は約定しない
        assert!(run("if bar_index == 0\n    strategy.entry(\"L\", strategy.long, stop=12)\nif bar_index == 1\n    strategy.cancel(\"L\")\n").is_empty());
    }

    #[test]
    fn unsupported_options_are_reported() {
        let b = bars(5);
        for src in ["strategy(\"t\", slippage=2)", "strategy(\"t\", pyramiding=3)", "strategy(\"t\")\nstrategy.exit(\"x\", \"L\", trail_points=10)", "strategy(\"t\")\nstrategy.exit(\"x\", \"L\", qty_percent=50)", "strategy(\"t\")\nstrategy.exit(\"x\", \"L\", loss=50)"] {
            assert!(compile(src).unwrap().run(&b, &[]).is_err(), "{src}");
        }
        compile("strategy(\"t\", pyramiding=0, slippage=0)\nstrategy.exit(\"x\", \"L\", qty_percent=100, stop=1)").unwrap().run(&b, &[]).unwrap();
    }

    /// 1本目で出した注文が、2本目でどう約定するか: (買いか, 建値, 手じまいの値, まだ持っているか)
    fn second_bar(b: [f64; 4], first: &str) -> Vec<(bool, f64, f64, bool)> {
        let mk = |t: i64, [o, h, l, c]: [f64; 4]| Bar { t, o, h, l, c, v: 1.0, buy: None };
        let bars = [mk(0, [10.0; 4]), mk(1, b)];
        let src = format!("strategy(\"t\", default_qty_type=strategy.fixed, default_qty_value=1)\nif bar_index == 0\n    {}\n", first.replace('|', "\n    "));
        compile(&src).unwrap().run(&bars, &[]).unwrap().backtest.unwrap().trades.iter().map(|t| (t.long, t.entry, t.exit, t.open)).collect()
    }

    #[test]
    fn same_bar_exits_do_not_look_back() {
        let buy = "strategy.entry(\"L\", strategy.long, limit=9)|strategy.exit(\"x\", \"L\", limit=10.4)";
        // 始値10 → 高値10.5 → 安値8.9 の順だったかもしれないので、9 で買ったあと 10.4 で売れたことにはしない
        assert_eq!(second_bar([10.0, 10.5, 8.9, 9.2], buy), vec![(true, 9.0, 9.2, true)]);
        // 終値がその上なら、買ったあとに必ず通っている
        assert_eq!(second_bar([10.0, 10.6, 8.9, 10.5], buy), vec![(true, 9.0, 10.4, false)]);
        // 売りも同じ
        let sell = "strategy.entry(\"S\", strategy.short, limit=11)|strategy.exit(\"x\", \"S\", limit=9.6)";
        assert_eq!(second_bar([10.0, 11.1, 9.5, 10.8], sell), vec![(false, 11.0, 10.8, true)]);
        // 上抜けで買ったときの、その上の利食いは必ず通っている。損切りは不利な側なので当たったことにする
        assert_eq!(second_bar([10.0, 12.0, 9.8, 11.0], "strategy.entry(\"L\", strategy.long, stop=11)|strategy.exit(\"x\", \"L\", limit=11.5)"), vec![(true, 11.0, 11.5, false)]);
        assert_eq!(second_bar([10.0, 12.0, 9.8, 11.0], "strategy.entry(\"L\", strategy.long, stop=11)|strategy.exit(\"x\", \"L\", limit=11.5, stop=10)"), vec![(true, 11.0, 10.0, false)]);
    }

    #[test]
    fn own_exit_comes_before_a_farther_reversal() {
        let long = "strategy.entry(\"L\", strategy.long)|";
        // 10 で買い、損切り 9.5、8 で売りの逆指値。10 → 7 と下がれば、先に 9.5 で切れてから 8 で売る
        let t = second_bar([10.0, 10.0, 7.0, 7.0], &format!("{long}strategy.exit(\"x\", \"L\", stop=9.5)|strategy.entry(\"S\", strategy.short, stop=8)"));
        assert_eq!(t, vec![(true, 10.0, 9.5, false), (false, 8.0, 7.0, true)]);
        // 利食い 11、12 で売りの指値。13 まで上がれば、11 で利食ってから 12 で売る
        let t = second_bar([10.0, 13.0, 10.0, 12.5], &format!("{long}strategy.exit(\"x\", \"L\", limit=11)|strategy.entry(\"S\", strategy.short, limit=12)"));
        assert_eq!(t, vec![(true, 10.0, 11.0, false), (false, 12.0, 12.5, true)]);
        // 売りの注文の方が近ければ、そちらが先
        let t = second_bar([10.0, 10.0, 7.0, 7.0], &format!("{long}strategy.exit(\"x\", \"L\", stop=8)|strategy.entry(\"S\", strategy.short, stop=9)"));
        assert_eq!(t, vec![(true, 10.0, 9.0, false), (false, 9.0, 7.0, true)]);
    }

    #[test]
    fn commission_order_and_default_quantity() {
        let mk = |t: i64, c: f64| Bar { t, o: c, h: c, l: c, c, v: 1.0, buy: None };
        let bars: Vec<Bar> = (0..5).map(|i| mk(i, 100.0)).collect();
        let run = |src: &str| compile(src).unwrap().run(&bars, &[]).unwrap().backtest.unwrap();
        // 建てた時点で、片道の手数料は資産から引かれている
        let bt = run("strategy(\"t\", initial_capital=1000, default_qty_type=strategy.fixed, default_qty_value=5, commission_value=1)\nif bar_index == 0\n    strategy.entry(\"L\", strategy.long)\nif bar_index == 2\n    strategy.close(\"L\")\n");
        assert_eq!(bt.equity, vec![1000.0, 995.0, 995.0, 990.0, 990.0]);
        // strategy.order は差し引き: 10 買って 10 売ると、持ち高は無くなる。4 だけ売れば 6 残る
        let order = |sell: f64| run(&format!("strategy(\"t\")\nif bar_index == 0\n    strategy.order(\"a\", strategy.long, qty=10)\nif bar_index == 1\n    strategy.order(\"b\", strategy.short, qty={sell})\n")).trades.iter().map(|t| (t.long, t.qty, t.open)).collect::<Vec<_>>();
        assert_eq!(order(10.0), vec![(true, 10.0, false)]);
        assert_eq!(order(4.0), vec![(true, 4.0, false), (true, 6.0, true)]);
        assert_eq!(order(15.0), vec![(true, 10.0, false), (false, 5.0, true)]);
        // 種類を書かない default_qty_value は数量
        assert_eq!(run("strategy(\"t\", default_qty_value=10)\nstrategy.entry(\"L\", strategy.long)\n").trades[0].qty, 10.0);
    }

    #[test]
    fn pine_details() {
        let b = bars(60);
        let run = |src: &str, inputs: &[f64]| compile(src).unwrap().run(&b, inputs).unwrap();
        let p = run("d = \"a\"\nplot(d == \"a\" ? 1 : 0)\nplot(d != \"b\" ? 1 : 0)\nplot(strategy.long == strategy.short ? 1 : 0)\nplot(math.sign(0))\nplot(ta.linreg(close, 5, 1))\nplot(ta.linreg(close, 5))\nplot(ta.vwap(open))\nplot(ta.rising(close, 3) ? 1 : 0)", &[]).output.plots;
        assert_eq!((p[0].values[9], p[1].values[9], p[2].values[9], p[3].values[9]), (1.0, 1.0, 0.0, 0.0));
        let line = |k: usize| { let y: Vec<f64> = (0..5).map(|j| b[5 + j].c).collect(); let m = y.iter().sum::<f64>() / 5.0; let s = y.iter().enumerate().map(|(j, v)| (j as f64 - 2.0) * v).sum::<f64>() / 10.0; m + s * (k as f64 - 2.0) };
        assert!((p[4].values[9] - line(3)).abs() < 1e-9 && (p[5].values[9] - line(4)).abs() < 1e-9);
        assert!((p[6].values[0] - b[0].o).abs() < 1e-9);
        for i in 3..60 {
            assert_eq!(p[7].values[i] == 1.0, (1..4).all(|k| b[i].c > b[i - k].c), "{i}");
        }
        // input(close) は入力欄にならず、設定を開いても足ごとの値のまま
        let r = run("src = input(close, title=\"元\")\nn = input(3, \"期間\")\nplot(src)\nplot(n)", &[5.0]);
        assert_eq!((r.inputs.len(), r.output.plots[0].values[7], r.output.plots[1].values[7]), (1, b[7].c, 5.0));
    }

    #[test]
    fn stateful_calls_never_skip_bars() {
        let b = bars(300);
        let src = "indicator(\"t\")\nr = ta.rsi(close, 14)\nplot(close > 105 and r > 50 ? 1 : 0)\nplot(close > 105 and ta.rsi(close, 14) > 50 ? 1 : 0)\nplot(math.max(ta.sma(close, 20), ta.sma(close, 50)))\nplot(ta.valuewhen(bar_index % 10 == 0, bar_index, 1))\nplot(ta.dev(close, 4))\ne = na\nif bar_index % 2 == 0\n    e := ta.ema(close, 5)\nplot(e)";
        let p = compile(src).unwrap().run(&b, &[]).unwrap().output.plots;
        assert!(p[0].values.contains(&1.0));
        close_enough(&p[0].values, &p[1].values);
        assert!(p[2].values[..49].iter().all(|v| v.is_nan()) && p[2].values[49].is_finite());
        assert_eq!(p[3].values[25], 10.0);
        let w: Vec<f64> = b[6..10].iter().map(|x| x.c).collect();
        let m = w.iter().sum::<f64>() / 4.0;
        assert!((p[4].values[9] - w.iter().map(|x| (x - m).abs()).sum::<f64>() / 4.0).abs() < 1e-9);
        assert!(p[5].values[200].is_finite());
    }

    #[test]
    fn errors_have_line_numbers() {
        assert!(compile("x = (1 + \ny = 2").is_err());
        let e = compile("a = 1\nplot(foo(a))").unwrap().run(&bars(3), &[]).unwrap_err();
        assert!(e.starts_with("行 2"), "{e}");
        let e = compile("a = 1\nb = a +* 2").unwrap_err();
        assert!(e.starts_with("行 2"), "{e}");
    }
}
