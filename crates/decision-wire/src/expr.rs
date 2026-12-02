//! The closed expression language: numbers, names, `+ - * /`, comparisons, and a
//! few calls. Parsed by hand-written recursive descent, then compiled against a
//! name resolver into a slot-indexed tree evaluated one column at a time.

mod compile;
mod eval;
#[cfg(test)]
mod tests;

pub use compile::{CallSet, Compiled, GoalCall, compile};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmpOp {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

/// A name, optionally scoped: `unmet`, `action.ship`.
#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    pub scope: Option<String>,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Num(f64),
    Ref(Path),
    Neg(Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    Cmp(CmpOp, Box<Expr>, Box<Expr>),
    /// `name(args)`; `name` may be dotted (`in_transit.arrive`).
    Call(String, Vec<Expr>),
}

/// `ExprError::at` when the offset is not known (compile errors: the tree keeps no offsets).
pub const AT_UNKNOWN: usize = usize::MAX;

/// A parse or compile refusal. `at` is a byte offset into `expr`, or [`AT_UNKNOWN`].
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("expression `{expr}`: {why}{}", at_suffix(*.at))]
pub struct ExprError {
    pub expr: String,
    pub at: usize,
    pub why: String,
}

fn at_suffix(at: usize) -> String {
    match at {
        AT_UNKNOWN => String::new(),
        at => format!(" (at byte {at})"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Ident,
    Op(&'static str),
    End,
}

/// Nesting limit for parentheses and unary minus; deeper input would overflow the stack.
const MAX_DEPTH: usize = 64;

/// Limit on the depth of the built tree, which operator chains grow without recursion.
const MAX_TREE_DEPTH: usize = 512;

struct Parser<'a> {
    src: &'a str,
    toks: Vec<(Tok, usize, usize)>,
    pos: usize,
    depth: usize,
    /// Tree depth of the expression most recently built.
    last: usize,
}

/// Parse an expression. Comparisons are non-associative.
pub fn parse(src: &str) -> Result<Expr, ExprError> {
    let err = |at: usize, why: &str| ExprError {
        expr: src.into(),
        at,
        why: why.into(),
    };
    let toks = lex(src).map_err(|(at, why)| err(at, &why))?;
    let mut p = Parser {
        src,
        toks,
        pos: 0,
        depth: 0,
        last: 0,
    };
    let e = p.comparison()?;
    match p.peek() {
        Tok::End => Ok(e),
        _ => Err(p.fail("expected end of expression")),
    }
}

type Lexed = (Tok, usize, usize);

fn lex(src: &str) -> Result<Vec<Lexed>, (usize, String)> {
    let b = src.as_bytes();
    let (mut i, mut out) = (0, Vec::new());
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let tok = lex_one(src, i)?;
        i = tok.2;
        out.push(tok);
    }
    out.push((Tok::End, src.len(), src.len()));
    Ok(out)
}

/// The token starting at `start` (not whitespace).
fn lex_one(src: &str, start: usize) -> Result<Lexed, (usize, String)> {
    let b = src.as_bytes();
    let c = b[start];
    let digit_next = b.get(start + 1).is_some_and(u8::is_ascii_digit);
    if c.is_ascii_digit() || (c == b'.' && digit_next) {
        let end = run_end(b, start, |c| c.is_ascii_digit() || c == b'.');
        let v = src[start..end]
            .parse::<f64>()
            .map_err(|_| (start, format!("bad number `{}`", &src[start..end])))?;
        return Ok((Tok::Num(v), start, end));
    }
    if c.is_ascii_alphabetic() || c == b'_' {
        let end = run_end(b, start, |c| {
            c.is_ascii_alphanumeric() || c == b'_' || c == b'.'
        });
        return Ok((Tok::Ident, start, end));
    }
    let op = lex_op(src, start)?;
    Ok((Tok::Op(op), start, start + op.len()))
}

/// The end of the run of bytes from `start` that `keep` accepts.
fn run_end(b: &[u8], start: usize, keep: impl Fn(u8) -> bool) -> usize {
    (start..b.len()).find(|&i| !keep(b[i])).unwrap_or(b.len())
}

/// The operator at `i`: a two-character one first, else one character.
fn lex_op(src: &str, i: usize) -> Result<&'static str, (usize, String)> {
    let two = src.get(i..i + 2).unwrap_or("");
    let op = ["<=", ">=", "==", "!="].into_iter().find(|o| *o == two);
    let one = ["+", "-", "*", "/", "(", ")", ",", "<", ">"]
        .into_iter()
        .find(|o| src[i..].starts_with(o));
    op.or(one).ok_or_else(|| {
        let c = src[i..].chars().next().unwrap_or('?');
        (i, format!("unexpected character `{c}`"))
    })
}

