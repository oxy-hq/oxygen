//! What seeding a sandbox's schema copied ([`SeedReport`]): `oxy-oltp`'s seed
//! fills it, and the sandbox's recorded OLTP state keeps its counts. Pure
//! vocabulary, here so a domain can read that state without the store client
//! (custom-apps split C6-prep).

use serde::Serialize;

/// What a seed copied.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct SeedReport {
    /// Every table copied, in name order.
    pub tables: Vec<String>,
    /// The tables left empty: over a cap.
    pub structure_only: Vec<String>,
    pub rows_copied: u64,
    pub sequences: usize,
    pub foreign_keys: usize,
    /// Added `NOT VALID`: they reference a table left empty.
    pub foreign_keys_not_valid: Vec<String>,
    /// Not copied: they reference a table outside the app's schema.
    pub foreign_keys_skipped: Vec<String>,
    /// What the copies still use of staging's schema — `<column or default>
    /// uses <type or function>` — and so what stops a staging migration from
    /// dropping it while the sandbox exists.
    pub staging_dependencies: Vec<String>,
}
