use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Represents the type of an entity in the semantic model
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum EntityType {
    /// Primary entity representing the main subject of a view
    Primary,
    /// Foreign entity representing a reference to an entity defined in another view
    Foreign,
}

/// Represents an entity in the semantic model
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Entity {
    /// Unique identifier for the entity within the view
    pub name: String,
    /// Type of entity (primary or foreign)
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    /// Human-readable description of what this entity represents
    #[serde(default)]
    pub description: Option<String>,
    /// The dimension(s) that should be used as the key for the entity
    /// Can be a single key or multiple keys for composite primary keys
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Multiple keys for composite primary keys
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keys: Option<Vec<String>>,
}

/// Represents the data type of a dimension
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum DimensionType {
    String,
    Number,
    Date,
    Datetime,
    Boolean,
}

/// Represents a dimension in the semantic model
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Dimension {
    /// Unique identifier for the dimension within the view
    pub name: String,
    /// Data type of the dimension
    #[serde(rename = "type")]
    pub dimension_type: DimensionType,
    /// Human-readable description of what this dimension represents
    pub description: Option<String>,
    /// SQL expression that defines how to calculate this dimension
    pub expr: String,
    /// Original expression before variable encoding (if variables were used)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_expr: Option<String>,
    /// Example values to help users understand the dimension content
    pub samples: Option<Vec<String>>,
    /// Alternative names or terms that refer to this dimension
    pub synonyms: Option<Vec<String>>,
}

/// Represents the type of a measure aggregation. `number` is a pass-through:
/// `expr` must already contain its own aggregation.
//
// The pass-through contract lives in the doc comment above, on the enum, rather
// than on the `Number` variant: schemars turns a documented unit variant into a
// `oneOf`, which would reshape every checked-in schema that inlines this enum.
// An enum-level doc comment lands as `description` and keeps the flat string
// enum, so the builder copilot still gets told.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum MeasureType {
    Count,
    Sum,
    // airlayer's parser accepts `avg` as well; the alias keeps hand-written
    // YAML that airlayer parses from failing here. schemars reads `rename`,
    // not `alias`, so the generated schemas still advertise only `average`.
    #[serde(alias = "avg")]
    Average,
    Min,
    Max,
    CountDistinct,
    CountDistinctApprox,
    Median,
    Custom,
    Number,
}

/// Represents a filter condition for measures
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MeasureFilter {
    /// SQL expression for the filter condition
    pub expr: String,
    /// Original expression before variable encoding (if variables were used)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_expr: Option<String>,
    /// Human-readable description of the filter
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum DriverDirection {
    Positive,
    Negative,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum DriverStrength {
    Strong,
    #[default]
    Moderate,
    Weak,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum DriverConfidence {
    High,
    #[default]
    Medium,
    Low,
}

/// Functional form of a quantitative driver relationship.
///
/// This mirrors `oxy_airlayer_compat::schema::models::DriverForm`, which is where the shape
/// is actually defined (a basis plus a link, in `oxy_airlayer_compat::engine::response`).
/// The copy exists because this crate parses `.view.yml` itself, so a form the
/// engine accepts and this enum does not is a deserialization failure on a
/// perfectly valid file — keep the two variant lists in step.
///
/// Note the multi-term shapes (`quadratic`, `cubic`, `linear-log-quadratic`)
/// cannot be given their coefficients through this crate's [`Driver`], which
/// carries only the scalar `coefficient`. Declared here they are fit-only: the
/// shape is honoured, the magnitude comes from history.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum DriverForm {
    #[default]
    Linear,
    LogLog,
    LogLinear,
    LinearLog,
    Quadratic,
    Cubic,
    Sqrt,
    Inverse,
    LinearLogQuadratic,
}

/// A driver relationship: a measure that influences this measure's value.
///
/// Supports two modes: qualitative (`direction`/`strength`/`confidence`) and
/// quantitative (`coefficient`/`form`/`intercept`/`lag`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Driver {
    /// Fully qualified measure reference (e.g., "marketing.ad_spend").
    pub measure: String,
    /// Direction of the relationship.
    #[serde(default)]
    pub direction: DriverDirection,
    /// Strength of the relationship.
    #[serde(default)]
    pub strength: DriverStrength,
    /// Confidence in the relationship.
    #[serde(default)]
    pub confidence: DriverConfidence,
    /// Marginal effect coefficient (quantitative mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coefficient: Option<f64>,
    /// Functional form of the relationship.
    #[serde(default)]
    pub form: DriverForm,
    /// Intercept term (quantitative mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intercept: Option<f64>,
    /// Lag in days before a change in the driver affects the target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lag: Option<u64>,
    /// Human-readable description of the relationship.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Links to supporting research, experiments, or documentation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refs: Option<Vec<String>>,
}

/// Represents a measure in the semantic model
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Measure {
    /// Unique identifier for the measure within the view
    pub name: String,
    /// Type of measure aggregation
    #[serde(rename = "type")]
    pub measure_type: MeasureType,
    /// Human-readable description of what this measure represents
    pub description: Option<String>,
    /// SQL expression for the measure (required for most types, not for count)
    pub expr: Option<String>,
    /// Original expression before variable encoding (if variables were used)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_expr: Option<String>,
    /// List of filters to apply to the measure calculation
    pub filters: Option<Vec<MeasureFilter>>,
    /// Sample values or example outputs to help users understand the measure
    pub samples: Option<Vec<String>>,
    /// Alternative names or terms that refer to this measure
    pub synonyms: Option<Vec<String>>,
    /// Driver relationships: measures that influence this measure's value
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drivers: Option<Vec<Driver>>,
}

/// Represents a view in the semantic model
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct View {
    /// Unique identifier for the view within the semantic model
    pub name: String,
    /// Human-readable description of what this view represents
    #[serde(default)]
    pub description: Option<String>,
    /// Display name for the view (defaults to name if not specified)
    pub label: Option<String>,
    /// Name of the datasource to use for this view
    pub datasource: Option<String>,
    /// Database table reference (required if sql not specified)
    pub table: Option<String>,
    /// Custom SQL query (required if table not specified)
    pub sql: Option<String>,
    /// List of entities that define the core objects in this view
    pub entities: Vec<Entity>,
    /// List of dimensions (attributes) available in this view
    pub dimensions: Vec<Dimension>,
    /// List of measures (aggregations) available in this view
    pub measures: Option<Vec<Measure>>,
}

/// Configuration for topic's retrieval by agents
/// This mirrors RouteRetrievalConfig in oxy::core
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
pub struct TopicRetrievalConfig {
    /// List of prompts that include this topic for retrieval
    #[serde(default)]
    pub include: Vec<String>,
    /// List of prompts that exclude this topic from retrieval
    #[serde(default)]
    pub exclude: Vec<String>,
}

/// Represents a topic in the semantic model
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Topic {
    /// Unique identifier for the topic
    pub name: String,
    /// Human-readable description of the business domain
    #[serde(default)]
    pub description: Option<String>,
    /// List of view names included in this topic
    pub views: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(default)]
    pub base_view: Option<String>,
    /// Optional retrieval configuration for this topic
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(default)]
    pub retrieval: Option<TopicRetrievalConfig>,
    /// Default filters to apply to all queries in this topic
    /// Uses structured filters (field, operator, value) consistent with query filters
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(default)]
    pub default_filters: Option<Vec<TopicFilter>>,
}

