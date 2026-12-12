//! The rollup source a compiled semantic query reads its Parquet from, in the
//! connector's terms (`/semantic-query`'s rollup short-circuit), and the
//! redaction that keeps where it lives out of a `?debug=1` answer.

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

/// Replace the argument of every `read_parquet('...')` with a placeholder.
///
/// `?debug=1` exists to show the *shape* of the query that ran, not where the
/// bytes live: a rollup's SQL embeds an `s3://<bucket>/<key>` URI or an
/// absolute state-dir path, neither of which the bundle author needs and both
/// of which describe server-side storage layout. No credentials appear in the
/// string either way — this keeps the disclosure surface the same as the
/// warehouse path's.
pub(super) fn redact_parquet_sources(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut rest = sql;
    // The call-site search itself is quote-unaware: a string literal whose
    // *contents* were `read_parquet(` would start a redaction. Caller-supplied
    // filter values DO reach this string — airlayer inlines them as literals,
    // there are no bind parameters — so a bundle can inject that text. It
    // can't hide anything, though: `generate_reagg_sql` puts the real
    // `read_parquet(` in the `FROM`, ahead of any `WHERE` literal, so the
    // genuine path is always consumed first and an injected call can only
    // mangle the caller's own `?debug=1` output. Left as is on that basis —
    // and the `None` arm below redacts rather than emitting the remainder, so
    // the argument does not have to assume airlayer keeps emitting exactly one
    // call the way it does today.
    while let Some(idx) = rest.find("read_parquet(") {
        let (head, tail) = rest.split_at(idx + "read_parquet(".len());
        out.push_str(head);
        // Balance parens rather than stopping at the first `)`: airlayer emits
        // a single quoted path today, but a list or glob helper
        // (`read_parquet(list_value('a','b'))`) would otherwise be cut mid-call
        // and leave unbalanced SQL in the response.
        let mut depth = 1usize;
        let mut in_quote = false;
        let mut end = None;
        for (i, c) in tail.char_indices() {
            // Parens inside a string literal are path characters, not
            // structure: `read_parquet('/data/a)b.parquet')` would otherwise
            // close at the quoted `)` and leak the rest of the path.
            match c {
                '\'' => in_quote = !in_quote,
                '(' if !in_quote => depth += 1,
                ')' if !in_quote => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        match end {
            Some(close) => {
                out.push_str("'<redacted>'");
                rest = &tail[close..];
            }
            // Unbalanced input — an injected filter literal can leave the
            // quote state stuck. Redact and stop: emitting the remainder
            // verbatim would disclose every later `read_parquet(` path to a
            // request that controls the injection. Debug SQL is best-effort by
            // then, so a truncation is the right trade.
            None => {
                out.push_str("'<redacted>'");
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}
