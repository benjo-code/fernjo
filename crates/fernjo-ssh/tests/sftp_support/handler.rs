//! The server side of the fake: one request at a time, against the tree in memory.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, Packet, SftpHandle, SftpString,
    Status, StatusCode, Version,
};
use russh_sftp::server::{self, StatusReply};
use tokio::sync::mpsc;

use super::tree::{
    Content, FILE, FOLDER, Node, TYPE_MASK, Tree, children, file, join, parent, put, resolve,
    with_mode,
};
use super::{BATCH, Behaviour, HOME, MAX_PACKET_LEN, MTIME, Op, swap_for_link};

/// An open folder (what is still to be sent, and the replies so far) or an open file (its path,
/// and whether it was opened for writing).
#[derive(Default)]
struct Open {
    pending: VecDeque<File>,
    replies: usize,
    file: Option<Vec<u8>>,
    writing: bool,
}

const POSIX_RENAME: &str = "posix-rename@openssh.com";

#[derive(Default)]
pub(super) struct State {
    pub(super) tree: Tree,
    handles: HashMap<Vec<u8>, Open>,
    pub(super) opened: u64,
    pub(super) readdirs: u64,
    /// Changes of the tree that were carried out, in order.
    pub(super) changes: Vec<String>,
    pub(super) written_paths: BTreeSet<Vec<u8>>,
    pub(super) written_bytes: u64,
    pub(super) removes: u64,
    pub(super) renames: u64,
    pub(super) asked_modes: Vec<Option<u32>>,
}

impl State {
    pub(super) fn new(tree: Tree) -> Self {
        Self {
            tree,
            ..Self::default()
        }
    }

    pub(super) fn open_handles(&self) -> usize {
        self.handles.len()
    }

    /// Keeps `open` and returns its handle.
    fn keep(&mut self, open: Open) -> SftpHandle {
        self.opened += 1;
        let handle = self.opened.to_string().into_bytes();
        self.handles.insert(handle.clone(), open);
        SftpHandle::from(handle)
    }

    fn changed(&mut self, what: &str, path: &[u8]) {
        let path = String::from_utf8_lossy(path);
        self.changes.push(format!("{what} {path}"));
    }
}

pub(super) fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn status(code: StatusCode) -> StatusReply {
    StatusReply::new(code)
}

fn done(id: u32) -> Result<Status, StatusReply> {
    Ok(Status {
        id,
        status_code: StatusCode::Ok,
        error_message: "Ok".to_owned(),
        language_tag: "en-US".to_owned(),
    })
}

/// The server side of one connection.
pub(super) struct Server {
    pub(super) state: Arc<Mutex<State>>,
    pub(super) behaviours: Vec<Behaviour>,
    /// Bytes the relay hands to the client as they are: replies the protocol cannot express.
    pub(super) raw: mpsc::UnboundedSender<Vec<u8>>,
}

impl Server {
    fn has(&self, wanted: impl Fn(&Behaviour) -> bool) -> bool {
        self.behaviours.iter().any(wanted)
    }

    /// Carries out a [`Behaviour::LinkOn`] that waits for this request.
    fn link_on(&mut self, op: Op, asked: &[u8]) {
        let due = self.behaviours.iter().position(|behaviour| {
            matches!(behaviour, Behaviour::LinkOn { on, path, .. } if *on == op && path == asked)
        });
        if let Some(due) = due
            && let Behaviour::LinkOn { at, to, .. } = self.behaviours.remove(due)
        {
            swap_for_link(&mut lock(&self.state), &at, &to);
        }
    }

    async fn gate(&self, op: Op) {
        if self.has(|b| matches!(b, Behaviour::Stall(stalled) if *stalled == op)) {
            std::future::pending::<()>().await;
        }
    }

    fn permitted(&self, path: &[u8]) -> Result<(), StatusReply> {
        if self.has(|b| matches!(b, Behaviour::Refuse(refused) if refused == path)) {
            return Err(status(StatusCode::PermissionDenied));
        }
        Ok(())
    }

    /// The path `path` stands for, see [`Behaviour::Alias`].
    fn named<'a>(&'a self, path: &'a [u8]) -> &'a [u8] {
        for behaviour in &self.behaviours {
            if let Behaviour::Alias(other, real) = behaviour
                && other == path
            {
                return real;
            }
        }
        path
    }

    fn creatable(&self, path: &[u8]) -> Result<(), StatusReply> {
        let folder = parent(path);
        if self.has(|b| matches!(b, Behaviour::DenyCreate(denied) if *denied == folder)) {
            return Err(status(StatusCode::PermissionDenied));
        }
        Ok(())
    }

