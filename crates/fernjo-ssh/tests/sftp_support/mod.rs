//! An in-process fake SFTP server for the tests of `fernjo_ssh::sftp`: a file tree in memory,
//! served through `russh_sftp::server::Handler` over `tokio::io::duplex`, behind a relay that can
//! be cut. No SSH, no network and no real files, so it runs on every platform. [`Hooks`] stands in
//! for whoever runs a job.
//!
//! Also included by the app tests via `#[path]`, so it uses only `std`, `tokio`, `russh-sftp` and
//! the public API of `fernjo-ssh`.
#![allow(
    dead_code,
    unused_imports,
    reason = "every test binary compiles this module but uses a different subset of it"
)]

mod handler;
mod hooks;
mod tree;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fernjo_ssh::sftp::{SftpClient, SftpOptions};
use russh_sftp::server;
use tokio::io::{self, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use handler::{Server, State, lock};
pub use hooks::Hooks;
pub use tree::{Content, Fake, generated_byte};
use tree::{FILE, LINK, TYPE_MASK, put, resolve};

/// The folder `realpath(".")` answers and relative paths start at.
pub const HOME: &str = "/home/user";
/// Modification time of every node that was given none.
pub const MTIME: u32 = 1_700_000_000;

/// Entries per `readdir` reply; 100 names of 1 KiB stay well below one 256 KiB packet.
const BATCH: usize = 100;
const MAX_PACKET_LEN: u32 = 256 * 1024;

/// A request kind, for [`Behaviour::Stall`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Realpath,
    Stat,
    Lstat,
    Opendir,
    Readdir,
    Close,
    Remove,
    Rmdir,
    Mkdir,
    Open,
    Read,
    Rename,
    Write,
    Fsetstat,
}

/// How the server misbehaves. Several can be combined.
#[derive(Debug, Clone)]
pub enum Behaviour {
    /// Every folder lists exactly these raw names and modes (mode 0: no permissions are sent).
    Entries(Vec<(Vec<u8>, u32)>),
    /// Listings carry names without any attributes; `stat` and `lstat` answer in full.
    UntypedListing,
    /// Listings describe what a link points to as if it were the entry; `lstat` tells the truth.
    FollowingListing,
    /// Removing, creating or renaming exactly this path is not permitted.
    Refuse(Vec<u8>),
    /// A listing never ends; the names are made up as they are asked for.
    EndlessListing,
    /// A listing never ends and never brings an entry: empty replies and `.`/`..` in turn.
    EmptyReplies,
    /// `rounds` times: `empty` empty replies, then one file; then the end.
    GappedListing { empty: usize, rounds: usize },
    /// The reply that opens a folder comes this late.
    SlowOpen(Duration),
    /// Every `readdir` reply comes this late and brings at most one entry.
    SlowListing(Duration),
    /// A request of this kind is never answered, and nothing after it is.
    Stall(Op),
    /// `readdir` is answered with a packet above the 256 KiB limit.
    OversizePacket,
    /// A file opened for reading carries more bytes in every reply than were asked for.
    TooMuchData,
    /// Every read of a file is answered with no bytes.
    EmptyData,
    /// A reply to a read carries at most this many bytes.
    ShortReads(usize),
    /// A read from this offset on is never answered, and nothing after it is.
    StallReadAt(u64),
    /// `stat`, `lstat` and listings announce this size for the file at this path.
    AnnounceSize(Vec<u8>, u64),
    /// `stat`, `lstat` and listings announce no size for the file at this path.
    NoSize(Vec<u8>),
    /// `stat`, `lstat` and listings announce no permissions, so no type, for this path.
    NoType(Vec<u8>),
    /// `stat` and `lstat` of exactly this path are not permitted.
    RefuseStat(Vec<u8>),
    /// `realpath` answers this, whatever was asked.
    Realpath(Vec<u8>),
    /// `realpath` does not follow a link at the end of the path.
    RealpathKeepsLinks,
    /// `realpath` answers the path as it was asked, following no link at all.
    TextRealpath,
    /// `realpath` of exactly this path is not permitted.
    RefuseRealpath(Vec<u8>),
    /// As the first request of kind `on` for exactly `path` arrives, and before it is carried
    /// out, another program puts a link to `to` at `at`.
    LinkOn {
        on: Op,
        path: Vec<u8>,
        at: Vec<u8>,
        to: Vec<u8>,
    },
    /// No file and no folder can be made directly in this folder.
    DenyCreate(Vec<u8>),
    /// The greeting does not offer `posix-rename@openssh.com`, and the request is unknown.
    NoPosixRename,
    /// A removal is carried out, or refused, at once and answered this late.
    SlowRemove(Duration),
    /// Every rename fails, the plain one and the POSIX one.
    FailRename,
    /// Setting the permissions of an open file is not permitted.
    RefuseFsetstat,
    /// Every write fails.
    FailWrite,
    /// A write from this offset on is never answered, and nothing after it is.
    StallWriteAt(u64),
    /// Closing a file that was open for writing fails.
    FailClose,
    /// Written bytes are only counted: a new file keeps its length, not its content.
    CountWrites,
    /// The path `.0` also names what is at `.1`, as on a file system that folds names.
    Alias(Vec<u8>, Vec<u8>),
}

/// Puts a link to `target` at `path`, in place of whatever was there and below it.
fn swap_for_link(state: &mut State, path: &[u8], target: &[u8]) {
    let content = Content::Link(target.to_vec());
    let mut below = path.to_vec();
    below.push(b'/');
    state.tree.retain(|key, _| !key.starts_with(&below));
    put(&mut state.tree, path, LINK | 0o777, content);
}

