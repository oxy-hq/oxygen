//! One entry of a run's event log as the coordinator's run tree returns it
//! (`GET …/analytics/coordinator/runs/{id}/tree`, `TaskTreeNode::event_log`).

use serde::Serialize;

use agentic_runtime::crud::TimedEventRow;

#[derive(Serialize)]
pub struct RunEventEntry {
    pub seq: i64,
    pub event_type: String,
    pub payload: serde_json::Value,
    /// When the event was written (RFC 3339): the run page places phases on the wall
    /// clock with it (an ELT run's extract, normalize and load durations).
    pub created_at: String,
}

pub(crate) fn event_entry(e: TimedEventRow) -> RunEventEntry {
    RunEventEntry {
        seq: e.seq,
        event_type: e.event_type,
        payload: e.payload,
        created_at: e.created_at.to_rfc3339(),
    }
}

#[cfg(test)]
mod tests {
    use super::event_entry;
    use agentic_runtime::crud::TimedEventRow;

    #[test]
    fn a_run_event_carries_the_time_it_was_written() {
        let written =
            chrono::DateTime::parse_from_rfc3339("2026-11-29T13:30:04.500+00:00").unwrap();
        let entry = event_entry(TimedEventRow {
            seq: 4,
            event_type: "extract_completed".into(),
            payload: serde_json::json!({ "table": "orders" }),
            attempt: 0,
            created_at: written,
        });
        let json = serde_json::to_value(&entry).unwrap();
        assert_eq!(json["seq"], 4);
        assert_eq!(json["created_at"], "2026-11-29T13:30:04.500+00:00");
    }
}
