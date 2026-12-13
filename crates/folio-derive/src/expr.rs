//! The `expr` mini-language: numbers, 'strings', true/false/null, identifiers (input names),
//! `+ - * /`, comparisons `== != < <= > >=`, `and or not`, parentheses.
//! Null propagates through arithmetic; comparisons with null are false.

use std::collections::HashMap;

use serde_json::{Value as Json, json};

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Num(f64),
    Str(String),
    Bool(bool),
    Null,
    Var(String),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Bin(Box<Expr>, Op, Box<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    Sym(&'static str),
}

fn lex(src: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch.is_ascii_digit()
            || (ch == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit()))
        {
            let s = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            let t: String = c[s..i].iter().collect();
            out.push(Tok::Num(
                t.parse().map_err(|_| format!("bad number '{t}'"))?,
            ));
        } else if ch.is_alphabetic() || ch == '_' {
            let s = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            out.push(Tok::Ident(c[s..i].iter().collect()));
        } else if ch == '\'' || ch == '"' {
            let q = ch;
            i += 1;
            let s = i;
            while i < c.len() && c[i] != q {
                i += 1;
            }
            if i >= c.len() {
                return Err("unterminated string".into());
            }
            out.push(Tok::Str(c[s..i].iter().collect()));
            i += 1;
        } else {
            let two: String = c[i..(i + 2).min(c.len())].iter().collect();
            let sym = ["==", "!=", "<=", ">=", "&&", "||"]
                .into_iter()
                .find(|s| *s == two);
            if let Some(s) = sym {
                out.push(Tok::Sym(s));
                i += 2;
            } else {
                let s = match ch {
                    '+' => "+",
                    '-' => "-",
                    '*' => "*",
                    '/' => "/",
                    '<' => "<",
                    '>' => ">",
                    '(' => "(",
                    ')' => ")",
                    '!' => "!",
                    '=' => "==",
                    _ => return Err(format!("unexpected character '{ch}'")),
                };
                out.push(Tok::Sym(s));
                i += 1;
            }
        }
    }
    Ok(out)
}

struct Parser {
    t: Vec<Tok>,
    i: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn is_word(&self, w: &str) -> bool {
        matches!(self.peek(), Some(Tok::Ident(s)) if s.eq_ignore_ascii_case(w))
    }
    fn is_sym(&self, s: &str) -> bool {
        matches!(self.peek(), Some(Tok::Sym(x)) if *x == s)
    }
    fn or(&mut self) -> Result<Expr, String> {
        let mut l = self.and()?;
        while self.is_word("or") || self.is_sym("||") {
            self.i += 1;
            l = Expr::Bin(Box::new(l), Op::Or, Box::new(self.and()?));
        }
        Ok(l)
    }
    fn and(&mut self) -> Result<Expr, String> {
        let mut l = self.not()?;
        while self.is_word("and") || self.is_sym("&&") {
            self.i += 1;
            l = Expr::Bin(Box::new(l), Op::And, Box::new(self.not()?));
        }
        Ok(l)
    }
    fn not(&mut self) -> Result<Expr, String> {
        if self.is_word("not") || self.is_sym("!") {
            self.i += 1;
            return Ok(Expr::Not(Box::new(self.not()?)));
        }
        self.cmp()
    }
    fn cmp(&mut self) -> Result<Expr, String> {
        let l = self.add()?;
        let op = match self.peek() {
            Some(Tok::Sym("==")) => Op::Eq,
            Some(Tok::Sym("!=")) => Op::Ne,
            Some(Tok::Sym("<")) => Op::Lt,
            Some(Tok::Sym("<=")) => Op::Le,
            Some(Tok::Sym(">")) => Op::Gt,
            Some(Tok::Sym(">=")) => Op::Ge,
            _ => return Ok(l),
        };
        self.i += 1;
        Ok(Expr::Bin(Box::new(l), op, Box::new(self.add()?)))
    }
    fn add(&mut self) -> Result<Expr, String> {
        let mut l = self.mul()?;
        loop {
            let op = if self.is_sym("+") {
                Op::Add
            } else if self.is_sym("-") {
                Op::Sub
            } else {
                return Ok(l);
            };
            self.i += 1;
            l = Expr::Bin(Box::new(l), op, Box::new(self.mul()?));
        }
    }
    fn mul(&mut self) -> Result<Expr, String> {
        let mut l = self.unary()?;
        loop {
            let op = if self.is_sym("*") {
                Op::Mul
            } else if self.is_sym("/") {
                Op::Div
            } else {
                return Ok(l);
            };
            self.i += 1;
            l = Expr::Bin(Box::new(l), op, Box::new(self.unary()?));
        }
    }
    fn unary(&mut self) -> Result<Expr, String> {
        if self.is_sym("-") {
            self.i += 1;
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        self.atom()
    }
    fn atom(&mut self) -> Result<Expr, String> {
        let t = self.peek().cloned().ok_or("unexpected end of expression")?;
        self.i += 1;
        Ok(match t {
            Tok::Num(n) => Expr::Num(n),
            Tok::Str(s) => Expr::Str(s),
            Tok::Ident(s) => match s.to_ascii_lowercase().as_str() {
                "true" => Expr::Bool(true),
                "false" => Expr::Bool(false),
                "null" => Expr::Null,
                _ => Expr::Var(s),
            },
            Tok::Sym("(") => {
                let e = self.or()?;
                if !self.is_sym(")") {
                    return Err("expected ')'".into());
                }
                self.i += 1;
                e
            }
            Tok::Sym(s) => return Err(format!("unexpected '{s}'")),
        })
    }
}

pub fn parse(src: &str) -> Result<Expr, String> {
    let mut p = Parser { t: lex(src)?, i: 0 };
    let e = p.or()?;
    if p.i != p.t.len() {
        return Err(format!("unexpected trailing input in '{src}'"));
    }
    Ok(e)
}

impl Expr {
    /// Variable names used.
    pub fn vars(&self, out: &mut Vec<String>) {
        match self {
            Expr::Var(v) if !out.contains(v) => out.push(v.clone()),
            Expr::Not(e) | Expr::Neg(e) => e.vars(out),
            Expr::Bin(a, _, b) => {
                a.vars(out);
                b.vars(out);
            }
            _ => {}
        }
    }

