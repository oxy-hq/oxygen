use super::*;

async fn body_of(response: Response) -> (StatusCode, serde_json::Value) {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

/// The contract a client branches on: 403, `error: FunctionAccessDenied`, the
/// function and the access it declares — nothing about the caller.
#[tokio::test]
async fn a_refusal_is_a_403_with_a_stable_code_and_no_word_about_the_caller() {
    let (status, body) = body_of(refusal("export-roster", FunctionAccess::Admin)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "FunctionAccessDenied");
    assert_eq!(body["function"], "export-roster");
    assert_eq!(body["access"], "admin");
    assert!(
        body["message"].as_str().unwrap().contains("export-roster"),
        "{body}"
    );
    let mut keys: Vec<_> = body.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["access", "error", "function", "message"]);
}

/// A value the release does not know closes the function and says so, under
/// the same code.
#[tokio::test]
async fn an_unrecognised_access_is_the_same_refusal_with_its_own_sentence() {
    let (status, body) = body_of(refusal("odd", FunctionAccess::Unrecognised)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "FunctionAccessDenied");
    assert_eq!(body["access"], "unrecognised");
    assert!(body["message"].as_str().unwrap().contains("does not know"));
}
