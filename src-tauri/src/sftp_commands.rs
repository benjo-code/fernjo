//! Tauri commands of the file panel next to an SSH tab (M16): plain async functions over
//! `&AppState` plus the wrappers in [`handlers`]. The state per session is in `sessions/files.rs`.
//!
//! # Wire contract
//!
//! Every command takes the session id and answers a [`ListingView`]: `{listing, path, crumbs,
//! entries: [{name, kind, size, modified}], truncated, leftOut}`. `listing` is the id of this
//! listing; entries are addressed by (listing id, index), so names that are not UTF-8 keep
//! working. `path`, `crumbs` (`"/"`, then one name per level) and the names are for showing only:
//! control and direction characters are replaced. `kind` is `folder`, `file`, `link` or `other`;
//! `size` (bytes) and `modified` (seconds since 1970) are `null` when the server sent none. At
//! most 10 000 entries come in the server's order; `truncated` says there are more and `leftOut`
//! counts names that cannot be used.
//!
//! * `sftp_open(id)`: opens the SFTP channel when none is alive and lists the folder shown last
//!   (also before a reconnect of the tab), or the home folder when that fails or there is none.
//! * `sftp_navigate(id, to)`: `to` is `{to:"entry",listing,index}` (a link opens only when it
//!   points to a folder), `{to:"up"}`, `{to:"crumb",listing,index}`, `{to:"refresh"}` or
//!   `{to:"path",text}` (the one place where the webview sends a remote path; a relative one
//!   starts at the shown folder).
//! * `sftp_new_folder(id, listing, name)` and `sftp_rename(id, listing, index, name)` change the
//!   server and answer the shown folder read again. A rename never replaces.
//!
//! The newest command wins: each of them cancels the read of an older one, which answers
//! `cancelled`. A change that was asked for is made even when a newer command overtakes it (it
//! then answers `cancelled` instead of the listing). A command that fails keeps the listing shown
//! before.
//!
//! Errors: `not_found` and `session_not_connected` (no running shell, also every RDP tab) for the
//! session, `listing_stale` for an id that is no longer current or an index outside it, and the
//! codes of `fernjo_ssh::sftp::SftpError`. A lost channel is opened again by the next command.

use fernjo_ssh::sftp::{
    EntryKind, Listing, RemotePath, SftpClient, SftpError, check_new_name, display_name,
};
use serde::{Deserialize, Serialize};

use crate::commands::CommandError;
use crate::sessions::{Panel, Shown};
use crate::state::AppState;

/// A folder as the panel shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListingView {
    pub listing: u64,
    pub path: String,
    pub crumbs: Vec<String>,
    pub entries: Vec<EntryView>,
    pub truncated: bool,
    pub left_out: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntryView {
    pub name: String,
    pub kind: KindView,
    pub size: Option<u64>,
    pub modified: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum KindView {
    Folder,
    File,
    Link,
    Other,
}

/// Where the panel goes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "to", rename_all = "camelCase")]
pub enum NavTarget {
    Entry { listing: u64, index: usize },
    Up {},
    Crumb { listing: u64, index: usize },
    Refresh {},
    Path { text: String },
}

/// A [`NavTarget`] resolved against the panel; what is left needs the server.
enum Move {
    Folder(RemotePath),
    /// A link, opened when it points to a folder.
    Link(RemotePath),
    Home,
    /// A typed path, relative to the folder (the home folder when there is none).
    Typed(Option<RemotePath>, String),
}

fn listing_stale() -> CommandError {
    CommandError {
        code: "listing_stale".to_string(),
        message: "The folder view is out of date; refresh the folder and try again.".to_string(),
    }
}

fn link_to_no_folder() -> CommandError {
    CommandError {
        code: SftpError::NotAFolder.code().to_string(),
        message: "This link does not point to a folder. Links are not downloaded.".to_string(),
    }
}

/// The shown listing, when `listing` is its id.
fn current<'a>(panel: &Panel<'a>, listing: u64) -> Result<&'a Shown, CommandError> {
    panel
        .shown
        .filter(|shown| shown.id == listing)
        .ok_or_else(listing_stale)
}

/// The path of entry `index` of the listing.
fn entry_path(shown: &Shown, index: usize) -> Result<(RemotePath, EntryKind), CommandError> {
    let entry = shown.listing.entries.get(index).ok_or_else(listing_stale)?;
    Ok((shown.listing.path.join(&entry.name)?, entry.kind))
}

fn plan(panel: &Panel<'_>, to: NavTarget) -> Result<Move, CommandError> {
    let here = || panel.folder.cloned();
    Ok(match to {
        NavTarget::Entry { listing, index } => {
            let (path, kind) = entry_path(current(panel, listing)?, index)?;
            match kind {
                EntryKind::Link => Move::Link(path),
                // reading it tells whether it is a folder (a server may send no types)
                _ => Move::Folder(path),
            }
        }
        NavTarget::Up {} => match here() {
            Some(folder) => Move::Folder(folder.parent().unwrap_or(folder)),
            None => Move::Home,
        },
        NavTarget::Crumb { listing, index } => {
            let crumbs = current(panel, listing)?.listing.path.crumbs();
            Move::Folder(crumbs.into_iter().nth(index).ok_or_else(listing_stale)?)
        }
        NavTarget::Refresh {} => here().map_or(Move::Home, Move::Folder),
        NavTarget::Path { text } => Move::Typed(here(), text),
    })
}

async fn home(client: &SftpClient) -> Result<Listing, CommandError> {
    let folder = client.home().await?;
    Ok(client.list(&folder).await?)
}

