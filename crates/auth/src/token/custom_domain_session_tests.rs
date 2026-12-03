use chrono::Utc;
use oxy_authz::token_source as source;
use uuid::Uuid;

use super::*;

#[test]
fn a_domain_token_is_bound_to_its_domain() {
    use entity::api_tokens;
    let now = Utc::now();
    let token = api_tokens::Model {
        id: Uuid::new_v4(),
        kind: "personal".to_string(),
        principal_user_id: Uuid::new_v4(),
        name: token_name("app.acme.com"),
        display_prefix: String::new(),
        last_four: String::new(),
        token_hash: vec![0; 32],
        all_access: false,
        platform: false,
        partner: false,
        expires_at: Some((now + chrono::Duration::hours(1)).fixed_offset()),
        last_used_at: None,
        created_at: now.fixed_offset(),
        created_by: None,
        revoked_at: None,
        revoked_by: None,
        revoke_reason: None,
        source: source::CUSTOM_DOMAIN.to_string(),
        legacy_api_key_id: None,
        trust_policy_id: None,
        oidc_claims: None,
    };
    assert!(is_domain_token_for(&token, "app.acme.com", now));
    assert!(!is_domain_token_for(&token, "other.acme.com", now));

    let login_link = api_tokens::Model {
        source: source::UI.to_string(),
        ..token.clone()
    };
    assert!(!is_domain_token_for(&login_link, "app.acme.com", now));

    let expired = api_tokens::Model {
        expires_at: Some((now - chrono::Duration::seconds(1)).fixed_offset()),
        ..token.clone()
    };
    assert!(!is_domain_token_for(&expired, "app.acme.com", now));

    let revoked = api_tokens::Model {
        revoked_at: Some(now.fixed_offset()),
        ..token
    };
    assert!(!is_domain_token_for(&revoked, "app.acme.com", now));
}
