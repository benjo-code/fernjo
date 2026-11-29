//! Writes that wait for SSH window, among them the stall `russh-sftp` could cause on its own
//! (spec, "Channel"). Here because they drive the client's raw SFTP session: writes that nobody
//! awaits through the client.

#[path = "../../../tests/sftp_ssh_server/mod.rs"]
mod server;

use std::sync::atomic::Ordering;
use std::time::Duration;

use russh_sftp::client::rawsession::PendingWrite;
use server::{Options, Running, WAIT, connect, echo, eventually};
use tokio::time::{Instant, timeout};

use crate::sftp::{SftpClient, SftpError, SftpOptions};
use crate::{
    CloseReason, ConnectParams, Credential, HostKeyChangedDecision, HostKeyChangedPrompt,
    HostKeyDecision, HostKeyPrompt, Interaction, KiRound, Session, SessionEvent,
};

const CHUNK: usize = 32 * 1024;
const WRITES: usize = 16;

fn closed_channels(running: &Running) -> usize {
    running.seen.closed.load(Ordering::SeqCst)
}

/// A session whose SFTP client has 16 writes in flight that wait for SSH window: the server grants
/// little and stops granting.
async fn blocked_writes(delivery_timeout: Duration) -> (Running, SftpClient, Vec<PendingWrite>) {
    let mut running = connect(Options {
        window_size: CHUNK as u32,
        stop_window_updates: true,
        ..Options::default()
    })
    .await;
    echo(&mut running, "before").await;
    let options = SftpOptions {
        delivery_timeout,
        ..SftpOptions::default()
    };
    let client = timeout(WAIT, running.session.sftp_opener().open(options))
        .await
        .expect("open timed out")
        .expect("open failed");

    let chunk = vec![0; CHUNK];
    let writes = (0..WRITES)
        .map(|i| {
            client
                .raw()
                .write_nowait(b"handle", (i * CHUNK) as u64, &chunk)
                .expect("the write was not queued")
        })
        .collect();
    // The server's window is used up and the writes are stuck.
    let received = || running.seen.sftp_bytes.load(Ordering::SeqCst);
    eventually("the window is used up", || received() >= CHUNK).await;
    let mut last = 0;
    while last != received() {
        last = received();
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(
        last < WRITES * CHUNK / 2,
        "the writes are not stuck: {last} bytes arrived"
    );
    (running, client, writes)
}

/// Sends a packet length far above the limit, then more data than the pipe and the channel hold.
async fn send_bad_packet(running: &Running) {
    let mut bad = (16u32 * 1024 * 1024).to_be_bytes().to_vec();
    bad.resize(4 + 1024 * 1024, 0);
    let id = running.seen.sftp.lock().unwrap()[0];
    timeout(WAIT, running.server.data(id, bad))
        .await
        .expect("the server could not send")
        .expect("the server's session ended");
}

async fn all_lost(writes: Vec<PendingWrite>) {
    for write in writes {
        let error = timeout(WAIT, write)
            .await
            .expect("a write still waits")
            .expect_err("a write succeeded");
        assert!(SftpError::from_reply(error).is_lost());
    }
}

/// A bad packet ends `russh-sftp`'s reading task while its writing task waits for SSH window. The
/// stream stays alive and unread, so the connection would stop at the next data for it, never see
/// the window update the write waits for, and freeze the terminal. Nobody awaits a request here,
/// so only the bounded delivery into the pipe can notice.
#[tokio::test]
async fn a_bad_packet_during_a_blocked_write_does_not_stall_the_terminal() {
    let (mut running, client, writes) = blocked_writes(Duration::from_secs(2)).await;
    send_bad_packet(&running).await;

    echo(&mut running, "after").await;
    timeout(WAIT, client.closed())
        .await
        .expect("the client was not freed");
    assert!(client.is_lost());
    all_lost(writes).await;
    eventually("the channel is closed", || closed_channels(&running) == 1).await;
    echo(&mut running, "still").await;
}

/// While the connection is stalled like that, the end of the session waits neither for the
/// delivery timeout nor for the grace after which the socket is shut down: the pipe lets go of the
/// channel before the connection is torn down.
#[tokio::test]
async fn ending_the_session_does_not_wait_for_a_stalled_pipe() {
    let (mut running, client, writes) = blocked_writes(Duration::from_secs(60)).await;
    send_bad_packet(&running).await;
    // long enough for the pipe and the channel to fill up
    tokio::time::sleep(Duration::from_millis(500)).await;

    let started = Instant::now();
    running.session.close();
    timeout(WAIT, async {
        loop {
            match running.rx.recv().await {
                Some(SessionEvent::Closed(reason)) => {
                    assert_eq!(reason, CloseReason::ClosedByUser);
                    break;
                }
                Some(SessionEvent::Output(_)) => {}
                None => panic!("events ended without a close"),
            }
        }
    })
    .await
    .expect("no close event");
    // the grace is 2 s; with the pipe gone the end takes milliseconds
    assert!(
        started.elapsed() < Duration::from_millis(1800),
        "ending took {:?}",
        started.elapsed()
    );
    timeout(WAIT, client.closed())
        .await
        .expect("the client was not freed");
    all_lost(writes).await;
}

/// Nothing ever grants the window these writes wait for; closing the client still lets go of the
/// channel.
#[tokio::test]
async fn closing_a_client_whose_writes_wait_closes_its_channel() {
    let (mut running, client, writes) = blocked_writes(Duration::from_secs(60)).await;
    client.close();
    timeout(WAIT, client.closed())
        .await
        .expect("the client was not freed");
    all_lost(writes).await;
    eventually("the channel is closed", || closed_channels(&running) == 1).await;
    echo(&mut running, "after").await;
}
