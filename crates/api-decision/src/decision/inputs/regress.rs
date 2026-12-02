//! A `projection`'s `regressors`: series known over the horizon as well as the history (a
//! promotion calendar, a holiday flag, booked catering, a weather forecast), each fitted as
//! a multiplicative effect on the projection: `y = f · (1 + Σ βₖ xₖ)`.
//!
//! A decomposition smooths a spike into its trend and season, so an effect read off the
//! residuals of a fit that saw the event days comes out short (in a test, a 50% promotion
//! lift read as 12%). Where the regressors are sparse (all of them 0 on at least half the
//! fitted steps: events, flags, bookings), the projection is fitted with the steps any
//! regressor touched masked, so it learns the baseline without them; an event step's
//! baseline is then its nearest unmasked step's fitted value one season apart. Dense
//! regressors (a temperature) mask nothing and are read off the plain fit, so their effect
//! is understated as above; so are sparse ones when masking their steps leaves the baseline
//! fit under its history floor (a longer `lookback` avoids that).
//!
//! The effects are then least squares, without an intercept, of the reading over the
//! baseline less 1 on the regressors. The point forecast takes the factor of the
//! regressors' future values, floored at 0 like a causal factor, and each residual is the
//! reading less its baseline times its factor, so the bootstrap draws what neither
//! explained. A regressor that never moved on the fitted steps has no effect: 0.

use oxy_forecast::ProjectionFit;

/// One entity's regressors: per regressor, its value per history step and per horizon step.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EntityX {
    pub history: Vec<Vec<f64>>,
    pub future: Vec<Vec<f64>>,
}

/// Fewer fitted steps than this and no effect is fitted (the fitted edges' 21 degrees of
/// freedom, `causal::fit`).
const MIN_STEPS: usize = 21;

/// `1 + Σ βₖ xₖ`, floored at 0.
pub fn factor(beta: &[f64], x: &[Vec<f64>], t: usize) -> f64 {
    let lift: f64 = beta.iter().zip(x).map(|(b, col)| b * col[t]).sum();
    (1.0 + lift).max(0.0)
}

/// Each regressor's effect, from the steps with a baseline above 0. A regressor constant
/// over those steps gets 0, and so does every regressor when the steps are too few or the
/// system is singular.
pub fn fit(actual: &[f64], baseline: &[Option<f64>], x: &[Vec<f64>]) -> Vec<f64> {
    let k = x.len();
    let rows: Vec<(usize, f64)> = (baseline.iter().enumerate())
        .filter_map(|(t, f)| f.map(|f| (t, f)))
        .filter(|(_, f)| *f > 1e-9)
        .collect();
    let moved: Vec<bool> = (x.iter())
        .map(|col| {
            let mut vals = rows.iter().map(|(t, _)| col[*t]);
            let first = vals.next();
            first.is_some_and(|f| vals.any(|v| (v - f).abs() > 1e-12))
        })
        .collect();
    let used: Vec<usize> = (0..k).filter(|j| moved[*j]).collect();
    let mut beta = vec![0.0; k];
    if used.is_empty() || rows.len() < MIN_STEPS {
        return beta;
    }
    let n = used.len();
    let (mut a, mut b) = (vec![vec![0.0; n]; n], vec![0.0; n]);
    for (t, f) in &rows {
        let y = actual[*t] / f - 1.0;
        for (i, &ji) in used.iter().enumerate() {
            b[i] += x[ji][*t] * y;
            for (j, &jj) in used.iter().enumerate() {
                a[i][j] += x[ji][*t] * x[jj][*t];
            }
        }
    }
    if let Some(solved) = solve(a, b) {
        for (i, &j) in used.iter().enumerate() {
            beta[j] = solved[i];
        }
    }
    beta
}

/// The steps to fit the baseline on: `mask`'s, less every step a sparse set of regressors
/// touched; `None` when the regressors are dense (they would mask half the steps or more)
/// or touch nothing.
fn event_mask(x: &[Vec<f64>], mask: Option<&[bool]>, n: usize) -> Option<Vec<bool>> {
    let kept = |t: usize| mask.is_none_or(|m| m[t]);
    let quiet = |t: usize| x.iter().all(|col| col[t] == 0.0);
    let fitted = (0..n).filter(|t| kept(*t)).count();
    let events = (0..n).filter(|t| kept(*t) && !quiet(*t)).count();
    (events > 0 && 2 * events <= fitted).then(|| (0..n).map(|t| kept(t) && quiet(t)).collect())
}

