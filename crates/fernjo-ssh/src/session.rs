//! One SSH connection with an interactive shell on a PTY.

use std::borrow::Cow;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use russh::client::{self, KeyboardInteractiveAuthResponse, Msg};
use russh::keys::agent::AgentIdentity;
use russh::keys::ssh_key::{HashAlg, PublicKey};
use russh::keys::{Algorithm, PrivateKey, PrivateKeyWithHashAlg};
use russh::{ChannelMsg, ChannelWriteHalf, Disconnect};
use secrecy::{ExposeSecret, SecretString};
use tokio::net::TcpStream;
use tokio::sync::{Notify, mpsc};

use crate::SshError;
use crate::agent::{self, Agent};
use crate::auth_plan::{Attempt, AuthPlanner, Available, Offered};
use crate::handler::{ClientHandler, PendingTrust, Rejection};
use crate::interaction::{Interaction, KiPrompt, KiRound};
use crate::known_hosts::KnownHosts;
use crate::params::{ConnectParams, Credential};
use crate::sftp::{self, SftpOpener};

/// Entries the events channel holds before the session task blocks (backpressure towards the server).
const EVENT_QUEUE: usize = 4;
/// Keyboard-interactive rounds one attempt may take before it counts as failed.
const MAX_KI_ROUNDS: usize = 5;
/// Keepalives sent without an answer before russh ends the connection.
const KEEPALIVE_MAX: usize = 3;
/// How long closing waits for the polite end (the disconnect message sent and the connection task
/// finished) before the socket is shut down regardless.
const CLOSE_GRACE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseReason {
    /// The remote shell ended, with its exit status when the server sent one.
    Exit(Option<u32>),
    ConnectionLost,
    ClosedByUser,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SessionEvent {
    Output(Vec<u8>),
    Closed(CloseReason),
}

/// Handle on a running shell session. Output arrives on the receiver `connect` returned. The
/// session ends (and its socket is shut down) when it is closed, when the handle is dropped and
/// when that receiver is dropped.
pub struct Session {
    writer: ChannelWriteHalf<Msg>,
    stop: Arc<Notify>,
    closed: Arc<AtomicBool>,
    /// Closed when the session task ended, so a write that waits for the stalled connection (for
    /// SSH window or for room in russh's queue, neither of which a dead task ever frees) returns.
    alive: mpsc::Sender<()>,
    sftp: SftpOpener,
}

pub(crate) fn client_config(keepalive_secs: u32) -> client::Config {
    // russh's default host key list ends with plain `ssh-rsa` (RSA over SHA-1), which OpenSSH
    // stopped offering in 8.8. It would only be used for a host seen for the first time, but a
    // SHA-1 signature is not worth the compatibility with servers that sign nothing better.
    let mut preferred = client::Config::default().preferred;
    let host_keys: Vec<Algorithm> = preferred
        .key
        .iter()
        .filter(|alg| **alg != Algorithm::Rsa { hash: None })
        .cloned()
        .collect();
    preferred.key = Cow::Owned(host_keys);
    client::Config {
        preferred,
        keepalive_interval: (keepalive_secs > 0)
            .then(|| Duration::from_secs(u64::from(keepalive_secs))),
        keepalive_max: KEEPALIVE_MAX,
        nodelay: true,
        // Everything between the server and the terminal must drain before Ctrl+C is echoed, so the
        // data in flight is kept small: SSH window + packets buffered in the channel + EVENT_QUEUE
        // events (see Docs/DECISIONS.md, "M4 flow control numbers").
        window_size: 512 * 1024,
        channel_buffer_size: 4,
        ..client::Config::default()
    }
}

/// The host key algorithms to offer for a host: those of the keys this device confirmed first,
/// then those of the synced `known_hosts`, without duplicates. The synced file can be written by
/// others, so it must not be able to put a type this device never confirmed ahead of the
/// confirmed one, nor drop the confirmed type by losing the host's lines (M11 review #24).
fn stored_algorithms(confirmed: Vec<Algorithm>, known: Vec<Algorithm>) -> Vec<Algorithm> {
    let mut out = confirmed;
    for alg in known {
        if !out.contains(&alg) {
            out.push(alg);
        }
    }
    out
}

/// Offer only the host key algorithms already stored for this host, so a server cannot dodge the
/// stored key by presenting a different type (OpenSSH does the same).
fn restrict_host_key_algorithms(config: &mut client::Config, stored: &[Algorithm]) {
    if stored.is_empty() {
        return;
    }
    let mut list: Vec<Algorithm> = Vec::new();
    for alg in stored {
        match alg {
            // A stored RSA key is signed with SHA-2 today; plain `ssh-rsa` (SHA-1) is not offered.
            Algorithm::Rsa { .. } => {
                for hash in [HashAlg::Sha512, HashAlg::Sha256] {
                    list.push(Algorithm::Rsa { hash: Some(hash) });
                }
            }
            other => list.push(other.clone()),
        }
    }
    config.preferred.key = Cow::Owned(list);
}

fn offered_from(methods: &russh::MethodSet) -> Offered {
    use russh::MethodKind;
    Offered {
        publickey: methods.contains(&MethodKind::PublicKey),
        password: methods.contains(&MethodKind::Password),
        keyboard_interactive: methods.contains(&MethodKind::KeyboardInteractive),
    }
}

enum Outcome {
    Success,
    /// Rejected; the methods that may still continue.
    Rejected(Offered),
    /// Nothing reached the server (identity not signable, key unreadable): the server's methods
    /// are as before.
    Skipped,
}

fn auth_failed() -> SshError {
    SshError::AuthFailed {
        key_unreadable: false,
    }
}

/// An `AuthFailed` raised inside an attempt does not know about an unreadable key; add that.
fn with_key_flag(error: SshError, key_unreadable: bool) -> SshError {
    match error {
        SshError::AuthFailed { .. } => SshError::AuthFailed { key_unreadable },
        other => other,
    }
}

fn io_to_lost(_: russh::Error) -> SshError {
    SshError::ConnectionLost
}

/// Bounds one wait for the server (never a user prompt) by the connect timeout.
async fn bounded<T>(
    limit: Duration,
    fut: impl Future<Output = Result<T, russh::Error>>,
) -> Result<T, SshError> {
    match tokio::time::timeout(limit, fut).await {
        Ok(result) => result.map_err(io_to_lost),
        Err(_) => Err(SshError::Timeout),
    }
}

async fn password_attempt<H: client::Handler>(
    handle: &mut client::Handle<H>,
    user: &str,
    password: &SecretString,
    limit: Duration,
) -> Result<Outcome, SshError> {
    match bounded(
        limit,
        handle.authenticate_password(user, password.expose_secret().to_owned()),
    )
    .await?
    {
        russh::client::AuthResult::Success => Ok(Outcome::Success),
        russh::client::AuthResult::Failure {
            remaining_methods, ..
        } => Ok(Outcome::Rejected(offered_from(&remaining_methods))),
    }
}

/// The server side of a keyboard-interactive exchange, so the round loop can be tested without a
/// server.
trait KiTransport: Send {
    fn respond(
        &mut self,
        answers: Vec<String>,
    ) -> impl Future<Output = Result<KeyboardInteractiveAuthResponse, SshError>> + Send;
}

struct HandleKi<'a, H: client::Handler> {
    handle: &'a mut client::Handle<H>,
    limit: Duration,
}

