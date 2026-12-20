//! Telling the other servers that a cached app resolution is gone.
//!
//! A mutation (publish, promote, rollback, pause, rename, delete) drops the
//! entries it touched from this process's caches (`cache`). Every other server
//! keeps its copy until the 60 s TTL ends, so a pause or a rollback made during
//! an incident would take a minute to reach them. This module is the
//! announcing half of the fix; the sending half is
//! `planes::app_cache_notify` and the hearing half is
//! `oxy_api_custom_apps_serve::fn_events::listener`, on the connection that
//! already carries the read plane.
//!
//! - **Announce never waits and never fails its caller.** [`announce`] is a
//!   `try_send` onto a bounded queue. Before [`install`], or when the queue is
//!   full, the announcement is dropped and counted. The TTL covers it.
//! - **Identifiers only.** A [`CacheDrop`] names an app id or slugs, never a
//!   row.
//! - **A server never announces what it heard.** The listener calls [`apply`],
//!   which reaches the `cache::drop_local_*` functions and nothing that
//!   announces. If it announced, two servers would send each other's drops
//!   back and forth for ever.
//! - **A server knows its own drop.** Postgres delivers a `NOTIFY` to every
//!   listener, the sender's included, and the sender has already dropped what
//!   it announced. Each payload names its sender ([`this_server`]), so the
//!   sender's listener applies nothing and counts an echo: on a healthy server
//!   echoes keep up with what it sent, and what it *received* is other
//!   servers' drops only.
//! - **Never the whole map.** `cache::invalidate_app_resolution_cache` drops
//!   everything on its own server and announces nothing: most publish and
//!   promote paths call it, and sent on, each would make every server
//!   re-resolve every app. Those paths name the app instead
//!   (`cache::announce_app_changed`). [`CacheDrop::All`] is left for a batch
//!   too large to send one by one and for a payload no reader understands.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use uuid::Uuid;

/// The Postgres `NOTIFY` channel the drops travel on.
pub const NOTIFY_CHANNEL: &str = "oxy_app_cache";

/// The payload version this build writes. A reader that finds another drops
/// everything rather than guess what it means.
pub const WIRE_VERSION: u8 = 1;

/// This server, as the others see it in a payload's `from`: one random id per
/// process, made on first use. Not a pod name: it only has to differ between
/// two processes that are both alive.
pub fn this_server() -> Uuid {
    static ID: OnceLock<Uuid> = OnceLock::new();
    *ID.get_or_init(Uuid::new_v4)
}

/// Announcements that can wait for the sender at once. A burst past this is
/// dropped, and the TTL covers the rest.
pub const QUEUE_CAPACITY: usize = 1024;

/// A payload longer than this is sent as [`CacheDrop::All`]: Postgres refuses
/// one past 8000 bytes, and a slug is never near this.
const MAX_PAYLOAD_BYTES: usize = 7_000;

/// What a mutation dropped, in the terms the four `cache::invalidate_*`
/// functions take.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CacheDrop {
    /// One app by id, and the installs of it (`invalidate_..._for_app`).
    App(Uuid),
    /// One app by the slugs that key it (`invalidate_..._for`).
    AppSlug { org: String, app: String },
    /// Every app of one org, by its slug (`invalidate_..._for_org`).
    Org(String),
    /// Everything (`invalidate_app_resolution_cache`).
    All,
}

/// Why a payload is not a [`CacheDrop`] this build can read.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ParseError {
    #[error("not a cache drop payload")]
    Unreadable,
    #[error("cache drop payload version {0}, this build reads {WIRE_VERSION}")]
    Version(u8),
}

/// The wire form of a [`CacheDrop`], beside `v`.
#[derive(Serialize, Deserialize)]
#[serde(tag = "drop", rename_all = "snake_case")]
enum Body {
    App { app_id: Uuid },
    AppSlug { org: String, app: String },
    Org { org: String },
    All,
}

#[derive(Serialize)]
struct Envelope<'a> {
    v: u8,
    from: Uuid,
    #[serde(flatten)]
    body: &'a Body,
}

/// A payload's sender. A build from before payloads named one wrote none.
#[derive(Deserialize)]
struct Sender {
    #[serde(default)]
    from: Option<Uuid>,
}

#[derive(Deserialize)]
struct Version {
    v: u8,
}

impl From<&CacheDrop> for Body {
    fn from(drop: &CacheDrop) -> Self {
        match drop {
            CacheDrop::App(app_id) => Body::App { app_id: *app_id },
            CacheDrop::AppSlug { org, app } => Body::AppSlug {
                org: org.clone(),
                app: app.clone(),
            },
            CacheDrop::Org(org) => Body::Org { org: org.clone() },
            CacheDrop::All => Body::All,
        }
    }
}

