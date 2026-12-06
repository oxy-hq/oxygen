//! The names `read_tables` judges by: keywords sqlparser takes for a table
//! name, system schemas, and functions that are random, read the clock, or
//! read a table, file or query handed to them by name. Every list errs toward
//! `Unsure`: a name here that is harmless only costs a cache miss.

use sqlparser::ast::{Ident, ObjectName, ObjectNamePart};

/// Keywords some dialect writes before a table in `FROM` (Postgres's
/// `ONLY t` and `ROWS FROM (…)`, DuckDB's `(DESCRIBE t)`, `(SUMMARIZE t)`,
/// `(SHOW t)`, `(PIVOT …)`). sqlparser takes any keyword as a name, so it
/// reads `FROM ONLY orders` as a table named `only` aliased `orders`: the real
/// table would go unlisted.
const PREFIX_KEYWORDS: &[&str] = &[
    "only",
    "rows",
    "describe",
    "desc",
    "show",
    "summarize",
    "pivot",
    "unpivot",
    "explain",
    "from",
    "select",
    "with",
    "values",
    "stream",
    "directory",
    "the",
];

/// A single unquoted part spelled like one of [`PREFIX_KEYWORDS`].
pub(super) fn is_prefix_keyword(name: &ObjectName) -> bool {
    matches!(name.0.as_slice(), [ObjectNamePart::Identifier(ident)]
        if ident.quote_style.is_none()
            && PREFIX_KEYWORDS.iter().any(|k| ident.value.eq_ignore_ascii_case(k)))
}

/// Schemas and catalogs that hold the database's own state, not an app's
/// tables: what they say changes without a write to anything this lists.
const SYSTEM_SCHEMAS: &[&str] = &[
    "information_schema",
    "pg_catalog",
    "pg_toast",
    "system",
    "sys",
    "mysql",
    "performance_schema",
    "snowflake",
    "account_usage",
    "temp",
    "temporary",
];

/// Prefixes of catalog relations and functions reached without a schema
/// (`pg_class`, `sqlite_master`, `duckdb_tables`, BigQuery's `__TABLES__`).
const SYSTEM_PREFIXES: &[&str] = &["pg_", "sqlite_", "duckdb_", "__", "system$"];

fn is_system_schema(part: &str) -> bool {
    SYSTEM_SCHEMAS.contains(&part) || part.starts_with("pg_temp") || part.starts_with("pg_toast")
}

/// Lowercased parts of a relation or function name: in a system schema, or
/// named like a catalog object (`pg_class`, `pg_table_size(…)`).
pub(super) fn is_system_name(parts: &[String]) -> bool {
    let Some((last, qualifiers)) = parts.split_last() else {
        return false;
    };
    qualifiers.iter().any(|q| is_system_schema(q))
        || SYSTEM_PREFIXES.iter().any(|p| last.starts_with(p))
}

/// Functions whose value changes from call to call, or with session state,
/// without a write.
const RANDOM_FUNCTIONS: &[&str] = &[
    "normal_rand",
    "gen_salt",
    "current_setting",
    "set_config",
    "getvariable",
    "getsetting",
    "last_insert_id",
    "found_rows",
    "row_count",
    "scope_identity",
    "txid_current",
    "txid_current_if_assigned",
    "last_query_id",
    "rownumberinblock",
    "rownumberinallblocks",
    "blocknumber",
    "newid",
    "newsequentialid",
    "nextval",
    "currval",
    "lastval",
    "setval",
    "setseed",
    "seq1",
    "seq2",
    "seq4",
    "seq8",
    "canonicalrand",
    "fuzzbits",
    "generateulid",
    "generatesnowflakeid",
];

/// Lowercased last part of a function name: `random`, `rand*`, anything
/// generating a UUID, sequences, transaction and block counters.
pub(super) fn is_random(name: &str) -> bool {
    name.starts_with("rand")
        || name.contains("random")
        || name.contains("uuid")
        || RANDOM_FUNCTIONS.contains(&name)
}

/// Snowflake's and Oracle's `seq.NEXTVAL` / `seq.CURRVAL`: a sequence read
/// written as a column, which advances per call.
pub(super) fn is_sequence_read(parts: &[Ident]) -> bool {
    parts.last().is_some_and(|last| {
        last.quote_style.is_none()
            && ["nextval", "currval"]
                .iter()
                .any(|s| last.value.eq_ignore_ascii_case(s))
    })
}

