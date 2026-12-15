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
