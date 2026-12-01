//! Connector lookup shared by the FSM solver and the react runtime.
//!
//! Neutral ground: neither runtime owns it, so deleting one leaves the other
//! compiling.

/// Look up a connector by name: exact match first, then case-insensitive.
///
/// THE one place the matching rule lives. It was three independent copies and
/// three exact-only lookups, which is how "a datasource differing only in case
/// is the same datasource" came to be true on the execute path and false on the
/// plan path -- so a `datasource: July_Airhouse` failed at solving before the
/// case-tolerant guard downstream was ever reached.
///
/// Case-insensitive because `airlayer` matches a view's `datasource:` with
/// `eq_ignore_ascii_case`, so a name that resolves for airlayer has to resolve
/// here too. Refusing to reroute is the policy; refusing on letter case alone
/// is a false positive whose error reads as a broken message rather than a
/// name mismatch.
///
/// Returns the REGISTERED key alongside the connector so a caller can report
/// or route by the canonical spelling rather than the caller's.
pub fn lookup_connector<'a>(
    connectors: &'a std::collections::HashMap<
        String,
        std::sync::Arc<dyn agentic_core::connector::DatabaseConnector>,
    >,
    name: &str,
) -> Option<(
    &'a String,
    &'a std::sync::Arc<dyn agentic_core::connector::DatabaseConnector>,
)> {
    if let Some(entry) = connectors.get_key_value(name) {
        return Some(entry);
    }
    connectors
        .iter()
        .find(|(registered, _)| registered.eq_ignore_ascii_case(name))
}
