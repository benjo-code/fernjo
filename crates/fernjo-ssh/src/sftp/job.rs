//! What every job (delete, download, upload) shares: how it is watched and cancelled, and what it
//! leaves behind.

use std::future::Future;
use std::sync::Arc;

use tokio::sync::watch;

use super::{SftpError, display_name};

/// Most report lines one job keeps; the others are only counted.
pub const MAX_REPORT_LINES: usize = 100;
/// Characters of a name or path in a report line that are shown at each end of it.
const SHOWN_PART: usize = 120;

/// The switch that cancels a job. Clones share it.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<watch::Sender<bool>>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.send_replace(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }

    /// Resolves once cancelled.
    pub async fn cancelled(&self) {
        // Cannot fail: `self` holds the sender.
        let _ = self.0.subscribe().wait_for(|cancelled| *cancelled).await;
    }

    /// Waits for `work`, unless the job is cancelled first; a job that is cancelled already does
    /// not start it. Every wait of a walk or a job goes through here.
    pub(super) async fn stop<T>(
        &self,
        work: impl Future<Output = Result<T, SftpError>>,
    ) -> Result<T, SftpError> {
        tokio::select! {
            biased;
            () = self.cancelled() => Err(SftpError::Cancelled),
            result = work => result,
        }
    }
}

/// How far a job is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// The name being worked on, fit to be shown.
    pub current: String,
}

/// A file is where one of the job's is to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverwriteQuestion {
    /// The name, fit to be shown.
    pub name: String,
    /// The file to replace is the one a link of this name points to.
    pub link_target: bool,
}

/// The answer to an [`OverwriteQuestion`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overwrite {
    Replace,
    Skip,
    ReplaceAll,
    SkipAll,
    /// Ends the job.
    Cancel,
}

/// Whoever runs a job: told how far it is, asked what to overwrite, and able to cancel it.
pub trait JobHooks: Send + Sync {
    /// Called often; whoever shows it throttles. While a job still reads what it has to do, only
    /// [`Progress::current`] is set.
    fn progress(&self, now: &Progress);

    /// The job waits for the answer, or until it is cancelled.
    fn ask_overwrite(&self, question: OverwriteQuestion) -> impl Future<Output = Overwrite> + Send;

    fn cancel(&self) -> &Cancel;
}

/// What a job has to say about items it did not handle, or not as asked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// At most [`MAX_REPORT_LINES`], each one fit to be shown.
    pub lines: Vec<String>,
    /// Lines that were not kept.
    pub more: u64,
}

impl Report {
    pub fn push(&mut self, line: String) {
        if self.lines.len() < MAX_REPORT_LINES {
            self.lines.push(line);
        } else {
            self.more = self.more.saturating_add(1);
        }
    }
}

/// How a job ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// The job went through; the report names the items that failed.
    Done,
    Cancelled,
    /// The job stopped: the channel is gone, or it was refused as a whole.
    Failed(SftpError),
}

/// What a job leaves behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub ending: Ending,
    pub report: Report,
}

impl Outcome {
    pub(super) fn new(result: Result<(), SftpError>, report: Report) -> Self {
        let ending = match result {
            Ok(()) => Ending::Done,
            Err(SftpError::Cancelled) => Ending::Cancelled,
            Err(error) => Ending::Failed(error),
        };
        Self { ending, report }
    }
}

/// The answers that hold for the rest of a job.
#[derive(Debug, Default)]
pub(super) struct Overwrites {
    /// Whether to replace, once "Replace all" or "Skip all" was answered.
    all: Option<bool>,
}

impl Overwrites {
    /// Whether the file `question` is about is to be replaced. Asks unless an earlier answer holds
    /// for all. The answer "cancel" is [`SftpError::Cancelled`], as is a cancel of the job while
    /// the question is open.
    pub(super) async fn replace<H: JobHooks>(
        &mut self,
        hooks: &H,
        question: OverwriteQuestion,
    ) -> Result<bool, SftpError> {
        if let Some(all) = self.all {
            return Ok(all);
        }
        let answer = hooks
            .cancel()
            .stop(async { Ok(hooks.ask_overwrite(question).await) })
            .await?;
        match answer {
            Overwrite::Replace => Ok(true),
            Overwrite::Skip => Ok(false),
            Overwrite::ReplaceAll => Ok(*self.all.insert(true)),
            Overwrite::SkipAll => Ok(*self.all.insert(false)),
            Overwrite::Cancel => Err(SftpError::Cancelled),
        }
    }
}

/// A name or path for a report line: fit to be shown, and cut in the middle when it is long, as the
/// server decides its length.
pub(super) fn shown(bytes: &[u8]) -> String {
    let text = display_name(bytes);
    let count = text.chars().count();
    if count <= 2 * SHOWN_PART {
        return text;
    }
    let head: String = text.chars().take(SHOWN_PART).collect();
    let tail: String = text.chars().skip(count - SHOWN_PART).collect();
    format!("{head}...{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_keeps_100_lines_and_counts_the_rest() {
        let mut report = Report::default();
        for n in 0..150 {
            report.push(format!("line {n}"));
        }
        assert_eq!(report.lines.len(), 100);
        assert_eq!(report.lines[0], "line 0");
        assert_eq!(report.lines[99], "line 99");
        assert_eq!(report.more, 50);
    }

    #[test]
    fn long_names_are_cut_in_the_middle() {
        assert_eq!(shown(&[b'a'; 240]), "a".repeat(240));
        let long = [vec![b'a'; 200], vec![b'b'; 200]].concat();
        let expected = format!("{}...{}", "a".repeat(120), "b".repeat(120));
        assert_eq!(shown(&long), expected);
        assert_eq!(shown(b"a\nb"), "a\u{fffd}b");
    }

    #[tokio::test]
    async fn cancel_is_shared_and_stays() {
        let cancel = Cancel::default();
        let clone = cancel.clone();
        assert!(!cancel.is_cancelled());
        assert_eq!(cancel.stop(async { Ok(1) }).await, Ok(1));
        let waiting = tokio::spawn(async move { clone.cancelled().await });

        cancel.cancel();

        waiting.await.unwrap();
        assert!(cancel.is_cancelled());
        cancel.cancelled().await;
        assert_eq!(
            cancel.stop(async { Ok(1) }).await,
            Err(SftpError::Cancelled)
        );
    }
}
