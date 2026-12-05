//! The schema loader behind `POST /databases/sync`: the dialect-specific
//! `INFORMATION_SCHEMA` queries a sync renders models from, and DOMO's
//! dataset API.
//!
//! Moved here from `oxy_config_loader::semantic::loader` in domain S7 (F8): it connects
//! through the workspace SQL port (`oxy_workspace_request::WorkspaceSql`)
//! instead of `oxy`'s legacy connector, and reads typed rows by column name.

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

use agentic_core::connector::DatabaseConnector;
use futures::StreamExt;
use itertools::Itertools;
use oxy_config::model::{Database, DatabaseType, Dimension, SemanticModels};
use oxy_config::secret_resolver::SecretResolver;
use oxy_shared::errors::OxyError;
use slugify::slugify;

use crate::domo::DOMO;
use crate::inspector::{Rows, refuse_before_connect, run};

mod rows;
use rows::{DDLRecord, SchemaRecord, ddl_records, schema_records};

pub struct ColumnNames {
    dataset: String,
    table: String,
    column: String,
    data_type: String,
    is_partitioning_column: String,
    ddl: String,
    description: String,
}

impl Default for ColumnNames {
    fn default() -> Self {
        Self {
            dataset: "table_schema".to_string(),
            table: "table_name".to_string(),
            column: "column_name".to_string(),
            data_type: "data_type".to_string(),
            is_partitioning_column: "is_partitioning_column".to_string(),
            ddl: "ddl".to_string(),
            description: "column_comment".to_string(),
        }
    }
}

impl ColumnNames {
    pub fn with_dataset(mut self, dataset: &str) -> Self {
        self.dataset = dataset.to_string();
        self
    }

    pub fn with_table(mut self, table: &str) -> Self {
        self.table = table.to_string();
        self
    }

    pub fn with_column(mut self, column: &str) -> Self {
        self.column = column.to_string();
        self
    }

    pub fn with_data_type(mut self, data_type: &str) -> Self {
        self.data_type = data_type.to_string();
        self
    }

    pub fn with_is_partitioning_column(mut self, is_partitioning_column: &str) -> Self {
        self.is_partitioning_column = is_partitioning_column.to_string();
        self
    }

    pub fn with_ddl(mut self, ddl: &str) -> Self {
        self.ddl = ddl.to_string();
        self
    }

    pub fn with_description(mut self, description: &str) -> Self {
        self.description = description.to_string();
        self
    }
}

pub struct GetSchemaQueryBuilder {
    columns_table: String,
    tables_table: String,
    filter_tables: Vec<String>,
    filter_dataset: Option<String>,
    column_names: ColumnNames,
}

impl Default for GetSchemaQueryBuilder {
    fn default() -> Self {
        Self {
            columns_table: "INFORMATION_SCHEMA.COLUMNS".to_string(),
            tables_table: "INFORMATION_SCHEMA.TABLES".to_string(),
            filter_dataset: None,
            filter_tables: vec![],
            column_names: Default::default(),
        }
    }
}

impl GetSchemaQueryBuilder {
    pub fn with_columns_table(mut self, columns_table: String) -> Self {
        self.columns_table = columns_table;
        self
    }

    pub fn with_tables_table(mut self, tables_table: String) -> Self {
        self.tables_table = tables_table;
        self
    }

    pub fn with_column_names(mut self, column_names: ColumnNames) -> Self {
        self.column_names = column_names;
        self
    }

    pub fn with_filter_dataset(mut self, dataset: String) -> Self {
        if dataset.is_empty() {
            return self;
        }
        self.filter_dataset = Some(dataset);
        self
    }

    pub fn with_filter_tables(mut self, tables: Vec<String>) -> Self {
        self.filter_tables = tables;
        self
    }

    pub fn build_ddl(&self) -> String {
        let mut query = format!(
            "SELECT {}, {} FROM {}",
            self.column_names.dataset, self.column_names.ddl, self.tables_table
        );
        let where_clause = self.get_where_clause();
        query.push_str(&where_clause);
        query
    }

