//! An in-process fake SFTP server for the tests of `fernjo_ssh::sftp`: a file tree in memory,
//! served through `russh_sftp::server::Handler` over `tokio::io::duplex`, behind a relay that can
//! be cut. No SSH, no network and no real files, so it runs on every platform.
//!
//! Also included by the app tests via `#[path]`, so it uses only `std`, `tokio`, `russh-sftp` and
//! the public API of `fernjo-ssh`.
#![allow(
    dead_code,
    reason = "every test binary compiles this module but uses a different subset of it"
)]

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fernjo_ssh::sftp::{SftpClient, SftpOptions};
use russh_sftp::protocol::{
    Attrs, File, FileAttributes, Handle, Name, SftpHandle, SftpString, Status, StatusCode,
};
use russh_sftp::server::{self, StatusReply};
use tokio::io::{self, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// The folder `realpath(".")` answers and relative paths start at.
pub const HOME: &str = "/home/user";
/// Modification time of every node that was given none.
pub const MTIME: u32 = 1_700_000_000;

/// Entries per `readdir` reply; 100 names of 1 KiB stay well below one 256 KiB packet.
const BATCH: usize = 100;
const MAX_PACKET_LEN: u32 = 256 * 1024;
/// Links followed while resolving one path.
const MAX_LINKS: usize = 40;

const TYPE_MASK: u32 = 0o170000;
const FOLDER: u32 = 0o040000;
const FILE: u32 = 0o100000;
const LINK: u32 = 0o120000;
const SOCKET: u32 = 0o140000;

/// A request kind, for [`Behaviour::Stall`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Realpath,
    Stat,
    Lstat,
    Opendir,
    Readdir,
    Close,
}

/// How the server misbehaves. Several can be combined.
#[derive(Debug, Clone)]
pub enum Behaviour {
    /// Every folder lists exactly these raw names and modes (mode 0: no permissions are sent).
    Entries(Vec<(Vec<u8>, u32)>),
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
    /// `realpath` answers this, whatever was asked.
    Realpath(Vec<u8>),
}

/// What a node of the tree holds.
#[derive(Debug, Clone)]
pub enum Content {
    Folder,
    Bytes(Vec<u8>),
    /// A file of this length whose bytes are made up when asked for and never stored.
    Generated(u64),
    /// A symbolic link to this target.
    Link(Vec<u8>),
    /// A socket: neither a file nor a folder nor a link.
    Special,
}

impl Content {
    /// The size the server announces.
    pub fn size(&self) -> u64 {
        match self {
            Self::Bytes(bytes) => bytes.len() as u64,
            Self::Generated(len) => *len,
            Self::Link(target) => target.len() as u64,
            Self::Folder | Self::Special => 0,
        }
    }

    /// Up to `len` bytes of a file from `offset`; empty at the end and for anything but a file.
    pub fn chunk(&self, offset: u64, len: usize) -> Vec<u8> {
        let end = self.size().min(offset.saturating_add(len as u64));
        let start = offset.min(end);
        match self {
            Self::Bytes(bytes) => bytes[start as usize..end as usize].to_vec(),
            Self::Generated(_) => (start..end).map(generated_byte).collect(),
            _ => Vec::new(),
        }
    }
}

/// The byte at `offset` of a generated file.
pub fn generated_byte(offset: u64) -> u8 {
    (offset % 251) as u8
}

#[derive(Debug, Clone)]
struct Node {
    /// Type and permission bits.
    mode: u32,
    mtime: u32,
    content: Content,
}

impl Node {
    fn attrs(&self) -> FileAttributes {
        FileAttributes {
            size: Some(self.content.size()),
            permissions: Some(self.mode),
            atime: Some(self.mtime),
            mtime: Some(self.mtime),
            ..FileAttributes::default()
        }
    }
}

type Tree = BTreeMap<Vec<u8>, Node>;

/// The server before it starts: its tree and its behaviours. Paths are absolute.
pub struct Fake {
    tree: Tree,
    behaviours: Vec<Behaviour>,
}

