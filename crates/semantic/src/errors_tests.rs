//! The messages and variant names match oxy-shared's `SemanticLayerError`
//! (a dev-dependency here, as the oracle), so callers that put `{e}` in a
//! user-facing message or log say exactly what they said before the type moved.

use super::SemanticLayerError as Ours;
use oxy_shared::semantic_error::SemanticLayerError as Shared;

fn pairs(msg: &str) -> [(Ours, Shared); 5] {
    let m = || msg.to_string();
    [
        (
            Ours::ConfigurationError(m()),
            Shared::ConfigurationError(m()),
        ),
        (Ours::IOError(m()), Shared::IOError(m())),
        (Ours::ParsingError(m()), Shared::ParsingError(m())),
        (Ours::ValidationError(m()), Shared::ValidationError(m())),
        (Ours::VariableError(m()), Shared::VariableError(m())),
    ]
}

#[test]
fn display_matches_the_shared_enum() {
    for msg in ["", "bad measure `orders.total`", "naïve: 日本"] {
        for (ours, shared) in pairs(msg) {
            assert_eq!(ours.to_string(), shared.to_string());
        }
    }
}

#[test]
fn debug_matches_the_shared_enum() {
    for (ours, shared) in pairs("x") {
        assert_eq!(format!("{ours:?}"), format!("{shared:?}"));
    }
}
