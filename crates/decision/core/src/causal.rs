//! The causal graph: seeded coefficients, applied to inputs each step.
//!
//! **The multiply floor** (ruling R28): a `multiply` edge's factor, `1 + c · shape(x / at)`
//! (`1 + c · x / at` for `linear` or no shape), is floored at 0, so a multiplied input never
//! turns negative however far the driver runs. A negative coefficient over an unbounded
//! shape would otherwise cross zero (Radish's `long_wait_lost` at `c = −0.3` does at a wait
//! of about 91 minutes). Each floored row is counted per edge ([`CausalGraph::floored`]) and
//! the run reports the totals, so a misspecified edge is visible rather than silently cut.
//! A NaN factor (a `diminishing` shape below `x / at = −1`, a `saturating` one at or below
//! it) is not floored: it reaches the input and the step loop refuses the run, naming input
//! and row.
//!
//! **Shapes** all equal 1 at `x = at`, so `c` reads the same in each: the uplift at `at`.
//! `linear` is unbounded, `diminishing` (log) keeps growing ever more slowly, `saturating`
//! (`2u / (1 + u)`) levels off at 2: a multiply factor's ceiling is `1 + 2c`, the shape an
//! ad response with a revenue ceiling needs. Being bounded, it is also the way out of the
//! floor for a negative edge: `long_wait_lost` at `c = −0.3` bottoms out at `0.4`.

pub mod fit;

use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::DecisionError;
use crate::frame::{BatchShape, Frame};
use crate::seed::causal_stream;
use crate::spec::{AcrossOf, CausalEdgeSpec, DecisionSpec, EdgeForm, EdgeSource, RangeSpec, Shape};

/// A triangular distribution over an edge coefficient.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoefficientRange {
    pub low: f64,
    pub likely: f64,
    pub high: f64,
}

impl CoefficientRange {
    pub fn fixed(v: f64) -> Self {
        Self {
            low: v,
            likely: v,
            high: v,
        }
    }

    /// Triangular inverse CDF at `u` in [0, 1). A degenerate range returns `low`.
    pub fn sample(&self, u: f64) -> f64 {
        let span = self.high - self.low;
        if span <= 0.0 {
            return self.low;
        }
        let f_c = (self.likely - self.low) / span;
        if u < f_c {
            self.low + (u * span * (self.likely - self.low)).sqrt()
        } else {
            self.high - ((1.0 - u) * span * (self.high - self.likely)).sqrt()
        }
    }
}

impl From<&RangeSpec> for CoefficientRange {
    fn from(r: &RangeSpec) -> Self {
        match *r {
            RangeSpec::Fixed(v) => Self::fixed(v),
            RangeSpec::Range { low, likely, high } => Self { low, likely, high },
        }
    }
}

/// One compiled edge: its declared shape plus the coefficient range it samples from.
#[derive(Clone, Debug)]
pub struct Edge {
    name: String,
    spec: CausalEdgeSpec,
    range: CoefficientRange,
}

impl Edge {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn spec(&self) -> &CausalEdgeSpec {
        &self.spec
    }

    pub fn source(&self) -> EdgeSource {
        self.spec.source
    }

    pub fn range(&self) -> CoefficientRange {
        self.range
    }
}

/// Per candidate (its index in the batch, or the run's id once a batch is split back),
/// scenario id and `multiply` edge: how many row-steps its factor was floored at 0. Only
/// non-zero counts are present.
pub type FloorHits = BTreeMap<usize, BTreeMap<u32, BTreeMap<String, u64>>>;

/// The per-row state the step loop holds for the graph across a batch: each edge's running
/// adstock (empty for an edge without `carryover`) and, per `multiply` edge, how many steps
/// its factor was floored at 0 (empty for an `add` edge). [`CausalGraph::apply`] advances
/// both, so it must see every step from each edge's lag on, in order.
#[derive(Debug, Default)]
pub struct Carryover {
    adstock: Vec<Vec<f64>>,
    floored: Vec<Vec<u64>>,
    /// Per `across:` edge, each entity's group index (empty for any other edge).
    groups: Vec<Vec<usize>>,
    grouped: GroupSums,
}

/// An `across:` edge's signal, kept so a step reuses the last one's buffers.
#[derive(Debug, Default)]
struct GroupSums {
    /// Per group of one block.
    sums: Vec<f64>,
    /// Per row, its group's sum.
    signal: Vec<f64>,
}

/// The spec's causal edges, compiled in declaration order.
#[derive(Clone, Debug)]
pub struct CausalGraph {
    edges: Vec<Edge>,
}

fn shape_of(shape: Shape, x: f64) -> f64 {
    match shape {
        Shape::Linear => x,
        Shape::Diminishing => x.ln_1p() / std::f64::consts::LN_2,
        // Undefined at and below `u = −1` (the pole), so NaN there, as `diminishing` is
        // below it: the step loop refuses the run rather than reading a sign flip.
        Shape::Saturating if x > -1.0 => 2.0 * x / (1.0 + x),
        Shape::Saturating => f64::NAN,
    }
}

