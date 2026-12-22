//! The per-row windows the step loop keeps: the declared `history` a policy sees, and the
//! lagged driver values causal edges read.

use std::collections::{BTreeMap, VecDeque};

use crate::causal::CausalGraph;
use crate::frame::{BatchShape, Frame};
use crate::module::{History, ModuleError};
use crate::spec::{HistorySpec, ParameterSpec};

fn refuse(why: String) -> ModuleError {
    ModuleError {
        export: "initialState".into(),
        t: 0,
        why,
        row: None,
    }
}

/// The window at step 0, from `initial` (series → per entity, most recent last): the last
/// `length` values, padded with 0 at the old end. A row's `known` is the fewest real values
/// any declared series has for its entity. Broadcast to every row.
pub(super) fn seed(
    spec: Option<&HistorySpec>,
    initial: &BTreeMap<String, Vec<Vec<f64>>>,
    shape: BatchShape,
) -> Result<History, ModuleError> {
    let (length, names) = spec.map_or((0, &[][..]), |h| (h.length, h.series.as_slice()));
    if let Some(extra) = initial.keys().find(|k| !names.contains(k)) {
        return Err(refuse(format!(
            "history series `{extra}` is not in the spec's history.series"
        )));
    }
    let mut known = vec![if names.is_empty() { 0 } else { length }; shape.entities];
    let mut per_entity = BTreeMap::new();
    for name in names {
        let given = initial.get(name).map_or(&[][..], Vec::as_slice);
        if !given.is_empty() && given.len() != shape.entities {
            return Err(refuse(format!(
                "history series `{name}` has {} entities, expected {}",
                given.len(),
                shape.entities
            )));
        }
        let windows: Vec<Vec<f64>> = (0..shape.entities)
            .map(|e| {
                let real = given.get(e).map_or(&[][..], Vec::as_slice);
                let real = &real[real.len().saturating_sub(length)..];
                known[e] = known[e].min(real.len());
                let mut w = vec![0.0; length - real.len()];
                w.extend_from_slice(real);
                w
            })
            .collect();
        per_entity.insert(name.clone(), windows);
    }
    let entity = |r| shape.parts(r).2;
    let series = per_entity
        .into_iter()
        .map(|(n, w)| {
            (
                n,
                (0..shape.rows())
                    .flat_map(|r| w[entity(r)].clone())
                    .collect(),
            )
        })
        .collect();
    let known = (0..shape.rows()).map(|r| known[entity(r)] as u32).collect();
    Ok(History {
        length,
        series,
        known,
    })
}

impl History {
    /// Shift each row's window by one and append this step's value: an output, or else an
    /// adjusted input (the spec allows only those).
    pub(super) fn push(&mut self, outputs: &Frame, inputs: &Frame) {
        let length = self.length;
        if length == 0 {
            return;
        }
        for (name, series) in self.series.iter_mut() {
            let Some(now) = outputs.get(name).or_else(|| inputs.get(name)) else {
                continue;
            };
            for (window, v) in series.chunks_exact_mut(length).zip(now) {
                window.rotate_left(1);
                window[length - 1] = *v;
            }
        }
        for k in &mut self.known {
            *k = (*k + 1).min(length as u32);
        }
    }
}

/// Some named columns for the last `depth` steps, most recent first. Once `depth` steps are
/// kept, each new one is written over the oldest's buffers.
struct Window {
    names: Vec<String>,
    depth: usize,
    steps: VecDeque<Frame>,
}

impl Window {
    fn new(mut names: Vec<String>, depth: usize) -> Self {
        names.sort();
        names.dedup();
        Self {
            names,
            depth,
            steps: VecDeque::with_capacity(depth),
        }
    }

    fn push<'f>(&mut self, rows: usize, column: impl Fn(&str) -> Option<&'f [f64]>) {
        if self.depth == 0 {
            return;
        }
        let oldest = match self.steps.len() < self.depth {
            true => None,
            false => self.steps.pop_back(),
        };
        let mut now = oldest.unwrap_or_else(|| Frame::new(rows));
        for name in &self.names {
            match column(name) {
                Some(col) => now.column_mut(name).copy_from_slice(col),
                None => drop(now.take(name)),
            }
        }
        self.steps.push_front(now);
    }

    /// `name`'s value `k ≥ 1` steps ago; `None` for any other name or before step 0.
    fn get(&self, name: &str, k: usize) -> Option<&[f64]> {
        self.steps.get(k.checked_sub(1)?)?.get(name)
    }
}

/// Each driver edge's source (`outputs.x` or `state.x`, after the business logic) for the
/// longest driver lag; likewise each action an action edge reads that is not a parameter, for
/// its longest lag (a `carryover` edge keeps its own adstock, so it needs no more).
pub(super) struct Lagged {
    drivers: Window,
    actions: Window,
}

impl Lagged {
    pub(super) fn new(causal: &CausalGraph, parameters: &BTreeMap<String, ParameterSpec>) -> Self {
        let edges = causal.edges().iter().map(|e| e.spec());
        let on_driver = edges
            .clone()
            .filter_map(|e| Some((e.driver.clone()?, e.lag)));
        let on_action = edges
            .filter_map(|e| Some((e.action.clone()?, e.lag)))
            .filter(|(a, _)| !parameters.contains_key(a));
        let window = |read: Vec<(String, usize)>| {
            let depth = read.iter().map(|(_, lag)| *lag).max();
            let names = read.into_iter().map(|(name, _)| name).collect();
            Window::new(names, depth.unwrap_or(0))
        };
        Self {
            drivers: window(on_driver.collect()),
            actions: window(on_action.collect()),
        }
    }

    /// The actions an action edge reads that are not parameters.
    pub(super) fn action_sources(&self) -> &[String] {
        &self.actions.names
    }

    pub(super) fn is_action(&self, name: &str) -> bool {
        self.actions.names.iter().any(|a| a == name)
    }

    /// Action `name`'s value `k ≥ 1` steps ago; `None` before step 0.
    pub(super) fn action(&self, name: &str, k: usize) -> Option<&[f64]> {
        self.actions.get(name, k)
    }

    pub(super) fn push(&mut self, outputs: &Frame, state_after: &Frame, actions: &Frame) {
        let rows = actions.len();
        self.actions.push(rows, |a| actions.get(a));
        self.drivers.push(rows, |d| match d.split_once('.')? {
            ("outputs", o) => outputs.get(o),
            ("state", s) => state_after.get(s),
            _ => None,
        });
    }

    /// Driver `name`'s value `k ≥ 1` steps ago; `None` for any other name or before step 0.
    pub(super) fn get(&self, name: &str, k: usize) -> Option<&[f64]> {
        self.drivers.get(name, k)
    }
}
