//! A function's `readOnly` and `reactive` in `oxy-app.json`: the read plane's
//! two manifest fields (`internal-docs/custom-app-function-read-plane.md`).
//!
//! ```jsonc
//! "functions": { "orders": { "route": true, "readOnly": true, "reactive": { "maxAgeSeconds": 300 } } }
//! ```
//!
//! - `readOnly: true` promises the function only reads. The host gives it a
//!   reading-only `ctx` and records what it read. A capability that writes or
//!   sends contradicts the promise, so publish refuses the pair rather than
//!   letting one of them silently lose ([`READ_ONLY_EXCLUDES`]).
//! - `reactive` makes a read-only route function's result cacheable for at
//!   most `maxAgeSeconds` (default [`DEFAULT_MAX_AGE_SECS`], at most
//!   [`MAX_AGE_SECS`]), dropped early when a relation it read is written. It
//!   needs `readOnly: true` and a route.
//!
//! Top-level `calls` is the app's, not a function's, so publish cannot refuse
//! it per function: a read-only function's `ctx.apps.*` is refused when it is
//! called instead, like every other op that writes.
//!
//! Not yet mirrored by `oxyc validate`: the SDK pull request of this series
//! adds the mirror (`sdk/typescript/src/custom-app/manifest-read-plane-rule.ts`,
//! called from `manifest-validate.ts`). Until it lands, publish is the only check.

use serde_json::Value;

use crate::bundle_validation::BundleValidation;

/// `maxAgeSeconds` when `reactive` names none.
pub const DEFAULT_MAX_AGE_SECS: u64 = 60;

/// The largest `maxAgeSeconds`: a write the plane cannot see (outside the
/// platform) is visible after at most this long.
pub const MAX_AGE_SECS: u64 = 3600;

/// The keys a `reactive` block may hold. Another is refused by name: a key a
/// reader skips is a setting the author believes holds and nothing applies.
const REACTIVE_KEYS: [&str; 1] = ["maxAgeSeconds"];

/// What `readOnly: true` refuses beside it: the manifest path, and whether
/// the function's spec grants it.
pub const READ_ONLY_EXCLUDES: [(&str, fn(&Value) -> bool); 11] = [
    ("destinations", |s| non_empty_array(s.get("destinations"))),
    ("customerWarehouseWrites", |s| {
        s.get("customerWarehouseWrites")
            .and_then(Value::as_object)
            .is_some_and(|o| !o.is_empty())
    }),
    ("secrets.write", |s| is_true(s.pointer("/secrets/write"))),
    ("email.send", |s| is_true(s.pointer("/email/send"))),
    ("notify", |s| present(s.get("notify"))),
    ("events.publish", |s| {
        non_empty_array(s.pointer("/events/publish"))
    }),
    ("storage.write", |s| is_true(s.pointer("/storage/write"))),
    ("webhook", |s| present(s.get("webhook"))),
    ("mail", |s| present(s.get("mail"))),
    ("cache", |s| present(s.get("cache"))),
    // Every `ctx.llm.complete` spends the org's key, so a read-only function
    // (whose result may be reused) may not hold it.
    ("llm", |s| is_true(s.pointer("/llm/enabled"))),
];

/// Refuse a manifest whose functions misuse `readOnly` or `reactive`. The
/// first problem only, like the other bundle checks, naming the function and
/// the field.
pub fn check_functions(specs: &[(String, Value)]) -> Result<(), BundleValidation> {
    for (name, spec) in specs {
        check_function(name, spec)?;
    }
    Ok(())
}

fn check_function(name: &str, spec: &Value) -> Result<(), BundleValidation> {
    let read_only = match spec.get("readOnly").filter(|v| !v.is_null()) {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(BundleValidation::new(
                "function_read_only_invalid",
                format!("functions.{name}.readOnly must be true or false."),
                format!("Set functions.{name}.readOnly to true, or delete it."),
            ));
        }
    };
    if let Some(reactive) = spec.get("reactive").filter(|v| !v.is_null()) {
        check_reactive(name, reactive)?;
        if !read_only {
            return Err(BundleValidation::new(
                "function_reactive_needs_read_only",
                format!(
                    "Function {name:?} declares reactive without readOnly: true. Only a \
                     function that only reads can have its result reused."
                ),
                format!(
                    "Add \"readOnly\": true to functions.{name}, or delete its reactive block."
                ),
            ));
        }
        if spec.get("route") == Some(&Value::Bool(false)) {
            return Err(BundleValidation::new(
                "function_reactive_needs_route",
                format!(
                    "Function {name:?} declares reactive with route: false. A reactive result \
                     is reused for the page that calls it, so the function needs a route."
                ),
                format!("Delete functions.{name}.route, or delete its reactive block."),
            ));
        }
    }
    if read_only
        && let Some((field, _)) = READ_ONLY_EXCLUDES.iter().find(|(_, granted)| granted(spec))
    {
        return Err(BundleValidation::new(
            "function_read_only_excludes",
            format!(
                "Function {name:?} declares readOnly: true and {field}. A read-only function \
                 may not write, send or cache by itself."
            ),
            format!(
                "Move the {field} work to another function, or delete functions.{name}.readOnly."
            ),
        ));
    }
    Ok(())
}

fn check_reactive(name: &str, reactive: &Value) -> Result<(), BundleValidation> {
    let invalid = |problem: String| {
        BundleValidation::new(
            "function_reactive_invalid",
            format!("functions.{name}.reactive: {problem}"),
            format!(
                "Write functions.{name}.reactive as {{ \"maxAgeSeconds\": <1 to {MAX_AGE_SECS}> }}, \
                 or {{}} for {DEFAULT_MAX_AGE_SECS} seconds."
            ),
        )
    };
    let Some(block) = reactive.as_object() else {
        return Err(invalid("must be an object.".into()));
    };
    if let Some(key) = block.keys().find(|k| !REACTIVE_KEYS.contains(&k.as_str())) {
        return Err(invalid(format!(
            "{key:?} is not a reactive setting; the only one is maxAgeSeconds."
        )));
    }
    match block.get("maxAgeSeconds").filter(|v| !v.is_null()) {
        None => Ok(()),
        Some(v) if v.as_u64().is_some_and(|s| (1..=MAX_AGE_SECS).contains(&s)) => Ok(()),
        Some(v) => Err(invalid(format!(
            "maxAgeSeconds must be a whole number of seconds from 1 to {MAX_AGE_SECS}, not {v}."
        ))),
    }
}

fn present(v: Option<&Value>) -> bool {
    v.is_some_and(|v| !v.is_null())
}

fn is_true(v: Option<&Value>) -> bool {
    v == Some(&Value::Bool(true))
}

fn non_empty_array(v: Option<&Value>) -> bool {
    v.and_then(Value::as_array).is_some_and(|a| !a.is_empty())
}

#[cfg(test)]
#[path = "function_read_plane_tests.rs"]
mod tests;
