//! Arithmetic part of the quick card: tokenizer and a small precedence parser (no `eval`).

use anyhow::{bail, Result};

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Op(char),
    LParen,
    RParen,
    Pct,
    Sqrt,
}

fn tokenize(q: &str) -> Result<Vec<Tok>> {
    let mut s = q.to_owned();
    for (from, to) in [
        (" percent of ", "% * "),
        ("% of ", "% * "),
        (" percent", "%"),
        (" plus ", " + "),
        (" minus ", " - "),
        (" times ", " * "),
        (" multiplied by ", " * "),
        (" divided by ", " / "),
        (" over ", " / "),
        (" to the power of ", " ^ "),
        (" power ", " ^ "),
        ("×", "*"),
        ("÷", "/"),
        ("squared", "^2"),
        ("cubed", "^3"),
        ("square root of ", "sqrt "),
    ] {
        s = s.replace(from, to);
    }
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            ' ' => i += 1,
            '0'..='9' | '.' => {
                let st = i;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    i += 1;
                }
                // "1,5" decimal comma, "1,000" thousands: a comma between digits
                let mut text: String = chars[st..i].iter().collect();
                while i + 1 < chars.len() && chars[i] == ',' && chars[i + 1].is_ascii_digit() {
                    let st2 = i + 1;
                    i += 1;
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                    let part: String = chars[st2..i].iter().collect();
                    if part.len() == 3 && !text.contains('.') {
                        text.push_str(&part)
                    } else {
                        text.push('.');
                        text.push_str(&part)
                    }
                }
                out.push(Tok::Num(
                    text.parse()
                        .map_err(|_| anyhow::anyhow!("bad number {text}"))?,
                ));
            }
            '+' | '-' | '*' | '/' | '^' => {
                out.push(Tok::Op(c));
                i += 1;
            }
            'x' if out
                .last()
                .is_some_and(|t| matches!(t, Tok::Num(_) | Tok::RParen | Tok::Pct)) =>
            {
                out.push(Tok::Op('*'));
                i += 1;
            }
            '(' => {
                out.push(Tok::LParen);
                i += 1;
            }
            ')' => {
                out.push(Tok::RParen);
                i += 1;
            }
            '%' => {
                out.push(Tok::Pct);
                i += 1;
            }
            's' if chars[i..].iter().collect::<String>().starts_with("sqrt") => {
                out.push(Tok::Sqrt);
                i += 4;
            }
            _ => bail!("I do not understand \"{c}\""),
        }
        if out.len() > 100 {
            bail!("that is too long");
        }
    }
    Ok(out)
}

struct P {
    t: Vec<Tok>,
    i: usize,
    depth: u32,
}

#[derive(Clone, Copy)]
struct Val {
    v: f64,
    pct: bool,
}

impl P {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn expr(&mut self) -> Result<Val> {
        let mut l = self.term()?;
        while let Some(Tok::Op(op @ ('+' | '-'))) = self.peek().cloned() {
            self.i += 1;
            let r = self.term()?;
            // "80 + 15%" = 80 + 15% of 80
            let rv = if r.pct { l.v * r.v } else { r.v };
            l = Val {
                v: if op == '+' { l.v + rv } else { l.v - rv },
                pct: false,
            };
        }
        Ok(l)
    }
    fn term(&mut self) -> Result<Val> {
        let mut l = self.power()?;
        while let Some(Tok::Op(op @ ('*' | '/'))) = self.peek().cloned() {
            self.i += 1;
            let r = self.power()?;
            if op == '/' && r.v == 0.0 {
                bail!("dividing by zero");
            }
            l = Val {
                v: if op == '*' { l.v * r.v } else { l.v / r.v },
                pct: false,
            };
        }
        Ok(l)
    }
    fn power(&mut self) -> Result<Val> {
        let base = self.unary()?;
        if let Some(Tok::Op('^')) = self.peek() {
            self.i += 1;
            let exp = self.power()?;
            let v = base.v.powf(exp.v);
            anyhow::ensure!(v.is_finite(), "that number is too big");
            return Ok(Val { v, pct: false });
        }
        Ok(base)
    }
    fn unary(&mut self) -> Result<Val> {
        match self.peek() {
            Some(Tok::Op('-')) => {
                self.i += 1;
                let v = self.unary()?;
                Ok(Val {
                    v: -v.v,
                    pct: v.pct,
                })
            }
            Some(Tok::Op('+')) => {
                self.i += 1;
                self.unary()
            }
            _ => self.postfix(),
        }
    }
    fn postfix(&mut self) -> Result<Val> {
        let p = self.primary()?;
        if let Some(Tok::Pct) = self.peek() {
            self.i += 1;
            return Ok(Val {
                v: p.v / 100.0,
                pct: true,
            });
        }
        Ok(p)
    }
    fn primary(&mut self) -> Result<Val> {
        self.depth += 1;
        anyhow::ensure!(self.depth < 40, "too many brackets");
        let r = match self.t.get(self.i).cloned() {
            Some(Tok::Num(n)) => {
                self.i += 1;
                Ok(Val { v: n, pct: false })
            }
            Some(Tok::LParen) => {
                self.i += 1;
                let v = self.expr()?;
                anyhow::ensure!(
                    matches!(self.peek(), Some(Tok::RParen)),
                    "a bracket is not closed"
                );
                self.i += 1;
                Ok(Val { v: v.v, pct: false })
            }
            Some(Tok::Sqrt) => {
                self.i += 1;
                let v = self.unary()?;
                anyhow::ensure!(v.v >= 0.0, "the square root of a negative number");
                Ok(Val {
                    v: v.v.sqrt(),
                    pct: false,
                })
            }
            _ => bail!("something is missing"),
        };
        self.depth -= 1;
        r
    }
}

/// Evaluate an arithmetic expression.
pub fn calc(q: &str) -> Result<f64> {
    let t = tokenize(q.trim().trim_end_matches('='))?;
    anyhow::ensure!(!t.is_empty(), "there is nothing to calculate");
    let mut p = P { t, i: 0, depth: 0 };
    let v = p.expr()?;
    anyhow::ensure!(p.i == p.t.len(), "I could not read all of it");
    anyhow::ensure!(v.v.is_finite(), "that number is too big");
    Ok(v.v)
}
