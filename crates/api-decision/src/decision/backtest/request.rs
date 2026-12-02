//! What a start checks of a backtest before it queues one (the route and `ctx.math` alike):
//! a window that parses, runs forwards, spans at most `horizon.length` buckets (ruling B11)
//! and lies in the past; a decision that names what to
//! read; then-live `parameters` the decision takes. `window` belongs to `backtest` only;
//! `parameters` to `backtest` (then-live) and `optimize` (the baseline's live values).

use chrono::{NaiveDateTime, Utc};
use oxy_decision::DecisionSpec;
use oxy_decision_wire::window::DecisionWindow;
use serde_json::{Map, Value};

use super::super::codec::encode_candidate;
use super::super::inputs::grid::Grid;
use super::super::payload::Mode;
use super::{actuals, window_grid};

/// `Err` says what is wrong, in the caller's words.
pub fn check(
    mode: Mode,
    window: Option<&DecisionWindow>,
    parameters: Option<&Map<String, Value>>,
    spec: &DecisionSpec,
) -> Result<(), String> {
    if mode != Mode::Backtest {
        return match (mode, window, parameters) {
            (_, Some(_), _) => Err("`window` is for `mode: \"backtest\"` only".into()),
            // An optimize's baseline: the live values the app runs with, over the loader's.
            (Mode::Optimize, None, Some(p)) => encode_candidate(spec, p)
                .map(|_| ())
                .map_err(|e| format!("`parameters`: {e}")),
            (_, _, Some(_)) => Err(
                "`parameters` is for `mode: \"backtest\"` or `\"optimize\"`; `evaluate` takes \
                 `candidates`"
                    .into(),
            ),
            _ => Ok(()),
        };
    }
    let window =
        window.ok_or("`backtest` needs `window: { start, end }`, the past window to replay")?;
    // The length first: it bounds the date arithmetic `in_the_past` does (review minor 7).
    window_buckets(spec, window)?;
    in_the_past(spec, window, Utc::now().naive_utc())?;
    actuals::named(spec)?;
    if let Some(p) = parameters {
        encode_candidate(spec, p).map_err(|e| format!("`parameters`: {e}"))?;
    }
    Ok(())
}

/// The window parses, and its last bucket (of the decision's `horizon.step`) has ended by
/// `now`: an unfinished bucket has no actuals yet.
pub fn in_the_past(
    spec: &DecisionSpec,
    window: &DecisionWindow,
    now: NaiveDateTime,
) -> Result<(), String> {
    let grid = window_grid(spec.horizon.step, window.parse()?);
    let ends = grid.at(grid.len);
    if ends > now {
        return Err(format!(
            "the window's last {:?} bucket ends at {ends}, after now; a backtest replays a \
             past window",
            spec.horizon.step
        )
        .to_lowercase());
    }
    Ok(())
}

/// The window's buckets, refused when there are more than `horizon.length` (ruling B11): a
/// live run never plans further, and the policies' view and the replay are sized by it.
pub fn window_buckets(spec: &DecisionSpec, window: &DecisionWindow) -> Result<Grid, String> {
    let grid = window_grid(spec.horizon.step, window.parse()?);
    let horizon = spec.horizon.length;
    if grid.len > horizon {
        let unit = format!("{:?}", spec.horizon.step).to_lowercase();
        return Err(format!(
            "the window is {} {unit} buckets, longer than the decision's horizon of {horizon} \
             steps (`horizon.length`); a backtest replays at most its horizon, so split the \
             window",
            grid.len
        ));
    }
    Ok(grid)
}
