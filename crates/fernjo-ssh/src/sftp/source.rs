//! The local side of an upload: the walk over what was chosen, read before anything is written,
//! and the opening of a file of it.
//!
//! What was chosen or dropped may be a link and is followed, once. Below it no link is followed,
//! and only files and folders are taken. The walk keeps the [`JobLimits`] of a job. Everything
//! that blocks runs on tokio's blocking pool.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::job::shown;
use super::target::{Blocked, check_folders};
use super::walk::Budget;
use super::{Cancel, JobHooks, JobLimits, Progress, Report, SftpError, display_name};

/// A file or folder to upload.
pub(super) struct Source {
    /// The folder item this is in; `None` for a chosen entry.
    pub(super) parent: Option<u32>,
    /// Its name on the server: one path component.
    pub(super) name: Vec<u8>,
    /// Its name here.
    disk: OsString,
    pub(super) folder: bool,
    /// The size the walk saw; 0 for a folder.
    pub(super) size: u64,
}

/// A chosen entry.
struct Root {
    /// Its item.
    index: u32,
    /// As it was chosen, for the report.
    chosen: PathBuf,
    /// Where it really is: links followed.
    real: PathBuf,
}

/// What the walk found.
#[derive(Default)]
pub(super) struct Sources {
    /// In preorder: a folder comes before everything in it.
    pub(super) items: Vec<Source>,
    /// Ascending by index.
    roots: Vec<Root>,
}

impl Sources {
    /// The chosen entry the item at `index` is under, and the names from there down to it.
    fn trace(&self, index: u32) -> Option<(&Root, Vec<&OsStr>)> {
        let mut names = Vec::new();
        let mut at = index;
        while let Some(parent) = self.items[at as usize].parent {
            names.push(self.items[at as usize].disk.as_os_str());
            at = parent;
        }
        let root = self
            .roots
            .binary_search_by_key(&at, |root| root.index)
            .ok()?;
        names.reverse();
        Some((&self.roots[root], names))
    }

    /// Where the item at `index` is read from, and the chosen entry that holds it.
    pub(super) fn location(&self, index: u32) -> Option<Location> {
        let (root, names) = self.trace(index)?;
        let mut path = root.real.clone();
        path.extend(names);
        Some(Location {
            root: root.real.clone(),
            path,
        })
    }

    /// The path of the item at `index` as the user knows it, for the report.
    pub(super) fn shown_path(&self, index: u32) -> String {
        let Some((root, names)) = self.trace(index) else {
            return String::new();
        };
        let mut path = root.chosen.clone();
        path.extend(names);
        path.to_string_lossy().into_owned()
    }
}

/// Where an item is on this device.
pub(super) struct Location {
    /// The chosen entry, links followed.
    root: PathBuf,
    path: PathBuf,
}

impl Location {
    /// Opens the file to read it, and says how long it is. Every folder from the chosen one down
    /// must still be a real folder, and the file a regular file. Blocks.
    pub(super) fn open(&self) -> io::Result<(fs::File, u64)> {
        if self.path != self.root
            && let Some(folder) = self.path.parent()
        {
            check_folders(&self.root, folder).map_err(unreadable)?;
        }
        let file = fernjo_fs::open_regular(&self.path)?;
        let len = file.metadata()?.len();
        Ok((file, len))
    }
}

fn unreadable(blocked: Blocked) -> io::Error {
    match blocked {
        Blocked::Link => io::Error::other("a link took the place of its folder"),
        Blocked::NotAFolder => io::Error::other("its folder is not a folder any more"),
        Blocked::Io(error) => error,
    }
}

/// The name `name` has on the server; `None` when it cannot be sent as it is.
#[cfg(unix)]
fn wire_name(name: &OsStr) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    Some(name.as_bytes().to_vec())
}

/// Windows names are UTF-16 and may hold half a surrogate pair, which has no UTF-8 form.
#[cfg(not(unix))]
fn wire_name(name: &OsStr) -> Option<Vec<u8>> {
    name.to_str().map(|name| name.as_bytes().to_vec())
}

const LINK: &str = "Not uploaded, links are not followed.";
const SPECIAL: &str = "Not uploaded, it is not a file or folder.";
const BAD_NAME: &str = "Not uploaded, this name cannot be used on the server.";
const UNREAD: &str = "Not uploaded, it could not be read.";