impl Fake {
    /// A tree with `/` and [`HOME`].
    pub fn new() -> Self {
        let root = Node {
            mode: FOLDER | 0o755,
            mtime: MTIME,
            content: Content::Folder,
        };
        Self {
            tree: Tree::from([(b"/".to_vec(), root)]),
            behaviours: Vec::new(),
        }
        .dir(HOME)
    }

    /// A folder; missing parents are created, here and in the other builders.
    pub fn dir(self, path: impl AsRef<[u8]>) -> Self {
        self.insert(path.as_ref(), FOLDER | 0o755, Content::Folder)
    }

    pub fn file(self, path: impl AsRef<[u8]>, bytes: impl Into<Vec<u8>>) -> Self {
        self.insert(path.as_ref(), FILE | 0o644, Content::Bytes(bytes.into()))
    }

    /// A file of `len` bytes made up on demand ([`generated_byte`]).
    pub fn generated(self, path: impl AsRef<[u8]>, len: u64) -> Self {
        self.insert(path.as_ref(), FILE | 0o644, Content::Generated(len))
    }

    pub fn link(self, path: impl AsRef<[u8]>, target: impl AsRef<[u8]>) -> Self {
        let target = target.as_ref().to_vec();
        self.insert(path.as_ref(), LINK | 0o777, Content::Link(target))
    }

    pub fn special(self, path: impl AsRef<[u8]>) -> Self {
        self.insert(path.as_ref(), SOCKET | 0o755, Content::Special)
    }

    /// Replaces the permission bits of an existing node. A folder without the owner's read bit
    /// refuses to be listed.
    pub fn mode(mut self, path: impl AsRef<[u8]>, bits: u32) -> Self {
        let node = self.node_mut(path.as_ref());
        node.mode = (node.mode & TYPE_MASK) | (bits & !TYPE_MASK);
        self
    }

    pub fn mtime(mut self, path: impl AsRef<[u8]>, mtime: u32) -> Self {
        self.node_mut(path.as_ref()).mtime = mtime;
        self
    }

    pub fn behaviour(mut self, behaviour: Behaviour) -> Self {
        self.behaviours.push(behaviour);
        self
    }

    fn node_mut(&mut self, path: &[u8]) -> &mut Node {
        self.tree.get_mut(path).expect("the node was added before")
    }

    fn insert(mut self, path: &[u8], mode: u32, content: Content) -> Self {
        assert!(path.starts_with(b"/"), "fake paths are absolute");
        for (at, _) in path.iter().enumerate().skip(1).filter(|(_, b)| **b == b'/') {
            self.tree.entry(path[..at].to_vec()).or_insert(Node {
                mode: FOLDER | 0o755,
                mtime: MTIME,
                content: Content::Folder,
            });
        }
        let node = Node {
            mode,
            mtime: MTIME,
            content,
        };
        self.tree.insert(path.to_vec(), node);
        self
    }
}

/// An open folder: what is still to be sent, and the replies so far.
#[derive(Default)]
struct Open {
    pending: VecDeque<File>,
    replies: usize,
}

