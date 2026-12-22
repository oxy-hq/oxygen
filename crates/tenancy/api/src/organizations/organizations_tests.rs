use super::*;
use entity::org_members::OrgRole;
use uuid::Uuid;

// ---- slugify_name ----

#[test]
fn slugify_basic_name() {
    assert_eq!(slugify_name("My Organization"), "my-organization");
}

#[test]
fn slugify_preserves_lowercase() {
    assert_eq!(slugify_name("already-slug"), "already-slug");
}

#[test]
fn slugify_strips_special_chars() {
    assert_eq!(slugify_name("Org @#$ Name!"), "org-name");
}

#[test]
fn slugify_trims_whitespace() {
    assert_eq!(slugify_name("  spaced  out  "), "spaced-out");
}

#[test]
fn slugify_unicode_handling() {
    let result = slugify_name("Ünïcödé Örg");
    assert!(!result.is_empty());
}

// ---- is_reserved_slug ----

#[test]
fn mail_in_label_is_reserved_but_its_neighbours_are_not() {
    assert!(is_reserved_slug("in"));
    assert!(!is_reserved_slug("inn"));
    assert!(!is_reserved_slug("in-n-out"));
}

// ---- org_response ----

#[test]
fn org_response_serializes_correctly() {
    let now = chrono::Utc::now().fixed_offset();
    let org = entity::organizations::Model {
        id: Uuid::new_v4(),
        name: "Test Org".to_string(),
        slug: "test-org".to_string(),
        logo: None,
        logo_content_type: None,
        created_at: now,
        updated_at: now,
    };

    let resp = org_response(&org, &OrgRole::Admin);

    assert_eq!(resp.id, org.id);
    assert_eq!(resp.name, "Test Org");
    assert_eq!(resp.slug, "test-org");
    assert_eq!(resp.role, "admin");
    assert_eq!(resp.created_at, now.to_rfc3339());
}

#[test]
fn org_response_reports_whether_a_logo_is_uploaded() {
    let now = chrono::Utc::now().fixed_offset();
    let org = |logo: Option<Vec<u8>>| entity::organizations::Model {
        id: Uuid::new_v4(),
        name: "Org".to_string(),
        slug: "org".to_string(),
        logo_content_type: logo.as_ref().map(|_| "image/png".to_string()),
        logo,
        created_at: now,
        updated_at: now,
    };

    assert!(org_response(&org(Some(vec![1, 2, 3])), &OrgRole::Member).has_logo);
    assert!(!org_response(&org(None), &OrgRole::Member).has_logo);
    // The bytes themselves never ride the JSON; only the flag does.
    let json =
        serde_json::to_value(org_response(&org(Some(vec![1, 2, 3])), &OrgRole::Member)).unwrap();
    assert_eq!(json["has_logo"], true);
    assert!(json.get("logo").is_none());
}

#[test]
fn org_response_owner_role() {
    let now = chrono::Utc::now().fixed_offset();
    let org = entity::organizations::Model {
        id: Uuid::new_v4(),
        name: "Org".to_string(),
        slug: "org".to_string(),
        logo: None,
        logo_content_type: None,
        created_at: now,
        updated_at: now,
    };

    let resp = org_response(&org, &OrgRole::Owner);
    assert_eq!(resp.role, "owner");
}

#[test]
fn org_response_member_role() {
    let now = chrono::Utc::now().fixed_offset();
    let org = entity::organizations::Model {
        id: Uuid::new_v4(),
        name: "Org".to_string(),
        slug: "org".to_string(),
        logo: None,
        logo_content_type: None,
        created_at: now,
        updated_at: now,
    };

    let resp = org_response(&org, &OrgRole::Member);
    assert_eq!(resp.role, "member");
}
