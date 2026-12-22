//! Every status and code the write routes answer with, through
//! `oxy_host_dispatch::gate_response::err_with_code`. An internal cause (a database or
//! Airhouse fault) is logged here and never sent; a refusal of the caller's input is sent,
//! since it names what to fix.

use crate::builds::BuildError;
use crate::record::UNKNOWN_WORLD;
use crate::store::NO_AIRHOUSE;
use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use oxy_airdynamic::error::KernelError;
use oxy_airdynamic::gate::GateReport;
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::run_error::RunError;
use oxy_host_dispatch::gate_response::err_with_code;

/// The rows cap's message: the warehouse producer is the path past it.
pub const TOO_MANY_ROWS: &str = "use a warehouse producer for more than 10000 rows";

/// Seconds a not-compiled caller is told to wait.
pub const NOT_COMPILED_RETRY_SECS: &str = "30";

/// A body that is not the columnar frame: bad JSON, a missing array, or arrays of
/// different lengths.
pub fn bad_frame(why: impl Into<String>) -> Response {
    err_with_code(StatusCode::BAD_REQUEST, why, "airdynamic_bad_frame")
}

pub fn too_many_rows() -> Response {
    err_with_code(
        StatusCode::PAYLOAD_TOO_LARGE,
        TOO_MANY_ROWS,
        "airdynamic_too_many_rows",
    )
}

/// A body past the write routes' limit, [`crate::WRITE_BODY_LIMIT`].
pub fn body_too_large() -> Response {
    err_with_code(
        StatusCode::PAYLOAD_TOO_LARGE,
        format!(
            "the body is over {} MiB",
            crate::WRITE_BODY_LIMIT / (1024 * 1024)
        ),
        "airdynamic_body_too_large",
    )
}

fn world_not_found(world: &str) -> Response {
    err_with_code(
        StatusCode::NOT_FOUND,
        format!("the promoted revision has no world named `{world}`"),
        "airdynamic_world_not_found",
    )
}

fn no_airhouse() -> Response {
    err_with_code(
        StatusCode::CONFLICT,
        "this workspace has no Airhouse, where Airdynamic keeps its rows",
        "airdynamic_no_airhouse",
    )
}

fn not_compiled() -> Response {
    let mut res = err_with_code(
        StatusCode::SERVICE_UNAVAILABLE,
        "the workspace has not compiled a revision yet; retry shortly",
        "airdynamic_not_compiled",
    );
    res.headers_mut().insert(
        header::RETRY_AFTER,
        HeaderValue::from_static(NOT_COMPILED_RETRY_SECS),
    );
    res
}

/// A transient fault (the platform database, Airhouse): logged, never sent.
pub fn unavailable(cause: impl std::fmt::Display) -> Response {
    tracing::warn!(error = %cause, "airdynamic route: a dependency is unavailable");
    err_with_code(
        StatusCode::SERVICE_UNAVAILABLE,
        "Airdynamic could not reach its store; retry shortly",
        "airdynamic_unavailable",
    )
}

/// Anything the route has no answer for: logged, never sent.
pub fn internal(cause: impl std::fmt::Display) -> Response {
    tracing::error!(error = %cause, "airdynamic route failed");
    err_with_code(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Airdynamic failed; the server log has why",
        "airdynamic_failed",
    )
}

fn refused(why: String) -> Response {
    err_with_code(StatusCode::UNPROCESSABLE_ENTITY, why, "airdynamic_refused")
}

/// A port's error. The two refusals with a status of their own are matched by their exact
/// text, which only the store ([`NO_AIRHOUSE`]) and the recorder ([`UNKNOWN_WORLD`]) send.
fn port(e: PortError, world: &str) -> Response {
    match e {
        PortError::TooMany { .. } => too_many_rows(),
        PortError::Refused(m) if m == UNKNOWN_WORLD => world_not_found(world),
        PortError::Refused(m) if m == NO_AIRHOUSE => no_airhouse(),
        PortError::Refused(m) => refused(m),
        PortError::Unavailable(m) => unavailable(m),
    }
}

/// A record or rescore call's error, for `world`.
pub fn run_error(e: RunError, world: &str) -> Response {
    match e {
        RunError::Port(p) => port(p, world),
        RunError::NotCompiled { .. } => not_compiled(),
        RunError::Kernel(k @ KernelError::Shape { .. }) => bad_frame(k.to_string()),
        RunError::Kernel(k) => refused(k.to_string()),
        other => internal(other),
    }
}

/// Not found: a caller who may not publish the org's apps, a workspace in no org, or a
/// promote of a build the world does not have. One answer for all, as decision builds give.
pub fn not_found(world: &str) -> Response {
    err_with_code(
        StatusCode::NOT_FOUND,
        format!("world `{world}` has no such build, or you may not publish it"),
        "airdynamic_not_found",
    )
}

/// A publish whose world file names another world than the route's `{world}`.
pub fn world_mismatch(path: &str, file: &str) -> Response {
    err_with_code(
        StatusCode::BAD_REQUEST,
        format!("the world file names world `{file}`, not `{path}`"),
        "airdynamic_world_mismatch",
    )
}

