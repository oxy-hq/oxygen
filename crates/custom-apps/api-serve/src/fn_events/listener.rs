//! This process's `LISTEN oxy_fn_read_plane` connection: every invalidation
//! any process `NOTIFY`s (`oxy_custom_apps::planes::read_plane_notify`)
//! reaches this process's result cache and its `__oxy/fn-events` streams
//! through it.
//!
//! The same connection also carries `LISTEN oxy_app_cache`: the app resolution
//! cache drops the other servers announce
//! (`oxy_custom_apps::planes::app_cache_notify`). One connection per process,
//! because connections are scarce; the realtime rooms (`crate::rooms`) ride it
//! too, as `LISTEN oxy_app_rooms`. The notification's channel says which is
//! which ([`dispatch`]).
//! Modelled on the log tail's (`custom_apps_tail::listener`), with two
//! differences:
//!
//! - **Opened at boot, not on first use.** The cache of every serve process
//!   depends on it (rule 13), not only the processes holding a stream.
//! - **It says what it is to a sink** ([`Signal`]), so a test can run two
//!   listeners in one process, as two processes would. The process's own sink
//!   ([`install`]) applies each signal to the cache, the bus and [`Link`]. The
//!   cache is the function host's, reached through the `ReadPlaneCache` port
//!   `oxy-server` hands [`install`] (custom-apps split C7-prep).

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use oxy_airconductor::router::{ListenerConfigFactory, TlsVerification};
use oxy_custom_apps::cache_broadcast::{self, CacheDrop};
use oxy_shared::read_plane::{INVALIDATION_VERSION, Invalidation, NOTIFY_CHANNEL, Scope};
use oxy_telemetry::metrics::app_cache_instruments::{BroadcastOutcome, record_cache_broadcast};
use serde::Deserialize;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};
use uuid::Uuid;

use oxy_custom_apps_runtime::read_plane::ReadPlaneCache;

use super::bus;
use crate::rooms;

/// Whether this process is listening, and how many times anything may have
/// been missed: bumped on every attach, and on a payload no project can be
/// read from. A stream that saw one epoch and sees a later one says `reset`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Link {
    pub attached: bool,
    pub epoch: u64,
}

/// What a listener tells its sink.
#[derive(Debug, Clone, PartialEq)]
pub enum Signal {
    /// `LISTEN` succeeded: nothing sent from now on is missed, and what was
    /// sent before it may have been.
    Attached,
    /// The connection is gone: what is sent until the next attach is lost.
    Detached,
    /// One invalidation, as read by [`read`].
    Invalidation(Invalidation),
    /// A payload no project could be read from: anything may be stale.
    Unreadable,
    /// Another server dropped part of its app resolution cache (an
    /// unreadable payload on that channel arrives as [`CacheDrop::All`]).
    AppCache(CacheDrop),
    /// This server's own drop, heard back: it already dropped what it
    /// announced, so there is nothing to apply.
    AppCacheEcho,
    /// Another server's word about the realtime rooms, unread
    /// ([`crate::rooms::hub::Hub::hear`]).
    Rooms(String),
}

/// Where a listener's signals go.
pub type Sink = Arc<dyn Fn(Signal) + Send + Sync>;

/// Why no stream can be opened in this process.
#[derive(Debug, thiserror::Error)]
pub enum Unavailable {
    #[error("this process was started without the read plane's listener")]
    NotInstalled,
    #[error("the read plane's listener did not attach within {0:?}")]
    NotAttached(Duration),
}

/// Retry delay after a dropped or failed connection; doubles to the cap.
const RETRY_FIRST: Duration = Duration::from_millis(500);
const RETRY_CAP: Duration = Duration::from_secs(5);

static LINK: OnceLock<watch::Sender<Link>> = OnceLock::new();
static SHUTDOWN: OnceLock<CancellationToken> = OnceLock::new();

fn link_sender() -> &'static watch::Sender<Link> {
    LINK.get_or_init(|| watch::channel(Link::default()).0)
}