    pub fn eval(&self, env: &HashMap<String, Json>) -> Json {
        match self {
            Expr::Num(n) => json!(n),
            Expr::Str(s) => json!(s),
            Expr::Bool(b) => json!(b),
            Expr::Null => Json::Null,
            Expr::Var(v) => env.get(v).cloned().unwrap_or(Json::Null),
            Expr::Not(e) => match truthy(&e.eval(env)) {
                Some(b) => json!(!b),
                None => Json::Null,
            },
            Expr::Neg(e) => e
                .eval(env)
                .as_f64()
                .map(|n| json!(-n))
                .unwrap_or(Json::Null),
            Expr::Bin(a, op, b) => {
                let (x, y) = (a.eval(env), b.eval(env));
                match op {
                    Op::And => json!(truthy(&x) == Some(true) && truthy(&y) == Some(true)),
                    Op::Or => json!(truthy(&x) == Some(true) || truthy(&y) == Some(true)),
                    Op::Eq => json!(!x.is_null() && eq(&x, &y)),
                    Op::Ne => json!(!x.is_null() && !y.is_null() && !eq(&x, &y)),
                    Op::Lt | Op::Le | Op::Gt | Op::Ge => match (x.as_f64(), y.as_f64()) {
                        (Some(p), Some(q)) => json!(match op {
                            Op::Lt => p < q,
                            Op::Le => p <= q,
                            Op::Gt => p > q,
                            _ => p >= q,
                        }),
                        _ => match (x.as_str(), y.as_str()) {
                            (Some(p), Some(q)) => json!(match op {
                                Op::Lt => p < q,
                                Op::Le => p <= q,
                                Op::Gt => p > q,
                                _ => p >= q,
                            }),
                            _ => json!(false),
                        },
                    },
                    Op::Add | Op::Sub | Op::Mul | Op::Div => match (x.as_f64(), y.as_f64()) {
                        (Some(p), Some(q)) => {
                            let r = match op {
                                Op::Add => p + q,
                                Op::Sub => p - q,
                                Op::Mul => p * q,
                                _ if q == 0.0 => return Json::Null,
                                _ => p / q,
                            };
                            num(r)
                        }
                        _ => Json::Null,
                    },
                }
            }
        }
    }
}

/// Integral floats render as integers (`3`, not `3.0`).
pub fn num(r: f64) -> Json {
    if r.fract() == 0.0 && r.abs() < 9.0e15 {
        json!(r as i64)
    } else {
        json!(r)
    }
}

fn truthy(v: &Json) -> Option<bool> {
    match v {
        Json::Bool(b) => Some(*b),
        Json::Number(n) => Some(n.as_f64() != Some(0.0)),
        Json::Null => None,
        Json::String(s) => Some(!s.is_empty()),
        _ => Some(true),
    }
}

fn eq(x: &Json, y: &Json) -> bool {
    match (x.as_f64(), y.as_f64()) {
        (Some(p), Some(q)) => p == q,
        _ => x == y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(src: &str, env: &[(&str, Json)]) -> Json {
        let env = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        parse(src).unwrap().eval(&env)
    }

    #[test]
    fn precedence_nulls_and_errors() {
        assert_eq!(ev("1 + 2 * 3 >= 7 and not false", &[]), json!(true));
        assert_eq!(ev("(rooms - 1) / 2", &[("rooms", json!(5))]), json!(2));
        assert_eq!(ev("rooms >= 3", &[]), json!(false));
        assert_eq!(
            ev(
                "status == 'cancelled' or x > 1",
                &[("status", json!("cancelled"))]
            ),
            json!(true)
        );
        assert_eq!(ev("a / 0", &[("a", json!(1))]), Json::Null);
        assert!(parse("1 +").is_err());
        assert!(parse("a b").is_err());
        assert!(parse("drop()").is_err());
    }
}
