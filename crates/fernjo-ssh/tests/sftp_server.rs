//! SFTP against the OpenSSH test server. Skips without `FERNJO_TEST_SSH_ADDR` (fails with `CI`
//! set), see `support`.

mod support;

use std::sync::Arc;
use std::time::Duration;

use fernjo_ssh::sftp::{SftpClient, SftpOptions};
use fernjo_ssh::{CloseReason, ConnectParams, Credential, HostKeyDecision, Session, SessionEvent};
use secrecy::SecretString;
use support::{ScriptedInteraction, TestServer};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(10);

/// Connects to `host:port` as the test user and opens SFTP. The events are returned undrained.
async fn open(
    server: &TestServer,
    host: &str,
    port: u16,
) -> (Session, mpsc::Receiver<SessionEvent>, SftpClient) {
    let dir = tempfile::tempdir().unwrap();
    let mut params = ConnectParams::new(host, port, dir.path().join("kh"));
    params.username = Some(server.user.clone());
    params.credential = Some(Credential::Password(SecretString::from(
        server.password.clone(),
    )));
    let interaction = Arc::new(ScriptedInteraction::new().host_key(HostKeyDecision::TrustOnce));
    let (session, mut rx) = timeout(WAIT, Session::connect(params, interaction))
        .await
        .expect("connect timed out")
        .expect("connect failed");
    // The shell's greeting is taken while the channel opens.
    let opener = session.sftp_opener();
    let mut opening = std::pin::pin!(timeout(WAIT, opener.open(SftpOptions::default())));
    let client = loop {
        tokio::select! {
            client = &mut opening => break client,
            event = rx.recv() => assert!(
                matches!(event, Some(SessionEvent::Output(_))),
                "the session ended while SFTP opened: {event:?}"
            ),
        }
    };
    let client = client.expect("open timed out").expect("open failed");
    (session, rx, client)
}

/// Takes the session's events for the rest of the test: output that nobody takes holds up the
/// whole connection. Resolves with the reason the session ended.
fn drain(mut rx: mpsc::Receiver<SessionEvent>) -> JoinHandle<Option<CloseReason>> {
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            if let SessionEvent::Closed(reason) = event {
                return Some(reason);
            }
        }
        None
    })
}

#[tokio::test]
async fn lists_the_home_folder() {
    let Some(server) = support::server() else {
        return;
    };
    let (_session, rx, client) = open(&server, &server.host, server.port).await;
    drain(rx);
    let home = timeout(WAIT, client.home())
        .await
        .expect("home timed out")
        .unwrap();
    assert!(home.as_bytes().starts_with(b"/"), "{home:?}");
    let listing = timeout(WAIT, client.list(&home))
        .await
        .expect("list timed out")
        .unwrap();
    assert_eq!(listing.path, home);
    assert!(!listing.truncated);
    assert_eq!(listing.left_out, 0);
}

/// Passes one connection on to the test server until it is aborted, which cuts it.
async fn proxy(target: String) -> (u16, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let (mut near, _) = listener.accept().await.unwrap();
        let mut far = TcpStream::connect(target).await.unwrap();
        // Ends with an error or the connection; either way this task is done.
        let _ = tokio::io::copy_bidirectional(&mut near, &mut far).await;
    });
    (port, task)
}

#[tokio::test]
async fn a_cut_connection_loses_the_client() {
    let Some(server) = support::server() else {
        return;
    };
    let (port, proxy) = proxy(server.addr.clone()).await;
    let (_session, rx, client) = open(&server, "127.0.0.1", port).await;
    timeout(WAIT, client.home())
        .await
        .expect("home timed out")
        .unwrap();
    let ended = drain(rx);

    proxy.abort();
    let error = timeout(WAIT, client.home())
        .await
        .expect("the request still waits")
        .expect_err("a request succeeded without a connection");
    assert!(error.is_lost(), "{error:?}");
    timeout(WAIT, client.closed())
        .await
        .expect("the client was not freed");
    let reason = timeout(WAIT, ended)
        .await
        .expect("the session did not end")
        .unwrap();
    assert_eq!(reason, Some(CloseReason::ConnectionLost));
}
