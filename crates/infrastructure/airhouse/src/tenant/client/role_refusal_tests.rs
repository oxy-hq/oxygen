//! A persistent client whose credential expires before its first statement.
//!
//! The server here answers as Airhouse does: the password is checked at
//! connect, the role is looked up on a session's first statement and kept after
//! that, and a credential with no role any more gets an `XX000` and a closed
//! socket (`context_for` and `role_refused_error` in airhouse-server).

use std::collections::HashSet;
use std::sync::Mutex as StdMutex;
use std::sync::atomic::AtomicUsize;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::*;

#[derive(Default)]
struct Server {
    /// Users whose credential has expired.
    expired: StdMutex<HashSet<String>>,
    /// Every statement that ran, with the user its session signed in as.
    ran: StdMutex<Vec<(String, String)>>,
}

impl Server {
    fn expire(&self, user: &str) {
        self.expired.lock().unwrap().insert(user.to_string());
    }

    fn ran(&self) -> Vec<(String, String)> {
        self.ran.lock().unwrap().clone()
    }

    async fn session(self: Arc<Self>, mut socket: TcpStream) -> std::io::Result<()> {
        let user = startup_user(&mut socket).await?;
        socket.write_all(b"R\0\0\0\x08\0\0\0\0").await?;
        socket.write_all(b"Z\0\0\0\x05I").await?;
        let mut has_role = false;
        while socket.read_u8().await? == b'Q' {
            let sql = body(&mut socket).await?;
            let sql = String::from_utf8_lossy(&sql[..sql.len() - 1]).into_owned();
            has_role |= !self.expired.lock().unwrap().contains(&user);
            if !has_role {
                let text = format!(
                    "airhouse: refusing to authorize user {user:?} on tenant \"t\" \u{2014} no \
                     role record for this user; reconnect to mint a fresh credential"
                );
                return socket.write_all(&error("XX000", &text)).await;
            }
            self.ran.lock().unwrap().push((user.clone(), sql.clone()));
            if sql == "FAIL" {
                socket
                    .write_all(&error("42501", "permission denied"))
                    .await?;
            } else {
                socket.write_all(b"C\0\0\0\x0dSELECT 1\0").await?;
            }
            socket.write_all(b"Z\0\0\0\x05I").await?;
        }
        Ok(())
    }
}

/// The `user` of the startup packet: a length, a protocol version, then
/// NUL-ended names and values.
async fn startup_user(socket: &mut TcpStream) -> std::io::Result<String> {
    let packet = body(socket).await?;
    let mut fields = packet[4..].split(|b| *b == 0);
    fields.find(|name| *name == b"user");
    let user = fields.next().expect("a startup packet names its user");
    Ok(String::from_utf8_lossy(user).into_owned())
}

async fn body(socket: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let len = socket.read_u32().await? as usize;
    let mut bytes = vec![0; len - 4];
    socket.read_exact(&mut bytes).await?;
    Ok(bytes)
}

fn error(code: &str, message: &str) -> Vec<u8> {
    let fields = format!("SFATAL\0VFATAL\0C{code}\0M{message}\0\0");
    let mut packet = vec![b'E'];
    packet.extend((fields.len() as u32 + 4).to_be_bytes());
    packet.extend(fields.as_bytes());
    packet
}

/// A client of a new server. Each connect signs in as the next of `eph_1`,
/// `eph_2`, and so on, as the broker's mint would.
async fn connected() -> (Arc<Server>, TenantClient) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = Arc::new(Server::default());
    let accepting = Arc::clone(&server);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(Arc::clone(&accepting).session(socket));
        }
    });

    let minted = Arc::new(AtomicUsize::new(0));
    let client = TenantClient::open(Endpoint {
        host: "127.0.0.1".into(),
        port,
        insecure: true,
        get_credentials: Arc::new(move || {
            let n = minted.fetch_add(1, Ordering::SeqCst) + 1;
            Box::pin(async move { Ok((format!("eph_{n}"), "p".into(), "t".into())) })
        }),
    })
    .await
    .expect("the first connect");
    (server, client)
}

fn ran(user: &str, sql: &str) -> (String, String) {
    (user.to_string(), sql.to_string())
}

/// Prod, 18 to 25 Dec 2026: usage backfills failed for good and usage reads
/// fell back, each on a connection opened well before its first statement.
#[tokio::test]
async fn a_first_statement_after_the_credential_expired_runs_once_on_a_new_connection() {
    let (server, client) = connected().await;
    server.expire("eph_1");

    client
        .simple_query("INSERT")
        .await
        .expect("the statement runs on a connection with a live credential");

    assert_eq!(server.ran(), [ran("eph_2", "INSERT")]);
}

/// The other half of the rule: the role is kept, so expiry costs a connection
/// in use nothing.
#[tokio::test]
async fn a_used_connection_outlives_its_credential() {
    let (server, client) = connected().await;
    client.simple_query("first").await.unwrap();
    server.expire("eph_1");

    client.simple_query("second").await.unwrap();

    assert_eq!(
        server.ran(),
        [ran("eph_1", "first"), ran("eph_1", "second")]
    );
}

/// Any other error belongs to a statement that ran, so it is never run again.
#[tokio::test]
async fn a_statement_that_failed_is_not_run_again() {
    let (server, client) = connected().await;

    client.simple_query("FAIL").await.unwrap_err();

    assert_eq!(server.ran(), [ran("eph_1", "FAIL")]);
}