/// Scalar filter value (for eq, neq, gt, gte, lt, lte)
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TopicScalarFilter {
    pub value: serde_json::Value,
}

/// Array filter values (for in, not_in)
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TopicArrayFilter {
    pub values: Vec<serde_json::Value>,
}

/// Date range filter values (for in_date_range, not_in_date_range)
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TopicDateRangeFilter {
    pub from: serde_json::Value,
    pub to: serde_json::Value,
}

/// Operators for topic filters - subset of semantic filter operators
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TopicFilterType {
    #[serde(rename = "eq")]
    Eq(TopicScalarFilter),
    #[serde(rename = "neq")]
    Neq(TopicScalarFilter),
    #[serde(rename = "gt")]
    Gt(TopicScalarFilter),
    #[serde(rename = "gte")]
    Gte(TopicScalarFilter),
    #[serde(rename = "lt")]
    Lt(TopicScalarFilter),
    #[serde(rename = "lte")]
    Lte(TopicScalarFilter),
    #[serde(rename = "in")]
    In(TopicArrayFilter),
    #[serde(rename = "not_in")]
    NotIn(TopicArrayFilter),
    #[serde(rename = "in_date_range")]
    InDateRange(TopicDateRangeFilter),
    #[serde(rename = "not_in_date_range")]
    NotInDateRange(TopicDateRangeFilter),
}

/// Filter for topic-level filtering - simpler version of SemanticFilter
/// Uses the same structure as query filters for consistency
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TopicFilter {
    /// Field name to filter on (e.g., "status", "created_at")
    pub field: String,
    /// Filter type with embedded value
    #[serde(flatten)]
    pub filter_type: TopicFilterType,
}

#[cfg(test)]
mod driver_tests {
    use super::*;

    #[test]
    fn driver_deserializes_qualitative() {
        let yaml = r#"
measure: marketing.ad_spend
direction: positive
strength: strong
confidence: high
"#;
        let d: Driver = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(d.measure, "marketing.ad_spend");
        assert_eq!(d.direction, DriverDirection::Positive);
        assert_eq!(d.strength, DriverStrength::Strong);
        assert_eq!(d.confidence, DriverConfidence::High);
    }

    #[test]
    fn driver_defaults_are_unknown_moderate_medium_linear() {
        let d: Driver = serde_yaml::from_str("measure: a.b").unwrap();
        assert_eq!(d.direction, DriverDirection::Unknown);
        assert_eq!(d.strength, DriverStrength::Moderate);
        assert_eq!(d.confidence, DriverConfidence::Medium);
        assert_eq!(d.form, DriverForm::Linear);
    }