/// An entry that was counted and is not yet among the items.
struct Found {
    parent: Option<u32>,
    /// 1 for a chosen entry.
    depth: usize,
    name: Vec<u8>,
    disk: OsString,
    folder: bool,
    size: u64,
}

/// Reads everything at and below `chosen`. What cannot be read or sent gets a report line; the
/// walk itself fails only when it is too large or cancelled.
pub(super) async fn walk_sources<H: JobHooks>(
    chosen: &[PathBuf],
    limits: JobLimits,
    hooks: &H,
    report: &mut Report,
) -> Result<Sources, SftpError> {
    let mut walker = Walker {
        hooks,
        report,
        budget: Budget::new(limits),
        sources: Sources::default(),
    };
    for path in chosen {
        walker.root(path).await?;
    }
    Ok(walker.sources)
}

/// What a chosen path leads to.
struct Chosen {
    real: PathBuf,
    name: Option<OsString>,
    metadata: fs::Metadata,
}

fn follow(path: &Path) -> io::Result<Chosen> {
    let real = fs::canonicalize(path)?;
    let metadata = fs::symlink_metadata(&real)?;
    // The entry keeps the name it was chosen by; a path such as `x/..` has none of its own.
    let name = path.file_name().or(real.file_name()).map(OsStr::to_owned);
    Ok(Chosen {
        real,
        name,
        metadata,
    })
}

struct Walker<'a, H> {
    hooks: &'a H,
    report: &'a mut Report,
    budget: Budget,
    sources: Sources,
}

impl<H: JobHooks> Walker<'_, H> {
    /// Runs `work`, which blocks; a cancelled job does not wait for it.
    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, SftpError> {
        let done = self
            .hooks
            .cancel()
            .stop(async { Ok(tokio::task::spawn_blocking(work).await) })
            .await?;
        // Fails only on a panic or when the runtime is going away.
        done.map_err(|_| SftpError::Cancelled)
    }

    fn tell(&mut self, path: &Path, sentence: &str) {
        self.report
            .about(path.to_string_lossy().as_bytes(), sentence);
    }

    fn unread(&mut self, path: &Path, error: &io::Error) {
        self.tell(
            path,
            &format!("Not uploaded, it could not be read: {error}."),
        );
    }

    /// A chosen entry and everything below it.
    async fn root(&mut self, chosen: &Path) -> Result<(), SftpError> {
        let path = chosen.to_path_buf();
        let found = match self.blocking(move || follow(&path)).await? {
            Ok(found) => found,
            Err(error) => {
                self.unread(chosen, &error);
                return Ok(());
            }
        };
        let Some(disk) = found.name else {
            self.tell(chosen, "Not uploaded, this cannot be selected.");
            return Ok(());
        };
        let name = wire_name(&disk);
        self.budget
            .take(1, name.as_deref().unwrap_or(disk.as_encoded_bytes()))?;
        let Some(name) = name else {
            self.tell(chosen, BAD_NAME);
            return Ok(());
        };
        let kind = found.metadata.file_type();
        if !kind.is_dir() && !kind.is_file() {
            self.tell(chosen, SPECIAL);
            return Ok(());
        }
        let index = self.sources.items.len() as u32;
        self.sources.roots.push(Root {
            index,
            chosen: chosen.to_path_buf(),
            real: found.real,
        });
        let mut pending = vec![Found {
            parent: None,
            depth: 1,
            name,
            disk,
            folder: kind.is_dir(),
            size: if kind.is_file() {
                found.metadata.len()
            } else {
                0
            },
        }];
        // A stack, the next entry on top: that is preorder.
        while let Some(found) = pending.pop() {
            self.add(found, &mut pending).await?;
        }
        Ok(())
    }

    /// Takes `found` among the items and, for a folder, puts its entries on `pending`. A folder
    /// that cannot be read is no item: nothing of it is uploaded.
    async fn add(&mut self, found: Found, pending: &mut Vec<Found>) -> Result<(), SftpError> {
        let index = self.sources.items.len() as u32;
        let depth = found.depth;
        self.sources.items.push(Source {
            parent: found.parent,
            name: found.name,
            disk: found.disk,
            folder: found.folder,
            size: found.size,
        });
        if !found.folder {
            return Ok(());
        }
        let Some(location) = self.sources.location(index) else {
            return Ok(());
        };
        self.hooks.progress(&Progress {
            current: display_name(&self.sources.items[index as usize].name),
            ..Progress::default()
        });
        let shown_path = self.sources.shown_path(index);
        let (budget, cancel) = (self.budget, self.hooks.cancel().clone());
        let read = self
            .blocking(move || read_folder(&location, depth + 1, budget, &cancel))
            .await?;
        let folder = match read {
            Ok(folder) => folder,
            Err(Unread::Job(error)) => return Err(error),
            Err(Unread::Io(error)) => {
                // The folder was counted; its entry stays without being made.
                self.sources.items.pop();
                self.sources.roots.retain(|root| root.index != index);
                self.unread(Path::new(&shown_path), &error);
                return Ok(());
            }
        };
        self.budget = folder.budget;
        for (disk, why) in folder.left_out {
            let name = shown(disk.to_string_lossy().as_bytes());
            let folder = shown(shown_path.as_bytes());
            self.report.push(format!("{folder}: \"{name}\": {why}"));
        }
        // Reversed, so that the first one is on top.
        for entry in folder.entries.into_iter().rev() {
            pending.push(Found {
                parent: Some(index),
                depth: depth + 1,
                ..entry
            });
        }
        Ok(())
    }
}