impl<H: client::Handler> KiTransport for HandleKi<'_, H> {
    async fn respond(
        &mut self,
        answers: Vec<String>,
    ) -> Result<KeyboardInteractiveAuthResponse, SshError> {
        bounded(
            self.limit,
            self.handle
                .authenticate_keyboard_interactive_respond(answers),
        )
        .await
    }
}

async fn keyboard_interactive_attempt<H: client::Handler, I: Interaction>(
    handle: &mut client::Handle<H>,
    user: &str,
    host: &str,
    interaction: &I,
    limit: Duration,
) -> Result<Outcome, SshError> {
    let first = bounded(
        limit,
        handle.authenticate_keyboard_interactive_start(user, None),
    )
    .await?;
    keyboard_interactive_rounds(first, &mut HandleKi { handle, limit }, host, interaction).await
}

/// Works through the server's `InfoRequest` rounds. The user prompts (`interaction`) are never
/// inside a bounded wait; only `transport.respond` is.
async fn keyboard_interactive_rounds<T: KiTransport, I: Interaction>(
    first: KeyboardInteractiveAuthResponse,
    transport: &mut T,
    host: &str,
    interaction: &I,
) -> Result<Outcome, SshError> {
    let mut response = first;
    // Answers sent so far. The reply to the last allowed answer is still judged below; only a
    // further request for input is refused.
    let mut answered = 0;
    loop {
        match response {
            KeyboardInteractiveAuthResponse::Success => return Ok(Outcome::Success),
            KeyboardInteractiveAuthResponse::Failure {
                remaining_methods, ..
            } => return Ok(Outcome::Rejected(offered_from(&remaining_methods))),
            KeyboardInteractiveAuthResponse::InfoRequest {
                name,
                instructions,
                prompts,
            } => {
                if answered == MAX_KI_ROUNDS {
                    return Ok(Outcome::Rejected(Offered {
                        publickey: false,
                        password: false,
                        keyboard_interactive: false,
                    }));
                }
                answered += 1;
                let answers: Vec<String> = if prompts.is_empty() {
                    Vec::new()
                } else {
                    let round = KiRound {
                        host: host.to_owned(),
                        name,
                        instructions,
                        prompts: prompts
                            .into_iter()
                            .map(|p| KiPrompt {
                                text: p.prompt,
                                echo: p.echo,
                            })
                            .collect(),
                    };
                    let expected = round.prompts.len();
                    // `None` means the user cancelled.
                    let answers = interaction
                        .keyboard_interactive(round)
                        .await
                        .ok_or_else(auth_failed)?;
                    if answers.len() != expected {
                        return Err(SshError::Protocol);
                    }
                    answers
                        .iter()
                        .map(|a| a.expose_secret().to_owned())
                        .collect()
                };
                response = transport.respond(answers).await?;
            }
        }
    }
}