impl CausalGraph {
    /// `external` supplies coefficients for `fitted`/`measured` edges; a missing one is
    /// `UnresolvedEdge(name)`. `pinned` overrides an edge to one value.
    pub fn compile(
        spec: &DecisionSpec,
        external: &BTreeMap<String, CoefficientRange>,
        pinned: &BTreeMap<String, f64>,
    ) -> Result<Self, DecisionError> {
        let mut edges = Vec::with_capacity(spec.causal.len());
        for (name, e) in &spec.causal {
            let range = if let Some(v) = pinned.get(name) {
                CoefficientRange::fixed(*v)
            } else if e.source == EdgeSource::Assumed {
                e.coefficient
                    .as_ref()
                    .map(CoefficientRange::from)
                    .ok_or_else(|| DecisionError::UnresolvedEdge(name.clone()))?
            } else {
                *external
                    .get(name)
                    .ok_or_else(|| DecisionError::UnresolvedEdge(name.clone()))?
            };
            edges.push(Edge {
                name: name.clone(),
                spec: e.clone(),
                range,
            });
        }
        Ok(Self { edges })
    }

    /// Zeroed state for a batch of `rows`: an adstock column per `carryover` edge and a
    /// floor count per `multiply` edge.
    pub fn carryover(&self, rows: usize) -> Carryover {
        let len = |on: bool| if on { rows } else { 0 };
        Carryover {
            adstock: (self.edges.iter())
                .map(|e| vec![0.0; len(e.spec.carryover.is_some())])
                .collect(),
            floored: (self.edges.iter())
                .map(|e| vec![0; len(e.spec.effective_form() == EdgeForm::Multiply)])
                .collect(),
            groups: vec![vec![]; self.edges.len()],
            grouped: GroupSums::default(),
        }
    }

    /// Each `across:` edge's group per entity, from `attributes` (one row per entity): equal
    /// values of `group_by` form a group. A missing or non-finite attribute is refused.
    pub fn grouped(&self, mut carry: Carryover, attributes: &Frame) -> Result<Carryover, String> {
        for (e, groups) in self.edges.iter().zip(&mut carry.groups) {
            let Some(a) = &e.spec.across else { continue };
            let Some(col) = attributes.get(&a.group_by) else {
                return Err(format!(
                    "causal.{}.across.group_by `{}` is not an attribute initialState returned",
                    e.name, a.group_by
                ));
            };
            let mut seen: Vec<u64> = vec![];
            for (entity, v) in col.iter().enumerate() {
                if !v.is_finite() {
                    return Err(format!(
                        "causal.{}.across: attribute `{}` is {v} for entity {entity}",
                        e.name, a.group_by
                    ));
                }
                // `+ 0.0` folds -0.0 into 0.0, so the two are one group.
                let bits = (v + 0.0).to_bits();
                let g = seen.iter().position(|b| *b == bits).unwrap_or_else(|| {
                    seen.push(bits);
                    seen.len() - 1
                });
                groups.push(g);
            }
        }
        Ok(carry)
    }

    /// A batch's floored row-steps per `(candidate, scenario id)` and edge, non-zero only;
    /// `carry` is the batch's, laid out by `shape`, its scenario indices naming `scenarios`.
    pub fn floor_hits(&self, carry: &Carryover, shape: BatchShape, scenarios: &[u32]) -> FloorHits {
        let mut out = FloorHits::new();
        for (edge, rows) in self.floored(carry) {
            for (r, &n) in rows.iter().enumerate().filter(|(_, n)| **n > 0) {
                let (c, s, _) = shape.parts(r);
                *(out.entry(c).or_default())
                    .entry(scenarios[s])
                    .or_default()
                    .entry(edge.to_string())
                    .or_insert(0) += n;
            }
        }
        out
    }

