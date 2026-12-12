use entity::users::{self, UserStatus};
use oxy_authz::AuthenticatedUser;
use uuid::Uuid;

#[test]
fn authenticated_user_from_model_preserves_fields() {
    let now = chrono::Utc::now().into();
    let model = users::Model {
        id: Uuid::new_v4(),
        email: Some("test@example.com".to_string()),
        name: "Test User".to_string(),
        picture: Some("https://example.com/pic.jpg".to_string()),
        email_verified: true,
        magic_link_token: None,
        magic_link_token_expires_at: None,
        status: UserStatus::Active,
        created_at: now,
        last_login_at: now,
    };

    let auth_user = crate::user::authenticated_user_from_row(model.clone());

    assert_eq!(auth_user.id, model.id);
    assert_eq!(auth_user.email.as_deref(), Some("test@example.com"));
    assert_eq!(auth_user.name, "Test User");
    assert_eq!(
        auth_user.picture,
        Some("https://example.com/pic.jpg".to_string())
    );
    assert_eq!(auth_user.status, oxy_authz::UserStatus::Active);
}

#[test]
fn a_user_with_no_email_labels_as_their_name() {
    // Frontline identity: the address is optional, `name` is not. `label()` is
    // the display fallback, and the reason no `handle` column was needed.
    let now = chrono::Utc::now().into();
    let model = users::Model {
        id: Uuid::new_v4(),
        email: None,
        name: "Maria S.".to_string(),
        picture: None,
        email_verified: false,
        magic_link_token: None,
        magic_link_token_expires_at: None,
        status: UserStatus::Active,
        created_at: now,
        last_login_at: now,
    };
    assert_eq!(model.label(), "Maria S.");

    let auth_user = crate::user::authenticated_user_from_row(model);
    assert_eq!(
        auth_user.email, None,
        "no address must stay None, never \"\""
    );
    assert_eq!(auth_user.label(), "Maria S.");
}

fn user_with(credential: Option<oxy_authz::CredentialContext>) -> AuthenticatedUser {
    AuthenticatedUser {
        id: Uuid::new_v4(),
        email: None,
        name: "deploy-bot".to_string(),
        picture: None,
        status: oxy_authz::UserStatus::Active,
        credential,
    }
}

fn credential_of(kind: crate::token::StoredKind) -> oxy_authz::CredentialContext {
    oxy_authz::CredentialContext::from(oxy_authz::CredentialFields {
        token_id: Uuid::new_v4(),
        kind,
        principal_user_id: Uuid::new_v4(),
        all_access: kind != crate::token::StoredKind::ServiceAccount,
        platform: false,
        partner: false,
        name: "t".to_string(),
        display_prefix: "oxy_".to_string(),
        grants: Vec::new(),
        blocked_orgs: Vec::new(),
        expires_at: None,
        service_account: None,
        app_publish: Vec::new(),
        app_sandbox: Vec::new(),
        app_access: None,
    })
}

#[test]
fn a_surface_that_acts_as_the_caller_refuses_a_service_account_only() {
    use crate::token::StoredKind;
    use axum::http::StatusCode;

    // API-tokens design §3.3: the Airhouse credential mint, `/oltp/me/*` and
    // the flat work handlers call this first.
    let account = user_with(Some(credential_of(StoredKind::ServiceAccount)));
    assert!(account.is_service_account());
    assert_eq!(account.refuse_service_account(), Err(StatusCode::FORBIDDEN));

    // A person passes, whatever they signed in with — a legacy key included.
    for person in [
        user_with(None),
        user_with(Some(credential_of(StoredKind::Personal))),
        user_with(Some(credential_of(StoredKind::LegacyKey))),
    ] {
        assert!(!person.is_service_account());
        assert_eq!(person.refuse_service_account(), Ok(()));
    }
}

#[test]
fn an_orgs_block_takes_that_org_away_from_a_token_and_nothing_else() {
    use crate::token::StoredKind;
    use axum::http::StatusCode;

    let (blocking, other) = (Uuid::new_v4(), Uuid::new_v4());
    let blocked = |kind: StoredKind| {
        let mut credential = credential_of(kind);
        credential.blocked_orgs = vec![blocking];
        credential
    };

    // An all-access token an org blocked: that org is gone, every other stays.
    let token = user_with(Some(blocked(StoredKind::Personal)));
    assert!(!token.reaches_org(blocking));
    assert_eq!(
        token.require_org_reach(blocking),
        Err(StatusCode::NOT_FOUND)
    );
    assert!(token.reaches_org(other));
    assert_eq!(token.require_org_reach(other), Ok(()));
    assert_eq!(token.blocked_orgs(), [blocking]);

    // A session, and an all-access token nobody blocked, leave nothing out.
    for whole in [
        user_with(None),
        user_with(Some(credential_of(StoredKind::Personal))),
    ] {
        assert!(whole.reaches_org(blocking) && whole.reaches_org(other));
        assert!(whole.blocked_orgs().is_empty());
    }
}

