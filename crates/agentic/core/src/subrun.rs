//! What the domains share about a "subrun", an execution one domain hands to
//! another (an automation, a verified SQL file).
//!
//! - [`SubrunStep`]: the step descriptor carried by the `subrun_started`
//!   event, so a UI can draw the whole DAG before any step reports.
//! - [`OxyCommentBlock`] / [`parse_oxy_comment_block`]: the leading
//!   `/* oxy: ... */` block of a SQL file.

use serde::{Deserialize, Serialize};

// ── Step-info event payload ────────────────────────────────────────────────

/// Describes a single top-level step in a subrun definition.
///
/// Emitted in the `subrun_started` event payload so the frontend can
/// render the full DAG with idle steps before any per-step events arrive.
///
/// Container steps (`loop_sequential`, `workflow`) carry their child
/// steps in [`inner_tasks`](Self::inner_tasks) recursively, so a single
/// `subrun_started` event ships the full nested DAG. The frontend uses
/// `inner_tasks` to drive per-task-type rendering inside loop
/// iterations and sub-automation expansions instead of dumping raw JSON.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubrunStep {
    /// Human-readable step name from the subrun definition.
    pub name: String,
    /// Step type string (e.g. `"execute_sql"`, `"loop_sequential"`).
    pub task_type: String,
    /// Child steps for container task types.
    ///
    /// - `loop_sequential` — the loop body's task definitions.
    /// - `workflow` — the referenced child automation's tasks (recursive).
    /// - all others — empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inner_tasks: Vec<SubrunStep>,
}

// ── Oxy comment block parser ───────────────────────────────────────────────

/// Parsed contents of the leading `/* oxy: ... */` block in a SQL file.
///
/// Both fields are optional; missing or empty values become `None`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct OxyCommentBlock {
    /// Human-readable description of what the file answers.
    pub description: Option<String>,
    /// Logical connector name to execute the SQL against, overriding the
    /// agent's default connector.
    pub database: Option<String>,
}

/// Parse the leading `/* oxy: ... */` comment block of a SQL file.
///
/// Recognises:
///
/// ```sql
/// /*
///   oxy:
///     description: "Monthly revenue by region"
///     database: my_db
/// */
/// ```
///
/// Returns `None` when the file has no leading comment block, or when the
/// block doesn't contain an `oxy:` key. The returned [`OxyCommentBlock`]
/// only carries fields that are present and non-empty.
pub fn parse_oxy_comment_block(content: &str) -> Option<OxyCommentBlock> {
    let start = content.find("/*")?;
    // Searched after the opener, so `/*/` is not read as an empty block.
    let end_offset = content[start + 2..].find("*/")?;
    let comment = &content[start + 2..start + 2 + end_offset];

    #[derive(Deserialize)]
    struct OxyInner {
        description: Option<String>,
        database: Option<String>,
    }
    #[derive(Deserialize)]
    struct OxyComment {
        oxy: Option<OxyInner>,
    }
    let inner = serde_yaml::from_str::<OxyComment>(comment).ok()?.oxy?;
    let block = OxyCommentBlock {
        description: inner.description.filter(|s| !s.is_empty()),
        database: inner.database.filter(|s| !s.is_empty()),
    };
    if block == OxyCommentBlock::default() {
        None
    } else {
        Some(block)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_block() {
        let sql =
            "/*\n  oxy:\n    description: \"Monthly revenue\"\n    database: my_db\n*/\nSELECT 1;";
        let block = parse_oxy_comment_block(sql).unwrap();
        assert_eq!(block.description.as_deref(), Some("Monthly revenue"));
        assert_eq!(block.database.as_deref(), Some("my_db"));
    }

    #[test]
    fn returns_none_without_block() {
        assert!(parse_oxy_comment_block("SELECT 1;").is_none());
    }

    #[test]
    fn returns_none_when_block_has_no_oxy_key() {
        let sql = "/* not an oxy block */ SELECT 1;";
        assert!(parse_oxy_comment_block(sql).is_none());
    }

    #[test]
    fn an_opener_that_touches_a_closer_is_not_a_block() {
        // Once a panic: the closer was searched from the opener's own `/`.
        assert!(parse_oxy_comment_block("/*/ SELECT 1").is_none());
    }

    #[test]
    fn empty_string_fields_treated_as_none() {
        let sql = "/*\n  oxy:\n    description: \"\"\n    database: \"\"\n*/\nSELECT 1;";
        assert!(parse_oxy_comment_block(sql).is_none());
    }
}
