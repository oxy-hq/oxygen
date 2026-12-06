//! The Oxy Function read plane: a `readOnly` function's result, cached per
//! caller until a relation it read is written
//! (`internal-docs/custom-app-function-read-plane.md`).
//!
//! - [`read_class`]: what each host op is to a read-only function.
//! - [`FnCacheKey`] and [`FnCacheEntry`]: a stored result and its key.
//! - [`begin`], [`put`], [`apply`], [`reset`]: this process's cache (`local`,
//!   over `cache` and `flight`), which answers only while the fan-out's
//!   listener is attached ([`set_listener_attached`]).
//! - `route`: the lookup at the route door (H3); [`viewer_facts`]: who is
//!   asking, resolved once per run (H4); [`etag`]: what an answer says about
//!   its bytes; `observe`: observe mode's verdict.
//! - [`wire`]: the headers and events the browser sees.
//! - [`ReadPlaneMode`]: the org's mode, from the `fn_read_plane` flag.
//!
//! The vocabulary the host, the cache and the fan-out share (relations, read
//! sets, invalidations) is the kernel's, `oxy_shared::read_plane`; the tag a
//! browser sees for a relation is `oxy_custom_apps_data::read_plane_tag`.
//!
//! Compiled with or without the V8 feature: nothing here runs an isolate.

mod cache;
mod class;
pub mod etag;
mod flight;
mod key;
pub mod lake_sweep;
mod local;
mod observe;
pub(super) mod route;
mod settle;
pub mod viewer_facts;
pub mod wire;

pub use cache::MAX_BODY_BYTES;
pub use class::{ORG_READ_TTL_SECS, ReadClass, fetch_read_class, read_class};
pub use key::{FnCacheEntry, FnCacheKey, body_digest};
pub use local::{
    Flight, LeadGuard, apply, begin, build_settled, hit, lead, peek, put, put_etag, reset,
    serving_allowed, set_listener_attached, storable,
};

/// What the org's `fn_read_plane` flag says to do with a `reactive`
/// function's route call. A function that is not `reactive` is never looked
/// up, whatever the mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadPlaneMode {
    /// Never look a result up.
    Off,
    /// Look it up and compare it with a fresh run, which always answers.
    Observe,
    /// Answer from the cache.
    Serve,
}

impl ReadPlaneMode {
    /// Every mode, in the flag's variant order.
    pub const ALL: [ReadPlaneMode; 3] = [Self::Off, Self::Observe, Self::Serve];

    /// The flag variant, and the `mode` label of the read plane's metrics.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Observe => "observe",
            Self::Serve => "serve",
        }
    }

    /// The mode a flag variant names; any other variant is [`Self::Off`].
    pub fn from_variant(variant: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|m| m.code() == variant)
            .unwrap_or(Self::Off)
    }

    /// The mode the `fn_read_plane` flag serves `org_id`, from this
    /// process's flag cache.
    pub fn of_org(org_id: uuid::Uuid) -> Self {
        Self::from_variant(oxy_feature_flags::variant(
            oxy_feature_flags::FN_READ_PLANE,
            &oxy_feature_flags::FlagContext::org(org_id),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The modes are the flag's variants, in its order, and an unknown
    /// variant never caches.
    #[test]
    fn the_modes_are_the_flag_variants() {
        let def = oxy_feature_flags::registry::get(oxy_feature_flags::FN_READ_PLANE)
            .expect("fn_read_plane is declared");
        let codes: Vec<_> = ReadPlaneMode::ALL.iter().map(|m| m.code()).collect();
        assert_eq!(def.variants, codes.as_slice());
        for mode in ReadPlaneMode::ALL {
            assert_eq!(ReadPlaneMode::from_variant(mode.code()), mode);
        }
        assert_eq!(ReadPlaneMode::from_variant("on"), ReadPlaneMode::Off);
        assert_eq!(ReadPlaneMode::from_variant(""), ReadPlaneMode::Off);
    }
}
