//! The file panel of one session (M16): its SFTP channel, the listing the panel shows, the turns
//! of the commands that read folders (`sftp_commands.rs`) and its transfer queue (`jobs`).
//!
//! A [`Files`] lives as long as its tab, across reconnects. Every connection of the tab is a new
//! `session` number; whatever a command started under an older one answers `sftp_session_ended`
//! and changes nothing here, and a job chosen under it never starts on a newer one. Of the
//! commands that read a folder only the newest may show what it read: [`Files::turn`] ends the
//! read that runs.
//!
//! Locking: `state` is held for short sections without an await; the only locks taken while it is
//! held are those inside the two watch channels (`newest`, `running`), which are written only
//! under it. `order` is taken before `state` by every change of a job that is sent, and held
//! until its events are sent (only [`Files::stop`] changes jobs without it, on a muted channel);
//! sending calls back into nothing here. `opening` lets one SFTP channel be opened at a
//! time and is the only lock held across an await, bounded by the timeouts of the open. None of
//! them is ever held together with a lock of the session manager.

use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fernjo_ssh::SftpOpener;
use fernjo_ssh::sftp::{Listing, RemotePath, SftpClient, SftpError, SftpOptions};
use tokio::sync::watch;

use super::Sink;
use crate::commands::CommandError;

mod jobs;

pub use jobs::JobView;
pub(crate) use jobs::Work;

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
    /// The tab is closing: nothing new starts. Never reset.
    closing: bool,
    /// The session has a shell.
    shell: bool,
    opener: Option<SftpOpener>,
    /// The panel's channel. A lost one stays until the next command or job replaces it.
    client: Option<SftpClient>,
    shown: Option<Arc<Shown>>,
    folder: Option<RemotePath>,
    /// The id of the newest listing; ids are never used twice.
    listings: u64,
    /// The jobs of the tab, in the order they were made; finished ones stay across reconnects.
    jobs: Vec<jobs::Job>,
    /// The id of the newest job.
    job_ids: u64,
    /// The id of the newest question.
    questions: u64,
    /// The connection whose runner is at work.
    runner: Option<u64>,
    /// A job of this connection failed because the connection was ending.
    cut_off: bool,
    /// Stands for an opener whose connection is ending, which only a real one can be.
    #[cfg(test)]
    pretend_ending: bool,
}

impl State {
    /// Whether what was started under connection `session` has to stop.
    fn ended(&self, session: u64) -> bool {
        self.closing || self.session != session
    }

    /// Whether the connection has started to end.
    fn ending(&self) -> bool {
        #[cfg(test)]
        if self.pretend_ending {
            return true;
        }
        self.opener.as_ref().is_some_and(SftpOpener::session_ending)
    }

    /// What a command or job builds on; refused without a shell.
    fn panel(&self) -> Result<Panel<'_>, CommandError> {
        if !self.shell || self.closing {
            return Err(super::no_shell());
        }
        Ok(Panel {
            shown: self.shown.as_deref(),
            folder: self.folder.as_ref(),
        })
    }
}

/// The file panel's state of one session.
pub(crate) struct Files {
    sink: Arc<Sink>,
    state: Mutex<State>,
    /// Keeps the job events in the order of the changes.
    order: Mutex<()>,
    opening: tokio::sync::Mutex<()>,
    /// The number of the newest turn. Written only while `state` is locked.
    newest: watch::Sender<u64>,
    /// Jobs whose engine has not returned. Written only while `state` is locked.
    running: watch::Sender<usize>,
    /// A test holds it to keep an engine that returned from being recorded.
    #[cfg(test)]
    returning: Arc<tokio::sync::Mutex<()>>,
}

impl Files {
    pub(super) fn new(sink: Arc<Sink>) -> Self {
        Self {
            sink,
            state: Mutex::default(),
            order: Mutex::default(),
            opening: tokio::sync::Mutex::default(),
            newest: watch::Sender::new(0),
            running: watch::Sender::new(0),
            #[cfg(test)]
            returning: Arc::default(),
        }
    }

