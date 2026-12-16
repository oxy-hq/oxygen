//! The adapters behind `agentic-automation`'s BI ports
//! (`agentic_automation::ports`): the `omni_query` step's
//! [`OmniTopicQueries`] over `omni`'s API client, and the `looker_query`
//! step's [`LookerExploreQueries`] over `oxy-looker`'s.
//!
//! Here, not in the domain, because the vendor clients are infrastructure
//! beside it (domain phase, wave D); the pipeline is the agentic composition,
//! one tier above both. Each adapter builds its client per call, from the
//! credentials the step resolved, exactly as the step used to: no client is
//! cached, so a rotated key takes effect on the next step.
//!
//! [`step_ports`] is what every step runner in this crate hands
//! `agentic_automation::run_automation_step`, with the `semantic_query`
//! step's rollup reads ([`crate::rollup_reads::DuckDbRollupReads`]) beside
//! the two BI ports.

use agentic_automation::StepPorts;
use agentic_automation::ports::{
    LookerConnection, LookerExploreQueries, LookerExploreQuery, LookerQueryError, LookerRows,
    OmniConnection, OmniQueryError, OmniTopicAnswer, OmniTopicQueries, OmniTopicQuery,
};
use async_trait::async_trait;

/// Runs an `omni_query` step's query with `omni::OmniApiClient`.
pub struct OmniApiQueries;

#[async_trait]
impl OmniTopicQueries for OmniApiQueries {
    async fn query_topic(
        &self,
        connection: OmniConnection,
        query: OmniTopicQuery,
    ) -> Result<OmniTopicAnswer, OmniQueryError> {
        let mut client = omni::OmniApiClient::new(connection.base_url, connection.api_key)
            .map_err(|e| OmniQueryError::Client(e.to_string()))?;
        // The workspace chose the Omni host: its failures pause only this
        // workspace's calls to it.
        if let Some(tenant) = connection.egress_tenant {
            client = client.with_breaker_tenant(tenant);
        }

        let mut query_builder = omni::QueryStructure::builder()
            .topic(query.topic)
            .fields(query.fields);
        if let Some(l) = query.limit {
            query_builder = query_builder.limit(l);
        }
        let query_structure = query_builder.build().map_err(OmniQueryError::QueryBuild)?;

        let request = omni::QueryRequest::builder()
            .query(query_structure)
            .build()
            .map_err(OmniQueryError::RequestBuild)?;

        let response = client
            .execute_query(request)
            .await
            .map_err(|e| OmniQueryError::Query(e.to_string()))?;

        let summary = response.summary.as_ref();
        Ok(OmniTopicAnswer {
            sql: summary.and_then(|s| s.display_sql.clone()),
            fields: summary
                .and_then(|s| s.fields.as_ref())
                .map(|f| f.keys().cloned().collect()),
        })
    }
}

/// Runs a `looker_query` step's query with `oxy_looker::LookerApiClient`.
pub struct LookerApiQueries;

#[async_trait]
impl LookerExploreQueries for LookerApiQueries {
    async fn query_explore(
        &self,
        connection: LookerConnection,
        query: LookerExploreQuery,
    ) -> Result<LookerRows, LookerQueryError> {
        let auth_config = oxy_looker::LookerAuthConfig {
            base_url: connection.base_url,
            client_id: connection.client_id,
            client_secret: connection.client_secret,
        };
        let mut client = oxy_looker::LookerApiClient::new(auth_config)
            .map_err(|e| LookerQueryError::Client(e.to_string()))?;

        let request = oxy_looker::InlineQueryRequest {
            model: query.model,
            view: query.explore,
            fields: query.fields,
            limit: Some(query.limit),
            filters: None,
            filter_expression: None,
            sorts: None,
            query_timezone: None,
            pivots: None,
            fill_fields: None,
        };

        let response = client
            .run_inline_query(request)
            .await
            .map_err(|e| LookerQueryError::Query(e.to_string()))?;
        Ok(response.data)
    }
}

/// The live ports for a step: every adapter is stateless, so this is a
/// `'static` value any runner, spawned task included, can hold.
pub fn step_ports() -> StepPorts<'static> {
    StepPorts {
        omni: &OmniApiQueries,
        looker: &LookerApiQueries,
        rollups: &crate::rollup_reads::DuckDbRollupReads,
    }
}
