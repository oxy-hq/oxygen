//! Name resolution and call checking: turns a parsed `Expr` into a slot-indexed `Compiled`.

use super::eval::{self, Node};
use super::{AT_UNKNOWN, BinOp, CmpOp, Expr, ExprError, Path};

/// Which calls an expression may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallSet {
    /// `min max abs if`.
    Arith,
    /// `pNN(m)` (NN in 1..=99) and `mean(m)` over metric names, plus `min max abs if`
    /// and arithmetic over those results. A bare name is refused.
    Goal,
}

/// One `pNN(metric)` / `mean(metric)` call site in a `Goal` compile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalCall {
    /// `p50`, `p95`, `mean`, ...
    pub call: String,
    pub metric: String,
    pub slot: usize,
}

/// A compiled expression. Slots index the column table given to `eval_columns`.
#[derive(Clone, Debug)]
pub struct Compiled {
    root: Node,
    slots: Vec<usize>,
    goal_calls: Vec<GoalCall>,
}

impl Compiled {
    /// One value per row. Never errors: `x / 0` is infinite and the caller reports it.
    pub fn eval_columns(&self, cols: &[&[f64]], len: usize) -> Vec<f64> {
        eval::eval(&self.root, cols, len)
    }

    /// Slots referenced, in order of first appearance, without duplicates.
    pub fn slots(&self) -> &[usize] {
        &self.slots
    }

    /// For a `Goal` compile: each call site in source order, with its slot. `resolve`
    /// is called once per call site (with a `Path` whose name is the metric), so a
    /// resolver may hand out a fresh slot per site to tell `p50(m)` from `p95(m)`.
    pub fn goal_calls(&self) -> &[GoalCall] {
        &self.goal_calls
    }
}

struct Ctx<'a> {
    text: String,
    calls: CallSet,
    resolve: &'a mut dyn FnMut(&Path) -> Option<usize>,
    slots: Vec<usize>,
    goal_calls: Vec<GoalCall>,
}

/// Resolve names to slots and check calls. `resolve` returns `None` for an unknown name.
pub fn compile(
    e: &Expr,
    calls: CallSet,
    resolve: &mut dyn FnMut(&Path) -> Option<usize>,
) -> Result<Compiled, ExprError> {
    let mut cx = Ctx {
        text: show(e),
        calls,
        resolve,
        slots: vec![],
        goal_calls: vec![],
    };
    let root = cx.node(e)?;
    Ok(Compiled {
        root,
        slots: cx.slots,
        goal_calls: cx.goal_calls,
    })
}

fn bin_symbol(op: BinOp) -> char {
    match op {
        BinOp::Add => '+',
        BinOp::Sub => '-',
        BinOp::Mul => '*',
        BinOp::Div => '/',
    }
}

fn cmp_symbol(op: CmpOp) -> &'static str {
    match op {
        CmpOp::Lt => "<",
        CmpOp::Le => "<=",
        CmpOp::Gt => ">",
        CmpOp::Ge => ">=",
        CmpOp::Eq => "==",
        CmpOp::Ne => "!=",
    }
}

/// Canonical text of an expression, used in compile errors (source offsets are not kept in the tree).
fn show(e: &Expr) -> String {
    match e {
        Expr::Num(v) => v.to_string(),
        Expr::Ref(p) => p
            .scope
            .as_ref()
            .map_or(p.name.clone(), |s| format!("{s}.{}", p.name)),
        Expr::Neg(a) => format!("-{}", show(a)),
        Expr::Bin(op, a, b) => format!("({} {} {})", show(a), bin_symbol(*op), show(b)),
        Expr::Cmp(op, a, b) => format!("({} {} {})", show(a), cmp_symbol(*op), show(b)),
        Expr::Call(n, args) => format!(
            "{n}({})",
            args.iter().map(show).collect::<Vec<_>>().join(", ")
        ),
    }
}

impl Ctx<'_> {
    fn err(&self, why: String) -> ExprError {
        ExprError {
            expr: self.text.clone(),
            at: AT_UNKNOWN,
            why,
        }
    }

    fn slot(&mut self, p: &Path) -> Result<usize, ExprError> {
        let s = (self.resolve)(p)
            .ok_or_else(|| self.err(format!("unknown name `{}`", show(&Expr::Ref(p.clone())))))?;
        if !self.slots.contains(&s) {
            self.slots.push(s);
        }
        Ok(s)
    }

    fn node(&mut self, e: &Expr) -> Result<Node, ExprError> {
        Ok(match e {
            Expr::Num(v) => Node::Num(*v),
            Expr::Ref(_) if self.calls == CallSet::Goal => {
                return Err(self.err(format!(
                    "`{}` must be inside a pNN(..) or mean(..) call",
                    show(e)
                )));
            }
            Expr::Ref(p) => Node::Slot(self.slot(p)?),
            Expr::Neg(a) => Node::Neg(Box::new(self.node(a)?)),
            Expr::Bin(op, a, b) => Node::Bin(*op, Box::new(self.node(a)?), Box::new(self.node(b)?)),
            Expr::Cmp(op, a, b) => Node::Cmp(*op, Box::new(self.node(a)?), Box::new(self.node(b)?)),
            Expr::Call(name, args) => self.call(name, args)?,
        })
    }

    fn call(&mut self, name: &str, args: &[Expr]) -> Result<Node, ExprError> {
        let n = args.len();
        let all = |cx: &mut Self| {
            args.iter()
                .map(|a| cx.node(a))
                .collect::<Result<Vec<_>, _>>()
        };
        match name {
            "min" | "max" => {
                if n < 2 {
                    return Err(self.err(format!("{name} takes at least 2 arguments, got {n}")));
                }
                let xs = all(self)?;
                Ok(if name == "min" {
                    Node::Min(xs)
                } else {
                    Node::Max(xs)
                })
            }
            "abs" if n == 1 => Ok(Node::Abs(Box::new(self.node(&args[0])?))),
            "abs" => Err(self.err(format!("abs takes 1 argument, got {n}"))),
            "if" if n == 3 => {
                let mut xs = all(self)?.into_iter();
                let (c, a, b) = (xs.next(), xs.next(), xs.next());
                Ok(Node::If(
                    Box::new(c.unwrap()),
                    Box::new(a.unwrap()),
                    Box::new(b.unwrap()),
                ))
            }
            "if" => Err(self.err(format!("if takes 3 arguments, got {n}"))),
            _ if self.calls == CallSet::Goal && is_goal_call(name) => self.goal_call(name, args),
            _ => Err(self.err(format!("unknown function `{name}`"))),
        }
    }

    fn goal_call(&mut self, name: &str, args: &[Expr]) -> Result<Node, ExprError> {
        let [Expr::Ref(p @ Path { scope: None, .. })] = args else {
            return Err(self.err(format!("{name} takes one bare metric name")));
        };
        let slot =
            (self.resolve)(p).ok_or_else(|| self.err(format!("unknown name `{}`", p.name)))?;
        if !self.slots.contains(&slot) {
            self.slots.push(slot);
        }
        self.goal_calls.push(GoalCall {
            call: name.into(),
            metric: p.name.clone(),
            slot,
        });
        Ok(Node::Slot(slot))
    }
}

/// `mean`, or `p` followed by 1..=99 written without sign or leading zero.
fn is_goal_call(name: &str) -> bool {
    let Some(d) = name.strip_prefix('p') else {
        return name == "mean";
    };
    d.bytes().all(|b| b.is_ascii_digit())
        && !d.starts_with('0')
        && d.parse::<u8>().is_ok_and(|q| (1..=99).contains(&q))
}
