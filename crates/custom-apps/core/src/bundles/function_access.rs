//! A function's `access` in `oxy-app.json`: who may call its route, stated in
//! the manifest and enforced by the platform before the isolate starts.
//!
//! ```jsonc
//! "functions": { "export-roster": { "route": true, "access": "admin" } }
//! ```
//!
//! The vocabulary is closed on purpose, and has one word:
//!
//! - absent (or `null`): anyone who can open the app. The default, unchanged.
//! - `"admin"`: only a caller whose `ctx.user.appRole` is `"admin"`.
//!
//! **No position names, no free-form rules.** A position (Shift lead) is the
//! org's data and can be renamed, and "let customers write their own
//! permission rules" is a stated non-goal (`internal-docs/platform-roadmap.md`
//! section 3; `customer-apps.md` section 12). A check on a position stays in
//! the function's code, over `ctx.user.positions`.
//!
//! **Where it applies.** The route: a person (or a device) calling
//! `/fn/<name>`. A schedule, an Airway step, an event listener and a task run
//! as the system or the org owner with `appRole: "admin"`, so they pass by
//! construction. Three doors do not, and publish refuses `access` beside each
//! rather than ship a gate that silently does not apply:
//!
//! - a `webhook` block: a provider calls it, not a person, so the gate would
//!   apply to no one ([`WEBHOOK_REFUSAL`]);
//! - a `mail` block, for the same reason ([`MAIL_REFUSAL`]);
//! - `"callable": true`: `ctx.apps.call` and a delivered `ctx.apps.send` run
//!   the callee **as the person behind them**, with that person's own
//!   `appRole`, so a member would reach it through another app
//!   ([`CALLABLE_REFUSAL`]). The call and send doors also refuse a gated
//!   function for a person ([`FunctionAccess::refuses_a_person_run`]), so a
//!   stored build that holds the pair anyway is closed, not open.
//!
//! The decision itself is [`FunctionAccess::admits`], over the app role the
//! platform already resolved for `ctx.user.appRole` (`Ring::AppAdmin` in
//! `oxy-authz`); nothing here re-derives who is an admin.

use entity::app_members;
use serde_json::Value;

use crate::bundle_validation::BundleValidation;

/// The one value `access` takes besides absence.
pub const ADMIN: &str = "admin";

/// The `check` of a bundle refused for an `access` outside the vocabulary.
pub const INVALID_CHECK: &str = "function_access_invalid";

/// The `check` of a bundle refused for `access` beside a `webhook` block.
pub const WEBHOOK_REFUSAL: &str = "function_access_with_webhook";

/// The `check` of a bundle refused for `access` beside a `mail` block.
pub const MAIL_REFUSAL: &str = "function_access_with_mail";

/// The `check` of a bundle refused for `access` beside `"callable": true`.
pub const CALLABLE_REFUSAL: &str = "function_access_with_callable";

/// Whether publish accepts `access` yet. **Not in the release that first
/// enforces it.** A binary older than the gate ignores the key and serves the
/// function to everyone who can open the app, so a build carrying `access` must
/// not exist while such a binary can still serve it: during the rolling deploy
/// of this release, or after a revert of it. So this release ships the reader
/// and the gate with publish still refusing the field ([`NOT_ACCEPTED_CHECK`]),
/// and the next one turns this on; reverting that one leaves a binary that
/// still enforces every stored gate.
pub const PUBLISH_ACCEPTS: bool = false;

/// The `check` of a bundle refused because publish does not accept `access`
/// yet ([`PUBLISH_ACCEPTS`]).
pub const NOT_ACCEPTED_CHECK: &str = "function_access_not_accepted_yet";

/// What a function's manifest says about who may call its route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FunctionAccess {
    /// No `access`: anyone who can open the app.
    Anyone,
    /// `"access": "admin"`: an app admin only.
    Admin,
    /// A value outside the vocabulary. Publish refuses it, so a stored build
    /// holds none; if one is read anyway (a row older than the check, a
    /// hand-edited one) it admits no one rather than everyone.
    Unrecognised,
}

impl FunctionAccess {
    /// Read the field off a function's stored manifest entry (`None` for a row
    /// with no manifest). Read from the raw JSON, not the typed entry: an
    /// entry that fails to parse for another reason falls back to its
    /// defaults, and a gate must not be one of the things that falls back
    /// with it.
    pub fn of_spec(spec: Option<&Value>) -> Self {
        match spec.and_then(|s| s.get("access")) {
            None | Some(Value::Null) => Self::Anyone,
            Some(Value::String(s)) if s == ADMIN => Self::Admin,
            Some(_) => Self::Unrecognised,
        }
    }

