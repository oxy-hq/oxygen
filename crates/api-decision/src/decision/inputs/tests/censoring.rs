//! `censored:` picks how `fit_only_when` censors a join group: `group` (the default) leaves
//! a step out for every entity when one is masked there; `per_entity_nearest` leaves it out
//! for that entity only, which reads its nearest observed day of the same phase instead.

use chrono::NaiveDateTime;

use super::*;

const PRICE: &str = "{ source: empirical, measure: sales.price, time_dimension: sales.day, \
                     fit_only_when: in_stock, censored: per_entity_nearest }";
const DEMAND: &str = "{ source: projection, measure: sales.units, time_dimension: sales.day, \
                      fit_only_when: in_stock, censored: per_entity_nearest }";
const PRICE_GROUP: &str = "{ source: empirical, measure: sales.price, time_dimension: sales.day, \
                           fit_only_when: in_stock }";

/// `rows` without the days `out(k)` holds (k days back): the `in_stock` read.
fn in_stock(
    rows: Vec<(NaiveDateTime, f64)>,
    out: impl Fn(i64) -> bool,
) -> Vec<(NaiveDateTime, f64)> {
    rows.into_iter()
        .filter(|(t, _)| !out((day(0) - *t).num_days()))
        .collect()
}

/// A is out 20..=25 days back, B 40..=45. Each one's price on its own stockout days is 999;
/// B's price while A was out is 500 + k, days B could sell.
fn two_skus() -> Fake {
    let a_out = |k: i64| (20..=25).contains(&k);
    let b_out = |k: i64| (40..=45).contains(&k);
    let a = move |k: i64| if a_out(k) { 999.0 } else { 3.0 };
    let b = move |k: i64| match k {
        _ if b_out(k) => 999.0,
        _ if a_out(k) => 500.0 + k as f64,
        _ => 4.0,
    };
    Fake::default()
        .with("sales.price", None, "A", daily(70, 0, a))
        .with(
            "sales.price",
            Some("in_stock"),
            "A",
            in_stock(daily(70, 0, a), a_out),
        )
        .with("sales.price", None, "B", daily(70, 0, b))
        .with(
            "sales.price",
            Some("in_stock"),
            "B",
            in_stock(daily(70, 0, b), b_out),
        )
}

#[tokio::test]
async fn one_entitys_stockout_leaves_out_its_own_days_only() {
    let s = spec(&[("price", PRICE)]);
    let built = built(&s, &["A", "B"], &two_skus()).await.unwrap();
    assert_eq!(
        built.1.inputs["price"].observable_steps,
        Some(70),
        "no day is left out for every SKU because one SKU was out"
    );
    let rows = &paths_of(&built, &["A", "B"], s.seed, 200)["price"];
    assert!(
        rows.iter().flatten().all(|v| *v < 999.0),
        "drew a SKU's own stockout day"
    );
    // Rows are scenario-major, entity-minor: B is every second row.
    let b_rows = rows.iter().skip(1).step_by(2).flatten();
    assert!(
        b_rows.clone().any(|v| (520.0..=525.0).contains(v)),
        "B's in-stock days while A was out are kept"
    );
}

#[tokio::test]
async fn by_default_one_entitys_stockout_leaves_the_day_out_for_all() {
    let s = spec(&[("price", PRICE_GROUP)]);
    let built = built(&s, &["A", "B"], &two_skus()).await.unwrap();
    assert_eq!(built.1.inputs["price"].observable_steps, Some(58));
    let rows = &paths_of(&built, &["A", "B"], s.seed, 200)["price"];
    assert!(
        rows.iter().flatten().all(|v| *v < 500.0),
        "drew a day one SKU was out"
    );
}

#[tokio::test]
async fn censored_names_a_known_rule_and_needs_fit_only_when() {
    let bad = "{ source: empirical, measure: sales.price, time_dimension: sales.day, \
               fit_only_when: in_stock, censored: nearest }";
    let e = input_err(built(&spec(&[("price", bad)]), &["A", "B"], &two_skus()).await);
    assert!(
        e.why.contains("group") && e.why.contains("per_entity_nearest"),
        "{}",
        e.why
    );
    let bare = "{ source: empirical, measure: sales.price, time_dimension: sales.day, \
                censored: per_entity_nearest }";
    let e = input_err(built(&spec(&[("price", bare)]), &["A", "B"], &two_skus()).await);
    assert!(e.why.contains("fit_only_when"), "{}", e.why);
}

#[tokio::test]
async fn a_stockout_on_every_day_for_some_sku_still_builds() {
    // Ten SKUs, SKU j out every tenth day (k % 10 == j): every day some SKU is out, so a
    // group-wide mask would leave nothing to draw.
    let s = spec(&[("demand", DEMAND), ("price", PRICE)]);
    let names: Vec<String> = (0..10).map(|j| format!("S{j}")).collect();
    let mut fake = Fake::default();
    for (j, e) in names.iter().enumerate() {
        let out = move |k: i64| k % 10 == j as i64;
        let price = move |k: i64| if out(k) { 999.0 } else { 3.0 + j as f64 };
        let units = move |k: i64| if out(k) { 0.0 } else { demand(k) };
        fake = fake
            .with("sales.units", None, e, daily(70, 0, units))
            .with(
                "sales.units",
                Some("in_stock"),
                e,
                in_stock(daily(70, 0, units), out),
            )
            .with("sales.price", None, e, daily(70, 0, price))
            .with(
                "sales.price",
                Some("in_stock"),
                e,
                in_stock(daily(70, 0, price), out),
            );
    }
    let entities: Vec<&str> = names.iter().map(String::as_str).collect();
    let built = built(&s, &entities, &fake).await.unwrap();
    for input in ["demand", "price"] {
        assert_eq!(built.1.inputs[input].observable_steps, Some(70), "{input}");
    }
    let p = paths(&built, &entities, s.seed);
    assert!(
        p["price"].iter().flatten().all(|v| *v < 999.0),
        "drew a stockout day"
    );
    // The stockout zeros are out of the fit: demand stays near its ~20 level.
    let all: Vec<f64> = p["demand"].iter().flatten().copied().collect();
    let mean = all.iter().sum::<f64>() / all.len() as f64;
    assert!((17.0..24.0).contains(&mean), "mean demand {mean}");
}
