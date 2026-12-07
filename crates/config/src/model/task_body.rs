//! The bodies of the I/O automation tasks (`execute_sql`, `semantic_query`,
//! `http_request`, `omni_query`, `looker_query`).
//!
//! Split out of `model.rs` unchanged except where a comment says otherwise.

use super::*;

#[derive(Serialize, Deserialize, Debug, Clone, Validate, JsonSchema, Hash)]
#[garde(context(ValidationContext))]
#[serde(untagged)]
pub enum SQL {
    // `Query` first: with both keys present the runner has always run `sql_query`, and
    // an untagged enum takes the first variant that fits.
    Query {
        #[garde(length(min = 1))]
        sql_query: String,
    },
    File {
        #[garde(length(min = 1))]
        sql_file: String,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone, Validate, JsonSchema)]
#[garde(context(ValidationContext))]
pub struct ExecuteSQLTask {
    #[garde(custom(validate_database_exists))]
    pub database: String,
    #[garde(dive)]
    #[serde(flatten)]
    pub sql: SQL,
    /// Values are rendered when they are strings; any other JSON value passes through
    /// to the SQL context as it is, which the runner has always accepted.
    #[serde(default)]
    #[schemars(with = "Option<HashMap<String, String>>")]
    #[garde(skip)]
    pub variables: Option<HashMap<String, Value>>,

    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    #[garde(dive)]
    pub export: Option<TaskExport>,

    #[garde(range(min = 1))]
    pub dry_run_limit: Option<u64>,
}

impl Hash for ExecuteSQLTask {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.database.hash(state);
        self.sql.hash(state);
        if let Some(ref vars) = self.variables {
            for (key, value) in vars.iter().sorted_by_cached_key(|(key, _)| *key) {
                key.hash(state);
                value.hash(state);
            }
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Validate, JsonSchema)]
#[garde(context(ValidationContext))]
pub struct SemanticQueryTask {
    // TODO: validate
    #[garde(skip)]
    #[serde(flatten)]
    pub query: SemanticQueryParams,

    // Optional export configuration (reuses existing task export logic)
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    #[garde(dive)]
    pub export: Option<TaskExport>,

    // Optional variables for semantic model expressions
    #[garde(skip)]
    #[serde(default)]
    pub variables: Option<HashMap<String, Value>>,
}

impl Hash for SemanticQueryTask {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.query.hash(state);
        // Variables affect query results, so include them in hash
        if let Some(variables) = &self.variables {
            for (key, value) in variables {
                key.hash(state);
                value.to_string().hash(state); // Hash the JSON string representation
            }
        }
        // Export options don't affect semantic equivalence for caching
    }
}

fn default_http_method() -> String {
    "POST".to_string()
}

fn default_http_timeout_secs() -> u64 {
    30
}

/// Persist a field of an `http_request` JSON response back into a project secret.
///
/// This is the rotating-OAuth-token path: the QuickBooks token-refresh response
/// returns a new `refresh_token`, which we write back to the secret store so the
/// next run starts from the latest value (mirrors the Airway Intuit source).
#[derive(Serialize, Deserialize, Debug, Clone, Validate, JsonSchema, Hash)]
#[garde(context(ValidationContext))]
pub struct PersistToSecret {
    /// JSON pointer into the parsed response body, e.g. `/refresh_token`.
    #[garde(length(min = 1))]
    pub from: String,
    /// Project secret name to upsert with the extracted value.
    #[garde(length(min = 1))]
    pub name: String,
}

/// `type: http_request` — make an outbound HTTP request from a workflow.
///
/// The reusable primitive behind the QuickBooks JE-posting automation (and the
/// stop-gap for Oxy Functions' `ctx.fetch`). Templated fields render against the
/// prior-step render context; `{{ secrets.NAME }}` resolves declared `secrets`.
/// Egress is constrained (private/loopback/link-local hosts are always denied;
/// `allow_hosts`, when set, is an additional allowlist).
#[derive(Serialize, Deserialize, Debug, Clone, Validate, JsonSchema)]
#[garde(context(ValidationContext))]
pub struct HttpRequestTask {
    /// Request URL (Jinja-templated).
    #[garde(length(min = 1))]
    pub url: String,
    /// HTTP method (GET/POST/PUT/PATCH/DELETE). Defaults to POST.
    #[serde(default = "default_http_method")]
    #[garde(skip)]
    pub method: String,
    /// Request headers; values are Jinja-templated and may reference `{{ secrets.X }}`.
    /// A value that is not a string is skipped when the request is built, as it always was.
    #[serde(default)]
    #[schemars(with = "HashMap<String, String>")]
    #[garde(skip)]
    pub headers: HashMap<String, Value>,
    /// Raw request body (Jinja-templated). Mutually exclusive with `form`.
    #[serde(default)]
    #[garde(skip)]
    pub body: Option<String>,
    /// Form fields serialized as `application/x-www-form-urlencoded` (values templated).
    /// A value that is not a string is skipped, as for `headers`.
    #[serde(default)]
    #[schemars(with = "Option<HashMap<String, String>>")]
    #[garde(skip)]
    pub form: Option<HashMap<String, Value>>,
    /// Project secret names to resolve into the `{{ secrets.NAME }}` template scope.
    #[serde(default)]
    #[garde(skip)]
    pub secrets: Vec<String>,
    /// Request timeout in seconds (1–120). Defaults to 30.
    #[serde(default = "default_http_timeout_secs")]
    #[garde(range(min = 1, max = 120))]
    pub timeout_secs: u64,
    /// Accepted HTTP status codes. Empty → any 2xx is accepted; anything else fails the task.
    #[serde(default)]
    #[garde(skip)]
    pub expected_status: Vec<u16>,
    /// Allowed target hostnames (in addition to the always-on private-IP deny).
    /// Empty means "any public host"; set it to lock a task to specific APIs.
    #[serde(default)]
    #[garde(skip)]
    pub allow_hosts: Vec<String>,
    /// Optionally write a field of the JSON response back into a project secret.
    #[serde(default)]
    #[garde(dive)]
    pub persist_to_secret: Option<PersistToSecret>,
}

