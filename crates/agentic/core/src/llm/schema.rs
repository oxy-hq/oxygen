//! Tool-schema helpers a domain needs before any provider sees the schema,
//! moved here from `agentic_llm::openai` (domain R7); re-exported there.

use serde_json::{Value, json};

/// Recursively injects `"additionalProperties": false` into every object
/// schema in `val`. OpenAI's strict-mode function calling requires this
/// field on every `{"type": "object"}` node.
pub fn inject_additional_properties_false(val: &mut Value) {
    if let Some(obj) = val.as_object_mut() {
        if obj.get("type").and_then(|v| v.as_str()) == Some("object") {
            obj.entry("additionalProperties").or_insert(json!(false));
        }
        for v in obj.values_mut() {
            inject_additional_properties_false(v);
        }
    } else if let Some(arr) = val.as_array_mut() {
        for item in arr {
            inject_additional_properties_false(item);
        }
    }
}