/// The entries of one folder, by name.
struct Folder {
    budget: Budget,
    entries: Vec<Found>,
    /// Names that are not uploaded, and why.
    left_out: Vec<(OsString, &'static str)>,
}

enum Unread {
    Job(SftpError),
    Io(io::Error),
}

impl From<io::Error> for Unread {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Whether an entry of a folder is a folder, and its size, which is only asked of a file; or why
/// it is not uploaded. An entry that cannot be asked about is left out alone.
fn entry_of(
    kind: io::Result<fs::FileType>,
    len: impl FnOnce() -> io::Result<u64>,
) -> Result<(bool, u64), &'static str> {
    let kind = kind.map_err(|_| UNREAD)?;
    if kind.is_symlink() {
        Err(LINK)
    } else if kind.is_dir() {
        Ok((true, 0))
    } else if kind.is_file() {
        Ok((false, len().map_err(|_| UNREAD)?))
    } else {
        Err(SPECIAL)
    }
}

/// Reads one folder to its end, counting its entries, which are `depth` levels down. Blocks.
fn read_folder(
    location: &Location,
    depth: usize,
    mut budget: Budget,
    cancel: &Cancel,
) -> Result<Folder, Unread> {
    check_folders(&location.root, &location.path).map_err(unreadable)?;
    let mut entries = Vec::new();
    let mut left_out = Vec::new();
    for entry in fs::read_dir(&location.path)? {
        if cancel.is_cancelled() {
            return Err(Unread::Job(SftpError::Cancelled));
        }
        let entry = entry?;
        let disk = entry.file_name();
        let name = wire_name(&disk);
        budget
            .take(depth, name.as_deref().unwrap_or(disk.as_encoded_bytes()))
            .map_err(Unread::Job)?;
        let Some(name) = name else {
            left_out.push((disk, BAD_NAME));
            continue;
        };
        // Neither of these follows a link.
        match entry_of(entry.file_type(), || Ok(entry.metadata()?.len())) {
            Ok((folder, size)) => entries.push(Found {
                parent: None,
                depth,
                name,
                disk,
                folder,
                size,
            }),
            Err(why) => left_out.push((disk, why)),
        }
    }
    entries.sort_by(|a, b| a.disk.cmp(&b.disk));
    left_out.sort();
    Ok(Folder {
        budget,
        entries,
        left_out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_that_cannot_be_asked_about_is_left_out_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        fs::write(&path, b"abc").unwrap();
        let file = || Ok(fs::symlink_metadata(&path).unwrap().file_type());
        let folder = || Ok(fs::symlink_metadata(dir.path()).unwrap().file_type());
        let denied = || io::Error::from(io::ErrorKind::PermissionDenied);

        assert_eq!(entry_of(file(), || Ok(3)), Ok((false, 3)));
        // a folder's size is not asked for
        assert_eq!(entry_of(folder(), || Err(denied())), Ok((true, 0)));
        assert_eq!(entry_of(Err(denied()), || Ok(0)), Err(UNREAD));
        assert_eq!(entry_of(file(), || Err(denied())), Err(UNREAD));
    }
}
