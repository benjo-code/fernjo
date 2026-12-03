//! The file tree the fake server serves, and its builder.

use std::collections::{BTreeMap, VecDeque};

use russh_sftp::protocol::{File, FileAttributes, SftpString};

use super::{Behaviour, HOME, MTIME};

pub(super) const TYPE_MASK: u32 = 0o170000;
pub(super) const FOLDER: u32 = 0o040000;
pub(super) const FILE: u32 = 0o100000;
pub(super) const LINK: u32 = 0o120000;
const SOCKET: u32 = 0o140000;
/// Links followed while resolving one path.
const MAX_LINKS: usize = 40;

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
pub(super) struct Node {
    /// Type and permission bits.
    pub(super) mode: u32,
    pub(super) mtime: u32,
    pub(super) content: Content,
}

impl Node {
    pub(super) fn attrs(&self) -> FileAttributes {
        FileAttributes {
            size: Some(self.content.size()),
            permissions: Some(self.mode),
            atime: Some(self.mtime),
            mtime: Some(self.mtime),
            ..FileAttributes::default()
        }
    }
}

pub(super) type Tree = BTreeMap<Vec<u8>, Node>;

/// The server before it starts: its tree and its behaviours. Paths are absolute.
pub struct Fake {
    pub(super) tree: Tree,
    pub(super) behaviours: Vec<Behaviour>,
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

/// Sets the node at `path`, whose folder is there.
pub(super) fn put(tree: &mut Tree, path: &[u8], mode: u32, content: Content) {
    let node = Node {
        mode,
        mtime: MTIME,
        content,
    };
    tree.insert(path.to_vec(), node);
}

pub(super) fn join(folder: &[u8], name: &[u8]) -> Vec<u8> {
    let mut path = folder.to_vec();
    if !path.ends_with(b"/") {
        path.push(b'/');
    }
    path.extend_from_slice(name);
    path
}

pub(super) fn parent(path: &[u8]) -> Vec<u8> {
    match path.iter().rposition(|b| *b == b'/') {
        Some(0) | None => b"/".to_vec(),
        Some(at) => path[..at].to_vec(),
    }
}

/// The key of the node `path` names, seen from `from`: `.` and `..` are applied and links on the
/// way are followed, the last one only with `follow`.
pub(super) fn resolve(
    tree: &Tree,
    from: &[u8],
    path: &[u8],
    follow: bool,
    links: usize,
) -> Option<Vec<u8>> {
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

pub(super) fn children(tree: &Tree, folder: &[u8]) -> VecDeque<File> {
    let prefix = join(folder, b"");
    tree.iter()
        .filter_map(|(path, node)| {
            let name = path.strip_prefix(prefix.as_slice())?;
            (!name.is_empty() && !name.contains(&b'/')).then(|| file(name, node.attrs()))
        })
        .collect()
}

/// A listing entry; the `longname` stays empty, fernjo ignores it.
pub(super) fn file(name: impl Into<Vec<u8>>, attrs: FileAttributes) -> File {
    File {
        filename: SftpString::from(name.into()),
        longname: String::new(),
        attrs,
    }
}

pub(super) fn with_mode(mode: u32) -> FileAttributes {
    FileAttributes {
        permissions: (mode != 0).then_some(mode),
        ..FileAttributes::default()
    }
}
