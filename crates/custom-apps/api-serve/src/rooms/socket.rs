//! One connection: let in, read, written to, closed.
//!
//! The app's own gate has answered by the time [`open`] is called: whoever
//! gets here may open the app in this environment. It adds what a socket
//! needs beyond that:
//!
//! - **The page must be the app's own.** A browser sends its cookies with a
//!   WebSocket from any site and no CORS check stands in the way, so an
//!   `Origin` other than this host is refused.
//! - **An end.** The gate is asked once, at the start, so a connection lasts
//!   [`LIFETIME`] and the browser comes back through the gate. That is how
//!   long somebody whose access was taken away can stay.
//! - **A pace.** [`Pace`] bounds what one connection may say.

use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade, close_code};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tokio::sync::mpsc;
use tokio::time::Instant;
use uuid::Uuid;

use super::hub::{Frame, Full, Hub};
use super::process_hub;
use super::wire::{self, BadFrame, FromBrowser, MAX_FRAME_BYTES, Member, RoomKey, ToBrowser};
use crate::fn_events::listener;

/// How long one connection lasts before the browser comes back through the
/// app's gate.
pub const LIFETIME: Duration = Duration::from_secs(15 * 60);
/// How often an open connection is pinged. The load balancer drops one that
/// carried nothing for 300 s.
pub const PING_EVERY: Duration = Duration::from_secs(20);
/// How long a browser may say nothing, not even a pong.
pub const SILENT_AFTER: Duration = Duration::from_secs(50);
/// How long one write may take.
const WRITE_WITHIN: Duration = Duration::from_secs(10);
/// How long a new connection waits for this process to hear the others.
const ATTACH_WITHIN: Duration = Duration::from_secs(5);

/// Frames a second one connection may send, and how many it may save up.
pub const PER_SECOND: f64 = 20.0;
pub const BURST: f64 = 60.0;

/// Why a connection ends, as its close code says it. A browser comes back
/// after any of them but [`close_code::POLICY`].
type End = (u16, &'static str);

const BYE: End = (close_code::AWAY, "come back");
const BEHIND: End = (close_code::AGAIN, "fell behind");
const GONE: End = (close_code::AWAY, "no answer");
/// The SDK reads this reason (`room-link.ts`): it comes back from this one, and from no other 1008.
const TOO_FAST: End = (close_code::POLICY, "too many messages");
const TOO_LARGE: End = (close_code::SIZE, "message too large");
const UNREADABLE: End = (close_code::POLICY, "unreadable message");

/// Who is asking, and for what, as the gate resolved it.
pub struct Visitor<'a> {
    pub app: &'a entity::apps::Model,
    pub environment: String,
    pub user: Uuid,
    pub name: &'a str,
}

/// Answer `GET __oxy/rooms/<room>`. `404` while the app's org does not have
/// rooms, so the path does not say the feature exists.
pub async fn open(
    who: Visitor<'_>,
    room: &str,
    headers: &HeaderMap,
    upgrade: Option<WebSocketUpgrade>,
) -> Response {
    let on = oxy_feature_flags::is_enabled_for(
        oxy_feature_flags::APP_ROOMS,
        &oxy_feature_flags::FlagContext::org(who.app.org_id),
    );
    if !on || !wire::is_room_name(room) {
        return crate::client::reserved_not_found();
    }
    let Some(upgrade) = upgrade else {
        return refused(StatusCode::UPGRADE_REQUIRED, "websocket_required");
    };
    if !same_origin(headers, &crate::headers::base_url(headers)) {
        return refused(StatusCode::FORBIDDEN, "origin_refused");
    }
    if let Err(e) = listener::attached(ATTACH_WITHIN).await {
        // Somebody let in now would not see the people on other servers.
        tracing::warn!(app_id = %who.app.id, error = %e, "rooms: not listening");
        return refused(StatusCode::SERVICE_UNAVAILABLE, "rooms_unavailable");
    }
    let key = RoomKey {
        app: who.app.id,
        env: who.environment,
        room: room.to_string(),
    };
    let member = Member::new(who.user, who.name);
    let id = member.id;
    let shutdown = listener::shutdown_signal();
    // Seated before the upgrade, so a full room is an ordinary answer. A
    // browser that never finishes the upgrade drops the closure, and `Seat`
    // gives the place back.
    let hub: &'static Hub = process_hub();
    let rx = match hub.join(&key, member) {
        Ok(rx) => rx,
        Err(Full::Room) => return refused(StatusCode::CONFLICT, "room_full"),
        Err(Full::Person) => return refused(StatusCode::CONFLICT, "too_many_connections"),
        Err(Full::Server) => return refused(StatusCode::SERVICE_UNAVAILABLE, "rooms_unavailable"),
    };
    let seat = Seat { hub, key, id };
    upgrade
        .max_message_size(MAX_FRAME_BYTES)
        .max_frame_size(MAX_FRAME_BYTES)
        .on_upgrade(move |socket| async move {
            run(socket, seat, rx, shutdown).await;
        })
}

fn refused(status: StatusCode, error: &'static str) -> Response {
    let body = axum::Json(serde_json::json!({ "error": error }));
    (status, [(header::CACHE_CONTROL, "no-store")], body).into_response()
}

