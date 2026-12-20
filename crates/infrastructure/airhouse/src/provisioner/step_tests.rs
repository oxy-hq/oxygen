//! What provisioning does to a tenant's status, over any sequence of calls.
//!
//! The provisioner itself needs a database and an Airhouse, so the contract is
//! checked on the one pure decision it makes ([`provision_step`]) and a model of
//! what each step leaves behind: `Create` and `Reconcile` end `active` when
//! Airhouse answers, a refused call changes nothing, and a failure leaves a
//! `failed` row (create) or the row as it was (reconcile). The integration tests
//! in `oxy-workspace-runtime` run the same sequences against the real thing.

use proptest::prelude::*;

use super::{ProvisionStep, TenantStatus, provision_step};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Call {
    /// Provision, and Airhouse answers.
    Provision,
    /// Provision, and Airhouse does not answer.
    ProvisionWhileDown,
    /// Something marks the tenant for deletion.
    MarkPendingDelete,
}

/// The row after one call. `Err` is a refused provision.
fn apply(row: Option<TenantStatus>, call: Call) -> Result<Option<TenantStatus>, ()> {
    match call {
        Call::MarkPendingDelete => Ok(row.map(|_| TenantStatus::PendingDelete)),
        Call::Provision | Call::ProvisionWhileDown => {
            let up = call == Call::Provision;
            match (provision_step(row.as_ref()), up) {
                (ProvisionStep::Refuse, _) => Err(()),
                (ProvisionStep::Reconcile | ProvisionStep::Create, true) => {
                    Ok(Some(TenantStatus::Active))
                }
                (ProvisionStep::Reconcile, false) => Ok(row),
                (ProvisionStep::Create, false) => Ok(Some(TenantStatus::Failed)),
            }
        }
    }
}

fn any_status() -> impl Strategy<Value = Option<TenantStatus>> {
    prop_oneof![
        Just(None),
        Just(Some(TenantStatus::Active)),
        Just(Some(TenantStatus::Failed)),
        Just(Some(TenantStatus::PendingDelete)),
    ]
}

fn any_call() -> impl Strategy<Value = Call> {
    prop_oneof![
        Just(Call::Provision),
        Just(Call::ProvisionWhileDown),
        Just(Call::MarkPendingDelete),
    ]
}

#[test]
fn each_status_has_the_step_its_row_calls_for() {
    assert_eq!(provision_step(None), ProvisionStep::Create);
    assert_eq!(
        provision_step(Some(&TenantStatus::Active)),
        ProvisionStep::Reconcile
    );
    assert_eq!(
        provision_step(Some(&TenantStatus::Failed)),
        ProvisionStep::Reconcile
    );
    assert_eq!(
        provision_step(Some(&TenantStatus::PendingDelete)),
        ProvisionStep::Refuse
    );
}

proptest! {
    /// Twice equals once: a second successful provision changes nothing the
    /// first left, from any starting row it accepts.
    #[test]
    fn provisioning_twice_equals_provisioning_once(start in any_status()) {
        prop_assume!(start != Some(TenantStatus::PendingDelete));
        let once = apply(start, Call::Provision).unwrap();
        let twice = apply(once.clone(), Call::Provision).unwrap();
        prop_assert_eq!(once, twice);
    }

    /// A refused provision is not a retry that creates something: from a
    /// `pending_delete` row every provision is refused, whether Airhouse
    /// answers or not.
    #[test]
    fn a_pending_delete_row_refuses_every_provision(down in any::<bool>()) {
        let call = if down { Call::ProvisionWhileDown } else { Call::Provision };
        prop_assert!(apply(Some(TenantStatus::PendingDelete), call).is_err());
    }

    /// No sequence of calls revives a `pending_delete` row: once a row reads
    /// `pending_delete`, it reads that after everything that follows.
    #[test]
    fn no_call_sequence_revives_a_pending_delete_row(
        start in any_status(),
        calls in proptest::collection::vec(any_call(), 0..24),
    ) {
        let mut row = start;
        let mut dying = row == Some(TenantStatus::PendingDelete);
        for call in calls {
            row = match apply(row.clone(), call) {
                Ok(next) => next,
                Err(()) => row,
            };
            dying |= row == Some(TenantStatus::PendingDelete);
            if dying {
                prop_assert_eq!(&row, &Some(TenantStatus::PendingDelete), "after {:?}", call);
            }
        }
    }

    /// A provision that is not refused never leaves a row absent: a call
    /// either ends with a row, or was refused.
    #[test]
    fn an_accepted_provision_always_leaves_a_row(start in any_status(), down in any::<bool>()) {
        let call = if down { Call::ProvisionWhileDown } else { Call::Provision };
        if let Ok(row) = apply(start, call) {
            prop_assert!(row.is_some());
        }
    }
}
