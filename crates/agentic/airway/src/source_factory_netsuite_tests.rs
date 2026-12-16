//! The `netsuite` arm's tests, out of `source_factory.rs` to keep it under the
//! file-size limit. The shared helpers stay in its `tests` module.

use serde_json::{Value, json};

use super::tests::{build, cfg, refusal};
use super::*;
use crate::config::SourceConfig;

/// A netsuite config with everything valid except the one field under test,
/// so each case fails for exactly one reason.
fn netsuite_cfg(extra: serde_json::Map<String, Value>) -> SourceConfig {
    let mut obj = json!({
        "account_id": "4544316",
        "client_id": "cid",
        "certificate_id": "kid",
        "private_key_pem": "-----BEGIN PRIVATE KEY-----\nx\n-----END PRIVATE KEY-----\n",
    })
    .as_object()
    .expect("object")
    .clone();
    obj.extend(extra);
    cfg("netsuite", Value::Object(obj))
}

/// The signing algorithm is a *security* default, and it lives upstream.
/// If airway ever changes `SigningAlgorithm::default`, every existing
/// netsuite pipeline silently changes how it signs — with no CI signal and
/// a now-false comment. Pinned here the way this file pins its other
/// cross-crate contracts.
#[test]
fn netsuite_default_algorithm_is_ps256() {
    assert_eq!(
        SigningAlgorithm::default(),
        SigningAlgorithm::parse("PS256").expect("PS256 parses"),
        concat!(
            "the documented default changed upstream — update the field ",
            "doc on NetSuiteParams::algorithm before taking this",
        )
    );
}

/// A non-positive lookback puts the cold-start window at or after now, so
/// the first run of a new pipeline returns nothing and reads as an empty
/// account — the silent-failure class this wiring is careful about.
#[test]
fn netsuite_rejects_a_non_positive_lookback() {
    for days in [0, -30] {
        let msg = refusal(build(&netsuite_cfg(
            json!({ "lookback_days": days })
                .as_object()
                .unwrap()
                .clone(),
        )));
        assert!(msg.contains("lookback_days"), "{msg}");
        assert!(!msg.contains("  "), "collapsed whitespace: {msg}");
    }
}

/// `resources: []` means "all" at the top level of `.airway.yml` but reaches
/// the connector verbatim from here, so the ambiguous form is refused rather
/// than silently resolved to one meaning or the other.
#[test]
fn netsuite_rejects_an_empty_resource_list() {
    let msg = refusal(build(&netsuite_cfg(
        json!({ "resources": [] }).as_object().unwrap().clone(),
    )));
    assert!(msg.contains("resources"), "{msg}");
    assert!(msg.contains("Omit the key"), "{msg}");
    assert!(!msg.contains("  "), "collapsed whitespace: {msg}");
}

/// An unset secret reaches `build_netsuite` in three shapes, and all three
/// must name the secret rather than the struct field:
///
/// * resolved to `""` — the executor *skips the insert*, so the field
///   arrives **absent**; `#[serde(default)]` is what turns that into `""`
/// * resolved to whitespace — `is_empty()` is false, so it is inserted
///   verbatim
/// * written blank in YAML with no `_var` at all — passes through
///
/// Without the default, the first shape fails as `missing field
/// 'private_key_pem'`, which names the struct rather than the credential
/// an operator has to go and set.
#[test]
fn netsuite_names_the_secret_when_the_resolved_key_is_empty() {
    // The shape the executor actually produces: an empty resolved secret is
    // treated as unset, so the field is *absent*, not `""`. Without
    // `#[serde(default)]` this fails as `missing field \`private_key_pem\``
    // — naming the struct rather than the secret to go and fix.
    let absent = refusal(build(&cfg(
        "netsuite",
        json!({
            "account_id": "4544316",
            "client_id": "cid",
            "certificate_id": "kid",
        }),
    )));
    assert!(absent.contains("private_key_var"), "{absent}");
    assert!(!absent.contains("  "), "collapsed whitespace: {absent}");

    // And a hand-written blank in YAML, which arrives as itself.
    let msg = refusal(build(&cfg(
        "netsuite",
        json!({
            "account_id": "4544316",
            "client_id": "cid",
            "certificate_id": "kid",
            "private_key_pem": "   ",
        }),
    )));
    assert!(msg.contains("private_key_var"), "{msg}");
    assert!(msg.contains("newlines"), "{msg}");
    // Not just `contains`. These messages have twice shipped with a run of
    // literal spaces mid-sentence — "... check that              `private_
    // key_var` ..." — while every `contains` assertion still passed. The
    // cause was the patch tooling used to write them, not rustfmt: a `\`
    // continuation is a correct Rust idiom and the `lookback_days` message
    // above relies on it. Asserting no double space is what catches it.
    assert!(
        !msg.contains("  "),
        "message has collapsed whitespace: {msg}"
    );
}

