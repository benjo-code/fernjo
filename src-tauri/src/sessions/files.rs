//! The file panel of one session (M16): its SFTP channel, the listing the panel shows and the
//! turns of the commands that read folders (`sftp_commands.rs`).
//!
//! A [`Files`] lives as long as its tab, across reconnects. Every connection of the tab is a new
//! `session` number; whatever a command started under an older one answers `sftp_session_ended`
//! and changes nothing here. Of the commands that read a folder only the newest may show what it
//! read: [`Files::turn`] ends the read that runs.
//!
//! Locking: `state` is held for short sections without an await, and no other lock is taken while
//! it is held. `opening` lets one SFTP channel be opened at a time and is the only lock held
//! across an await, bounded by the timeouts of the open. Neither is ever held together with a lock
//! of the session manager.

use std::future::Future;
use std::sync::{Arc, Mutex};

use fernjo_ssh::SftpOpener;
use fernjo_ssh::sftp::{Listing, RemotePath, SftpClient, SftpError, SftpOptions};
use tokio::sync::watch;

use super::{Sink, lock};
use crate::commands::CommandError;

impl From<SftpError> for CommandError {
    fn from(e: SftpError) -> Self {
        CommandError {
            code: e.code().to_string(),
            message: e.to_string(),
        }
    }
}

/// A listing the panel was given, with the id the webview addresses its entries by.
pub(crate) struct Shown {
    pub id: u64,
    pub listing: Listing,
}

/// What a command may build on.
pub(crate) struct Panel<'a> {
    /// The current listing; `None` before the first one and after the session ended.
    pub shown: Option<&'a Shown>,
    /// The folder shown last, kept across reconnects.
    pub folder: Option<&'a RemotePath>,
}

/// A command's place in the order of the commands.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Turn {
    session: u64,
    number: u64,
}

#[derive(Default)]
struct State {
    /// Counts the connections and their ends.
    session: u64,
    /// The session has a shell.
    shell: bool,
    opener: Option<SftpOpener>,
    /// The panel's channel. A lost one stays until the next command replaces it.
    client: Option<SftpClient>,
    shown: Option<Arc<Shown>>,
    folder: Option<RemotePath>,
    /// The id of the newest listing; ids are never used twice.
    listings: u64,
}

/// The file panel's state of one session.
pub(crate) struct Files {
    #[expect(dead_code, reason = "the job events of the transfer queue go here")]
    sink: Arc<Sink>,
    state: Mutex<State>,
    opening: tokio::sync::Mutex<()>,
    /// The number of the newest turn. Written only while `state` is locked.
    newest: watch::Sender<u64>,
}

impl Files {
    pub(super) fn new(sink: Arc<Sink>) -> Self {
        Self {
            sink,
            state: Mutex::default(),
            opening: tokio::sync::Mutex::default(),
            newest: watch::Sender::new(0),
        }
    }

    /// The session has a shell; `opener` opens SFTP on its connection.
    pub(super) fn connected(&self, opener: SftpOpener) {
        self.replace_session(Some(opener));
    }

    /// The session has no shell any more (or the tab is closing): the channel is closed, the
    /// listing is dropped and whatever runs ends. The folder is remembered.
    pub(crate) fn session_ended(&self) {
        self.replace_session(None);
    }

    fn replace_session(&self, opener: Option<SftpOpener>) {
        let client = {
            // A poisoned lock must not keep a channel alive.
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.session += 1;
            state.shell = opener.is_some();
            state.opener = opener;
            state.shown = None;
            self.newest.send_modify(|number| *number += 1);
            state.client.take()
        };
        if let Some(client) = client {
            client.close();
        }
    }

    /// Marks the session as having a shell and gives it this SFTP client.
    #[cfg(test)]
    pub(crate) fn attach_client(&self, client: SftpClient) {
        let mut state = self.state.lock().unwrap();
        state.shell = true;
        state.client = Some(client);
    }

    pub(super) fn has_shell(&self) -> Result<bool, CommandError> {
        Ok(lock(&self.state)?.shell)
    }

