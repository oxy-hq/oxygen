//! Session replay for custom apps: the platform recorder's ingest and the
//! admin reads that play it back.
//!
//! An app turns recording on with `insights.replay` in `oxy-app.json`
//! (`oxy_custom_apps::insights`). The injected runtime then loads the recorder
//! from `__oxy/replay.js` ([`crate::client`]), which posts chunks to
//! `__oxy/replay` ([`ingest`]). Chunk bytes go to the asset bucket under a
//! platform prefix (`oxy_custom_apps::storage::replays`); one index row per
//! chunk goes to ClickHouse (`custom_app_replay_chunks`, 30 days). The App
//! Console reads them back through [`read`], behind the app-admin gate.
//!
//! Design and operating notes: `internal-docs/custom-app-insights.md`.

pub(crate) mod environment;
pub mod facets;
pub(crate) mod forget;
pub mod forget_executor;
pub mod forget_task;
pub mod forms;
pub mod heatmap;
pub mod ingest;
pub(crate) mod marks;
mod people;
pub(crate) mod playback;
pub mod points;
pub mod read;
pub mod score;
pub mod screens;
pub mod script;
pub mod summary;
