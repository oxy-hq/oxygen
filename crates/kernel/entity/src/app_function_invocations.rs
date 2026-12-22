use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

/// One row per Oxy Functions invocation (route, schedule, or airway).
/// See `internal-docs/customer-apps-functions.md` §11.12.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "app_function_invocations")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub app_id: Uuid,
    pub build_id: Uuid,
    pub function_name: String,
    /// `"route"` | `"schedule"` | `"airway"` | `"manual"` | `"webhook"` |
    /// `"event"` | `"task"` | `"mail"` | `"call"`.
    pub mode: String,
    /// `None` for system (schedule/airway) invocations.
    pub user_id: Option<Uuid>,
    /// `"running"` | `"success"` | `"error"` | `"cancelled"` | `"timeout"` |
    /// `"shed"`.
    ///
    /// `shed` means the platform declined to start the invocation for want of
    /// a concurrency permit (`oxy_custom_apps_isolate::limits`). It is not a
    /// failure of the app: it raises no failure signal, pages nothing, and does
    /// not count against the app's availability.
    pub status: String,
    pub duration_ms: Option<i64>,
    pub error: Option<String>,
    pub cancel_requested_at: Option<DateTimeWithTimeZone>,
    pub created_at: DateTimeWithTimeZone,
    /// Caller-supplied idempotency key (route mode); unique per
    /// (app, function, user). `None` when the caller sent none.
    pub idempotency_key: Option<String>,
    /// Stored response body of a successful invocation, kept only when an
    /// `idempotency_key` is present so a retry can replay it.
    pub result_body: Option<String>,
    /// Hash of the request body for a keyed invocation, so a key reused with a
    /// different body is rejected instead of silently replaying the first result.
    pub request_hash: Option<i64>,
    /// The HTTP status the function returned, stored beside the body it belongs
    /// to so an idempotent replay reports the same status as the first call.
    /// `None` on rows written before the column existed — read as 200, which is
    /// what they were already being reported as.
    pub result_status: Option<i16>,
    /// A digest of how the invocation failed, with the message's data taken
    /// out — `None` when it did not fail, and on rows from before the column.
    /// Written with `error`; see `oxy_custom_apps_runtime::failure_signal`.
    pub failure_fingerprint: Option<String>,
    /// The app environment the invocation ran in: `production`, `staging` or
    /// `dev-<handle>` (`oxy_surface_core::custom_app_environment::AppEnvironment`).
    /// Part of the idempotency key, so a key spent in one environment never
    /// replays in another. `DEFAULT 'production'`, which every row written
    /// before the column existed was.
    pub environment: String,
    /// The API token the call authenticated with (`api_tokens.id`), when it
    /// was a sandbox agent token; `user_id` is then its minter. `None` for a
    /// session and for every row from before the column. No foreign key: the
    /// attribution outlives the token row.
    pub credential_token_id: Option<Uuid>,
    /// How the invocation failed, as the label `failure_signal::Failure::kind`
    /// gives it: `threw` | `internal` | `exceeded_memory` | `platform` |
    /// `timeout` | `http_5xx` | `host_call`. Written with `error`, from the
    /// typed kind the run carried. `None` when the invocation did not fail,
    /// and on every row from before the column — which readers classify from
    /// the text of `error` instead.
    pub error_kind: Option<String>,
    /// The invocation that made this one: the caller's, for a run started by
    /// `ctx.apps.call` (`mode = "call"`). `None` for every other run and for
    /// rows from before the column. No foreign key.
    pub parent_invocation_id: Option<Uuid>,
}

impl ActiveModelBehavior for ActiveModel {}
