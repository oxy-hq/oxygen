//! The read plane's vocabulary the serve surface and the function host share
//! (custom-apps split C7-prep): the org's mode, what the plane says on the
//! wire, and the port the `__oxy/fn-events` listener applies each signal to
//! this process's result cache through.
//!
//! - [`ReadPlaneMode`]: the org's mode, a variant of the `fn_read_plane` flag.
//!   Reading the flag is the caller's (`oxy-feature-flags` is a sibling of this
//!   crate); [`ReadPlaneMode::from_variant`] maps what it read.
//! - [`wire`]: the headers and events the browser sees.
//! - [`ReadPlaneCache`]: the listener's door into this process's result cache,
//!   which the function host owns (`custom_apps_functions::read_plane`).
//!
//! The relations, read sets and invalidations themselves are the kernel's,
//! `oxy_shared::read_plane`.

use oxy_shared::read_plane::Invalidation;

pub mod class;
pub mod recorder;
pub mod wire;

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
}

/// This process's read-plane result cache, as the `LISTEN oxy_fn_read_plane`
/// listener drives it (rule 13 of
/// `internal-docs/custom-app-function-read-plane.md`): every invalidation any
/// process sends is applied, and the cache serves only while the listener is
/// attached. The one implementation is the function host's
/// (`custom_apps_functions::read_plane::ProcessReadPlaneCache`), handed to the
/// listener by `oxy-server` at boot.
pub trait ReadPlaneCache: Send + Sync {
    /// Drop every entry `invalidation` reaches.
    fn apply(&self, invalidation: &Invalidation);
    /// Drop every entry: anything may be stale.
    fn reset(&self);
    /// Whether the listener is attached, so the cache may serve.
    fn set_listener_attached(&self, attached: bool);
}