impl From<Body> for CacheDrop {
    fn from(body: Body) -> Self {
        match body {
            Body::App { app_id } => CacheDrop::App(app_id),
            Body::AppSlug { org, app } => CacheDrop::AppSlug { org, app },
            Body::Org { org } => CacheDrop::Org(org),
            Body::All => CacheDrop::All,
        }
    }
}

impl CacheDrop {
    /// The `NOTIFY` payload this server sends:
    /// `{"v":1,"from":"<this server>","drop":"org","org":"acme"}`. One too
    /// long for Postgres is [`CacheDrop::All`].
    pub fn payload(&self) -> String {
        self.payload_from(this_server())
    }

    /// [`Self::payload`] as `from` would send it. `from` is a field a reader
    /// may ignore, so a build that knows no senders still reads the drop.
    pub fn payload_from(&self, from: Uuid) -> String {
        let write = |drop: &CacheDrop| {
            serde_json::to_string(&Envelope {
                v: WIRE_VERSION,
                from,
                body: &Body::from(drop),
            })
            .unwrap_or_default()
        };
        let payload = write(self);
        if payload.is_empty() || payload.len() > MAX_PAYLOAD_BYTES {
            return write(&CacheDrop::All);
        }
        payload
    }

    /// Read a payload [`Self::payload`] wrote. A version this build does not
    /// write is refused, whatever else it says.
    pub fn parse(payload: &str) -> Result<Self, ParseError> {
        let Version { v } = serde_json::from_str(payload).map_err(|_| ParseError::Unreadable)?;
        if v != WIRE_VERSION {
            return Err(ParseError::Version(v));
        }
        serde_json::from_str::<Body>(payload)
            .map(CacheDrop::from)
            .map_err(|_| ParseError::Unreadable)
    }

    /// Did `server` send `payload`? Never for one that names no sender or
    /// cannot be read: those are applied, since nothing says they were.
    pub fn sent_by(payload: &str, server: Uuid) -> bool {
        serde_json::from_str::<Sender>(payload).is_ok_and(|s| s.from == Some(server))
    }

    /// What to apply for a payload read off the channel: the drop it names, or
    /// everything when it cannot be read, since anything may be stale.
    pub fn from_payload_or_all(payload: &str) -> Self {
        Self::parse(payload).unwrap_or_else(|e| {
            tracing::debug!(error = %e, "app cache drop unreadable; dropping everything");
            CacheDrop::All
        })
    }
}

/// What happened to one announcement on this side of the wire; the composition
/// root counts them (this crate names no telemetry), through [`set_observer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Sent as a `NOTIFY`.
    Sent,
    /// The `NOTIFY` failed; the other servers wait out the TTL.
    Failed,
    /// Never left this process: queued before the sender started, or the queue
    /// was full.
    Dropped,
}

/// Where outcomes go.
pub type Observer = fn(Outcome);

static OBSERVER: OnceLock<Observer> = OnceLock::new();

/// Count every [`Outcome`] with `observer`. The first call wins.
pub fn set_observer(observer: Observer) {
    let _ = OBSERVER.set(observer);
}

pub(crate) fn record(outcome: Outcome) {
    if let Some(observer) = OBSERVER.get() {
        observer(outcome);
    }
}

static QUEUE: OnceLock<mpsc::Sender<CacheDrop>> = OnceLock::new();
static DROPPED: AtomicU64 = AtomicU64::new(0);

/// Open this process's announcement queue and hand back its receiving end,
/// for the sender (`planes::app_cache_notify::spawn`). The first call wins; a
/// later one gets `None`.
pub fn install() -> Option<mpsc::Receiver<CacheDrop>> {
    let (tx, rx) = mpsc::channel(QUEUE_CAPACITY);
    QUEUE.set(tx).ok()?;
    Some(rx)
}

/// Queue `drop` for the other servers. Never blocks and never fails: before
/// [`install`], with the queue full or the sender gone, it is counted as
/// dropped and the 60 s TTL covers the other servers.
pub(crate) fn announce(drop: CacheDrop) {
    let queued = QUEUE.get().is_some_and(|tx| tx.try_send(drop).is_ok());
    if !queued {
        DROPPED.fetch_add(1, Ordering::Relaxed);
        record(Outcome::Dropped);
    }
}

/// How many announcements this process dropped since it started.
pub fn dropped_count() -> u64 {
    DROPPED.load(Ordering::Relaxed)
}

