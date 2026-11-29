//! The transfer queue of one file panel: downloads, uploads and deletes, one at a time.
//!
//! One runner task per session takes the waiting jobs in order. A job ends only by returning: it
//! is cancelled through its [`Cancel`] and its engine is awaited, never aborted, so that it can
//! remove its temporary files and say what it left behind. What ends it sooner against a server
//! that stopped answering is the close of the SFTP channel (the end of the session does that).
//!
//! A job whose channel closes under it is ended as lost, also while it asks nothing of the
//! server (an open question).
//!
//! Every change of a job is sent to the UI as a [`JobView`] on the session's channel, in the order
//! of the changes; progress alone at most every [`PROGRESS_EVERY`] per job.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fernjo_ssh::sftp::{
    Cancel, Ending, JobHooks, Outcome, Overwrite, OverwriteQuestion, Progress, RemotePath, Report,
    SftpClient, SftpError, delete, display_name, download, upload,
};
use serde::Serialize;
use tokio::sync::oneshot;

use super::{Files, State};
use crate::commands::CommandError;
use crate::sessions::{UiEvent, cap_chars};

/// Most jobs of a session that wait behind the running one.
const MAX_WAITING: usize = 100;
/// Most finished jobs a session keeps; the oldest go first.
const MAX_FINISHED: usize = 100;
/// How often the progress of one job is sent at most.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);
/// Characters of a name in a job's label.
const LABEL_NAME_CHARS: usize = 80;

/// What a job does, with the paths Rust chose or took from its own listing.
pub(crate) enum Work {
    Download {
        sources: Vec<RemotePath>,
        target: PathBuf,
    },
    Upload {
        folder: RemotePath,
        sources: Vec<PathBuf>,
    },
    Delete {
        targets: Vec<RemotePath>,
    },
}

impl Work {
    fn op(&self) -> JobOp {
        match self {
            Self::Download { .. } => JobOp::Download,
            Self::Upload { .. } => JobOp::Upload,
            Self::Delete { .. } => JobOp::Delete,
        }
    }

    /// What the job is called in the list: its verb and the one name, or how many items.
    fn label(&self) -> String {
        let (verb, count, name) = match self {
            Self::Download { sources, .. } => ("Download", sources.len(), remote_name(sources)),
            Self::Upload { sources, .. } => {
                let name = sources.first().and_then(|path| local_name(path));
                ("Upload", sources.len(), name)
            }
            Self::Delete { targets } => ("Delete", targets.len(), remote_name(targets)),
        };
        match name {
            Some(name) if count == 1 => format!("{verb} {}", cap_chars(name, LABEL_NAME_CHARS)),
            _ if count == 1 => format!("{verb} 1 item"),
            _ => format!("{verb} {count} items"),
        }
    }
}

fn remote_name(paths: &[RemotePath]) -> Option<String> {
    paths.first()?.file_name().map(display_name)
}

