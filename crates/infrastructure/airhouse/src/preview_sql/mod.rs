//! Keeping a workspace preview's Airhouse writes in the preview's own schemas.
//!
//! The rewrite, the verifier and the namespace are the kernel SQL-rules
//! contract's (`oxy_sql_rules::preview_sql`) since domain A1, re-exported here
//! at their old paths. What stays is the Postgres store of which tables an
//! overlay holds ([`registry`]), which does I/O and so cannot sit in the
//! kernel.

pub use oxy_sql_rules::preview_sql::*;

/// The variable [`cow_max_rows`] reads, spelled here so the env-read guard
/// (`crates/tooling/guards/tests/integration/env_reads`) sees the read in this file;
/// `preview_cow_var_is_the_contracts` holds it equal to the contract's
/// [`COW_MAX_ROWS_VAR`].
const COW_MAX_ROWS_ENV: &str = "OXY_PREVIEW_COW_MAX_ROWS";

/// The copy-on-write cap: `OXY_PREVIEW_COW_MAX_ROWS`, or
/// [`DEFAULT_COW_MAX_ROWS`] when unset. The environment is read here, not in
/// the kernel contract, which parses the value ([`parse_cow_max_rows`]).
pub fn cow_max_rows() -> Result<u64, String> {
    parse_cow_max_rows(std::env::var(COW_MAX_ROWS_ENV).ok().as_deref())
}

#[cfg(test)]
#[test]
fn preview_cow_var_is_the_contracts() {
    assert_eq!(COW_MAX_ROWS_ENV, COW_MAX_ROWS_VAR);
}

#[cfg(feature = "preview-registry")]
pub mod registry;
