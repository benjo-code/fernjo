//! The SFTP channel: a second channel on a tab's SSH connection.
//!
//! russh delivers channel data inside the connection's task, so a channel nobody reads stalls the
//! whole connection, the terminal included. And `russh-sftp` hands out no task handles: when its
//! reading task has ended while a write waits for SSH window, its stream stays alive and unread.
//! `russh-sftp` therefore never gets the SSH channel. It works on an in-memory pipe, and [`copy`]
//! moves the bytes between the pipe and the channel; it can stop at any moment, which lets go of
//! both halves of the channel.
//!
//! The russh handle belongs to the session's `pump` task. [`SftpOpener`] asks that task to open the
//! channel; `pump` polls the open next to the shell channel (opening it from inside its loop would
//! deadlock while shell output waits).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use russh::client::{self, Msg};
use russh::{Channel, ChannelMsg, ChannelReadHalf, ChannelWriteHalf};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::timeout;

use super::client::Link;
use super::{SftpClient, SftpError, SftpOptions};

/// Bytes the pipe between the channel and `russh-sftp` holds in each direction.
const PIPE_LEN: usize = 64 * 1024;
/// Most bytes taken from the pipe at once.
const CHUNK: usize = 32 * 1024;
/// Wait for the channel's close message to be queued.
const CLOSE_WAIT: Duration = Duration::from_secs(2);

/// Where `pump` sends the answer to one request for a channel.
type Answer = oneshot::Sender<Result<Opened, SftpError>>;

/// Opens SFTP on the connection of one session. Cheap to clone; it does not keep the session alive.
#[derive(Clone)]
pub struct SftpOpener {
    requests: mpsc::Sender<Answer>,
    ending: Ending,
    /// The session's connect timeout.
    limit: Duration,
}

impl std::fmt::Debug for SftpOpener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SftpOpener")
            .field("session_ending", &self.session_ending())
            .finish_non_exhaustive()
    }
}

impl SftpOpener {
    /// Opens a session channel with subsystem `sftp`, both steps bounded by the connect timeout,
    /// and greets the server. A server that offers no file access answers
    /// [`SftpError::Unavailable`], whether it refuses the subsystem or ends the channel (or sends
    /// something else) instead of the greeting.
    ///
    /// The channel can only open while the session's output is taken: do not await this where the
    /// events of [`Session::connect`](crate::Session::connect) are received. The future must be
    /// awaited to completion or dropped: one that is kept but no longer polled may leave a channel
    /// that nobody reads, and such a channel stalls the whole connection, the terminal included
    /// (see the module documentation).
    pub async fn open(&self, options: SftpOptions) -> Result<SftpClient, SftpError> {
        if self.session_ending() {
            return Err(SftpError::SessionEnded);
        }
        let mut ending = self.ending.clone();
        let result = tokio::select! {
            biased;
            () = ending.wait() => return Err(SftpError::SessionEnded),
            result = self.start(options) => result,
        };
        // Whatever failed, or succeeded, as the session ended: the session is the reason.
        if self.session_ending() {
            return Err(SftpError::SessionEnded);
        }
        result
    }

    /// True from the moment the session started to end, before the connection is torn down.
    pub fn session_ending(&self) -> bool {
        self.ending.is_set()
    }

    async fn start(&self, options: SftpOptions) -> Result<SftpClient, SftpError> {
        let channel = timeout(self.limit, async {
            let (answer, reply) = oneshot::channel();
            // Either fails only when `pump` is gone.
            self.requests
                .send(answer)
                .await
                .map_err(|_| SftpError::SessionEnded)?;
            reply.await.map_err(|_| SftpError::SessionEnded)?
        })
        .await
        .map_err(|_| SftpError::TimedOut)??;
        let (reader, writer) = timeout(self.limit, channel.start_sftp())
            .await
            .map_err(|_| SftpError::TimedOut)??;

        let (near, far) = tokio::io::duplex(PIPE_LEN);
        let client = SftpClient::attach(near, options);
        tokio::spawn(copy(
            reader,
            writer,
            far,
            client.link(),
            self.ending.clone(),
            options.delivery_timeout,
        ));
        // Bounded by the request timeout. A client that fails here is dropped, which ends `copy`.
        // A server that took the subsystem and then ends the channel (no `sftp-server` program),
        // or sends something that is no greeting (a shell startup file that prints), offers no
        // file access: "lost" would invite the user to try the same again. A slow greeting stays a
        // timeout, and `open` tells the end of the session.
        client.greet().await.map_err(|error| match error {
            SftpError::Lost => SftpError::Unavailable,
            error => error,
        })?;
        Ok(client)
    }
}

/// Whether the session has started to end.
#[derive(Clone)]
struct Ending {
    /// Set by [`Session::close`](crate::Session::close) at once, and by `pump` when it ends.
    closed: Arc<AtomicBool>,
    /// Set by `pump` before it tears the connection down; also over when `pump` is gone.
    signal: watch::Receiver<bool>,
}

impl Ending {
    fn is_set(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
            || *self.signal.borrow()
            || self.signal.has_changed().is_err()
    }

