//! The client: requests to the server, the end of a lost channel, and listings.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};

use russh_sftp::client::error::Error as ReplyError;
use russh_sftp::client::{Config, RawSftpSession};
use russh_sftp::protocol::{FileAttributes, SftpHandle, StatusCode};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::watch;

use super::{
    MAX_EMPTY_REPLIES, MAX_LISTING_ENTRIES, MAX_LISTING_NAME_BYTES, MAX_NAME_LEN, MAX_PACKET_LEN,
    MAX_PATH_LEN, RemotePath, SftpError, SftpOptions,
};

/// What an entry is, from the file type in its permissions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Folder,
    File,
    Link,
    /// A special file, or the server sent no type.
    Other,
}

/// What the server says about one path. Anything it did not send is `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    pub kind: EntryKind,
    pub size: Option<u64>,
    /// File type and permission bits.
    pub permissions: Option<u32>,
    /// Seconds since 1970.
    pub mtime: Option<u32>,
}

/// One entry of a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// One path component as the server sent it, at most 1024 bytes.
    pub name: Vec<u8>,
    pub kind: EntryKind,
    pub size: Option<u64>,
    pub mtime: Option<u32>,
}

/// A folder as far as it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub path: RemotePath,
    /// In the order of the server, without `.` and `..`.
    pub entries: Vec<Entry>,
    /// There is more than the limits of a listing allow.
    pub truncated: bool,
    /// Entries whose names cannot be used (empty, too long, with `/` or NUL).
    pub left_out: u64,
}

fn kind_of(permissions: Option<u32>) -> EntryKind {
    match permissions.map(|bits| bits & 0o170000) {
        Some(0o040000) => EntryKind::Folder,
        Some(0o100000) => EntryKind::File,
        Some(0o120000) => EntryKind::Link,
        _ => EntryKind::Other,
    }
}

impl From<FileAttributes> for Stat {
    fn from(attrs: FileAttributes) -> Self {
        Self {
            kind: kind_of(attrs.permissions),
            size: attrs.size,
            permissions: attrs.permissions,
            mtime: attrs.mtime,
        }
    }
}

/// The switch that severs the stream under `russh-sftp`.
///
/// `russh-sftp` hands out no task handles, and its writing task does not look for the end of the
/// session while a write waits for the stream. Cutting fails both halves and wakes whoever waits on
/// them, so both tasks end and drop the stream, whatever the peer does.
#[derive(Default)]
struct Cut {
    done: AtomicBool,
    reader: Mutex<Option<Waker>>,
    writer: Mutex<Option<Waker>>,
}

impl Cut {
    fn cut(&self) {
        self.done.store(true, Ordering::SeqCst);
        for slot in [&self.reader, &self.writer] {
            let waker = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(waker) = waker {
                waker.wake();
            }
        }
    }

    fn is_cut(&self) -> bool {
        self.done.load(Ordering::SeqCst)
    }

    /// Fails once cut. The waker is stored before the check, so a later cut wakes it.
    fn check(&self, slot: &Mutex<Option<Waker>>, cx: &Context<'_>) -> io::Result<()> {
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(cx.waker().clone());
        if self.is_cut() {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the SFTP client was closed",
            ));
        }
        Ok(())
    }
}

/// The stream `russh-sftp` works on.
struct Severable<S> {
    stream: S,
    cut: Arc<Cut>,
    /// Dropped after `stream` (field order): the receiver learns that the stream is gone.
    _gone: watch::Sender<()>,
}

impl<S: AsyncRead + Unpin> AsyncRead for Severable<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.cut.check(&self.cut.reader, cx)?;
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Severable<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.cut.check(&self.cut.writer, cx)?;
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.cut.check(&self.cut.writer, cx)?;
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.cut.check(&self.cut.writer, cx)?;
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// The tie between a client and whoever feeds its stream.
pub(super) struct Link {
    cut: Arc<Cut>,
    gone: watch::Receiver<()>,
}

impl Link {
    /// Closes the client.
    pub(super) fn sever(&self) {
        self.cut.cut();
    }

    /// Resolves once the client's stream is dropped.
    pub(super) async fn stream_dropped(&mut self) {
        while self.gone.changed().await.is_ok() {}
    }
}

/// A client for one SFTP channel; clones share it. Dropping the last clone closes it.
///
/// Once the channel is lost (see [`SftpError::is_lost`]) every call answers [`SftpError::Lost`].
#[derive(Clone)]
pub struct SftpClient {
    inner: Arc<Inner>,
}

