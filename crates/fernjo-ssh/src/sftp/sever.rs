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
    unsent: Mutex<Unsent>,
}

/// The requests that were queued for the stream and have not fully left, counted by the packets
/// that go out: each starts with the length of the rest in four bytes.
#[derive(Default)]
struct Unsent {
    requests: usize,
    /// The length of the packet under way, as far as it has gone out.
    head: [u8; 4],
    head_len: usize,
    /// Bytes of that packet still to go.
    body: usize,
}

impl Unsent {
    fn written(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            if self.head_len < self.head.len() {
                let take = (self.head.len() - self.head_len).min(bytes.len());
                self.head[self.head_len..self.head_len + take].copy_from_slice(&bytes[..take]);
                self.head_len += take;
                bytes = &bytes[take..];
                if self.head_len < self.head.len() {
                    return;
                }
                self.body = u32::from_be_bytes(self.head) as usize;
            }
            let take = self.body.min(bytes.len());
            self.body -= take;
            bytes = &bytes[take..];
            if self.body == 0 {
                self.head_len = 0;
                self.requests = self.requests.saturating_sub(1);
            }
        }
    }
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

    /// Counts a request that is about to be queued for the stream and answers how many have not
    /// fully left with it.
    pub(super) fn queued(&self) -> usize {
        let mut unsent = self.unsent.lock().unwrap_or_else(PoisonError::into_inner);
        unsent.requests += 1;
        unsent.requests
    }

    /// The stream took `bytes`.
    fn written(&self, bytes: &[u8]) {
        self.unsent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .written(bytes);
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
        if let Poll::Ready(Ok(taken)) = written {
            self.cut.written(&buf[..taken]);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(body: &[u8]) -> Vec<u8> {
        let len = u32::try_from(body.len()).unwrap();
        [&len.to_be_bytes()[..], body].concat()
    }

    #[test]
    fn only_a_packet_that_left_whole_counts_as_sent() {
        let packets = [packet(b"a"), packet(b""), packet(&[7; 300])].concat();
        // in one piece, byte by byte, and cut inside the lengths
        for piece in [packets.len(), 1, 3, 7] {
            let cut = Cut::default();
            for _ in 0..3 {
                cut.queued();
            }
            let (most, last) = packets.split_at(packets.len() - 1);
            for bytes in most.chunks(piece) {
                cut.written(bytes);
            }
            // two have left, so the new request is the second one unsent
            assert_eq!(cut.queued(), 2, "pieces of {piece}");
            cut.written(last);
            assert_eq!(cut.queued(), 2, "pieces of {piece}");
        }
    }
}