    /// Resolves once `pump` says so.
    async fn wait(&mut self) {
        // An error means `pump` is gone, which is the end as well.
        let _ = self.signal.wait_for(|ending| *ending).await;
    }
}

/// What `pump` holds: the requests for channels and the word that the session ends.
pub(crate) struct OpenRequests {
    pub(crate) queue: mpsc::Receiver<Answer>,
    /// The session's connect timeout.
    pub(crate) limit: Duration,
    ending: watch::Sender<bool>,
}

impl OpenRequests {
    /// The session ends: every pipe lets go of its channel and every open, waiting or to come,
    /// fails.
    pub(crate) fn end(self) {
        self.ending.send_replace(true);
    }
}

/// The two ends of the way from [`SftpOpener`] to `pump`. `closed` is the session's flag.
pub(crate) fn requests(limit: Duration, closed: Arc<AtomicBool>) -> (SftpOpener, OpenRequests) {
    let (requests, queue) = mpsc::channel(1);
    let (ending, signal) = watch::channel(false);
    let opener = SftpOpener {
        requests,
        ending: Ending { closed, signal },
        limit,
    };
    let pump = OpenRequests {
        queue,
        limit,
        ending,
    };
    (opener, pump)
}

/// Opens one session channel and hands it to whoever asked. `pump` polls this inside its loop.
pub(crate) async fn serve<H: client::Handler>(
    handle: &client::Handle<H>,
    answer: Answer,
    limit: Duration,
) {
    if answer.is_closed() {
        return;
    }
    let result = match timeout(limit, handle.channel_open_session()).await {
        Err(_) => Err(SftpError::TimedOut),
        // The server grants no second channel.
        Ok(Err(russh::Error::ChannelOpenFailure(_))) => Err(SftpError::Unavailable),
        Ok(Err(_)) => Err(SftpError::SessionEnded),
        Ok(Ok(channel)) => Ok(Opened(Some(channel))),
    };
    // Nobody may be waiting any more: the channel then comes back and is dropped, so closed.
    let _ = answer.send(result);
}

/// A channel that is open on the server and not yet copied. Dropping it closes it there.
pub(crate) struct Opened(Option<Channel<Msg>>);

impl Opened {
    /// Asks for the `sftp` subsystem and waits for the answer.
    async fn start_sftp(mut self) -> Result<(ChannelReadHalf, ChannelWriteHalf<Msg>), SftpError> {
        let channel = self.0.as_mut().ok_or(SftpError::SessionEnded)?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|_| SftpError::SessionEnded)?;
        loop {
            match channel.wait().await {
                Some(ChannelMsg::Success) => break,
                Some(ChannelMsg::Failure | ChannelMsg::Eof | ChannelMsg::Close) => {
                    return Err(SftpError::Unavailable);
                }
                // The connection is gone.
                None => return Err(SftpError::SessionEnded),
                Some(_) => {}
            }
        }
        let channel = self.0.take().ok_or(SftpError::SessionEnded)?;
        Ok(channel.split())
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        let Some(channel) = self.0.take() else { return };
        // The reading half goes first: it must never hold the connection up.
        let (reader, writer) = channel.split();
        drop(reader);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(close(writer));
        }
    }
}

async fn close(writer: ChannelWriteHalf<Msg>) {
    // Fails when the connection is gone, and then there is nothing to close.
    let _ = timeout(CLOSE_WAIT, writer.close()).await;
}

/// Copies between the channel and the pipe `russh-sftp` works on, until one of these: the server
/// ends the channel; `russh-sftp` does not take data within `delivery` (it never leaves data
/// waiting, so its reader is gone); the client's stream is dropped (lost or closed); the session
/// ends. Then both directions stop at once, the client is cut and the channel closed.
async fn copy(
    mut reader: ChannelReadHalf,
    writer: ChannelWriteHalf<Msg>,
    pipe: DuplexStream,
    mut link: Link,
    mut ending: Ending,
    delivery: Duration,
) {
    let (mut from_client, mut to_client) = tokio::io::split(pipe);
    // Owns the channel's reading half, so the half is released the moment the copying stops.
    let inbound = async move {
        while let Some(message) = reader.wait().await {
            match message {
                ChannelMsg::Data { data } => {
                    let delivered = timeout(delivery, to_client.write_all(&data)).await;
                    if !matches!(delivered, Ok(Ok(()))) {
                        break;
                    }
                }
                ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }
    };
    // Waits for SSH window as long as it takes: the other branches end it.
    let channel = &writer;
    let outbound = async move {
        let mut buffer = vec![0; CHUNK];
        while let Ok(read @ 1..) = from_client.read(&mut buffer).await {
            if channel.data_bytes(buffer[..read].to_vec()).await.is_err() {
                break;
            }
        }
    };
    tokio::select! {
        () = ending.wait() => {}
        () = link.stream_dropped() => {}
        () = inbound => {}
        () = outbound => {}
    }
    link.sever();
    close(writer).await;
}

#[cfg(test)]
mod tests;
