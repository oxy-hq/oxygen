//! [`Event::from_row`] undoes [`Event::serialize`], for core and domain events.

use super::*;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event_type", rename_all = "snake_case")]
enum Shop {
    Sold {
        units: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    Closed,
}

impl DomainEvents for Shop {}

fn round_trip(event: Event<Shop>) -> Event<Shop> {
    let (event_type, payload) = event.serialize();
    Event::from_row(&event_type, &payload).expect("a serialized row reads back")
}

#[test]
fn a_domain_event_reads_back_as_written() {
    for written in [
        Shop::Sold {
            units: 3,
            note: Some("bulk".into()),
        },
        Shop::Sold {
            units: 0,
            note: None,
        },
        Shop::Closed,
    ] {
        let expected = serde_json::to_value(&written).unwrap();
        let Event::Domain(read) = round_trip(Event::Domain(written)) else {
            panic!("a domain row decoded as a core event");
        };
        assert_eq!(serde_json::to_value(&read).unwrap(), expected);
    }
}

#[test]
fn a_core_event_reads_back_as_core() {
    let written = CoreEvent::LlmToken {
        token: "rev".into(),
        sub_spec_index: Some(2),
    };
    let expected = serde_json::to_value(&written).unwrap();
    let Event::Core(read) = round_trip(Event::Core(written)) else {
        panic!("a core row decoded as a domain event");
    };
    assert_eq!(serde_json::to_value(&read).unwrap(), expected);
}

#[test]
fn a_row_neither_side_knows_is_an_error() {
    let Err(err) = Event::<Shop>::from_row("restocked", &serde_json::json!({})) else {
        panic!("an unknown tag decoded");
    };
    assert!(err.to_string().contains("restocked"), "{err}");
    assert!(Event::<Shop>::from_row("closed", &serde_json::json!(3)).is_err());
}
