use super::success_sse_body;

/// The terminal frame carries the status the FUNCTION returned.
///
/// This was hardcoded `200`, so a handler answering 403 framed as a success
/// and the SDK resolved it. Asserted on the pure helper because the failure
/// is invisible from here — it surfaces as a client that never sees a
/// rejection, three layers away.
#[test]
fn the_done_frame_carries_the_status_it_was_given() {
    let body = success_sse_body(r#"{"error":"forbidden"}"#, 403);
    assert!(
        body.contains(r#""status":403"#),
        "the done frame must report the function's status: {body}"
    );
    // And the payload still arrives as a parsed value, not a re-encoded
    // string — the property the SDK's single `JSON.parse` depends on.
    assert!(
        body.contains(r#"data: {"error":"forbidden"}"#),
        "the body must be emitted as a JSON value: {body}"
    );
}

/// A 2xx that is not 200 is passed through unaltered.
///
/// A naive `status == 200` check anywhere in this path would turn every
/// 201 or 204 into a rejection on the SDK side.
#[test]
fn a_created_status_is_not_normalised_to_200() {
    assert!(success_sse_body("{}", 201).contains(r#""status":201"#));
}

/// A replay of a row written before `result_status` existed reports 200.
///
/// Those rows genuinely do not know what they returned, and 200 is what
/// they were already being reported as — so the fallback is the status quo
/// rather than an assertion. Pinned because a backfill to some other
/// default would silently change what every historical replay claims.
#[test]
fn a_missing_stored_status_replays_as_200() {
    let stored: Option<i16> = None;
    let body = success_sse_body("{}", stored.unwrap_or(200) as u16);
    assert!(body.contains(r#""status":200"#), "{body}");
}
