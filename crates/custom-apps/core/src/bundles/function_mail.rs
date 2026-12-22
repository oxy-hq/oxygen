//! A function's `mail` in `oxy-app.json`: the function that takes the app's
//! inbound email (`internal-docs/2026-12-11-document-intake-design.md` §5.3).
//!
//! ```jsonc
//! "functions": { "receive": { "mail": { "allowFrom": ["*@costco.com", "ap@vendor.example"] }, "storage": { "read": true } } }
//! ```
//!
//! `mail: {}` takes mail from the org's members only; `allowFrom` adds senders,
//! each an exact address or `*@domain`. Publish refuses:
//!
//! - a `mail` that is not an object, or holds another key: a key nobody reads
//!   is a sender policy the author believes holds;
//! - an `allowFrom` that is not at most [`MAX_ALLOW_FROM`] strings, each an
//!   exact address or `*@domain` (compared lower-case);
//! - two functions that declare `mail`: an address reaches one function;
//! - a `mail` function without `storage.read`: its mail is handed over as
//!   storage keys, which it reads with `ctx.storage`.
//!
//! `mail` beside `readOnly` and beside `access` is refused where those are
//! checked (`function_read_plane`, `function_access`). Mirrored by
//! `sdk/typescript/src/custom-app/manifest-mail-rule.ts`, which says the same
//! at `oxyc validate`, in the same words.

use serde_json::Value;

use super::bundle_validation::BundleValidation;

/// The most `allowFrom` entries a function declares.
pub const MAX_ALLOW_FROM: usize = 50;

/// Refuse a manifest whose functions misuse `mail`: the first problem only,
/// like the other bundle checks, naming the function and the field.
pub fn check_functions(specs: &[(String, Value)]) -> Result<(), BundleValidation> {
    let mut first: Option<&str> = None;
    for (name, spec) in specs {
        let Some(mail) = spec.get("mail").filter(|m| !m.is_null()) else {
            continue;
        };
        check_block(name, mail)?;
        if !storage_read(spec) {
            return Err(BundleValidation::new(
                "function_mail_needs_storage_read",
                format!(
                    "Function {name:?} declares mail without storage.read. A message reaches \
                     the function as storage keys (its body and attachments), which it reads \
                     with ctx.storage."
                ),
                format!("Add \"storage\": {{ \"read\": true }} to functions.{name}."),
            ));
        }
        if let Some(earlier) = first {
            return Err(BundleValidation::new(
                "function_mail_one_per_app",
                format!(
                    "Functions {earlier:?} and {name:?} both declare mail. An app's address \
                     reaches one function."
                ),
                format!(
                    "Keep mail on one of them and have it hand the message on, or delete \
                     functions.{name}.mail."
                ),
            ));
        }
        first = Some(name);
    }
    Ok(())
}

fn storage_read(spec: &Value) -> bool {
    spec.pointer("/storage/read") == Some(&Value::Bool(true))
}

fn check_block(name: &str, mail: &Value) -> Result<(), BundleValidation> {
    let invalid = |message: &str| {
        BundleValidation::new(
            "function_mail_invalid",
            format!("functions.{name}.mail {message}."),
            format!(
                "Write functions.{name}.mail as {{}} (org members only) or {{ \"allowFrom\": \
                 [\"*@vendor.example\", \"ap@other.example\"] }}, or delete it."
            ),
        )
    };
    let Some(block) = mail.as_object() else {
        return Err(invalid("must be an object"));
    };
    if let Some(key) = block.keys().find(|k| *k != "allowFrom") {
        return Err(invalid(&format!("has an unknown key {key:?}")));
    }
    match block.get("allowFrom") {
        None | Some(Value::Null) => Ok(()),
        Some(list) => check_allow_from(name, list),
    }
}

fn check_allow_from(name: &str, list: &Value) -> Result<(), BundleValidation> {
    let bad = |why: String| {
        BundleValidation::new(
            "function_mail_allow_from_invalid",
            format!("functions.{name}.mail.allowFrom {why}."),
            format!(
                "List at most {MAX_ALLOW_FROM} senders, each an address (ap@vendor.example) or \
                 a whole domain (*@vendor.example)."
            ),
        )
    };
    let Some(entries) = list.as_array() else {
        return Err(bad("must be an array of strings".into()));
    };
    if entries.len() > MAX_ALLOW_FROM {
        return Err(bad(format!(
            "has {} entries; the most is {MAX_ALLOW_FROM}",
            entries.len()
        )));
    }
    for entry in entries {
        match entry.as_str() {
            Some(pattern) if is_sender_pattern(pattern) => {}
            Some(other) => {
                return Err(bad(format!(
                    "entry {other:?} is neither an address nor *@domain"
                )));
            }
            None => return Err(bad("must hold only strings".into())),
        }
    }
    Ok(())
}

