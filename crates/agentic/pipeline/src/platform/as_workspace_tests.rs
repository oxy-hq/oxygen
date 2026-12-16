//! `PlatformAsWorkspace` forwards every workspace piece method to the handle.
//!
//! The pieces keep defaults for most methods, so a forwarder missing here
//! would still compile, and the handle's override would be silently replaced
//! by the piece's default the moment it is seen as a `WorkspaceContext`: a
//! held request's `review_http` would stop holding. The source check makes that
//! a test failure; the behaviour check proves a few overrides arrive.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use agentic_automation::WorkspaceContext;
use agentic_connector::{ConnectorConfig, DatabaseConnector, StringLiteral};
use agentic_llm::ResolvedModelInfo;
use agentic_runtime::step_review::HttpReview;
use agentic_runtime::workspace_host::{IntegrationConfig, WorkspaceReadError};

use super::{PlatformAsWorkspace, workspace_of};
use crate::platform::{
    ConnectorProvider, PlatformContext, ProjectContext, SemanticWorkspace, WorkspaceHost,
};

const SRC: &str = include_str!("as_workspace.rs");

/// Each piece: its trait's source, the line that opens it, and its name.
const PIECES: [(&str, &str); 3] = [
    (
        include_str!("../../../core/src/connector/provider.rs"),
        "ConnectorProvider",
    ),
    (
        include_str!("../../../../infrastructure/semantic/src/workspace_semantic/workspace.rs"),
        "SemanticWorkspace",
    ),
    (
        include_str!("../../../core/src/workspace_host.rs"),
        "WorkspaceHost",
    ),
];

/// The text inside the braces after the first line holding `marker`, `//`
/// lines dropped first.
fn block(src: &str, marker: &str) -> Option<String> {
    let code: Vec<&str> = src
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect();
    let at = code.iter().position(|l| l.contains(marker))?;
    let rest = code[at..].join("\n");
    let open = rest.find('{')?;
    let mut depth = 0usize;
    for (i, c) in rest[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(rest[open + 1..open + i].to_string());
                }
            }
            _ => {}
        }
    }
    None
}

/// Each `fn name` in `block`, with the text up to the next `fn `.
fn methods(block: &str) -> Vec<(String, String)> {
    block
        .split("fn ")
        .skip(1)
        .filter_map(|rest| {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            (!name.is_empty()).then(|| (name, rest.to_string()))
        })
        .collect()
}

/// What is wrong with `src`'s forwarding impls, empty when nothing is.
fn forwarding_gaps(src: &str) -> Vec<String> {
    let mut gaps = Vec::new();
    for (trait_src, piece) in PIECES {
        let Some(whole) = block(trait_src, &format!("pub trait {piece}")) else {
            gaps.push(format!("`pub trait {piece}` not found"));
            continue;
        };
        let Some(forwarding) = block(src, &format!("{piece} for PlatformAsWorkspace")) else {
            gaps.push(format!("`impl {piece} for PlatformAsWorkspace` not found"));
            continue;
        };
        let wanted: BTreeSet<String> = methods(&whole).into_iter().map(|(n, _)| n).collect();
        let stated = methods(&forwarding);
        let names: BTreeSet<String> = stated.iter().map(|(n, _)| n.clone()).collect();
        for missing in wanted.difference(&names) {
            gaps.push(format!("{piece}::{missing} is not forwarded"));
        }
        for (name, body) in &stated {
            if !body.contains(&format!("{piece}::{name}(&*self.0")) {
                gaps.push(format!("{piece}::{name} does not call the handle's"));
            }
        }
    }
    gaps
}

#[test]
fn every_piece_method_is_forwarded() {
    // A floor, so a scan that breaks fails rather than passing on nothing.
    let total: usize = PIECES
        .iter()
        .map(|(s, p)| methods(&block(s, &format!("pub trait {p}")).unwrap_or_default()).len())
        .sum();
    assert!(total >= 24, "piece scan found too few methods: {total}");
    let gaps = forwarding_gaps(SRC);
    assert!(gaps.is_empty(), "PlatformAsWorkspace: {gaps:#?}");
}

