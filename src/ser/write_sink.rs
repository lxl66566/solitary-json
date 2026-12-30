//! Buffered `io::Write` sink for the streaming serde entry points.

use std::io;

use crate::{Error, Result, dom_ser::Sink};

/// Output bytes buffered before each `write_all` for [`super::to_writer`]. The last
/// written byte always stays in the buffer, which lets `pop_last_written` undo
/// the eagerly written `]` of a zero-length sequence hint.
const WRITE_CHUNK: usize = 1024;

/// Streaming [`io::Write`] sink for [`super::to_writer`] and [`super::to_writer_pretty`].
pub(super) struct WriteSink<W: io::Write> {
    inner: W,
    buf: [u8; WRITE_CHUNK],
    len: usize,
    error: Option<io::Error>,
}

impl<W: io::Write> WriteSink<W> {
    pub(super) fn new(inner: W) -> Self {
        Self {
            inner,
            buf: [0; WRITE_CHUNK],
            len: 0,
            error: None,
        }
    }

    fn flush(&mut self) {
        if self.len == 0 || self.error.is_some() {
            return;
        }
        if let Err(err) = self.inner.write_all(&self.buf[..self.len]) {
            self.error = Some(err);
            self.len = 0;
            return;
        }
        self.len = 0;
    }

    pub(super) fn finish(mut self) -> Result<()> {
        self.flush();
        match self.error.take() {
            Some(err) => Err(Error::custom(err.to_string())),
            None => Ok(()),
        }
    }
}

impl<W: io::Write> Sink for WriteSink<W> {
    fn push(&mut self, byte: u8) {
        if self.error.is_some() {
            return;
        }
        if self.len == self.buf.len() {
            self.flush();
            if self.error.is_some() {
                return;
            }
        }
        self.buf[self.len] = byte;
        self.len += 1;
    }

    fn extend(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            if self.error.is_some() {
                return;
            }
            if self.len == self.buf.len() {
                self.flush();
                continue;
            }
            let take = bytes.len().min(self.buf.len() - self.len);
            self.buf[self.len..self.len + take].copy_from_slice(&bytes[..take]);
            self.len += take;
            bytes = &bytes[take..];
        }
    }

    fn pop_last_written(&mut self) {
        if self.error.is_none() {
            debug_assert!(self.len > 0);
            self.len = self.len.saturating_sub(1);
        }
    }
}
