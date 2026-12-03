//! Tauri commands of the file panel next to an SSH tab (M16): plain async functions over
//! `&AppState` plus the wrappers in [`handlers`]. The state per session is in `sessions/files.rs`.
//!
//! # Wire contract
//!
//! Every command takes the session id.
//!
//! ## Folders
//!
//! These four answer a [`ListingView`]: `{listing, path, crumbs,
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
//! then answers `cancelled` instead of the listing). A read (`sftp_open`, `sftp_navigate`) that
//! is overtaken while it waits for another command to open the channel answers `cancelled` at
//! once; the read that is opening it finishes the open, for the newer command, and then answers
//! `cancelled`. A command that fails keeps the listing shown before.
//!
//! Errors: `not_found` and `session_not_connected` (no running shell, also every RDP tab) for the
//! session, `listing_stale` for an id that is no longer current or an index outside it, and the
//! codes of `fernjo_ssh::sftp::SftpError`. A lost channel is opened again by the next command.
//!
//! ## Transfers
//!
//! A job is one user action. The session runs one at a time, in the order they were made; at most
//! 100 wait (`too_many_jobs`). Jobs have no answer of their own: the commands below return the
//! job id, and everything else arrives on the session's channel as `{kind:"job", job}` with the
//! whole job:
//!
//! `{id, op, label, state, filesDone, filesTotal, bytesDone, bytesTotal, current, error, report,
//! moreLines, question}`. `id` counts up within the tab and is never used twice. `op` is
//! `download`, `upload` or `delete`; `label` says what it is ("Upload 3 items", "Delete
//! notes.txt"). `state` is `waiting`, `running`, `done`, `failed` or `cancelled`; every job is
//! first sent as `waiting`. The counts are 0 until the job has read what it has to do (`current`
//! is set before that); a delete counts items in `filesDone`/`filesTotal` and no bytes. `current`
//! is the name being worked on and empty unless the job runs. `error` is a sentence, set only for
//! `failed`. `report` (at most 100 lines, `moreLines` counts the rest) is empty until the job is
//! finished; `done` with report lines means items failed or were renamed or skipped. `question`
//! is `null` or `{id, name, linkTarget}`: the running job waits until it is answered or
//! cancelled (`linkTarget`: the file a link of that name points to would be replaced). Names in
//! all of these are fit to be shown.
//!
//! The finished jobs of a tab stay listed, also across a reconnect, at most 100 of them (the
//! oldest go first, without an event).
//!
//! * `sftp_delete(id, listing, indices)`: deletes those entries, folders with everything inside.
//! * `sftp_download(id, listing, indices)`: asks for the target folder in a native dialog, then
//!   downloads those entries. `null` when the dialog was cancelled.
//! * `sftp_upload(id, listing, kind)`: asks for files (`kind` `files`) or one folder (`folder`)
//!   in a native dialog, then uploads them into the folder of that listing. `null` when the
//!   dialog was cancelled.
//! * `sftp_upload_dropped(id, listing, dropId)`: uploads the files of a drop (below) into the
//!   folder of that listing. `drop_expired` when the drop was used, replaced by a newer one, is
//!   30 s old or older than the page.
//! * `sftp_cancel(id, job)`: a waiting job ends at once, a running one once it has cleaned up; a
//!   finished one stays as it is.
//! * `sftp_answer(id, job, question, answer)`: `answer` is `replace`, `skip`, `replaceAll`,
//!   `skipAll` or `cancel` (ends the job).
//! * `sftp_clear_finished(id)`: takes the finished jobs off the list and returns their ids.
//!
//! The first four need a running shell and a current listing, both checked before a dialog
//! opens or a drop is taken (a refused drop stays usable); a session that ended or reconnected
//! while the dialog was open answers `sftp_session_ended` and nothing is transferred. The other
//! three also work on a disconnected tab; an unknown job, or a question that is not open any
//! more, is `not_found`.
//!
//! ## Drops
//!
//! Files dropped on the window raise the event `files-drop` for the window `main` with
//! `{id, count, x, y}`: the id of the drop, the number of items and the position in CSS pixels.
//! Rust keeps the paths (`file_drop.rs`), one drop at a time. The UI uses a drop only when the
//! position lies on the file panel of the visible tab, with `sftp_upload_dropped` for that tab
//! and its listing; a drop anywhere else does nothing.
//!
//! No command takes a local path: the dialogs run here and a drop is named by its id. What
//! follows them is in [`sftp_download_to`] and [`sftp_upload_paths`], which take what a dialog
//! or a drop brings and are not commands. They keep what the panel showed before the dialog: a
//! panel that moved on meanwhile does not change where a job goes. Each dialog's title says what
//! it does and names the connection ([`dialog_title`]).

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use fernjo_ssh::sftp::{
    EntryKind, Listing, Overwrite, RemotePath, SftpClient, SftpError, check_new_name, display_name,
};
use serde::{Deserialize, Serialize};