/// The check can fail: restate a default in place of a forwarder.
#[test]
fn a_restated_forwarder_is_caught() {
    let restated = SRC.replace(
        "        WorkspaceHost::review_http(&*self.0, method, url).await\n",
        "        HttpReview::Proceed\n",
    );
    assert_ne!(restated, SRC, "the forwarder this test rewrites has moved");
    assert!(
        forwarding_gaps(&restated)
            .iter()
            .any(|g| g.contains("WorkspaceHost::review_http does not call")),
        "{:?}",
        forwarding_gaps(&restated)
    );
}

/// A handle that overrides defaulted methods of each piece.
struct Overriding;

#[async_trait::async_trait]
impl ProjectContext for Overriding {
    async fn resolve_connector(&self, _db_name: &str) -> Option<ConnectorConfig> {
        None
    }

    async fn resolve_model(
        &self,
        _model_ref: Option<&str>,
        _has_explicit_model: bool,
    ) -> Option<ResolvedModelInfo> {
        None
    }

    async fn resolve_secret(&self, _var_name: &str) -> Option<String> {
        None
    }
}

#[async_trait::async_trait]
impl ConnectorProvider for Overriding {
    async fn get_connector(&self, name: &str) -> Result<Arc<dyn DatabaseConnector>, String> {
        Err(format!("no connector {name}"))
    }

    fn string_literal(&self, _database: &str) -> Option<StringLiteral> {
        Some(StringLiteral::Standard)
    }
}

impl SemanticWorkspace for Overriding {
    /// No rollup tier: a test host runs no rebuild worker.
    fn rollup_manifests(
        &self,
    ) -> Option<std::sync::Arc<dyn oxy_airlayer_compat::query::RollupManifests>> {
        None
    }

    fn database_configs(&self) -> Vec<oxy_airlayer_compat::DatabaseConfig> {
        vec![]
    }

    fn preagg_renewal_threshold_secs(&self) -> u64 {
        7
    }
}

#[async_trait::async_trait]
impl WorkspaceHost for Overriding {
    fn workspace_path(&self) -> Option<&Path> {
        None
    }

    async fn get_integration(&self, name: &str) -> Result<IntegrationConfig, String> {
        Err(format!("no integration {name}"))
    }

    async fn review_http(&self, _method: &str, _url: &str) -> HttpReview {
        HttpReview::Hold {
            reason: "held".into(),
        }
    }

    async fn list_automation_files(&self) -> Result<Vec<PathBuf>, String> {
        Ok(vec![PathBuf::from("a.automation.yml")])
    }

    async fn resolve_automation_yaml(
        &self,
        automation_ref: &str,
    ) -> Result<String, WorkspaceReadError> {
        Ok(automation_ref.to_string())
    }

    fn compiled_revision(&self) -> Option<uuid::Uuid> {
        Some(uuid::Uuid::from_u128(1))
    }

    fn egress_tenant(&self) -> Option<uuid::Uuid> {
        Some(uuid::Uuid::from_u128(2))
    }
}

async fn assert_overrides_arrive(workspace: &dyn WorkspaceContext) {
    assert!(matches!(
        workspace.string_literal("db"),
        Some(StringLiteral::Standard)
    ));
    assert_eq!(workspace.preagg_renewal_threshold_secs(), 7);
    assert!(matches!(
        workspace.review_http("GET", "https://x").await,
        HttpReview::Hold { .. }
    ));
    assert_eq!(
        workspace.compiled_revision(),
        Some(uuid::Uuid::from_u128(1))
    );
    // The `http_request` step's breaker key: lost, a workspace's dead host
    // would pause it for every other workspace calling that host.
    assert_eq!(workspace.egress_tenant(), Some(uuid::Uuid::from_u128(2)));
    assert_eq!(
        workspace.resolve_automation_yaml("r").await.expect("yaml"),
        "r"
    );
}

/// Owned and borrowed, the handle's overrides are what a `WorkspaceContext`
/// sees, not the pieces' defaults.
#[tokio::test]
async fn the_handles_overrides_arrive_through_the_view() {
    let platform: Arc<dyn PlatformContext> = Arc::new(Overriding);
    assert_overrides_arrive(workspace_of(&platform).as_ref()).await;
    assert_overrides_arrive(&PlatformAsWorkspace(&*platform)).await;
}