/// A body version this server does not speak.
pub fn unsupported_version(v: &serde_json::Value) -> Response {
    err_with_code(
        StatusCode::BAD_REQUEST,
        format!("unsupported body version: {v} (only 1 is supported)"),
        "unsupported_version",
    )
}

/// `409 build_not_served`: the build has not passed the replay gate; `gate` is its verdict,
/// `null` while the gate has not run. `hint` says what to do next: a failed verdict is final
/// for its build, and a gate that never records one (its retries ran out) stays pending.
pub fn not_served(world: &str, gate: Option<GateReport>) -> Response {
    let (message, hint) = match &gate {
        None => (
            "the build's replay gate has not recorded a verdict yet",
            format!(
                "check `oxyc airdynamic builds {world}`; if the build stays pending, \
                 publish it again"
            ),
        ),
        Some(_) => (
            "the build failed the replay gate",
            format!(
                "fix what the gate names and publish again; `oxyc airdynamic builds {world}` \
                 lists the builds and their gates"
            ),
        ),
    };
    let body = serde_json::json!({
        "error": "build_not_served",
        "code": "build_not_served",
        "message": message,
        "hint": hint,
        "gate": gate,
    });
    (StatusCode::CONFLICT, Json(body)).into_response()
}

/// `409 build_mismatch`: the build was made for another version of the world file than the
/// workspace has compiled, so a score run would refuse it.
fn build_mismatch(e: BuildError, world: &str) -> Response {
    let body = serde_json::json!({
        "error": "build_mismatch",
        "code": "build_mismatch",
        "message": e.to_string(),
        "hint": format!(
            "push the world file if it is not pushed, then `oxyc airdynamic publish` it; \
             `oxyc airdynamic builds {world}` lists the builds"
        ),
    });
    (StatusCode::CONFLICT, Json(body)).into_response()
}

/// A build-store error, for `world`. `NotServed` is answered by [`not_served`], which needs
/// the build's gate; here it carries none.
pub fn build_error(e: BuildError, world: &str) -> Response {
    match e {
        BuildError::Invalid(why) => {
            err_with_code(StatusCode::BAD_REQUEST, why, "airdynamic_invalid_build")
        }
        e @ BuildError::NoModule => err_with_code(
            StatusCode::BAD_REQUEST,
            e.to_string(),
            "airdynamic_invalid_build",
        ),
        e @ BuildError::TooLarge => err_with_code(
            StatusCode::PAYLOAD_TOO_LARGE,
            e.to_string(),
            "airdynamic_module_too_large",
        ),
        BuildError::NotFound => not_found(world),
        BuildError::NotServed => not_served(world, None),
        e @ BuildError::BuildMismatch => build_mismatch(e, world),
        BuildError::Store(why) => internal(why),
        BuildError::Db(e) => unavailable(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_build_error_has_its_status() {
        let status = |e: BuildError| build_error(e, "w").status();
        assert_eq!(
            status(BuildError::Invalid("x".into())),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(status(BuildError::NoModule), StatusCode::BAD_REQUEST);
        assert_eq!(status(BuildError::TooLarge), StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(status(BuildError::NotFound), StatusCode::NOT_FOUND);
        assert_eq!(status(BuildError::NotServed), StatusCode::CONFLICT);
        assert_eq!(status(BuildError::BuildMismatch), StatusCode::CONFLICT);
        assert_eq!(
            status(BuildError::Store("s3".into())),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        let db = BuildError::Db(sea_orm::DbErr::Custom("down".into()));
        assert_eq!(status(db), StatusCode::SERVICE_UNAVAILABLE);
    }

    fn status(e: RunError) -> StatusCode {
        run_error(e, "w").status()
    }

    #[test]
    fn each_error_has_its_status() {
        let refused = |m: &str| RunError::Port(PortError::Refused(m.into()));
        assert_eq!(status(refused(UNKNOWN_WORLD)), StatusCode::NOT_FOUND);
        assert_eq!(status(refused(NO_AIRHOUSE)), StatusCode::CONFLICT);
        assert_eq!(
            status(refused("producer `x` is not declared")),
            StatusCode::UNPROCESSABLE_ENTITY
        );
        let many = RunError::Port(PortError::TooMany { got: 2, max: 1 });
        assert_eq!(status(many), StatusCode::PAYLOAD_TOO_LARGE);
        let down = RunError::Port(PortError::Unavailable("db".into()));
        assert_eq!(status(down), StatusCode::SERVICE_UNAVAILABLE);
        let shape = RunError::Kernel(KernelError::shape("t", 2, 1));
        assert_eq!(status(shape), StatusCode::BAD_REQUEST);
        assert_eq!(
            status(RunError::LeaseLost),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }

    #[test]
    fn not_compiled_says_when_to_retry() {
        let res = run_error(
            RunError::NotCompiled {
                revision: "r".into(),
            },
            "w",
        );
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(res.headers()[header::RETRY_AFTER], "30");
    }
}
