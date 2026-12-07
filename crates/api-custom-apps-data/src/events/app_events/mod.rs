//! App events on the platform side of the publish: each event's schema stored
//! as an immutable revision, checked for compatibility and used to validate a
//! payload; who listens to what; the relay that moves published events out
//! of an org's outbox and onto the task queue; and each delivery's attempts.
//! The pure shapes (names, catalogue, envelope) are in
//! `oxy_custom_apps_data::events`; the store and its vocabulary (schema revisions,
//! subscriptions, deliveries, the table cursors, the manifest's declared
//! events) are in `oxy_custom_apps_data::event_store` (custom-apps split B3a).

pub mod api;
pub mod delivery_body;
pub mod directed;
pub mod gate;
/// The functions group's port onto app events, implemented
/// (custom-apps split C5-prep).
pub mod host_port;
pub mod mirror;
pub mod relay;
pub mod retention;
pub(crate) mod stores;
pub mod table_watch;

#[cfg(test)]
mod tests {
    use super::retention;
    use oxy_custom_apps_data::events::MAX_ERROR_CHARS;

    #[test]
    fn the_dead_sync_stores_a_capped_error() {
        assert!(
            retention::DEAD_SQL.contains(&format!(
                "left(COALESCE(r.error_message, d.last_error, \
                 'task ' || q.queue_status), {MAX_ERROR_CHARS})"
            )),
            "{}",
            retention::DEAD_SQL
        );
    }
}
