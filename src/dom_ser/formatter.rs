//! Chunked `fmt::Formatter` sink for the `Display` impl.

use super::{sink::Sink, writer::Writer};
use crate::value::Value;

/// Chunk size the streaming sink hands to the formatter: 1 KiB keeps the
/// sink's stack frame around a kilobyte (the walk it serves is iterative)
/// while quartering the formatter-call rate of a 256-byte buffer.
const STREAM_CHUNK: usize = 1024;

/// Streaming sink for the `Display` impl: forwards serializer output to a
/// formatter in fixed-size chunks instead of materializing the whole
/// document. Chunks may split a multi-byte sequence; `flush` hands only
/// complete sequences to `write_str`, keeping an incomplete tail buffered,
/// so every `&str` passed to the formatter is valid without assuming chunk
/// boundaries land between code points.
struct FormatterSink<'f, 'a> {
    f: &'f mut core::fmt::Formatter<'a>,
    buf: [u8; STREAM_CHUNK],
    len: usize,
    failed: bool,
}

impl Sink for FormatterSink<'_, '_> {
    fn push(&mut self, byte: u8) {
        // After a failed `flush` the buffer stays full (`len == buf.len()`);
        // writing on would index out of bounds. Drop the bytes instead:
        // `finish` reports the failure once the walk completes.
        if self.failed {
            return;
        }
        if self.len == self.buf.len() {
            self.flush();
            if self.failed {
                return;
            }
        }
        self.buf[self.len] = byte;
        self.len += 1;
    }

    fn extend(&mut self, mut bytes: &[u8]) {
        // Same as `push`: once failed, `buf.len() - len == 0` would make
        // every iteration copy zero bytes and loop forever.
        if self.failed {
            return;
        }
        while !bytes.is_empty() {
            let take = core::cmp::min(bytes.len(), self.buf.len() - self.len);
            self.buf[self.len..self.len + take].copy_from_slice(&bytes[..take]);
            self.len += take;
            bytes = &bytes[take..];
            if self.len == self.buf.len() {
                self.flush();
                if self.failed {
                    return;
                }
            }
        }
    }

    #[cfg(feature = "serde")]
    fn pop_last_written(&mut self) {
        // `push` and `extend` leave the final written byte in the buffer.
        self.len = self.len.saturating_sub(1);
    }
}

impl<'f, 'a> FormatterSink<'f, 'a> {
    fn new(f: &'f mut core::fmt::Formatter<'a>) -> Self {
        Self {
            f,
            buf: [0; STREAM_CHUNK],
            len: 0,
            failed: false,
        }
    }

    /// Write the longest complete-UTF-8 prefix of the buffer; an incomplete
    /// trailing sequence stays buffered for the next chunk.
    fn flush(&mut self) {
        if self.failed {
            return;
        }
        let complete: &str = match core::str::from_utf8(&self.buf[..self.len]) {
            Ok(s) => s,
            Err(e) => match core::str::from_utf8(&self.buf[..e.valid_up_to()]) {
                // The buffer starts at a code-point boundary of a stream that
                // is valid UTF-8 overall (see `write_bytes_with`), so the only
                // possible error is a sequence cut at the buffer end; its
                // bytes stay buffered for the next chunk.
                Ok(prefix) if e.error_len().is_none() => prefix,
                // Unreachable for this writer; fail the stream rather than
                // emit invalid text.
                _ => {
                    self.failed = true;
                    return;
                },
            },
        };
        if self.f.write_str(complete).is_err() {
            self.failed = true;
            return;
        }
        let written = complete.len();
        self.buf.copy_within(written..self.len, 0);
        self.len -= written;
    }

    /// Flush the final chunk; with the stream complete, the buffer drains
    /// entirely.
    fn finish(mut self) -> core::fmt::Result {
        self.flush();
        if self.failed || self.len != 0 {
            Err(core::fmt::Error)
        } else {
            Ok(())
        }
    }
}

/// Serialize `value` into `f` chunk by chunk (the `Display` path): compact
/// layout, or pretty under the alternate flag (`{:#}`), byte-identical to
/// [`super::to_string`] / [`super::to_string_pretty`]. The output is valid
/// UTF-8 by construction (see [`super::write_bytes_with`]).
fn write_streaming_with<const PRETTY: bool>(value: &Value<'_>, sink: &mut FormatterSink) {
    let mut writer = Writer::<_, PRETTY>::new(sink);
    writer.write_value(value);
}

pub(super) fn write_streaming(
    value: &Value<'_>,
    f: &mut core::fmt::Formatter<'_>,
) -> core::fmt::Result {
    // Read before the sink borrows the formatter.
    let pretty = f.alternate();
    let mut sink = FormatterSink::new(f);
    if pretty {
        write_streaming_with::<true>(value, &mut sink);
    } else {
        write_streaming_with::<false>(value, &mut sink);
    }
    sink.finish()
}
