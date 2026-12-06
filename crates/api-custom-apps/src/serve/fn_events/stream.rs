//! One `__oxy/fn-events` stream, as the events it yields — `open`, `reset`
//! after a reconnect, then `invalidate` and `reset` as they come — and their
//! SSE framing (`read_plane::wire`).
//!
//! A stream ends, for the browser to reconnect, when the process shuts down,
//! after [`LIFETIME`], or when it fell [`super::bus::SUBSCRIBER_BUFFER`]
//! behind. A reconnect carries `Last-Event-ID`, and a stream opened with one
//! starts with `reset`: whatever was sent in between is lost.

use std::collections::{BTreeSet, VecDeque};
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::http::{HeaderValue, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use oxy_custom_apps_data::read_plane_tag::dep_tag;
use oxy_shared::read_plane::{INVALIDATION_VERSION, Invalidation, RelationKey, Scope};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::bus;
use super::listener::Link;
use crate::custom_apps_functions::read_plane::wire::{self, InvalidateEvent};

/// How often an idle stream sends a comment, so proxies and clients keep it.
pub const KEEP_ALIVE: Duration = Duration::from_secs(15);
/// How long one stream lasts before the browser reconnects: a session that
/// ended is not told invalidations for longer than this.
pub const LIFETIME: Duration = Duration::from_secs(60 * 60);

/// What a stream is of: one app's environment, and the key its tags are
/// made with. No `Debug`: the key is a secret.
#[derive(Clone)]
pub struct Target {
    pub app_id: Uuid,
    /// The app's project: its invalidations are this stream's.
    pub project_id: Uuid,
    /// The environment's name: `production`, `staging` or `dev-<handle>`.
    pub environment: String,
    /// The org's tag key (`read_plane_tag::tag_key`).
    pub key: [u8; 32],
}

/// One event before framing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Out {
    Open,
    Invalidate(InvalidateEvent),
    Reset,
}

impl Out {
    pub fn name(&self) -> &'static str {
        match self {
            Out::Open => wire::EVENT_OPEN,
            Out::Invalidate(_) => wire::EVENT_INVALIDATE,
            Out::Reset => wire::EVENT_RESET,
        }
    }

    pub fn data(&self) -> String {
        match self {
            Out::Invalidate(event) => serde_json::to_string(event).unwrap_or_default(),
            Out::Open | Out::Reset => "{}".to_string(),
        }
    }
}

fn everything() -> InvalidateEvent {
    InvalidateEvent {
        tags: Vec::new(),
        all: true,
    }
}

/// A key that stands for more than one relation: no single tag names it.
fn wildcard(r: &RelationKey) -> bool {
    r.schema.is_none() || r.table.is_none()
}

/// What an invalidation says to `target`: the tags of its relations, as this
/// app and environment name them, sorted; or `all` for the project, a lake
/// range whose tables are unknown, a wildcard, more than
/// [`wire::MAX_DEP_TAGS`] tags, or a version this build does not write.
/// `None` for another project's, or one naming no relation.
pub fn invalidate_event(target: &Target, i: &Invalidation) -> Option<InvalidateEvent> {
    if i.project_id != target.project_id {
        return None;
    }
    let keys = match &i.scope {
        _ if i.v != INVALIDATION_VERSION => return Some(everything()),
        Scope::Relations(keys)
        | Scope::Lake {
            changed: Some(keys),
            ..
        } => keys,
        Scope::Project | Scope::Lake { changed: None, .. } => return Some(everything()),
    };
    if keys.is_empty() {
        return None;
    }
    if keys.iter().any(wildcard) {
        return Some(everything());
    }
    let tags: BTreeSet<String> = keys
        .iter()
        .map(|r| dep_tag(&target.key, target.app_id, &target.environment, r))
        .collect();
    if tags.len() > wire::MAX_DEP_TAGS {
        return Some(everything());
    }
    Some(InvalidateEvent {
        tags: tags.into_iter().collect(),
        all: false,
    })
}