    pub fn build(&self) -> String {
        let mut query = format!(
            "SELECT {}, {}, {}, {}, {}, {} FROM {}",
            self.column_names.dataset,
            self.column_names.table,
            self.column_names.column,
            self.column_names.data_type,
            self.column_names.is_partitioning_column,
            self.column_names.description,
            self.columns_table,
        );
        let where_clause = self.get_where_clause();
        query.push_str(&where_clause);
        query
    }

    fn get_table_filter(&self) -> Option<String> {
        if self.filter_tables.is_empty() {
            return None;
        }
        Some(
            self.filter_tables
                .iter()
                .map(|v| {
                    if v.contains("*") {
                        format!("{} LIKE '{}'", self.column_names.table, v.replace("*", "%"))
                    } else {
                        format!("{} = '{}'", self.column_names.table, v)
                    }
                })
                .join(" OR "),
        )
    }

    fn get_dataset_filter(&self) -> Option<String> {
        self.filter_dataset
            .as_ref()
            .map(|dataset| format!("{} = '{}'", self.column_names.dataset, dataset))
    }

    fn get_where_clause(&self) -> String {
        let dataset_filter = self.get_dataset_filter();
        let table_filter = self.get_table_filter();
        match (dataset_filter, table_filter) {
            (Some(dataset), Some(table)) => format!(" WHERE {dataset} AND ({table})"),
            (Some(dataset), None) => format!(" WHERE {dataset}"),
            (None, Some(table)) => format!(" WHERE {table}"),
            (None, None) => String::default(),
        }
    }
}

trait GetSchemaQuery {
    fn get_schemas_queries(&self) -> Result<Vec<String>, OxyError>;
    fn get_ddl_queries(&self) -> Result<Vec<String>, OxyError>;
}

