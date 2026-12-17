//! The contract every isolation backend runs, against the local one.

use std::sync::Arc;
use std::time::Duration;

use oxy_isolation::{Network, Profile, Resources};
use oxy_isolation_contract::Harness;
use oxy_isolation_local::{LocalConfig, LocalIsolation};

fn harness() -> Harness {
    Harness {
        isolation: Arc::new(LocalIsolation::new(LocalConfig::with_defaults())),
        profile: Profile::new("probe"),
        resources: Resources {
            cpu_millis: 1000,
            memory_mib: 1024,
            scratch_mib: 64,
        },
        network: Network::None,
        short_ttl: Some(Duration::from_secs(3)),
        // Local cannot block egress, so there is nothing to probe.
        egress_probe: None,
        public_profile: None,
        blocked_endpoints: Vec::new(),
        short_idle: Some(Duration::from_secs(2)),
        acquire_bar: Some(Duration::from_secs(1)),
    }
}

oxy_isolation_contract::contract_tests!(Some(harness()));
