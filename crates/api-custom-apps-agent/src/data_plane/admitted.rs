//! One data-plane request the gate admitted, as the reads it carries run on it.
//!
//! `/query` and `/semantic-query` carry one read each; `/boot` carries up to
//! [`super::boot::MAX_ITEMS`]. Every one of them runs after the same gate
//! (`check_custom_app_read_gates`), and the gate's answer is all a read knows
//! about its caller: the reads take an [`Admitted`], never headers, so none of
//! them can run ungated, and the result cache they read sits below the gate as
//! `oxy-customer-apps-perf` requires.
//!
//! Two things are built at most once per request instead of once per read: the
//! caller's project context (one caller, one project, one staging pin for every
//! read a request carries) and the viewer's reach in a given app. Everything
//! else (the body parse, the cache key, the warehouse connector, the row cap)
//! is per read, exactly as the single endpoints always ran it.

use std::collections::HashMap;
use std::sync::Arc;

use agentic_connector::DatabaseConnector;
use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use oxy_shared::errors::OxyError;
use oxy_surface_core::operating_graph::reach::Reach;
use oxy_workspace_request::custom_app_http::err;
use serde::Serialize;
use tokio::sync::{Mutex, OnceCell};
use tracing::error;
use uuid::Uuid;

use super::query::json_body;
use crate::CustomAppsAgentState;
use crate::custom_apps_gates::{CustomAppContext, viewer_reach};
use crate::ports::{AgentContext, Flight};

/// A request the gate let in: its surface state, the gate's answer and the
/// project, plus what its reads share.
pub(crate) struct Admitted {
    pub(crate) state: CustomAppsAgentState,
    pub(crate) gate: CustomAppContext,
    pub(crate) project_id: Uuid,
    context: OnceCell<Arc<dyn AgentContext>>,
    reach: Mutex<HashMap<Option<Uuid>, Reach>>,
}

impl Admitted {
    pub(crate) fn new(
        state: CustomAppsAgentState,
        gate: CustomAppContext,
        project_id: Uuid,
    ) -> Self {
        Self {
            state,
            gate,
            project_id,
            context: OnceCell::new(),
            reach: Mutex::new(HashMap::new()),
        }
    }

    /// The caller's project context, built by the first read that needs it.
    /// A refusal is not remembered: the next read asks again and answers with
    /// its own refusal, which is the one its single request would have had.
    pub(crate) async fn context(&self) -> Result<Arc<dyn AgentContext>, Response> {
        self.context
            .get_or_try_init(|| async {
                let context = self.state.workspaces.context(self.gate.gated()).await?;
                Ok::<_, Response>(Arc::<dyn AgentContext>::from(context))
            })
            .await
            .cloned()
    }

    /// The viewer's reach in `app`, read once per app per request.
    pub(crate) async fn reach(&self, app: Option<Uuid>) -> Reach {
        if let Some(known) = self.reach.lock().await.get(&app) {
            return known.clone();
        }
        let reach = viewer_reach(
            &self.gate,
            self.state.tenancy.as_ref(),
            self.project_id,
            app,
        )
        .await;
        self.reach.lock().await.entry(app).or_insert(reach).clone()
    }

    /// The result cache's read plus single-flight for `key`, in this project.
    /// Keep a [`Flight::Lead`] alive until after [`Self::store`].
    pub(crate) async fn flight(&self, key: &ResultKey, refresh: bool) -> Flight {
        self.state
            .workspaces
            .flight(self.project_id, key.ns, &key.scope, &key.key, refresh)
            .await
    }

    /// Serialize `answer`, store it under `key` and answer with it; an answer
    /// that cannot be serialized is answered uncached. `what` names the
    /// endpoint in the log line.
    pub(crate) fn store<T: Serialize>(&self, key: &ResultKey, answer: &T, what: &str) -> Response {
        let bytes = match serde_json::to_vec(answer) {
            Ok(bytes) => bytes,
            Err(e) => {
                error!("serialize {what} response: {e}");
                return Json(answer).into_response();
            }
        };
        let body = Bytes::from(bytes);
        self.state
            .workspaces
            .cache(self.project_id, key.ns, &key.scope, &key.key, body.clone());
        json_body(body)
    }
}

/// Where a read's answer is cached, below `project_id`: the endpoint's
/// namespace, the partition (the database and the live/staging scope) and
/// the key the endpoint reads by.
pub(crate) struct ResultKey {
    pub(crate) ns: &'static str,
    pub(crate) scope: String,
    pub(crate) key: String,
}

/// A warehouse connector for `database`, or the response the read answers
/// with when there is none.
pub(crate) async fn connector_for(
    context: &dyn AgentContext,
    database: &str,
) -> Result<Arc<dyn DatabaseConnector>, Response> {
    match context.connector(database).await {
        Ok(connector) => Ok(connector),
        Err(OxyError::ConfigurationError(msg)) => Err(err(StatusCode::BAD_REQUEST, msg)),
        Err(e) => {
            // The previous generic "could not resolve database 'X'" body
            // hid the real cause (connection refused / auth failure /
            // TLS error) inside the server log. Bundle authors hitting
            // a 500 had no actionable signal without `kubectl logs`.
            // Surface the underlying error directly — agentic_connector
            // formats these as host/protocol diagnostics (e.g.
            // "authentication failed for user 'oxy'", "connection
            // refused (os error 61)"); none contain secret values.
            error!("connector build failed for '{database}': {e}");
            Err(err(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to connect to database '{database}': {e}"),
            ))
        }
    }
}
