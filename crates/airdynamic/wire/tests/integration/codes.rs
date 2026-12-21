use oxy_airdynamic_wire::codes::{CensorKind, CoverState, Dir, HitKind, Verdict, WorldKind};

#[test]
fn kind_codes_are_pinned() {
    use CensorKind::*;
    for (i, k) in [Exact, Right, Left, Interval, Missing, Closed, Unsettled]
        .into_iter()
        .enumerate()
    {
        assert_eq!(k as u8, i as u8);
        assert_eq!(CensorKind::try_from(i as u8).unwrap(), k);
    }
    assert_eq!(Unsettled as u8, 6);
    assert!(CensorKind::try_from(7).is_err());

    for (i, k) in [CoverState::In, CoverState::Out, CoverState::Indet]
        .into_iter()
        .enumerate()
    {
        assert_eq!(k as u8, i as u8);
        assert_eq!(CoverState::try_from(i as u8).unwrap(), k);
    }
    assert!(CoverState::try_from(3).is_err());

    for (i, k) in [
        Verdict::ModelWrong,
        Verdict::DecisionWrong,
        Verdict::AcceptedRisk,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(k as u8, i as u8);
        assert_eq!(Verdict::try_from(i as u8).unwrap(), k);
    }
    assert!(Verdict::try_from(3).is_err());

    assert_eq!((Dir::Up as u8, Dir::Down as u8), (0, 1));
    assert_eq!(Dir::try_from(1).unwrap(), Dir::Down);
    assert!(Dir::try_from(2).is_err());

    assert_eq!((HitKind::Open as u8, HitKind::Close as u8), (0, 1));
    assert_eq!(HitKind::try_from(1).unwrap(), HitKind::Close);
    assert!(HitKind::try_from(2).is_err());
}

#[test]
fn world_kind_code_and_name_are_pinned() {
    assert_eq!((WorldKind::Real as u8, WorldKind::Sim as u8), (0, 1));
    assert_eq!(WorldKind::try_from(1).unwrap(), WorldKind::Sim);
    assert!(WorldKind::try_from(2).is_err());
    // The names are hashed into prediction ids.
    assert_eq!(WorldKind::Real.as_str(), "real");
    assert_eq!(WorldKind::Sim.as_str(), "sim");
}

#[test]
fn check_codes_are_pinned() {
    use oxy_airdynamic_wire::codes::CheckCode::{self, *};
    let all = [
        (Unsettled, "unsettled"),
        (Closed, "closed"),
        (Missing, "missing"),
        (AfterSettled, "after_settled"),
        (Leak, "leak"),
        (MutatedDecision, "mutated_decision"),
        (MutatedFirstSeen, "mutated_first_seen"),
        (LowCoverage, "low_coverage"),
        (Concentration, "concentration"),
        (SupportViolation, "support_violation"),
        (SupportUnfitted, "support_unfitted"),
        (InvalidRow, "invalid_row"),
        (Unchanged, "unchanged"),
        (StateMissing, "state_missing"),
    ];
    for (i, (c, name)) in all.into_iter().enumerate() {
        assert_eq!(c as u8, i as u8);
        assert_eq!(CheckCode::try_from(i as u8).unwrap(), c);
        assert_eq!(c.as_str(), name);
    }
    assert!(CheckCode::try_from(14).is_err());
}

#[test]
fn prediction_source_codes_are_pinned() {
    use oxy_airdynamic_wire::codes::PredictionSource::{self, *};
    for (i, (c, name)) in [
        (HostOp, "host_op"),
        (Http, "http"),
        (Warehouse, "warehouse"),
        (Twin, "twin"),
        (Oxygen, "oxygen"),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(c as u8, i as u8);
        assert_eq!(PredictionSource::try_from(i as u8).unwrap(), c);
        assert_eq!(c.as_str(), name);
    }
    assert!(PredictionSource::try_from(5).is_err());
}

#[test]
fn level_metric_names_are_pinned() {
    use oxy_airdynamic_wire::codes::LevelMetric;
    assert_eq!(LevelMetric::Pinball.as_str(), "pinball");
    assert_eq!(LevelMetric::Coverage.as_str(), "coverage");
    assert!(
        LevelMetric::Pinball < LevelMetric::Coverage,
        "score_levels sort pinball first"
    );
}

#[test]
fn oxygen_source_is_code_4() {
    use oxy_airdynamic_wire::codes::PredictionSource;
    assert_eq!(PredictionSource::Oxygen as u8, 4);
    assert_eq!(PredictionSource::Oxygen.as_str(), "oxygen");
}
