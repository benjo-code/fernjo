//! The stream under `russh-sftp`, which fernjo can sever at any moment.

use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::watch;

/// The switch that severs the stream under `russh-sftp`.
///
/// `russh-sftp` hands out no task handles, and its writing task does not look for the end of the
/// session while a write waits for the stream. Cutting fails both halves and wakes whoever waits on
/// them, so both tasks end and drop the stream, whatever the peer does.
#[derive(Default)]
pub(super) struct Cut {
    done: AtomicBool,
    reader: Mutex<Option<Waker>>,
    writer: Mutex<Option<Waker>>,
    /// Bytes of requests that were queued and have not been written to the stream.
    unsent: Mutex<usize>,
}

impl Cut {
    pub(super) fn cut(&self) {
        self.done.store(true, Ordering::SeqCst);
        for slot in [&self.reader, &self.writer] {
            let waker = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(waker) = waker {
                waker.wake();
            }
        }
    }

    pub(super) fn is_cut(&self) -> bool {
        self.done.load(Ordering::SeqCst)
    }

    /// Counts `bytes` that are about to be queued for the stream and answers how many wait to be
    /// written with them.
    pub(super) fn queued(&self, bytes: usize) -> usize {
        let mut unsent = self.unsent.lock().unwrap_or_else(PoisonError::into_inner);
        *unsent = unsent.saturating_add(bytes);
        *unsent
    }

    /// The stream took `bytes`. More than were counted may arrive (the count leaves out part of
    /// what a packet adds), so the number stops at zero.
    fn written(&self, bytes: usize) {
        let mut unsent = self.unsent.lock().unwrap_or_else(PoisonError::into_inner);
        *unsent = unsent.saturating_sub(bytes);
    }

    /// Fails once cut. The waker is stored before the check, so a later cut wakes it.
    fn check(&self, slot: &Mutex<Option<Waker>>, cx: &Context<'_>) -> io::Result<()> {
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(cx.waker().clone());
        if self.is_cut() {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the SFTP client was closed",
            ));
        }
        Ok(())
    }
}

/// The stream `russh-sftp` works on.
pub(super) struct Severable<S> {
    stream: S,
    cut: Arc<Cut>,
    /// Dropped after `stream` (field order): the receiver learns that the stream is gone.
    _gone: watch::Sender<()>,
}

impl<S> Severable<S> {
    /// `stream`, severed by `cut`. The receiver reports an error once the stream is dropped.
    pub(super) fn new(stream: S, cut: Arc<Cut>) -> (Self, watch::Receiver<()>) {
        let (gone_tx, gone) = watch::channel(());
        let severable = Self {
            stream,
            cut,
            _gone: gone_tx,
        };
        (severable, gone)
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Severable<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.cut.check(&self.cut.reader, cx)?;
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Severable<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.cut.check(&self.cut.writer, cx)?;
        let written = Pin::new(&mut self.stream).poll_write(cx, buf);
        if let Poll::Ready(Ok(bytes)) = written {
            self.cut.written(bytes);
        }
        written
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.cut.check(&self.cut.writer, cx)?;
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.cut.check(&self.cut.writer, cx)?;
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
