//! Which engine a run goes to.

use std::sync::Mutex;

use uuid::Uuid;

use oxy_shared::feature_flags::{FN_SANDBOX, FeatureFlags, FlagScope};

use super::RoutingIsolateEngine;

/// Serves `fn_sandbox` `on` to one org, and records what it was asked.
struct OnFor {
    org: Uuid,
    asked: Mutex<Vec<(&'static str, Option<Uuid>)>>,
}

impl FeatureFlags for OnFor {
    fn enabled(&self, key: &'static str, scope: FlagScope) -> bool {
        let org = match scope {
            FlagScope::Org(org) => Some(org),
            FlagScope::Global => None,
        };
        self.asked.lock().unwrap().push((key, org));
        key == FN_SANDBOX && org == Some(self.org)
    }

    fn rollout_on(&self, _: &'static str) -> bool {
        true
    }
}

fn flags(org: Uuid) -> &'static OnFor {
    Box::leak(Box::new(OnFor {
        org,
        asked: Mutex::new(Vec::new()),
    }))
}

/// The flag is read per org, and only an org it serves `on` is sandboxed —
/// on Linux, the only place children run.
#[test]
fn only_an_org_the_flag_serves_on_is_sandboxed() {
    let on = Uuid::new_v4();
    let off = Uuid::new_v4();
    let flags = flags(on);
    let engine = RoutingIsolateEngine { flags };
    assert_eq!(engine.sandboxed(on), cfg!(target_os = "linux"));
    assert!(!engine.sandboxed(off));
    if cfg!(target_os = "linux") {
        assert_eq!(
            *flags.asked.lock().unwrap(),
            vec![(FN_SANDBOX, Some(on)), (FN_SANDBOX, Some(off))]
        );
    }
}
