//! The demo seed's custom-app half (`oxy dev seed`, and the integration-test
//! fixture): the example apps ([`seed_apps`]), their storage figures
//! ([`seed_storage`]), their model calls ([`seed_llm_usage`]) and the demo
//! fixture ([`seed_fixture`]), handed to the seed command through the example-apps seam ([`seed::example_apps`]).
//!
//! Cut out of `oxy-api-custom-apps` in custom-apps split C11c (2026-12-11),
//! where it sat under `admin/`. It mounts no route: `oxy-server` is its only
//! dependent, passes `example_apps::<SeamPublisher>()` to the seed, and
//! implements its ports ([`seed::SeedPublisher`], [`seed::SeedMoves`]) over the
//! publish saga. The integration tests of `oxy-api-custom-apps` reach it
//! through `oxy_server::custom_apps_seed_door`.

pub mod seed;
pub mod seed_apps;
pub mod seed_fixture;
pub mod seed_llm_usage;
pub mod seed_storage;

pub use seed::{FixtureRelease, SeedMoves, SeedPublisher, example_apps};
