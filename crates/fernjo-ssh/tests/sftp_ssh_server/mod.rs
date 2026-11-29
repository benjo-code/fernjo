//! An in-process russh server with a shell and an `sftp` subsystem, and a session connected to it.
//! Shared by `tests/sftp_channel.rs` and the unit tests of `src/sftp/channel.rs`; whoever includes
//! it brings the names below into scope (from `fernjo_ssh` or from `crate`). Needs no SSH test
//! server (runs everywhere, CI included).
#![allow(
    dead_code,
    reason = "each of the two test binaries that include this file uses a different part of it"
)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::keys::ssh_key::private::{Ed25519Keypair, KeypairData};
use russh::keys::{PrivateKey, ssh_key};
use russh::server::{self, Auth, Msg, Session as ServerSession};
use russh::{Channel, ChannelId, MethodKind, MethodSet};
use secrecy::SecretString;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

use super::{
    ConnectParams, Credential, HostKeyChangedDecision, HostKeyChangedPrompt, HostKeyDecision,
    HostKeyPrompt, Interaction, KiRound, Session, SessionEvent,
};

pub const WAIT: Duration = Duration::from_secs(10);
/// The folder the server reports for every `realpath`.
pub const HOME: &str = "/home/u";

/// What the server does when it is asked for the `sftp` subsystem.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Subsystem {
    /// Accepts it, greets and answers `realpath`; everything else is read and left unanswered.
    #[default]
    Serves,
    Refuses,
    /// Never answers the request.
    Silent,
    /// Accepts it and ends the channel at once, before any greeting.
    Ends,
    /// Accepts it, prints text that is no greeting (as a shell startup file may) and stays open.
    Chatters,
    /// Accepts it and never greets.
    Mute,
}

pub struct Options {
    pub subsystem: Subsystem,
    /// The shell prints without end.
    pub flood: bool,
    /// The window the server grants each channel.
    pub window_size: u32,
    /// After the first window update, no channel gets another one.
    pub stop_window_updates: bool,
    /// The client's connect timeout, which also bounds the opening of the SFTP channel.
    pub connect_timeout: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            subsystem: Subsystem::Serves,
            flood: false,
            window_size: 2 * 1024 * 1024,
            stop_window_updates: false,
            connect_timeout: WAIT,
        }
    }
}

/// What the server saw.
#[derive(Default)]
pub struct Seen {
    /// Channels that asked for `sftp`, in order.
    pub sftp: Mutex<Vec<ChannelId>>,
    /// Bytes that arrived on those channels.
    pub sftp_bytes: AtomicUsize,
    /// Session channels the client closed.
    pub closed: AtomicUsize,
}

struct Server {
    options: Options,
    seen: Arc<Seen>,
    shell: Option<oneshot::Sender<server::Handle>>,
    shell_id: Option<ChannelId>,
    /// Unparsed input of each SFTP channel.
    sftp: HashMap<ChannelId, Vec<u8>>,
}

fn packet(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = u32::try_from(body.len() + 1)
        .unwrap()
        .to_be_bytes()
        .to_vec();
    out.push(kind);
    out.extend_from_slice(body);
    out
}

/// The reply to one SFTP request, if the server answers it at all.
fn reply_to(request: &[u8]) -> Option<Vec<u8>> {
    match *request.first()? {
        // INIT -> VERSION 3
        1 => Some(packet(2, &3u32.to_be_bytes())),
        // REALPATH -> NAME with one entry, the home folder
        16 => {
            let mut body = request.get(1..5)?.to_vec();
            body.extend_from_slice(&1u32.to_be_bytes());
            for text in [HOME, HOME] {
                body.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
                body.extend_from_slice(text.as_bytes());
            }
            body.extend_from_slice(&0u32.to_be_bytes());
            Some(packet(104, &body))
        }
        _ => None,
    }
}