/// Start this process's listener, with the task router's connection
/// settings, applying every signal to `cache`: this process's result cache,
/// the function host's `ProcessReadPlaneCache`. The first call wins; a later
/// one starts nothing.
pub fn install(
    factory: ListenerConfigFactory,
    verification: TlsVerification,
    shutdown: CancellationToken,
    cache: Arc<dyn ReadPlaneCache>,
) -> Option<JoinHandle<()>> {
    SHUTDOWN.set(shutdown.clone()).ok()?;
    Some(spawn(
        factory,
        verification,
        shutdown,
        Arc::new(move |signal| process_sink(cache.as_ref(), signal)),
    ))
}

/// The shutdown signal [`install`] was given, for the streams to end on.
pub fn shutdown_signal() -> CancellationToken {
    SHUTDOWN.get().cloned().unwrap_or_default()
}

/// This process's link, once attached: waits up to `timeout` for it.
pub async fn attached(timeout: Duration) -> Result<watch::Receiver<Link>, Unavailable> {
    if SHUTDOWN.get().is_none() {
        return Err(Unavailable::NotInstalled);
    }
    let mut rx = link_sender().subscribe();
    let attached = tokio::time::timeout(timeout, rx.wait_for(|l| l.attached))
        .await
        .is_ok_and(|waited| waited.is_ok());
    if !attached {
        return Err(Unavailable::NotAttached(timeout));
    }
    Ok(rx)
}

/// This process's link as it is now, without waiting.
pub fn link() -> Link {
    *link_sender().borrow()
}

/// What this process does with each signal: rule 13 for its cache, then its
/// streams.
fn process_sink(cache: &dyn ReadPlaneCache, signal: Signal) {
    let link = link_sender();
    match signal {
        Signal::Attached => {
            cache.reset();
            // Anything the app cache was told while detached is lost.
            cache_broadcast::apply(&CacheDrop::All);
            cache.set_listener_attached(true);
            rooms::process_hub().reattached(Instant::now());
            link.send_modify(|l| {
                l.attached = true;
                l.epoch += 1;
            });
        }
        Signal::Detached => {
            cache.set_listener_attached(false);
            link.send_modify(|l| l.attached = false);
        }
        Signal::Invalidation(i) => {
            cache.apply(&i);
            oxy_telemetry::metrics::record::read_plane_invalidation(
                &i.source,
                scope_code(&i.scope),
            );
            bus::deliver(&i);
        }
        Signal::Unreadable => {
            cache.reset();
            link.send_modify(|l| l.epoch += 1);
        }
        Signal::AppCache(drop) => {
            // The local-only drop: never announced again (`cache_broadcast`).
            cache_broadcast::apply(&drop);
            record_cache_broadcast(BroadcastOutcome::Received);
        }
        Signal::AppCacheEcho => record_cache_broadcast(BroadcastOutcome::Echoed),
        Signal::Rooms(payload) => rooms::process_hub().hear(&payload, Instant::now()),
    }
}

/// The `oxy.scope` label of an invalidation.
fn scope_code(scope: &Scope) -> &'static str {
    match scope {
        Scope::Relations(_) => "relations",
        Scope::Project => "project",
        Scope::Lake { .. } => "lake",
    }
}

/// Run one listener until `shutdown`: connect, `LISTEN`, hand every signal to
/// `sink`, and reconnect on every drop. A process runs one ([`install`]).
pub fn spawn(
    factory: ListenerConfigFactory,
    verification: TlsVerification,
    shutdown: CancellationToken,
    sink: Sink,
) -> JoinHandle<()> {
    spawn_as(
        cache_broadcast::this_server(),
        factory,
        verification,
        shutdown,
        sink,
    )
}

/// [`spawn`] for the server `me`: an app cache drop `me` sent arrives as
/// [`Signal::AppCacheEcho`]. A process is one server, so only a test that
/// stands several listeners in for several servers names another.
pub fn spawn_as(
    me: Uuid,
    factory: ListenerConfigFactory,
    verification: TlsVerification,
    shutdown: CancellationToken,
    sink: Sink,
) -> JoinHandle<()> {
    tokio::spawn(run(me, factory, verification, shutdown, sink))
}

