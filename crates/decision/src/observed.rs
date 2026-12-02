//! A backtest's observed actions (`backtest.observed_actions` **[format]**): on the
//! entity-steps where the past recorded what was actually done (a person set the listing,
//! say), the replay uses that, not what the policy would have done.
//!
//! [`ObservedModule`] wraps the run's module: each policy call goes through as usual, then
//! every action field the policy set that has an observed value for a row's entity at that
//! step is replaced by it. So the replay measures the model against what happened, rather
//! than the policy against the people who overrode it. It holds for every candidate of a
//! counterfactual replay too: what people did is a fact of the window, not a choice.
//!
//! Pure, as the rest of the engine: the observed paths are read before the run.

use std::collections::BTreeMap;

use crate::Frame;
use crate::module::{BusinessLogicBatch, BusinessLogicOut, Module, ModuleError, PolicyBatch};

/// Action → entity → one value per step: `Some` where the past recorded what was done.
pub type ObservedActions = BTreeMap<String, BTreeMap<String, Vec<Option<f64>>>>;

/// `inner`, with each policy's actions replaced where they were observed.
pub struct ObservedModule<'m> {
    inner: &'m mut dyn Module,
    observed: &'m ObservedActions,
}

impl<'m> ObservedModule<'m> {
    pub fn new(inner: &'m mut dyn Module, observed: &'m ObservedActions) -> Self {
        Self { inner, observed }
    }
}

impl Module for ObservedModule<'_> {
    fn policy(&mut self, export: &str, batch: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        let mut out = self.inner.policy(export, batch)?;
        for (action, by_entity) in self.observed {
            let Some(col) = out.get_mut(action) else {
                continue;
            };
            for (r, v) in col.iter_mut().enumerate() {
                let (_, _, e) = batch.shape.parts(r);
                let seen = (batch.entities.get(e))
                    .and_then(|key| by_entity.get(key))
                    .and_then(|path| path.get(batch.t).copied().flatten());
                if let Some(seen) = seen {
                    *v = seen;
                }
            }
        }
        Ok(out)
    }

    fn business_logic(
        &mut self,
        export: &str,
        batch: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        self.inner.business_logic(export, batch)
    }
}

/// How many entity-steps each observed action was replayed as done in `detail` (a replay's
/// run): a step counts only where the policy set that action, since an action no policy
/// sets (a misnamed key, say) has nothing to replace. This is what a report says it
/// replayed, so a key that replaced nothing reports 0 rather than what was recorded.
pub fn replayed_counts(
    observed: &ObservedActions,
    entities: &[String],
    detail: &crate::step::Detail,
) -> BTreeMap<String, usize> {
    (observed.iter())
        .map(|(action, by_entity)| {
            let n = (detail.steps.iter())
                .filter(|step| step.actions.get(action).is_some())
                .map(|step| {
                    (entities.iter())
                        .filter_map(|e| by_entity.get(e))
                        .filter(|path| path.get(step.t).copied().flatten().is_some())
                        .count()
                })
                .sum();
            (action.clone(), n)
        })
        .collect()
}

#[cfg(test)]
#[path = "observed_tests.rs"]
mod tests;