impl GetSchemaQuery for Database {
    fn get_schemas_queries(&self) -> Result<Vec<String>, OxyError> {
        match &self.database_type {
            DatabaseType::Bigquery(_) => self
                .datasets()
                .iter()
                .map(|(dataset, tables)| {
                    let tables_filter = if tables.is_empty() {
                        String::default()
                    } else {
                        let table_conditions = tables
                            .iter()
                            .map(|v| {
                                if v.contains("*") {
                                    format!("c.table_name LIKE '{}'", v.replace("*", "%"))
                                } else {
                                    format!("c.table_name = '{v}'")
                                }
                            })
                            .join(" OR ");
                        format!(" WHERE {table_conditions}")
                    };

                    let query = format!(
                        "SELECT c.table_schema, c.table_name, c.column_name, c.data_type, c.is_partitioning_column, COALESCE(d.description, NULL) as description
                         FROM `{dataset}.INFORMATION_SCHEMA.COLUMNS` c
                         LEFT JOIN `{dataset}.INFORMATION_SCHEMA.COLUMN_FIELD_PATHS` d
                         ON c.table_name = d.table_name AND c.column_name = d.column_name{tables_filter}"
                    );
                    Ok(query)
                })
                .collect::<Result<Vec<_>, OxyError>>(),
            DatabaseType::ClickHouse(_) => self
                .datasets()
                .iter()
                .map(|(dataset, tables)| {
                    let query = GetSchemaQueryBuilder::default()
                        .with_column_names(
                            ColumnNames::default()
                                .with_dataset("database")
                                .with_table("table")
                                .with_column("name")
                                .with_data_type("type")
                                .with_is_partitioning_column("is_in_partition_key")
                                .with_description("comment"),
                        )
                        .with_filter_dataset(dataset.to_string())
                        .with_filter_tables(tables.clone())
                        .with_columns_table("system.columns".to_string())
                        .build();
                    Ok(query)
                })
                .collect::<Result<Vec<_>, OxyError>>(),
            DatabaseType::Snowflake(_) => self
                .datasets()
                .iter()
                .map(|(dataset, tables)| {
                    let tables_filter = if tables.is_empty() {
                        String::default()
                    } else {
                        let table_conditions = tables
                            .iter()
                            .map(|v| {
                                if v.contains("*") {
                                    format!("c.table_name LIKE '{}'", v.replace("*", "%"))
                                } else {
                                    format!("c.table_name = '{v}'")
                                }
                            })
                            .join(" OR ");
                        format!(" AND ({table_conditions})")
                    };

                    let schema_filter = if dataset.is_empty() {
                        "c.TABLE_SCHEMA <> 'INFORMATION_SCHEMA'".to_string()
                    } else {
                        format!("c.TABLE_SCHEMA = '{dataset}'")
                    };

                    let query = format!(
                        "SELECT c.TABLE_SCHEMA as table_schema,
                                c.TABLE_NAME as table_name,
                                c.COLUMN_NAME as column_name,
                                c.DATA_TYPE as data_type,
                                CASE WHEN c.IS_IDENTITY = 'YES' THEN TRUE ELSE FALSE END as is_partitioning_column,
                                c.COMMENT as description
                         FROM INFORMATION_SCHEMA.COLUMNS c
                         WHERE {schema_filter}{tables_filter}
                         ORDER BY c.TABLE_SCHEMA, c.TABLE_NAME, c.ORDINAL_POSITION"
                    );
                    tracing::debug!("Snowflake schema query for dataset '{}': {}", dataset, query);
                    Ok(query)
                })
                .collect::<Result<Vec<_>, OxyError>>(),

            DatabaseType::DuckDB(_) => {
                // DuckDB uses the information_schema structure
                let query = "SELECT schema_name as table_schema,
                            database_name,
                            table_name,
                            column_name,
                            data_type,
                            FALSE as is_partitioning_column,
                            comment
                     FROM duckdb_columns
                     WHERE schema_name NOT IN ('information_schema', 'pg_catalog', 'ducklake')
                     ORDER BY schema_name, table_name, column_index".to_string();
                tracing::debug!("DuckDB schema query: {}", query);
                Ok(vec![query])
            }

            DatabaseType::MotherDuck(_) => {
                // MotherDuck uses the same information_schema structure as DuckDB
                // but we filter by schemas specified in config
                self.datasets()
                    .iter()
                    .map(|(schema, tables)| {
                        let query = GetSchemaQueryBuilder::default()
                            .with_column_names(
                                ColumnNames::default()
                                    .with_is_partitioning_column("FALSE as is_partitioning_column")
                                    .with_description("NULL as description"),
                            )
                            .with_filter_dataset(schema.to_string())
                            .with_filter_tables(tables.clone())
                            .with_columns_table("information_schema.columns".to_string())
                            .build();
                        tracing::debug!("MotherDuck schema query for schema '{}': {}", schema, query);
                        Ok(query)
                    })
                    .collect::<Result<Vec<_>, OxyError>>()
            }

            DatabaseType::Postgres(_)
            | DatabaseType::PostgresManaged(_)
            | DatabaseType::Redshift(_) => {
                // One scan of information_schema covers the whole connected
                // database — Postgres configs carry no `datasets` list, so
                // `self.datasets()` is empty and the per-dataset builder used
                // by MotherDuck/Snowflake would emit zero queries.
                //
                // Column aliases are load-bearing: they must match
                // `SchemaRecord`'s field names / serde aliases.
                //
                // `NULL::text` rather than bare `NULL` — Postgres types an
                // untyped NULL as `unknown`, which the Arrow bridge cannot
                // map. Comments are skipped rather than joined from
                // pg_description, whose regclass cast fails on any table the
                // connected role cannot see (the analyst role hits exactly
                // that on `oxy_meta`).
                let query = "SELECT table_schema,
                            current_database() as database_name,
                            table_name,
                            column_name,
                            data_type,
                            FALSE as is_partitioning_column,
                            NULL::text as description
                     FROM information_schema.columns
                     WHERE table_schema NOT IN ('pg_catalog', 'information_schema')
                     ORDER BY table_schema, table_name, ordinal_position"
                    .to_string();
                tracing::debug!("Postgres schema query: {}", query);
                Ok(vec![query])
            }

            _ => Err(OxyError::ConfigurationError(
                "Unsupported database type".to_string(),
            )),
        }
    }
    fn get_ddl_queries(&self) -> Result<Vec<String>, OxyError> {
        match &self.database_type {
            DatabaseType::Bigquery(_) => self
                .datasets()
                .iter()
                .map(|(dataset, tables)| {
                    let query = GetSchemaQueryBuilder::default()
                        .with_tables_table(format!("{dataset}.INFORMATION_SCHEMA.TABLES"))
                        .with_filter_tables(tables.clone())
                        .build_ddl();
                    Ok(query)
                })
                .collect::<Result<Vec<_>, OxyError>>(),
            DatabaseType::ClickHouse(_) => self
                .datasets()
                .iter()
                .map(|(dataset, tables)| {
                    let query = GetSchemaQueryBuilder::default()
                        .with_column_names(
                            ColumnNames::default()
                                .with_dataset("database")
                                .with_ddl("create_table_query")
                                .with_table("name"),
                        )
                        .with_tables_table("system.tables".to_string())
                        .with_filter_dataset(dataset.to_string())
                        .with_filter_tables(tables.clone())
                        .build_ddl();
                    Ok(query)
                })
                .collect::<Result<Vec<_>, OxyError>>(),
            DatabaseType::Snowflake(_) => {
                // Snowflake's GET_DDL function requires constant arguments and cannot be used
                // in bulk queries with dynamic table names. DDL information is not critical
                // for semantic model generation, so we skip it for Snowflake.
                Ok(vec![])
            }

            DatabaseType::DuckDB(_) => {
                // DuckDB supports querying table DDL via information_schema when available
                let query = "SELECT schema_name as table_schema, sql as ddl
                    FROM duckdb_tables
                    WHERE
                        schema_name NOT IN ('information_schema', 'pg_catalog', 'ducklake')
                        AND sql IS NOT NULL"
                    .to_string();
                tracing::debug!("DuckDB DDL query: {}", query);
                Ok(vec![query])
            }

            DatabaseType::MotherDuck(_) => {
                // MotherDuck's information_schema doesn't expose DDL statements via sql column
                // DDL information is not critical for semantic model generation, so we skip it
                tracing::debug!(
                    "MotherDuck: Skipping DDL queries (not supported via information_schema)"
                );
                Ok(vec![])
            }

            DatabaseType::Postgres(_)
            | DatabaseType::PostgresManaged(_)
            | DatabaseType::Redshift(_) => {
                // information_schema exposes no DDL text. Not critical for
                // semantic-model generation — the same call MotherDuck makes.
                tracing::debug!("Postgres: skipping DDL queries (no information_schema source)");
                Ok(vec![])
            }

            _ => Err(OxyError::ConfigurationError(
                "Unsupported database type".to_string(),
            )),
        }
    }
}

