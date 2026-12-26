//! Realtime rooms (`__oxy/rooms/<room>`) over real sockets and the test's own
//! Postgres: one person connects to this process through the real route, as a
//! browser would; another is on a second server, which is a second `Hub` with
//! a listener and a sender of its own, as another replica has. Everything
//! between the two goes through `NOTIFY`. Waits are on a frame arriving, never
//! on a duration.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::http::StatusCode;
use axum::routing::any;
use futures::{SinkExt, StreamExt};
use oxy_airconductor::router::TlsVerification;
use oxy_platform::db::{SslMode, listener_factory_from_env, listener_ssl_mode_from_env};
use oxy_server::custom_apps_serve_door::serve as custom_apps_serve;
use oxy_server::custom_apps_serve_door::serve::fn_events::listener::{self, Signal};
use oxy_server::custom_apps_serve_door::serve::rooms::hub::{Frame, Hub};
use oxy_server::custom_apps_serve_door::serve::rooms::wire::{
    FromBrowser, MAX_DATA_BYTES, Member, RoomKey, ToBrowser,
};
use oxy_server::custom_apps_serve_door::serve::rooms::{bus, process_hub};
use oxy_shared::feature_flags::APP_ROOMS;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::common::{APP_SLUG, examples_path, test_db};
use crate::custom_app_platform_runtime::{base, get, seeded_local_member};
use crate::read_plane_fanout::install_process_listener;

/// Long enough for anything that is coming.
const WITHIN: Duration = Duration::from_secs(10);

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// `app_rooms` on for `org`, as an admin's override does.
async fn turn_on(db: &DatabaseConnection, org: Uuid) {
    let targeting = json!({
        "enabled": true,
        "orgs": { org.to_string(): "on" },
        "fallthrough": { "type": "variant", "variant": "off" },
    });
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO feature_flags (key, enabled, updated_at, targeting) \
         VALUES ($1, false, now(), $2) \
         ON CONFLICT (key) DO UPDATE SET targeting = EXCLUDED.targeting, updated_at = now()",
        [APP_ROOMS.into(), targeting.into()],
    ))
    .await
    .expect("write the app_rooms override");
    oxy_feature_flags::cache::load_once(crate::oltp_changes_fixture::flag_db(db))
        .await
        .expect("load the flag cache");
}

/// The seeded app's id and its org's.
async fn seeded_app(db: &DatabaseConnection) -> (Uuid, Uuid) {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT a.id, a.org_id FROM apps a JOIN organizations o ON o.id = a.org_id \
             WHERE o.slug = 'local' AND a.slug = $1",
            [APP_SLUG.into()],
        ))
        .await
        .expect("read the seeded app")
        .expect("the seeded app");
    let id = |col: &str| row.try_get::<Uuid>("", col).expect(col);
    (id("id"), id("org_id"))
}

/// The serve route on a real port: an upgrade needs a real connection.
async fn serve() -> String {
    let router = Router::new()
        .route(
            "/customer-apps/{*path}",
            any(custom_apps_serve::serve_dispatch),
        )
        .with_state(crate::serve_state());
    let tcp = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let host = tcp.local_addr().expect("address").to_string();
    tokio::spawn(async move { axum::serve(tcp, router).await });
    host
}

async fn dial(host: &str, room: &str, origin: &str) -> Result<Socket, WsError> {
    let mut request = format!("ws://{host}{}/__oxy/rooms/{room}", base())
        .into_client_request()
        .expect("a request");
    request
        .headers_mut()
        .insert("origin", origin.parse().expect("an origin"));
    connect_async(request).await.map(|(socket, _)| socket)
}

fn refused_with(dialled: Result<Socket, WsError>) -> StatusCode {
    match dialled {
        Err(WsError::Http(response)) => {
            StatusCode::from_u16(response.status().as_u16()).expect("a status")
        }
        Err(e) => panic!("no answer: {e}"),
        Ok(_) => panic!("let in"),
    }
}

/// The next frame the platform said, past any ping.
async fn told(socket: &mut Socket) -> ToBrowser {
    loop {
        let message = timeout(WITHIN, socket.next())
            .await
            .expect("a frame in time")
            .expect("the socket is open")
            .expect("a frame");
        if let Message::Text(text) = message {
            return serde_json::from_str(&text).expect("a frame this build writes");
        }
    }
}

async fn say(socket: &mut Socket, frame: Value) {
    socket
        .send(Message::text(frame.to_string()))
        .await
        .expect("send");
}

/// Another replica: a hub that hears and says through Postgres alone.
struct OtherServer {
    hub: Arc<Hub>,
    shutdown: CancellationToken,
}

impl OtherServer {
    async fn start(db: &DatabaseConnection) -> Self {
        let hub = Arc::new(Hub::new(Uuid::new_v4()));
        let shutdown = CancellationToken::new();
        let (attached, mut wait) = mpsc::unbounded_channel();
        let verification = match listener_ssl_mode_from_env().expect("the pool's ssl mode") {
            SslMode::Require => TlsVerification::RequireNoVerify,
            SslMode::VerifyFull => TlsVerification::VerifyFull,
        };
        let hearing = hub.clone();
        listener::spawn_as(
            Uuid::new_v4(),
            listener_factory_from_env().expect("the listener's connection factory"),
            verification,
            shutdown.clone(),
            Arc::new(move |signal| match signal {
                Signal::Attached => {
                    hearing.reattached(Instant::now());
                    let _ = attached.send(());
                }
                Signal::Rooms(payload) => hearing.hear(&payload, Instant::now()),
                _ => {}
            }),
        );
        timeout(WITHIN, wait.recv()).await.expect("it attaches");
        bus::spawn(
            hub.clone(),
            Arc::new(bus::PgRoomBus(db.clone())),
            shutdown.clone(),
        );
        Self { hub, shutdown }
    }
}

