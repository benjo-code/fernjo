//! Delete: walks everything selected, then removes it from the inside out. A link is removed, never
//! followed. What was removed stays removed when the job ends early.
//!
//! Removal goes by path, and another program on the server may meanwhile put a link where a walked
//! folder was. So a folder's entries go only while the server says the folder is where it was
//! walked: its path resolves to the resolved path of the folder that holds the selected entry plus
//! the walked names (never to whatever it resolves to by now), and every level from the selected
//! entry down is still a folder. That is asked before the first removal in a folder, and about the
//! folder itself again with each removal, sent after it, which costs no further round trip. A swap
//! can then misdirect only a removal that is under way. A server whose `realpath` does not follow
//! links shows a swapped folder by its type, but not a folder swapped further up once the removals
//! below it have begun.

use std::collections::{HashMap, HashSet};

use super::job::shown;
use super::walk::{Walk, walk};
use super::window::Window;
use super::{
    Cancel, EntryKind, JobHooks, Outcome, Progress, RemotePath, Report, SftpClient, SftpError,
    display_name,
};

/// Removes `targets` and everything in them. Nothing is removed unless the whole job is within
/// the limits of the client.
pub async fn delete<H: JobHooks>(
    client: &SftpClient,
    targets: &[RemotePath],
    hooks: &H,
) -> Outcome {
    let mut report = Report::default();
    let result = remove(client, targets, hooks, &mut report).await;
    Outcome::new(result, report)
}

async fn remove<H: JobHooks>(
    client: &SftpClient,
    targets: &[RemotePath],
    hooks: &H,
    report: &mut Report,
) -> Result<(), SftpError> {
    let walk = walk(client, targets, hooks, report).await?;
    let cancel = hooks.cancel();
    let mut progress = Progress {
        files_total: walk.items.len() as u64,
        ..Progress::default()
    };
    // Folders that something stays in.
    let mut occupied = vec![false; walk.items.len()];
    let mut checks = Checks {
        client,
        cancel,
        walk: &walk,
        bases: HashMap::new(),
    };
    // The folders the report has a line about.
    let mut told = HashSet::new();
    // The folder whose entries went last.
    let mut last: Option<Folder> = None;
    // Backwards through the preorder: everything in a folder comes before the folder.
    for (index, item) in walk.items.iter().enumerate().rev() {
        let mut stays = occupied[index] || item.incomplete;
        if item.incomplete {
            let path = shown(walk.path(index as u32)?.as_bytes());
            report.push(format!(
                "{path}: not deleted, not everything in it could be read."
            ));
        } else if !stays {
            let path = walk.path(index as u32)?;
            progress.current = display_name(&item.name);
            hooks.progress(&progress);
            // A selected entry is in a folder the job did not walk.
            let folder = match (item.parent, last.take()) {
                (None, _) => None,
                (Some(parent), Some(folder)) if folder.item == parent => Some(folder),
                (Some(parent), _) => Some(checks.enter(parent).await?),
            };
            match folder {
                Some(folder) if !folder.may_go() => {
                    stays = true;
                    folder.tell(&mut told, report);
                    last = Some(folder);
                }
                folder => {
                    let removal = async {
                        if item.kind == EntryKind::Folder {
                            cancel.stop(client.remove_folder(&path)).await
                        } else {
                            // Never recursive, and a link itself: safe whatever the entry is.
                            cancel.stop(client.remove_file(&path)).await
                        }
                    };
                    let again = async {
                        match folder {
                            None => Ok(None),
                            Some(folder) => checks.ask_again(folder).await.map(Some),
                        }
                    };
                    // In this order: the question tells how things are once the removal is done.
                    let (removed, again) = tokio::join!(biased; removal, again);
                    match removed {
                        Ok(()) => progress.files_done += 1,
                        Err(error) if error.is_lost() || error == SftpError::Cancelled => {
                            return Err(error);
                        }
                        Err(error) => {
                            // What is not there any more holds no folder back.
                            stays = error != SftpError::NotFound;
                            let path = shown(path.as_bytes());
                            report.push(format!("{path}: not deleted. {error}"));
                        }
                    }
                    last = again?;
                    if let Some(folder) = &mut last
                        && matches!(folder.seen, Seen::Elsewhere)
                    {
                        folder.tell_late(&mut told, report);
                        stays = true;
                    }
                }
            }
        }
        if let (true, Some(parent)) = (stays, item.parent) {
            occupied[parent as usize] = true;
        }
    }
    hooks.progress(&progress);
    Ok(())
}

/// What the server says about a walked folder.
#[derive(Debug, Clone, Copy)]
enum Seen {
    /// A folder where it was walked.
    AsWalked,
    /// Nothing is there any more; the removals say so themselves.
    Gone,
    /// A link, or something else, is there or on the way there.
    Elsewhere,
    /// The server would not say.
    Unknown(SftpError),
}

/// A walked folder as it was last seen.
struct Folder {
    /// Its item of the walk.
    item: u32,
    path: RemotePath,
    /// What `path` has to resolve to.
    expected: Result<RemotePath, SftpError>,
    seen: Seen,
}