/// The file's convention for the `_var` -> resolved-field contract: an
/// unsubstituted var key must not sail through as an unknown field.
#[test]
fn netsuite_rejects_unresolved_var_key() {
    let msg = refusal(build(&cfg(
        "netsuite",
        json!({
            "account_id": "4544316",
            "client_id": "cid",
            "certificate_id": "kid",
            // Left un-substituted: the executor failed to resolve it.
            "private_key_var": "NETSUITE_PRIVATE_KEY",
        }),
    )));
    assert!(msg.contains("private_key_var"), "{msg}");
}

/// A throwaway RSA key, copied from airway's own netsuite test fixture, so
/// a test can get past `NetSuiteSource::new` (which parses the PEM) and
/// reach the builder calls after it. Not a credential for anything.
const NETSUITE_TEST_KEY: &str = include_str!("testdata/netsuite_test_key.pem");

/// [`netsuite_cfg`] with a PEM that actually parses, for the cases that
/// must build rather than be refused.
fn netsuite_buildable_cfg(extra: Value) -> SourceConfig {
    let mut extra = extra.as_object().expect("object").clone();
    extra.insert("private_key_pem".into(), NETSUITE_TEST_KEY.into());
    netsuite_cfg(extra)
}

/// Both YAML spellings airway accepts reach `NetSuiteParams` intact — the
/// key used to be refused outright by `deny_unknown_fields`.
#[test]
fn netsuite_params_read_transaction_custom_fields_in_both_forms() {
    use airway::connector::sources::netsuite::CustomFieldKind;
    let params: NetSuiteParams = serde_json::from_value(json!({
        "account_id": "4544316",
        "client_id": "cid",
        "certificate_id": "kid",
        "private_key_pem": "x",
        "transaction_custom_fields": [
            "custbody_po_delay_reason",
            { "id": "custbody_po_expected_ship_date", "type": "date" },
            { "id": "custbody_po_status", "type": "list" },
            { "id": "custbody_po_total_cbm" },
        ],
    }))
    .expect("deserialize");
    assert_eq!(
        params.transaction_custom_fields,
        Some(vec![
            TransactionCustomField::new("custbody_po_delay_reason", CustomFieldKind::Raw),
            TransactionCustomField::new("custbody_po_expected_ship_date", CustomFieldKind::Date),
            TransactionCustomField::new("custbody_po_status", CustomFieldKind::List),
            TransactionCustomField::new("custbody_po_total_cbm", CustomFieldKind::Raw),
        ])
    );
}

/// A misspelled key inside the object form is refused naming itself, not
/// dropped — the same guarantee `deny_unknown_fields` gives one level up.
#[test]
fn netsuite_refuses_a_misspelled_custom_field_key() {
    let err = serde_json::from_value::<NetSuiteParams>(json!({
        "account_id": "4544316",
        "client_id": "cid",
        "certificate_id": "kid",
        "private_key_pem": "x",
        "transaction_custom_fields": [{ "id": "custbody_x", "typ": "date" }],
    }))
    .expect_err("unknown inner key must be refused");
    assert!(err.to_string().contains("typ"), "{err}");
}

/// The list must reach `with_transaction_custom_fields`, not just parse:
/// a field that deserializes and is never handed to the connector is the
/// accept-and-drop failure this wiring exists to avoid. airway refuses an
/// id outside `^custbody[a-z0-9_]+$` (it is spliced into SuiteQL), so that
/// refusal surfacing here proves the call is made.
#[test]
fn netsuite_hands_custom_fields_to_the_connector() {
    let msg = refusal(build(&netsuite_buildable_cfg(json!({
        "transaction_custom_fields": ["CUSTBODY_X"],
    }))));
    assert!(msg.contains("CUSTBODY_X"), "{msg}");
    assert!(msg.contains("custbody"), "{msg}");

    let msg = refusal(build(&netsuite_buildable_cfg(json!({
        "transaction_custom_fields": [
            "custbody_a",
            { "id": "custbody_a", "type": "date" },
        ],
    }))));
    assert!(msg.contains("configured twice"), "{msg}");
}

/// A config without the key builds as before, and the resources that
/// airway made opt-in stay opt-in through this factory.
#[test]
fn netsuite_without_custom_fields_builds_the_default_source() {
    let source = build(&netsuite_buildable_cfg(json!({}))).expect("builds");
    let names: Vec<_> = source.resources().into_iter().map(|r| r.name).collect();
    assert!(names.contains(&"transactions".to_string()), "{names:?}");
    assert!(!names.contains(&"vendors".to_string()), "{names:?}");
    assert!(!names.contains(&"system_notes".to_string()), "{names:?}");
}

/// The new resources are enabled through the connector-level `resources`,
/// which `build_netsuite` already passes through; no oxy change is needed
/// for them beyond the custom-field list `system_notes` is scoped to.
#[test]
fn netsuite_opts_into_vendors_and_system_notes_via_resources() {
    let source = build(&netsuite_buildable_cfg(json!({
        "resources": ["transactions", "vendors", "system_notes"],
        "transaction_custom_fields": [
            { "id": "custbody_po_expected_ship_date", "type": "date" },
            "custbody_po_delay_reason",
        ],
    })))
    .expect("builds");
    let mut names: Vec<_> = source.resources().into_iter().map(|r| r.name).collect();
    names.sort();
    assert_eq!(names, ["system_notes", "transactions", "vendors"]);
}
