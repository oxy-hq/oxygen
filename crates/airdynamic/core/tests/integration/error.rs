use oxy_airdynamic::error::IssueCode;

/// `IssueCode` bytes are stored with validation results; never renumber.
#[test]
fn issue_codes_are_pinned() {
    use IssueCode::*;
    let all = [
        NanValue,
        LoAboveHi,
        NonMonotoneQuantiles,
        QuantileOutsideSupport,
        ObsOutsideSupport,
        Leak,
        AfterSettled,
        NegativeHorizon,
        DuplicateId,
    ];
    for (i, c) in all.into_iter().enumerate() {
        assert_eq!(c as u8, i as u8, "{c:?}");
        assert!(!c.reason().is_empty());
    }
}
