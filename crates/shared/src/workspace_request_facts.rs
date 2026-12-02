//! Facts the workspace middleware leaves on a request for the handlers behind
//! it, keyed by types private to this module.
//!
//! The middleware (`oxy_workspace_runtime::request::workspace_context`) is the
//! writer; the extractors in `oxy-workspace-request` are the readers. They sit
//! in tiers that may not name each other (domain S3), so the extension key
//! lives here, in the kernel both reach. The key type is private: the only way
//! to write a fact is [`insert_global_override`] and the only way to read it is
//! [`global_override`], so a writer and a reader cannot disagree on the key.
//! That matters because an absent fact reads as "not an override", which would
//! let a staff override pass as a real membership if the two ever drifted.

/// Whether the caller's workspace role came from the global-operator override.
#[derive(Clone, Copy)]
struct GlobalOverride(bool);

/// Record whether the caller's workspace role came from the global-operator
/// override (a synthesized membership for staff under an assume-role session)
/// rather than a real membership.
pub fn insert_global_override(extensions: &mut http::Extensions, is_override: bool) {
    extensions.insert(GlobalOverride(is_override));
}

/// What [`insert_global_override`] recorded, `None` on a request it never ran
/// for (local mode, a tree the middleware does not wrap).
pub fn global_override(extensions: &http::Extensions) -> Option<bool> {
    extensions.get::<GlobalOverride>().map(|g| g.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_inserted_is_what_is_read() {
        for is_override in [true, false] {
            let mut extensions = http::Extensions::new();
            insert_global_override(&mut extensions, is_override);
            assert_eq!(global_override(&extensions), Some(is_override));
        }
    }

    #[test]
    fn an_absent_fact_is_none_not_false() {
        assert_eq!(global_override(&http::Extensions::new()), None);
    }
}