/// Run every query, at most ten at a time, and return their results in the
/// order of `queries`. Each is one statement read to the end; a result the
/// connector cut short is an error ([`run`]).
async fn fetch_results(
    queries: Vec<String>,
    connector: &Arc<dyn DatabaseConnector>,
) -> Result<Vec<Rows>, OxyError> {
    futures::stream::iter(queries.into_iter().enumerate().map(|(query_idx, query)| {
        let connector = connector.clone();
        async move {
            tracing::debug!("Executing query #{}: {}", query_idx + 1, query);
            let result = run(connector.as_ref(), &query).await?;
            tracing::debug!(
                "Total records from query #{}: {}",
                query_idx + 1,
                result.rows.len()
            );
            Ok::<_, OxyError>(result)
        }
    }))
    .buffered(10)
    .collect::<Vec<_>>()
    .await
    .into_iter()
    .collect()
}

/// Where a loader reads its schema from.
enum LoaderSource {
    /// A SQL database: the `INFORMATION_SCHEMA` (or `system.columns`) queries.
    Sql(Arc<dyn DatabaseConnector>),
    /// DOMO: its dataset API, which carries the descriptions and synonyms.
    Domo(DOMO),
}

pub struct SchemaLoader {
    database: Database,
    source: LoaderSource,
}