async fn run(
    me: Uuid,
    factory: ListenerConfigFactory,
    verification: TlsVerification,
    shutdown: CancellationToken,
    sink: Sink,
) {
    let mut delay = RETRY_FIRST;
    loop {
        let ended = listen(me, &factory, verification, &shutdown, &sink).await;
        // Said before anything else, so nothing is served from the cache
        // while an invalidation could be missed.
        sink(Signal::Detached);
        let Ended::Dropped { attached, error } = ended else {
            return;
        };
        delay = retry_after(delay, attached);
        warn!(error = %error, "read plane listener dropped; reconnecting in {delay:?}");
        tokio::select! {
            _ = shutdown.cancelled() => return,
            _ = tokio::time::sleep(delay) => {}
        }
        delay = (delay * 2).min(RETRY_CAP);
    }
}

/// The wait before the next attempt, given the one before it: back to
/// [`RETRY_FIRST`] after a connection that attached, so a drop after a
/// healthy day is retried as soon as the first ever was; unchanged while
/// none does, and the caller doubles it to [`RETRY_CAP`].
fn retry_after(previous: Duration, attached: bool) -> Duration {
    if attached { RETRY_FIRST } else { previous }
}

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// How one connection's life ended.
enum Ended {
    Shutdown,
    /// Dropped or refused; `attached` says whether it got as far as `LISTEN`.
    Dropped {
        attached: bool,
        error: BoxError,
    },
}

/// One connection's life: `LISTEN`, say so, deliver until it drops.
async fn listen(
    me: Uuid,
    factory: &ListenerConfigFactory,
    verification: TlsVerification,
    shutdown: &CancellationToken,
    sink: &Sink,
) -> Ended {
    if shutdown.is_cancelled() {
        return Ended::Shutdown;
    }
    // The client is held for the connection's life: dropping it closes it.
    let (_client, mut rx) = match attach(factory, verification).await {
        Ok(attached) => attached,
        Err(error) => {
            return Ended::Dropped {
                attached: false,
                error,
            };
        }
    };
    sink(Signal::Attached);
    debug!("read plane listener attached");
    loop {
        tokio::select! {
            _ = shutdown.cancelled() => return Ended::Shutdown,
            heard = rx.recv() => match heard {
                Some(heard) => sink(dispatch(me, &heard.channel, &heard.payload)),
                None => return Ended::Dropped {
                    attached: true,
                    error: "listener connection closed".into(),
                },
            },
        }
    }
}

/// One notification, as it arrived.
struct Heard {
    channel: String,
    payload: String,
}

/// What a notification on `channel` says to the server `me`: the app cache's
/// own channel is a [`CacheDrop`] (an echo when `me` sent it), the rooms' is
/// theirs to read, any other is the read plane's ([`read`]).
fn dispatch(me: Uuid, channel: &str, payload: &str) -> Signal {
    if channel == rooms::wire::NOTIFY_CHANNEL {
        return Signal::Rooms(payload.to_string());
    }
    if channel != cache_broadcast::NOTIFY_CHANNEL {
        return read(payload);
    }
    if CacheDrop::sent_by(payload, me) {
        return Signal::AppCacheEcho;
    }
    Signal::AppCache(CacheDrop::from_payload_or_all(payload))
}

/// Connect and `LISTEN`: the client, and the notifications as they arrive.
async fn attach(
    factory: &ListenerConfigFactory,
    verification: TlsVerification,
) -> Result<
    (
        tokio_postgres::Client,
        tokio::sync::mpsc::UnboundedReceiver<Heard>,
    ),
    BoxError,
