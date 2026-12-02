//! Which apps list a decision, and the levers each owns: the shape a run stores and the
//! custom-app manifests answer with. Shared by the decision surface and the custom-app
//! domain, so it sits here, below both.

use serde::{Deserialize, Serialize};

/// An app that lists a decision, and the levers it owns. Serialized as a run stores it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listing {
    pub app: String,
    /// `parameters` on a run an earlier build queued, from a decision file's `shares:`.
    #[serde(default, alias = "parameters")]
    pub levers: Vec<String>,
}

/// The app among `listing` that owns `lever`, if one does.
pub fn owner_of<'a>(listing: &'a [Listing], lever: &str) -> Option<&'a str> {
    (listing.iter())
        .find(|l| l.levers.iter().any(|p| p == lever))
        .map(|l| l.app.as_str())
}