    fn remove_now(&self, id: u32, path: &[u8]) -> Result<Status, StatusReply> {
        self.permitted(path)?;
        let mut state = lock(&self.state);
        let key = existing(&state.tree, path)?;
        if matches!(state.tree[&key].content, Content::Folder) {
            return Err(status(StatusCode::Failure));
        }
        state.tree.remove(&key);
        state.changed("remove", &key);
        done(id)
    }

    fn attrs(&self, id: u32, path: &[u8], follow: bool) -> Result<Attrs, StatusReply> {
        if self.has(|b| matches!(b, Behaviour::RefuseStat(at) if at == path)) {
            return Err(status(StatusCode::PermissionDenied));
        }
        let state = lock(&self.state);
        let key = resolve(&state.tree, HOME.as_bytes(), self.named(path), follow, 0)
            .ok_or_else(|| status(StatusCode::NoSuchFile))?;
        let mut attrs = state.tree[&key].attrs();
        self.announce(&key, &mut attrs);
        Ok(Attrs { id, attrs })
    }

    /// Puts the size a behaviour wants announced for `path` into `attrs`.
    fn announce(&self, path: &[u8], attrs: &mut FileAttributes) {
        for behaviour in &self.behaviours {
            match behaviour {
                Behaviour::AnnounceSize(at, size) if at == path => attrs.size = Some(*size),
                Behaviour::NoSize(at) if at == path => attrs.size = None,
                Behaviour::NoType(at) if at == path => attrs.permissions = None,
                _ => {}
            }
        }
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

    async fn init(
        &mut self,
        _version: u32,
        _extensions: HashMap<String, String>,
    ) -> Result<Version, Self::Error> {
        let mut version = Version::new();
        if !self.has(|b| matches!(b, Behaviour::NoPosixRename)) {
            let name = POSIX_RENAME.to_owned();
            version.extensions.insert(name, "1".to_owned());
        }
        Ok(version)
    }

    async fn realpath(&mut self, id: u32, path: SftpString) -> Result<Name, Self::Error> {
        self.gate(Op::Realpath).await;
        self.link_on(Op::Realpath, path.as_bytes());
        for behaviour in &self.behaviours {
            if let Behaviour::Realpath(answer) = behaviour {
                return names(id, vec![file(answer.clone(), FileAttributes::default())]);
            }
            if matches!(behaviour, Behaviour::TextRealpath) {
                let asked = path.as_bytes().to_vec();
                return names(id, vec![file(asked, FileAttributes::default())]);
            }
            if matches!(behaviour, Behaviour::RefuseRealpath(at) if at == path.as_bytes()) {
                return Err(status(StatusCode::PermissionDenied));
            }
        }
        let state = lock(&self.state);
        let follow = !self.has(|b| matches!(b, Behaviour::RealpathKeepsLinks));
        let key = resolve(&state.tree, HOME.as_bytes(), path.as_bytes(), follow, 0)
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
        let mut pending: VecDeque<File> = match raw_entries {
            Some(entries) => entries
                .iter()
                .map(|(name, mode)| file(name.clone(), with_mode(*mode)))
                .collect(),
            None => children(&state.tree, &key),
        };
        for entry in &mut pending {
            let path = join(&key, entry.filename.as_bytes());
            self.announce(&path, &mut entry.attrs);
        }
        if self.has(|b| matches!(b, Behaviour::UntypedListing)) {
            for entry in &mut pending {
                entry.attrs = FileAttributes::default();
            }
        }
        if self.has(|b| matches!(b, Behaviour::FollowingListing)) {
            for entry in &mut pending {
                let name = entry.filename.as_bytes();
                if let Some(target) = resolve(&state.tree, &key, name, true, 0) {
                    entry.attrs = state.tree[&target].attrs();
                }
            }
        }
        let handle = state.keep(Open {
            pending,
            ..Open::default()
        });
        Ok(Handle { id, handle })
    }

    /// Opens a file to read or write it; links are followed. With `CREATE` and `EXCLUDE` the
    /// file is new.
    async fn open(
        &mut self,
        id: u32,
        filename: SftpString,
        pflags: OpenFlags,
        attrs: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        self.gate(Op::Open).await;
        let path = self.named(filename.as_bytes());
        self.permitted(path)?;
        let writing = pflags.contains(OpenFlags::WRITE);
        let mut state = lock(&self.state);
        let key = if pflags.contains(OpenFlags::CREATE | OpenFlags::EXCLUDE) {
            self.creatable(path)?;
            let key = vacant(&state.tree, path)?;
            state.asked_modes.push(attrs.permissions);
            let mode = FILE | (attrs.permissions.unwrap_or(0o644) & !TYPE_MASK);
            let content = if self.has(|b| matches!(b, Behaviour::CountWrites)) {
                Content::Generated(0)
            } else {
                Content::Bytes(Vec::new())
            };
            put(&mut state.tree, &key, mode, content);
            state.changed("create", &key);
            key
        } else {
            resolve(&state.tree, HOME.as_bytes(), path, true, 0)
                .ok_or_else(|| status(StatusCode::NoSuchFile))?
        };
        let content = &state.tree[&key].content;
        if !matches!(content, Content::Bytes(_) | Content::Generated(_)) {
            return Err(status(StatusCode::Failure));
        }
        let handle = state.keep(Open {
            file: Some(key),
            writing,
            ..Open::default()
        });
        Ok(Handle { id, handle })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        self.gate(Op::Write).await;
        for behaviour in &self.behaviours {
            match behaviour {
                Behaviour::StallWriteAt(from) if offset >= *from => {
                    std::future::pending::<()>().await;
                }
                Behaviour::FailWrite => return Err(status(StatusCode::Failure)),
                _ => {}
            }
        }
        let mut state = lock(&self.state);
        let key = state
            .handles
            .get(handle.as_bytes())
            .filter(|open| open.writing)
            .and_then(|open| open.file.clone())
            .ok_or_else(|| status(StatusCode::Failure))?;
        state.written_bytes += data.len() as u64;
        state.written_paths.insert(key.clone());
        // A file that was removed or renamed meanwhile takes the bytes nowhere.
        if let Some(node) = state.tree.get_mut(&key) {
            let end = offset + data.len() as u64;
            match &mut node.content {
                Content::Bytes(bytes) => {
                    let end = end as usize;
                    bytes.resize(bytes.len().max(end), 0);
                    bytes[offset as usize..end].copy_from_slice(&data);
                }
                Content::Generated(len) => *len = (*len).max(end),
                _ => return Err(status(StatusCode::Failure)),
            }
        }
        done(id)
    }

    async fn fsetstat(
        &mut self,
        id: u32,
        handle: SftpHandle,
        attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        self.gate(Op::Fsetstat).await;
        if self.has(|b| matches!(b, Behaviour::RefuseFsetstat)) {
            return Err(status(StatusCode::PermissionDenied));
        }
        let mut state = lock(&self.state);
        let key = state
            .handles
            .get(handle.as_bytes())
            .and_then(|open| open.file.clone())
            .ok_or_else(|| status(StatusCode::Failure))?;
        if let Some(bits) = attrs.permissions
            && let Some(node) = state.tree.get_mut(&key)
        {
            node.mode = (node.mode & TYPE_MASK) | (bits & !TYPE_MASK);
            state.changed("fsetstat", &key);
        }
        done(id)
    }

    async fn extended(
        &mut self,
        id: u32,
        request: String,
        data: Vec<u8>,
    ) -> Result<Packet, Self::Error> {
        if request != POSIX_RENAME || self.has(|b| matches!(b, Behaviour::NoPosixRename)) {
            return Err(status(StatusCode::OpUnsupported));
        }
        self.gate(Op::Rename).await;
        let mut rest = data.as_slice();
        let (from, to) = (string(&mut rest)?, string(&mut rest)?);
        let to = self.named(&to);
        self.permitted(&from)?;
        self.permitted(to)?;
        if self.has(|b| matches!(b, Behaviour::FailRename)) {
            return Err(status(StatusCode::Failure));
        }
        let mut state = lock(&self.state);
        let from = existing(&state.tree, &from)?;
        if let Ok(old) = existing(&state.tree, to) {
            if matches!(state.tree[&old].content, Content::Folder) {
                return Err(status(StatusCode::Failure));
            }
            state.tree.remove(&old);
        }
        let to = vacant(&state.tree, to)?;
        move_node(&mut state.tree, &from, &to);
        state.changed("posix-rename", &from);
        done(id).map(Packet::from)
    }

    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        self.gate(Op::Read).await;
        let mut wanted = len as usize;
        for behaviour in &self.behaviours {
            match behaviour {
                Behaviour::StallReadAt(from) if offset >= *from => {
                    std::future::pending::<()>().await;
                }
                Behaviour::EmptyData => return Ok(Data { id, data: vec![] }),
                Behaviour::ShortReads(most) => wanted = wanted.min(*most),
                Behaviour::TooMuchData => {
                    let data = vec![b'!'; wanted + 1];
                    return Ok(Data { id, data });
                }
                _ => {}
            }
        }
        let state = lock(&self.state);
        let node = state
            .handles
            .get(handle.as_bytes())
            .and_then(|open| open.file.as_ref())
            .and_then(|key| state.tree.get(key))
            .ok_or_else(|| status(StatusCode::Failure))?;
        let data = node.content.chunk(offset, wanted);
        if data.is_empty() {
            return Err(status(StatusCode::Eof));
        }
        Ok(Data { id, data })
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
        let closed = lock(&self.state).handles.remove(handle.as_bytes());
        match closed {
            Some(open) if open.writing && self.has(|b| matches!(b, Behaviour::FailClose)) => {
                Err(status(StatusCode::Failure))
            }
            Some(_) => done(id),
            None => Err(status(StatusCode::Failure)),
        }
    }