/// Per step, the baseline: the reading less its residual where the fit kept the step; at a
/// step only the regressors masked, the nearest such value one `season` apart (the earlier
/// on a tie); `None` where `mask` itself held the step out.
fn baseline(
    actual: &[f64],
    residuals: &[Option<f64>],
    mask: Option<&[bool]>,
    season: usize,
) -> Vec<Option<f64>> {
    let fitted: Vec<Option<f64>> = (residuals.iter().zip(actual))
        .map(|(r, y)| r.map(|r| y - r))
        .collect();
    let season = season.max(1);
    (0..fitted.len())
        .map(|t| match (fitted[t], mask.is_none_or(|m| m[t])) {
            (Some(f), _) => Some(f),
            (None, false) => None,
            (None, true) => (1..=fitted.len() / season).find_map(|n| {
                let at = |i: usize| fitted.get(i).copied().flatten();
                t.checked_sub(n * season)
                    .and_then(at)
                    .or_else(|| at(t + n * season))
            }),
        })
        .collect()
}

/// Fit with regressors: `run` fits the projection under a mask, then the effects are
/// fitted and applied. The fit and the effects, in `x`'s order. When masking the event
/// steps leaves the baseline fit short (under its history floor, say), it is fitted on
/// every step `mask` keeps instead, and the effects read off that fit come out short.
pub fn project<E>(
    actual: &[f64],
    mask: Option<&[bool]>,
    x: &EntityX,
    run: impl Fn(Option<&[bool]>) -> Result<ProjectionFit, E>,
) -> Result<(ProjectionFit, Vec<f64>), E> {
    let events = event_mask(&x.history, mask, actual.len());
    let first = events.as_deref().map(|m| run(Some(m)));
    let mut fit = match first {
        Some(Ok(fit)) => fit,
        _ => run(mask)?,
    };
    let season = fit.periods.iter().copied().max().unwrap_or(1);
    let base = baseline(actual, &fit.residuals, mask, season);
    let effects = self::fit(actual, &base, &x.history);
    fit.point = (fit.point.iter().enumerate())
        .map(|(t, p)| p * factor(&effects, &x.future, t))
        .collect();
    fit.residuals = (base.iter().enumerate())
        .map(|(t, f)| f.map(|f| actual[t] - f * factor(&effects, &x.history, t)))
        .collect();
    Ok((fit, effects))
}

/// `a · v = b` by Gaussian elimination with partial pivoting; `None` when singular.
fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for c in 0..n {
        let p = (c..n).max_by(|i, j| a[*i][c].abs().total_cmp(&a[*j][c].abs()))?;
        if a[p][c].abs() < 1e-12 {
            return None;
        }
        a.swap(c, p);
        b.swap(c, p);
        for r in c + 1..n {
            let m = a[r][c] / a[c][c];
            for k in c..n {
                a[r][k] -= m * a[c][k];
            }
            b[r] -= m * b[c];
        }
    }
    let mut v = vec![0.0; n];
    for r in (0..n).rev() {
        let s: f64 = (r + 1..n).map(|k| a[r][k] * v[k]).sum();
        v[r] = (b[r] - s) / a[r][r];
    }
    v.iter().all(|x| x.is_finite()).then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regressor_effect_is_recovered_and_a_constant_one_gets_none() {
        let n = 60;
        let promo: Vec<f64> = (0..n).map(|t| f64::from(t % 5 == 0)).collect();
        let flat = vec![1.0; n];
        let base: Vec<f64> = (0..n).map(|t| 20.0 + (t % 7) as f64).collect();
        let actual: Vec<f64> = (0..n).map(|t| base[t] * (1.0 + 0.4 * promo[t])).collect();
        let known: Vec<Option<f64>> = base.iter().map(|b| Some(*b)).collect();
        let beta = fit(&actual, &known, &[promo.clone(), flat]);
        assert!((beta[0] - 0.4).abs() < 1e-9, "{beta:?}");
        assert_eq!(beta[1], 0.0, "a regressor that never moved");
        assert_eq!(
            fit(&actual[..10], &known[..10], &[promo[..10].to_vec()])[0],
            0.0
        );
    }

    /// Sparse regressors mask their steps from the baseline fit; dense ones mask nothing.
    #[test]
    fn only_sparse_regressors_mask_their_steps() {
        let promo: Vec<f64> = (0..10).map(|t| f64::from(t == 3)).collect();
        let m = event_mask(&[promo], None, 10).unwrap();
        assert_eq!(m.iter().filter(|k| !**k).count(), 1);
        assert!(!m[3]);
        let temperature: Vec<f64> = (0..10).map(|t| 10.0 + t as f64).collect();
        assert!(event_mask(&[temperature], None, 10).is_none());
        // An event step's baseline is the fitted value a season away.
        let actual = [10.0, 11.0, 30.0, 13.0];
        let residuals = [Some(0.0), Some(1.0), None, Some(1.0)];
        let b = baseline(&actual, &residuals, None, 2);
        assert_eq!(b, vec![Some(10.0), Some(10.0), Some(10.0), Some(12.0)]);
    }
}
