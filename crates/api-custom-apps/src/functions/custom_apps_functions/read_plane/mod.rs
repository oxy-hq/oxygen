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
//! - [`ProcessReadPlaneCache`]: this cache behind the `ReadPlaneCache` port the
//!   serve surface's listener drives it through. The org's mode and the wire
//!   contract are `oxy_custom_apps_runtime::read_plane`'s (custom-apps split
//!   C7-prep).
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

use oxy_custom_apps_runtime::read_plane::ReadPlaneCache;
use oxy_shared::read_plane::Invalidation;

pub use cache::MAX_BODY_BYTES;
pub use class::{ORG_READ_TTL_SECS, ReadClass, fetch_read_class, read_class};
pub use key::{FnCacheEntry, FnCacheKey, body_digest};
pub use local::{
    Flight, LeadGuard, apply, begin, build_settled, hit, lead, peek, put, put_etag, reset,
    serving_allowed, set_listener_attached, storable,
};

/// This process's result cache as the `__oxy/fn-events` listener drives it
/// (`oxy_custom_apps_runtime::read_plane::ReadPlaneCache`, custom-apps split
/// C7-prep): the port's one implementation, over [`local`]'s process cache.
/// `oxy-server` hands it to the serve surface's listener at boot.
pub struct ProcessReadPlaneCache;

impl ReadPlaneCache for ProcessReadPlaneCache {
    fn apply(&self, invalidation: &Invalidation) {
        apply(invalidation);
    }

    fn reset(&self) {
        reset();
    }

    fn set_listener_attached(&self, attached: bool) {
        set_listener_attached(attached);
    }
}

#[cfg(test)]
mod tests {
    use oxy_custom_apps_runtime::read_plane::ReadPlaneMode;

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
