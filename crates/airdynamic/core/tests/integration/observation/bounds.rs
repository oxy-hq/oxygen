//! Rows L1 refuses before they are counted or kept: an observed row whose `t` is outside the
//! window, and a row whose target weight is not positive.

use super::*;

#[tokio::test]
async fn observed_row_outside_the_window_is_refused() {
    let module = Scripted(scripted(&[
        ("A", D - 3, 5.0, 5.0, CensorKind::Exact),
        ("A", D, 6.0, 6.0, CensorKind::Exact),
        ("A", D + 2, 7.0, INF, CensorKind::Unsettled),
    ]));
    let p = ports(semantic_with(&[day("A", D, Some(6.0))]), Arc::new(module));
    let out = run(&p, &default_window(), &Prior::default()).await;
    assert_eq!(
        obs_rows(&out.observations),
        vec![(units("A"), D, 6.0, 6.0, CensorKind::Exact)]
    );
    assert_eq!(
        found(&out, CheckCode::InvalidRow),
        vec![
            (Some(units("A")), Some(D - 3), 1),
            (Some(units("A")), Some(D + 2), 1),
        ]
    );
    assert!(
        found(&out, CheckCode::Unsettled).is_empty(),
        "refused, not counted"
    );
    assert_eq!(out.earliest_changed, Some(D));
}

#[tokio::test]
async fn non_positive_value_weight_is_refused() {
    let ds = [
        day("A", D, Some(4.0)),
        day("B", D, Some(2.0)),
        day("C", D, Some(3.0)),
    ];
    let mut rows = daily(&ds);
    let margins = [Some(2.0), Some(0.0), Some(-1.0)];
    rows.columns
        .insert("items.margin".into(), Column::F64(margins.to_vec()));
    let s = Arc::new(FakeSemantic::default());
    s.set(&MAIN, rows);
    let out = run(&ports(s, fake()), &default_window(), &Prior::default()).await;
    assert_eq!(
        obs_rows(&out.observations),
        vec![(units("A"), D, 4.0, 4.0, CensorKind::Exact)]
    );
    assert_eq!(
        found(&out, CheckCode::InvalidRow),
        vec![
            (Some(units("B")), Some(D), 1),
            (Some(units("C")), Some(D), 1)
        ]
    );
    let w: Vec<_> = out.weights.iter().map(|(k, v)| (k.clone(), *v)).collect();
    assert_eq!(
        w,
        vec![((units("A"), D), 2.0)],
        "only a positive weight is kept"
    );
}