> {
    let (client, mut connection) =
        oxy_airconductor::router::connect_listener(factory, verification).await?;
    // Notifications surface through the connection future's `poll_message`,
    // so the connection is driven here rather than spawned and forgotten.
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Heard>();
    tokio::spawn(async move {
        use futures::stream::StreamExt;
        let mut stream = futures::stream::poll_fn(move |cx| connection.poll_message(cx));
        while let Some(message) = stream.next().await {
            match message {
                Ok(tokio_postgres::AsyncMessage::Notification(n)) => {
                    let heard = Heard {
                        channel: n.channel().to_string(),
                        payload: n.payload().to_string(),
                    };
                    if tx.send(heard).is_err() {
                        return;
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    warn!(error = %e, "read plane listener connection error");
                    return;
                }
            }
        }
    });
    // The read plane's `LISTEN` goes last: a connection that has attached shows
    // as `LISTEN oxy_fn_read_plane` in `pg_stat_activity`, which the fan-out
    // test finds it by.
    for channel in [cache_broadcast::NOTIFY_CHANNEL, rooms::wire::NOTIFY_CHANNEL] {
        client.batch_execute(&format!("LISTEN {channel}")).await?;
    }
    client
        .batch_execute(&format!("LISTEN {NOTIFY_CHANNEL}"))
        .await?;
    Ok((client, rx))
}

/// The fields every version of a payload has.
#[derive(Deserialize)]
struct Named {
    project_id: Uuid,
    #[serde(default)]
    v: u8,
    #[serde(default)]
    source: String,
}

/// What one payload says. An invalidation of a version this build does not
/// write is its whole project; one this build cannot read whole, the project
/// it names; one naming no project, [`Signal::Unreadable`]. Never a reason to
/// drop the connection.
pub fn read(payload: &str) -> Signal {
    if let Ok(mut i) = serde_json::from_str::<Invalidation>(payload) {
        if i.v != INVALIDATION_VERSION {
            i.scope = Scope::Project;
        }
        return Signal::Invalidation(i);
    }
    match serde_json::from_str::<Named>(payload) {
        Ok(n) => Signal::Invalidation(Invalidation {
            v: n.v,
            project_id: n.project_id,
            source: n.source,
            scope: Scope::Project,
        }),
        Err(_) => {
            debug!(
                bytes = payload.len(),
                "read plane: a payload naming no project"
            );
            Signal::Unreadable
        }
    }
}

#[cfg(test)]
mod tests {
    use oxy_shared::read_plane::{Plane, RelationKey};
    use serde_json::json;

    use super::*;

    fn relations(project_id: Uuid) -> Invalidation {
        Invalidation {
            v: INVALIDATION_VERSION,
            project_id,
            source: "function".into(),
            scope: Scope::Relations(vec![RelationKey::new(
                Plane::Oltp,
                "production",
                Some("app"),
                Some("orders"),
            )]),
        }
    }

    /// A connection that attached resets the backoff, so a drop after a
    /// healthy stretch is retried after the first delay, not the cap; one
    /// that never attached keeps backing off.
    #[test]
    fn the_backoff_starts_over_after_an_attach() {
        assert_eq!(retry_after(RETRY_CAP, true), RETRY_FIRST);
        assert_eq!(retry_after(RETRY_CAP, false), RETRY_CAP);
        assert_eq!(retry_after(RETRY_FIRST * 2, false), RETRY_FIRST * 2);
    }

    /// A payload this build wrote reads back as itself.
    #[test]
    fn a_payload_reads_back_as_its_invalidation() {
        let i = relations(Uuid::new_v4());
        assert_eq!(read(&i.notify_payload()), Signal::Invalidation(i));
    }

    /// A newer writer's invalidation is never read narrower than its project.
    #[test]
    fn an_unknown_version_or_shape_is_the_project() {
        let project_id = Uuid::new_v4();
        let mut newer = relations(project_id);
        newer.v = INVALIDATION_VERSION + 1;
        let Signal::Invalidation(read_newer) = read(&serde_json::to_string(&newer).unwrap()) else {
            panic!("an invalidation");
        };
        assert_eq!(read_newer.scope, Scope::Project);

        let reshaped = json!({ "v": 9, "project_id": project_id, "scope": { "rows": [1] } });
        let Signal::Invalidation(read_reshaped) = read(&reshaped.to_string()) else {
            panic!("an invalidation");
        };
        assert_eq!(read_reshaped.project_id, project_id);
        assert_eq!(read_reshaped.scope, Scope::Project);
    }

    /// A payload naming no project leaves only one safe reading: anything
    /// may be stale.
    #[test]
    fn a_payload_naming_no_project_is_unreadable() {
        for payload in ["", "{}", "not json", r#"{"project_id":"nope"}"#] {
            assert_eq!(read(payload), Signal::Unreadable, "{payload}");
        }
    }

    /// A read plane notification that never touches the app cache, and an app
    /// cache one that never reaches the read plane's reader.
    #[test]
    fn each_channel_reads_as_its_own_signal() {
        let i = relations(Uuid::new_v4());
        let (me, other) = (Uuid::new_v4(), Uuid::new_v4());
        assert_eq!(
            dispatch(me, NOTIFY_CHANNEL, &i.notify_payload()),
            Signal::Invalidation(i)
        );
        let drop = CacheDrop::Org("acme".into());
        assert_eq!(
            dispatch(
                me,
                cache_broadcast::NOTIFY_CHANNEL,
                &drop.payload_from(other)
            ),
            Signal::AppCache(drop)
        );
    }

    /// A server's own drop comes back as an echo; another server's, and one
    /// from a build that named no sender, as the drop.
    #[test]
    fn a_servers_own_drop_is_an_echo_and_any_other_is_the_drop() {
        let (me, other) = (Uuid::new_v4(), Uuid::new_v4());
        let drop = CacheDrop::Org("acme".into());
        let hear = |payload: &str| dispatch(me, cache_broadcast::NOTIFY_CHANNEL, payload);
        assert_eq!(hear(&drop.payload_from(me)), Signal::AppCacheEcho);
        assert_eq!(
            hear(&drop.payload_from(other)),
            Signal::AppCache(drop.clone())
        );
        assert_eq!(
            hear(r#"{"v":1,"drop":"org","org":"acme"}"#),
            Signal::AppCache(drop)
        );
    }

    /// An echo applies nothing: what this server cached since its own drop stays.
    #[test]
    fn an_echo_leaves_the_cache_alone() {
        let id = cached_org_named(&format!("acme-{}", Uuid::new_v4()));
        process_sink(&NoCache, Signal::AppCacheEcho);
        assert!(oxy_custom_apps::cache::cached_org(id).is_some());
    }

    /// A payload on the app cache channel that cannot be read drops
    /// everything, as one on the read plane's does.
    #[test]
    fn an_unreadable_app_cache_payload_is_all() {
        for payload in ["", "nope", r#"{"v":9,"drop":"all"}"#] {
            assert_eq!(
                dispatch(Uuid::new_v4(), cache_broadcast::NOTIFY_CHANNEL, payload),
                Signal::AppCache(CacheDrop::All),
                "{payload}"
            );
        }
    }

    struct NoCache;

    impl ReadPlaneCache for NoCache {
        fn apply(&self, _: &Invalidation) {}
        fn reset(&self) {}
        fn set_listener_attached(&self, _: bool) {}
    }

    fn cached_org_named(slug: &str) -> Uuid {
        let now = chrono::Utc::now().fixed_offset();
        let org = entity::organizations::Model {
            id: Uuid::new_v4(),
            name: slug.into(),
            slug: slug.into(),
            logo: None,
            logo_content_type: None,
            created_at: now,
            updated_at: now,
        };
        let id = org.id;
        oxy_custom_apps::cache::set_cached_org(org);
        id
    }

    /// A heard drop reaches the cache entry it names and no other; a read
    /// plane invalidation leaves the app cache alone.
    #[test]
    fn a_heard_drop_reaches_its_entry_only() {
        let (acme, globex) = (
            format!("acme-{}", Uuid::new_v4()),
            format!("globex-{}", Uuid::new_v4()),
        );
        let (acme_id, globex_id) = (cached_org_named(&acme), cached_org_named(&globex));
        process_sink(&NoCache, Signal::Invalidation(relations(Uuid::new_v4())));
        process_sink(&NoCache, Signal::Unreadable);
        assert!(oxy_custom_apps::cache::cached_org(acme_id).is_some());
        process_sink(&NoCache, Signal::AppCache(CacheDrop::Org(acme)));
        assert!(oxy_custom_apps::cache::cached_org(acme_id).is_none());
        assert!(oxy_custom_apps::cache::cached_org(globex_id).is_some());
    }

    /// Attaching drops everything: a drop sent while detached was missed.
    #[test]
    fn attaching_drops_the_whole_app_cache() {
        let id = cached_org_named(&format!("acme-{}", Uuid::new_v4()));
        process_sink(&NoCache, Signal::Detached);
        assert!(oxy_custom_apps::cache::cached_org(id).is_some());
        process_sink(&NoCache, Signal::Attached);
        assert!(oxy_custom_apps::cache::cached_org(id).is_none());
    }
}
