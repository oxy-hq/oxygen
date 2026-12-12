//! `oxy_authz::caller_parts` split into `credential_parts` and `with_user` (domain
//! CA5): the previous body, kept here verbatim as the oracle, against the
//! split, over every combination of the inputs the projection reads.

use chrono::{TimeZone, Utc};
use oxy_authz::{
    AccountStanding, AppPublishGrant, AppSandboxGrant, AuthenticatedUser, CallerAccount,
    CallerParts, CallerToken, CredentialContext, RoleCeiling, StoredKind, TokenGrant, UnixTime,
    caller_parts, credential_parts, with_user,
};
use uuid::Uuid;

/// The projection as it was before the split, unchanged.
fn previous_caller_parts(
    user: &AuthenticatedUser,
    credential: Option<&CredentialContext>,
) -> CallerParts {
    let credential = credential.or(user.credential.as_ref());
    let token = credential.and_then(|c| {
        c.reach().map(|reach| CallerToken {
            id: c.token_id,
            reach,
            expires_at: c.expires_at.map(|at| UnixTime {
                secs: at.timestamp(),
                subsec_nanos: at.timestamp_subsec_nanos(),
            }),
        })
    });
    let account = credential
        .filter(|c| c.is_service_account())
        .map(|c| CallerAccount {
            standing: c.service_account,
        });
    let app_publish = credential
        .map(|c| c.app_publish.clone())
        .unwrap_or_default();
    let service = credential
        .filter(|c| c.kind == StoredKind::Service)
        .and_then(|c| crate::token::service::standing_of(c.token_id));
    CallerParts {
        user_id: user.id,
        email: user.email.clone().unwrap_or_default(),
        token,
        account,
        app_publish,
        service,
    }
}

const KINDS: [StoredKind; 7] = [
    StoredKind::Personal,
    StoredKind::LegacyKey,
    StoredKind::ServiceAccount,
    StoredKind::Ci,
    StoredKind::SandboxAgent,
    StoredKind::Service,
    StoredKind::App,
];

const ORG: Uuid = Uuid::from_u128(0x0A);
const APP: Uuid = Uuid::from_u128(0x0B);

/// Every credential shape the grid covers: each kind, with each standing flag,
/// grants or none, an expiry or none, an account standing or none.
fn credentials() -> Vec<CredentialContext> {
    KINDS
        .into_iter()
        .enumerate()
        .flat_map(|(i, kind)| (0u8..64).map(move |bits| credential(i, kind, bits)))
        .collect()
}

/// `item` once when `on`, else nothing.
fn only_if<T>(on: bool, item: T) -> Vec<T> {
    if on { vec![item] } else { Vec::new() }
}

/// One cell of the grid: `bits` switches the flags, the grants, staging, a
/// blocked org and the account standing.
fn credential(i: usize, kind: StoredKind, bits: u8) -> CredentialContext {
    let on = |bit: u8| bits & (1 << bit) != 0;
    CredentialContext::from(oxy_authz::CredentialFields {
        token_id: Uuid::from_u128(0x7000 + (i as u128) * 64 + u128::from(bits)),
        kind,
        principal_user_id: Uuid::from_u128(0x99),
        all_access: on(0),
        platform: on(1),
        partner: on(2),
        name: "t".to_string(),
        display_prefix: "oxy_".to_string(),
        grants: only_if(
            on(3),
            TokenGrant {
                org_id: ORG,
                workspace_id: None,
                ceiling: RoleCeiling::Member,
            },
        ),
        app_publish: only_if(
            on(3),
            AppPublishGrant {
                org_id: ORG,
                app_id: APP,
            },
        ),
        app_sandbox: only_if(
            on(3),
            AppSandboxGrant {
                org_id: ORG,
                app_id: APP,
                staging: on(4),
            },
        ),
        blocked_orgs: only_if(on(4), ORG),
        service_account: on(5).then_some(AccountStanding {
            org_id: ORG,
            admin: on(1),
        }),
        expires_at: on(2).then(|| Utc.timestamp_opt(1_900_000_000, 123_456_789).unwrap()),
        app_access: None,
    })
}

fn user(email: Option<&str>, credential: Option<CredentialContext>) -> AuthenticatedUser {
    AuthenticatedUser {
        id: Uuid::from_u128(0x55),
        email: email.map(str::to_owned),
        name: "Ada".to_string(),
        picture: None,
        status: oxy_authz::UserStatus::Active,
        credential,
    }
}

/// `CallerParts` has no `PartialEq`; its `Debug` names every field.
fn same(a: &CallerParts, b: &CallerParts) -> bool {
    format!("{a:?}") == format!("{b:?}")
}

#[test]
fn the_split_projection_is_the_previous_one_for_every_input() {
    for email in [Some("ada@example.com"), None] {
        let bare = user(email, None);
        assert!(same(
            &caller_parts(&bare, None),
            &previous_caller_parts(&bare, None)
        ));
        for credential in credentials() {
            // Passed beside the user, carried by the user, and both.
            let carried = user(email, Some(credential.clone()));
            for (u, passed) in [
                (&bare, Some(&credential)),
                (&carried, None),
                (&carried, Some(&credential)),
            ] {
                assert!(
                    same(&caller_parts(u, passed), &previous_caller_parts(u, passed)),
                    "drift for {:?} (email {email:?})",
                    credential.kind
                );
            }
            // What the custom-app gate assembles: the credential's parts, then
            // the user it read without one.
            assert!(same(
                &with_user(credential_parts(&credential), bare.id, email),
                &previous_caller_parts(&carried, None),
            ));
        }
    }
}