    /// A poisoned lock must not keep a channel or a job alive.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The session has a shell; `opener` opens SFTP on its connection.
    pub(super) fn connected(&self, opener: SftpOpener) {
        self.replace_session(Some(opener));
    }

    /// The session has no shell any more: its jobs end, the channel is closed, the listing is
    /// dropped and whatever runs ends. The folder and the finished jobs are remembered.
    ///
    /// True when this cut something off (a job was unfinished, or one failed because the session
    /// was ending): the end is then not a clean one.
    pub(crate) fn session_ended(&self) -> bool {
        self.replace_session(None)
    }

    fn replace_session(&self, opener: Option<SftpOpener>) -> bool {
        let (client, cut) = self.change(|state, changed| {
            // the jobs are cancelled before the channel closes, so their engines see why
            let cut = state.end_jobs(changed) || state.cut_off;
            state.session += 1;
            state.shell = opener.is_some();
            state.opener = opener;
            state.shown = None;
            state.runner = None;
            state.cut_off = false;
            self.newest.send_modify(|number| *number += 1);
            (state.client.take(), cut)
        });
        if let Some(client) = client {
            client.close();
        }
        cut
    }

    /// The tab closes: its jobs are cancelled, running commands end and nothing new starts. The
    /// channel stays open, so that the jobs can remove their temporary files; the end of the
    /// session ([`Files::session_ended`]) closes it.
    pub(super) fn stop(&self) {
        let mut state = self.state();
        state.closing = true;
        state.cancel_jobs();
        self.newest.send_modify(|number| *number += 1);
    }

    /// Whether a job waits or runs.
    pub(crate) fn has_unfinished(&self) -> bool {
        self.state().has_unfinished()
    }

    /// Resolves once no job's engine is at work.
    pub(super) async fn idle(&self) {
        // The sender lives in `self`, so waiting cannot fail.
        let _ = self
            .running
            .subscribe()
            .wait_for(|running| *running == 0)
            .await;
    }

    /// Marks the session as having a shell and gives it this SFTP client.
    #[cfg(test)]
    pub(crate) fn attach_client(&self, client: SftpClient) {
        let mut state = self.state();
        state.shell = true;
        state.client = Some(client);
    }

    /// From now on the connection counts as ending, as its opener would say.
    #[cfg(test)]
    pub(crate) fn pretend_ending(&self, ending: bool) {
        self.state().pretend_ending = ending;
    }

    /// The number of the tab's current connection.
    #[cfg(test)]
    pub(crate) fn session_number(&self) -> u64 {
        self.state().session
    }

    /// While held, a job whose engine returned is not recorded yet.
    #[cfg(test)]
    pub(crate) async fn hold_returning(&self) -> tokio::sync::OwnedMutexGuard<()> {
        Arc::clone(&self.returning).lock_owned().await
    }

    /// Holds the place of whoever opens the channel.
    #[cfg(test)]
    pub(crate) async fn hold_opening(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.opening.lock().await
    }

    pub(super) fn has_shell(&self) -> bool {
        self.state().panel().is_ok()
    }

