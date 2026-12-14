//! In-app feedback surveys for custom apps (`insights.surveys` in
//! `oxy-app.json`): the widget the runtime loads ([`script`]) and the route its
//! answers post to ([`ingest`]).
//!
//! A survey is declared by the app, shown by the platform, and answered into
//! the app's usage events as `oxy-survey`, which the console's Feedback page
//! and the Activity tab read. Definitions are validated at publish
//! (`oxy_custom_apps::insights::SurveyDef`); a malformed one is dropped, never
//! a failed publish.

pub mod ingest;
pub mod script;
