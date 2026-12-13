//! The capability gates' plain answers, out of `host.rs`: the manifest flags a gate reads
//! (`FunctionCapabilities::flag`) and the refusals that are one fixed message (`missing`).

use oxy_custom_apps_runtime::env_policy::HostOp;
use oxy_custom_apps_runtime::function_host::RunGrants;
use oxy_custom_apps_runtime::host_error::HostError;

use super::{
    Capability, CapabilityArea, FunctionCapabilities, app_access_op, apps_op, llm_op, math_op,
    notify_op, platform_facts,
};

/// The refusal of a capability whose missing grant is one fixed message, and its area.
pub(super) fn missing(capability: Capability) -> Option<(CapabilityArea, &'static str)> {
    Some(match capability {
        Capability::SecretsWrite => (
            CapabilityArea::Secrets,
            "ctx.secrets.set: this function has not declared the `secrets.write` \
             capability (add it to oxy-app.json to permit writes)",
        ),
        Capability::EmailSend => (
            CapabilityArea::Email,
            "EmailCapabilityMissing: this function has not declared the `email.send` \
             capability (add \"email\": { \"send\": true } to its oxy-app.json entry)",
        ),
        Capability::Notify => (CapabilityArea::Notify, notify_op::NOTIFY_CAPABILITY_MISSING),
        Capability::PlatformFacts => (CapabilityArea::Platform, platform_facts::CAPABILITY_MISSING),
        Capability::Llm => (CapabilityArea::Llm, llm_op::CAPABILITY_MISSING),
        Capability::Decisions => (
            CapabilityArea::Decisions,
            math_op::DECISIONS_CAPABILITY_MISSING,
        ),
        Capability::FrontlineDevices => (
            CapabilityArea::Oxygen,
            app_access_op::FRONTLINE_CAPABILITY_MISSING,
        ),
        Capability::SourceUploads => (
            CapabilityArea::Oxygen,
            app_access_op::SOURCE_UPLOADS_CAPABILITY_MISSING,
        ),
        Capability::Calls => (CapabilityArea::Apps, apps_op::CAPABILITY_MISSING),
        Capability::Events => (
            CapabilityArea::Events,
            "EventsCapabilityMissing: this function has not declared the `events` \
             capability (add \"events\": { \"publish\": [\"<name>\"] } to its \
             oxy-app.json entry)",
        ),
        _ => return None,
    })
}

impl FunctionCapabilities {
    /// The capabilities that are one boolean field of the manifest, and that field.
    pub(super) fn flag(&self, capability: Capability) -> Option<bool> {
        Some(match capability {
            Capability::SecretsWrite => self.secrets_write,
            Capability::EmailSend => self.email_send,
            Capability::OrgRead => self.org_read,
            Capability::PlatformFacts => self.platform_facts,
            Capability::Llm => self.llm,
            Capability::Decisions => self.decisions,
            Capability::StorageRead => self.storage_read,
            Capability::StorageWrite => self.storage_write,
            Capability::FrontlineDevices => self.frontline_devices,
            Capability::SourceUploads => self.source_uploads,
            _ => return None,
        })
    }
}

/// What the broker asks of a run's grants (`FunctionHost::capabilities`).
impl RunGrants for FunctionCapabilities {
    fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// A capability the manifest lacks ([`FunctionCapabilities::refuse`])
    /// first, then the power a catalog install cannot have that no manifest
    /// key names.
    fn refuse_op(&self, op: HostOp) -> Result<(), HostError> {
        self.refuse(op)?;
        oxy_custom_apps_runtime::env_policy::catalog_install::refuse_op(self.catalog_install, op)
    }
}