/// Whether the request's `Origin` is `base`, the address the browser asked. A
/// request with none is not from a page: a browser always sends it here.
fn same_origin(headers: &HeaderMap, base: &str) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    origin.to_str().is_ok_and(|o| o.eq_ignore_ascii_case(base))
}

/// A place in a room, given back however the connection ends.
struct Seat {
    hub: &'static Hub,
    key: RoomKey,
    id: Uuid,
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.hub.leave(&self.key, self.id);
    }
}

/// How much one connection may still say.
struct Pace {
    left: f64,
    at: Instant,
}

impl Pace {
    fn new(now: Instant) -> Self {
        Self {
            left: BURST,
            at: now,
        }
    }

    fn allows(&mut self, now: Instant) -> bool {
        let earned = now.duration_since(self.at).as_secs_f64() * PER_SECOND;
        self.left = (self.left + earned).min(BURST);
        self.at = now;
        if self.left < 1.0 {
            return false;
        }
        self.left -= 1.0;
        true
    }
}

async fn run(
    mut socket: WebSocket,
    seat: Seat,
    mut rx: mpsc::Receiver<Frame>,
    shutdown: tokio_util::sync::CancellationToken,
) {
    let end = converse(&mut socket, &seat, &mut rx, &shutdown).await;
    drop(seat);
    if let Some((code, reason)) = end {
        let close = Message::Close(Some(CloseFrame {
            code,
            reason: reason.into(),
        }));
        let _ = tokio::time::timeout(WRITE_WITHIN, socket.send(close)).await;
    }
}

/// Carry frames both ways until something ends it; `None` when the browser
/// did.
async fn converse(
    socket: &mut WebSocket,
    seat: &Seat,
    rx: &mut mpsc::Receiver<Frame>,
    shutdown: &tokio_util::sync::CancellationToken,
) -> Option<End> {
    let start = Instant::now();
    let deadline = start + LIFETIME;
    let mut ping = tokio::time::interval_at(start + PING_EVERY, PING_EVERY);
    let mut pace = Pace::new(start);
    let mut heard = start;
    loop {
        let out = tokio::select! {
            _ = shutdown.cancelled() => return Some(BYE),
            _ = tokio::time::sleep_until(deadline) => return Some(BYE),
            _ = ping.tick() => {
                if heard.elapsed() > SILENT_AFTER {
                    return Some(GONE);
                }
                Message::Ping(Default::default())
            }
            frame = rx.recv() => match frame {
                Some(frame) => Message::Text((&*frame).into()),
                None => return Some(BEHIND),
            },
            said = socket.recv() => {
                heard = Instant::now();
                match said {
                    Some(Ok(message)) => match hear(seat, &mut pace, message) {
                        Ok(None) => continue,
                        Ok(Some(answer)) => answer,
                        Err(end) => return end,
                    },
                    // Gone, or a frame past the size limit.
                    Some(Err(_)) | None => return None,
                }
            }
        };
        match tokio::time::timeout(WRITE_WITHIN, socket.send(out)).await {
            Ok(Ok(())) => {}
            Ok(Err(_)) => return None,
            Err(_) => return Some(BEHIND),
        }
    }
}

/// One message from the browser, and what to answer it with.
fn hear(seat: &Seat, pace: &mut Pace, message: Message) -> Result<Option<Message>, Option<End>> {
    if matches!(message, Message::Close(_)) {
        return Err(None);
    }
    // Pings are paced too: each one costs an answer.
    if !matches!(message, Message::Pong(_)) && !pace.allows(Instant::now()) {
        return Err(Some(TOO_FAST));
    }
    let Message::Text(text) = message else {
        return match message {
            Message::Binary(_) => Err(Some(UNREADABLE)),
            _ => Ok(None),
        };
    };
    match wire::read_browser(&text) {
        Ok(FromBrowser::Ping { n }) => Ok(serde_json::to_string(&ToBrowser::Pong { n })
            .ok()
            .map(|text| Message::Text(text.into()))),
        Ok(frame) => {
            seat.hub.say(&seat.key, seat.id, frame);
            Ok(None)
        }
        Err(BadFrame::TooLarge) => Err(Some(TOO_LARGE)),
        Err(BadFrame::Unreadable) => Err(Some(UNREADABLE)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_apps_own_page_may_open_one() {
        let base = "https://app.example.com";
        let with = |origin: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::ORIGIN, origin.parse().unwrap());
            same_origin(&headers, base)
        };
        assert!(with("https://app.example.com"));
        assert!(same_origin(&HeaderMap::new(), base));
        for other in [
            "https://evil.example.com",
            "http://app.example.com",
            "https://app.example.com.evil.com",
            "https://app.example.com:8443",
            "null",
        ] {
            assert!(!with(other), "{other}");
        }
    }

    #[test]
    fn a_burst_is_allowed_and_then_the_steady_rate() {
        let start = Instant::now();
        let mut pace = Pace::new(start);
        let burst = (0..200).filter(|_| pace.allows(start)).count();
        assert_eq!(burst, BURST as usize);
        let later = start + Duration::from_secs(1);
        let second = (0..200).filter(|_| pace.allows(later)).count();
        assert_eq!(second, PER_SECOND as usize);
    }
}
