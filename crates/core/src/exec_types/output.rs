use std::{path::PathBuf, str::FromStr, sync::Arc};

use minijinja::{
    Value,
    value::{Enumerator, Object, ObjectRepr},
};
use serde::{Deserialize, Serialize};

use crate::types::{LookerQuery, SemanticQuery};
use oxy_config::tool_params::OmniQueryParams;
use oxy_shared::errors::OxyError;

use super::{Document, Prompt, SQL, Table, output_container::Data, table::TableReference};

#[derive(Debug, Serialize, Deserialize, Clone, Hash)]
pub enum Output {
    Bool(bool),
    Text(String),
    SQL(SQL),
    Table(Table),
    Prompt(Prompt),
    Documents(Vec<Document>),
    OmniQuery(OmniQueryParams),
    SemanticQuery(SemanticQuery),
    LookerQuery(LookerQuery),
    /// A streaming reasoning token. Producers (the OpenAI Responses
    /// adapter and equivalents) emit a `Reasoning` event for the start of
    /// a reasoning span, every delta, and the close — letting consumers
    /// open / fill / close a UI affordance without parsing markdown
    /// fences out of `Text`.
    Reasoning {
        id: String,
        delta: String,
        is_done: bool,
    },
    /// A chart artifact emitted by the visualize tool. `chart_src` is the
    /// canonical filename in the workspace charts directory (e.g.
    /// `<uuid>.json`); the persistence layer turns this into a
    /// `Content::Chart` whose `to_markdown` emits `:chart{chart_src=…}`
    /// for stored history. The live stream surfaces it as a structured
    /// `AnswerContent::Chart` event.
    Chart {
        chart_src: String,
    },
}

impl Default for Output {
    fn default() -> Self {
        Output::Text(String::new())
    }
}

impl Output {
    pub fn table(file_path: String) -> Self {
        Output::Table(Table::new(file_path))
    }

    pub fn table_with_reference(
        file_path: String,
        reference: TableReference,
        name: Option<String>,
    ) -> Self {
        Output::Table(Table::with_reference(file_path, reference, name, None))
    }

    pub fn sql(sql: String) -> Self {
        Output::SQL(SQL::new(sql))
    }

    pub fn prompt(prompt: String) -> Self {
        Output::Prompt(Prompt::new(prompt))
    }

    pub fn merge(&self, other: &Self) -> Self {
        match (self, other) {
            (Output::Text(text1), Output::Text(text2)) => Output::Text(format!("{text1}{text2}")),
            _ => other.clone(),
        }
    }

    pub fn replace(&mut self, text: String) {
        match self {
            Output::Text(t) => *t = text,
            Output::SQL(t) => t.0 = text,
            Output::Prompt(t) => t.0 = text,
            Output::Table(t) => t.file_path = text,
            _ => {}
        }
    }

    pub fn to_data(&self, relative_path: &PathBuf, base_path: &PathBuf) -> Result<Data, OxyError> {
        match self {
            Output::Text(text) => Ok(Data::Text(text.to_owned())),
            Output::SQL(sql) => Ok(Data::Text(sql.to_string())),
            Output::Table(table) => Ok(Data::Table(table.to_data(relative_path, base_path)?)),
            Output::Bool(b) => Ok(Data::Bool(*b)),
            Output::Prompt(prompt) => Ok(Data::Text(prompt.to_string())),
            Output::Documents(_) => Ok(Data::None),
            Output::OmniQuery(_) => {
                // this contains the params of omni query, not useful to return as data
                Ok(Data::None)
            }
            Output::SemanticQuery(_) => {
                // this contains the params of semantic query, not useful to return as data
                Ok(Data::None)
            }
            Output::LookerQuery(_) => {
                // this contains the params of looker query, not useful to return as data
                Ok(Data::None)
            }
            Output::Reasoning { .. } => Ok(Data::None),
            Output::Chart { chart_src } => Ok(Data::Text(chart_src.clone())),
        }
    }

    pub fn to_markdown(&self) -> String {
        match self {
            Output::Text(text) => text.clone(),
            Output::SQL(sql) => format!("```{}```", sql.0),
            Output::Table(table) => table.to_markdown(),
            Output::Prompt(prompt) => prompt.to_string(),
            Output::Bool(b) => b.to_string(),
            Output::Documents(docs) => {
                let mut markdown = String::new();
                for doc in docs {
                    markdown.push_str(&format!("{doc}\n"));
                }
                markdown
            }
            Output::OmniQuery(omni_query_params) => {
                serde_json::to_string_pretty(omni_query_params).unwrap_or_default()
            }
            Output::SemanticQuery(semantic_query_params) => {
                serde_json::to_string_pretty(semantic_query_params).unwrap_or_default()
            }
            Output::LookerQuery(looker_query_params) => {
                serde_json::to_string_pretty(looker_query_params).unwrap_or_default()
            }
            // Reasoning is transient — never persisted as part of a stored
            // message body. Skip it in the markdown serialization.
            Output::Reasoning { .. } => String::new(),
            // Stored markdown round-trips charts back to the canonical
            // `:chart{chart_src=…}` directive so existing markdown plugins
            // (web app) keep parsing pre-refactor history correctly.
            Output::Chart { chart_src } => format!(":chart{{chart_src={chart_src}}}"),
        }
    }