use crate::commands::{CommandError, with_store};
use crate::connect_plan::Target;
use crate::sessions::{Files, Panel, Shown, Work};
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

/// The user's answer to a question about a file that is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OverwriteAnswer {
    Replace,
    Skip,
    ReplaceAll,
    SkipAll,
    /// Ends the job.
    Cancel,
}

impl From<OverwriteAnswer> for Overwrite {
    fn from(answer: OverwriteAnswer) -> Self {
        match answer {
            OverwriteAnswer::Replace => Self::Replace,
            OverwriteAnswer::Skip => Self::Skip,
            OverwriteAnswer::ReplaceAll => Self::ReplaceAll,
            OverwriteAnswer::SkipAll => Self::SkipAll,
            OverwriteAnswer::Cancel => Self::Cancel,
        }
    }
}

/// What the upload dialog chooses: it cannot offer both at once on Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UploadKind {
    Files,
    Folder,
}

/// A native dialog of the file panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileDialog {
    Download,
    UploadFiles,
    UploadFolder,
}

/// The most characters of a connection's name a dialog title shows.
const TITLE_NAME_CHARS: usize = 60;

/// The title of a file dialog of session `id`: what it does and which connection it is for, so
/// that a dialog to upload cannot be taken for one to download into.
pub fn dialog_title(state: &AppState, id: &str, dialog: FileDialog) -> String {
    let server = match connection_name(state, id) {
        Some(name) => format!("“{name}”"),
        None => "the server".to_owned(),
    };
    match dialog {
        FileDialog::Download => format!("Download from {server}: choose where to save"),
        FileDialog::UploadFiles => format!("Upload to {server}: choose files"),
        FileDialog::UploadFolder => format!("Upload to {server}: choose a folder"),
    }
}

