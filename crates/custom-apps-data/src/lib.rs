//! Custom apps' data vocabulary: app events and the OLTP change stream, the
//! pieces that need no web framework, no relay and no org store connection.
//! Cut out of `oxy-custom-apps` in custom-apps split C2, a sibling of it at the
//! same tier: it names nothing of `oxy-custom-apps`, and `oxy-custom-apps`
//! names nothing of it. The surfaces (`oxy-api-custom-apps*`) and `oxy-server`
//! name both.
//!
//! - [`events`]: app events: the deterministic event id, the `OxyEvent`
//!   envelope, the manifest's `events` catalogue and `on` / `events.publish`
//!   keys, table watches, the relay's marks and the provenance MACs.
//! - [`event_store`]: the events' platform-database store: schema revisions,
//!   subscriptions, deliveries, envelopes, table cursors, a teardown's share.
//!   The subscription reconcile resolves no build itself: the surface resolves
//!   the build an environment serves under the reconcile's lock
//!   ([`event_store::subscriptions::SubscriptionsLock`]) and hands it in.
//! - [`oltp_changes`]: the OLTP change stream's provenance and the relay's
//!   marks and lease. What a promote did to the capture
//!   (`app_migrations::oltp_install`) stays in `oxy-custom-apps`.
//! - [`ports`]: what the staff console and the functions host ask of app
//!   events and the change stream across the surfaces' crate line, each
//!   implemented once in the surface beside the code it wraps (custom-apps
//!   split C5-prep).
//! - [`read_plane_tag`]: the function read plane's dependency tag, the MAC a
//!   browser sees for a relation a cached function result read.
//! - [`sandbox_lock`]: the advisory-lock key of one sandbox's background work,
//!   which the subscription reconcile's lock shares.

pub mod event_store;
pub mod events;
pub mod oltp_changes;
pub mod ports;
pub mod read_plane_tag;
pub mod sandbox_lock;
