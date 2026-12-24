//! [`ConfigError`] — errors returned while loading a config and building a run.

/// Errors returned while loading a config and building a run.
#[derive(Debug)]
pub enum ConfigError {
    /// The YAML file could not be read.
    Io(std::io::Error),
    /// The YAML could not be parsed.
    Yaml(serde_yaml::Error),
    Glob(glob::PatternError),
    /// No databases were configured.
    NoDatabases,
    /// Semantic files could not be loaded.
    SemanticError(Box<dyn std::error::Error + Send + Sync>),
    /// The brief one-shot path was selected but no `LlmClient` could be
    /// resolved — neither `llm.api_key` + `llm.model` on the agent YAML
    /// nor a project-resolved model from `config.yml`.
    MissingLlmConfig,
    /// The `timezone:` value is not a valid IANA timezone name.
    InvalidTimezone(String),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::Io(e) => write!(f, "IO error: {e}"),
            ConfigError::Yaml(e) => write!(f, "YAML parse error: {e}"),
            ConfigError::Glob(e) => write!(f, "glob pattern error: {e}"),
            ConfigError::NoDatabases => write!(f, "no databases configured"),
            ConfigError::SemanticError(e) => write!(f, "semantic catalog error: {e}"),
            ConfigError::MissingLlmConfig => write!(
                f,
                "no LLM model resolvable for the brief agent path — set `llm.ref:` in the \
                 agent YAML or define a default model in config.yml"
            ),
            ConfigError::InvalidTimezone(tz) => write!(
                f,
                "invalid timezone '{tz}': expected an IANA timezone name such as \
                 'America/Los_Angeles' or 'UTC'"
            ),
        }
    }
}

impl std::error::Error for ConfigError {}

impl From<std::io::Error> for ConfigError {
    fn from(e: std::io::Error) -> Self {
        ConfigError::Io(e)
    }
}

impl From<serde_yaml::Error> for ConfigError {
    fn from(e: serde_yaml::Error) -> Self {
        ConfigError::Yaml(e)
    }
}

impl From<glob::PatternError> for ConfigError {
    fn from(e: glob::PatternError) -> Self {
        ConfigError::Glob(e)
    }
}
