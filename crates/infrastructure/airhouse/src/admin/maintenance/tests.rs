use super::*;
use chrono::Duration;
use proptest::prelude::*;

fn now() -> DateTime<Utc> {
    DateTime::from_timestamp(1_900_000_000, 0).unwrap()
}

fn pause(reason: String, until: Option<DateTime<Utc>>) -> Pause {
    Pause {
        reason,
        paused_by: "x".repeat(MAX_PAUSED_BY_CHARS + 1),
        paused_until: until,
    }
}

#[test]
fn a_reason_is_bounded_by_characters_and_the_name_is_cut() {
    let longest = "é".repeat(MAX_REASON_CHARS);
    let ok = validate(pause(longest.clone(), None), now()).unwrap();
    assert_eq!(ok.reason, longest);
    assert_eq!(ok.paused_by.chars().count(), MAX_PAUSED_BY_CHARS);
    assert!(validate(pause(format!("{longest}é"), None), now()).is_err());
}

#[test]
fn an_end_must_be_after_now() {
    assert!(validate(pause("r".into(), Some(now())), now()).is_err());
    let later = now() + Duration::seconds(1);
    assert!(validate(pause("r".into(), Some(later)), now()).is_ok());
}

#[test]
fn each_status_has_one_outcome() {
    let json = r#"{"error":"why"}"#;
    assert_eq!(refusal(400, json), MaintenanceError::Invalid("why".into()));
    assert_eq!(refusal(404, ""), MaintenanceError::NoRoute);
    assert_eq!(refusal(405, json), MaintenanceError::NoRoute);
    assert_eq!(refusal(409, json), MaintenanceError::Paused);
    assert_eq!(refusal(401, ""), MaintenanceError::Unauthorized);
    assert_eq!(refusal(403, ""), MaintenanceError::Forbidden);
    assert_eq!(
        refusal(500, json),
        MaintenanceError::Upstream("Airhouse answered 500: why".into())
    );
}

proptest! {
    /// Any status and any body end as an outcome with something to say.
    #[test]
    fn every_answer_has_words(status in 100u16..=599, body in ".{0,200}") {
        prop_assert!(!refusal(status, &body).to_string().is_empty());
    }
}
