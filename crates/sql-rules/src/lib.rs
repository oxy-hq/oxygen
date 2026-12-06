//! The SQL rules contract (domain A1): how Oxy parses SQL wherever a check
//! depends on it, what SQL a custom app may send to its own Airhouse schema,
//! the schema naming those rules read, and the rewrite and verifier that keep a
//! workspace preview's Airhouse writes in the preview's own schemas.
//!
//! A kernel crate: pure functions over sqlparser's tree, naming no internal
//! crate, so a domain (the workspace runtime, previews, custom apps) states
//! these rules without depending on the Airhouse client. Down from
//! `airhouse` (all but `preview_sql`'s Postgres `registry`) and from
//! `oxy-shared` (`app_schema`); `airhouse` re-exports every module at its old
//! path.

/// The schemas a custom app owns, and how a non-production environment's
/// sibling of one is named.
pub mod app_schema;

/// The SQL a custom app may send to its own Airhouse schema.
pub mod sql_rules;

/// An app's statement moved from its own schema to a non-production sibling,
/// checked against both.
pub mod sql_retarget;

/// How SQL is parsed wherever a check depends on it: tokenized once, refused
/// when nested too deep, and parsed on a stack that holds the tree.
pub mod sql_parse;

/// Which statements in a SQL string write: the read/write classifier a
/// workspace preview's write hold and a custom app's staging fences share.
/// Out of `agentic-connector` (custom-apps split, B2 prep).
pub mod sql_kind;

/// Which tables a read statement reads, or that it cannot say: the relations a
/// function result cache drops an answer on.
pub mod read_tables;

/// An upper bound on a statement's tree depth, read from its tokens.
mod sql_depth;

/// The rewrite and verifier that keep a workspace preview's Airhouse writes in
/// the preview's own schemas.
pub mod preview_sql;