/// Why a stored key could not be turned into a usable key. Carries no key text.
enum KeyProblem {
    Encrypted,
    Unreadable,
}

fn decode_key(
    text: &SecretString,
    passphrase: Option<&SecretString>,
) -> Result<PrivateKey, KeyProblem> {
    match russh::keys::decode_secret_key(
        text.expose_secret(),
        passphrase.map(ExposeSecret::expose_secret),
    ) {
        Ok(key) => Ok(key),
        Err(russh::keys::Error::KeyIsEncrypted) => Err(KeyProblem::Encrypted),
        Err(_) => Err(KeyProblem::Unreadable),
    }
}

/// Decodes the credential key; an encrypted key without a stored passphrase asks the user once.
/// A wrong stored passphrase, a cancelled prompt and garbage all count as unreadable (`None`).
async fn load_key<I: Interaction>(
    text: &SecretString,
    stored_passphrase: Option<&SecretString>,
    interaction: &I,
) -> Option<PrivateKey> {
    match decode_key(text, stored_passphrase) {
        Ok(key) => Some(key),
        Err(KeyProblem::Unreadable) => None,
        Err(KeyProblem::Encrypted) if stored_passphrase.is_some() => None,
        Err(KeyProblem::Encrypted) => {
            let typed = interaction.key_passphrase().await?;
            decode_key(text, Some(&typed)).ok()
        }
    }
}