    /// Every spelling a `.view.yml` may use for `form:`, and the variant it must
    /// land on. Written out rather than derived, because a derived list would
    /// rename itself alongside the enum and assert nothing.
    const FORM_SPELLINGS: &[(&str, DriverForm)] = &[
        ("linear", DriverForm::Linear),
        ("log-log", DriverForm::LogLog),
        ("log-linear", DriverForm::LogLinear),
        ("linear-log", DriverForm::LinearLog),
        ("quadratic", DriverForm::Quadratic),
        ("cubic", DriverForm::Cubic),
        ("sqrt", DriverForm::Sqrt),
        ("inverse", DriverForm::Inverse),
        ("linear-log-quadratic", DriverForm::LinearLogQuadratic),
    ];

    /// The kebab spelling is a wire contract: it is what a user types in
    /// `.view.yml`, so renaming a variant silently renames the YAML keyword.
    #[test]
    fn every_driver_form_deserializes_from_its_kebab_spelling() {
        for (spelling, expected) in FORM_SPELLINGS {
            let yaml = format!("measure: a.b\ncoefficient: 1.0\nform: {spelling}");
            let d: Driver = serde_yaml::from_str(&yaml)
                .unwrap_or_else(|e| panic!("form: {spelling} failed to parse: {e}"));
            assert_eq!(
                &d.form, expected,
                "form: {spelling} landed on the wrong variant"
            );
        }
    }

    /// The failure this crate's `DriverForm` doc warns about, made into a test.
    ///
    /// This enum is a copy of `oxy_airlayer_compat::schema::models::DriverForm` that exists
    /// only because this crate parses `.view.yml` itself. When airlayer grows a
    /// variant and this copy does not, the engine accepts a file that this crate
    /// refuses — and serde's failure is on the WHOLE document, so one unknown
    /// `form:` takes every view in the file down with it. Round-tripping each
    /// spelling through both enums is what makes that drift a red test here
    /// rather than a parse error in a customer's workspace.
    ///
    /// One-directional, and deliberately so: airlayer's enum derives neither
    /// `JsonSchema` nor `strum`, so its variants cannot be enumerated from here
    /// and "airlayer grew one we lack" cannot be asserted. That direction is the
    /// benign one — the engine accepts a form this crate rejects, which fails
    /// loudly at parse time on the file that uses it. The direction tested here
    /// is the one that fails downstream, far from its cause.
    #[test]
    fn driver_form_mirrors_airlayers() {
        for (spelling, _) in FORM_SPELLINGS {
            let quoted = format!("\"{spelling}\"");
            serde_json::from_str::<oxy_airlayer_compat::schema::models::DriverForm>(&quoted)
                .unwrap_or_else(|e| {
                    panic!(
                        "airlayer does not accept form: {spelling}, which this crate does — the \
                         mirror has drifted and a `.view.yml` this crate parses would be rejected \
                         downstream: {e}"
                    )
                });
        }
    }

    #[test]
    fn measure_carries_drivers() {
        let yaml = r#"
name: total_revenue
type: sum
expr: amount
drivers:
  - measure: marketing.ad_spend
    direction: positive
    strength: strong
"#;
        let m: Measure = serde_yaml::from_str(yaml).unwrap();
        let drivers = m.drivers.expect("drivers parsed");
        assert_eq!(drivers.len(), 1);
        assert_eq!(drivers[0].measure, "marketing.ad_spend");
    }

    /// The JSON Schema is generated from these types, so
    /// a measure type airlayer accepts and this enum
    /// lacks would be rejected by `oxyc validate` — the drift this covers.
    #[test]
    fn measure_types_airlayer_accepts_deserialize() {
        for (yaml_name, expected) in [
            ("count", MeasureType::Count),
            ("sum", MeasureType::Sum),
            ("average", MeasureType::Average),
            ("avg", MeasureType::Average),
            ("min", MeasureType::Min),
            ("max", MeasureType::Max),
            ("count_distinct", MeasureType::CountDistinct),
            ("count_distinct_approx", MeasureType::CountDistinctApprox),
            ("median", MeasureType::Median),
            ("custom", MeasureType::Custom),
            ("number", MeasureType::Number),
        ] {
            let yaml = format!("name: m\ntype: {yaml_name}\nexpr: revenue\n");
            let m: Measure = serde_yaml::from_str(&yaml)
                .unwrap_or_else(|e| panic!("type: {yaml_name} failed to parse: {e}"));
            assert_eq!(m.measure_type, expected, "type: {yaml_name}");
        }
    }

    /// The wire names are a contract with the checked-in builder schemas and
    /// with airlayer's own snake_case names; `avg` is an input-only alias, so
    /// it must never be what we serialize back.
    #[test]
    fn measure_type_wire_names_are_snake_case() {
        for (expected, value) in [
            ("count_distinct_approx", MeasureType::CountDistinctApprox),
            ("number", MeasureType::Number),
            ("average", MeasureType::Average),
        ] {
            assert_eq!(serde_json::to_value(&value).unwrap(), expected);
        }
    }
}
