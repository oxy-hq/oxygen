//! Integration tests for `oxy-api-cameras` (the camera routes over the
//! `oxy-cameras` domain), in ONE binary.
//!
//! Cargo compiles every `tests/*.rs` into its own executable, each statically
//! linking the whole dependency graph — so a test *file* costs a link, not just
//! a compile. Grouping keeps that cost proportional to crates rather than to
//! files. Add a case as a `mod` below, not as a new `tests/*.rs`.
//!
//! See `internal-docs/testing.md` for the cost model.

mod alerts_fake;
mod smoke_e2e;
mod smoke_real_airhouse;
