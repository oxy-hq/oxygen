//! The domains' `SOURCE_TYPE` constants and `agentic-runtime`'s are one string
//! each. A caller that reads run rows without a domain names the runtime's
//! constant; the domain writes its own. If the two ever differed, a
//! notification or a feed filter would silently stop matching the rows.

#[test]
fn the_runtime_source_types_are_the_domains() {
    assert_eq!(
        agentic_runtime::coordinator::AIRWAY_SOURCE_TYPE,
        agentic_airway::SOURCE_TYPE
    );
    assert_eq!(
        agentic_runtime::automation_run::SOURCE_TYPE,
        agentic_automation::SOURCE_TYPE
    );
    assert_eq!(
        agentic_runtime::coordinator::AIRWAY_SOURCE_TYPE,
        crate::AIRWAY_SOURCE_TYPE
    );
    assert_eq!(
        agentic_runtime::automation_run::SOURCE_TYPE,
        crate::WORKFLOW_SOURCE_TYPE
    );
}
