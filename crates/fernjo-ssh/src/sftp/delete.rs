//! Delete: walks everything selected, then removes it from the inside out. A link is removed, never
//! followed. What was removed stays removed when the job ends early.

use super::job::shown;
use super::walk::walk;
use super::{
    EntryKind, JobHooks, Outcome, Progress, RemotePath, Report, SftpClient, SftpError, display_name,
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
            let removed = if item.kind == EntryKind::Folder {
                cancel.stop(client.remove_folder(&path)).await
            } else {
                // Never recursive, and a link itself: safe whatever the entry really is.
                cancel.stop(client.remove_file(&path)).await
            };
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
        }
        if let (true, Some(parent)) = (stays, item.parent) {
            occupied[parent as usize] = true;
        }
    }
    hooks.progress(&progress);
    Ok(())
}