/// Reads the agent's plain public keys (certificates are not offered). Bounded; any failure means
/// no identities.
async fn agent_identities(agent: &mut Agent, limit: Duration) -> Vec<PublicKey> {
    match tokio::time::timeout(limit, agent.request_identities()).await {
        Ok(Ok(all)) => all
            .into_iter()
            .filter_map(|id| match id {
                AgentIdentity::PublicKey { key, .. } => Some(key),
                AgentIdentity::Certificate { .. } => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Hash for RSA signatures: what the server supports best (SHA-512, then SHA-256), SHA-256 when it
/// did not announce its algorithms. Never SHA-1 unless the server offers nothing else.
async fn rsa_hash<H: client::Handler>(
    handle: &client::Handle<H>,
    limit: Duration,
) -> Result<Option<HashAlg>, SshError> {
    Ok(bounded(limit, handle.best_supported_rsa_hash())
        .await?
        .unwrap_or(Some(HashAlg::Sha256)))
}

fn outcome_of(result: russh::client::AuthResult) -> Outcome {
    match result {
        russh::client::AuthResult::Success => Outcome::Success,
        russh::client::AuthResult::Failure {
            remaining_methods, ..
        } => Outcome::Rejected(offered_from(&remaining_methods)),
    }
}

async fn agent_attempt<H: client::Handler>(
    handle: &mut client::Handle<H>,
    user: &str,
    agent: &mut Agent,
    key: &PublicKey,
    limit: Duration,
    sign_limit: Duration,
) -> Result<Outcome, SshError> {
    let hash = if key.algorithm().is_rsa() {
        rsa_hash(handle, limit).await?
    } else {
        None
    };
    // The agent signs inside this call, so its answer time is bounded together with the server's;
    // an agent that waits for a touch or a confirmation gets the longer sign limit.
    match tokio::time::timeout(
        sign_limit,
        handle.authenticate_publickey_with(user, key.clone(), hash, agent),
    )
    .await
    {
        Err(_) => Err(SshError::Timeout),
        Ok(Ok(result)) => Ok(outcome_of(result)),
        // The agent refused or failed to sign: this identity is out, the connection is fine.
        Ok(Err(_)) => Ok(Outcome::Skipped),
    }
}

async fn key_attempt<H: client::Handler>(
    handle: &mut client::Handle<H>,
    user: &str,
    key: PrivateKey,
    limit: Duration,
) -> Result<Outcome, SshError> {
    let hash = if key.algorithm().is_rsa() {
        rsa_hash(handle, limit).await?
    } else {
        None
    };
    let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
    Ok(outcome_of(
        bounded(limit, handle.authenticate_publickey(user, key)).await?,
    ))
}

/// Probes the server's methods with `none`, then works through the planner's attempts.
async fn authenticate<H: client::Handler, I: Interaction>(
    handle: &mut client::Handle<H>,
    params: &ConnectParams,
    interaction: &I,
) -> Result<(), SshError> {
    let user = match &params.username {
        Some(u) => u.clone(),
        None => interaction
            .username(&params.host)
            .await
            .ok_or_else(auth_failed)?,
    };
    // The host key was accepted during the handshake, so nothing secret has been sent yet; `none`
    // only asks which methods the server offers.
    let limit = params.connect_timeout;
    let mut offered = match bounded(limit, handle.authenticate_none(&user)).await? {
        russh::client::AuthResult::Success => return Ok(()),
        russh::client::AuthResult::Failure {
            remaining_methods, ..
        } => offered_from(&remaining_methods),
    };
    let stored_password = match &params.credential {
        Some(Credential::Password(p)) => Some(p),
        _ => None,
    };
    let (key_text, stored_passphrase) = match &params.credential {
        Some(Credential::PrivateKey { key, passphrase }) => (Some(key), passphrase.as_ref()),
        _ => (None, None),
    };

    // The credential key, when it decodes without asking, goes first among the agent's identities
    // (the user's explicit choice); an encrypted key without stored passphrase is only decoded at
    // its own attempt, after the agent had its chance.
    let mut key: Option<PrivateKey> = key_text.and_then(|t| decode_key(t, stored_passphrase).ok());
    let preferred = key.as_ref().map(|k| k.public_key().clone());
    let mut agent = None;
    let mut identities = Vec::new();
    if offered.publickey
        && let Some(mut connected) = tokio::time::timeout(limit, agent::connect())
            .await
            .ok()
            .flatten()
    {
        identities = agent::order_identities(
            agent_identities(&mut connected, limit).await,
            preferred.as_ref(),
        );
        agent = Some(connected);
    }

    let mut planner = AuthPlanner::new(Available {
        agent_identities: identities.len(),
        has_key: key_text.is_some(),
        has_password: stored_password.is_some(),
    });
    let mut key_unreadable = false;
    while let Some(attempt) = planner.next(offered) {
        let outcome = match attempt {
            Attempt::Agent(i) => match (agent.as_mut(), identities.get(i)) {
                (Some(agent), Some(identity)) => {
                    agent_attempt(
                        handle,
                        &user,
                        agent,
                        identity,
                        limit,
                        params.agent_sign_timeout,
                    )
                    .await?
                }
                _ => Outcome::Skipped,
            },
            Attempt::CredentialKey => {
                let loaded = match (key.take(), key_text) {
                    (Some(already), _) => Some(already),
                    (None, Some(text)) => load_key(text, stored_passphrase, interaction).await,
                    (None, None) => None,
                };
                match loaded {
                    Some(k) => key_attempt(handle, &user, k, limit).await?,
                    None => {
                        key_unreadable = true;
                        Outcome::Skipped
                    }
                }
            }
            Attempt::CredentialPassword => match stored_password {
                Some(password) => password_attempt(handle, &user, password, limit).await?,
                None => Outcome::Skipped,
            },
            // A cancelled prompt ends authentication, but the final error must still say that the
            // key was unreadable.
            Attempt::KeyboardInteractive => {
                keyboard_interactive_attempt(handle, &user, &params.host, interaction, limit)
                    .await
                    .map_err(|e| with_key_flag(e, key_unreadable))?
            }
            Attempt::TypedPassword => {
                let password = interaction
                    .password(&user, &params.host)
                    .await
                    .ok_or(SshError::AuthFailed { key_unreadable })?;
                password_attempt(handle, &user, &password, limit).await?
            }
        };
        match outcome {
            Outcome::Success => return Ok(()),
            Outcome::Rejected(next) => offered = next,
            Outcome::Skipped => {}
        }
    }
    Err(SshError::AuthFailed { key_unreadable })
}

/// How often the handshake deadline is checked.
const TICK: Duration = Duration::from_millis(50);

/// Runs the handshake, failing with `Timeout` once `limit` of waiting for the server has passed.
/// Time the handler spends on a user decision (`prompting` set) does not count.
async fn with_handshake_deadline<T>(
    fut: impl Future<Output = T>,
    prompting: &AtomicBool,
    limit: Duration,
) -> Result<T, SshError> {
    tokio::pin!(fut);
    let mut spent = Duration::ZERO;
    loop {
        tokio::select! {
            out = &mut fut => return Ok(out),
            () = tokio::time::sleep(TICK) => {
                if !prompting.load(Ordering::SeqCst) {
                    spent += TICK;
                    if spent >= limit {
                        return Err(SshError::Timeout);
                    }
                }
            }
        }
    }
}

/// Shuts the TCP socket down when it is dropped: when a connect is left at any step, and when the
/// session ends.
///
/// russh's `client::connect_stream` spawns the session task, which takes the stream, as soon as
/// it has read the server's identification line, and hands out the task's `JoinHandle` only after
/// the key exchange. A handshake that is dropped in between (our deadline, or the connect task
/// aborted because the tab was closed) drops that future but not the task: while a key exchange
/// is active the task does not look at its (now closed) command channel, so against a server that
/// goes silent it would wait on the socket forever. After the handshake the same holds for a
/// server that stops reading: the task hangs in a write and never sees the disconnect request
/// (M11 review #22). A clone of the socket, taken before the handshake and kept for the session's
/// lifetime (the session's `pump` owns it), lets this guard shut the connection down so the
/// task's read and write end and the task with them. The clone also keeps the connection open
/// after the task dropped its own half, so the guard must be dropped for the connection to close.
struct SocketGuard(std::net::TcpStream);

impl SocketGuard {
    fn new(stream: TcpStream) -> Result<(TcpStream, Self), SshError> {
        let std_stream = stream.into_std().map_err(|_| SshError::ConnectFailed)?;
        let clone = std_stream
            .try_clone()
            .map_err(|_| SshError::ConnectFailed)?;
        let stream = TcpStream::from_std(std_stream).map_err(|_| SshError::ConnectFailed)?;
        Ok((stream, Self(clone)))
    }
}

impl Drop for SocketGuard {
    fn drop(&mut self) {
        // A socket the peer or the task already closed reports an error; nothing is left to do.
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

impl Session {
    /// Connects, checks the host key, authenticates and starts a shell on a PTY.
    pub async fn connect<I: Interaction>(
        params: ConnectParams,
        interaction: Arc<I>,
    ) -> Result<(Session, mpsc::Receiver<SessionEvent>), SshError> {
        // Before any file access or network traffic: a host that cannot be recorded safely in
        // `known_hosts` is never connected to.
        crate::known_hosts::validate_host(&params.host)?;
        let known_hosts = KnownHosts::new(&params.known_hosts);
        let confirmed = params
            .confirmed_hosts
            .as_ref()
            .map(KnownHosts::new)
            .or_else(|| params.confirmed_in_memory.clone());
        let mut config = client_config(params.keepalive_secs);
        let stored = {
            let (store, host, port) = (known_hosts.clone(), params.host.clone(), params.port);
            crate::known_hosts::blocking(move || store.stored_algorithms(&host, port)).await?
        };
        // An unreadable confirmed file adds nothing here; the handler then asks (never trusts).
        let confirmed_algorithms = match &confirmed {
            Some(store) => {
                let (store, host, port) = (store.clone(), params.host.clone(), params.port);
                crate::known_hosts::blocking(move || store.stored_algorithms(&host, port))
                    .await
                    .unwrap_or_default()
            }
            None => Vec::new(),
        };
        restrict_host_key_algorithms(
            &mut config,
            &stored_algorithms(confirmed_algorithms, stored),
        );

        // Name resolution and the TCP connect get the whole timeout.
        let stream = match tokio::time::timeout(
            params.connect_timeout,
            TcpStream::connect((params.host.as_str(), params.port)),
        )
        .await
        {
            Err(_) => return Err(SshError::Timeout),
            Ok(Err(_)) => return Err(SshError::ConnectFailed),
            Ok(Ok(stream)) => stream,
        };
        let _ = stream.set_nodelay(true);
        let (stream, socket_guard) = SocketGuard::new(stream)?;

        let rejection: Rejection = Rejection::default();
        let prompting = Arc::new(AtomicBool::new(false));
        let handler = ClientHandler {
            host: params.host.clone(),
            port: params.port,
            known_hosts,
            confirmed,
            interaction: Arc::clone(&interaction),
            rejection: Arc::clone(&rejection),
            prompting: Arc::clone(&prompting),
            pending_trust: PendingTrust::default(),
        };
        // The handler moves into the connection; this copy shares its parked trust decision.
        let trust = handler.clone();
        let handshake = client::connect_stream(Arc::new(config), stream, handler);
        let mut handle =
            match with_handshake_deadline(handshake, &prompting, params.connect_timeout).await? {
                Ok(handle) => handle,
                Err(e) => {
                    let parked = rejection.lock().ok().and_then(|mut slot| slot.take());
                    return Err(parked.unwrap_or(match e {
                        russh::Error::IO(_) | russh::Error::ConnectionTimeout => {
                            SshError::ConnectFailed
                        }
                        _ => SshError::Protocol,
                    }));
                }
            };
        // The key exchange is verified: only now is the user's decision about the key written.
        trust.apply_pending_trust().await?;

        authenticate(&mut handle, &params, interaction.as_ref()).await?;

        let channel =
            match tokio::time::timeout(params.connect_timeout, handle.channel_open_session()).await
            {
                Err(_) => return Err(SshError::Timeout),
                Ok(Err(_)) => return Err(SshError::Protocol),
                Ok(Ok(channel)) => channel,
            };
        let (mut reader, writer) = channel.split();
        writer
            .request_pty(true, "xterm-256color", params.cols, params.rows, 0, 0, &[])
            .await
            .map_err(io_to_lost)?;
        let pty_reply = async {
            loop {
                match reader.wait().await {
                    Some(ChannelMsg::Success) => return Ok(()),
                    Some(ChannelMsg::Failure) | None => return Err(SshError::Protocol),
                    Some(_) => {}
                }
            }
        };
        tokio::time::timeout(params.connect_timeout, pty_reply)
            .await
            .map_err(|_| SshError::Timeout)??;
        writer.request_shell(false).await.map_err(io_to_lost)?;

        let (tx, rx) = mpsc::channel(EVENT_QUEUE);
        let stop = Arc::new(Notify::new());
        let closed = Arc::new(AtomicBool::new(false));
        let (alive, alive_rx) = mpsc::channel(1);
        let (sftp_opener, sftp_requests) =
            sftp::requests(params.connect_timeout, Arc::clone(&closed));
        tokio::spawn(pump(
            Connection {
                handle,
                socket: socket_guard,
                _alive: alive_rx,
            },
            reader,
            tx,
            Arc::clone(&stop),
            Arc::clone(&closed),
            sftp_requests,
        ));
        Ok((
            Session {
                writer,
                stop,
                closed,
                alive,
                sftp: sftp_opener,
            },
            rx,
        ))
    }

    /// Sends input. Waits while the SSH window or russh's queue is full; returns an error once
    /// the session ended, also when the write was waiting for a connection that is stuck.
    pub async fn write(&self, data: Vec<u8>) -> Result<(), SshError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(SshError::Closed);
        }
        tokio::select! {
            sent = self.writer.data_bytes(data) => sent.map_err(|_| self.gone()),
            () = self.alive.closed() => Err(self.gone()),
        }
    }

    pub async fn resize(&self, cols: u32, rows: u32) -> Result<(), SshError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(SshError::Closed);
        }
        tokio::select! {
            sent = self.writer.window_change(cols, rows, 0, 0) => sent.map_err(|_| self.gone()),
            () = self.alive.closed() => Err(self.gone()),
        }
    }

    /// Opens SFTP on this session's connection, for as long as the session runs.
    pub fn sftp_opener(&self) -> SftpOpener {
        self.sftp.clone()
    }

    /// Ends the session; the events channel then yields `Closed(ClosedByUser)`.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.stop.notify_one();
    }

    fn gone(&self) -> SshError {
        if self.closed.load(Ordering::SeqCst) {
            SshError::Closed
        } else {
            SshError::ConnectionLost
        }
    }
}

impl Drop for Session {
    /// A dropped handle ends the connection even when the consumer keeps the receiver (it then
    /// still gets `Closed(ClosedByUser)`). `close` only sets a flag and stores a wake-up permit, so
    /// it never blocks and calling it again after an explicit `close` is harmless.
    fn drop(&mut self) {
        self.close();
    }
}

enum Flow {
    Continue,
    UserClose,
    ReceiverGone,
}

/// Hands one event to the consumer. Blocks while the queue is full, which stops reading from the
/// channel and so, through russh's own bounded channel and the SSH window, the server.
async fn deliver(tx: &mpsc::Sender<SessionEvent>, stop: &Notify, event: SessionEvent) -> Flow {
    tokio::select! {
        sent = tx.send(event) => if sent.is_ok() { Flow::Continue } else { Flow::ReceiverGone },
        () = stop.notified() => Flow::UserClose,
    }
}

/// What the session holds of the connection besides its channel. Dropped (and so the socket shut
/// down and every waiting `Session::write` released) when `pump` returns.
struct Connection<H: client::Handler> {
    handle: client::Handle<H>,
    socket: SocketGuard,
    /// Its sender is `Session::alive`.
    _alive: mpsc::Receiver<()>,
}

impl<H: client::Handler> Connection<H> {
    /// Asks the server politely to end the connection and waits for russh's task to finish, at most
    /// [`CLOSE_GRACE`]; then shuts the socket down. The bound matters: against a server that stopped
    /// reading, russh's task hangs in a write and its queue is full, so the disconnect request is
    /// never taken (M11 review #22); the shutdown makes that write fail and the task end.
    async fn end(self) {
        let Self {
            mut handle,
            socket,
            _alive,
        } = self;
        let polite = async {
            if handle
                .disconnect(Disconnect::ByApplication, "", "en")
                .await
                .is_ok()
            {
                let _ = (&mut handle).await;
            }
        };
        let _ = tokio::time::timeout(CLOSE_GRACE, polite).await;
        drop(socket);
    }
}

/// Waits for the open that is under way, if there is one. The future stays where it is until it is
/// done, so dropping this wait loses nothing.
async fn finish<F: Future<Output = ()> + Unpin>(opening: &mut Option<F>) {
    match opening {
        Some(open) => {
            open.await;
            *opening = None;
        }
        None => std::future::pending().await,
    }
}

/// Owns the connection: reads the shell channel until the session ends, and opens the channels
/// SFTP asks for next to it. Never waits for an open alone, which would deadlock as soon as shell
/// output waits (russh delivers it from the same task that confirms the new channel).
async fn pump<H: client::Handler>(
    connection: Connection<H>,
    mut reader: russh::ChannelReadHalf,
    tx: mpsc::Sender<SessionEvent>,
    stop: Arc<Notify>,
    closed: Arc<AtomicBool>,
    mut sftp_requests: sftp::OpenRequests,
) {
    let mut exit: Option<u32> = None;
    let mut exited = false;
    // The one channel open under way.
    let mut opening = None;
    // `None`: nobody listens any more, so there is nobody to tell.
    let reason = loop {
        let msg = tokio::select! {
            biased;
            () = stop.notified() => break Some(CloseReason::ClosedByUser),
            // The receiver was dropped (the app aborts the task that reads it when a tab closes):
            // end the connection now, not only when the next output finds nobody to take it.
            () = tx.closed() => break None,
            // Both come before the shell channel, which a flood keeps ready all the time.
            () = finish(&mut opening) => continue,
            Some(answer) = sftp_requests.queue.recv(), if opening.is_none() => {
                let open = sftp::serve(&connection.handle, answer, sftp_requests.limit);
                opening = Some(Box::pin(open));
                continue;
            }
            msg = reader.wait() => msg,
        };
        let data = match msg {
            Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => data,
            Some(ChannelMsg::ExitStatus { exit_status }) => {
                exit = Some(exit_status);
                exited = true;
                continue;
            }
            Some(ChannelMsg::ExitSignal { .. }) => {
                exited = true;
                continue;
            }
            Some(ChannelMsg::Close) => break Some(CloseReason::Exit(exit)),
            None if exited => break Some(CloseReason::Exit(exit)),
            None => break Some(CloseReason::ConnectionLost),
            Some(_) => continue,
        };
        match deliver(&tx, &stop, SessionEvent::Output(data.to_vec())).await {
            Flow::Continue => {}
            Flow::UserClose => break Some(CloseReason::ClosedByUser),
            Flow::ReceiverGone => break None,
        }
    };
    closed.store(true, Ordering::SeqCst);
    // Before the connection is torn down: the SFTP pipes let go of their channels, which russh's
    // session loop may be parked on, and nobody waits for a channel any more.
    sftp_requests.end();
    drop(opening);
    // Release russh's channel first: its session loop may be parked on a full channel.
    drop(reader);
    connection.end().await;
    if let Some(reason) = reason {
        let _ = tx.send(SessionEvent::Closed(reason)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interaction::{
        HostKeyChangedDecision, HostKeyChangedPrompt, HostKeyDecision, HostKeyPrompt,
    };
    use russh::client::Prompt;
    use russh::keys::EcdsaCurve;
    use std::collections::VecDeque;

    /// Answers every keyboard-interactive prompt with "x"; nothing else is asked in these tests.
    struct Answering;

    impl Interaction for Answering {
        async fn host_key(&self, _: HostKeyPrompt) -> HostKeyDecision {
            HostKeyDecision::Reject
        }
        async fn host_key_changed(&self, _: HostKeyChangedPrompt) -> HostKeyChangedDecision {
            HostKeyChangedDecision::Reject
        }
        async fn keyboard_interactive(&self, round: KiRound) -> Option<Vec<SecretString>> {
            Some(
                round
                    .prompts
                    .iter()
                    .map(|_| SecretString::from("x"))
                    .collect(),
            )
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

    /// Replies from a queue and counts the answers it received.
    struct Scripted {
        replies: VecDeque<KeyboardInteractiveAuthResponse>,
        calls: usize,
    }

    impl KiTransport for Scripted {
        async fn respond(
            &mut self,
            _answers: Vec<String>,
        ) -> Result<KeyboardInteractiveAuthResponse, SshError> {
            self.calls += 1;
            Ok(self.replies.pop_front().expect("more replies than rounds"))
        }
    }

    fn info() -> KeyboardInteractiveAuthResponse {
        KeyboardInteractiveAuthResponse::InfoRequest {
            name: String::new(),
            instructions: String::new(),
            prompts: vec![Prompt {
                prompt: "Password: ".into(),
                echo: false,
            }],
        }
    }

    /// The server asks `rounds` times in total, then (if `then_success`) accepts.
    async fn run(rounds: usize, then_success: bool) -> (Result<Outcome, SshError>, usize) {
        let mut replies: VecDeque<_> = (1..rounds).map(|_| info()).collect();
        if then_success {
            replies.push_back(KeyboardInteractiveAuthResponse::Success);
        }
        let mut transport = Scripted { replies, calls: 0 };
        let out = keyboard_interactive_rounds(info(), &mut transport, "h", &Answering).await;
        (out, transport.calls)
    }

    #[tokio::test]
    async fn keyboard_interactive_accepts_a_success_after_the_last_allowed_round() {
        // The reply to the 5th answer is Success: it must be honoured, not dropped with the loop.
        let (out, calls) = run(MAX_KI_ROUNDS, true).await;
        assert!(matches!(out, Ok(Outcome::Success)), "{:?}", out.map(|_| ()));
        assert_eq!(calls, MAX_KI_ROUNDS);
    }

    #[tokio::test]
    async fn keyboard_interactive_gives_up_after_too_many_rounds() {
        // A 6th request is refused: MAX_KI_ROUNDS answers were sent, no more.
        let (out, calls) = run(MAX_KI_ROUNDS + 1, false).await;
        assert!(matches!(out, Ok(Outcome::Rejected(_))));
        assert_eq!(calls, MAX_KI_ROUNDS);
    }

    #[test]
    fn client_config_sets_keepalive_or_none() {
        let c = client_config(30);
        assert_eq!(c.keepalive_interval, Some(Duration::from_secs(30)));
        assert_eq!(c.keepalive_max, 3);
        assert_eq!(client_config(0).keepalive_interval, None);
        // No inactivity timeout: russh restarts it only on a non-keepalive loop pass, and its clock
        // keeps counting while the computer sleeps, so after a sleep longer than the limit a
        // healthy idle session would end at wake (Docs/DECISIONS.md, M11 review #22).
        assert_eq!(c.inactivity_timeout, None);
        assert_eq!(client_config(0).inactivity_timeout, None);
    }

    /// M11 review #24: the types this device confirmed are offered first, whatever the synced
    /// `known_hosts` lists (an added ECDSA line ahead of them, or no line at all).
    #[test]
    fn the_confirmed_host_key_types_are_offered_first() {
        let p256 = Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP256,
        };
        for known in [vec![p256.clone(), Algorithm::Ed25519], vec![]] {
            let mut config = client_config(30);
            restrict_host_key_algorithms(
                &mut config,
                &stored_algorithms(vec![Algorithm::Ed25519], known.clone()),
            );
            assert_eq!(config.preferred.key[0], Algorithm::Ed25519, "{known:?}");
            assert_eq!(
                config.preferred.key.len(),
                if known.is_empty() { 1 } else { 2 }
            );
        }
        // nothing confirmed: `known_hosts` alone, in its order
        assert_eq!(
            stored_algorithms(vec![], vec![p256.clone(), Algorithm::Ed25519]),
            [p256, Algorithm::Ed25519]
        );
    }

    fn offered<T: AsRef<str>>(list: &[T]) -> Vec<&str> {
        list.iter().map(AsRef::as_ref).collect()
    }

    /// The exact offered lists, in preference order (Docs/DECISIONS.md, "M6 security review: SSH
    /// algorithm policy"). Any algorithm a russh upgrade adds, drops or reorders fails here and has
    /// to be reviewed; update this test and the decision together.
    #[test]
    fn client_config_offers_exactly_the_reviewed_algorithms() {
        let p = client_config(30).preferred;
        assert_eq!(
            offered(&p.kex),
            [
                "mlkem768x25519-sha256",
                "curve25519-sha256",
                "curve25519-sha256@libssh.org",
                "diffie-hellman-group-exchange-sha256",
                "diffie-hellman-group18-sha512",
                "diffie-hellman-group17-sha512",
                "diffie-hellman-group16-sha512",
                "diffie-hellman-group15-sha512",
                "diffie-hellman-group14-sha256",
                // extension markers, not algorithms
                "ext-info-c",
                "ext-info-s",
                "kex-strict-c-v00@openssh.com",
                "kex-strict-s-v00@openssh.com",
            ],
            "key exchange"
        );
        assert_eq!(
            offered(&p.cipher),
            [
                "chacha20-poly1305@openssh.com",
                "aes256-gcm@openssh.com",
                "aes256-ctr",
                "aes192-ctr",
                "aes128-ctr",
            ],
            "ciphers"
        );
        assert_eq!(
            offered(&p.mac),
            [
                "hmac-sha2-512-etm@openssh.com",
                "hmac-sha2-256-etm@openssh.com",
                "hmac-sha2-512",
                "hmac-sha2-256",
            ],
            "MACs"
        );
        assert_eq!(
            p.key.as_ref(),
            [
                Algorithm::Ed25519,
                Algorithm::Ecdsa {
                    curve: EcdsaCurve::NistP256
                },
                Algorithm::Ecdsa {
                    curve: EcdsaCurve::NistP384
                },
                Algorithm::Ecdsa {
                    curve: EcdsaCurve::NistP521
                },
                Algorithm::Rsa {
                    hash: Some(HashAlg::Sha512)
                },
                Algorithm::Rsa {
                    hash: Some(HashAlg::Sha256)
                },
            ],
            "host key algorithms"
        );
        assert_eq!(
            offered(&p.compression),
            ["none", "zlib", "zlib@openssh.com"],
            "compression"
        );
    }

    /// Second line of defence with its own message: even if the exact lists above are updated by
    /// mistake, a SHA-1, CBC, 3DES, group1 or plain `ssh-rsa` entry must not slip in.
    #[test]
    fn client_config_offers_no_weak_algorithms() {
        let p = client_config(30).preferred;
        for name in offered(&p.kex) {
            for weak in ["sha1", "group1-"] {
                assert!(!name.contains(weak), "weak key exchange offered: {name}");
            }
        }
        for name in offered(&p.cipher) {
            for weak in ["cbc", "3des", "arcfour", "none"] {
                assert!(!name.contains(weak), "weak cipher offered: {name}");
            }
        }
        for name in offered(&p.mac) {
            for weak in ["sha1", "md5", "none"] {
                assert!(!name.contains(weak), "weak MAC offered: {name}");
            }
        }
        // plain `ssh-rsa` (an RSA signature over SHA-1) is no longer offered by OpenSSH either
        assert!(
            !p.key.contains(&Algorithm::Rsa { hash: None }),
            "ssh-rsa (SHA-1) host key offered: {:?}",
            p.key
        );
    }

    #[test]
    fn client_config_bounds_the_data_in_flight() {
        let c = client_config(30);
        assert_eq!(c.window_size, 512 * 1024);
        assert_eq!(c.channel_buffer_size, 4);
        assert_eq!(c.maximum_packet_size, 32 * 1024);
        assert_eq!(EVENT_QUEUE, 4);
    }
}