/// The name of the connection of session `id`, or the host of a quick connection: one line of at
/// most [`TITLE_NAME_CHARS`] characters.
fn connection_name(state: &AppState, id: &str) -> Option<String> {
    let name = match state.sessions.target(id)? {
        Target::Node(node) => with_store(state, |store| {
            Ok(store.tree().get(node).map(|node| node.name.clone()))
        })
        .ok()??,
        Target::Quick(quick) => quick.host,
    };
    let mut name: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if let Some((cut, _)) = name.char_indices().nth(TITLE_NAME_CHARS) {
        name.truncate(cut);
        name.push('…');
    }
    Some(name)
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
    let client = files.client_for_read(turn).await?;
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
    let client = files.client_for_read(turn).await?;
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

/// What a job about entries of the shown listing starts from: the panel, the connection and the
/// remote paths. The read of a running command goes on.
fn selection(
    state: &AppState,
    id: &str,
    listing: u64,
    indices: &[usize],
) -> Result<(Arc<Files>, u64, Vec<RemotePath>), CommandError> {
    let files = state.sessions.files(id)?;
    let (session, paths) = files.look(|panel| {
        let shown = current(&panel, listing)?;
        let mut taken = std::collections::HashSet::new();
        let paths = indices
            .iter()
            .filter(|index| taken.insert(**index))
            .map(|index| Ok(entry_path(shown, *index)?.0))
            .collect::<Result<Vec<_>, CommandError>>()?;
        if paths.is_empty() {
            return Err(listing_stale());
        }
        Ok(paths)
    })?;
    Ok((files, session, paths))
}

/// What an upload into the shown folder starts from.
fn shown_folder(
    state: &AppState,
    id: &str,
    listing: u64,
) -> Result<(Arc<Files>, u64, RemotePath), CommandError> {
    let files = state.sessions.files(id)?;
    let (session, folder) =
        files.look(|panel| Ok(current(&panel, listing)?.listing.path.clone()))?;
    Ok((files, session, folder))
}

/// Deletes entries of the shown listing, as a job.
///
/// # Errors
/// `listing_stale` (also for no entry at all), `too_many_jobs`; see the module documentation.
pub fn sftp_delete(
    state: &AppState,
    id: &str,
    listing: u64,
    indices: Vec<usize>,
) -> Result<u64, CommandError> {
    let (files, session, targets) = selection(state, id, listing, &indices)?;
    files.enqueue(session, Work::Delete { targets })
}

/// Downloads entries of `listing` into the local folder `target` brings, as a job: all that
/// [`handlers::sftp_download`] does around its dialog. Everything that can refuse does so before
/// `target` is asked; the job is bound to the entries and the connection of that moment, and the
/// folder becomes the one the next dialog starts in. `None` when `target` brings none (the
/// dialog was cancelled). Not a command: only Rust names local folders.
///
/// # Errors
/// `listing_stale` (also for no entry at all), `too_many_jobs`, `sftp_session_ended` and what
/// `target` answers; see the module documentation.
pub async fn sftp_download_to(
    state: &AppState,
    id: &str,
    listing: u64,
    indices: Vec<usize>,
    target: impl Future<Output = Result<Option<PathBuf>, CommandError>>,
) -> Result<Option<u64>, CommandError> {
    let (files, session, sources) = selection(state, id, listing, &indices)?;
    files.check_room(session)?;
    let Some(target) = target.await? else {
        return Ok(None);
    };
    *state
        .last_download_dir
        .lock()
        .map_err(|_| CommandError::internal())? = Some(target.clone());
    // on the connection the entries were chosen on, or not at all
    files
        .enqueue(session, Work::Download { sources, target })
        .map(Some)
}

/// Uploads what `sources` brings into the folder of `listing`, as a job: all that
/// [`handlers::sftp_upload`] does around its dialog, and what a drop does. Everything that can
/// refuse does so before `sources` is asked (so a refused drop is not used up); the job is bound
/// to the folder and the connection of that moment. `None` when `sources` brings none. Not a
/// command: only a dialog or a drop names local files.
///
/// # Errors
/// `listing_stale`, `too_many_jobs`, `sftp_session_ended` and what `sources` answers; see the
/// module documentation.
pub async fn sftp_upload_paths(
    state: &AppState,
    id: &str,
    listing: u64,
    sources: impl Future<Output = Result<Option<Vec<PathBuf>>, CommandError>>,
) -> Result<Option<u64>, CommandError> {
    let (files, session, folder) = shown_folder(state, id, listing)?;
    files.check_room(session)?;
    match sources.await? {
        Some(sources) if !sources.is_empty() => files
            .enqueue(session, Work::Upload { folder, sources })
            .map(Some),
        _ => Ok(None),
    }
}

fn drop_expired() -> CommandError {
    CommandError {
        code: "drop_expired".to_string(),
        message: "That drop is no longer available. Drop the files again.".to_string(),
    }
}

/// Uploads the files of drop `drop_id` into the folder of `listing`, as a job. The session and
/// the listing are checked first, so a refused upload leaves the drop; a job takes it.
///
/// # Errors
/// `drop_expired`, and those of [`sftp_upload_paths`].
pub async fn sftp_upload_dropped(
    state: &AppState,
    id: &str,
    listing: u64,
    drop_id: u64,
) -> Result<u64, CommandError> {
    let dropped = async {
        let paths = state.file_drop.take(drop_id, Instant::now());
        paths.map(Some).ok_or_else(drop_expired)
    };
    // a drop is never empty, so there is always a job
    sftp_upload_paths(state, id, listing, dropped)
        .await?
        .ok_or_else(drop_expired)
}

/// Cancels a job.
///
/// # Errors
/// `not_found`.
pub fn sftp_cancel(state: &AppState, id: &str, job: u64) -> Result<(), CommandError> {
    state.sessions.files_any(id)?.cancel(job)
}

/// Answers the open question of a job.
///
/// # Errors
/// `not_found`.
pub fn sftp_answer(
    state: &AppState,
    id: &str,
    job: u64,
    question: u64,
    answer: OverwriteAnswer,
) -> Result<(), CommandError> {
    state
        .sessions
        .files_any(id)?
        .answer(job, question, answer.into())
}

/// Takes the finished jobs off the list and returns their ids.
///
/// # Errors
/// `not_found`.
pub fn sftp_clear_finished(state: &AppState, id: &str) -> Result<Vec<u64>, CommandError> {
    Ok(state.sessions.files_any(id)?.clear_finished())
}

/// The `#[tauri::command]` wrappers registered in `run()`. All are `async`, so a slow server
/// never holds the main thread; the native dialogs run on a worker thread (`spawn_blocking`).
pub mod handlers {
    use super::*;
    use crate::import_commands::dialog_override;
    use tauri::{AppHandle, Manager, State};
    use tauri_plugin_dialog::{DialogExt, FilePath};

    /// Runs a native dialog off the async threads and makes local paths of what was chosen;
    /// `None` when it was cancelled. In debug builds `FERNJO_DIALOG_FILE` replaces it.
    async fn pick(
        app: &AppHandle,
        dialog: impl FnOnce(AppHandle) -> Option<Vec<FilePath>> + Send + 'static,
    ) -> Result<Option<Vec<PathBuf>>, CommandError> {
        if let Some(path) = dialog_override() {
            return Ok(Some(vec![path]));
        }
        let app = app.clone();
        let picked = tauri::async_runtime::spawn_blocking(move || dialog(app))
            .await
            .map_err(|_| CommandError::internal())?;
        picked
            .map(|paths| paths.into_iter().map(local_path).collect())
            .transpose()
    }

    pub(super) fn local_path(picked: FilePath) -> Result<PathBuf, CommandError> {
        picked.into_path().map_err(|_| CommandError {
            code: "file_unreadable".to_string(),
            message: "The chosen file is not a local file.".to_string(),
        })
    }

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

    #[tauri::command]
    pub async fn sftp_delete(
        state: State<'_, AppState>,
        id: String,
        listing: u64,
        indices: Vec<usize>,
    ) -> Result<u64, CommandError> {
        super::sftp_delete(&state, &id, listing, indices)
    }

    /// The target folder comes from a dialog that starts at the folder used last in this run.
    #[tauri::command]
    pub async fn sftp_download(
        app: AppHandle,
        id: String,
        listing: u64,
        indices: Vec<usize>,
    ) -> Result<Option<u64>, CommandError> {
        let state = app.state::<AppState>();
        let title = super::dialog_title(&state, &id, FileDialog::Download);
        let last = state
            .last_download_dir
            .lock()
            .map_err(|_| CommandError::internal())?
            .clone();
        // opened only when it is awaited, after everything that can refuse
        let dialog = async {
            let picked = pick(&app, move |app| {
                let mut dialog = app.dialog().file().set_title(title);
                if let Some(last) = last {
                    dialog = dialog.set_directory(last);
                }
                dialog.blocking_pick_folder().map(|folder| vec![folder])
            })
            .await?;
            Ok(picked.and_then(|paths| paths.into_iter().next()))
        };
        super::sftp_download_to(&state, &id, listing, indices, dialog).await
    }

    /// The target is the folder the panel showed when the action started.
    #[tauri::command]
    pub async fn sftp_upload(
        app: AppHandle,
        id: String,
        listing: u64,
        kind: UploadKind,
    ) -> Result<Option<u64>, CommandError> {
        let state = app.state::<AppState>();
        let title = super::dialog_title(
            &state,
            &id,
            match kind {
                UploadKind::Files => FileDialog::UploadFiles,
                UploadKind::Folder => FileDialog::UploadFolder,
            },
        );
        let dialog = pick(&app, move |app| {
            let dialog = app.dialog().file().set_title(title);
            match kind {
                UploadKind::Files => dialog.blocking_pick_files(),
                UploadKind::Folder => dialog.blocking_pick_folder().map(|folder| vec![folder]),
            }
        });
        super::sftp_upload_paths(&state, &id, listing, dialog).await
    }

    #[tauri::command]
    pub async fn sftp_upload_dropped(
        state: State<'_, AppState>,
        id: String,
        listing: u64,
        drop_id: u64,
    ) -> Result<u64, CommandError> {
        super::sftp_upload_dropped(&state, &id, listing, drop_id).await
    }

    #[tauri::command]
    pub async fn sftp_cancel(
        state: State<'_, AppState>,
        id: String,
        job: u64,
    ) -> Result<(), CommandError> {
        super::sftp_cancel(&state, &id, job)
    }

    #[tauri::command]
    pub async fn sftp_answer(
        state: State<'_, AppState>,
        id: String,
        job: u64,
        question: u64,
        answer: OverwriteAnswer,
    ) -> Result<(), CommandError> {
        super::sftp_answer(&state, &id, job, question, answer)
    }

    #[tauri::command]
    pub async fn sftp_clear_finished(
        state: State<'_, AppState>,
        id: String,
    ) -> Result<Vec<u64>, CommandError> {
        super::sftp_clear_finished(&state, &id)
    }
}

#[cfg(test)]
pub(crate) mod tests;
