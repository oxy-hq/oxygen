//! The platform-reserved `__oxy/` namespace: which request in it is which
//! platform endpoint. Pure, so the routing table is testable without a
//! database, a build store or a request body (`reserved_tests`); the
//! dispatch that acts on it is `ServeContext::answer_reserved`.

/// The tail of a request path inside the platform-reserved namespace, or `None`
/// when the request is for the app's own files.
///
/// Case-insensitive on the prefix for the same reason `is_server_only_path` is:
/// a case-insensitive filesystem would otherwise resolve `__OXY/sw.js` to a real
/// object on one platform and not another.
pub(super) fn reserved_platform_path(rest: &str) -> Option<&str> {
    let trimmed = rest.trim_start_matches('/');
    let prefix = oxy_custom_apps::asset_manifest::RESERVED_PLATFORM_PREFIX;
    if trimmed.len() < prefix.len() {
        return None;
    }
    let (head, tail) = trimmed.split_at(prefix.len());
    head.eq_ignore_ascii_case(prefix).then_some(tail)
}

/// What a request inside the platform-reserved `__oxy/` namespace is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reserved<'a> {
    /// `GET __oxy/sw.js` — the platform service worker.
    ServiceWorker,
    /// `POST __oxy/beacon` — the client runtime's telemetry batch.
    Beacon,
    /// `GET __oxy/manifest.webmanifest` — the synthesised web app manifest.
    WebManifest,
    /// `GET __oxy/icon.svg` — the platform monogram, the icon every app has
    /// whether or not its author declared one.
    MonogramIcon,
    /// `GET __oxy/build` — the build this app serves now, polled by a
    /// long-open tab to notice a publish. See `live_build`.
    LiveBuild,
    /// The session recorder, the survey widget and what they post (`insights`).
    Insights(super::insights::InsightsPath),
    /// `GET __oxy/fn-events` — the read plane's invalidation stream (H6).
    /// See `fn_events`.
    FnEvents,
    /// `GET __oxy/rooms/<room>` — a realtime room's WebSocket; the room's name,
    /// not yet checked. See `rooms`.
    Room(&'a str),
    /// A platform object that lives *inside the build* rather than being
    /// synthesised here — today only the asset manifest. Falls through to the
    /// ordinary source dispatch.
    BuildObject,
    /// Anything else. 404, never a fall-through to the bundle: reserving the
    /// prefix is what stops an app serving its own file at a platform URL, and
    /// a miss that fell through would give one back.
    Unknown,
}

/// Classify one reserved-namespace request.
///
/// Method is part of the decision rather than checked afterwards: `POST
/// __oxy/sw.js` is not "the worker, wrong method", it is a request for something
/// that does not exist, and answering it the same way as any other unknown
/// reserved path keeps the surface from advertising which verbs it takes.
pub(super) fn classify_reserved<'a>(name: &'a str, method: &axum::http::Method) -> Reserved<'a> {
    let rooms = crate::rooms::wire::ROOMS_PATH
        .trim_start_matches(oxy_custom_apps::asset_manifest::RESERVED_PLATFORM_PREFIX);
    if let (Some(room), &axum::http::Method::GET) = (name.strip_prefix(rooms), method) {
        return Reserved::Room(room);
    }
    match super::insights::classify(name, method) {
        Some(path) => Reserved::Insights(path),
        None => classify_platform(name, method),
    }
}

/// [`classify_reserved`] for every name but a room and the session insights' own.
fn classify_platform(name: &str, method: &axum::http::Method) -> Reserved<'static> {
    let prefix = oxy_custom_apps::asset_manifest::RESERVED_PLATFORM_PREFIX;
    let sw = crate::client::SERVICE_WORKER_PATH.trim_start_matches(prefix);
    let beacon = crate::client::BEACON_PATH.trim_start_matches(prefix);
    let manifest = oxy_custom_apps::asset_manifest::ASSET_MANIFEST_PATH.trim_start_matches(prefix);
    let webmanifest = crate::client::WEB_MANIFEST_PATH.trim_start_matches(prefix);
    let monogram = crate::client::MONOGRAM_ICON_PATH.trim_start_matches(prefix);
    let live_build = crate::client::LIVE_BUILD_PATH.trim_start_matches(prefix);
    let fn_events =
        oxy_custom_apps_runtime::read_plane::wire::EVENTS_PATH.trim_start_matches(prefix);

    match (name, method) {
        (n, &axum::http::Method::GET) if n == sw => Reserved::ServiceWorker,
        (n, &axum::http::Method::POST) if n == beacon => Reserved::Beacon,
        (n, &axum::http::Method::GET) if n == webmanifest => Reserved::WebManifest,
        (n, &axum::http::Method::GET) if n == monogram => Reserved::MonogramIcon,
        (n, &axum::http::Method::GET) if n == live_build => Reserved::LiveBuild,
        (n, &axum::http::Method::GET) if n == fn_events => Reserved::FnEvents,
        (n, &axum::http::Method::GET) if n == manifest => Reserved::BuildObject,
        _ => Reserved::Unknown,
    }
}