impl SchemaLoader {
    /// A loader for `database`. `connect` opens it (the handler passes the
    /// workspace SQL port's `connect`) and is called only after
    /// `refuse_before_connect` passed, and never for DOMO, which is read
    /// through its dataset API.
    pub async fn from_database<C, F>(
        database: &Database,
        connect: C,
        secrets: &dyn SecretResolver,
    ) -> Result<Self, OxyError>
    where
        C: FnOnce() -> F,
        F: Future<Output = Result<Arc<dyn DatabaseConnector>, OxyError>>,
    {
        refuse_before_connect(database, "Schema loading")?;
        let source = match &database.database_type {
            DatabaseType::DOMO(domo) => {
                LoaderSource::Domo(DOMO::from_config(secrets, domo.clone()).await?)
            }
            _ => LoaderSource::Sql(connect().await?),
        };
        Ok(SchemaLoader {
            database: database.clone(),
            source,
        })
    }

    /// The SQL connector, for every database type but DOMO.
    fn connector(&self) -> Result<&Arc<dyn DatabaseConnector>, OxyError> {
        match &self.source {
            LoaderSource::Sql(connector) => Ok(connector),
            LoaderSource::Domo(_) => Err(OxyError::RuntimeError(
                "a DOMO database has no SQL schema queries".to_string(),
            )),
        }
    }

    pub async fn load_schema(
        &self,
    ) -> Result<HashMap<String, HashMap<String, SemanticModels>>, OxyError> {
        match &self.database.database_type {
            DatabaseType::DOMO(domo) => self.load_domo_schema(domo).await,
            DatabaseType::ClickHouse(_)
            | DatabaseType::Bigquery(_)
            | DatabaseType::Snowflake(_)
            | DatabaseType::DuckDB(_)
            | DatabaseType::MotherDuck(_)
            | DatabaseType::Postgres(_)
            | DatabaseType::PostgresManaged(_)
            | DatabaseType::Redshift(_) => {
                let db_type = db_type_label(&self.database.database_type);
                tracing::debug!(
                    "Starting schema load for {} database: {}",
                    db_type,
                    self.database.name
                );

                let queries = self.database.get_schemas_queries()?;
                tracing::debug!("Generated {} schema queries for {}", queries.len(), db_type);
                for (i, query) in queries.iter().enumerate() {
                    tracing::trace!("Query {}: {}", i + 1, query);
                }

                let mut records: Vec<SchemaRecord> = Vec::new();
                for result in fetch_results(queries, self.connector()?).await? {
                    records.extend(schema_records(&result)?);
                }
                tracing::debug!(
                    "Retrieved {} schema records from {}",
                    records.len(),
                    db_type
                );
                let datasets = records.into_iter().fold(HashMap::new(), |mut acc, record| {
                    let model: &mut HashMap<String, SemanticModels> =
                        acc.entry(record.dataset.clone()).or_default();
                    let table_name = match &self.database.database_type {
                        DatabaseType::Snowflake(sf) => {
                            // For Snowflake, use database.schema.table format
                            format!("{}.{}.{}", sf.database, record.dataset, record.table_name)
                        }
                        _ => {
                            // For other databases, use schema.table format
                            format!("{}.{}", record.dataset, record.table_name)
                        }
                    };

                    let entry: &mut SemanticModels = model
                        .entry(record.table_name.clone())
                        .or_insert(SemanticModels {
                            database: self.database.name.to_string(),
                            table: table_name,
                            description: Default::default(),
                            dimensions: vec![],
                            entities: vec![],
                            measures: vec![],
                            database_name: record.database_name.clone().unwrap_or_default(),
                        });
                    entry.dimensions.push(Dimension {
                        name: record.column_name.to_string(),
                        description: record.description,
                        synonyms: None,
                        sample: vec![],
                        data_type: Some(record.data_type.to_string()),
                        is_partition_key: if record.is_partitioning_column {
                            Some(record.is_partitioning_column)
                        } else {
                            None
                        },
                    });
                    acc
                });

                let total_tables = datasets.values().map(|tables| tables.len()).sum::<usize>();
                let total_dimensions = datasets
                    .values()
                    .flat_map(|tables| tables.values())
                    .map(|table| table.dimensions.len())
                    .sum::<usize>();

                tracing::debug!(
                    "Final results for {} database '{}': {} datasets, {} tables, {} dimensions",
                    db_type,
                    self.database.name,
                    datasets.len(),
                    total_tables,
                    total_dimensions
                );

                for (dataset_name, tables) in &datasets {
                    tracing::debug!("  Dataset '{}': {} tables", dataset_name, tables.len());
                    for (table_name, table) in tables {
                        tracing::debug!(
                            "    Table '{}': {} dimensions",
                            table_name,
                            table.dimensions.len()
                        );
                    }
                }

                Ok(datasets)
            }
            _ => Err(OxyError::ConfigurationError(
                "Unsupported database type".to_string(),
            )),
        }
    }

