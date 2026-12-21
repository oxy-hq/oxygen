//! A function's `concurrency` in `oxy-app.json`: the group its queued runs
//! share (`internal-docs/2026-12-21-app-task-groups-design.md` §3.1).
//!
//! ```jsonc
//! "functions": { "run-model-call": { "task": true, "concurrency": { "group": "model", "max": 3 } } }
//! ```
//!
//! At most `max` queued runs of the functions in `group`, in one app
//! environment, are leased at once; the rest wait queued. Route calls are not
//! counted. Publish refuses:
//!
//! - a block that is not `{ "group": <name>, "max": <1..16> }`, or holds
//!   another key: a key nobody reads is a limit the author believes holds;
//! - two functions that name one group with different `max`: the group would
//!   have no one number, and which one held would depend on which run was
//!   queued first.
//!
//! Mirrored by `sdk/typescript/src/custom-app/manifest-concurrency-rule.ts`,
//! which says the same at `oxyc validate`.

use std::collections::BTreeMap;

use agentic_core::concurrency_group::{
    MAX_GROUP_MAX, MAX_GROUP_NAME_LEN, MIN_GROUP_MAX, is_group_name,
};
use serde_json::Value;

use crate::bundle_validation::BundleValidation;

/// The keys a `concurrency` block holds.
const KEYS: [&str; 2] = ["group", "max"];

/// Refuse a manifest whose functions misuse `concurrency`: the first problem
/// only, like the other bundle checks, naming the function and the field.
pub fn check_functions(specs: &[(String, Value)]) -> Result<(), BundleValidation> {
    let mut groups: BTreeMap<String, (String, u64)> = BTreeMap::new();
    for (name, spec) in specs {
        let Some(block) = spec.get("concurrency").filter(|v| !v.is_null()) else {
            continue;
        };
        let (group, max) = check_block(name, block)?;
        match groups.get(&group) {
            Some((first, first_max)) if *first_max != max => {
                return Err(BundleValidation::new(
                    "function_concurrency_max_differs",
                    format!(
                        "Functions {first:?} and {name:?} both name concurrency group \
                         {group:?}, with max {first_max} and {max}. A group has one max."
                    ),
                    format!(
                        "Give functions.{first}.concurrency.max and \
                         functions.{name}.concurrency.max the same number."
                    ),
                ));
            }
            Some(_) => {}
            None => {
                groups.insert(group, (name.clone(), max));
            }
        }
    }
    Ok(())
}

fn check_block(name: &str, block: &Value) -> Result<(String, u64), BundleValidation> {
    let invalid = |message: String| {
        BundleValidation::new(
            "function_concurrency_invalid",
            format!("functions.{name}.concurrency {message}"),
            format!(
                "Write functions.{name}.concurrency as {{ \"group\": \"<name>\", \"max\": \
                 {MIN_GROUP_MAX}..{MAX_GROUP_MAX} }}, or delete it."
            ),
        )
    };
    let Some(fields) = block.as_object() else {
        return Err(invalid("must be an object.".to_string()));
    };
    if let Some(stray) = fields.keys().find(|k| !KEYS.contains(&k.as_str())) {
        return Err(invalid(format!(
            "holds {stray:?}, which is not a concurrency setting; the settings are group and max."
        )));
    }
    let group = match fields.get("group").and_then(Value::as_str) {
        Some(group) if is_group_name(group) => group.to_string(),
        _ => {
            return Err(invalid(format!(
                "needs a group: 1 to {MAX_GROUP_NAME_LEN} lower-case letters, digits, '-' or \
                 '_', starting with a letter or a digit."
            )));
        }
    };
    let range = u64::from(MIN_GROUP_MAX)..=u64::from(MAX_GROUP_MAX);
    match fields.get("max").and_then(Value::as_u64) {
        Some(max) if range.contains(&max) => Ok((group, max)),
        _ => Err(invalid(format!(
            "needs a max: a whole number from {MIN_GROUP_MAX} to {MAX_GROUP_MAX}, how many of \
             the group's queued runs may run at once."
        ))),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn specs(entries: &[(&str, Value)]) -> Vec<(String, Value)> {
        entries
            .iter()
            .map(|(name, spec)| (name.to_string(), spec.clone()))
            .collect()
    }

    fn check(entries: &[(&str, Value)]) -> Result<(), String> {
        check_functions(&specs(entries)).map_err(|e| e.check)
    }

    #[test]
    fn functions_that_share_a_group_with_one_max_publish() {
        let model = json!({ "task": true, "concurrency": { "group": "model", "max": 3 } });
        assert_eq!(
            check(&[
                ("call", model.clone()),
                ("retry-call", model),
                (
                    "other",
                    json!({ "concurrency": { "group": "export", "max": 1 } })
                ),
                ("plain", json!({ "route": true })),
                ("null", json!({ "concurrency": null })),
            ]),
            Ok(())
        );
    }

    #[test]
    fn one_group_with_two_maxes_is_refused() {
        let refused = check_functions(&specs(&[
            (
                "a",
                json!({ "concurrency": { "group": "model", "max": 3 } }),
            ),
            (
                "b",
                json!({ "concurrency": { "group": "model", "max": 2 } }),
            ),
        ]))
        .unwrap_err();
        assert_eq!(refused.check, "function_concurrency_max_differs");
        assert!(
            refused.message.contains("\"a\" and \"b\""),
            "{}",
            refused.message
        );
    }

    #[test]
    fn a_block_that_is_not_a_group_and_a_max_is_refused() {
        for bad in [
            json!("model"),
            json!({ "max": 3 }),
            json!({ "group": "Model", "max": 3 }),
            json!({ "group": "a/b", "max": 3 }),
            json!({ "group": "model" }),
            json!({ "group": "model", "max": 0 }),
            json!({ "group": "model", "max": 17 }),
            json!({ "group": "model", "max": 2.5 }),
            json!({ "group": "model", "max": "3" }),
            json!({ "group": "model", "max": 3, "priority": 1 }),
        ] {
            assert_eq!(
                check(&[("f", json!({ "concurrency": bad.clone() }))]),
                Err("function_concurrency_invalid".to_string()),
                "{bad}"
            );
        }
    }

    /// What publish accepts is what the host reads as a group
    /// (`GroupSpec::checked`, which `function_concurrency` applies): a block
    /// one passes and the other drops would publish a limit nothing holds.
    #[test]
    fn the_bounds_publish_and_the_host_read_are_the_same() {
        use agentic_core::concurrency_group::GroupSpec;
        for max in 0..=MAX_GROUP_MAX + 1 {
            for group in ["model", "Model", ""] {
                let spec = json!({ "concurrency": { "group": group, "max": max } });
                let published = check(&[("f", spec)]).is_ok();
                let read = GroupSpec {
                    group: group.to_string(),
                    max,
                }
                .checked()
                .is_some();
                assert_eq!(published, read, "group {group:?}, max {max}");
            }
        }
    }
}
