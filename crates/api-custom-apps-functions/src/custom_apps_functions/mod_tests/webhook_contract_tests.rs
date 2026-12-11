use super::function_webhook_contract;
use oxy_custom_apps_runtime::function_trigger::WebhookContract;

fn manifest(webhook: serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "route": true, "webhook": webhook })
}

#[test]
fn reads_a_complete_declaration() {
    let m = manifest(serde_json::json!({
        "secretVar": "UBER_SIGNING_KEYS",
        "signatureHeader": "x-uber-signature",
        "encoding": "base64",
    }));
    assert_eq!(
        function_webhook_contract(&m),
        Some(WebhookContract {
            secret_var: "UBER_SIGNING_KEYS".to_string(),
            signature_header: "x-uber-signature".to_string(),
            encoding: "base64".to_string(),
            signature_prefix: None,
        })
    );
}

/// GitHub's `sha256=<hex>`: the prefix is part of the contract, so the
/// route strips exactly that and nothing it was not told about. An empty
/// string means none, so a manifest cannot declare a no-op prefix that
/// reads as "declared" in a listing.
#[test]
fn reads_a_signature_prefix() {
    let m = manifest(serde_json::json!({
        "secretVar": "GITHUB_WEBHOOK_SECRET",
        "signatureHeader": "x-hub-signature-256",
        "signaturePrefix": "sha256=",
    }));
    assert_eq!(
        function_webhook_contract(&m)
            .unwrap()
            .signature_prefix
            .as_deref(),
        Some("sha256=")
    );
    let m = manifest(serde_json::json!({
        "secretVar": "K",
        "signatureHeader": "x-sig",
        "signaturePrefix": "",
    }));
    assert_eq!(
        function_webhook_contract(&m).unwrap().signature_prefix,
        None
    );
}

/// Hex is the default because it is what most providers send (Uber included),
/// so the common manifest does not have to say so.
#[test]
fn encoding_defaults_to_hex() {
    let m = manifest(serde_json::json!({
        "secretVar": "K",
        "signatureHeader": "x-sig",
    }));
    assert_eq!(function_webhook_contract(&m).unwrap().encoding, "hex");
}

/// No `webhook:` block is the 404 case — the function exists and is
/// invocable by its owner, but it is not a webhook endpoint, and an
/// anonymous caller learns nothing about it.
#[test]
fn a_function_without_a_webhook_block_has_no_contract() {
    let m = serde_json::json!({ "route": true, "timeoutSeconds": 30 });
    assert_eq!(function_webhook_contract(&m), None);
}

/// A half-written declaration must fail CLOSED. Both of these would
/// otherwise leave an anonymous route with nothing to verify against: no
/// secret to check, or no header to read the signature from.
#[test]
fn an_incomplete_declaration_yields_no_contract() {
    for partial in [
        serde_json::json!({ "signatureHeader": "x-sig" }),
        serde_json::json!({ "secretVar": "K" }),
        serde_json::json!({}),
    ] {
        assert_eq!(
            function_webhook_contract(&manifest(partial.clone())),
            None,
            "incomplete webhook block yielded a contract: {partial}"
        );
    }
}

/// An unparseable manifest is not a webhook endpoint either — it must not
/// panic, and it must not resolve to a contract.
#[test]
fn a_malformed_manifest_yields_no_contract() {
    assert_eq!(
        function_webhook_contract(&serde_json::json!("not an object")),
        None
    );
}