struct State {
    tree: Tree,
    handles: HashMap<Vec<u8>, Open>,
    opened: u64,
    readdirs: u64,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn join(folder: &[u8], name: &[u8]) -> Vec<u8> {
    let mut path = folder.to_vec();
    if !path.ends_with(b"/") {
        path.push(b'/');
    }
    path.extend_from_slice(name);
    path
}

fn parent(path: &[u8]) -> Vec<u8> {
    match path.iter().rposition(|b| *b == b'/') {
        Some(0) | None => b"/".to_vec(),
        Some(at) => path[..at].to_vec(),
    }
}

/// The key of the node `path` names, seen from `from`: `.` and `..` are applied and links on the
/// way are followed, the last one only with `follow`.
fn resolve(tree: &Tree, from: &[u8], path: &[u8], follow: bool, links: usize) -> Option<Vec<u8>> {
    let mut at = if path.starts_with(b"/") {
        b"/".to_vec()
    } else {
        from.to_vec()
    };
    let parts: Vec<&[u8]> = path
        .split(|b| *b == b'/')
        .filter(|p| !p.is_empty())
        .collect();
    for (index, part) in parts.iter().enumerate() {
        match *part {
            b"." => {}
            b".." => at = parent(&at),
            name => {
                let next = join(&at, name);
                match &tree.get(&next)?.content {
                    Content::Link(target) if follow || index + 1 < parts.len() => {
                        if links == MAX_LINKS {
                            return None;
                        }
                        at = resolve(tree, &at, target, true, links + 1)?;
                    }
                    _ => at = next,
                }
            }
        }
    }
    tree.contains_key(&at).then_some(at)
}

fn children(tree: &Tree, folder: &[u8]) -> VecDeque<File> {
    let prefix = join(folder, b"");
    tree.iter()
        .filter_map(|(path, node)| {
            let name = path.strip_prefix(prefix.as_slice())?;
            (!name.is_empty() && !name.contains(&b'/')).then(|| file(name, node.attrs()))
        })
        .collect()
}

/// A listing entry; the `longname` stays empty, fernjo ignores it.
fn file(name: impl Into<Vec<u8>>, attrs: FileAttributes) -> File {
    File {
        filename: SftpString::from(name.into()),
        longname: String::new(),
        attrs,
    }
}

fn with_mode(mode: u32) -> FileAttributes {
    FileAttributes {
        permissions: (mode != 0).then_some(mode),
        ..FileAttributes::default()
    }
}

fn status(code: StatusCode) -> StatusReply {
    StatusReply::new(code)
}

/// The server side of one connection.
struct Server {
    state: Arc<Mutex<State>>,
    behaviours: Vec<Behaviour>,
    /// Bytes the relay hands to the client as they are: replies the protocol cannot express.
    raw: mpsc::UnboundedSender<Vec<u8>>,
}

impl Server {
    fn has(&self, wanted: impl Fn(&Behaviour) -> bool) -> bool {
        self.behaviours.iter().any(wanted)
    }

    async fn gate(&self, op: Op) {
        if self.has(|b| matches!(b, Behaviour::Stall(stalled) if *stalled == op)) {
            std::future::pending::<()>().await;
        }
    }

    fn attrs(&self, id: u32, path: &[u8], follow: bool) -> Result<Attrs, StatusReply> {
        let state = lock(&self.state);
        let key = resolve(&state.tree, HOME.as_bytes(), path, follow, 0)
            .ok_or_else(|| status(StatusCode::NoSuchFile))?;
        Ok(Attrs {
            id,
            attrs: state.tree[&key].attrs(),
        })
    }
}

fn names(id: u32, files: Vec<File>) -> Result<Name, StatusReply> {
    Ok(Name { id, files })
}

impl server::Handler for Server {
    type Error = StatusReply;

    fn unimplemented(&self) -> Self::Error {
        status(StatusCode::OpUnsupported)
    }

    async fn realpath(&mut self, id: u32, path: SftpString) -> Result<Name, Self::Error> {
        self.gate(Op::Realpath).await;
        for behaviour in &self.behaviours {
            if let Behaviour::Realpath(answer) = behaviour {
                return names(id, vec![file(answer.clone(), FileAttributes::default())]);
            }
        }
        let state = lock(&self.state);
        let key = resolve(&state.tree, HOME.as_bytes(), path.as_bytes(), true, 0)
            .ok_or_else(|| status(StatusCode::NoSuchFile))?;
        names(id, vec![file(key, FileAttributes::default())])
    }

