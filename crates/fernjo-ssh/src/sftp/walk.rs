//! The walk of a job: everything below the selected entries, read before the job acts on any of
//! it.
//!
//! The server is untrusted. The whole walk is bounded by [`JobLimits`]: every selected entry and
//! every entry a listing brings counts, the unusable ones too, with all bytes of its name. A link
//! is never followed: only what `lstat` calls a folder is opened.

use russh_sftp::protocol::File;

use super::client::OpenHandle;
use super::job::shown;
use super::{
    Cancel, EntryKind, JobHooks, JobLimits, MAX_EMPTY_REPLIES, Progress, RemotePath, Report,
    SftpClient, SftpError, Stat, display_name,
};

/// A file, folder, link or other thing a job has to handle.
pub(super) struct Item {
    /// The folder item this is in; `None` for a selected entry.
    pub(super) parent: Option<u32>,
    /// One path component.
    pub(super) name: Box<[u8]>,
    pub(super) kind: EntryKind,
    /// As far as the server announced it.
    pub(super) size: Option<u64>,
    /// A folder that holds, or may hold, something that is not among the items.
    pub(super) incomplete: bool,
}

/// What a walk found.
pub(super) struct Walk {
    /// In preorder: a folder comes before everything in it.
    pub(super) items: Vec<Item>,
    /// The selected entries: item index and path, ascending by index.
    roots: Vec<(u32, RemotePath)>,
}

impl Walk {
    /// The path of the item at `index` on the server.
    pub(super) fn path(&self, index: u32) -> Result<RemotePath, SftpError> {
        let mut names = Vec::new();
        let mut at = index;
        while let Some(parent) = self.items[at as usize].parent {
            names.push(&self.items[at as usize].name);
            at = parent;
        }
        let root = self
            .roots
            .binary_search_by_key(&at, |(index, _)| *index)
            .map_err(|_| SftpError::InvalidPath)?;
        let mut path = self.roots[root].1.as_bytes().to_vec();
        for name in names.iter().rev() {
            path.push(b'/');
            path.extend_from_slice(name);
        }
        RemotePath::new(path)
    }
}

/// An entry that was counted and is not yet among the items.
struct Found {
    parent: Option<u32>,
    /// 1 for a selected entry.
    depth: usize,
    name: Box<[u8]>,
    kind: EntryKind,
    size: Option<u64>,
}

/// What is left of the limits of a job.
#[derive(Debug, Clone, Copy)]
pub(super) struct Budget {
    limits: JobLimits,
    items: usize,
    name_bytes: usize,
}

impl Budget {
    pub(super) fn new(limits: JobLimits) -> Self {
        Self {
            limits,
            items: 0,
            name_bytes: 0,
        }
    }

    /// Counts one item `depth` levels down; a selected entry is level 1.
    pub(super) fn take(&mut self, depth: usize, name: &[u8]) -> Result<(), SftpError> {
        self.items = self.items.saturating_add(1);
        self.name_bytes = self.name_bytes.saturating_add(name.len());
        if self.items > self.limits.items
            || self.name_bytes > self.limits.name_bytes
            || depth > self.limits.depth
            // Items are addressed by `u32`.
            || u32::try_from(self.items).is_err()
        {
            return Err(SftpError::JobTooLarge);
        }
        Ok(())
    }
}

/// Reads everything at and below `sources`. What cannot be read or named gets a report line; the
/// walk itself fails only when it is too large, cancelled or the channel is gone.
pub(super) async fn walk<H: JobHooks>(
    client: &SftpClient,
    sources: &[RemotePath],
    hooks: &H,
    report: &mut Report,
) -> Result<Walk, SftpError> {
    let mut walker = Walker {
        client,
        hooks,
        report,
        budget: Budget::new(client.limits()),
        walk: Walk {
            items: Vec::new(),
            roots: Vec::new(),
        },
    };
    for source in sources {
        walker.root(source).await?;
    }
    Ok(walker.walk)
}

struct Walker<'a, H> {
    client: &'a SftpClient,
    hooks: &'a H,
    report: &'a mut Report,
    budget: Budget,
    walk: Walk,
}