    /// A DOMO dataset's one model: its name and description from the dataset
    /// API, and each column's description and synonyms from the data dictionary.
    async fn load_domo_schema(
        &self,
        domo: &oxy_config::model::DOMO,
    ) -> Result<HashMap<String, HashMap<String, SemanticModels>>, OxyError> {
        let LoaderSource::Domo(domo_client) = &self.source else {
            return Err(OxyError::RuntimeError(
                "a DOMO database was loaded without its dataset client".to_string(),
            ));
        };
        let domo_dataset = domo_client.dataset();
        let dataset = domo_dataset.info(&domo.dataset_id).await?;
        let dataset_info = domo_dataset.details(&domo.dataset_id).await?;
        let file_stem = slugify!(&dataset.name, separator = "_", max_length = 60);
        Ok(HashMap::from_iter([(
            "domo".to_string(),
            HashMap::from_iter([(
                file_stem,
                SemanticModels {
                    database: self.database.name.clone(),
                    table: dataset.name,
                    description: dataset.description,
                    dimensions: dataset_info
                        .tables
                        .into_iter()
                        .flat_map(|table| table.columns)
                        .map(|col| Dimension {
                            name: col.name,
                            description: col.description,
                            synonyms: col.synonyms,
                            sample: vec![],
                            data_type: Some(col.r#type),
                            is_partition_key: None,
                        })
                        .collect(),
                    entities: vec![],
                    measures: vec![],
                    database_name: "".to_owned(),
                },
            )]),
        )]))
    }

    pub async fn load_ddl(&self) -> Result<HashMap<String, String>, OxyError> {
        match &self.database.database_type {
            // Postgres-family queries are empty (information_schema exposes no
            // DDL text), so these render no `.sql` file rather than failing
            // the whole sync after their models loaded.
            DatabaseType::ClickHouse(_)
            | DatabaseType::DuckDB(_)
            | DatabaseType::MotherDuck(_)
            | DatabaseType::Bigquery(_)
            | DatabaseType::Snowflake(_)
            | DatabaseType::Postgres(_)
            | DatabaseType::PostgresManaged(_)
            | DatabaseType::Redshift(_) => {
                let queries = self.database.get_ddl_queries()?;
                let mut records: Vec<DDLRecord> = Vec::new();
                for result in fetch_results(queries, self.connector()?).await? {
                    records.extend(ddl_records(&result)?);
                }
                let datasets = records.into_iter().fold(HashMap::new(), |mut acc, record| {
                    let entry: &mut String = acc.entry(record.dataset.clone()).or_default();
                    entry.push_str(&record.ddl);
                    entry.push('\n');
                    acc
                });
                Ok(datasets)
            }
            DatabaseType::DOMO(_) => Ok(HashMap::new()),
            _ => Err(OxyError::ConfigurationError(
                "Unsupported database type".to_string(),
            )),
        }
    }
}

/// The database type's name, for the loader's debug logs.
fn db_type_label(database_type: &DatabaseType) -> &'static str {
    match database_type {
        DatabaseType::ClickHouse(_) => "ClickHouse",
        DatabaseType::Postgres(_) => "Postgres",
        DatabaseType::PostgresManaged(_) => "PostgresManaged",
        DatabaseType::Redshift(_) => "Redshift",
        DatabaseType::Bigquery(_) => "BigQuery",
        DatabaseType::Snowflake(_) => "Snowflake",
        DatabaseType::MotherDuck(_) => "MotherDuck",
        DatabaseType::DuckDB(_) => "DuckDB",
        _ => "Unknown",
    }
}

#[cfg(test)]
#[path = "loader_tests.rs"]
mod tests;
