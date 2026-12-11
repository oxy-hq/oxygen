//! Whether a caller may see what is computed over every entity of a run (R35): its
//! aggregates and its ranking (ruling B15). The poll and the detail route ask the same
//! question the same way (review I1).

use entity::decision_runs;

use super::{EntityPlaces, EntityScope, NOTE_AGGREGATES_HIDDEN, NOTE_AGGREGATES_UNCONFIRMED};

/// What a caller of `scope` may see of a run's cross-entity facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    /// Every entity of the run is inside the caller's reach: everything is shown.
    Shown,
    /// The run covers an entity outside it (or its entities are not bound): withheld.
    Hidden,
    /// The run's entities could not be listed to tell: withheld.
    Unconfirmed,
}

impl Coverage {
    /// The note a withheld answer carries; `None` when nothing is withheld.
    pub fn note(self) -> Option<&'static str> {
        match self {
            Self::Shown => None,
            Self::Hidden => Some(NOTE_AGGREGATES_HIDDEN),
            Self::Unconfirmed => Some(NOTE_AGGREGATES_UNCONFIRMED),
        }
    }
}

/// [`Coverage`] of `run` for a caller of `scope`. The run's entities are listed only for a
/// caller narrowed to some places; a failed listing is [`Coverage::Unconfirmed`].
pub async fn coverage(
    run: &decision_runs::Model,
    scope: &EntityScope,
    places: &dyn EntityPlaces,
) -> Coverage {
    let entities = match scope {
        EntityScope::All => return Coverage::Shown,
        EntityScope::Within(keys) if !keys.is_empty() => match places.entities_of(run).await {
            Ok(entities) => entities,
            Err(why) => {
                tracing::warn!(run_id = %run.run_id, error = %why,
                    "decision reach: listing the run's entities failed; aggregates withheld");
                return Coverage::Unconfirmed;
            }
        },
        _ => Vec::new(),
    };
    match super::covers(scope, &entities) {
        true => Coverage::Shown,
        false => Coverage::Hidden,
    }
}
