//! The client: requests to the server, the end of a lost channel, and listings.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use russh_sftp::client::error::Error as ReplyError;
use russh_sftp::client::{Config, RawSftpSession};
use russh_sftp::protocol::{File, FileAttributes, OpenFlags, SftpHandle, StatusCode};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::watch;

use super::path::is_listed_name;
use super::sever::{Cut, Severable};
use super::{
    JobLimits, MAX_EMPTY_REPLIES, MAX_HANDLE_LEN, MAX_LISTING_ENTRIES, MAX_LISTING_NAME_BYTES,
    MAX_PACKET_LEN, MAX_PATH_LEN, MAX_UNSENT_BYTES, RemotePath, SftpError, SftpOptions,
    check_new_name,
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

/// The extension of OpenSSH for a rename that replaces its target in one step.
const POSIX_RENAME: &str = "posix-rename@openssh.com";

/// What every request takes besides its strings and data, at least: length, type and id.
const PACKET_HEAD: usize = 9;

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
    /// Whether the greeting offered [`POSIX_RENAME`].
    posix_rename: AtomicBool,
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
        let (stream, gone) = Severable::new(stream, cut.clone());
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
                posix_rename: AtomicBool::new(false),
            }),
        }
    }

    /// The protocol's greeting.
    pub(super) async fn greet(&self) -> Result<(), SftpError> {
        let version = self.request(0, self.inner.raw.init()).await?;
        let offered = version.extensions.contains_key(POSIX_RENAME);
        self.inner.posix_rename.store(offered, Ordering::Relaxed);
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
        let len = path.as_bytes().len();
        let reply = self.request(len, self.inner.raw.stat(path.as_bytes().to_vec()));
        found(reply.await.map(|reply| reply.attrs))
    }

    /// What is at `path`, a link itself; `None` when nothing is there.
    pub async fn lstat(&self, path: &RemotePath) -> Result<Option<Stat>, SftpError> {
        let len = path.as_bytes().len();
        let reply = self.request(len, self.inner.raw.lstat(path.as_bytes().to_vec()));
        found(reply.await.map(|reply| reply.attrs))
    }

    /// Makes the folder `name` in `parent`, with the server's default permissions. Anything of
    /// that name, a link included, is [`SftpError::NameExists`].
    pub async fn create_folder(&self, parent: &RemotePath, name: &str) -> Result<(), SftpError> {
        check_new_name(name)?;
        let path = parent.join(name.as_bytes())?;
        self.require_free(&path).await?;
        self.make_folder(&path).await
    }

    /// Gives `from` another name in the same folder; a link itself is renamed. Never replaces:
    /// anything of the new name is [`SftpError::NameExists`]. That is checked before the request,
    /// because servers differ.
    pub async fn rename(&self, from: &RemotePath, new_name: &str) -> Result<(), SftpError> {
        check_new_name(new_name)?;
        let folder = from.parent().ok_or(SftpError::InvalidPath)?;
        let to = folder.join(new_name.as_bytes())?;
        self.require_free(&to).await?;
        self.rename_path(from, &to).await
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

    /// One request, whose strings and data are `len` bytes long. An error that means the channel
    /// is gone closes the client.
    async fn request<T>(
        &self,
        len: usize,
        reply: impl Future<Output = Result<T, ReplyError>>,
    ) -> Result<T, SftpError> {
        self.queue(len)?;
        self.answer(reply).await
    }

    /// Counts a request that is about to be queued. `russh-sftp` queues without a bound and takes
    /// a reply for a request it has not sent yet, so a server that stops reading and goes on
    /// answering would make that queue grow for as long as it likes: such a channel is closed.
    fn queue(&self, len: usize) -> Result<(), SftpError> {
        if self.is_lost() || self.inner.cut.queued(PACKET_HEAD + len) > MAX_UNSENT_BYTES {
            self.close();
            return Err(SftpError::Lost);
        }
        Ok(())
    }

    /// The reply to a request that [`Self::queue`] counted.
    async fn answer<T>(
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

    /// `realpath`: the path the server resolves `path` to.
    pub(super) async fn real_path(&self, path: Vec<u8>) -> Result<RemotePath, SftpError> {
        let len = path.len();
        let name = self.request(len, self.inner.raw.realpath(path)).await?;
        let first = name.files.into_iter().next();
        RemotePath::new(first.ok_or(SftpError::InvalidPath)?.filename.into_bytes())
    }

    /// The limits every job of this client keeps.
    pub(super) fn limits(&self) -> JobLimits {
        self.inner.options.limits
    }

    /// Removes anything but a folder; a link itself.
    pub(super) async fn remove_file(&self, path: &RemotePath) -> Result<(), SftpError> {
        let len = path.as_bytes().len();
        self.request(len, self.inner.raw.remove(path.as_bytes().to_vec()))
            .await?;
        Ok(())
    }

    /// Removes an empty folder.
    pub(super) async fn remove_folder(&self, path: &RemotePath) -> Result<(), SftpError> {
        let len = path.as_bytes().len();
        self.request(len, self.inner.raw.rmdir(path.as_bytes().to_vec()))
            .await?;
        Ok(())
    }

    /// Makes a folder, with the permissions the server gives.
    pub(super) async fn make_folder(&self, path: &RemotePath) -> Result<(), SftpError> {
        let attrs = FileAttributes::empty();
        let len = path.as_bytes().len();
        self.request(len, self.inner.raw.mkdir(path.as_bytes().to_vec(), attrs))
            .await?;
        Ok(())
    }

    /// The plain rename of the protocol. Whether it replaces what is at `to` depends on the
    /// server; OpenSSH refuses.
    pub(super) async fn rename_path(
        &self,
        from: &RemotePath,
        to: &RemotePath,
    ) -> Result<(), SftpError> {
        let (from, to) = (from.as_bytes().to_vec(), to.as_bytes().to_vec());
        let len = from.len() + to.len();
        self.request(len, self.inner.raw.rename(from, to)).await?;
        Ok(())
    }

    /// Whether the server offers a rename that replaces its target in one step.
    pub(super) fn has_posix_rename(&self) -> bool {
        self.inner.posix_rename.load(Ordering::Relaxed)
    }

    /// Gives `from` the name `to`, replacing a file there in one step. Only where
    /// [`Self::has_posix_rename`].
    pub(super) async fn posix_rename(
        &self,
        from: &RemotePath,
        to: &RemotePath,
    ) -> Result<(), SftpError> {
        let (from, to) = (from.as_bytes().to_vec(), to.as_bytes().to_vec());
        let len = from.len() + to.len();
        self.request(len, self.inner.raw.posix_rename(from, to))
            .await?;
        Ok(())
    }

    /// Sets the permission bits of an open file.
    pub(super) async fn set_permissions(
        &self,
        file: &OpenHandle,
        bits: u32,
    ) -> Result<(), SftpError> {
        let attrs = permissions(Some(bits));
        self.request(file.id_len(), async {
            self.inner.raw.fsetstat(file.id()?, attrs).await
        })
        .await?;
        Ok(())
    }

    /// Writes `data` to an open file at `offset`. The request goes out at once, not when the
    /// future is first polled, so writes leave in the order of the calls; the future resolves with
    /// the server's answer.
    pub(super) fn write_at<'a>(
        &'a self,
        file: &OpenHandle,
        offset: u64,
        data: &[u8],
    ) -> impl Future<Output = Result<(), SftpError>> + Send + use<'a> {
        let sent = self.queue(file.id_len() + data.len()).map(|()| {
            let handle = file.id()?;
            self.inner.raw.write_nowait(handle, offset, data)
        });
        async move {
            let sent = sent?;
            self.answer(async move { sent?.await }).await?;
            Ok(())
        }
    }

    async fn require_free(&self, path: &RemotePath) -> Result<(), SftpError> {
        match self.lstat(path).await? {
            Some(_) => Err(SftpError::NameExists),
            None => Ok(()),
        }
    }

    pub(super) async fn open_folder(&self, path: &RemotePath) -> Result<OpenHandle, SftpError> {
        self.open(path, Open::Folder).await
    }

    /// Opens a file to read it.
    pub(super) async fn open_file(&self, path: &RemotePath) -> Result<OpenHandle, SftpError> {
        self.open(path, Open::Read).await
    }

    /// Makes a new file to write it, never opening one that is there. `bits` are the permissions
    /// it is asked for; without them the server gives its own.
    ///
    /// The handle owns the file until [`OpenHandle::keep`]: should it be dropped, also while the
    /// reply is under way, the file is closed and removed.
    pub(super) async fn create_file(
        &self,
        path: &RemotePath,
        bits: Option<u32>,
    ) -> Result<OpenHandle, SftpError> {
        self.open(path, Open::New(bits)).await
    }

    /// Opens something in a task of its own: should the caller give up while the reply is under
    /// way, the task still receives the handle and, as nobody takes it, drops and so closes it.
    async fn open(&self, path: &RemotePath, what: Open) -> Result<OpenHandle, SftpError> {
        let client = self.clone();
        let path = path.clone();
        let runtime = tokio::runtime::Handle::current();
        tokio::spawn(async move {
            let raw = &client.inner.raw;
            let bytes = path.as_bytes().to_vec();
            let mut doomed = None;
            let reply = match what {
                Open::Folder => client.request(bytes.len(), raw.opendir(bytes)).await?,
                Open::Read => {
                    let attrs = FileAttributes::empty();
                    client
                        .request(bytes.len(), raw.open(bytes, OpenFlags::READ, attrs))
                        .await?
                }
                Open::New(bits) => {
                    let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE;
                    let reply = client
                        .request(bytes.len(), raw.open(bytes, flags, permissions(bits)))
                        .await?;
                    // Only now: a refused request made nothing that could be removed.
                    doomed = Some(path);
                    reply
                }
            };
            if reply.handle.as_ref().len() > MAX_HANDLE_LEN {
                // Every further request would carry it.
                client.close();
                return Err(SftpError::Lost);
            }
            Ok(OpenHandle {
                client,
                handle: Some(reply.handle),
                doomed,
                runtime,
            })
        })
        .await
        // The task fails only on a panic or when the runtime is going away; a handle it may have
        // opened is unknown then, so the channel is given up as for every lost error.
        .unwrap_or_else(|_| {
            self.close();
            Err(SftpError::Lost)
        })
    }

    /// The next entries of an open folder, as the server sent them; `None` at its end.
    pub(super) async fn read_batch(
        &self,
        folder: &OpenHandle,
    ) -> Result<Option<Vec<File>>, SftpError> {
        self.request(folder.id_len(), async {
            match self.inner.raw.readdir(folder.id()?).await {
                Err(ReplyError::Status(status)) if status.status_code == StatusCode::Eof => {
                    Ok(None)
                }
                reply => reply.map(|reply| Some(reply.files)),
            }
        })
        .await
    }

    /// Up to `len` bytes of an open file from `offset`, as the server sent them: it may send
    /// fewer or, if it misbehaves, none or more. `None` at the end of the file. The request goes
    /// out when the future is first polled.
    pub(super) async fn read_at(
        &self,
        file: &OpenHandle,
        offset: u64,
        len: u32,
    ) -> Result<Option<Vec<u8>>, SftpError> {
        self.request(file.id_len(), async {
            match self.inner.raw.read(file.id()?, offset, len).await {
                Err(ReplyError::Status(status)) if status.status_code == StatusCode::Eof => {
                    Ok(None)
                }
                reply => reply.map(|reply| Some(reply.data)),
            }
        })
        .await
    }

    /// A server says "not there" (or only "failed") when asked to open a file as a folder.
    async fn why_not_opened(&self, path: &RemotePath, error: SftpError) -> SftpError {
        if error.is_lost() {
            return error;
        }
        match self.stat(path).await {
            // Without permissions in the reply the type is unknown.
            Ok(Some(stat)) if stat.permissions.is_some() && stat.kind != EntryKind::Folder => {
                SftpError::NotAFolder
            }
            Err(lost) if lost.is_lost() => lost,
            _ => error,
        }
    }

    async fn read_folder(&self, path: &RemotePath) -> Result<Listing, SftpError> {
        let folder = match self.open_folder(path).await {
            Ok(folder) => folder,
            Err(error) => return Err(self.why_not_opened(path, error).await),
        };
        let mut listing = Listing {
            path: path.clone(),
            entries: Vec::new(),
            truncated: false,
            left_out: 0,
        };
        let mut name_bytes = 0;
        let mut empty_replies = 0;
        while !listing.truncated {
            let Some(files) = self.read_batch(&folder).await? else {
                break;
            };
            let before = listing.entries.len();
            for file in files {
                let name = file.filename.into_bytes();
                if matches!(name.as_slice(), b"." | b"..") {
                    continue;
                }
                if !is_listed_name(&name) {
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

/// Attributes that carry these permission bits and nothing else.
fn permissions(bits: Option<u32>) -> FileAttributes {
    FileAttributes {
        permissions: bits,
        ..FileAttributes::empty()
    }
}

/// What [`SftpClient::open`] opens.
enum Open {
    Folder,
    Read,
    /// A file that is made, with these permission bits.
    New(Option<u32>),
}

/// A handle that is open on the server, and for a file being made, the duty to remove it.
/// Dropping it sends `close` and then the removal from a task of its own.
pub(super) struct OpenHandle {
    client: SftpClient,
    /// `None` once closed.
    handle: Option<SftpHandle>,
    /// A file that is to be removed unless [`OpenHandle::keep`] is called.
    doomed: Option<RemotePath>,
    runtime: tokio::runtime::Handle,
}

impl OpenHandle {
    /// Closes the handle and tells whether the server confirms it: a server may report a write
    /// that failed only here.
    pub(super) async fn close(&mut self) -> Result<(), SftpError> {
        let Some(handle) = self.handle.take() else {
            return Ok(());
        };
        let len = handle.as_ref().len();
        self.client
            .request(len, self.client.inner.raw.close(handle))
            .await?;
        Ok(())
    }

    /// Closes the handle and removes the file it made, if it is still to be removed. An error
    /// means the file may still be there; a later call, or the drop, tries again.
    pub(super) async fn discard(&mut self) -> Result<(), SftpError> {
        // Whatever the close says, the file goes.
        let _ = self.close().await;
        let Some(path) = &self.doomed else {
            return Ok(());
        };
        match self.client.remove_file(path).await {
            Ok(()) | Err(SftpError::NotFound) => {
                self.doomed = None;
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    /// The file stays: it has another name now, or it may be the only copy.
    pub(super) fn keep(&mut self) {
        self.doomed = None;
    }

    /// How long the handle of [`Self::id`] is; 0 once closed.
    fn id_len(&self) -> usize {
        self.handle
            .as_ref()
            .map_or(0, |handle| handle.as_ref().len())
    }

    fn id(&self) -> Result<SftpHandle, ReplyError> {
        self.handle
            .clone()
            .ok_or_else(|| ReplyError::UnexpectedBehavior("the handle is closed".to_owned()))
    }
}

impl Drop for OpenHandle {
    fn drop(&mut self) {
        let (handle, doomed) = (self.handle.take(), self.doomed.take());
        if handle.is_none() && doomed.is_none() {
            return;
        }
        let client = self.client.clone();
        self.runtime.spawn(async move {
            // Nobody waits for the results; a lost channel still closes the client.
            if let Some(handle) = handle {
                let len = handle.as_ref().len();
                let _ = client.request(len, client.inner.raw.close(handle)).await;
            }
            if let Some(path) = doomed {
                let _ = client.remove_file(&path).await;
            }
        });
    }
}

#[cfg(test)]
mod tests;