/// A live stream.
pub struct FnEvents {
    target: Target,
    rx: mpsc::Receiver<Arc<Invalidation>>,
    link: watch::Receiver<Link>,
    epoch: u64,
    link_open: bool,
    pending: VecDeque<Out>,
    deadline: tokio::time::Instant,
    shutdown: CancellationToken,
}

impl FnEvents {
    /// Subscribe as of the listener's current attach. `resumed`: the request
    /// carried `Last-Event-ID`, so the browser may have missed invalidations.
    pub fn open(
        target: Target,
        mut link: watch::Receiver<Link>,
        resumed: bool,
        shutdown: CancellationToken,
    ) -> Self {
        let rx = bus::subscribe(target.project_id);
        let epoch = link.borrow_and_update().epoch;
        let mut pending = VecDeque::from([Out::Open]);
        if resumed {
            pending.push_back(Out::Reset);
        }
        Self {
            target,
            rx,
            link,
            epoch,
            link_open: true,
            pending,
            deadline: tokio::time::Instant::now() + LIFETIME,
            shutdown,
        }
    }

    /// The next event, or `None` once the stream has ended.
    pub async fn next(&mut self) -> Option<Out> {
        if let Some(out) = self.pending.pop_front() {
            return Some(out);
        }
        loop {
            tokio::select! {
                biased;
                _ = self.shutdown.cancelled() => return None,
                _ = tokio::time::sleep_until(self.deadline) => return None,
                changed = self.link.changed(), if self.link_open => {
                    if let Some(out) = self.relinked(changed.is_ok()) {
                        return Some(out);
                    }
                }
                received = self.rx.recv() => {
                    let i = received?;
                    if let Some(event) = invalidate_event(&self.target, &i) {
                        return Some(Out::Invalidate(event));
                    }
                }
            }
        }
    }

    /// The link moved: `reset` when its epoch did, as anything sent while it
    /// was away may have been missed.
    fn relinked(&mut self, open: bool) -> Option<Out> {
        if !open {
            self.link_open = false;
            return None;
        }
        let epoch = self.link.borrow_and_update().epoch;
        if epoch == self.epoch {
            return None;
        }
        self.epoch = epoch;
        Some(Out::Reset)
    }

    /// The stream as an SSE response: never cached, never buffered by a
    /// proxy (`X-Accel-Buffering: no`), never compressed (the custom-app
    /// tree's compression skips `text/event-stream`). Each event has an id,
    /// so the browser's reconnect says it is one.
    pub fn into_sse(self) -> Response {
        let stream = futures::stream::unfold((self, 0u64), |(mut events, id)| async move {
            let out = events.next().await?;
            let id = id + 1;
            let event = Event::default()
                .event(out.name())
                .id(id.to_string())
                .data(out.data());
            Some((Ok::<_, Infallible>(event), (events, id)))
        });
        let mut response = Sse::new(stream)
            .keep_alive(KeepAlive::new().interval(KEEP_ALIVE))
            .into_response();
        let headers = response.headers_mut();
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
        response
    }
}

#[cfg(test)]
mod tests {
    use oxy_shared::read_plane::Plane;

    use super::*;

    fn target() -> Target {
        Target {
            app_id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            environment: "production".into(),
            key: [7; 32],
        }
    }

    fn invalidation(project_id: Uuid, scope: Scope) -> Invalidation {
        Invalidation {
            v: INVALIDATION_VERSION,
            project_id,
            source: "function".into(),
            scope,
        }
    }

    fn orders() -> RelationKey {
        RelationKey::new(Plane::Oltp, "production", Some("app"), Some("orders"))
    }

