//! `LISTEN oxy_access_changed`: a revoked person loses reach on every replica
//! at once, not when each replica's cache happens to expire.
//!
//! Triggers on the tables access is built from (migration
//! `m20261220_000200_access_changed_notify`) send a notification after any
//! write, from whichever process made it. Each replica clears the two caches
//! that hold access verdicts: the platform-admin grant
//! (`oxy_access::globals::invalidate_admin_cache`) and the custom-app access
//! verdicts (`AppCacheInvalidation::access_changed`).
//!
//! **A signal, never a gate.** Nothing here decides access, and nothing waits
//! on it: the caches' own expiry still bounds a missed notification, so a
//! listener that is down costs the old behaviour, not a hole. It runs in every
//! role that starts the serve background jobs, because every one of them
//! answers requests from those caches.
//!
//! - A burst of notifications is one flush: the first opens a short window and
//!   everything inside it is the same flush.
//! - On every (re)connect it flushes once, since anything sent while it was
//!   away was missed.
//! - It reconnects with backoff and warns while it is down.

use std::sync::Arc;
use std::time::Duration;

use oxy_airconductor::router::{ListenerConfigFactory, TlsVerification};
use oxy_surface_core::seams::BackgroundSeam;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

/// The notification channel the triggers send on.
pub const CHANNEL: &str = "oxy_access_changed";

/// How long a burst of notifications is gathered into one flush.
pub const COALESCE_WINDOW: Duration = Duration::from_millis(250);

const RETRY_FIRST: Duration = Duration::from_millis(500);
const RETRY_CAP: Duration = Duration::from_secs(10);

/// What a flush does: clear this replica's access caches.
pub type Flush = Arc<dyn Fn() + Send + Sync>;

/// The two caches that hold access verdicts, cleared.
pub fn clear_access_caches() {
    use oxy_custom_apps_contracts::caches::AppCacheInvalidation;
    oxy_access::globals::invalidate_admin_cache();
    oxy_custom_apps::cache::ReplicaAppCacheInvalidation.access_changed();
}

/// Starts the listener with every serve process's other background jobs.
pub fn background() -> Vec<BackgroundSeam> {
    vec![BackgroundSeam {
        name: "access_changed_listener",
        start: |deps| {
            use crate::listener::{listener_factory_from_env, listener_tls_verification_from_env};
            match (
                listener_factory_from_env(),
                listener_tls_verification_from_env(),
            ) {
                (Ok(factory), Ok(tls)) => {
                    spawn(
                        factory,
                        tls,
                        deps.shutdown.clone(),
                        Arc::new(clear_access_caches),
                        COALESCE_WINDOW,
                    );
                }
                (Err(e), _) | (_, Err(e)) => warn!(
                    error = %e,
                    "access change listener not installed; access caches expire on their own"
                ),
            }
            None
        },
    }]
}

/// Run the listener until `shutdown`, calling `flush` as described above.
pub fn spawn(
    factory: ListenerConfigFactory,
    verification: TlsVerification,
    shutdown: CancellationToken,
    flush: Flush,
    window: Duration,
) -> JoinHandle<()> {
    tokio::spawn(run(factory, verification, shutdown, flush, window))
}

async fn run(
    factory: ListenerConfigFactory,
    verification: TlsVerification,
    shutdown: CancellationToken,
    flush: Flush,
    window: Duration,
) {
    let mut delay = RETRY_FIRST;
    loop {
        let ended = listen(&factory, verification, &shutdown, &flush, window).await;
        let Ended::Dropped { attached, error } = ended else {
            return;
        };
        // After a connection that attached, the first retry is quick again.
        delay = if attached { RETRY_FIRST } else { delay };
        warn!(
            error = %error,
            "access change listener down; retrying in {delay:?}. \
             Access caches expire on their own meanwhile"
        );
        tokio::select! {
            _ = shutdown.cancelled() => return,
            _ = tokio::time::sleep(delay) => {}
        }
        delay = (delay * 2).min(RETRY_CAP);
    }
}

type BoxError = Box<dyn std::error::Error + Send + Sync>;

enum Ended {
    Shutdown,
    Dropped { attached: bool, error: BoxError },
}

/// One connection's life: `LISTEN`, flush once, then flush per burst.
async fn listen(
    factory: &ListenerConfigFactory,
    verification: TlsVerification,
    shutdown: &CancellationToken,
    flush: &Flush,
    window: Duration,
) -> Ended {
    if shutdown.is_cancelled() {
        return Ended::Shutdown;
    }
    // Held for the connection's life: dropping the client closes it.
    let (_client, mut rx) = match attach(factory, verification).await {
        Ok(attached) => attached,
        Err(error) => {
            return Ended::Dropped {
                attached: false,
                error,
            };
        }
    };
    // Whatever was sent while this was not listening was missed.
    flush();
    debug!("access change listener attached");
    let mut due: Option<Instant> = None;
    loop {
        // Never read while no notification is waiting (`due` is `None`).
        let wake = due.unwrap_or_else(|| Instant::now() + Duration::from_secs(3600));
        tokio::select! {
            _ = shutdown.cancelled() => return Ended::Shutdown,
            payload = rx.recv() => match payload {
                Some(_) => { due.get_or_insert_with(|| Instant::now() + window); }
                None => return Ended::Dropped {
                    attached: true,
                    error: "listener connection closed".into(),
                },
            },
            _ = tokio::time::sleep_until(wake), if due.is_some() => {
                due = None;
                flush();
            }
        }
    }
}

/// Connect and `LISTEN`: the client, and a receiver of notification payloads.
async fn attach(
    factory: &ListenerConfigFactory,
    verification: TlsVerification,
) -> Result<
    (
        tokio_postgres::Client,
        tokio::sync::mpsc::UnboundedReceiver<String>,
    ),
    BoxError,
> {
    let (client, mut connection) =
        oxy_airconductor::router::connect_listener(factory, verification).await?;
    // Notifications surface through the connection's `poll_message`, so it is
    // driven here.
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        use futures::stream::StreamExt;
        let mut stream = futures::stream::poll_fn(move |cx| connection.poll_message(cx));
        while let Some(message) = stream.next().await {
            match message {
                Ok(tokio_postgres::AsyncMessage::Notification(n)) => {
                    if tx.send(n.payload().to_string()).is_err() {
                        return;
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    warn!(error = %e, "access change listener connection error");
                    return;
                }
            }
        }
    });
    client.batch_execute(&format!("LISTEN {CHANNEL}")).await?;
    Ok((client, rx))
}
