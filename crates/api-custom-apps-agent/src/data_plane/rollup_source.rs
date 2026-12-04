//! The rollup source a compiled semantic query reads its Parquet from, in the
//! connector's terms (`/semantic-query`'s rollup short-circuit).

/// Where a compiled rollup's Parquet is read from, in the connector's terms:
/// the same mapping the workspace runtime's `preagg_context::rollup_source`
/// makes, stated here so this surface names no workspace runtime (domain
/// S3-7; per-surface by decision, as the function host's).
pub(super) fn rollup_source(
    source: &oxy_airlayer_compat::query::compile::PreaggSource,
) -> agentic_connector::rollup::RollupSource<'_> {
    use oxy_airlayer_compat::query::compile::PreaggSource;
    match source {
        PreaggSource::Local(path) => agentic_connector::rollup::RollupSource::Local(path),
        PreaggSource::Blob { config, .. } => agentic_connector::rollup::RollupSource::Blob {
            region: config.region.as_deref(),
            endpoint_url: config.endpoint_url.as_deref(),
        },
    }
}
