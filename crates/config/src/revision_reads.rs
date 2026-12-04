//! What the Factory's read-only pages read from the served revision: which
//! revision it is ([`ServedRevision`]), its files ([`RevisionFileEntry`],
//! [`RevisionFile`]) and the artifacts the Context Graph draws
//! ([`ContextGraphSources`]).
//!
//! The wire types only. `oxy` reads them from the compiled rows
//! (`config::{served_revision, revision_files, context_graph}`) and hands them
//! out through [`crate::workspace_source::CompiledDefinitions`]; they moved
//! here in domain S7-3b(iii) so api-semantic answers them without naming
//! `oxy`.

use serde::Serialize;
use uuid::Uuid;

/// The served revision's git facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServedRevision {
    pub revision_id: Uuid,
    pub git_sha: String,
    /// The branch the commit was compiled from, when the compile recorded one.
    pub branch: Option<String>,
    /// `main` for the workspace's own compile, otherwise a preview or staging kind.
    pub kind: String,
    /// RFC 3339; absent while the revision is still compiling.
    pub compiled_at: Option<String>,
    pub file_count: i32,
}

/// What a compiled file is. Snake case on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RevisionFileKind {
    Config,
    Agent,
    View,
    Topic,
    Automation,
    Query,
    Migration,
    Pipeline,
    Simulation,
    ContextDocument,
    Monitor,
    Reconcile,
    WorldModel,
}

/// One file in the revision's listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RevisionFileEntry {
    pub path: String,
    pub kind: RevisionFileKind,
}

/// One file with its content as the browser shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RevisionFile {
    pub path: String,
    pub kind: RevisionFileKind,
    /// `yaml`, `sql` or `markdown`: what the viewer highlights it as.
    pub language: &'static str,
    pub content: String,
}

/// One compiled artifact as the graph reads it: its name, its
/// workspace-relative path, and the parsed YAML body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GraphArtifact {
    pub name: String,
    pub path: String,
    pub definition: serde_json::Value,
}

/// Everything the Context Graph builds nodes from, read from one revision.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct ContextGraphSources {
    pub views: Vec<GraphArtifact>,
    pub topics: Vec<GraphArtifact>,
    pub automations: Vec<GraphArtifact>,
    /// Analytics agents (`.agentic.yml`), the only agent kind the compile
    /// walker records.
    pub agents: Vec<GraphArtifact>,
    /// Workspace-relative paths of the verified queries (`.sql`). The graph
    /// draws one only where an automation or an agent references it, so the
    /// SQL text is not sent.
    pub sql_queries: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_snake_case_on_the_wire() {
        let entry = RevisionFileEntry {
            path: ".world-model.yml".into(),
            kind: RevisionFileKind::WorldModel,
        };
        assert_eq!(
            serde_json::to_value(entry).unwrap(),
            serde_json::json!({ "path": ".world-model.yml", "kind": "world_model" })
        );
    }
}
