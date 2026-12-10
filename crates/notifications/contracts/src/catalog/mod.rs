//! The catalogue of notification kinds: the model, parsing an app's
//! declaration and validating it. The port another surface reads an app's
//! live kinds through is the domain core's (`oxy_notifications::catalog::live_kinds`).

pub mod model;
pub mod parse;
pub mod validate;