struct Inner {
    raw: RawSftpSession,
    cut: Arc<Cut>,
    gone: watch::Receiver<()>,
    options: SftpOptions,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.cut.cut();
    }
}

impl std::fmt::Debug for SftpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SftpClient")
            .field("lost", &self.is_lost())
            .finish_non_exhaustive()
    }
}

impl SftpClient {
    /// Greets the server on `stream`, which must already speak SFTP.
    pub async fn start<S>(stream: S, options: SftpOptions) -> Result<Self, SftpError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let client = Self::attach(stream, options);
        client.greet().await?;
        Ok(client)
    }

    /// Sets the client on `stream` without a word to the server yet; [`Self::greet`] comes next.
    /// Split from [`Self::start`] so that [`Self::link`] can be taken in between.
    pub(super) fn attach<S>(stream: S, options: SftpOptions) -> Self
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let cut = Arc::new(Cut::default());
        let (gone_tx, gone) = watch::channel(());
        let stream = Severable {
            stream,
            cut: cut.clone(),
            _gone: gone_tx,
        };
        let timeout = options.request_timeout;
        // `russh-sftp` counts whole seconds.
        let seconds = timeout.as_secs() + u64::from(timeout.subsec_nanos() > 0);
        let config = Config {
            max_packet_len: MAX_PACKET_LEN,
            request_timeout_secs: seconds.max(1),
            ..Config::default()
        };
        let raw = RawSftpSession::new_with_config(stream, config);
        Self {
            inner: Arc::new(Inner {
                raw,
                cut,
                gone,
                options,
            }),
        }
    }

    /// The protocol's greeting.
    pub(super) async fn greet(&self) -> Result<(), SftpError> {
        self.request(self.inner.raw.init()).await?;
        Ok(())
    }

    /// For whoever feeds the stream. It does not keep the client alive.
    pub(super) fn link(&self) -> Link {
        Link {
            cut: self.inner.cut.clone(),
            gone: self.inner.gone.clone(),
        }
    }

    /// The raw session, for tests that need requests nobody awaits through the client.
    #[cfg(test)]
    pub(super) fn raw(&self) -> &RawSftpSession {
        &self.inner.raw
    }

    /// The folder the server reports for `.`: the home folder.
    pub async fn home(&self) -> Result<RemotePath, SftpError> {
        self.real_path(b".".to_vec()).await
    }

    /// The path the user typed, as the server resolves it. A relative one starts at `current`.
    pub async fn resolve_typed(
        &self,
        current: &RemotePath,
        text: &str,
    ) -> Result<RemotePath, SftpError> {
        if text.is_empty() || text.len() > MAX_PATH_LEN {
            return Err(SftpError::InvalidPath);
        }
        let mut bytes = Vec::new();
        if !text.starts_with('/') {
            bytes.extend_from_slice(current.as_bytes());
            bytes.push(b'/');
        }
        bytes.extend_from_slice(text.as_bytes());
        let path = RemotePath::new(bytes)?;
        self.real_path(path.as_bytes().to_vec()).await
    }

    /// Reads a folder, up to the limits of a listing. Dropping the future closes the folder on the
    /// server.
    pub async fn list(&self, path: &RemotePath) -> Result<Listing, SftpError> {
        tokio::time::timeout(self.inner.options.listing_timeout, self.read_folder(path))
            .await
            .unwrap_or(Err(SftpError::ListingFailed))
    }

    /// What is at `path`, links followed; `None` when nothing is there.
    pub async fn stat(&self, path: &RemotePath) -> Result<Option<Stat>, SftpError> {
        let reply = self.request(self.inner.raw.stat(path.as_bytes().to_vec()));
        found(reply.await.map(|reply| reply.attrs))
    }

    /// What is at `path`, a link itself; `None` when nothing is there.
    pub async fn lstat(&self, path: &RemotePath) -> Result<Option<Stat>, SftpError> {
        let reply = self.request(self.inner.raw.lstat(path.as_bytes().to_vec()));
        found(reply.await.map(|reply| reply.attrs))
    }

    /// Whether the channel is gone.
    pub fn is_lost(&self) -> bool {
        self.inner.cut.is_cut() || self.inner.gone.has_changed().is_err()
    }

    /// Ends the client at once, for every clone; requests that wait fail.
    pub fn close(&self) {
        self.inner.cut.cut();
    }

    /// Resolves once the client's tasks have ended and its stream is dropped.
    pub async fn closed(&self) {
        self.link().stream_dropped().await;
    }

    /// One request. An error that means the channel is gone closes the client.
    async fn request<T>(
        &self,
        reply: impl Future<Output = Result<T, ReplyError>>,
    ) -> Result<T, SftpError> {
        if self.is_lost() {
            self.close();
            return Err(SftpError::Lost);
        }
        reply.await.map_err(|error| {
            let error = SftpError::from_reply(error);
            if error.is_lost() {
                self.close();
            }
            error
        })
    }

    async fn real_path(&self, path: Vec<u8>) -> Result<RemotePath, SftpError> {
        let name = self.request(self.inner.raw.realpath(path)).await?;
        let first = name.files.into_iter().next();
        RemotePath::new(first.ok_or(SftpError::InvalidPath)?.filename.into_bytes())
    }

    /// Opens a folder in a task of its own: should the caller give up while the reply is under way,
    /// the task still receives the handle and, as nobody takes it, drops and so closes it.
    async fn open_folder(&self, path: &RemotePath) -> Result<OpenHandle, SftpError> {
        let client = self.clone();
        let path = path.as_bytes().to_vec();
        let runtime = tokio::runtime::Handle::current();
        tokio::spawn(async move {
            let reply = client.request(client.inner.raw.opendir(path)).await?;
            Ok(OpenHandle {
                client,
                handle: reply.handle,
                runtime,
            })
        })
        .await
        // The task only fails when the runtime is going away.
        .unwrap_or(Err(SftpError::Lost))
    }

    async fn read_folder(&self, path: &RemotePath) -> Result<Listing, SftpError> {
        let folder = self.open_folder(path).await?;
        let mut listing = Listing {
            path: path.clone(),
            entries: Vec::new(),
            truncated: false,
            left_out: 0,
        };
        let mut name_bytes = 0;
        let mut empty_replies = 0;
        while !listing.truncated {
            let reply = self.request(async {
                match self.inner.raw.readdir(folder.handle.clone()).await {
                    Err(ReplyError::Status(status)) if status.status_code == StatusCode::Eof => {
                        Ok(None)
                    }
                    reply => reply.map(Some),
                }
            });
            let Some(reply) = reply.await? else { break };
            let before = listing.entries.len();
            for file in reply.files {
                let name = file.filename.into_bytes();
                if matches!(name.as_slice(), b"." | b"..") {
                    continue;
                }
                if name.is_empty()
                    || name.len() > MAX_NAME_LEN
                    || name.iter().any(|b| matches!(b, b'/' | 0))
                {
                    listing.left_out += 1;
                    continue;
                }
                if listing.entries.len() == MAX_LISTING_ENTRIES
                    || name_bytes + name.len() > MAX_LISTING_NAME_BYTES
                {
                    listing.truncated = true;
                    break;
                }
                name_bytes += name.len();
                let stat = Stat::from(file.attrs);
                listing.entries.push(Entry {
                    name,
                    kind: stat.kind,
                    size: stat.size,
                    mtime: stat.mtime,
                });
            }
            if listing.entries.len() > before {
                empty_replies = 0;
            } else if !listing.truncated {
                empty_replies += 1;
                if empty_replies == MAX_EMPTY_REPLIES {
                    return Err(SftpError::ListingFailed);
                }
            }
        }
        Ok(listing)
    }
}

fn found(reply: Result<FileAttributes, SftpError>) -> Result<Option<Stat>, SftpError> {
    match reply {
        Ok(attrs) => Ok(Some(attrs.into())),
        Err(SftpError::NotFound) => Ok(None),
        Err(error) => Err(error),
    }
}

/// A handle that is open on the server. Dropping it sends `close` from a task of its own.
struct OpenHandle {
    client: SftpClient,
    handle: SftpHandle,
    runtime: tokio::runtime::Handle,
}

impl Drop for OpenHandle {
    fn drop(&mut self) {
        let client = self.client.clone();
        let handle = std::mem::take(&mut self.handle);
        self.runtime.spawn(async move {
            // Nobody waits for the result; a lost channel still closes the client.
            let _ = client.request(client.inner.raw.close(handle)).await;
        });
    }
}