/// The last name of a local path, fit to be shown; never the folders above it.
fn local_name(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    Some(display_name(name.as_bytes()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum JobOp {
    Download,
    Upload,
    Delete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Waiting,
    Running,
    Done,
    Failed,
    Cancelled,
}

/// A job as the transfer list shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobView {
    pub id: u64,
    pub op: JobOp,
    pub label: String,
    pub state: JobState,
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// The name being worked on; empty unless the job runs.
    pub current: String,
    /// Why a failed job failed.
    pub error: Option<String>,
    /// Empty until the job is finished.
    pub report: Vec<String>,
    /// Report lines that were not kept.
    pub more_lines: u64,
    /// What the running job waits for an answer to.
    pub question: Option<QuestionView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionView {
    pub id: u64,
    pub name: String,
    pub link_target: bool,
}

struct Question {
    view: QuestionView,
    answer: oneshot::Sender<Overwrite>,
}

pub(super) struct Job {
    id: u64,
    /// The connection of the tab it was made for.
    session: u64,
    op: JobOp,
    label: String,
    state: JobState,
    progress: Progress,
    error: Option<SftpError>,
    report: Report,
    question: Option<Question>,
    /// Taken by the runner when the job starts.
    work: Option<Work>,
    cancel: Cancel,
    /// The end of its session cancelled it, so it failed for that reason.
    cut_off: bool,
    /// Its channel closed under it, so it was cancelled and failed as lost.
    lost: bool,
    /// When it was last sent to the UI.
    sent: Instant,
}

impl Job {
    fn unfinished(&self) -> bool {
        matches!(self.state, JobState::Waiting | JobState::Running)
    }

    fn view(&mut self) -> JobView {
        self.sent = Instant::now();
        JobView {
            id: self.id,
            op: self.op,
            label: self.label.clone(),
            state: self.state,
            files_done: self.progress.files_done,
            files_total: self.progress.files_total,
            bytes_done: self.progress.bytes_done,
            bytes_total: self.progress.bytes_total,
            current: self.progress.current.clone(),
            error: self.error.map(|error| error.to_string()),
            report: self.report.lines.clone(),
            more_lines: self.report.more,
            question: self.question.as_ref().map(|q| q.view.clone()),
        }
    }

    /// Ends the job as far as its record goes. A question goes with it.
    fn finish(&mut self, state: JobState, error: Option<SftpError>) -> JobView {
        self.state = state;
        self.error = error;
        self.question = None;
        self.work = None;
        self.progress.current.clear();
        self.view()
    }
}

impl State {
    pub(super) fn has_unfinished(&self) -> bool {
        self.jobs.iter().any(Job::unfinished)
    }

    fn job(&mut self, id: u64) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|job| job.id == id)
    }

    /// The session of the jobs ends: the waiting ones fail at once, the running one is cancelled
    /// and ends when its engine returns. True when one of them was unfinished.
    pub(super) fn end_jobs(&mut self, changed: &mut Vec<JobView>) -> bool {
        let session = self.session;
        let mut cut = false;
        for job in &mut self.jobs {
            if job.session != session || !job.unfinished() {
                continue;
            }
            cut = true;
            if job.state == JobState::Waiting {
                changed.push(job.finish(JobState::Failed, Some(SftpError::SessionEnded)));
            } else if job.lost || !job.cancel.is_cancelled() {
                // One the user cancelled stays cancelled. One cancelled only because its
                // channel was gone is cut off by this end.
                job.cut_off = true;
                job.cancel.cancel();
                job.question = None;
                changed.push(job.view());
            }
        }
        self.forget_old_jobs();
        cut
    }

    /// The tab closes: every job is cancelled. Nothing is sent, the channel is muted.
    pub(super) fn cancel_jobs(&mut self) {
        for job in &mut self.jobs {
            match job.state {
                JobState::Waiting => {
                    job.cancel.cancel();
                    job.finish(JobState::Cancelled, None);
                }
                JobState::Running => {
                    job.cancel.cancel();
                    job.question = None;
                }
                _ => {}
            }
        }
    }

    fn forget_old_jobs(&mut self) {
        let finished = self.jobs.iter().filter(|job| !job.unfinished()).count();
        let mut over = finished.saturating_sub(MAX_FINISHED);
        self.jobs.retain(|job| {
            let drop = over > 0 && !job.unfinished();
            over -= usize::from(drop);
            !drop
        });
    }

    fn room(&self, session: u64) -> Result<(), CommandError> {
        if self.ended(session) {
            return Err(SftpError::SessionEnded.into());
        }
        let waiting = self
            .jobs
            .iter()
            .filter(|job| job.session == session && job.state == JobState::Waiting)
            .count();
        if waiting >= MAX_WAITING {
            return Err(CommandError {
                code: "too_many_jobs".to_string(),
                message: "Too many transfers are waiting; wait for some to finish.".to_string(),
            });
        }
        Ok(())
    }
}

fn unknown_job() -> CommandError {
    CommandError {
        code: "not_found".to_string(),
        message: "That transfer is not in the list any more.".to_string(),
    }
}

fn unknown_question() -> CommandError {
    CommandError {
        code: "not_found".to_string(),
        message: "That question is not open any more.".to_string(),
    }
}

impl Files {
    /// Changes jobs and sends what changed. `order` is held from the change to the send, so the UI
    /// sees the changes in the order they were made; `state` is not held while sending.
    pub(super) fn change<T>(&self, change: impl FnOnce(&mut State, &mut Vec<JobView>) -> T) -> T {
        let _in_order = self
            .order
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut changed = Vec::new();
        let result = change(&mut self.state(), &mut changed);
        for job in changed {
            self.sink.event(&UiEvent::Job { job });
        }
        result
    }

    /// Whether another job of connection `session` can wait; asked before a dialog opens.
    ///
    /// # Errors
    /// `sftp_session_ended`, `too_many_jobs`.
    pub(crate) fn check_room(&self, session: u64) -> Result<(), CommandError> {
        self.state().room(session)
    }

    /// Puts a job in the queue of connection `session` and starts the runner when none is at work.
    ///
    /// # Errors
    /// `sftp_session_ended` when that connection is not the tab's any more (or the tab closes),
    /// `too_many_jobs`.
    pub(crate) fn enqueue(self: &Arc<Self>, session: u64, work: Work) -> Result<u64, CommandError> {
        let (id, start) = self.change(|state, changed| {
            state.room(session)?;
            state.job_ids += 1;
            let mut job = Job {
                id: state.job_ids,
                session,
                op: work.op(),
                label: work.label(),
                state: JobState::Waiting,
                progress: Progress::default(),
                error: None,
                report: Report::default(),
                question: None,
                work: Some(work),
                cancel: Cancel::default(),
                cut_off: false,
                lost: false,
                sent: Instant::now(),
            };
            changed.push(job.view());
            state.jobs.push(job);
            let start = state.runner != Some(session);
            state.runner = Some(session);
            Ok::<_, CommandError>((state.job_ids, start))
        })?;
        if start {
            tauri::async_runtime::spawn(Arc::clone(self).run_jobs(session));
        }
        Ok(id)
    }

    /// Cancels a job: a waiting one ends at once, a running one when it has cleaned up. A
    /// finished one stays as it is.
    ///
    /// # Errors
    /// `not_found` for an unknown job.
    pub(crate) fn cancel(&self, id: u64) -> Result<(), CommandError> {
        self.change(|state, changed| {
            let job = state.job(id).ok_or_else(unknown_job)?;
            match job.state {
                JobState::Waiting => {
                    job.cancel.cancel();
                    changed.push(job.finish(JobState::Cancelled, None));
                    state.forget_old_jobs();
                }
                JobState::Running => {
                    job.cancel.cancel();
                    if job.question.take().is_some() {
                        changed.push(job.view());
                    }
                }
                _ => {}
            }
            Ok(())
        })
    }

    /// Answers the open question of a job.
    ///
    /// # Errors
    /// `not_found` for an unknown job or a question that is not open.
    pub(crate) fn answer(
        &self,
        id: u64,
        question: u64,
        answer: Overwrite,
    ) -> Result<(), CommandError> {
        self.change(|state, changed| {
            let job = state.job(id).ok_or_else(unknown_job)?;
            let open = job
                .question
                .take_if(|open| open.view.id == question)
                .ok_or_else(unknown_question)?;
            changed.push(job.view());
            // Fails only when the job stopped waiting, which ends it anyway.
            let _ = open.answer.send(answer);
            Ok(())
        })
    }

    /// Takes the finished jobs off the list and returns their ids.
    pub(crate) fn clear_finished(&self) -> Vec<u64> {
        self.change(|state, _| {
            let finished = state.jobs.iter().filter(|job| !job.unfinished());
            let ids: Vec<u64> = finished.map(|job| job.id).collect();
            state.jobs.retain(Job::unfinished);
            ids
        })
    }

    /// Runs the waiting jobs of connection `session`, one after another, until none is left.
    async fn run_jobs(self: Arc<Self>, session: u64) {
        while let Some((id, work, cancel)) = self.next_job(session) {
            let hooks = Hooks {
                files: Arc::clone(&self),
                job: id,
                cancel,
            };
            // A task of its own, so that a panic ends this job and not the queue. It is awaited
            // to its end, never aborted.
            let engine = tauri::async_runtime::spawn(perform(session, work, hooks));
            let outcome = engine.await.unwrap_or_else(|_| Outcome {
                ending: Ending::Failed(SftpError::Lost),
                report: Report::default(),
            });
            #[cfg(test)]
            let _held = self.returning.lock().await;
            self.finish_job(session, id, outcome);
        }
    }

    /// Leaves a job of an ended connection whose engine has not returned, as a hung file
    /// operation would; it returns once the guard is dropped.
    #[cfg(test)]
    pub(crate) async fn leave_a_job_returning(
        self: &Arc<Self>,
    ) -> tokio::sync::OwnedMutexGuard<()> {
        let gate = Arc::clone(&self.returning).lock_owned().await;
        let session = self.state().session;
        let targets = Vec::new();
        self.enqueue(session, Work::Delete { targets }).unwrap();
        while self
            .state()
            .jobs
            .iter()
            .any(|job| job.state == JobState::Waiting)
        {
            tokio::task::yield_now().await;
        }
        self.session_ended();
        gate
    }

    fn next_job(&self, session: u64) -> Option<(u64, Work, Cancel)> {
        self.change(|state, changed| {
            // another connection has its own runner
            if state.ended(session) {
                return None;
            }
            let next = state
                .jobs
                .iter_mut()
                .find(|job| job.session == session && job.state == JobState::Waiting);
            let Some(job) = next else {
                state.runner = None;
                return None;
            };
            let work = job.work.take()?;
            job.state = JobState::Running;
            changed.push(job.view());
            let next = (job.id, work, job.cancel.clone());
            self.running.send_modify(|running| *running += 1);
            Some(next)
        })
    }

    /// The channel of a running job closed. Its engine may be waiting for an answer, so nothing
    /// else would notice: it is cancelled, and [`Files::finish_job`] records it as lost. A job
    /// that is cancelled already keeps its reason.
    fn channel_closed(&self, id: u64) {
        self.change(|state, changed| {
            let running = state
                .job(id)
                .filter(|job| job.state == JobState::Running && !job.cancel.is_cancelled());
            if let Some(job) = running {
                job.lost = true;
                job.cancel.cancel();
                if job.question.take().is_some() {
                    changed.push(job.view());
                }
            }
        });
    }

    /// Records how a job ended. A lost channel ends every waiting job with it.
    fn finish_job(&self, session: u64, id: u64, outcome: Outcome) {
        self.change(|state, changed| {
            let ending = match outcome.ending {
                // cancelled only because its channel was gone
                Ending::Cancelled if state.job(id).is_some_and(|job| job.lost) => {
                    Ending::Failed(SftpError::Lost)
                }
                ending => ending,
            };
            let lost = match ending {
                Ending::Failed(error) if error.is_lost() && !state.ended(session) => Some(error),
                _ => None,
            };
            // When the session is ending, that is why the channel is gone.
            let session_ending = lost.is_some() && state.ending();
            let lost = lost.map(|error| {
                if session_ending {
                    SftpError::SessionEnded
                } else {
                    error
                }
            });
            if let Some(job) = state.job(id) {
                let (end, error) = match ending {
                    Ending::Done => (JobState::Done, None),
                    _ if job.cut_off => (JobState::Failed, Some(SftpError::SessionEnded)),
                    Ending::Cancelled => (JobState::Cancelled, None),
                    Ending::Failed(error) => (JobState::Failed, Some(lost.unwrap_or(error))),
                };
                job.report = outcome.report;
                changed.push(job.finish(end, error));
            }
            if let Some(error) = lost {
                state.cut_off |= session_ending;
                for job in &mut state.jobs {
                    if job.session == session && job.state == JobState::Waiting {
                        changed.push(job.finish(JobState::Failed, Some(error)));
                    }
                }
                // not a channel that a command opened meanwhile
                if state.client.as_ref().is_some_and(SftpClient::is_lost) {
                    state.client = None;
                }
            }
            state.forget_old_jobs();
            // under the lock: who waits for the clean-up sees the job finished
            self.running.send_modify(|running| *running -= 1);
        });
    }

    fn progress(&self, id: u64, now: &Progress) {
        self.change(|state, changed| {
            if let Some(job) = state.job(id).filter(|job| job.state == JobState::Running) {
                job.progress = now.clone();
                if job.sent.elapsed() >= PROGRESS_EVERY {
                    changed.push(job.view());
                }
            }
        });
    }

    /// Puts a question on a job; `None` when the job is not to go on.
    fn ask(&self, id: u64, question: OverwriteQuestion) -> Option<oneshot::Receiver<Overwrite>> {
        self.change(|state, changed| {
            let number = state.questions + 1;
            let job = state.job(id)?;
            if job.state != JobState::Running || job.cancel.is_cancelled() {
                return None;
            }
            let (answer, reply) = oneshot::channel();
            job.question = Some(Question {
                view: QuestionView {
                    id: number,
                    name: question.name,
                    link_target: question.link_target,
                },
                answer,
            });
            changed.push(job.view());
            state.questions = number;
            Some(reply)
        })
    }
}

/// Opens the channel when none is alive and runs one job on it.
async fn perform(session: u64, work: Work, hooks: Hooks) -> Outcome {
    let cancel = hooks.cancel.clone();
    let ended = |ending| Outcome {
        ending,
        report: Report::default(),
    };
    let client = tokio::select! {
        biased;
        () = cancel.cancelled() => return ended(Ending::Cancelled),
        client = hooks.files.open_client(session) => match client {
            Ok(client) => client,
            Err(error) => return ended(Ending::Failed(error)),
        },
    };
    let engine = async {
        match work {
            Work::Download { sources, target } => {
                download(&client, &sources, &target, &hooks).await
            }
            Work::Upload { folder, sources } => upload(&client, &sources, &folder, &hooks).await,
            Work::Delete { targets } => delete(&client, &targets, &hooks).await,
        }
    };
    tokio::pin!(engine);
    tokio::select! {
        biased;
        outcome = &mut engine => outcome,
        () = client.closed() => {
            hooks.files.channel_closed(hooks.job);
            // never dropped: it removes its temporary files and says what it left
            engine.await
        }
    }
}

/// What the engine of one job is given.
struct Hooks {
    files: Arc<Files>,
    job: u64,
    cancel: Cancel,
}

impl JobHooks for Hooks {
    fn progress(&self, now: &Progress) {
        self.files.progress(self.job, now);
    }

    fn ask_overwrite(&self, question: OverwriteQuestion) -> impl Future<Output = Overwrite> + Send {
        let reply = self.files.ask(self.job, question);
        async move {
            match reply {
                // a question that was taken away is answered with the safe answer
                Some(reply) => reply.await.unwrap_or(Overwrite::Cancel),
                None => Overwrite::Cancel,
            }
        }
    }

    fn cancel(&self) -> &Cancel {
        &self.cancel
    }
}
