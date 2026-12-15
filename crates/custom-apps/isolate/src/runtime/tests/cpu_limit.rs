//! The CPU-time limit, end to end: a function that spins is stopped once it
//! has used its CPU time, long before its wall-clock timeout, and a function
//! that waits on a host call for longer than that limit is not.

use super::*;
use crate::runtime::cpu_time::TimeLimits;

const WALL: std::time::Duration = std::time::Duration::from_secs(10);
const CPU: std::time::Duration = std::time::Duration::from_millis(200);

async fn run_limited(artifact: &str, host: Arc<MockHost>) -> Result<FnResponse, RuntimeError> {
    let (_cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
    super::super::broker::run_in(
        super::super::warm_pool::global(),
        artifact.to_string(),
        uuid::Uuid::new_v4(),
        test_ctx(),
        FnRequest::from_body(b"{}".to_vec()),
        host,
        cancel_rx,
        TimeLimits {
            wall: WALL,
            cpu: Some(CPU),
        },
        Arc::new(std::sync::Mutex::new(Vec::new())),
        InvocationMeters::start(),
        tracing::Span::none(),
    )
    .await
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_function_that_spins_is_stopped_on_its_cpu_time_not_its_timeout() {
    let started = std::time::Instant::now();
    let result = run_limited(
        "export default async () => { for (;;) {} };",
        Arc::new(MockHost::default()),
    )
    .await;
    assert!(
        matches!(result, Err(RuntimeError::CpuLimit { limit_ms: 200 })),
        "{result:?}"
    );
    // Stopped on its CPU time: the 10 s wall clock is not what ended it.
    assert!(started.elapsed() < WALL / 2, "{:?}", started.elapsed());
}

#[tokio::test]
async fn a_function_that_waits_longer_than_its_cpu_time_is_not_stopped() {
    let host = Arc::new(MockHost {
        query_delay: Some(CPU * 4),
        ..MockHost::default()
    });
    let result = run_limited(
        "export default async (req, ctx) => Response.json(await ctx.query('select 1'));",
        host,
    )
    .await;
    let response = result.expect("waiting is not running");
    assert_eq!(response.status, 200);
}
