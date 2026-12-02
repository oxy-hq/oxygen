use std::collections::BTreeMap;

use super::*;

fn edge(yaml: &str) -> CausalEdgeSpec {
    serde_yaml::from_str(yaml).expect("an edge")
}

/// Deterministic noise in [-1, 1): a fixed-seed LCG, so a test reads the same every run.
fn noise(seed: u64) -> impl FnMut() -> f64 {
    let mut s = seed;
    move || {
        s = s
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((s >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
    }
}

/// `entities` entities over `steps` steps, the driver moving through `spend(e, t)` and the
/// target from `respond(level, x_t)` plus noise of `scale`.
fn histories(
    entities: usize,
    steps: usize,
    spend: impl Fn(usize, usize) -> f64,
    respond: impl Fn(f64, &[f64], usize) -> f64,
    scale: f64,
) -> BTreeMap<String, EdgeHistory> {
    let mut n = noise(7);
    (0..entities)
        .map(|e| {
            let level = 50.0 + 25.0 * e as f64;
            let driver: Vec<f64> = (0..steps).map(|t| spend(e, t)).collect();
            let target = (0..steps)
                .map(|t| respond(level, &driver, t) + scale * n())
                .collect();
            let h = EdgeHistory {
                driver,
                target,
                observed: vec![true; steps],
            };
            (format!("e{e}"), h)
        })
        .collect()
}

fn spend(e: usize, t: usize) -> f64 {
    // Each entity's spend moves on its own cycle, from 0 to 300.
    150.0 + 150.0 * (((t + 3 * e) as f64) / 5.0).sin()
}

#[test]
fn an_add_edge_recovers_its_planted_slope() {
    let e = edge("driver: outputs.unmet\naffects: demand\nlag: 1\nform: add\nsource: fitted\n");
    let h = histories(
        4,
        200,
        spend,
        |lvl, d, t| lvl + 0.4 * if t >= 1 { d[t - 1] } else { 0.0 },
        2.0,
    );
    let f = fit_edge(&e, &h).unwrap();
    assert!((f.coefficient - 0.4).abs() < 0.01, "{f:?}");
    assert_eq!(f.entities, 4);
    assert_eq!(f.observations, 4 * 199);
    assert!(f.range.low < 0.4 && 0.4 < f.range.high, "{f:?}");
}

/// The ad response Phase 2 needs: lagged, saturating, multiplicative on each SKU's level.
#[test]
fn a_saturating_multiply_edge_recovers_its_planted_uplift() {
    let e = edge(
        "action: ad_spend\naffects: demand\nlag: 2\nform: multiply\nshape: saturating\nat: 100\nsource: fitted\n",
    );
    let truth = 0.3;
    let respond = |lvl: f64, d: &[f64], t: usize| {
        let x = if t >= 2 { d[t - 2] / 100.0 } else { 0.0 };
        lvl * (1.0 + truth * 2.0 * x / (1.0 + x))
    };
    let f = fit_edge(&e, &histories(5, 300, spend, respond, 3.0)).unwrap();
    assert!((f.coefficient - truth).abs() < 0.01, "{f:?}");
    assert!(f.t > 10.0, "{f:?}");
}

/// The adstock is applied to the history exactly as the engine applies it, after warm-up.
#[test]
fn a_carryover_edge_fits_on_the_adstock() {
    let e = edge(
        "action: ad_spend\naffects: demand\ncarryover: 7\nform: multiply\nat: 100\nsource: fitted\n",
    );
    let r = 0.05f64.powf(1.0 / 7.0);
    let respond = |lvl: f64, d: &[f64], t: usize| {
        let mut a = 0.0;
        for x in &d[..=t] {
            a = (1.0 - r) * x + r * a;
        }
        lvl * (1.0 + 0.2 * a / 100.0)
    };
    let f = fit_edge(&e, &histories(3, 300, spend, respond, 1.0)).unwrap();
    assert!((f.coefficient - 0.2).abs() < 0.01, "{f:?}");
    assert_eq!(f.observations, 3 * (300 - 7));
}

/// Masked steps (out of stock: demand unreadable) are never read.
#[test]
fn masked_steps_are_left_out() {
    let e = edge("driver: outputs.unmet\naffects: demand\nlag: 1\nform: add\nsource: fitted\n");
    let mut h = histories(
        2,
        100,
        spend,
        |lvl, d, t| lvl + 0.5 * if t >= 1 { d[t - 1] } else { 0.0 },
        1.0,
    );
    for hist in h.values_mut() {
        for t in (0..100).step_by(3) {
            hist.observed[t] = false;
            hist.target[t] = 0.0; // a stockout's zero, which would bias the slope
        }
    }
    let f = fit_edge(&e, &h).unwrap();
    assert!((f.coefficient - 0.5).abs() < 0.01, "{f:?}");
}

#[test]
fn a_driver_that_never_moved_is_refused() {
    let e = edge("action: ad_spend\naffects: demand\nform: multiply\nat: 100\nsource: fitted\n");
    let h = histories(3, 100, |_, _| 100.0, |lvl, _, _| lvl, 1.0);
    let err = fit_edge(&e, &h).unwrap_err();
    assert!(err.contains("never moved"), "{err}");
}

#[test]
fn an_effect_lost_in_noise_is_refused() {
    let e = edge("driver: outputs.unmet\naffects: demand\nlag: 1\nform: add\nsource: fitted\n");
    let h = histories(
        2,
        60,
        spend,
        |lvl, d, t| lvl + 0.001 * if t >= 1 { d[t - 1] } else { 0.0 },
        50.0,
    );
    let err = fit_edge(&e, &h).unwrap_err();
    assert!(err.contains("indistinguishable from zero"), "{err}");
}

#[test]
fn too_little_history_is_refused() {
    let e = edge("driver: outputs.unmet\naffects: demand\nlag: 1\nform: add\nsource: fitted\n");
    let h = histories(3, 8, spend, |lvl, _, _| lvl, 1.0);
    let err = fit_edge(&e, &h).unwrap_err();
    assert!(err.contains("too few observed steps"), "{err}");
}

/// An effect far outside what the shape can express lands on the range's end: refused,
/// not reported as 20.
#[test]
fn a_fit_at_the_edge_of_the_range_is_refused() {
    let e = edge(
        "action: ad_spend\naffects: demand\nform: multiply\nshape: saturating\nat: 100000\nsource: fitted\n",
    );
    let respond = |lvl: f64, d: &[f64], t: usize| lvl * (1.0 + d[t] / 50.0);
    let err = fit_edge(&e, &histories(3, 200, spend, respond, 0.5)).unwrap_err();
    assert!(err.contains("edge of the searched range"), "{err}");
}