    /// Reads what a job builds on, with the connection it belongs to; nothing changes.
    ///
    /// # Errors
    /// `session_not_connected` without a shell, and what `plan` refuses.
    pub(crate) fn look<T>(
        &self,
        plan: impl FnOnce(Panel<'_>) -> Result<T, CommandError>,
    ) -> Result<(u64, T), CommandError> {
        let state = self.state();
        let planned = plan(state.panel()?)?;
        Ok((state.session, planned))
    }

    /// Starts a command that ends with a new listing. `plan` reads what the command builds on;
    /// when it refuses, nothing changes. Otherwise the read of an older command is cancelled.
    pub(crate) fn turn<T>(
        &self,
        plan: impl FnOnce(Panel<'_>) -> Result<T, CommandError>,
    ) -> Result<(Turn, T), CommandError> {
        let state = self.state();
        let planned = plan(state.panel()?)?;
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

    /// The SFTP client for a change on the server, opening the channel when none is alive. An open
    /// is not cancelled by a newer turn, and the change waits for it however many there are.
    pub(crate) async fn client(&self, turn: Turn) -> Result<SftpClient, CommandError> {
        Ok(self.open_client(turn.session).await?)
    }

    /// The SFTP client for a read. A read that a newer turn overtakes while it waits for the
    /// channel answers `cancelled`: it neither waits on, opens, nor reports an open. An open it
    /// has started is finished, for the command that overtook it.
    pub(crate) async fn client_for_read(&self, turn: Turn) -> Result<SftpClient, CommandError> {
        if let Some(client) = self.alive(turn.session)? {
            return Ok(client);
        }
        let _one_at_a_time = tokio::select! {
            biased;
            () = self.overtaken(turn) => return Err(self.superseded(turn)),
            one = self.opening.lock() => one,
        };
        if *self.newest.borrow() != turn.number {
            return Err(self.superseded(turn));
        }
        let client = self.open_locked(turn.session).await;
        if *self.newest.borrow() != turn.number {
            return Err(self.superseded(turn));
        }
        Ok(client?)
    }

    /// The panel's SFTP client of connection `session`, opening the channel when none is alive.
    async fn open_client(&self, session: u64) -> Result<SftpClient, SftpError> {
        if let Some(client) = self.alive(session)? {
            return Ok(client);
        }
        let _one_at_a_time = self.opening.lock().await;
        self.open_locked(session).await
    }

    /// [`Files::open_client`] for whoever holds `opening`.
    async fn open_locked(&self, session: u64) -> Result<SftpClient, SftpError> {
        if let Some(client) = self.alive(session)? {
            return Ok(client);
        }
        let opener = {
            let state = self.state();
            if state.ended(session) {
                return Err(SftpError::SessionEnded);
            }
            // Only a test attaches a client without an opener.
            state.opener.clone().ok_or(SftpError::Lost)?
        };
        // Awaited to its end or dropped with the command, as `SftpOpener::open` asks.
        let opened = opener.open(SftpOptions::default()).await;
        let mut state = self.state();
        match opened {
            // dropping the client closes the channel
            _ if state.ended(session) => Err(SftpError::SessionEnded),
            Ok(client) => {
                state.client = Some(client.clone());
                Ok(client)
            }
            Err(_) if state.ending() => Err(SftpError::SessionEnded),
            Err(error) => Err(error),
        }
    }

    fn alive(&self, session: u64) -> Result<Option<SftpClient>, SftpError> {
        let state = self.state();
        if state.ended(session) {
            return Err(SftpError::SessionEnded);
        }
        Ok(state.client.clone().filter(|client| !client.is_lost()))
    }

    /// Resolves once there is a newer turn than `turn`.
    async fn overtaken(&self, turn: Turn) {
        let mut newest = self.newest.subscribe();
        // The sender lives in `self`, so waiting cannot fail.
        let _ = newest.wait_for(|newest| *newest != turn.number).await;
    }

    /// Why an overtaken command stops: the end of its session, or else a newer command.
    fn superseded(&self, turn: Turn) -> CommandError {
        if self.state().ended(turn.session) {
            SftpError::SessionEnded.into()
        } else {
            SftpError::Cancelled.into()
        }
    }

    /// What a failed command answers: when its session ended or is ending, that is the reason.
    pub(crate) fn failed(&self, turn: Turn, error: CommandError) -> CommandError {
        let state = self.state();
        if state.ended(turn.session) || state.ending() {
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
        let read = tokio::select! {
            biased;
            () = self.overtaken(turn) => None,
            result = read => Some(result),
        };
        let result = {
            let mut state = self.state();
            if state.ended(turn.session) {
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