    pub fn to_documents(self) -> Vec<Document> {
        match self {
            Output::Documents(docs) => docs.clone(),
            _ => vec![],
        }
    }
}

impl From<SQL> for Output {
    fn from(sql: SQL) -> Self {
        Output::SQL(sql)
    }
}

impl From<Table> for Output {
    fn from(table: Table) -> Self {
        Output::Table(table)
    }
}

impl From<Prompt> for Output {
    fn from(prompt: Prompt) -> Self {
        Output::Prompt(prompt)
    }
}

impl FromStr for Output {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Output::Text(s.to_string()))
    }
}

impl From<bool> for Output {
    fn from(b: bool) -> Self {
        Output::Bool(b)
    }
}

impl std::fmt::Display for Output {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Output::Text(text) => write!(f, "{text}"),
            Output::SQL(sql) => write!(f, "{sql}"),
            Output::Table(table) => write!(f, "{table}"),
            Output::Prompt(prompt) => write!(f, "{prompt}"),
            Output::Bool(b) => write!(f, "{b}"),
            Output::Documents(docs) => {
                for doc in docs {
                    writeln!(f, "{doc}")?;
                }
                Ok(())
            }
            Output::OmniQuery(omni_query_params) => {
                let json =
                    serde_json::to_string_pretty(omni_query_params).map_err(|_| std::fmt::Error)?;
                write!(f, "{json}")
            }
            Output::SemanticQuery(semantic_query_params) => {
                let json = serde_json::to_string_pretty(semantic_query_params)
                    .map_err(|_| std::fmt::Error)?;
                write!(f, "{json}")
            }
            Output::LookerQuery(looker_query_params) => {
                let json = serde_json::to_string_pretty(looker_query_params)
                    .map_err(|_| std::fmt::Error)?;
                write!(f, "{json}")
            }
            Output::Reasoning { delta, .. } => write!(f, "{delta}"),
            // The LLM sees this as the visualize tool's result. It MUST
            // NOT contain the raw `:chart{…}` directive — if it did, the
            // LLM would tend to copy the directive into its prose and the
            // chart would be rendered twice (once via the structured event,
            // once via the legacy markdown plugin parsing the LLM's text).
            // Describe the outcome instead and tell the model to refer to
            // the chart naturally.
            Output::Chart { chart_src } => write!(
                f,
                "Chart `{chart_src}` rendered. Refer to it naturally in your reply — \
                 the chart is displayed automatically; do not insert any markdown directive."
            ),
        }
    }
}

impl Object for Output {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        match self.as_ref() {
            Output::Table(table) => Object::repr(&Arc::new(table.clone())),
            _ => ObjectRepr::Plain,
        }
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        match self.repr() {
            ObjectRepr::Plain => Enumerator::NonEnumerable,
            ObjectRepr::Iterable | ObjectRepr::Map | ObjectRepr::Seq => match self.as_ref() {
                Output::Table(table) => Arc::new(table.clone()).enumerate(),
                _ => Enumerator::Empty,
            },
            _ => Enumerator::Empty,
        }
    }

    fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
        match self.as_ref() {
            Output::Table(table) => Arc::new(table.clone()).get_value(key),
            _ => None,
        }
    }

    fn render(self: &Arc<Self>, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result
    where
        Self: Sized + 'static,
    {
        match self.as_ref() {
            Output::Text(text) => write!(f, "{text}"),
            Output::SQL(sql) => write!(f, "{sql:?}"),
            Output::Table(table) => Arc::new(table.clone()).render(f),
            Output::Prompt(prompt) => write!(f, "{prompt}"),
            Output::Bool(b) => write!(f, "{b}"),
            Output::Documents(docs) => {
                for doc in docs {
                    writeln!(f, "{doc}")?;
                }
                Ok(())
            }
            Output::OmniQuery(omni_query_params) => {
                let json =
                    serde_json::to_string_pretty(omni_query_params).map_err(|_| std::fmt::Error)?;
                write!(f, "{json}")
            }
            Output::SemanticQuery(semantic_query_params) => {
                let json = serde_json::to_string_pretty(semantic_query_params)
                    .map_err(|_| std::fmt::Error)?;
                write!(f, "{json}")
            }
            Output::LookerQuery(looker_query_params) => {
                let json = serde_json::to_string_pretty(looker_query_params)
                    .map_err(|_| std::fmt::Error)?;
                write!(f, "{json}")
            }
            Output::Reasoning { delta, .. } => write!(f, "{delta}"),
            // See `impl Display for Output` above for the rationale on
            // not surfacing the raw `:chart{…}` directive to the LLM.
            Output::Chart { chart_src } => write!(
                f,
                "Chart `{chart_src}` rendered. Refer to it naturally in your reply — \
                 the chart is displayed automatically; do not insert any markdown directive."
            ),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Chunk {
    pub key: Option<String>,
    pub delta: Output,
    pub finished: bool,
}
