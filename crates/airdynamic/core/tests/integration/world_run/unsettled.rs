//! D9: a day inside `settle_after` is `unsettled`, so no live score comes from it until it
//! settles, and VWE with no `value_weight` is WAPE.

use super::*;

/// The toy world with `settle_after: 3d` (so `settled_through = to_step(now - 3d)`).
fn three_day_world() -> World {
    let yaml = TOY.replace("settle_after: 2d", "settle_after: 3d");
    assert_ne!(yaml, TOY, "the fixture still says `settle_after: 2d`");
    World::new(parse_world(&yaml).unwrap())
}

/// The steps of the pusher's settled score rows, over every run so far: an unsettled day is
/// scored provisionally (`settled = false`, kind `unsettled`) and read by nothing.
fn pusher_settled(w: &World) -> BTreeSet<i64> {
    let mut out = BTreeSet::new();
    for run in w.score_runs() {
        let s = &run.scores;
        for i in (0..s.len()).filter(|&i| s.settled[i] && &*s.producer[i].family == "pusher") {
            out.insert(s.t[i]);
        }
    }
    out
}

#[tokio::test]
async fn no_live_score_from_an_unsettled_day() {
    let w = three_day_world();
    let cells: Vec<Cell> = (101..=105).map(|t| Cell::exact("A", t, 15.0)).collect();
    w.observe(&cells);
    w.vendor(&[]);
    let rows: Vec<(&'static str, i64)> = (101..=105).map(|t| ("A", t)).collect();
    w.push(&rows).await;

    // One day on: `to = 105`, `settled_through = 103`; days 104 and 105 are inside the window.
    w.run().await.unwrap();
    let first = w.last_score_run();
    let settled_through = 103;
    let s = &first.scores;
    assert!(
        (0..s.len()).all(|i| !s.settled[i] || s.t[i] <= settled_through),
        "a settled score past settled_through: {:?}",
        s.t
    );
    assert_eq!(pusher_settled(&w), BTreeSet::from([101, 102, 103]));
    let past: Vec<_> = (0..s.len()).filter(|&i| s.t[i] > settled_through).collect();
    assert!(!past.is_empty() && past.iter().all(|&i| s.kind[i] == CensorKind::Unsettled));

    // Three days later the same days are settled, and now they score.
    w.clock.advance(3 * DAY_US);
    w.observe(&cells);
    w.run().await.unwrap();
    assert_eq!(
        pusher_settled(&w),
        BTreeSet::from([101, 102, 103, 104, 105])
    );
    let winners = w.store.scored(WS, "toy");
    for t in 104..=105 {
        assert_eq!(winners[&pusher_id(t)].0, CensorKind::Exact, "day {t}");
    }
}

#[tokio::test]
async fn vwe_equals_wape_on_exact_rows() {
    let w = World::new(toy_def());
    let names: Vec<&'static str> = (0..20)
        .map(|i| &*Box::leak(format!("e{i:02}").into_boxed_str()))
        .collect();
    let actuals: Vec<f64> = (0..20).map(|i| 8.0 + 3.0 * f64::from(i)).collect();
    let cells: Vec<Cell> = names
        .iter()
        .zip(&actuals)
        .map(|(e, y)| Cell::exact(e, 101, *y))
        .collect();
    w.observe(&cells);
    w.vendor(&[]);
    let rows: Vec<(&'static str, i64)> = names.iter().map(|e| (*e, 101)).collect();
    w.push(&rows).await;
    w.run().await.unwrap();

    let s = w.last_score_run().scores;
    let mine: Vec<usize> = (0..s.len())
        .filter(|&i| &*s.producer[i].family == "pusher")
        .collect();
    assert_eq!(mine.len(), 20);
    assert!(mine.iter().all(|&i| s.value_weight[i].is_none()));
    let (num, den) = mine.iter().fold((0.0, 0.0), |(n, d), &i| {
        (n + s.residual[i].abs(), d + s.y_ref[i])
    });
    let forecast = 20.0; // the pusher's median
    let want =
        actuals.iter().map(|y| (forecast - y).abs()).sum::<f64>() / actuals.iter().sum::<f64>();
    close("vwe", num / den, want);
}