    /// Removes anything but a folder; a link itself.
    async fn remove(&mut self, id: u32, filename: SftpString) -> Result<Status, Self::Error> {
        self.gate(Op::Remove).await;
        self.link_on(Op::Remove, filename.as_bytes());
        let removed = self.remove_now(id, filename.as_bytes());
        lock(&self.state).removes += 1;
        for behaviour in &self.behaviours {
            if let Behaviour::SlowRemove(delay) = behaviour {
                tokio::time::sleep(*delay).await;
            }
        }
        removed
    }

    /// Removes an empty folder.
    async fn rmdir(&mut self, id: u32, path: SftpString) -> Result<Status, Self::Error> {
        self.gate(Op::Rmdir).await;
        self.permitted(path.as_bytes())?;
        let mut state = lock(&self.state);
        let key = existing(&state.tree, path.as_bytes())?;
        let empty = children(&state.tree, &key).is_empty();
        if !matches!(state.tree[&key].content, Content::Folder) || !empty {
            return Err(status(StatusCode::Failure));
        }
        state.tree.remove(&key);
        state.changed("rmdir", &key);
        done(id)
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: SftpString,
        _attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        self.gate(Op::Mkdir).await;
        self.permitted(path.as_bytes())?;
        self.creatable(path.as_bytes())?;
        let mut state = lock(&self.state);
        let key = vacant(&state.tree, path.as_bytes())?;
        let folder = Node {
            mode: FOLDER | 0o755,
            mtime: MTIME,
            content: Content::Folder,
        };
        state.tree.insert(key.clone(), folder);
        state.changed("mkdir", &key);
        done(id)
    }

