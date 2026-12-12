//! Pins the serialized form of the model configs whose `Option` fields skip
//! `None` (formerly `serde_with::skip_serializing_none`, now per-field
//! `skip_serializing_if`). The expected strings are what the macro produced:
//! an unset field is absent, never `null`.

use super::{AnthropicModelConfig, AzureModel, HeaderValue, OpenAIModelConfig};
use std::collections::HashMap;

fn one_header() -> Option<HashMap<String, HeaderValue>> {
    Some(HashMap::from([(
        "X-Org".to_string(),
        HeaderValue::Direct("acme".to_string()),
    )]))
}

fn openai(
    api_url: Option<String>,
    azure: Option<AzureModel>,
    headers: Option<HashMap<String, HeaderValue>>,
) -> OpenAIModelConfig {
    OpenAIModelConfig {
        name: "gpt".to_string(),
        model_ref: "gpt-4o".to_string(),
        key_var: "OPENAI_API_KEY".to_string(),
        api_url,
        azure,
        headers,
    }
}

fn anthropic(
    api_url: Option<String>,
    headers: Option<HashMap<String, HeaderValue>>,
) -> AnthropicModelConfig {
    AnthropicModelConfig {
        name: "claude".to_string(),
        model_ref: "claude-sonnet".to_string(),
        key_var: "ANTHROPIC_API_KEY".to_string(),
        api_url,
        headers,
    }
}

#[test]
fn openai_none_fields_are_left_out() {
    let json = serde_json::to_string(&openai(None, None, None)).unwrap();
    assert_eq!(
        json,
        r#"{"name":"gpt","model_ref":"gpt-4o","key_var":"OPENAI_API_KEY"}"#
    );
}

#[test]
fn openai_set_fields_serialize_and_round_trip() {
    let config = openai(
        Some("https://example.test/v1".to_string()),
        Some(AzureModel {
            azure_deployment_id: "dep".to_string(),
            azure_api_version: "2024-06-01".to_string(),
        }),
        one_header(),
    );
    let json = serde_json::to_string(&config).unwrap();
    assert_eq!(
        json,
        r#"{"name":"gpt","model_ref":"gpt-4o","key_var":"OPENAI_API_KEY","api_url":"https://example.test/v1","azure_deployment_id":"dep","azure_api_version":"2024-06-01","headers":{"X-Org":"acme"}}"#
    );
    let back: OpenAIModelConfig = serde_json::from_str(&json).unwrap();
    assert_eq!(serde_json::to_string(&back).unwrap(), json);
}

#[test]
fn openai_absent_api_url_deserializes_to_the_default() {
    let back: OpenAIModelConfig =
        serde_json::from_str(r#"{"name":"gpt","model_ref":"gpt-4o","key_var":"OPENAI_API_KEY"}"#)
            .unwrap();
    assert_eq!(back.api_url.as_deref(), Some(super::OPENAI_API_URL));
    assert!(back.azure.is_none());
    assert!(back.headers.is_none());
}

#[test]
fn anthropic_none_fields_are_left_out() {
    let json = serde_json::to_string(&anthropic(None, None)).unwrap();
    assert_eq!(
        json,
        r#"{"name":"claude","model_ref":"claude-sonnet","key_var":"ANTHROPIC_API_KEY"}"#
    );
}

#[test]
fn anthropic_set_fields_serialize_and_round_trip() {
    let config = anthropic(Some("https://example.test/v1".to_string()), one_header());
    let json = serde_json::to_string(&config).unwrap();
    assert_eq!(
        json,
        r#"{"name":"claude","model_ref":"claude-sonnet","key_var":"ANTHROPIC_API_KEY","api_url":"https://example.test/v1","headers":{"X-Org":"acme"}}"#
    );
    let back: AnthropicModelConfig = serde_json::from_str(&json).unwrap();
    assert_eq!(serde_json::to_string(&back).unwrap(), json);
}

#[test]
fn none_fields_are_left_out_of_yaml_too() {
    let yaml = serde_yaml::to_string(&anthropic(None, None)).unwrap();
    assert_eq!(
        yaml,
        "name: claude\nmodel_ref: claude-sonnet\nkey_var: ANTHROPIC_API_KEY\n"
    );
}
