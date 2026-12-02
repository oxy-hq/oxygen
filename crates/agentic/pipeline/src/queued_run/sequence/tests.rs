//! The event a settled attempt writes is one the analytics stream processor
//! ends a stream on. Here rather than beside `Settled` in `agentic-runtime`:
//! it reads the pipeline's event registry. The rest of `Settled`'s tests moved
//! with it (depth agentic-4, B0).

use agentic_runtime::queued_run::Settled;

/// The bundle reads the run's event log through the analytics stream
/// processor and closes its stream on `error` (`oxy-api-custom-apps`' `agent_run_stream`). The
/// event a failed attempt writes has to be one that processor recognises, or a
/// queued run that fails before its pipeline runs leaves the stream open.
#[test]
fn the_failure_event_is_one_the_bundles_stream_ends_on() {
    let settled = Settled::failed("the agent was interrupted".to_string());
    let (event_type, payload) = settled.event.expect("a failure is on the log");

    let ui = crate::build_event_registry()
        .stream_processor("analytics")
        .process(&event_type, &payload);

    assert_eq!(ui.len(), 1, "{ui:?}");
    assert_eq!(ui[0].0, "error");
    assert_eq!(ui[0].1["message"], "the agent was interrupted");
}