    /// Never replaces, like OpenSSH.
    async fn rename(
        &mut self,
        id: u32,
        oldpath: SftpString,
        newpath: SftpString,
    ) -> Result<Status, Self::Error> {
        self.gate(Op::Rename).await;
        lock(&self.state).renames += 1;
        self.permitted(oldpath.as_bytes())?;
        if self.has(|b| matches!(b, Behaviour::FailRename)) {
            return Err(status(StatusCode::Failure));
        }
        let mut state = lock(&self.state);
        let from = existing(&state.tree, oldpath.as_bytes())?;
        let to = vacant(&state.tree, self.named(newpath.as_bytes()))?;
        move_node(&mut state.tree, &from, &to);
        state.changed("rename", &from);
        done(id)
    }
}

/// Moves a node, with everything below it.
fn move_node(tree: &mut Tree, from: &[u8], to: &[u8]) {
    let below = join(from, b"");
    let moved: Vec<Vec<u8>> = tree
        .keys()
        .filter(|key| key.as_slice() == from || key.starts_with(&below))
        .cloned()
        .collect();
    for key in moved {
        if let Some(node) = tree.remove(&key) {
            let new = [to, &key[from.len()..]].concat();
            tree.insert(new, node);
        }
    }
}

/// One string of the data of an extension: its length, then its bytes.
fn string(data: &mut &[u8]) -> Result<Vec<u8>, StatusReply> {
    let bad = || status(StatusCode::BadMessage);
    let (len, rest) = data.split_first_chunk::<4>().ok_or_else(bad)?;
    let (text, rest) = rest
        .split_at_checked(u32::from_be_bytes(*len) as usize)
        .ok_or_else(bad)?;
    *data = rest;
    Ok(text.to_vec())
}

/// The key of what is at `path`, a link itself.
fn existing(tree: &Tree, path: &[u8]) -> Result<Vec<u8>, StatusReply> {
    resolve(tree, HOME.as_bytes(), path, false, 0).ok_or_else(|| status(StatusCode::NoSuchFile))
}

/// The key a new entry at `path` gets: its folder is there and the name is free.
fn vacant(tree: &Tree, path: &[u8]) -> Result<Vec<u8>, StatusReply> {
    let folder = resolve(tree, HOME.as_bytes(), &parent(path), true, 0)
        .ok_or_else(|| status(StatusCode::NoSuchFile))?;
    let name = path.rsplit(|b| *b == b'/').next().unwrap_or_default();
    let key = join(&folder, name);
    if !matches!(tree[&folder].content, Content::Folder) || tree.contains_key(&key) {
        return Err(status(StatusCode::Failure));
    }
    Ok(key)
}
