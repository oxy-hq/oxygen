//! The catalogue of notification kinds: the model, parsing an app's
//! declaration and validating it, all vocabulary in the contracts crate. The
//! live catalogue, tree, handler and Oxygen's own catalogue are the
//! notifications surface's (`oxy-api-notifications`), which also reads an
//! app's live kinds for the staff console's test (`console_test`).

// The model, its parse and its publish check are vocabulary, in the contracts
// crate; kept at their old paths.
pub use oxy_notifications_contracts::catalog::{model, parse, validate};
