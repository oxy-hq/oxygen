//! Column-at-a-time evaluation of a compiled expression.

use super::{BinOp, CmpOp};

/// A resolved expression node. `Slot` indexes the caller's column table.
#[derive(Clone, Debug)]
pub(super) enum Node {
    Num(f64),
    Slot(usize),
    Neg(Box<Node>),
    Bin(BinOp, Box<Node>, Box<Node>),
    Cmp(CmpOp, Box<Node>, Box<Node>),
    Min(Vec<Node>),
    Max(Vec<Node>),
    Abs(Box<Node>),
    If(Box<Node>, Box<Node>, Box<Node>),
}

pub(super) fn eval(n: &Node, cols: &[&[f64]], len: usize) -> Vec<f64> {
    match n {
        Node::Num(v) => vec![*v; len],
        Node::Slot(s) => cols[*s].to_vec(),
        Node::Neg(a) => map1(eval(a, cols, len), |x| -x),
        Node::Abs(a) => map1(eval(a, cols, len), f64::abs),
        Node::Bin(op, a, b) => zip(eval(a, cols, len), eval(b, cols, len), |x, y| match op {
            BinOp::Add => x + y,
            BinOp::Sub => x - y,
            BinOp::Mul => x * y,
            BinOp::Div => x / y,
        }),
        // NaN on either side is NaN, not "false", so the step loop's finiteness check sees it.
        Node::Cmp(op, a, b) => zip(eval(a, cols, len), eval(b, cols, len), |x, y| {
            if x.is_nan() || y.is_nan() {
                return f64::NAN;
            }
            let t = match op {
                CmpOp::Lt => x < y,
                CmpOp::Le => x <= y,
                CmpOp::Gt => x > y,
                CmpOp::Ge => x >= y,
                CmpOp::Eq => x == y,
                CmpOp::Ne => x != y,
            };
            f64::from(u8::from(t))
        }),
        Node::Min(xs) => fold(xs, cols, len, nan_min),
        Node::Max(xs) => fold(xs, cols, len, nan_max),
        Node::If(c, a, b) => {
            let (c, a, b) = (eval(c, cols, len), eval(a, cols, len), eval(b, cols, len));
            (0..len)
                .map(|i| {
                    if c[i].is_nan() {
                        f64::NAN
                    } else if c[i] != 0.0 {
                        a[i]
                    } else {
                        b[i]
                    }
                })
                .collect()
        }
    }
}

fn map1(mut v: Vec<f64>, f: impl Fn(f64) -> f64) -> Vec<f64> {
    v.iter_mut().for_each(|x| *x = f(*x));
    v
}

fn zip(mut a: Vec<f64>, b: Vec<f64>, f: impl Fn(f64, f64) -> f64) -> Vec<f64> {
    a.iter_mut().zip(b).for_each(|(x, y)| *x = f(*x, y));
    a
}

fn fold(xs: &[Node], cols: &[&[f64]], len: usize, f: fn(f64, f64) -> f64) -> Vec<f64> {
    let mut it = xs.iter().map(|x| eval(x, cols, len));
    let first = it.next().unwrap_or_else(|| vec![0.0; len]);
    it.fold(first, |acc, c| zip(acc, c, f))
}

/// `f64::min` returns the non-NaN side; a NaN must survive so the step loop sees it.
fn nan_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

fn nan_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}