/// A block is read off every credential, with no exception.
///
/// There used to be one: a legacy key narrowed nothing (§3.5), so a block
/// beside one was ignored. Legacy keys are gone and admission refuses their
/// rows, so nothing reaches this code claiming to be above a block.
#[test]
fn a_block_is_read_off_every_credential() {
    use crate::token::StoredKind;

    let org = Uuid::new_v4();
    for kind in [
        StoredKind::Personal,
        StoredKind::LegacyKey,
        StoredKind::ServiceAccount,
        StoredKind::Ci,
    ] {
        let blocked = {
            let mut credential = credential_of(kind);
            credential.blocked_orgs = vec![org];
            credential
        };
        let caller = user_with(Some(blocked));
        assert!(!caller.reaches_org(org), "{kind:?}");
        assert!(caller.require_org_reach(org).is_err(), "{kind:?}");
        assert_eq!(caller.blocked_orgs(), [org], "{kind:?}");
    }
}

#[test]
fn a_grant_bound_token_reaches_only_the_orgs_its_grants_name() {
    use crate::token::StoredKind;
    use oxy_authz::{RoleCeiling, TokenGrant};

    let (granted, other) = (Uuid::new_v4(), Uuid::new_v4());
    let token = user_with(Some({
        let mut credential = credential_of(StoredKind::Personal);
        credential.all_access = false;
        credential.grants = vec![TokenGrant {
            org_id: granted,
            workspace_id: Some(Uuid::new_v4()),
            ceiling: RoleCeiling::Viewer,
        }];
        credential
    }));
    assert!(token.reaches_org(granted));
    assert!(!token.reaches_org(other));
}

/// `attach_user` leaves the user, the marker and the principal authorization
/// reads, all from the one credential: a token request's principal carries the
/// token, and a session's carries none (domain S5).
#[test]
fn attaching_a_user_leaves_the_principal_authorization_reads() {
    use crate::token::StoredKind;
    use oxy_authz::CredentialContext;
    use oxy_authz::{Principal, RequestPrincipal};

    let credential = credential_of(StoredKind::Personal);
    let user = user_with(None).with_credential(Some(credential.clone()));
    let mut extensions = axum::http::Extensions::new();
    crate::attach_user(&mut extensions, user.clone(), Some(credential.clone()));

    let principal = extensions
        .get::<RequestPrincipal>()
        .expect("a principal beside the user");
    assert_eq!(principal.user_id(), user.id);
    assert_eq!(principal.label(), "deploy-bot");
    let parts = principal.caller_parts(None);
    let direct = oxy_authz::caller_parts(&user, Some(&credential));
    assert_eq!(parts.user_id, direct.user_id);
    assert_eq!(parts.token, direct.token);
    assert_eq!(
        parts.token.as_ref().map(|t| t.id),
        Some(credential.token_id),
        "a token request's principal carries the token"
    );
    assert_eq!(
        extensions.get::<AuthenticatedUser>().map(|u| u.id),
        Some(user.id)
    );
    assert_eq!(
        extensions.get::<CredentialContext>().map(|c| c.token_id),
        Some(credential.token_id)
    );

    let session = user_with(None);
    let mut extensions = axum::http::Extensions::new();
    crate::attach_user(&mut extensions, session.clone(), None);
    let principal = extensions.get::<RequestPrincipal>().expect("a principal");
    assert!(
        principal.caller_parts(None).token.is_none(),
        "a session narrows nothing"
    );
    assert!(extensions.get::<CredentialContext>().is_none());
}

/// The user reads to authorization exactly as `caller_parts` projects it.
#[test]
fn the_user_as_a_principal_is_the_caller_parts_projection() {
    use crate::token::StoredKind;
    use oxy_authz::Principal;

    let credential = credential_of(StoredKind::Personal);
    let user = user_with(Some(credential.clone()));
    assert_eq!(Principal::user_id(&user), user.id);
    assert_eq!(Principal::label(&user), user.label());
    assert_eq!(
        Principal::caller_parts(&user, None).token,
        oxy_authz::caller_parts(&user, None).token
    );
    assert_eq!(
        Principal::caller_parts(&user, Some(&credential)).token,
        oxy_authz::caller_parts(&user, Some(&credential)).token
    );
}