    /// Starts a command that ends with a new listing. `plan` reads what the command builds on;
    /// when it refuses, nothing changes. Otherwise the read of an older command is cancelled.
    pub(crate) fn turn<T>(
        &self,
        plan: impl FnOnce(Panel<'_>) -> Result<T, CommandError>,
    ) -> Result<(Turn, T), CommandError> {
        let state = lock(&self.state)?;
        if !state.shell {
            return Err(super::no_shell());
        }
        let planned = plan(Panel {
            shown: state.shown.as_deref(),
            folder: state.folder.as_ref(),
        })?;
        let mut number = 0;
        self.newest.send_modify(|newest| {
            *newest += 1;
            number = *newest;
        });
        let turn = Turn {
            session: state.session,
            number,
        };
        Ok((turn, planned))
    }

    /// The panel's SFTP client, opening the channel when none is alive. An open is not cancelled
    /// by a newer turn: the newer command waits for it and uses the same channel.
    pub(crate) async fn client(&self, turn: Turn) -> Result<SftpClient, CommandError> {
        if let Some(client) = self.alive(turn)? {
            return Ok(client);
        }
        let _one_at_a_time = self.opening.lock().await;
        if let Some(client) = self.alive(turn)? {
            return Ok(client);
        }
        let opener = {
            let state = lock(&self.state)?;
            if state.session != turn.session {
                return Err(SftpError::SessionEnded.into());
            }
            // Only a test attaches a client without an opener.
            state.opener.clone().ok_or(SftpError::Lost)?
        };
        // Awaited to its end or dropped with the command, as `SftpOpener::open` asks.
        let client = opener
            .open(SftpOptions::default())
            .await
            .map_err(|e| self.failed(turn, e.into()))?;
        let mut state = lock(&self.state)?;
        if state.session != turn.session {
            // dropping the client closes the channel
            return Err(SftpError::SessionEnded.into());
        }
        state.client = Some(client.clone());
        Ok(client)
    }

    fn alive(&self, turn: Turn) -> Result<Option<SftpClient>, CommandError> {
        let state = lock(&self.state)?;
        if state.session != turn.session {
            return Err(SftpError::SessionEnded.into());
        }
        Ok(state.client.clone().filter(|client| !client.is_lost()))
    }

    /// What a failed command answers: when its session ended or is ending, that is the reason.
    pub(crate) fn failed(&self, turn: Turn, error: CommandError) -> CommandError {
        let ending = lock(&self.state).is_ok_and(|state| {
            state.session != turn.session
                || state
                    .opener
                    .as_ref()
                    .is_some_and(SftpOpener::session_ending)
        });
        if ending {
            SftpError::SessionEnded.into()
        } else {
            error
        }
    }

    /// Runs the read of a turn and shows its listing. A newer turn drops the read (which closes
    /// the folder on the server) and this one answers `cancelled`; a read that fails keeps the
    /// listing shown before.
    pub(crate) async fn show(
        &self,
        turn: Turn,
        read: impl Future<Output = Result<Listing, CommandError>>,
    ) -> Result<Arc<Shown>, CommandError> {
        let mut newest = self.newest.subscribe();
        let overtaken = async move {
            // The sender lives in `self`, so waiting cannot fail.
            let _ = newest.wait_for(|newest| *newest != turn.number).await;
        };
        let read = tokio::select! {
            biased;
            () = overtaken => None,
            result = read => Some(result),
        };
        let result = {
            let mut state = lock(&self.state)?;
            if state.session != turn.session {
                return Err(SftpError::SessionEnded.into());
            }
            match read {
                Some(result) if *self.newest.borrow() == turn.number => result.map(|listing| {
                    state.listings += 1;
                    state.folder = Some(listing.path.clone());
                    let shown = Arc::new(Shown {
                        id: state.listings,
                        listing,
                    });
                    state.shown = Some(Arc::clone(&shown));
                    shown
                }),
                _ => return Err(SftpError::Cancelled.into()),
            }
        };
        result.map_err(|error| self.failed(turn, error))
    }
}