/// An exact address (`local@domain`) or a whole domain (`*@domain`): one `@`,
/// a domain of at least two non-empty dot-separated labels with no `*`, a
/// local part with no `*` (unless it is the whole of `*@`), and no whitespace
/// anywhere. The SDK's `oxyc validate` rule holds the same grammar.
pub fn is_sender_pattern(pattern: &str) -> bool {
    let Some((local, domain)) = pattern.split_once('@') else {
        return false;
    };
    let labels: Vec<&str> = domain.split('.').collect();
    !local.is_empty()
        && labels.len() >= 2
        && labels.iter().all(|label| !label.is_empty())
        && !domain.contains(['@', '*'])
        && (local == "*" || !local.contains(['*', '@']))
        && !pattern.chars().any(char::is_whitespace)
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

    fn receiving(mail: Value) -> Value {
        json!({ "mail": mail, "storage": { "read": true } })
    }

    #[test]
    fn a_mail_function_with_storage_read_publishes() {
        assert_eq!(check(&[("receive", receiving(json!({})))]), Ok(()));
        assert_eq!(
            check(&[(
                "receive",
                receiving(json!({ "allowFrom": ["*@Costco.com", "ap@vendor.example"] }))
            )]),
            Ok(())
        );
        assert_eq!(
            check(&[
                ("receive", receiving(json!({}))),
                ("plain", json!({ "route": true })),
                ("null", json!({ "mail": null })),
            ]),
            Ok(())
        );
    }

    #[test]
    fn mail_is_an_object_with_one_key() {
        for bad in [
            json!("a@b.test"),
            json!(true),
            json!([]),
            json!({ "from": [] }),
        ] {
            assert_eq!(
                check(&[("receive", receiving(bad.clone()))]),
                Err("function_mail_invalid".to_string()),
                "{bad}"
            );
        }
    }

    #[test]
    fn allow_from_is_addresses_and_domains_and_at_most_fifty() {
        for bad in [
            json!({ "allowFrom": "*@costco.com" }),
            json!({ "allowFrom": [5] }),
            json!({ "allowFrom": ["costco.com"] }),
            json!({ "allowFrom": ["*@"] }),
            json!({ "allowFrom": ["@costco.com"] }),
            json!({ "allowFrom": ["a@b@c.test"] }),
            json!({ "allowFrom": ["*@*.costco.com"] }),
            json!({ "allowFrom": ["a b@c.test"] }),
            json!({ "allowFrom": ["*"] }),
            json!({ "allowFrom": [""] }),
            json!({ "allowFrom": ["a@localhost"] }),
            json!({ "allowFrom": ["a@b..test"] }),
            json!({ "allowFrom": ["a@.b.test"] }),
            json!({ "allowFrom": ["a@b.test."] }),
            json!({ "allowFrom": ["a*@b.test"] }),
            json!({ "allowFrom": (0..51).map(|n| format!("a{n}@b.test")).collect::<Vec<_>>() }),
        ] {
            assert_eq!(
                check(&[("receive", receiving(bad.clone()))]),
                Err("function_mail_allow_from_invalid".to_string()),
                "{bad}"
            );
        }
        let fifty: Vec<String> = (0..50).map(|n| format!("a{n}@b.test")).collect();
        assert_eq!(
            check(&[("receive", receiving(json!({ "allowFrom": fifty })))]),
            Ok(())
        );
    }

    #[test]
    fn only_one_function_of_an_app_takes_mail() {
        let refused = check_functions(&specs(&[
            ("first", receiving(json!({}))),
            ("second", receiving(json!({}))),
        ]))
        .expect_err("refused");
        assert_eq!(refused.check, "function_mail_one_per_app");
        assert!(
            refused.message.contains("first") && refused.message.contains("second"),
            "{}",
            refused.message
        );
    }

    #[test]
    fn a_mail_function_needs_storage_read() {
        for spec in [
            json!({ "mail": {} }),
            json!({ "mail": {}, "storage": { "write": true } }),
            json!({ "mail": {}, "storage": { "read": false } }),
        ] {
            let refused =
                check_functions(&specs(&[("receive", spec.clone())])).expect_err("refused");
            assert_eq!(refused.check, "function_mail_needs_storage_read", "{spec}");
            assert!(refused.message.contains("receive"), "{}", refused.message);
        }
    }

    /// The words `oxyc validate` says for the same refusals
    /// (`sdk/typescript/src/custom-app/manifest-mail-rule.test.ts` pins the
    /// same strings): a refusal is its message and its fix.
    #[test]
    fn the_refusals_say_what_the_sdk_rule_says() {
        let words = |entries: &[(&str, Value)]| {
            let e = check_functions(&specs(entries)).expect_err("refused");
            format!("{} {}", e.message, e.remediation)
        };
        assert_eq!(
            words(&[("receive", json!({ "mail": {} }))]),
            "Function \"receive\" declares mail without storage.read. A message reaches the \
             function as storage keys (its body and attachments), which it reads with \
             ctx.storage. Add \"storage\": { \"read\": true } to functions.receive."
        );
        assert_eq!(
            words(&[("one", receiving(json!({}))), ("two", receiving(json!({})))]),
            "Functions \"one\" and \"two\" both declare mail. An app's address reaches one \
             function. Keep mail on one of them and have it hand the message on, or delete \
             functions.two.mail."
        );
        let fix = "List at most 50 senders, each an address (ap@vendor.example) or a whole \
                   domain (*@vendor.example).";
        assert_eq!(
            words(&[("receive", receiving(json!({ "allowFrom": ["costco.com"] })))]),
            format!(
                "functions.receive.mail.allowFrom entry \"costco.com\" is neither an address \
                 nor *@domain. {fix}"
            )
        );
        let fifty_one: Vec<String> = (0..51).map(|n| format!("a{n}@b.test")).collect();
        assert_eq!(
            words(&[("receive", receiving(json!({ "allowFrom": fifty_one })))]),
            format!("functions.receive.mail.allowFrom has 51 entries; the most is 50. {fix}")
        );
    }
}