/// Looks into the running server and cuts its connection.
pub struct Control {
    state: Arc<Mutex<State>>,
    relay: [JoinHandle<()>; 2],
}

impl Control {
    /// The bytes of the file at `path`, links followed.
    pub fn read(&self, path: impl AsRef<[u8]>) -> Option<Vec<u8>> {
        let state = lock(&self.state);
        let key = resolve(&state.tree, HOME.as_bytes(), path.as_ref(), true, 0)?;
        let content = &state.tree[&key].content;
        match content {
            Content::Bytes(_) | Content::Generated(_) => {
                Some(content.chunk(0, content.size() as usize))
            }
            _ => None,
        }
    }

    /// Whether something is at `path`; a link counts, wherever it points.
    pub fn exists(&self, path: impl AsRef<[u8]>) -> bool {
        self.mode(path).is_some()
    }

    /// The permission bits of what is at `path` (of a link itself).
    pub fn mode(&self, path: impl AsRef<[u8]>) -> Option<u32> {
        let state = lock(&self.state);
        let key = resolve(&state.tree, HOME.as_bytes(), path.as_ref(), false, 0)?;
        Some(state.tree[&key].mode & !TYPE_MASK)
    }

    /// Every path of the tree, in order.
    pub fn paths(&self) -> Vec<Vec<u8>> {
        lock(&self.state).tree.keys().cloned().collect()
    }

    /// The changes carried out so far, in order, such as `"remove /a"`, `"rmdir /b"`,
    /// `"mkdir /c"`, `"rename /old"`, `"posix-rename /old"`, `"create /new"` and
    /// `"fsetstat /file"`.
    pub fn changes(&self) -> Vec<String> {
        lock(&self.state).changes.clone()
    }

    /// The paths of the files that were written to, in order.
    pub fn written_paths(&self) -> Vec<Vec<u8>> {
        lock(&self.state).written_paths.iter().cloned().collect()
    }

    /// Bytes that arrived in writes.
    pub fn written_bytes(&self) -> u64 {
        lock(&self.state).written_bytes
    }

    /// Puts a file there, as another program on the server would.
    pub fn put_file(&self, path: &str, bytes: &[u8]) {
        let content = Content::Bytes(bytes.to_vec());
        let tree = &mut lock(&self.state).tree;
        put(tree, path.as_bytes(), FILE | 0o644, content);
    }

    /// Puts a link there, in place of whatever was at `path` and below it.
    pub fn put_link(&self, path: &str, target: &str) {
        swap_for_link(&mut lock(&self.state), path.as_bytes(), target.as_bytes());
    }

    /// Takes away what is at `path`.
    pub fn take(&self, path: &str) {
        lock(&self.state).tree.remove(path.as_bytes());
    }

    /// `remove` requests carried out or refused.
    pub fn removes(&self) -> u64 {
        lock(&self.state).removes
    }

    /// Plain `rename` requests received.
    pub fn renames(&self) -> u64 {
        lock(&self.state).renames
    }

    /// The permissions each new file was asked to be made with, in order.
    pub fn asked_modes(&self) -> Vec<Option<u32>> {
        lock(&self.state).asked_modes.clone()
    }

    /// Handles that are open now.
    pub fn open_handles(&self) -> usize {
        lock(&self.state).open_handles()
    }

    /// Handles opened since the start.
    pub fn opened(&self) -> u64 {
        lock(&self.state).opened
    }

    /// `readdir` requests received.
    pub fn readdirs(&self) -> u64 {
        lock(&self.state).readdirs
    }

    /// Cuts the connection in both directions.
    pub fn cut(&self) {
        for task in &self.relay {
            task.abort();
        }
    }
}

/// Client to server.
async fn forward(mut from: impl AsyncRead + Unpin, mut to: impl AsyncWrite + Unpin) {
    let _ = io::copy(&mut from, &mut to).await;
    let _ = to.shutdown().await;
}

/// Server to client, plus the raw replies.
async fn deliver(
    mut from: impl AsyncRead + Unpin,
    mut to: impl AsyncWrite + Unpin,
    mut raw: mpsc::UnboundedReceiver<Vec<u8>>,
) {
    let mut buffer = vec![0; 8 * 1024];
    loop {
        let sent = tokio::select! {
            read = from.read(&mut buffer) => match read {
                Ok(n) if n > 0 => to.write_all(&buffer[..n]).await,
                _ => break,
            },
            Some(bytes) = raw.recv() => to.write_all(&bytes).await,
        };
        if sent.is_err() {
            break;
        }
    }
}

/// Starts the server and a client connected to it.
pub async fn start(fake: Fake, options: SftpOptions) -> (SftpClient, Control) {
    let (client_end, relay_client) = io::duplex(64 * 1024);
    let (relay_server, server_end) = io::duplex(64 * 1024);
    let (raw, injected) = mpsc::unbounded_channel();
    let state = Arc::new(Mutex::new(State::new(fake.tree)));
    let server = Server {
        state: state.clone(),
        behaviours: fake.behaviours,
        raw,
    };
    server::run(server_end, server).await;
    let (from_client, to_client) = io::split(relay_client);
    let (from_server, to_server) = io::split(relay_server);
    let relay = [
        tokio::spawn(forward(from_client, to_server)),
        tokio::spawn(deliver(from_server, to_client, injected)),
    ];
    let client = SftpClient::start(client_end, options)
        .await
        .expect("the client starts against the fake server");
    (client, Control { state, relay })
}
