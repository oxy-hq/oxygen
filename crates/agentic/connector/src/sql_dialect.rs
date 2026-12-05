//! A connector's [`SqlDialect`] as the read/write classifier parses it.
//!
//! The classifier (`oxy_sql_rules::sql_kind`) is kernel and so cannot name
//! `agentic-core`'s `SqlDialect`; it takes its own [`ParseDialect`]. This is
//! the one place a `SqlDialect` becomes one, so every fence that classifies a
//! connector's SQL parses it the same way.

use oxy_sql_rules::sql_kind::ParseDialect;

use crate::SqlDialect;

/// The [`ParseDialect`] for a connector's [`SqlDialect`]. ClickHouse is
/// matched through [`SqlDialect::CLICKHOUSE`], never its label; every other
/// `Other` vendor (MySQL, DOMO, …) parses with the generic dialect.
pub fn parse_dialect(dialect: SqlDialect) -> ParseDialect {
    if dialect == SqlDialect::CLICKHOUSE {
        return ParseDialect::ClickHouse;
    }
    match dialect {
        SqlDialect::Snowflake => ParseDialect::Snowflake,
        SqlDialect::BigQuery => ParseDialect::BigQuery,
        SqlDialect::Postgres => ParseDialect::Postgres,
        SqlDialect::DuckDb => ParseDialect::DuckDb,
        SqlDialect::Sqlite => ParseDialect::Sqlite,
        SqlDialect::Other(_) => ParseDialect::Generic,
    }
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;

    use oxy_sql_rules::sql_kind::parser_dialect;
    use sqlparser::dialect::{
        BigQueryDialect, ClickHouseDialect, DuckDbDialect, GenericDialect, PostgreSqlDialect,
        SQLiteDialect, SnowflakeDialect,
    };

    use super::*;

    /// Each connector dialect parses as the sqlparser dialect it did when the
    /// classifier took a `SqlDialect` (`agentic_connector::sql_kind::
    /// parser_dialect`, before the move to `oxy-sql-rules`).
    #[test]
    fn each_connector_dialect_parses_as_itself() {
        for (dialect, expected) in [
            (SqlDialect::CLICKHOUSE, TypeId::of::<ClickHouseDialect>()),
            (SqlDialect::Snowflake, TypeId::of::<SnowflakeDialect>()),
            (SqlDialect::BigQuery, TypeId::of::<BigQueryDialect>()),
            (SqlDialect::Postgres, TypeId::of::<PostgreSqlDialect>()),
            (SqlDialect::DuckDb, TypeId::of::<DuckDbDialect>()),
            (SqlDialect::Sqlite, TypeId::of::<SQLiteDialect>()),
            (SqlDialect::MYSQL, TypeId::of::<GenericDialect>()),
            (SqlDialect::Other("DOMO"), TypeId::of::<GenericDialect>()),
            (
                SqlDialect::Other("anything"),
                TypeId::of::<GenericDialect>(),
            ),
        ] {
            assert_eq!(
                parser_dialect(parse_dialect(dialect)).dialect(),
                expected,
                "{dialect:?}"
            );
        }
    }
}