impl Drop for OtherServer {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

async fn heard(rx: &mut mpsc::Receiver<Frame>) -> ToBrowser {
    let frame = timeout(WITHIN, rx.recv())
        .await
        .expect("a frame in time")
        .expect("still in the room");
    serde_json::from_str(&frame).expect("a frame this build writes")
}

/// Somebody in the browser and somebody on another server meet, talk both
/// ways, and part.
#[tokio::test]
async fn two_people_on_two_servers_share_a_room() {
    let db = seeded_local_member().await;
    let (app, org) = seeded_app(&db).await;
    turn_on(&db, org).await;
    install_process_listener();
    bus::spawn(
        process_hub().clone(),
        Arc::new(bus::PgRoomBus(db.clone())),
        CancellationToken::new(),
    );
    let other = OtherServer::start(&db).await;
    let host = serve().await;

    let mut ann = dial(&host, "lobby", &format!("http://{host}"))
        .await
        .expect("let in");
    let ToBrowser::Open {
        you: ann_id,
        members,
    } = told(&mut ann).await
    else {
        panic!("open is first");
    };
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].name, "Local User", "the session's name");
    say(&mut ann, json!({ "t": "state", "d": { "x": 1 } })).await;

    // Bo, on the other server, is told of Ann.
    let key = RoomKey {
        app,
        env: "production".into(),
        room: "lobby".into(),
    };
    let bo = Member::new(Uuid::new_v4(), "Bo");
    let mut at_other = other.hub.join(&key, bo.clone()).expect("room for Bo");
    assert!(matches!(heard(&mut at_other).await, ToBrowser::Open { .. }));
    let ToBrowser::Join { member } = heard(&mut at_other).await else {
        panic!("Ann was not introduced");
    };
    assert_eq!((member.id, member.user), (ann_id, members[0].user));
    if member.state.is_none() {
        // Introduced before her state was flushed: it follows.
        assert_eq!(
            heard(&mut at_other).await,
            ToBrowser::State {
                from: ann_id,
                d: json!({ "x": 1 })
            }
        );
    }
    assert_eq!(told(&mut ann).await, ToBrowser::Join { member: bo.clone() });

    // There and back, through Postgres both ways.
    let mut trips = Vec::new();
    for n in 0..20 {
        let sent = Instant::now();
        say(&mut ann, json!({ "t": "msg", "d": n })).await;
        assert_eq!(
            heard(&mut at_other).await,
            ToBrowser::Msg {
                from: ann_id,
                d: json!(n)
            }
        );
        let frame = FromBrowser::Msg { d: json!(n) };
        other.hub.say(&key, bo.id, frame);
        assert_eq!(
            told(&mut ann).await,
            ToBrowser::Msg {
                from: bo.id,
                d: json!(n)
            }
        );
        trips.push(sent.elapsed());
    }
    trips.sort();
    println!(
        "server to server and back: median {:?}, slowest {:?}",
        trips[10], trips[19]
    );

    // A ping is answered to the one who asked, and Bo never hears of it.
    say(&mut ann, json!({ "t": "ping", "n": 7 })).await;
    assert_eq!(told(&mut ann).await, ToBrowser::Pong { n: 7 });

    ann.close(None).await.expect("close");
    assert_eq!(heard(&mut at_other).await, ToBrowser::Leave { id: ann_id });
}

/// What keeps the wrong page, the wrong frame and the wrong org out.
#[tokio::test]
async fn a_room_refuses_what_is_not_the_apps_own() {
    let db = seeded_local_member().await;
    let (_, org) = seeded_app(&db).await;
    install_process_listener();
    let host = serve().await;
    let own = format!("http://{host}");

    let off = dial(&host, "lobby", &own).await;
    assert_eq!(refused_with(off), StatusCode::NOT_FOUND, "off for the org");
    turn_on(&db, org).await;

    let elsewhere = dial(&host, "lobby", "https://evil.example.com").await;
    assert_eq!(refused_with(elsewhere), StatusCode::FORBIDDEN);
    let odd = dial(&host, "a%20b", &own).await;
    assert_eq!(refused_with(odd), StatusCode::NOT_FOUND);
    let plain = get(&format!("{}/__oxy/rooms/lobby", base())).await;
    assert_eq!(plain.status, StatusCode::UPGRADE_REQUIRED);

    for bad in [
        json!({ "t": "msg", "d": "x".repeat(MAX_DATA_BYTES) }).to_string(),
        json!({ "t": "msg", "d": "x".repeat(MAX_DATA_BYTES * 4) }).to_string(),
        r#"{"t":"open","you":"me"}"#.to_string(),
    ] {
        let mut ann = dial(&host, "lobby", &own).await.expect("let in");
        assert!(matches!(told(&mut ann).await, ToBrowser::Open { .. }));
        ann.send(Message::text(bad)).await.expect("send");
        let end = timeout(WITHIN, ann.next()).await.expect("an end in time");
        assert!(
            !matches!(end, Some(Ok(Message::Text(_)))),
            "a bad frame was answered: {end:?}"
        );
    }
}

/// Somebody who may not open the app may not open its rooms.
#[tokio::test]
async fn a_room_is_behind_the_apps_own_gate() {
    let db = test_db().await;
    oxy_server::dev::seed::fixture::seed_demo(Some(examples_path()))
        .await
        .expect("seed");
    let (_, org) = seeded_app(&db).await;
    turn_on(&db, org).await;
    install_process_listener();
    let host = serve().await;
    let outsider = dial(&host, "lobby", &format!("http://{host}")).await;
    let status = refused_with(outsider);
    assert!(
        status.is_client_error() || status.is_redirection(),
        "{status}"
    );
}
