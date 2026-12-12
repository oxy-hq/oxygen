//! The automation task: the one definition both the runner (`agentic-automation`)
//! and the schema generator read.
//!
//! Split out of `model.rs` unchanged except where a comment says otherwise.

use super::*;

#[derive(Serialize, Deserialize, Debug, Clone, Validate, JsonSchema)]
#[garde(context(ValidationContext))]
pub struct AgentTask {
    #[garde(length(min = 1))]
    pub prompt: String,
    #[garde(skip)]
    pub agent_ref: String,
    #[serde(default = "default_retry")]
    #[garde(skip)]
    pub retry: usize,

    #[serde(default = "default_consistency_run")]
    #[garde(skip)]
    pub consistency_run: usize,

    #[garde(skip)]
    pub variables: Option<HashMap<String, Value>>,

    /// Custom consistency evaluation prompt for this specific task
    /// Overrides automation-level consistency_prompt if specified
    #[garde(custom(validate_consistency_prompt))]
    pub consistency_prompt: Option<String>,

    /// Model the consistency evaluator uses, resolved from `config.yml`.
    /// Overrides the automation-level `consistency_model`. Not in the generated
    /// schema (it never was); the runner reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    #[garde(skip)]
    pub consistency_model: Option<String>,

    /// Output shaping. Default is [`AgentOutputMode::Answer`]: the analytics agent runs
    /// the full pipeline and answers in prose. `Sql` ends the run once the agent has
    /// produced SQL: paths validated up front (semantic model, verified `.sql`, vendor
    /// engines) skip execution, and LLM-written SQL gets a `LIMIT 0` smoke check; the
    /// answer is the SQL text. Analytics agents only. Not in the generated schema; the
    /// runner reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    #[garde(skip)]
    pub output: Option<AgentOutputConfig>,

    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    #[garde(dive)]
    pub export: Option<TaskExport>,
}

impl AgentTask {
    pub fn new(agent_ref: impl Into<String>, prompt: impl Into<String>) -> Self {
        AgentTask {
            prompt: prompt.into(),
            agent_ref: agent_ref.into(),
            retry: default_retry(),
            consistency_run: default_consistency_run(),
            variables: None,
            consistency_prompt: None,
            consistency_model: None,
            output: None,
            export: None,
        }
    }
}

/// Output shaping for an agent task.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct AgentOutputConfig {
    #[serde(default)]
    pub mode: AgentOutputMode,
}

/// Output mode of an agent task. Automation delegation is incoherent with `Sql`
/// (the SQL is only known after the automation runs) and the runner rejects it.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentOutputMode {
    #[default]
    Answer,
    Sql,
}

/// Deserialize an optional key the runner ignores, tolerating any shape.
///
/// `export:` and `cache:` write into a workspace directory and are refused at compile
/// (`oxy-compile`), but compile never typed them, and a revision compiled before the
/// refusal still holds whatever the author wrote. The runner never read them, so a
/// malformed one must not stop the automation from loading.
pub fn lenient_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let raw = Value::deserialize(deserializer)?;
    Ok(serde_json::from_value::<Option<T>>(raw).unwrap_or(None))
}

impl Hash for AgentTask {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.agent_ref.hash(state);
        self.prompt.hash(state);
        if let Some(ref vars) = self.variables {
            for (key, value) in vars.iter().sorted_by_cached_key(|(key, _)| *key) {
                key.hash(state);
                value.hash(state);
            }
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq, Clone, Debug, Validate, JsonSchema)]
#[garde(context(ValidationContext))]
pub enum ExportFormat {
    #[serde(rename = "sql")]
    SQL,
    #[serde(rename = "csv")]
    CSV,
    #[serde(rename = "json")]
    JSON,
    #[serde(rename = "txt")]
    TXT,
    #[serde(rename = "docx")]
    DOCX,
}

#[derive(Serialize, Deserialize, Debug, Clone, Validate, JsonSchema)]
#[garde(context(ValidationContext))]
pub struct TaskExport {
    #[garde(length(min = 1))]
    pub path: String,
    #[garde(dive)]
    pub format: ExportFormat,
}

#[derive(Serialize, Deserialize, Debug, Clone, Validate, JsonSchema)]
#[garde(context(ValidationContext))]
pub struct TaskCache {
    #[serde(default = "default_cache_enabled")]
    #[garde(skip)]
    pub enabled: bool,
    #[garde(length(min = 1))]
    pub path: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Validate, JsonSchema)]
