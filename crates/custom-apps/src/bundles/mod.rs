//! A published build's bytes: where its files live (`build_store`), the byte
//! cache in front of them, their build-time brotli copies, the manifest the
//! service worker reads, and how a long-open tab picks up a new build. The
//! future bundles crate (CA1).
//!
//! Grouped here as a pure move (CA0): `lib.rs` re-exports every module at the
//! crate root, so `oxy_custom_apps::<module>` paths are unchanged.

pub mod asset_manifest;
pub mod build_store;
pub mod bundle_cache;
pub mod precompress;
pub mod updates;