    /// Whether a caller with this resolved app role (`ctx.user.appRole`: the
    /// platform's answer, `None` for no standing in the app) may call the
    /// route. Fails closed: an unrecognised value admits no one.
    pub fn admits(self, app_role: Option<&str>) -> bool {
        match self {
            Self::Anyone => true,
            Self::Admin => app_role == Some(app_members::ROLE_ADMIN),
            Self::Unrecognised => false,
        }
    }

    /// Whether a call or a delivered send made **for a person** must be refused:
    /// any stated `access` refuses it. Publish refuses `access` beside
    /// `callable` ([`CALLABLE_REFUSAL`]), so no build should hold the pair;
    /// this is what keeps one that does closed. A run with no person is the
    /// system and is not asked.
    pub fn refuses_a_person_run(self, for_a_person: bool) -> bool {
        for_a_person && self != Self::Anyone
    }
}

/// Refuse a manifest whose functions state `access` wrongly. The first
/// problem only, like the other bundle checks, naming the function and the
/// field.
pub fn check_functions(specs: &[(String, Value)]) -> Result<(), BundleValidation> {
    check_functions_when(specs, PUBLISH_ACCEPTS)
}

/// [`check_functions`] with publish's acceptance of the field given, so the
/// rules that apply once it is accepted are tested before it is.
fn check_functions_when(specs: &[(String, Value)], accepted: bool) -> Result<(), BundleValidation> {
    for (name, spec) in specs {
        check_function(name, spec, accepted)?;
    }
    Ok(())
}

/// What a function declares about who may call it and how it reads, in the
/// order publish has always refused them: `readOnly` / `reactive`, then
/// `access`. One call, so publish names one check for the pair.
pub fn check_all(specs: &[(String, Value)]) -> Result<(), BundleValidation> {
    crate::function_read_plane::check_functions(specs)?;
    check_functions(specs)
}

fn check_function(name: &str, spec: &Value, accepted: bool) -> Result<(), BundleValidation> {
    let Some(access) = spec.get("access").filter(|v| !v.is_null()) else {
        return Ok(());
    };
    if !accepted {
        return Err(BundleValidation::new(
            NOT_ACCEPTED_CHECK,
            format!(
                "functions.{name}.access is not accepted at publish yet. This server enforces \
                 it, and publish accepts it from the next release, once no older server that \
                 would ignore it can still serve the build."
            ),
            format!(
                "Delete functions.{name}.access for now and keep the ctx.user.appRole check in \
                 the function's code."
            ),
        ));
    }
    if access.as_str() != Some(ADMIN) {
        return Err(BundleValidation::new(
            INVALID_CHECK,
            format!(
                "functions.{name}.access is {access}; the only value is \"{ADMIN}\" (an app \
                 admin only). Without it, anyone who can open the app may call the function."
            ),
            format!(
                "Set functions.{name}.access to \"{ADMIN}\", or delete it. A check on a \
                 position (Shift lead) goes in the function's code, over ctx.user.positions."
            ),
        ));
    }
    if spec.get("webhook").is_some_and(|w| !w.is_null()) {
        return Err(BundleValidation::new(
            WEBHOOK_REFUSAL,
            format!(
                "Function {name:?} declares access and a webhook. A webhook is called by a \
                 provider, not a person, so an access gate would apply to no one."
            ),
            format!(
                "Delete functions.{name}.access, or move the webhook to its own function: the \
                 provider's signature is its authentication."
            ),
        ));
    }
    if spec.get("mail").is_some_and(|m| !m.is_null()) {
        return Err(BundleValidation::new(
            MAIL_REFUSAL,
            format!(
                "Function {name:?} declares access and mail. A message is sent by someone \
                 outside the app, not a person the app resolved a role for, so an access \
                 gate would apply to no one."
            ),
            format!(
                "Delete functions.{name}.access, or move the mail handler to its own \
                 function: the sender policy (org members and allowFrom) is its gate."
            ),
        ));
    }
    if crate::calls::function_callable(Some(spec)) {
        return Err(BundleValidation::new(
            CALLABLE_REFUSAL,
            format!(
                "Function {name:?} declares access and callable. A call or a send from \
                 another app runs it as the person behind the call, with that person's own \
                 role, so a member would reach it through the other app."
            ),
            format!(
                "Delete functions.{name}.access and check ctx.user.appRole in the function, or \
                 move what other apps call to its own function."
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "function_access_tests.rs"]
mod tests;
