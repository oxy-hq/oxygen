use axum::http::{HeaderMap, HeaderValue, StatusCode};
use oxy_surface_core::custom_app_environment::AppEnvironment;

use super::*;
use crate::custom_apps_functions::read_plane::viewer_facts::lowered;

fn headers(value: Option<&str>) -> HeaderMap {
    let mut h = HeaderMap::new();
    if let Some(v) = value {
        h.insert(HEADER, HeaderValue::from_str(v).unwrap());
    }
    h
}

fn sandbox() -> AppEnvironment {
    AppEnvironment::Dev {
        handle: "luong".into(),
    }
}

async fn refusal(response: Response) -> (StatusCode, String) {
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    (status, json["error"].as_str().unwrap().to_string())
}

#[test]
fn no_header_is_no_lowering_everywhere() {
    for env in [
        AppEnvironment::Production,
        AppEnvironment::Staging,
        sandbox(),
    ] {
        assert!(!requested(&headers(None), &env).unwrap());
    }
}

#[test]
fn a_sandbox_honours_member_in_any_case_and_padding() {
    for v in ["member", "Member", " MEMBER "] {
        assert!(requested(&headers(Some(v)), &sandbox()).unwrap(), "{v:?}");
    }
}

/// Production and staging refuse, loudly, whatever the value: a header that
/// is silently ignored there would show an author the admin view while they
/// believed they were testing the member one.
#[tokio::test]
async fn production_and_staging_refuse_the_header() {
    for env in [AppEnvironment::Production, AppEnvironment::Staging] {
        for v in ["member", "admin", ""] {
            let refused = requested(&headers(Some(v)), &env).expect_err("refused");
            assert_eq!(
                refusal(refused).await,
                (StatusCode::FORBIDDEN, "AsRoleNotAllowed".to_string()),
                "{env:?} {v:?}"
            );
        }
    }
}

/// On a sandbox the header never raises: `admin`, or any word that is not
/// `member`, is a 400 and runs nothing.
#[tokio::test]
async fn a_sandbox_refuses_any_value_that_is_not_member() {
    for v in ["admin", "owner", "", "members", "member,admin"] {
        let refused = requested(&headers(Some(v)), &sandbox()).expect_err("refused");
        assert_eq!(
            refusal(refused).await,
            (StatusCode::BAD_REQUEST, "AsRoleInvalid".to_string()),
            "{v:?}"
        );
    }
}

/// The lowering is monotone: it can only make a role smaller, never give one
/// the caller did not resolve to, and asking for nothing changes nothing.
#[test]
fn lowering_only_ever_lowers() {
    for role in [None, Some("member"), Some("admin")] {
        assert_eq!(lowered(role, false), role, "asking for nothing");
    }
    assert_eq!(lowered(Some("admin"), true), Some("member"));
    assert_eq!(lowered(Some("member"), true), Some("member"));
    assert_eq!(lowered(None, true), None, "never raises");
}