impl server::Handler for Server {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, _password: &str) -> Result<Auth, Self::Error> {
        Ok(Auth::Accept)
    }

    async fn channel_open_session(
        &mut self,
        _channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn channel_close(
        &mut self,
        _channel: ChannelId,
        _session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        self.seen.closed.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _term: &str,
        _cols: u32,
        _rows: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(russh::Pty, u32)],
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        self.shell_id = Some(channel);
        session.channel_success(channel)
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        if let Some(started) = self.shell.take() {
            let _ = started.send(session.handle());
        }
        if self.options.flood {
            let handle = session.handle();
            tokio::spawn(async move {
                while handle.data(channel, vec![b'.'; 16 * 1024]).await.is_ok() {}
            });
        }
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        name: &str,
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        if name != "sftp" {
            return session.channel_failure(channel);
        }
        match self.options.subsystem {
            Subsystem::Serves => {
                self.sftp.insert(channel, Vec::new());
                self.seen.sftp.lock().unwrap().push(channel);
                session.channel_success(channel)
            }
            Subsystem::Refuses => session.channel_failure(channel),
            Subsystem::Silent => Ok(()),
            Subsystem::Ends => {
                session.channel_success(channel)?;
                session.eof(channel)
            }
            Subsystem::Chatters => {
                session.channel_success(channel)?;
                session.data(channel, b"Welcome to the box!\n".to_vec())
            }
            Subsystem::Mute => session.channel_success(channel),
        }
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        if let Some(input) = self.sftp.get_mut(&channel) {
            self.seen.sftp_bytes.fetch_add(data.len(), Ordering::SeqCst);
            input.extend_from_slice(data);
            while let Some(length) = input.first_chunk::<4>() {
                let length = u32::from_be_bytes(*length) as usize;
                if input.len() < 4 + length {
                    break;
                }
                let request: Vec<u8> = input.drain(..4 + length).skip(4).collect();
                if let Some(reply) = reply_to(&request) {
                    session.data(channel, reply)?;
                }
            }
        } else if self.shell_id == Some(channel) {
            session.data(channel, data.to_vec())?;
        }
        Ok(())
    }

    fn adjust_window(&mut self, _channel: ChannelId, current: u32) -> u32 {
        // A target of one byte is never undercut, so no further update is sent.
        if self.options.stop_window_updates {
            1
        } else {
            current
        }
    }
}

/// Trusts the server's key; nothing else is asked.
pub struct Trusting;

impl Interaction for Trusting {
    async fn host_key(&self, _: HostKeyPrompt) -> HostKeyDecision {
        HostKeyDecision::TrustOnce
    }
    async fn host_key_changed(&self, _: HostKeyChangedPrompt) -> HostKeyChangedDecision {
        HostKeyChangedDecision::Reject
    }
    async fn keyboard_interactive(&self, _: KiRound) -> Option<Vec<SecretString>> {
        None
    }
    async fn password(&self, _: &str, _: &str) -> Option<SecretString> {
        None
    }
    async fn username(&self, _: &str) -> Option<String> {
        None
    }
    async fn key_passphrase(&self) -> Option<SecretString> {
        None
    }
}

pub struct Running {
    pub session: Session,
    pub rx: mpsc::Receiver<SessionEvent>,
    /// The server's side of the connection, to send what the test wants.
    pub server: server::Handle,
    pub seen: Arc<Seen>,
    _dir: tempfile::TempDir,
}

/// Starts the server on a local port and connects a session to it.
pub async fn connect(options: Options) -> Running {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let dir = tempfile::tempdir().unwrap();
    let mut params = ConnectParams::new("127.0.0.1", port, dir.path().join("kh"));
    params.username = Some("u".into());
    params.credential = Some(Credential::Password(SecretString::from("p")));
    params.connect_timeout = options.connect_timeout;

    let seen = Arc::new(Seen::default());
    let (shell_tx, shell_rx) = oneshot::channel();
    let handler = Server {
        shell_id: None,
        sftp: HashMap::new(),
        shell: Some(shell_tx),
        seen: Arc::clone(&seen),
        options,
    };
    let window_size = handler.options.window_size;
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let pair = Ed25519Keypair::from_seed(&[7; 32]);
        let key: PrivateKey =
            ssh_key::PrivateKey::new(KeypairData::Ed25519(pair), "test host").unwrap();
        let config = Arc::new(server::Config {
            methods: MethodSet::from(&[MethodKind::Password][..]),
            auth_rejection_time: Duration::ZERO,
            auth_rejection_time_initial: Some(Duration::ZERO),
            keys: vec![key],
            window_size,
            ..server::Config::default()
        });
        let running = server::run_stream(config, stream, handler).await.unwrap();
        let _ = running.await;
    });

    let (session, rx) = timeout(WAIT, Session::connect(params, Arc::new(Trusting)))
        .await
        .expect("connect timed out")
        .expect("connect failed");
    let server = timeout(WAIT, shell_rx)
        .await
        .expect("the shell never started")
        .unwrap();
    Running {
        session,
        rx,
        server,
        seen,
        _dir: dir,
    }
}

/// Writes `text` and waits until the server's echo of it arrives.
pub async fn echo(running: &mut Running, text: &str) {
    timeout(WAIT, async {
        running
            .session
            .write(text.as_bytes().to_vec())
            .await
            .expect("write failed");
        let mut seen = Vec::new();
        loop {
            match running.rx.recv().await {
                Some(SessionEvent::Output(bytes)) => seen.extend_from_slice(&bytes),
                Some(SessionEvent::Closed(r)) => panic!("closed ({r:?}) while waiting for {text}"),
                None => panic!("events ended while waiting for {text}"),
            }
            if seen.windows(text.len()).any(|w| w == text.as_bytes()) {
                return;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the shell did not echo {text}"));
}

/// Waits until `condition` holds.
pub async fn eventually(what: &str, mut condition: impl FnMut() -> bool) {
    timeout(WAIT, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never happened: {what}"));
}
