//! Stands in for whoever runs a job.

use std::collections::VecDeque;
use std::future::Future;
use std::sync::{Mutex, MutexGuard, PoisonError};

use fernjo_ssh::sftp::{Cancel, JobHooks, Overwrite, OverwriteQuestion, Progress};

type Trigger = Box<dyn Fn(&Progress) + Send + Sync>;

/// Records progress and questions, and answers the questions from a queue; with an empty queue the
/// answer is [`Overwrite::Cancel`].
#[derive(Default)]
pub struct Hooks {
    cancel: Cancel,
    answers: Mutex<VecDeque<Overwrite>>,
    progress: Mutex<Vec<Progress>>,
    questions: Mutex<Vec<(String, bool)>>,
    on_progress: Option<Trigger>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Hooks {
    pub fn new() -> Self {
        Self::default()
    }

    /// The answers to the questions to come.
    pub fn answers(self, answers: impl IntoIterator<Item = Overwrite>) -> Self {
        lock(&self.answers).extend(answers);
        self
    }

    /// Runs on every progress report, so a test can act at a certain point of a job.
    pub fn on_progress(mut self, trigger: impl Fn(&Progress) + Send + Sync + 'static) -> Self {
        self.on_progress = Some(Box::new(trigger));
        self
    }

    /// Every progress report so far.
    pub fn progressed(&self) -> Vec<Progress> {
        lock(&self.progress).clone()
    }

    /// Every question so far: the name, and whether it is the target of a link.
    pub fn questions(&self) -> Vec<(String, bool)> {
        lock(&self.questions).clone()
    }
}

impl JobHooks for Hooks {
    fn progress(&self, now: &Progress) {
        lock(&self.progress).push(now.clone());
        if let Some(trigger) = &self.on_progress {
            trigger(now);
        }
    }

    fn ask_overwrite(&self, question: OverwriteQuestion) -> impl Future<Output = Overwrite> + Send {
        lock(&self.questions).push((question.name, question.link_target));
        let answer = lock(&self.answers).pop_front();
        std::future::ready(answer.unwrap_or(Overwrite::Cancel))
    }

    fn cancel(&self) -> &Cancel {
        &self.cancel
    }
}
