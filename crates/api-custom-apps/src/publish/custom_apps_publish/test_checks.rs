//! A `ManifestChecks` for the publish module's unit tests (custom-apps split
//! C10b-prep).

use oxy_custom_apps::bundle_validation::BundleValidation;
use oxy_custom_apps::publisher::{ManifestChecks, ReservedKind};

/// The notifications domain's checks, run as `oxy-server`'s
/// `ManifestChecks` adapter runs them: the rules themselves, so these
/// tests pin the refusals a publish answers with.
pub(super) struct NotificationChecks;

impl ManifestChecks for NotificationChecks {
    fn reserved_notify_kind(&self, spec: &serde_json::Value) -> Option<ReservedKind> {
        use oxy_notifications::input::{RESERVED_KIND_PREFIX, reserved_kinds_declared};
        let kind = reserved_kinds_declared(spec).into_iter().next()?;
        Some(ReservedKind {
            kind,
            prefix: RESERVED_KIND_PREFIX,
        })
    }

    fn notification_catalogue(
        &self,
        manifest: Option<&serde_json::Value>,
    ) -> Result<Vec<String>, BundleValidation> {
        oxy_notifications::catalog::validate::check(manifest)
            .map_err(|p| BundleValidation::new(p.check, p.message, p.remediation))
    }

    fn widgets(&self, manifest: Option<&serde_json::Value>) -> Result<(), BundleValidation> {
        oxy_notifications::widgets::validate::check(manifest)
            .map_err(|p| BundleValidation::new(p.check, p.message, p.remediation))
    }
}
