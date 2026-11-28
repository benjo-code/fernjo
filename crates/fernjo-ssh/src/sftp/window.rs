//! Requests of one file that are under way at once, answered in the order they were made.

use std::collections::VecDeque;
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::task::Poll;

type Work<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

enum State<'a, T> {
    Running(Work<'a, T>),
    Done(T),
}

/// A queue of futures that all run while the first one is waited for. Each carries a key `K`.
/// Dropping the window drops them.
pub(super) struct Window<'a, K, T> {
    slots: VecDeque<(K, State<'a, T>)>,
}

impl<'a, K: Copy, T> Window<'a, K, T> {
    pub(super) fn new() -> Self {
        Self {
            slots: VecDeque::new(),
        }
    }

    pub(super) fn len(&self) -> usize {
        self.slots.len()
    }

    pub(super) fn push_back(&mut self, key: K, work: impl Future<Output = T> + Send + 'a) {
        self.slots.push_back((key, State::Running(Box::pin(work))));
    }

    /// Puts `work` ahead of everything: its result comes next.
    pub(super) fn push_front(&mut self, key: K, work: impl Future<Output = T> + Send + 'a) {
        self.slots.push_front((key, State::Running(Box::pin(work))));
    }

    /// The result of the first future, with its key; `None` when the window is empty. Every future
    /// is polled, in order, so all of them start. Dropping this wait loses no result.
    pub(super) async fn next(&mut self) -> Option<(K, T)> {
        poll_fn(|cx| {
            for (_, state) in &mut self.slots {
                if let State::Running(work) = state
                    && let Poll::Ready(result) = work.as_mut().poll(cx)
                {
                    *state = State::Done(result);
                }
            }
            match self.slots.pop_front() {
                None => Poll::Ready(None),
                Some((key, State::Done(result))) => Poll::Ready(Some((key, result))),
                Some(running) => {
                    self.slots.push_front(running);
                    Poll::Pending
                }
            }
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::sync::oneshot;
    use tokio::time::timeout;

    use super::*;

    #[tokio::test]
    async fn all_run_at_once_and_answer_in_order() {
        let mut window: Window<u32, u32> = Window::new();
        let (first, first_done) = oneshot::channel();
        let (second_ran, second_started) = oneshot::channel();
        window.push_back(1, async { first_done.await.unwrap() });
        window.push_back(2, async {
            second_ran.send(()).unwrap();
            20
        });

        // The first is not done: nothing comes, but the second has run.
        let early = timeout(Duration::from_millis(20), window.next()).await;
        assert!(early.is_err());
        second_started.await.unwrap();

        window.push_front(0, async { 0 });
        assert_eq!(window.next().await, Some((0, 0)));
        first.send(10).unwrap();
        assert_eq!(window.next().await, Some((1, 10)));
        assert_eq!(window.len(), 1);
        assert_eq!(window.next().await, Some((2, 20)));
        assert_eq!(window.next().await, None);
    }
}
