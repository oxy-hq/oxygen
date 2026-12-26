//! Realtime rooms: `GET …/__oxy/rooms/<room>`, a WebSocket through which the
//! people in one app see each other and send each other small messages
//! (`internal-docs/custom-app-rooms.md`).
//!
//! | Module | Holds |
//! | --- | --- |
//! | [`wire`] | the browser's frames, the servers' frames, and the limits |
//! | [`hub`] | who is in which room, in memory; no I/O |
//! | [`bus`] | the messenger between servers: the port, and `NOTIFY` behind it |
//! | [`socket`] | one connection: admission, reading, writing, closing |
//!
//! Nothing here is stored. A room is the people in it now; what must outlive
//! them is a record, written by a function through `ctx.oltp`.

pub mod bus;
pub mod hub;
pub mod socket;
pub mod wire;

use std::sync::{Arc, OnceLock};

use axum::body::Body;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{FromRequestParts, Request};
use axum::http::request::Parts;
use axum::response::Response;
use hub::Hub;

/// This process's rooms.
pub fn process_hub() -> &'static Arc<Hub> {
    static HUB: OnceLock<Arc<Hub>> = OnceLock::new();
    HUB.get_or_init(|| Arc::new(Hub::new(uuid::Uuid::new_v4())))
}

/// What a request carries past its head: its body, and its connection when the
/// browser asked for a WebSocket.
pub(crate) struct Incoming {
    pub(crate) body: Body,
    pub(crate) upgrade: Option<WebSocketUpgrade>,
}

/// `request` as its head and the rest. The upgrade is taken here, while the
/// connection is still part of the head; only a room uses it, and dropping it
/// leaves an ordinary request.
pub(crate) async fn split(request: Request) -> (Parts, Incoming) {
    let (mut parts, body) = request.into_parts();
    let upgrade = WebSocketUpgrade::from_request_parts(&mut parts, &())
        .await
        .ok();
    (parts, Incoming { body, upgrade })
}

/// Answer `GET __oxy/rooms/<room>` for a request the app's gate let in. The
/// platform checker and a monitor open pages with nobody there: no room.
pub(crate) async fn answer(
    ctx: &crate::ServeContext,
    room: &str,
    upgrade: Option<WebSocketUpgrade>,
) -> Response {
    if !ctx.records_visits() {
        return crate::client::reserved_not_found();
    }
    let who = socket::Visitor {
        app: &ctx.request.app,
        environment: ctx.environment.name(),
        user: ctx.request.user.id,
        name: &ctx.request.user.name,
    };
    socket::open(who, room, &ctx.headers, upgrade).await
}