impl<H: JobHooks> Walker<'_, H> {
    /// A selected entry and everything below it.
    async fn root(&mut self, source: &RemotePath) -> Result<(), SftpError> {
        let shown_source = shown(source.as_bytes());
        // `/` has no name, and `.` or `..` would stand for more than what was selected.
        let name = match source.file_name() {
            Some(name) if !matches!(name, b"." | b"..") => name,
            _ => {
                self.report.push(format!(
                    "{shown_source}: left out, this cannot be selected."
                ));
                return Ok(());
            }
        };
        self.budget.take(1, name)?;
        let Some(stat) = self.look_up(source).await? else {
            return Ok(());
        };
        let index = self.walk.items.len() as u32;
        self.walk.roots.push((index, source.clone()));
        let mut pending = vec![Found {
            parent: None,
            depth: 1,
            name: name.into(),
            kind: stat.kind,
            size: stat.size,
        }];
        // A stack, the next entry on top: that is preorder.
        while let Some(found) = pending.pop() {
            self.add(found, &mut pending).await?;
        }
        Ok(())
    }

    /// Takes `found` among the items and, for a folder, puts its entries on `pending`.
    async fn add(&mut self, found: Found, pending: &mut Vec<Found>) -> Result<(), SftpError> {
        let index = self.walk.items.len() as u32;
        let selected = found.parent.is_none();
        let depth = found.depth;
        self.walk.items.push(Item {
            parent: found.parent,
            name: found.name,
            kind: found.kind,
            size: found.size,
            incomplete: false,
        });
        // A listing may describe a link by what it points to, so a folder is only opened once
        // `lstat` calls it one; and an entry without a type is looked up. `root` did both.
        if !selected && matches!(found.kind, EntryKind::Folder | EntryKind::Other) {
            let path = self.walk.path(index)?;
            let stat = self.look_up(&path).await?;
            let item = &mut self.walk.items[index as usize];
            match stat {
                Some(stat) => {
                    item.kind = stat.kind;
                    item.size = stat.size;
                }
                None if item.kind == EntryKind::Folder => {
                    item.incomplete = true;
                    return Ok(());
                }
                None => {}
            }
        }
        if self.walk.items[index as usize].kind != EntryKind::Folder {
            return Ok(());
        }
        let path = self.walk.path(index)?;
        let first = pending.len();
        let complete = self.read(&path, index, depth + 1, pending).await?;
        self.walk.items[index as usize].incomplete = !complete;
        pending[first..].reverse();
        Ok(())
    }

    /// `lstat`. `None`, with a report line, when nothing is there or the server does not tell.
    async fn look_up(&mut self, path: &RemotePath) -> Result<Option<Stat>, SftpError> {
        let error = match self.hooks.cancel().stop(self.client.lstat(path)).await {
            Ok(Some(stat)) => return Ok(Some(stat)),
            Ok(None) => SftpError::NotFound,
            Err(error) => error,
        };
        self.skip_or_end(path, error)?;
        Ok(None)
    }

    /// An error that concerns one item is reported; one that ends the job is returned.
    fn skip_or_end(&mut self, path: &RemotePath, error: SftpError) -> Result<(), SftpError> {
        if error.is_lost() || error == SftpError::Cancelled {
            return Err(error);
        }
        let path = shown(path.as_bytes());
        self.report
            .push(format!("{path}: could not be read. {error}"));
        Ok(())
    }

    /// Reads a folder completely and puts its entries on `pending`, in the order of the server.
    /// False when it holds, or may hold, something that was left out. A folder that cannot be read
    /// to its end contributes no entry.
    async fn read(
        &mut self,
        folder: &RemotePath,
        index: u32,
        depth: usize,
        pending: &mut Vec<Found>,
    ) -> Result<bool, SftpError> {
        self.hooks.progress(&Progress {
            current: display_name(folder.file_name().unwrap_or_default()),
            ..Progress::default()
        });
        let first = pending.len();
        match self.entries(folder, index, depth, pending).await {
            Ok(complete) => Ok(complete),
            Err(SftpError::JobTooLarge) => Err(SftpError::JobTooLarge),
            Err(error) => {
                pending.truncate(first);
                self.skip_or_end(folder, error)?;
                Ok(false)
            }
        }
    }

    async fn entries(
        &mut self,
        folder: &RemotePath,
        index: u32,
        depth: usize,
        pending: &mut Vec<Found>,
    ) -> Result<bool, SftpError> {
        let (budget, report) = (&mut self.budget, &mut *self.report);
        let mut complete = true;
        let cancel = self.hooks.cancel();
        let handle: OpenHandle = cancel.stop(self.client.open_folder(folder)).await?;
        for_each_entry(self.client, cancel, &handle, |file| {
            let name = file.filename.into_bytes();
            budget.take(depth, &name)?;
            // Unusable as in a listing, or too deep for a path to reach it.
            if !super::path::is_listed_name(&name) || folder.join(&name).is_err() {
                complete = false;
                let folder = shown(folder.as_bytes());
                let name = shown(&name);
                report.push(format!(
                    "{folder}: left out \"{name}\", this name cannot be used."
                ));
                return Ok(());
            }
            let stat = Stat::from(file.attrs);
            pending.push(Found {
                parent: Some(index),
                depth,
                name: name.into(),
                kind: stat.kind,
                size: stat.size,
            });
            Ok(())
        })
        .await?;
        Ok(complete)
    }
}

/// Reads an open folder to its end and hands every entry but `.` and `..` to `each`, whose error
/// ends the read. So do 100 replies in a row without an entry.
pub(super) async fn for_each_entry(
    client: &SftpClient,
    cancel: &Cancel,
    folder: &OpenHandle,
    mut each: impl FnMut(File) -> Result<(), SftpError> + Send,
) -> Result<(), SftpError> {
    let mut empty_replies = 0;
    while let Some(files) = cancel.stop(client.read_batch(folder)).await? {
        let mut empty = true;
        for file in files {
            if matches!(file.filename.as_bytes(), b"." | b"..") {
                continue;
            }
            empty = false;
            each(file)?;
        }
        empty_replies = if empty { empty_replies + 1 } else { 0 };
        if empty_replies == MAX_EMPTY_REPLIES {
            return Err(SftpError::ListingFailed);
        }
    }
    Ok(())
}