#[garde(context(ValidationContext))]
pub struct FormatterTask {
    #[garde(length(min = 1))]
    pub template: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    #[garde(dive)]
    pub export: Option<TaskExport>,
}

impl FormatterTask {
    pub fn new(template: impl Into<String>) -> Self {
        FormatterTask {
            template: template.into(),
            export: None,
        }
    }
}

impl Hash for FormatterTask {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.template.hash(state);
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Validate, JsonSchema)]
#[garde(context(ValidationContext))]
pub struct SubAutomationTask {
    #[garde(skip)]
    pub src: PathBuf,
    #[garde(skip)]
    pub variables: Option<HashMap<String, Value>>,
    /// The child automation's tasks, filled in when the run is loaded so the
    /// decider can emit the nested step tree without reading a file. Persisted
    /// with the run state so a resume sees the same tree. Empty when the child is
    /// missing, unparseable, or part of a cycle. Never in a file, so not in the schema.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(skip)]
    #[garde(skip)]
    pub resolved_tasks: Vec<Task>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    #[garde(dive)]
    pub export: Option<TaskExport>,
}

impl SubAutomationTask {
    pub fn new(src: impl Into<PathBuf>) -> Self {
        SubAutomationTask {
            src: src.into(),
            variables: None,
            resolved_tasks: Vec::new(),
            export: None,
        }
    }
}

/// Back-compat alias: the sub-automation task was historically named `WorkflowTask`.
pub type WorkflowTask = SubAutomationTask;

impl Hash for SubAutomationTask {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.src.hash(state);
        if let Some(ref vars) = self.variables {
            for (key, value) in vars.iter().sorted_by_cached_key(|(key, _)| *key) {
                key.hash(state);
                value.hash(state);
            }
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, JsonSchema, Hash)]
#[serde(untagged)]
pub enum LoopValues {
    Template(String),
    Array(Vec<serde_json::Value>),
    /// Anything else: loads, and the step fails with the reason when it runs.
    /// The runner always accepted such a value at load (`values` was untyped
    /// there), so an automation that never reaches the loop still runs.
    #[schemars(skip)]
    Other(serde_json::Value),
}

#[derive(Serialize, Deserialize, Debug, Clone, Validate, JsonSchema)]
#[garde(context(ValidationContext))]
pub struct LoopSequentialTask {
    #[garde(custom(values_are_array_or_template))]
    pub values: LoopValues,
    #[garde(dive)]
    pub tasks: Vec<Task>,
    #[garde(skip)]
    #[serde(default = "default_loop_concurrency")]
    pub concurrency: usize,
}

impl LoopSequentialTask {
    pub fn new(values: LoopValues, tasks: Vec<Task>) -> Self {
        LoopSequentialTask {
            values,
            tasks,
            concurrency: default_loop_concurrency(),
        }
    }
}

impl Hash for LoopSequentialTask {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.values.hash(state);
        for task in &self.tasks {
            task.hash(state);
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Validate, JsonSchema, Hash)]
#[garde(context(ValidationContext))]
pub struct Condition {
    #[garde(length(min = 1))]
    #[serde(rename = "if")]
    pub if_expr: String,
    #[garde(dive)]
    pub tasks: Vec<Task>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Validate, JsonSchema)]
#[garde(context(ValidationContext))]
pub struct ConditionalTask {
    #[garde(length(min = 1))]
    pub conditions: Vec<Condition>,
    // Not dived: an `else` task has never been held to the per-kind rules. A step whose
    // body did not decode is refused all the same, at any depth.
    #[garde(custom(no_undecoded_task))]
    #[serde(default, rename = "else")]
    pub else_tasks: Option<Vec<Task>>,
}

/// `values` is a list or a template, as the typed schema has always said; the runner
/// still loads anything else (see [`LoopValues::Other`]) and fails the step.
fn values_are_array_or_template(values: &LoopValues, _: &ValidationContext) -> garde::Result {
    match values {
        LoopValues::Other(v) => Err(garde::Error::new(format!(
            "loop values must be an array or a template string, got: {v}"
        ))),
        _ => Ok(()),
    }
}

pub(crate) fn first_undecoded(tasks: &[Task]) -> Option<&str> {
    tasks.iter().find_map(|t| match (&t.invalid, &t.task_type) {
        (Some(why), _) => Some(why.as_str()),
        (None, TaskType::LoopSequential(l)) => first_undecoded(&l.tasks),
        (None, TaskType::Conditional(c)) => c
            .conditions
            .iter()
            .find_map(|b| first_undecoded(&b.tasks))
            .or_else(|| c.else_tasks.as_deref().and_then(first_undecoded)),
        _ => None,
    })
}