    /// Relations become this app's tags for them, sorted and once each.
    #[test]
    fn relations_are_this_apps_tags() {
        let t = target();
        let lines = RelationKey::new(Plane::Oltp, "production", Some("app"), Some("lines"));
        let i = invalidation(
            t.project_id,
            Scope::Relations(vec![orders(), lines.clone(), orders()]),
        );
        let event = invalidate_event(&t, &i).unwrap();
        let mut expected: Vec<String> = [orders(), lines]
            .iter()
            .map(|r| dep_tag(&t.key, t.app_id, "production", r))
            .collect();
        expected.sort();
        assert_eq!(
            event,
            InvalidateEvent {
                tags: expected,
                all: false
            }
        );

        // The same relation is another tag in another app or environment.
        let other_app = Target {
            app_id: Uuid::new_v4(),
            ..t.clone()
        };
        let staging = Target {
            environment: "staging".into(),
            ..t.clone()
        };
        let tag = |t: &Target| invalidate_event(t, &i).unwrap().tags;
        assert!(tag(&other_app).iter().all(|x| !event.tags.contains(x)));
        assert!(tag(&staging).iter().all(|x| !event.tags.contains(x)));
    }

    /// Another project's invalidation says nothing; an empty one neither.
    #[test]
    fn another_project_or_no_relation_says_nothing() {
        let t = target();
        let mine = Scope::Relations(vec![orders()]);
        assert_eq!(
            invalidate_event(&t, &invalidation(Uuid::new_v4(), mine)),
            None
        );
        let empty = invalidation(t.project_id, Scope::Relations(Vec::new()));
        assert_eq!(invalidate_event(&t, &empty), None);
    }

    /// Whatever no list of tags can name is `all`.
    #[test]
    fn what_no_tag_names_is_all() {
        let t = target();
        let p = t.project_id;
        let many: Vec<RelationKey> = (0..=wire::MAX_DEP_TAGS)
            .map(|n| RelationKey::new(Plane::Lake, "lake", Some("s"), Some(&format!("t{n}"))))
            .collect();
        let mut newer = invalidation(p, Scope::Relations(vec![orders()]));
        newer.v = INVALIDATION_VERSION + 1;
        for i in [
            invalidation(p, Scope::Project),
            invalidation(
                p,
                Scope::Lake {
                    since: 1,
                    newest: 2,
                    changed: None,
                },
            ),
            invalidation(
                p,
                Scope::Relations(vec![RelationKey::new(
                    Plane::Oltp,
                    "production",
                    Some("app"),
                    None,
                )]),
            ),
            invalidation(p, Scope::Relations(many)),
            newer,
        ] {
            assert_eq!(invalidate_event(&t, &i), Some(everything()), "{i:?}");
        }
        let lake = invalidation(
            p,
            Scope::Lake {
                since: 1,
                newest: 2,
                changed: Some(vec![orders()]),
            },
        );
        assert!(!invalidate_event(&t, &lake).unwrap().all);
    }

    /// `open` first; `reset` after it on a reconnect; then what arrives.
    #[tokio::test]
    async fn a_stream_opens_then_relays_its_project() {
        let t = target();
        let (link_tx, link_rx) = watch::channel(Link {
            attached: true,
            epoch: 1,
        });
        let mut resumed =
            FnEvents::open(t.clone(), link_rx.clone(), true, CancellationToken::new());
        assert_eq!(resumed.next().await, Some(Out::Open));
        assert_eq!(resumed.next().await, Some(Out::Reset));

        let mut fresh = FnEvents::open(t.clone(), link_rx, false, CancellationToken::new());
        assert_eq!(fresh.next().await, Some(Out::Open));
        bus::deliver(&invalidation(Uuid::new_v4(), Scope::Project));
        bus::deliver(&invalidation(t.project_id, Scope::Project));
        assert_eq!(fresh.next().await, Some(Out::Invalidate(everything())));

        // A detach says nothing; the attach after it says `reset`.
        link_tx.send_modify(|l| l.attached = false);
        link_tx.send_modify(|l| {
            l.attached = true;
            l.epoch += 1;
        });
        assert_eq!(fresh.next().await, Some(Out::Reset));
    }

    /// Shutdown ends the stream.
    #[tokio::test]
    async fn shutdown_ends_a_stream() {
        let (_link_tx, link_rx) = watch::channel(Link {
            attached: true,
            epoch: 1,
        });
        let shutdown = CancellationToken::new();
        let mut events = FnEvents::open(target(), link_rx, false, shutdown.clone());
        assert_eq!(events.next().await, Some(Out::Open));
        shutdown.cancel();
        assert_eq!(events.next().await, None);
    }
}