impl Folder {
    fn may_go(&self) -> bool {
        matches!(self.seen, Seen::AsWalked | Seen::Gone)
    }

    /// One line for the folder, however much stays in it and however often it is entered again.
    fn tell(&self, told: &mut HashSet<u32>, report: &mut Report) {
        if !told.insert(self.item) {
            return;
        }
        let path = shown(self.path.as_bytes());
        report.push(match self.seen {
            Seen::Unknown(error) => format!(
                "{path}: not everything was deleted, this folder could not be checked. {error}"
            ),
            _ => format!(
                "{path}: not everything was deleted, a link or something else took the place of \
                 this folder."
            ),
        });
    }

    /// The change showed after a removal, which may have been carried out beyond it.
    fn tell_late(&self, told: &mut HashSet<u32>, report: &mut Report) {
        if !told.insert(self.item) {
            return;
        }
        let path = shown(self.path.as_bytes());
        report.push(format!(
            "{path}: something else took the place of this folder while it was being emptied; the \
             last removal may have hit what is there now."
        ));
    }
}

/// Asks the server about walked folders.
struct Checks<'a> {
    client: &'a SftpClient,
    cancel: &'a Cancel,
    walk: &'a Walk,
    /// What the folders that hold selected entries resolve to.
    bases: HashMap<RemotePath, Result<RemotePath, SftpError>>,
}

impl Checks<'_> {
    /// Before the first removal in the folder `item`: every level down to it.
    async fn enter(&mut self, item: u32) -> Result<Folder, SftpError> {
        let mut items = vec![item];
        while let Some(parent) = self.walk.items[items[items.len() - 1] as usize].parent {
            items.push(parent);
        }
        let mut levels = Vec::with_capacity(items.len());
        for &level in items.iter().rev() {
            levels.push(self.walk.path(level)?);
        }
        let selected = &levels[0];
        let outside = selected.parent().ok_or(SftpError::InvalidPath)?;
        let base = match self.bases.get(&outside) {
            Some(base) => base.clone(),
            None => {
                let reply = self.client.real_path(outside.as_bytes().to_vec());
                let base = answer(self.cancel.stop(reply).await)?;
                self.bases.insert(outside, base.clone());
                base
            }
        };
        // What cannot be put together (a resolved path may be long) leaves the folder unchecked.
        let mut expected = base;
        for &level in items.iter().rev() {
            let name = &self.walk.items[level as usize].name;
            expected = expected.and_then(|path| path.join(name));
        }
        let path = self.walk.path(item)?;
        let seen = self.see(&path, &expected, &levels).await?;
        Ok(Folder {
            item,
            path,
            expected,
            seen,
        })
    }

    /// The folder itself, again.
    async fn ask_again(&self, mut folder: Folder) -> Result<Folder, SftpError> {
        let levels = std::slice::from_ref(&folder.path);
        folder.seen = self.see(&folder.path, &folder.expected, levels).await?;
        Ok(folder)
    }

    /// What `path` resolves to and what is at each of `levels`, all asked at once.
    async fn see(
        &self,
        path: &RemotePath,
        expected: &Result<RemotePath, SftpError>,
        levels: &[RemotePath],
    ) -> Result<Seen, SftpError> {
        let resolved = self.client.real_path(path.as_bytes().to_vec());
        let types = async {
            let mut window = Window::new();
            for level in levels {
                window.push_back((), self.client.lstat(level));
            }
            let mut types = Vec::with_capacity(levels.len());
            while let Some(((), reply)) = window.next().await {
                types.push(reply);
            }
            types
        };
        let both = async { Ok(tokio::join!(biased; resolved, types)) };
        let (resolved, types) = self.cancel.stop(both).await?;
        let resolved = answer(resolved)?;
        let mut gone = matches!(resolved, Err(SftpError::NotFound));
        let mut unknown = resolved.as_ref().err().copied();
        let mut elsewhere =
            matches!((&resolved, expected), (Ok(now), Ok(expected)) if now != expected);
        for reply in types {
            match answer(reply)? {
                Ok(Some(stat)) => elsewhere |= stat.kind != EntryKind::Folder,
                Ok(None) => gone = true,
                Err(error) => unknown = Some(error),
            }
        }
        Ok(match (elsewhere, gone, unknown, expected) {
            (true, ..) => Seen::Elsewhere,
            (_, true, ..) => Seen::Gone,
            (_, _, Some(error), _) => Seen::Unknown(error),
            (_, _, _, Err(error)) => Seen::Unknown(*error),
            _ => Seen::AsWalked,
        })
    }
}

/// A reply, with an error that ends the job told apart from one the server merely answered.
fn answer<T>(reply: Result<T, SftpError>) -> Result<Result<T, SftpError>, SftpError> {
    match reply {
        Err(error) if error.is_lost() || error == SftpError::Cancelled => Err(error),
        reply => Ok(reply),
    }
}
