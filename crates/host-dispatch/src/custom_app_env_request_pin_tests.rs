//! The refusals' exact status and body, pinned byte for byte: the `oxyc dev`
//! client and the SDK read the `error` code and show the `message`.

use axum::body::to_bytes;
use axum::http::StatusCode;
use axum::response::Response;

use super::*;

async fn parts(response: Response) -> (StatusCode, String) {
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("a refusal body");
    (
        status,
        String::from_utf8(body.to_vec()).expect("a utf-8 body"),
    )
}

#[tokio::test]
async fn an_env_request_error_answers_400_with_its_code_and_message() {
    let cases = [
        (
            EnvRequestError::AmbientCredential,
            r#"{"error":"InvalidAppEnvironment","message":"x-oxy-app-env is honoured only on a request authenticated by a bearer token or an API key; strip the session cookie from a request you tag"}"#,
        ),
        (
            EnvRequestError::UnknownEnvironment("Production".to_string()),
            r#"{"error":"InvalidAppEnvironment","message":"x-oxy-app-env names no app environment: \"Production\""}"#,
        ),
        (
            EnvRequestError::ConflictsWithHost {
                host: "staging".to_string(),
                header: "production".to_string(),
            },
            r#"{"error":"InvalidAppEnvironment","message":"x-oxy-app-env names production but the host addresses staging; send one or the other"}"#,
        ),
    ];
    for (error, body) in cases {
        assert_eq!(
            parts(env_request_error_response(&error)).await,
            (StatusCode::BAD_REQUEST, body.to_string())
        );
    }
}

#[tokio::test]
async fn a_cross_environment_origin_answers_403_with_its_code_and_message() {
    let refused = OriginRefused {
        origin: AppEnvironment::Staging,
        target: AppEnvironment::Production,
    };
    assert_eq!(
        parts(origin_refused_response(&refused)).await,
        (
            StatusCode::FORBIDDEN,
            r#"{"error":"CrossEnvironmentOrigin","message":"a page in the staging environment cannot write to production with the session cookie"}"#
                .to_string()
        )
    );
}
