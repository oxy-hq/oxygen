//! Who an invocation row says started it, for the console's History: the
//! person, the API credential, or the system.
//!
//! The row records two things. `user_id` is the person (`None` for a schedule,
//! a webhook, an event, a task or an inbound email); `credential_token_id` is the API token the
//! call authenticated with, set only for a sandbox agent token, whose
//! `user_id` is then its minter. So a token wins over the person it acts as,
//! and a row with neither is the system only when its mode is one the system
//! starts. A route call with no person records nothing, and reads `None`.
//!
//! Labels come one batched query per page ([`labels`]), not one per row.

use std::collections::{BTreeSet, HashMap};

use entity::prelude::{ApiTokens, Users};
use entity::{api_tokens, app_function_invocations as invocations, users};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde::Serialize;
use uuid::Uuid;

use super::environment_scope::ScopeError;

/// The caller of one invocation.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct InvocationCaller {
    /// `user` | `token` | `system`.
    pub kind: &'static str,
    /// The person's email (their name when they have none) or the token's
    /// name; `None` for the system, and for a person or token whose row is
    /// gone.
    pub label: Option<String>,
}

/// The modes the system starts with no person behind them.
const SYSTEM_MODES: [&str; 6] = ["schedule", "webhook", "event", "task", "airway", "mail"];

/// The labels of a page's callers.
#[derive(Default)]
pub(crate) struct Labels {
    users: HashMap<Uuid, String>,
    tokens: HashMap<Uuid, String>,
}

/// The caller `row` records, with its label from `labels`.
pub(crate) fn caller_of(row: &invocations::Model, labels: &Labels) -> Option<InvocationCaller> {
    if let Some(token) = row.credential_token_id {
        return Some(InvocationCaller {
            kind: "token",
            label: labels.tokens.get(&token).cloned(),
        });
    }
    if let Some(user) = row.user_id {
        return Some(InvocationCaller {
            kind: "user",
            label: labels.users.get(&user).cloned(),
        });
    }
    SYSTEM_MODES
        .contains(&row.mode.as_str())
        .then_some(InvocationCaller {
            kind: "system",
            label: None,
        })
}

/// The user and token labels `rows` name: one query each, none when no row
/// names one.
pub(crate) async fn labels(
    db: &DatabaseConnection,
    rows: &[invocations::Model],
) -> Result<Labels, ScopeError> {
    let tokens: BTreeSet<Uuid> = rows.iter().filter_map(|r| r.credential_token_id).collect();
    // A row with a token is labelled by the token; its minter is not read.
    let people: BTreeSet<Uuid> = rows
        .iter()
        .filter(|r| r.credential_token_id.is_none())
        .filter_map(|r| r.user_id)
        .collect();
    let mut labels = Labels::default();
    if !people.is_empty() {
        labels.users = Users::find()
            .filter(users::Column::Id.is_in(people))
            .all(db)
            .await
            .map_err(|e| ScopeError::internal("caller lookup failed", e))?
            .into_iter()
            .map(|u| (u.id, u.label().to_string()))
            .collect();
    }
    if !tokens.is_empty() {
        labels.tokens = ApiTokens::find()
            .filter(api_tokens::Column::Id.is_in(tokens))
            .all(db)
            .await
            .map_err(|e| ScopeError::internal("caller lookup failed", e))?
            .into_iter()
            .map(|t| (t.id, t.name))
            .collect();
    }
    Ok(labels)
}

#[cfg(test)]
#[path = "invocation_caller_tests.rs"]
mod tests;
