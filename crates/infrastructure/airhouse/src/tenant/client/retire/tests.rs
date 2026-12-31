//! Each client here has a real socket to a small server that signs it in, so
//! "closed" means the server saw the connection end.

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{OnceCell, oneshot};
use uuid::Uuid;

use super::super::{Endpoint, TenantClient, UserRole};
use super::*;

/// A connected client, and a receiver that resolves when the server sees its
/// connection close.
async fn connected() -> (Arc<TenantClient>, oneshot::Receiver<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (closed_tx, closed) = oneshot::channel();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let len = socket.read_u32().await.unwrap() as usize;
        let mut startup = vec![0; len - 4];
        socket.read_exact(&mut startup).await.unwrap();
        // AuthenticationOk, then ReadyForQuery.
        socket.write_all(b"R\0\0\0\x08\0\0\0\0").await.unwrap();
        socket.write_all(b"Z\0\0\0\x05I").await.unwrap();
        let mut rest = Vec::new();
        let _ = socket.read_to_end(&mut rest).await;
        let _ = closed_tx.send(());
    });

    let client = TenantClient::open(Endpoint {
        host: "127.0.0.1".into(),
        port,
        insecure: true,
        get_credentials: Arc::new(|| Box::pin(async { Ok(("u".into(), "p".into(), "t".into())) })),
    })
    .await
    .expect("connect");
    (Arc::new(client), closed)
}

/// A registry whose only reference to `client` is its own.
fn registry_of(client: Arc<TenantClient>) -> HashMap<Key, Cell> {
    let key = (Uuid::nil(), UserRole::Reader, "test");
    HashMap::from([(key, Arc::new(OnceCell::new_with(Some(client))))])
}

/// Set the client's opening and last use this far in the past.
fn aged(mut client: Arc<TenantClient>, opened: Duration, used: Duration) -> Arc<TenantClient> {
    let now = Instant::now();
    Arc::get_mut(&mut client).expect("sole holder").usage = Usage {
        opened: now.checked_sub(opened).expect("clock"),
        last_used: Mutex::new(now.checked_sub(used).expect("clock")),
    };
    client
}

async fn assert_closes(closed: oneshot::Receiver<()>) {
    tokio::time::timeout(Duration::from_secs(5), closed)
        .await
        .expect("the server should see the connection close")
        .unwrap();
}

#[tokio::test]
async fn an_idle_client_is_closed() {
    let (client, closed) = connected().await;
    let mut clients = registry_of(aged(client, IDLE_LIMIT, IDLE_LIMIT));

    assert_eq!(sweep(&mut clients), 1);

    assert_closes(closed).await;
}

/// The compliance reader runs every minute, so it is never idle.
#[tokio::test]
async fn a_busy_client_is_closed_once_it_is_too_old() {
    let (client, closed) = connected().await;
    let mut clients = registry_of(aged(client, MAX_AGE, Duration::ZERO));

    assert_eq!(sweep(&mut clients), 1);

    assert_closes(closed).await;
}

#[tokio::test]
async fn a_recently_used_client_stays_open() {
    let (client, mut closed) = connected().await;
    let mut clients = registry_of(aged(client, IDLE_LIMIT * 2, IDLE_LIMIT / 2));

    assert_eq!(sweep(&mut clients), 0);

    assert_eq!(clients.len(), 1);
    assert!(closed.try_recv().is_err(), "the connection must stay open");
}

/// A long statement can outlast both limits.
#[tokio::test]
async fn a_client_a_caller_holds_is_left_until_it_lets_go() {
    let (client, closed) = connected().await;
    let client = aged(client, MAX_AGE, IDLE_LIMIT);
    let mut clients = registry_of(Arc::clone(&client));

    assert_eq!(sweep(&mut clients), 0);
    assert!(client.is_live());

    drop(client);
    assert_eq!(sweep(&mut clients), 1);
    assert_closes(closed).await;
}

/// What a checkout does to a client past its maximum age: the registry lets go
/// first, and the caller still holding it keeps a working connection.
#[tokio::test]
async fn a_client_the_registry_let_go_of_closes_with_its_last_holder() {
    let (client, mut closed) = connected().await;
    let clients = registry_of(Arc::clone(&client));

    drop(clients);
    tokio::task::yield_now().await;
    assert!(client.is_live());
    assert!(closed.try_recv().is_err(), "the caller still holds it");

    drop(client);
    assert_closes(closed).await;
}
