//! The SFTP channel next to the shell, against an in-process russh server. Needs no SSH test
//! server (runs everywhere, CI included). The stall behind a bad packet needs raw SFTP writes and
//! so is a unit test (`src/sftp/channel/tests.rs`).

mod sftp_ssh_server;

use std::sync::atomic::Ordering;
use std::time::Duration;

use fernjo_ssh::sftp::{SftpError, SftpOptions};
use fernjo_ssh::{
    ConnectParams, Credential, HostKeyChangedDecision, HostKeyChangedPrompt, HostKeyDecision,
    HostKeyPrompt, Interaction, KiRound, Session, SessionEvent, SftpOpener,
};
use sftp_ssh_server::{HOME, Options, Running, Subsystem, WAIT, connect, echo, eventually};
use tokio::time::{Instant, timeout};

async fn open(opener: &SftpOpener) -> Result<fernjo_ssh::sftp::SftpClient, SftpError> {
    timeout(WAIT, opener.open(SftpOptions::default()))
        .await
        .expect("open neither succeeded nor failed")
}

fn closed_channels(running: &Running) -> usize {
    running.seen.closed.load(Ordering::SeqCst)
}

#[tokio::test]
async fn a_refused_subsystem_is_unavailable() {
    let mut running = connect(Options {
        subsystem: Subsystem::Refuses,
        ..Options::default()
    })
    .await;
    echo(&mut running, "before").await;
    let error = open(&running.session.sftp_opener()).await.unwrap_err();
    assert_eq!(error.code(), "sftp_unavailable");
    echo(&mut running, "after").await;
    // the channel opened for the attempt does not stay open on the server
    eventually("the channel is closed", || closed_channels(&running) == 1).await;
}

/// A server without an `sftp-server` program takes the subsystem and then ends the channel, and a
/// shell startup file that prints puts text where the greeting belongs: neither offers file access,
/// which is not the same as a connection that was lost.
#[tokio::test]
async fn a_channel_without_a_greeting_is_unavailable() {
    for subsystem in [Subsystem::Ends, Subsystem::Chatters] {
        let mut running = connect(Options {
            subsystem,
            ..Options::default()
        })
        .await;
        let error = open(&running.session.sftp_opener()).await.unwrap_err();
        assert_eq!(error, SftpError::Unavailable);
        eventually("the channel is closed", || closed_channels(&running) == 1).await;
        assert!(!running.session.sftp_opener().session_ending());
        echo(&mut running, "after").await;
    }
}

/// A server that is only slow to greet is not taken for one without file access.
#[tokio::test]
async fn an_unanswered_greeting_times_out() {
    let mut running = connect(Options {
        subsystem: Subsystem::Mute,
        ..Options::default()
    })
    .await;
    let options = SftpOptions {
        request_timeout: Duration::from_secs(1),
        ..SftpOptions::default()
    };
    let opener = running.session.sftp_opener();
    let error = timeout(WAIT, opener.open(options))
        .await
        .expect("open neither succeeded nor failed")
        .unwrap_err();
    assert_eq!(error, SftpError::TimedOut);
    eventually("the channel is closed", || closed_channels(&running) == 1).await;
    echo(&mut running, "after").await;
}

/// Opening a channel must not wait for the shell's output to be taken, and must not stop it from
/// being taken: first nobody takes the output (flow control holds it back), then it drains.
#[tokio::test]
async fn sftp_opens_while_shell_output_floods() {
    let Running {
        session,
        mut rx,
        server: _server,
        seen: _seen,
        ..
    } = connect(Options {
        flood: true,
        ..Options::default()
    })
    .await;
    let opener = session.sftp_opener();
    let started = Instant::now();
    let opening = tokio::spawn(async move {
        let client = opener.open(SftpOptions::default()).await?;
        let home = client.home().await?;
        Ok::<_, SftpError>((client, home))
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let drain = tokio::spawn(async move {
        let mut bytes = 0usize;
        while let Some(SessionEvent::Output(output)) = rx.recv().await {
            bytes = bytes.saturating_add(output.len());
        }
        bytes
    });
    let (client, home) = timeout(WAIT, opening)
        .await
        .expect("SFTP did not open next to the flood")
        .unwrap()
        .unwrap();
    assert!(started.elapsed() < WAIT);
    assert_eq!(home.as_bytes(), HOME.as_bytes());
    // the flood goes on while the client is used
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(client.home().await.unwrap(), home);
    session.close();
    let bytes = timeout(WAIT, drain)
        .await
        .expect("the session did not end")
        .unwrap();
    assert!(bytes > 1024 * 1024, "only {bytes} bytes of flood arrived");
}

#[tokio::test]
async fn ending_the_session_frees_the_client() {
    let mut running = connect(Options::default()).await;
    let opener = running.session.sftp_opener();
    let client = open(&opener).await.unwrap();
    assert!(!opener.session_ending());
    echo(&mut running, "up").await;
    running.session.close();
    assert!(opener.session_ending());
    timeout(WAIT, client.closed())
        .await
        .expect("the client was not freed");
    assert!(client.is_lost());
    assert!(client.home().await.unwrap_err().is_lost());
    let error = open(&opener).await.unwrap_err();
    assert_eq!(error.code(), "sftp_session_ended");
}

/// An open that waits for the server, for the subsystem or for the greeting, is released by the end
/// of the session, not by its timeout.
#[tokio::test]
async fn ending_the_session_releases_a_waiting_open() {
    for subsystem in [Subsystem::Silent, Subsystem::Mute] {
        let running = connect(Options {
            subsystem,
            connect_timeout: Duration::from_secs(60),
            ..Options::default()
        })
        .await;
        let opener = running.session.sftp_opener();
        let opening = tokio::spawn(async move { opener.open(SftpOptions::default()).await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!opening.is_finished());
        running.session.close();
        let error = timeout(WAIT, opening)
            .await
            .expect("the open still waits")
            .unwrap()
            .unwrap_err();
        assert_eq!(error, SftpError::SessionEnded);
    }
}

#[tokio::test]
async fn an_unanswered_subsystem_times_out_and_its_channel_is_closed() {
    let mut running = connect(Options {
        subsystem: Subsystem::Silent,
        connect_timeout: Duration::from_secs(3),
        ..Options::default()
    })
    .await;
    let error = open(&running.session.sftp_opener()).await.unwrap_err();
    assert_eq!(error, SftpError::TimedOut);
    eventually("the channel is closed", || closed_channels(&running) == 1).await;
    echo(&mut running, "after").await;
}

/// One channel after another: a closed client lets its channel go, one the server closes is lost,
/// and the connection carries on both times.
#[tokio::test]
async fn a_closed_channel_can_be_opened_again() {
    let mut running = connect(Options::default()).await;
    let opener = running.session.sftp_opener();

    let first = open(&opener).await.unwrap();
    first.home().await.unwrap();
    first.close();
    eventually("the first channel is closed", || {
        closed_channels(&running) == 1
    })
    .await;

    let second = open(&opener).await.unwrap();
    second.home().await.unwrap();
    // dropping the last clone closes the channel too
    drop(second);
    eventually("the second channel is closed", || {
        closed_channels(&running) == 2
    })
    .await;

    let third = open(&opener).await.unwrap();
    let id = *running.seen.sftp.lock().unwrap().last().unwrap();
    running.server.close(id).await.unwrap();
    timeout(WAIT, third.closed())
        .await
        .expect("the client did not notice the closed channel");
    assert!(third.is_lost());
    assert!(!opener.session_ending());
    echo(&mut running, "after").await;
}
