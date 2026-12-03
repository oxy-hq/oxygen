//! What an Airhouse migration file is held to: the app's own schema (the one
//! `ctx.airhouse` writes) and DuckLake's DDL rules.

use oxy_sql_rules::sql_rules::{self, Access};

use super::types::{DeclaredMigration, MigrationError};

/// `app_<writer>` for this slug — the same derivation `ctx.airhouse` uses.
pub fn airhouse_schema_for(app_slug: &str) -> Result<String, MigrationError> {
    let writer = oxy_shared::oltp_writer::app_writer_name(app_slug).ok_or_else(|| {
        MigrationError::BadManifest(format!(
            "oxy-app.json declares airhouseMigrations, but the app's slug '{app_slug}' cannot name \
             a schema: a slug must start with a letter, be at most {max} characters, and use only \
             lowercase letters, digits and hyphens",
            max = oxy_shared::oltp_writer::MAX_NAME_LEN,
        ))
    })?;
    oxy_shared::oltp_writer::WriterRef::app(&writer)
        .map(|w| w.schema_name())
        .map_err(|e| MigrationError::BadManifest(e.to_string()))
}

/// Check one file against the schema and DuckLake's rules.
pub fn check_file(m: &DeclaredMigration, schema: &str) -> Result<Vec<String>, MigrationError> {
    sql_rules::check(&m.sql, schema, Access::Ddl).map_err(|e| MigrationError::AirhouseRule {
        filename: m.filename.clone(),
        message: e.to_string(),
    })
}