    async fn stat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        self.gate(Op::Stat).await;
        self.attrs(id, path.as_bytes(), true)
    }

    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        self.gate(Op::Lstat).await;
        self.attrs(id, path.as_bytes(), false)
    }

    async fn opendir(&mut self, id: u32, path: SftpString) -> Result<Handle, Self::Error> {
        self.gate(Op::Opendir).await;
        for behaviour in &self.behaviours {
            if let Behaviour::SlowOpen(delay) = behaviour {
                tokio::time::sleep(*delay).await;
            }
        }
        let mut state = lock(&self.state);
        let key = resolve(&state.tree, HOME.as_bytes(), path.as_bytes(), true, 0)
            .ok_or_else(|| status(StatusCode::NoSuchFile))?;
        let node = &state.tree[&key];
        if !matches!(node.content, Content::Folder) {
            return Err(status(StatusCode::NoSuchFile));
        }
        if node.mode & 0o400 == 0 {
            return Err(status(StatusCode::PermissionDenied));
        }
        let raw_entries = self.behaviours.iter().find_map(|b| match b {
            Behaviour::Entries(entries) => Some(entries),
            _ => None,
        });
        let pending = match raw_entries {
            Some(entries) => entries
                .iter()
                .map(|(name, mode)| file(name.clone(), with_mode(*mode)))
                .collect(),
            None => children(&state.tree, &key),
        };
        state.opened += 1;
        let handle = state.opened.to_string().into_bytes();
        let open = Open {
            pending,
            replies: 0,
        };
        state.handles.insert(handle.clone(), open);
        Ok(Handle {
            id,
            handle: SftpHandle::from(handle),
        })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, Self::Error> {
        self.gate(Op::Readdir).await;
        lock(&self.state).readdirs += 1;
        let mut batch = BATCH;
        for behaviour in &self.behaviours {
            match behaviour {
                Behaviour::OversizePacket => {
                    let mut packet = (MAX_PACKET_LEN + 1).to_be_bytes().to_vec();
                    packet.extend_from_slice(&[0; 64]);
                    let _ = self.raw.send(packet);
                    std::future::pending::<()>().await;
                }
                Behaviour::SlowListing(delay) => {
                    tokio::time::sleep(*delay).await;
                    batch = 1;
                }
                _ => {}
            }
        }
        let mut state = lock(&self.state);
        let open = state
            .handles
            .get_mut(handle.as_bytes())
            .ok_or_else(|| status(StatusCode::Failure))?;
        let reply = open.replies;
        open.replies += 1;
        let made_up = |name: String| file(name, with_mode(FILE | 0o644));
        for behaviour in &self.behaviours {
            match behaviour {
                Behaviour::EndlessListing => {
                    let first = reply * BATCH;
                    return names(
                        id,
                        (first..first + BATCH)
                            .map(|n| made_up(format!("f{n}")))
                            .collect(),
                    );
                }
                Behaviour::EmptyReplies => {
                    let dots = [".", ".."].map(|n| made_up(n.to_owned()));
                    let files = if reply % 2 == 0 {
                        Vec::new()
                    } else {
                        dots.to_vec()
                    };
                    return names(id, files);
                }
                Behaviour::GappedListing { empty, rounds } => {
                    return if reply >= rounds * (empty + 1) {
                        Err(status(StatusCode::Eof))
                    } else if reply % (empty + 1) == *empty {
                        names(id, vec![made_up(format!("f{reply}"))])
                    } else {
                        names(id, Vec::new())
                    };
                }
                _ => {}
            }
        }
        if open.pending.is_empty() {
            return Err(status(StatusCode::Eof));
        }
        let count = batch.min(open.pending.len());
        names(id, open.pending.drain(..count).collect())
    }

    async fn close(&mut self, id: u32, handle: SftpHandle) -> Result<Status, Self::Error> {
        self.gate(Op::Close).await;
        match lock(&self.state).handles.remove(handle.as_bytes()) {
            Some(_) => Ok(Status {
                id,
                status_code: StatusCode::Ok,
                error_message: "Ok".to_owned(),
                language_tag: "en-US".to_owned(),
            }),
            None => Err(status(StatusCode::Failure)),
        }
    }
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

    /// Handles that are open now.
    pub fn open_handles(&self) -> usize {
        lock(&self.state).handles.len()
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
    let state = Arc::new(Mutex::new(State {
        tree: fake.tree,
        handles: HashMap::new(),
        opened: 0,
        readdirs: 0,
    }));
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
