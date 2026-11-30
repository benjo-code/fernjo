//! Delete: walks everything selected, then removes it from the inside out. A link is removed, never
//! followed. What was removed stays removed when the job ends early.
//!
//! Removal goes by path, and another program on the server may meanwhile put a link where a walked
//! folder was. So before the entries of a folder go, every level from the selected entry down to it
//! must still be a folder, and with each removal the server is asked again what that folder's path
//! resolves to; the question travels beside the removal and costs no further round trip. A swap can
//! then misdirect at most the removal that is already under way.

use super::job::shown;
use super::walk::{Walk, walk};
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
                (Some(parent), _) => Some(look_at_folder(client, cancel, &walk, parent).await?),
            };
            if folder
                .as_ref()
                .is_some_and(|folder| folder.resolved.is_none())
            {
                stays = true;
                let path = shown(path.as_bytes());
                report.push(format!(
                    "{path}: not deleted, a link or something else took the place of its folder."
                ));
                last = folder;
            } else {
                let removal = async {
                    if item.kind == EntryKind::Folder {
                        cancel.stop(client.remove_folder(&path)).await
                    } else {
                        // Never recursive, and a link itself: safe whatever the entry really is.
                        cancel.stop(client.remove_file(&path)).await
                    }
                };
                // Sent after the removal, so it tells how things are once that is done.
                let again = async {
                    match folder {
                        None => Ok(None),
                        Some(folder) => folder.ask_again(client, cancel, &walk).await.map(Some),
                    }
                };
                let (removed, again) = tokio::join!(removal, again);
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
            }
        }
        if let (true, Some(parent)) = (stays, item.parent) {
            occupied[parent as usize] = true;
        }
    }
    hooks.progress(&progress);
    Ok(())
}

/// A walked folder as it was last seen.
struct Folder {
    /// Its item of the walk.
    item: u32,
    /// The path the server resolves it to; `None` once it is not the folder that was walked.
    resolved: Option<RemotePath>,
}

impl Folder {
    /// A link put anywhere on the way to the folder changes what its path resolves to.
    async fn ask_again(
        mut self,
        client: &SftpClient,
        cancel: &Cancel,
        walk: &Walk,
    ) -> Result<Self, SftpError> {
        let path = walk.path(self.item)?;
        let now = answered(
            cancel
                .stop(client.real_path(path.as_bytes().to_vec()))
                .await,
        )?;
        if now != self.resolved {
            self.resolved = None;
        }
        Ok(self)
    }
}

/// Asks for every level from the selected entry down to the folder `item`.
async fn look_at_folder(
    client: &SftpClient,
    cancel: &Cancel,
    walk: &Walk,
    item: u32,
) -> Result<Folder, SftpError> {
    let mut levels = vec![item];
    while let Some(parent) = walk.items[levels[levels.len() - 1] as usize].parent {
        levels.push(parent);
    }
    for &level in levels.iter().rev() {
        let path = walk.path(level)?;
        let stat = answered(cancel.stop(client.lstat(&path)).await)?;
        if !matches!(stat.flatten(), Some(stat) if stat.kind == EntryKind::Folder) {
            return Ok(Folder {
                item,
                resolved: None,
            });
        }
    }
    let path = walk.path(item)?;
    let resolved = cancel
        .stop(client.real_path(path.as_bytes().to_vec()))
        .await;
    Ok(Folder {
        item,
        resolved: answered(resolved)?,
    })
}

/// A reply, or `None` when the server would not say; an error that ends the job stays one.
fn answered<T>(reply: Result<T, SftpError>) -> Result<Option<T>, SftpError> {
    match reply {
        Ok(reply) => Ok(Some(reply)),
        Err(error) if error.is_lost() || error == SftpError::Cancelled => Err(error),
        Err(_) => Ok(None),
    }
}