/// Apply a drop another server announced: on this server only. Reaches the
/// `cache::drop_local_*` functions, which announce nothing.
pub fn apply(drop: &CacheDrop) {
    use crate::cache::{drop_local_all, drop_local_app, drop_local_app_slug, drop_local_org};
    match drop {
        CacheDrop::App(app_id) => drop_local_app(*app_id),
        CacheDrop::AppSlug { org, app } => drop_local_app_slug(org, app),
        CacheDrop::Org(org) => drop_local_org(org),
        CacheDrop::All => drop_local_all(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::cache::{
        ResolvedApp, cached_app_resolution, invalidate_app_resolution_cache,
        invalidate_app_resolution_cache_for, invalidate_app_resolution_cache_for_app,
        invalidate_app_resolution_cache_for_org, set_cached_app_resolution,
    };

    fn variants() -> Vec<CacheDrop> {
        vec![
            CacheDrop::App(Uuid::new_v4()),
            CacheDrop::AppSlug {
                org: "acme".into(),
                app: "sales".into(),
            },
            CacheDrop::Org("acme".into()),
            CacheDrop::All,
        ]
    }

    #[test]
    fn every_variant_round_trips_through_its_payload() {
        for drop in variants() {
            assert_eq!(
                CacheDrop::parse(&drop.payload()),
                Ok(drop.clone()),
                "{drop:?}"
            );
        }
        let from = Uuid::from_u128(7);
        assert_eq!(
            CacheDrop::Org("acme".into()).payload_from(from),
            r#"{"v":1,"from":"00000000-0000-0000-0000-000000000007","drop":"org","org":"acme"}"#
        );
    }

    /// A payload says who sent it, and only that server reads it as its own. One
    /// from a build that named no sender, or one nobody can read, is nobody's:
    /// it is applied.
    #[test]
    fn a_payload_is_its_senders_and_nobody_elses() {
        let (me, other) = (this_server(), Uuid::new_v4());
        assert_eq!(this_server(), me, "one id for the life of the process");
        for drop in variants() {
            let mine = drop.payload();
            assert!(CacheDrop::sent_by(&mine, me), "{mine}");
            assert!(!CacheDrop::sent_by(&mine, other), "{mine}");
            assert!(!CacheDrop::sent_by(&drop.payload_from(other), me));
        }
        let unsigned = r#"{"v":1,"drop":"org","org":"acme"}"#;
        assert_eq!(
            CacheDrop::parse(unsigned),
            Ok(CacheDrop::Org("acme".into())),
            "a payload with no sender still reads"
        );
        for payload in [unsigned, "", "nope", r#"{"v":1,"from":"me","drop":"all"}"#] {
            assert!(!CacheDrop::sent_by(payload, me), "{payload}");
        }
    }

    #[test]
    fn an_unknown_version_or_shape_is_refused() {
        assert_eq!(
            CacheDrop::parse(r#"{"v":2,"drop":"all"}"#),
            Err(ParseError::Version(2))
        );
        for payload in [
            "",
            "nope",
            "{}",
            r#"{"v":1}"#,
            r#"{"v":1,"drop":"mystery"}"#,
        ] {
            assert_eq!(
                CacheDrop::parse(payload),
                Err(ParseError::Unreadable),
                "{payload}"
            );
            assert_eq!(CacheDrop::from_payload_or_all(payload), CacheDrop::All);
        }
    }

    #[test]
    fn an_oversized_payload_is_sent_as_all() {
        let long = CacheDrop::Org("x".repeat(MAX_PAYLOAD_BYTES + 1));
        assert_eq!(CacheDrop::parse(&long.payload()), Ok(CacheDrop::All));
    }

    /// The queue the tests read. Under nextest each test is its own process;
    /// under a shared one the first test installs it and every test reads it
    /// through the lock, each looking only for its own unique identifiers.
    fn queue() -> &'static Mutex<mpsc::Receiver<CacheDrop>> {
        static RX: OnceLock<Mutex<mpsc::Receiver<CacheDrop>>> = OnceLock::new();
        RX.get_or_init(|| Mutex::new(install().expect("the first install in this process")))
    }

    /// What is queued now.
    fn queued() -> Vec<CacheDrop> {
        let mut rx = queue().lock().unwrap();
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    fn resolved(org: &str) -> ResolvedApp {
        crate::cache::tests::resolved(org)
    }

    /// Before `install` an announcement is dropped and counted, not queued,
    /// and the caller does not notice. Run on a fresh process under nextest.
    #[test]
    fn an_announcement_before_install_is_dropped_and_counted() {
        if QUEUE.get().is_some() {
            return; // another test in this process installed the queue
        }
        static OBSERVED: AtomicU64 = AtomicU64::new(0);
        set_observer(|outcome| {
            assert_eq!(outcome, Outcome::Dropped);
            OBSERVED.fetch_add(1, Ordering::Relaxed);
        });
        let before = dropped_count();
        announce(CacheDrop::All);
        assert_eq!(dropped_count(), before + 1);
        assert_eq!(
            OBSERVED.load(Ordering::Relaxed),
            1,
            "counted for the metric"
        );
    }

    #[test]
    fn a_full_queue_drops_without_blocking() {
        let _ = queue();
        let before = dropped_count();
        for _ in 0..QUEUE_CAPACITY + 10 {
            announce(CacheDrop::Org(format!("full-{}", Uuid::new_v4())));
        }
        assert!(dropped_count() >= before + 10, "the overflow is counted");
        assert!(queued().len() <= QUEUE_CAPACITY);
    }

    #[test]
    fn each_invalidate_function_drops_locally_and_announces_once() {
        let _ = queue();
        let org = format!("acme-{}", Uuid::new_v4());
        let sales = resolved(&org);
        let sales_id = sales.app.id;
        set_cached_app_resolution(&org, "sales", sales);
        set_cached_app_resolution(&org, "ops", resolved(&org));
        let id = Uuid::new_v4();
        let _ = queued();

        invalidate_app_resolution_cache_for(&org, "sales");
        assert!(
            cached_app_resolution(&org, "sales").is_none(),
            "dropped here"
        );
        invalidate_app_resolution_cache_for_app(sales_id);
        invalidate_app_resolution_cache_for_app(id);
        invalidate_app_resolution_cache_for_org(&org);
        assert!(cached_app_resolution(&org, "ops").is_none(), "dropped here");

        let mine: Vec<_> = queued()
            .into_iter()
            .filter(|d| match d {
                CacheDrop::AppSlug { org: o, .. } | CacheDrop::Org(o) => *o == org,
                CacheDrop::App(a) => *a == sales_id || *a == id,
                CacheDrop::All => true,
            })
            .collect();
        let count = |f: fn(&CacheDrop) -> bool| mine.iter().filter(|d| f(d)).count();
        assert_eq!(count(|d| matches!(d, CacheDrop::AppSlug { .. })), 1);
        assert_eq!(count(|d| matches!(d, CacheDrop::App(_))), 2);
        assert_eq!(count(|d| matches!(d, CacheDrop::Org(_))), 1);
    }

    /// The wholesale drop empties this server's map and tells no one: sent,
    /// every publish anywhere would empty every server's. Its callers name the
    /// app instead, which drops nothing here. Each test is its own process
    /// under nextest, so nothing else queues meanwhile.
    #[test]
    fn the_wholesale_drop_stays_here_and_its_caller_names_the_app() {
        let _ = queue();
        let org = format!("acme-{}", Uuid::new_v4());
        let sales = resolved(&org);
        let sales_id = sales.app.id;
        set_cached_app_resolution(&org, "sales", sales);
        let _ = queued();

        invalidate_app_resolution_cache();
        assert!(cached_app_resolution(&org, "sales").is_none());
        assert_eq!(queued(), [], "the wholesale drop was announced");

        set_cached_app_resolution(&org, "ops", resolved(&org));
        crate::cache::announce_app_changed(sales_id);
        assert_eq!(queued(), [CacheDrop::App(sales_id)]);
        assert!(
            cached_app_resolution(&org, "ops").is_some(),
            "naming an app to the others drops nothing here"
        );
    }

    /// The loop-prevention property: what the listener runs on a heard drop
    /// drops locally and queues nothing, for every variant.
    #[test]
    fn apply_drops_locally_and_announces_nothing() {
        let _ = queue();
        let org = format!("acme-{}", Uuid::new_v4());
        let app_id = Uuid::new_v4();
        let _ = queued();
        let heard = [
            CacheDrop::App(app_id),
            CacheDrop::AppSlug {
                org: org.clone(),
                app: "sales".into(),
            },
            CacheDrop::Org(org.clone()),
            CacheDrop::All,
        ];
        for drop in heard {
            set_cached_app_resolution(&org, "sales", resolved_with(&org, app_id));
            apply(&drop);
            assert!(
                cached_app_resolution(&org, "sales").is_none(),
                "{drop:?} dropped here"
            );
        }
        assert!(
            queued().is_empty(),
            "apply announced a drop it had only heard"
        );
    }

    fn resolved_with(org: &str, app_id: Uuid) -> ResolvedApp {
        let mut r = resolved(org);
        r.app.id = app_id;
        r.serving.app_id = app_id;
        r
    }
}