    /// Per `multiply` edge, in declaration order, how many steps each row's factor was
    /// floored at 0 so far.
    pub fn floored<'c>(
        &'c self,
        carry: &'c Carryover,
    ) -> impl Iterator<Item = (&'c str, &'c [u64])> {
        (self.edges.iter())
            .zip(&carry.floored)
            .filter(|(e, _)| e.spec.effective_form() == EdgeForm::Multiply)
            .map(|(e, hits)| (e.name.as_str(), hits.as_slice()))
    }

    pub fn edges(&self) -> &[Edge] {
        &self.edges
    }

    pub fn edge_names(&self) -> impl Iterator<Item = &str> {
        self.edges.iter().map(Edge::name)
    }

    fn edge(&self, name: &str) -> Option<&Edge> {
        self.edges.iter().find(|e| e.name == name)
    }

    pub fn edge_source(&self, name: &str) -> Option<EdgeSource> {
        self.edge(name).map(Edge::source)
    }

    pub fn edge_range(&self, name: &str) -> Option<CoefficientRange> {
        self.edge(name).map(Edge::range)
    }

    /// One coefficient per scenario per edge, from `causal_stream(seed, name, scenario)`.
    pub fn sample(&self, seed: u64, scenarios: &[u32]) -> BTreeMap<String, Vec<f64>> {
        self.edges
            .iter()
            .map(|e| {
                let draws = scenarios
                    .iter()
                    .map(|&s| e.range.sample(causal_stream(seed, &e.name, s).uniform()))
                    .collect();
                (e.name.clone(), draws)
            })
            .collect()
    }

    /// Adjust step `t`'s inputs in place, edges in declaration order. `past(name, k)` is the
    /// driver's or action's value `k` steps before `t`, per row (0 before step 0). `carry`
    /// comes from [`CausalGraph::carryover`] and sees steps `0..` in order. A `multiply`
    /// factor below 0 is floored at 0 and counted in `carry` (module docs).
    pub fn apply<'p>(
        &self,
        t: usize,
        inputs: &mut Frame,
        coef: &Frame,
        past: &dyn Fn(&str, usize) -> Cow<'p, [f64]>,
        carry: &mut Carryover,
    ) {
        let state = (carry.adstock.iter_mut())
            .zip(&mut carry.floored)
            .zip(&carry.groups);
        let grouped = &mut carry.grouped;
        for (e, ((adstock, floored), groups)) in self.edges.iter().zip(state) {
            if t < e.spec.lag {
                continue;
            }
            let (Some(c), Some(col)) = (coef.get(&e.name), inputs.get_mut(&e.spec.affects)) else {
                continue;
            };
            let own = signal_at(&e.spec, past, adstock);
            let signal = match &e.spec.across {
                Some(a) => {
                    debug_assert!(
                        !groups.is_empty(),
                        "across edge `{}` was not grouped",
                        e.name
                    );
                    grouped.of(&own, groups, a.of)
                }
                None => &own,
            };
            adjust(&e.spec, col, c, signal, floored);
        }
    }
}

/// Apply one edge's effect to the column it affects, row by row: `add` adds the
/// coefficient times the signal; `multiply` scales by `1 + c · shape(signal / at)`, floored
/// at 0 and counted in `floored`.
fn adjust(spec: &CausalEdgeSpec, col: &mut [f64], c: &[f64], signal: &[f64], floored: &mut [u64]) {
    let shape = spec.shape.unwrap_or(Shape::Linear);
    let at = spec.at.unwrap_or(1.0);
    let multiply = spec.effective_form() == EdgeForm::Multiply;
    for (row, x) in col.iter_mut().enumerate() {
        if !multiply {
            *x += c[row] * signal[row];
            continue;
        }
        let factor = 1.0 + c[row] * shape_of(shape, signal[row] / at);
        // Only a real negative floors: a NaN (`f64::max` would turn it into 0) reaches the
        // input, and the step loop refuses it.
        *x *= if factor < 0.0 {
            floored[row] += 1;
            0.0
        } else {
            factor
        };
    }
}

impl GroupSums {
    /// Per block of `groups.len()` rows (one (candidate, scenario) block: every entity), each
    /// row's group sum, without the row itself for `others`. A block holds every entity of
    /// its scenario, so a group never spans two blocks.
    fn of<'s>(&'s mut self, signal: &'s [f64], groups: &[usize], of: AcrossOf) -> &'s [f64] {
        let n = groups.len();
        if n == 0 {
            return signal;
        }
        let width = groups.iter().max().map_or(0, |g| g + 1);
        self.sums.resize(width, 0.0);
        self.signal.clear();
        for block in signal.chunks(n) {
            self.sums.fill(0.0);
            for (x, g) in block.iter().zip(groups) {
                self.sums[*g] += x;
            }
            let sums = &self.sums;
            self.signal
                .extend(block.iter().zip(groups).map(|(x, g)| match of {
                    AcrossOf::All => sums[*g],
                    AcrossOf::Others => sums[*g] - x,
                }));
        }
        &self.signal
    }
}

/// The edge's source value at `t - lag`, per row: a driver's raw value, or an action's value
/// (its normalized adstock when `carryover` is set). The adstock is recursive:
/// `A_t = (1 - r)·x_{t-lag} + r·A_{t-1}`, with `r = 0.05^(1/n)`.
fn signal_at<'s, 'p: 's>(
    e: &CausalEdgeSpec,
    past: &dyn Fn(&str, usize) -> Cow<'p, [f64]>,
    adstock: &'s mut [f64],
) -> Cow<'s, [f64]> {
    if let Some(d) = &e.driver {
        return past(d, e.lag);
    }
    let action = e.action.as_deref().unwrap_or_default();
    let Some(n) = e.carryover else {
        return past(action, e.lag);
    };
    let r = 0.05f64.powf(1.0 / n as f64);
    for (a, x) in adstock.iter_mut().zip(past(action, e.lag).iter()) {
        *a = (1.0 - r) * x + r * *a;
    }
    Cow::Borrowed(adstock)
}

#[cfg(test)]
mod tests;