async fn go(client: &SftpClient, to: Move) -> Result<Listing, CommandError> {
    let folder = match to {
        Move::Folder(folder) => folder,
        Move::Link(path) => match client.stat(&path).await? {
            Some(stat) if stat.kind == EntryKind::Folder => path,
            _ => return Err(link_to_no_folder()),
        },
        Move::Home => return home(client).await,
        Move::Typed(from, text) => {
            let from = match from {
                Some(from) => from,
                None => client.home().await?,
            };
            client.resolve_typed(&from, &text).await?
        }
    };
    Ok(client.list(&folder).await?)
}

fn view(shown: &Shown) -> ListingView {
    let listing = &shown.listing;
    ListingView {
        listing: shown.id,
        path: listing.path.display(),
        crumbs: listing
            .path
            .crumbs()
            .iter()
            .map(|crumb| crumb.file_name().map_or("/".to_string(), display_name))
            .collect(),
        entries: listing
            .entries
            .iter()
            .map(|entry| EntryView {
                name: display_name(&entry.name),
                kind: match entry.kind {
                    EntryKind::Folder => KindView::Folder,
                    EntryKind::File => KindView::File,
                    EntryKind::Link => KindView::Link,
                    EntryKind::Other => KindView::Other,
                },
                size: entry.size,
                modified: entry.mtime,
            })
            .collect(),
        truncated: listing.truncated,
        left_out: listing.left_out,
    }
}

/// Opens the panel's channel and lists the folder shown last, falling back to the home folder.
///
/// # Errors
/// See the module documentation.
pub async fn sftp_open(state: &AppState, id: &str) -> Result<ListingView, CommandError> {
    let files = state.sessions.files(id)?;
    let (turn, folder) = files.turn(|panel| Ok(panel.folder.cloned()))?;
    let client = files.client(turn).await?;
    let read = async {
        if let Some(folder) = folder {
            match client.list(&folder).await {
                // the folder is gone or refused; a lost channel is reported
                Err(e) if !e.is_lost() => {}
                result => return Ok(result?),
            }
        }
        home(&client).await
    };
    Ok(view(&*files.show(turn, read).await?))
}

/// Shows another folder, or the same one read again.
///
/// # Errors
/// See the module documentation.
pub async fn sftp_navigate(
    state: &AppState,
    id: &str,
    to: NavTarget,
) -> Result<ListingView, CommandError> {
    let files = state.sessions.files(id)?;
    let (turn, to) = files.turn(|panel| plan(&panel, to))?;
    let client = files.client(turn).await?;
    Ok(view(&*files.show(turn, go(&client, to)).await?))
}

/// Makes a folder in the shown folder and reads that again.
///
/// # Errors
/// `invalid_name`, `name_exists`; see the module documentation.
pub async fn sftp_new_folder(
    state: &AppState,
    id: &str,
    listing: u64,
    name: String,
) -> Result<ListingView, CommandError> {
    let files = state.sessions.files(id)?;
    let (turn, folder) = files.turn(|panel| {
        let folder = current(&panel, listing)?.listing.path.clone();
        check_new_name(&name)?;
        Ok(folder)
    })?;
    let client = files.client(turn).await?;
    client
        .create_folder(&folder, &name)
        .await
        .map_err(|e| files.failed(turn, e.into()))?;
    let read = async { Ok(client.list(&folder).await?) };
    Ok(view(&*files.show(turn, read).await?))
}

/// Gives an entry of the shown folder another name and reads the folder again.
///
/// # Errors
/// `invalid_name`, `name_exists`; see the module documentation.
pub async fn sftp_rename(
    state: &AppState,
    id: &str,
    listing: u64,
    index: usize,
    name: String,
) -> Result<ListingView, CommandError> {
    let files = state.sessions.files(id)?;
    let (turn, (folder, from)) = files.turn(|panel| {
        let shown = current(&panel, listing)?;
        let (from, _) = entry_path(shown, index)?;
        check_new_name(&name)?;
        Ok((shown.listing.path.clone(), from))
    })?;
    let client = files.client(turn).await?;
    client
        .rename(&from, &name)
        .await
        .map_err(|e| files.failed(turn, e.into()))?;
    let read = async { Ok(client.list(&folder).await?) };
    Ok(view(&*files.show(turn, read).await?))
}

/// The `#[tauri::command]` wrappers registered in `run()`. All are `async`, so a slow server
/// never holds the main thread.
pub mod handlers {
    use super::*;
    use tauri::State;

    #[tauri::command]
    pub async fn sftp_open(
        state: State<'_, AppState>,
        id: String,
    ) -> Result<ListingView, CommandError> {
        super::sftp_open(&state, &id).await
    }

    #[tauri::command]
    pub async fn sftp_navigate(
        state: State<'_, AppState>,
        id: String,
        to: NavTarget,
    ) -> Result<ListingView, CommandError> {
        super::sftp_navigate(&state, &id, to).await
    }

    #[tauri::command]
    pub async fn sftp_new_folder(
        state: State<'_, AppState>,
        id: String,
        listing: u64,
        name: String,
    ) -> Result<ListingView, CommandError> {
        super::sftp_new_folder(&state, &id, listing, name).await
    }

    #[tauri::command]
    pub async fn sftp_rename(
        state: State<'_, AppState>,
        id: String,
        listing: u64,
        index: usize,
        name: String,
    ) -> Result<ListingView, CommandError> {
        super::sftp_rename(&state, &id, listing, index, name).await
    }
}

#[cfg(test)]
pub(crate) mod tests;