/// Functions that read a relation, a file or a query handed over as a value,
/// which no `FROM` names, or that look an object up in the catalog by name.
/// Most are table functions, refused in `FROM` already; the name catches them
/// anywhere else. Lowercased last parts.
const READS_BY_NAME: &[&str] = &[
    // Postgres: SQL run from a string, catalog lookups by name.
    "ts_stat",
    "ts_rewrite",
    "connectby",
    "loread",
    "lowrite",
    "obj_description",
    "col_description",
    "shobj_description",
    "row_security_active",
    // DuckDB: a query or a table named in a string.
    "query",
    "query_table",
    // ClickHouse table functions, and `file()`, which reads a file as a value.
    "remote",
    "remotesecure",
    "cluster",
    "clusterallreplicas",
    "merge",
    "url",
    "file",
    "s3",
    "s3cluster",
    "gcs",
    "hdfs",
    "azureblobstorage",
    "iceberg",
    "deltalake",
    "hudi",
    "mysql",
    "postgresql",
    "mongodb",
    "redis",
    "jdbc",
    "odbc",
    "executable",
    "input",
    "view",
    "dictionary",
    "hascolumnintable",
    // Snowflake: a name or query computed from a string, an object's DDL.
    "identifier",
    "to_query",
    "get_ddl",
    "infer_schema",
    // BigQuery: SQL run on another database.
    "external_query",
    // SQL Server and MySQL: another server, a file, catalog lookups by name.
    "openrowset",
    "openquery",
    "opendatasource",
    "openxml",
    "load_file",
    "ident_current",
    "object_id",
];

/// Prefixes of the same: ClickHouse dictionaries and `joinGet`, Postgres large
/// objects, `dblink`, `crosstab` and `to_regclass`, DuckDB's `read_csv`.
const READS_BY_NAME_PREFIXES: &[&str] = &[
    "dictget", "dicthas", "dictisin", "joinget", "lo_", "dblink", "crosstab", "to_reg", "read_",
];

/// Infixes of the same: Postgres's `query_to_xml` family (`table_to_xml`,
/// `cursor_to_xml`, `schema_to_xml`, `database_to_xml`, their `xmlschema`
/// forms), every `has_*_privilege`, and the scanners (`parquet_scan`,
/// `postgres_scan`, Snowflake's `result_scan`).
const READS_BY_NAME_INFIXES: &[&str] = &["_to_xml", "_privilege", "_scan"];

/// Lowercased last part of a function name: one of [`READS_BY_NAME`] or
/// spelled like one.
pub(super) fn reads_by_name(name: &str) -> bool {
    READS_BY_NAME.contains(&name)
        || READS_BY_NAME_PREFIXES.iter().any(|p| name.starts_with(p))
        || READS_BY_NAME_INFIXES.iter().any(|p| name.contains(p))
}

/// Calls that read the time.
pub(super) const CLOCK_FUNCTIONS: &[&str] = &[
    "now",
    "current_date",
    "current_time",
    "current_timestamp",
    "current_datetime",
    "localtime",
    "localtimestamp",
    "getdate",
    "getutcdate",
    "sysdate",
    "sysdatetime",
    "sysdatetimeoffset",
    "sysutcdatetime",
    "systimestamp",
    "curdate",
    "curtime",
    "utc_date",
    "utc_time",
    "utc_timestamp",
    "unix_timestamp",
    "transaction_timestamp",
    "statement_timestamp",
    "clock_timestamp",
    "timeofday",
    "today",
    "yesterday",
    "now64",
    "nowinblock",
    "get_current_time",
    "get_current_timestamp",
    "current_localtime",
    "current_localtimestamp",
    "age",
];

/// Bare keywords that read the time when a dialect parses them as a name, not
/// a call (Oracle's `SYSDATE`). Not `today` or `age`: those are columns.
pub(super) const CLOCK_KEYWORDS: &[&str] = &[
    "sysdate",
    "systimestamp",
    "current_date",
    "current_time",
    "current_timestamp",
    "localtime",
    "localtimestamp",
];

/// String literals Postgres reads as the time when cast to a date or time.
pub(super) const CLOCK_LITERALS: &[&str] = &["now", "today", "tomorrow", "yesterday"];
