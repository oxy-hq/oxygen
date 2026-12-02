//! `line.arrive()`: each call rewritten into a slot reference, once per delay line per step.

use super::{ARRIVE, Compiler};
use crate::expr::{Expr, Path};
use crate::spec::StateType;

impl Compiler<'_> {
    /// Rewrite each `line.arrive()` call into a slot reference, counting uses per line.
    pub(super) fn arrive(&mut self, e: &Expr) -> Result<Expr, String> {
        let mut sub = |a: &Expr| self.arrive(a).map(Box::new);
        Ok(match e {
            Expr::Neg(a) => Expr::Neg(sub(a)?),
            Expr::Bin(op, a, b) => Expr::Bin(*op, sub(a)?, sub(b)?),
            Expr::Cmp(op, a, b) => Expr::Cmp(*op, sub(a)?, sub(b)?),
            Expr::Call(name, args) => match name.strip_suffix(".arrive") {
                Some(line) => self.arrive_call(line, args)?,
                None => Expr::Call(
                    name.clone(),
                    args.iter()
                        .map(|a| self.arrive(a))
                        .collect::<Result<_, _>>()?,
                ),
            },
            Expr::Num(_) | Expr::Ref(_) => e.clone(),
        })
    }

    fn arrive_call(&mut self, line: &str, args: &[Expr]) -> Result<Expr, String> {
        if !args.is_empty() {
            return Err(format!("`{line}.arrive()` takes no arguments"));
        }
        self.delay_line(line)?;
        let n = self.arrive_calls.entry(line.to_string()).or_default();
        *n += 1;
        if *n > 1 {
            return Err(format!(
                "delay line `{line}` may call arrive() once per step; \
                 keep its value in a local to use it again"
            ));
        }
        Ok(Expr::Ref(Path {
            scope: Some(ARRIVE.into()),
            name: line.into(),
        }))
    }

    pub(super) fn delay_line(&self, line: &str) -> Result<(), String> {
        match self.scope.state.get(line) {
            Some(StateType::Delay) => Ok(()),
            Some(_) => Err(format!(
                "`{line}` is not a delay line (its state type is not delay)"
            )),
            None => Err(format!("unknown delay line `{line}`")),
        }
    }
}
