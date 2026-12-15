use oxy_airdynamic::attribute::attribute;
use oxy_airdynamic::error::KernelError;
use oxy_airdynamic_wire::codes::Verdict;

#[test]
fn attribute_table() {
    let v = attribute(
        &[0.2, 0.5, 0.9, 0.9, 0.9, 0.1],
        0.5,
        &[Some(true), Some(true), Some(false), None, Some(true), None],
    )
    .unwrap();
    assert_eq!(
        v,
        vec![
            Verdict::ModelWrong,
            Verdict::AcceptedRisk,
            Verdict::DecisionWrong,
            Verdict::DecisionWrong,
            Verdict::AcceptedRisk,
            Verdict::ModelWrong,
        ]
    );
}

#[test]
fn attribute_refusals() {
    assert!(matches!(
        attribute(&[0.5], 0.5, &[]),
        Err(KernelError::Shape { .. })
    ));
    assert!(matches!(
        attribute(&[f64::NAN], 0.5, &[None]),
        Err(KernelError::InvalidRow { row: 0, .. })
    ));
    assert!(matches!(
        attribute(&[0.5], 1.0, &[None]),
        Err(KernelError::Param(_))
    ));
}

#[test]
fn attribute_refuses_a_probability_outside_the_unit_interval() {
    for bad in [-0.1, 1.5, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(
            matches!(
                attribute(&[0.5, bad], 0.5, &[None, None]),
                Err(KernelError::InvalidRow { row: 1, .. })
            ),
            "{bad}"
        );
    }
    // The bounds themselves are probabilities.
    attribute(&[0.0, 1.0], 0.5, &[None, Some(true)]).unwrap();
}
