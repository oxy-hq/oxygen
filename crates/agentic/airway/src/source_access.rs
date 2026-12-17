//! What one run's source may reach, as one argument to
//! [`crate::build_source_connector`], so no caller can build a connector that
//! reads without deciding both halves.

use uuid::Uuid;

use crate::ambient_read::AmbientReadScope;
use crate::egress::EgressScope;

/// The two admissions a source passes before it is built. [`Default`] is the
/// strictest: no ambient path, and only the public internet.
#[derive(Debug, Clone, Default)]
pub struct SourceAccess {
    /// Paths the source may read with the server's own credentials.
    pub reads: AmbientReadScope,
    /// Hosts the source may make the server connect to.
    pub egress: EgressScope,
}

impl SourceAccess {
    /// A run in `workspace_id` on this server: its upload zone and the
    /// operator's installed prefixes and allowed hosts.
    pub fn for_workspace(workspace_id: Uuid) -> Self {
        Self {
            reads: AmbientReadScope::for_workspace(workspace_id),
            egress: EgressScope::for_server(),
        }
    }
}