impl Parser<'_> {
    fn peek(&self) -> Tok {
        self.toks[self.pos].0
    }

    fn fail(&self, why: &str) -> ExprError {
        self.fail_at(self.toks[self.pos].1, why)
    }

    fn fail_at(&self, at: usize, why: &str) -> ExprError {
        ExprError {
            expr: self.src.into(),
            at,
            why: why.into(),
        }
    }

    fn eat(&mut self, op: &'static str) -> bool {
        let hit = self.peek() == Tok::Op(op);
        self.pos += usize::from(hit);
        hit
    }

    fn expect(&mut self, op: &'static str) -> Result<(), ExprError> {
        if self.eat(op) {
            Ok(())
        } else {
            Err(self.fail(&format!("expected `{op}`")))
        }
    }

    fn nested<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, ExprError>,
    ) -> Result<T, ExprError> {
        if self.depth >= MAX_DEPTH {
            return Err(self.fail("expression nested too deeply"));
        }
        self.depth += 1;
        let r = f(self);
        self.depth -= 1;
        r
    }

    /// Depth of a node whose deepest child has depth `child`; refuses past the limit.
    fn grow(&self, child: usize) -> Result<usize, ExprError> {
        if child >= MAX_TREE_DEPTH {
            return Err(self.fail("expression nested too deeply"));
        }
        Ok(child + 1)
    }

    fn comparison(&mut self) -> Result<Expr, ExprError> {
        self.nested(Self::comparison_inner)
    }

    fn comparison_inner(&mut self) -> Result<Expr, ExprError> {
        let lhs = self.additive()?;
        let Some(op) = self.cmp_op() else {
            return Ok(lhs);
        };
        let l = self.last;
        let rhs = self.additive()?;
        self.last = self.grow(l.max(self.last))?;
        if self.cmp_op().is_some() {
            self.pos -= 1;
            return Err(
                self.fail("comparison is non-associative; use parentheses or separate conditions")
            );
        }
        Ok(Expr::Cmp(op, Box::new(lhs), Box::new(rhs)))
    }

    fn cmp_op(&mut self) -> Option<CmpOp> {
        let Tok::Op(o) = self.peek() else { return None };
        let op = match o {
            "<" => CmpOp::Lt,
            "<=" => CmpOp::Le,
            ">" => CmpOp::Gt,
            ">=" => CmpOp::Ge,
            "==" => CmpOp::Eq,
            "!=" => CmpOp::Ne,
            _ => return None,
        };
        self.pos += 1;
        Some(op)
    }

    fn additive(&mut self) -> Result<Expr, ExprError> {
        let mut lhs = self.term()?;
        loop {
            let op = if self.eat("+") {
                BinOp::Add
            } else if self.eat("-") {
                BinOp::Sub
            } else {
                return Ok(lhs);
            };
            let l = self.last;
            let rhs = self.term()?;
            self.last = self.grow(l.max(self.last))?;
            lhs = Expr::Bin(op, Box::new(lhs), Box::new(rhs));
        }
    }

    fn term(&mut self) -> Result<Expr, ExprError> {
        let mut lhs = self.unary()?;
        loop {
            let op = if self.eat("*") {
                BinOp::Mul
            } else if self.eat("/") {
                BinOp::Div
            } else {
                return Ok(lhs);
            };
            let l = self.last;
            let rhs = self.unary()?;
            self.last = self.grow(l.max(self.last))?;
            lhs = Expr::Bin(op, Box::new(lhs), Box::new(rhs));
        }
    }

    fn unary(&mut self) -> Result<Expr, ExprError> {
        self.nested(Self::unary_inner)
    }

    fn unary_inner(&mut self) -> Result<Expr, ExprError> {
        if self.eat("-") {
            let inner = self.unary()?;
            self.last = self.grow(self.last)?;
            Ok(Expr::Neg(Box::new(inner)))
        } else {
            self.atom()
        }
    }

    fn atom(&mut self) -> Result<Expr, ExprError> {
        let (tok, start, end) = self.toks[self.pos];
        match tok {
            Tok::Num(v) => {
                self.pos += 1;
                self.last = 1;
                Ok(Expr::Num(v))
            }
            Tok::Op("(") => {
                self.pos += 1;
                let e = self.comparison()?;
                self.expect(")")?;
                Ok(e)
            }
            Tok::Ident => {
                self.pos += 1;
                let name = &self.src[start..end];
                if self.eat("(") {
                    self.call(name)
                } else {
                    self.last = 1;
                    self.path(name, start)
                }
            }
            Tok::End => Err(self.fail("expected an expression, found end of input")),
            Tok::Op(o) => Err(self.fail(&format!("expected an expression, found `{o}`"))),
        }
    }

    fn call(&mut self, name: &str) -> Result<Expr, ExprError> {
        let mut args = Vec::new();
        let mut deepest = 0;
        if !self.eat(")") {
            loop {
                args.push(self.comparison()?);
                deepest = deepest.max(self.last);
                if self.eat(")") {
                    break;
                }
                self.expect(",")?;
            }
        }
        self.last = self.grow(deepest)?;
        Ok(Expr::Call(name.into(), args))
    }

    fn path(&self, text: &str, at: usize) -> Result<Expr, ExprError> {
        let parts: Vec<&str> = text.split('.').collect();
        if parts.len() > 2 || parts.iter().any(|p| p.is_empty()) {
            return Err(self.fail_at(
                at,
                &format!("bad name `{text}`; expected `name` or `scope.name`"),
            ));
        }
        let (scope, name) = match parts[..] {
            [n] => (None, n),
            [s, n] => (Some(s.to_string()), n),
            _ => unreachable!("length checked above"),
        };
        Ok(Expr::Ref(Path {
            scope,
            name: name.into(),
        }))
    }
}