/// How the typed documents (`Automation`, `AutomationWithRawVariables`) read their `tasks`:
/// every step must decode. A bare [`Task`] loads an I/O step leniently, for the runner and
/// for rows already stored; a typed document is what the validator and the file loaders
/// read, and it has always refused a file with an undecodable body, so it still does and
/// names the stored reason. This is the only way to get a typed `Automation` from text.
pub(crate) fn strict_tasks<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Task>, D::Error> {
    let tasks = Vec::<Task>::deserialize(deserializer)?;
    match first_undecoded(&tasks) {
        Some(why) => Err(serde::de::Error::custom(why)),
        None => Ok(tasks),
    }
}

fn no_undecoded_task(tasks: &Option<Vec<Task>>, _: &ValidationContext) -> garde::Result {
    match tasks.as_deref().and_then(first_undecoded) {
        Some(why) => Err(garde::Error::new(why.to_string())),
        None => Ok(()),
    }
}

impl Hash for ConditionalTask {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        for condition in &self.conditions {
            condition.if_expr.hash(state);
            for task in &condition.tasks {
                task.hash(state);
            }
        }
        if let Some(ref else_tasks) = self.else_tasks {
            for task in else_tasks {
                task.hash(state);
            }
        }
    }
}

/// Run an airway ELT pipeline as an automation step.
///
/// Unlike the other I/O task types this is **not** executed by
/// `step_executor` — it is delegated as a `TaskSpec::Airway`, reusing the
/// existing airway run path (secret resolution, Airhouse credential minting,
/// backfill windowing, run-scoped state). See `StepKind::Airway`.
///
/// A step completes only once the pipeline's end-of-load fold has committed,
/// so a following `execute_sql` step reads a queryable table rather than a
/// half-folded one.
#[derive(Serialize, Deserialize, Debug, Clone, Validate, JsonSchema, Hash)]
#[garde(context(ValidationContext))]
pub struct AirwayTask {
    /// Workspace-relative path to the `.airway.yml` pipeline spec.
    #[garde(length(min = 1))]
    pub pipeline: String,

    /// Explicit subset of the spec's resources (tables) to run. Omitted or
    /// empty runs the whole pipeline.
    #[serde(default)]
    #[garde(skip)]
    pub resources: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Validate, JsonSchema, Hash)]
