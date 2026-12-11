//! What an assignment writes: an output, a local, or an action field.

use super::super::Target;
use super::super::parse::Op;
use super::{Compiler, SCOPES, not_assigned, unknown};
use crate::expr::Path;

impl Compiler<'_> {
    pub(super) fn target(&mut self, p: &Path, op: Op) -> Result<Target, String> {
        let n = p.name.as_str();
        let state = self.state_field(n);
        let output = self.scope.outputs.iter().position(|o| o == n);
        match (p.scope.as_deref(), state, output) {
            (None | Some("state"), Some(r), _) => r.map(Target::State),
            (None | Some("outputs"), None, Some(i)) => self.output_target(n, i, op),
            (None, None, None) => self.local_target(n, op),
            (Some(sc), ..) if SCOPES.contains(&sc) && !matches!(sc, "state" | "outputs") => Err(
                format!("cannot assign to `{sc}.{n}`; assign state fields, outputs or locals"),
            ),
            _ => Err(unknown(p)),
        }
    }

    fn output_target(&mut self, n: &str, i: usize, op: Op) -> Result<Target, String> {
        if op == Op::Set {
            self.assigned_outputs.insert(i);
        } else if !self.assigned_outputs.contains(&i) {
            return Err(not_assigned(n, op));
        }
        Ok(Target::Output(i))
    }

    fn local_target(&mut self, n: &str, op: Op) -> Result<Target, String> {
        if let Some((kind, _)) = self.lookup(n, None) {
            return Err(format!("cannot assign to {kind} `{n}`"));
        }
        if let Some(i) = self.locals.iter().position(|l| l == n) {
            return Ok(Target::Local(i));
        }
        if op != Op::Set {
            return Err(not_assigned(n, op));
        }
        self.locals.push(n.to_string());
        Ok(Target::Local(self.locals.len() - 1))
    }
}