impl Hash for HttpRequestTask {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.url.hash(state);
        self.method.hash(state);
        for (k, v) in self.headers.iter().sorted_by_cached_key(|(k, _)| *k) {
            k.hash(state);
            v.hash(state);
        }
        self.body.hash(state);
        if let Some(ref form) = self.form {
            for (k, v) in form.iter().sorted_by_cached_key(|(k, _)| *k) {
                k.hash(state);
                v.hash(state);
            }
        }
        self.secrets.hash(state);
        self.timeout_secs.hash(state);
        self.expected_status.hash(state);
        self.allow_hosts.hash(state);
        self.persist_to_secret.hash(state);
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Validate, JsonSchema)]
#[garde(context(ValidationContext))]
pub struct OmniQueryTask {
    #[garde(custom(validate_omni_integration_exists))]
    pub integration: String,
    #[garde(length(min = 1))]
    pub topic: String,
    #[serde(flatten)]
    #[garde(skip)]
    pub query: crate::tool_params::OmniQueryParams,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    #[garde(dive)]
    pub export: Option<TaskExport>,
}

impl Hash for OmniQueryTask {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.integration.hash(state);
        self.topic.hash(state);
        self.query.hash(state);
    }
}

/// Task configuration for executing a Looker query within an automation.
#[derive(Serialize, Deserialize, Debug, Clone, Validate, JsonSchema)]
#[garde(context(ValidationContext))]
pub struct LookerQueryTask {
    /// Name of the Looker integration to use
    #[garde(custom(validate_looker_integration_exists))]
    pub integration: String,
    /// The LookML model name
    #[garde(length(min = 1))]
    pub model: String,
    /// The explore name within the model
    #[garde(length(min = 1))]
    pub explore: String,
    /// Query parameters
    #[serde(flatten)]
    #[garde(skip)]
    pub query: LookerQueryParams,
    /// Optional export configuration for query results
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    #[garde(dive)]
    pub export: Option<TaskExport>,
}

impl Hash for LookerQueryTask {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.integration.hash(state);
        self.model.hash(state);
        self.explore.hash(state);
        self.query.hash(state);
    }
}

fn default_sort_direction() -> String {
    "asc".to_string()
}

/// A sort field for a Looker query with explicit field name and direction.
#[derive(Serialize, Deserialize, Debug, Clone, JsonSchema, PartialEq, Eq, Hash)]
pub struct LookerSortField {
    pub field: String,
    #[serde(default = "default_sort_direction")]
    pub direction: String,
}

impl LookerSortField {
    pub fn to_looker_string(&self) -> String {
        if self.direction.eq_ignore_ascii_case("desc") {
            format!("{} desc", self.field)
        } else {
            format!("{} asc", self.field)
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, JsonSchema, PartialEq, Eq)]
pub struct LookerQueryParams {
    /// List of field names to include in the results (e.g., "orders.id", "orders.total")
    #[schemars(
        description = "Fields to select. Field name must be full name format {view}.{field_name}."
    )]
    pub fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Filter conditions as field name to Looker filter expression mappings."
    )]
    pub filters: Option<HashMap<String, String>>,
    /// Looker filter expression for complex OR conditions
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Looker filter expression for complex conditions.")]
    pub filter_expression: Option<String>,
    /// List of fields to sort by as `field asc` or `field desc`.
    /// Input accepts objects with `field` and `direction` ("asc"/"desc").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Fields to sort by using Looker syntax: 'view.field asc' or 'view.field desc'."
    )]
    pub sorts: Option<Vec<LookerSortField>>,
    /// Maximum number of rows to return (-1 for unlimited)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Maximum number of rows to return.")]
    pub limit: Option<i64>,
}

impl Hash for LookerQueryParams {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.fields.hash(state);
        // Sort the hashmap keys to ensure consistent hashing
        if let Some(filters) = &self.filters {
            let mut sorted: Vec<_> = filters.iter().collect();
            sorted.sort_by_key(|(k, _)| *k);
            for (k, v) in sorted {
                k.hash(state);
                v.hash(state);
            }
        }
        self.filter_expression.hash(state);
        self.sorts.hash(state);
        self.limit.hash(state);
    }
}