#[garde(context(ValidationContext))]
#[serde(tag = "type")]
pub enum TaskType {
    #[serde(rename = "agent")]
    Agent(#[garde(dive)] AgentTask),
    #[serde(rename = "execute_sql")]
    ExecuteSQL(#[garde(dive)] ExecuteSQLTask),
    #[serde(rename = "semantic_query")]
    SemanticQuery(#[garde(dive)] SemanticQueryTask),
    #[serde(rename = "omni_query")]
    OmniQuery(#[garde(dive)] OmniQueryTask),
    #[serde(rename = "looker_query")]
    LookerQuery(#[garde(dive)] LookerQueryTask),
    #[serde(rename = "loop_sequential")]
    LoopSequential(#[garde(dive)] LoopSequentialTask),
    #[serde(rename = "formatter")]
    Formatter(#[garde(dive)] FormatterTask),
    // Wire tag stays `workflow` (sub-automation step); variant renamed to Automation term.
    #[serde(rename = "workflow")]
    SubAutomation(#[garde(dive)] SubAutomationTask),
    #[serde(rename = "conditional")]
    Conditional(#[garde(dive)] ConditionalTask),
    #[serde(rename = "http_request")]
    HttpRequest(#[garde(dive)] HttpRequestTask),
    #[serde(rename = "airway")]
    Airway(#[garde(dive)] AirwayTask),
    #[serde(other)]
    Unknown,
}

#[derive(Serialize, Debug, Clone, Validate, JsonSchema)]
#[garde(context(ValidationContext))]
pub struct Task {
    #[schemars(
        description = "Unique name for the task within the workflow. Format: alphanumeric and underscores only, starting with a letter."
    )]
    #[garde(length(min = 1))]
    pub name: String,
    #[serde(flatten)]
    #[garde(dive)]
    #[garde(custom(validate_task))]
    pub task_type: TaskType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(dive)]
    pub cache: Option<TaskCache>,
    /// Why the body of this I/O step did not decode, when it did not. The step is then
    /// [`TaskType::Unknown`], the runner fails it with this message when it runs, and
    /// validation refuses the file. Never in a file, so not in the schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    #[garde(custom(no_decode_error))]
    pub invalid: Option<String>,
}

fn no_decode_error(invalid: &Option<String>, _: &ValidationContext) -> garde::Result {
    match invalid {
        Some(why) => Err(garde::Error::new(why.clone())),
        None => Ok(()),
    }
}

/// What [`Task`] reads: the same keys, with its body held to the typed schema.
#[derive(Deserialize)]
struct TaskWire {
    name: String,
    #[serde(flatten)]
    task_type: TaskType,
    #[serde(default, deserialize_with = "lenient_option")]
    cache: Option<TaskCache>,
    /// Written by [`Task`]'s own serializer for a step whose body did not decode; read back
    /// only for an `Unknown` step, so a stored run keeps the reason.
    #[serde(default)]
    invalid: Option<String>,
}

/// The step kinds whose body the runner has always read leniently (it kept them as
/// untyped JSON and looked fields up when the step ran).
const IO_STEP_KINDS: [&str; 5] = [
    "execute_sql",
    "semantic_query",
    "omni_query",
    "looker_query",
    "http_request",
];

impl<'de> Deserialize<'de> for Task {
    /// Strict for every kind but the five I/O steps. A body of one of those that does not fit
    /// its type loads as an [`TaskType::Unknown`] step carrying the reason, so an
    /// automation that never runs that step still runs, as it did when the runner kept the
    /// body as untyped JSON.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Value::deserialize(deserializer)?;
        let kind = raw.get("type").and_then(Value::as_str).map(str::to_owned);
        let name = raw.get("name").and_then(Value::as_str).map(str::to_owned);
        match serde_json::from_value::<TaskWire>(raw) {
            Ok(wire) => Ok(Task {
                name: wire.name,
                invalid: wire
                    .invalid
                    .filter(|_| matches!(wire.task_type, TaskType::Unknown)),
                task_type: wire.task_type,
                cache: wire.cache,
            }),
            Err(e) => match (kind, name) {
                (Some(kind), Some(name)) if IO_STEP_KINDS.contains(&kind.as_str()) => {
                    Ok(Task::new(name, TaskType::Unknown).invalid(format!("{kind}: {e}")))
                }
                _ => Err(serde::de::Error::custom(e)),
            },
        }
    }
}

impl TaskType {
    /// The `type:` tag the step has in a file, which is also what the frontend keys off
    /// when it renders a step. (`Task::kind` names two of them differently and is not
    /// the tag.)
    pub fn tag(&self) -> &'static str {
        match self {
            TaskType::Agent(_) => "agent",
            TaskType::ExecuteSQL(_) => "execute_sql",
            TaskType::SemanticQuery(_) => "semantic_query",
            TaskType::OmniQuery(_) => "omni_query",
            TaskType::LookerQuery(_) => "looker_query",
            TaskType::LoopSequential(_) => "loop_sequential",
            TaskType::Formatter(_) => "formatter",
            TaskType::SubAutomation(_) => "workflow",
            TaskType::Conditional(_) => "conditional",
            TaskType::HttpRequest(_) => "http_request",
            TaskType::Airway(_) => "airway",
            TaskType::Unknown => "unknown",
        }
    }
}

impl Task {
    pub fn new(name: impl Into<String>, task_type: TaskType) -> Self {
        Task {
            name: name.into(),
            task_type,
            cache: None,
            invalid: None,
        }
    }

    fn invalid(mut self, why: String) -> Self {
        self.invalid = Some(why);
        self
    }

    pub fn kind(&self) -> &str {
        match &self.task_type {
            TaskType::Agent(_) => "agent",
            TaskType::ExecuteSQL(_) => "execute_sql",
            TaskType::SemanticQuery(_) => "semantic_query",
            TaskType::OmniQuery(_) => "omni_query",
            TaskType::LookerQuery(_) => "looker_query",
            TaskType::LoopSequential(_) => "loop",
            TaskType::Formatter(_) => "formatter",
            TaskType::SubAutomation(_) => "sub_workflow",
            TaskType::Conditional(_) => "conditional",
            TaskType::HttpRequest(_) => "http_request",
            TaskType::Airway(_) => "airway",
            TaskType::Unknown => "unknown",
        }
    }
}

impl Hash for Task {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.task_type.hash(state);
    }
}

#[cfg(test)]
mod tests;
