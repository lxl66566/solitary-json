//! Two-stage parser: SIMD structural indexing followed by semantic parsing.

pub(crate) mod number;
pub(crate) mod scan;
pub(crate) mod simd;
pub(crate) mod stage1;
pub(crate) mod stage2;

use std::cell::RefCell;

use crate::{Error, ErrorKind, Result, parser::stage1::Span, value::Value};

/// Cap on the stage-1 index pre-allocation, in elements (256 MiB of `u32`).
/// The `len / 8` estimate only has to spare the early reallocation chain on
/// ordinary documents; inputs dense enough to outgrow it (or sparse enough
/// to need a fraction) are served by normal vec growth, while an uncapped
/// estimate would reserve 2 GiB for a 4 GiB input.
const INITIAL_INDEX_MAX_ELEMS: usize = 64 << 20;

/// Cold located-error construction shared by the parser modules so each site
/// does not inline its own copy of the line/column scan.
#[cold]
#[inline(never)]
pub(crate) fn error_at(kind: ErrorKind, bytes: &[u8], offset: usize) -> Error {
    Error::at(kind, bytes, offset)
}

/// Initial capacity for a stage-1 index over an input of `len` bytes: one
/// entry per ~8 input bytes covers typical documents up front (twitter
/// needs ~1/11, canada ~1/6), bounded by [`INITIAL_INDEX_MAX_ELEMS`].
#[must_use]
fn initial_index_capacity(len: usize) -> usize {
    (len / 8).min(INITIAL_INDEX_MAX_ELEMS)
}

/// Build a DOM [`Value`] from strict JSON bytes.
///
/// # Contract
///
/// `bytes` must be valid UTF-8. All callers guarantee it: `from_str` passes a
/// `&str` and `from_slice` validates before delegating. Stage 2 relies on the
/// contract — string slices are converted without re-validating
/// (`scan::str_slice`), and `scan::Unescape` copies raw prefixes exactly — so
/// feeding invalid UTF-8 here is undefined behavior for string content, not
/// an `Error::InvalidUtf8`. Debug builds assert the contract at every slice.
pub(crate) fn parse(bytes: &[u8]) -> Result<Value<'_>> {
    let mut bufs = Stage1Buffers::take(bytes.len());
    simd::build_index(
        bytes,
        &mut bufs.index,
        &mut bufs.spans,
        &mut bufs.dirty_spans,
    )?;
    let mut spans = stage2::StringSpans {
        clean: &bufs.spans,
        dirty: &bufs.dirty_spans,
    };
    stage2::build(bytes, &bufs.index, &mut spans)
}

/// Reusable stage-1 scratch in one TLS cell: allocating fresh index and span
/// blocks per parse cycles multi-hundred-KiB allocations through the
/// allocator on twitter-scale documents, and a single cell keeps the
/// take/return path to one TLS lookup.
struct Stage1Pool {
    index: Vec<u32>,
    spans: Vec<Span>,
    dirty_spans: Vec<Span>,
}

thread_local! {
    static STAGE1_POOL: RefCell<Stage1Pool> = const {
        RefCell::new(Stage1Pool {
            index: Vec::new(),
            spans: Vec::new(),
            dirty_spans: Vec::new(),
        })
    };
}

/// Stage-1 output buffers borrowed from the thread-local pools, returned on
/// drop. A parse nested while a pool is borrowed simply takes fresh buffers.
pub(crate) struct Stage1Buffers {
    pub(crate) index: Vec<u32>,
    /// Clean-string spans; capacity comes only from reuse, never from a
    /// per-parse estimate (a string contributes at most one span but at
    /// least one index entry, so the index estimate bounds the waste).
    pub(crate) spans: Vec<Span>,
    /// Dirty-string spans; see [`Self::spans`].
    pub(crate) dirty_spans: Vec<Span>,
}

impl Stage1Buffers {
    /// Cleared buffers for an input of `len` bytes, reserving the standard
    /// initial index capacity.
    pub(crate) fn take(len: usize) -> Self {
        let hint = initial_index_capacity(len);
        let (mut index, mut spans, mut dirty_spans) = STAGE1_POOL.with(|p| {
            let mut p = p.borrow_mut();
            (
                core::mem::take(&mut p.index),
                core::mem::take(&mut p.spans),
                core::mem::take(&mut p.dirty_spans),
            )
        });
        index.clear();
        index.reserve(hint);
        spans.clear();
        dirty_spans.clear();
        Self {
            index,
            spans,
            dirty_spans,
        }
    }
}

/// Largest scratch buffer kept between parses, in elements (8 MiB of u32):
/// one huge document must not pin memory for every later parse on the
/// thread. Index elements are 4 bytes and span elements are 8 bytes, so the
/// span cap halves to keep the same byte bound.
const POOL_MAX_ELEMS: usize = 2 << 20;

impl Drop for Stage1Buffers {
    fn drop(&mut self) {
        STAGE1_POOL.with(|p| {
            let mut p = p.borrow_mut();
            if self.index.capacity() <= POOL_MAX_ELEMS && p.index.capacity() < self.index.capacity()
            {
                p.index = core::mem::take(&mut self.index);
            }
            if self.spans.capacity() <= POOL_MAX_ELEMS / 2
                && p.spans.capacity() < self.spans.capacity()
            {
                p.spans = core::mem::take(&mut self.spans);
            }
            if self.dirty_spans.capacity() <= POOL_MAX_ELEMS / 2
                && p.dirty_spans.capacity() < self.dirty_spans.capacity()
            {
                p.dirty_spans = core::mem::take(&mut self.dirty_spans);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{
        POOL_MAX_ELEMS, Stage1Buffers, parse,
        stage1::{Span, build_index},
    };
    use crate::Value;

    #[test]
    fn pooled_buffers_reuse_across_parses() {
        let big = format!(
            "[{}]",
            (0..2000)
                .map(|i| format!("{{\"n{i}\": {i}, \"s\": \"v{i}\"}}"))
                .collect::<Vec<_>>()
                .join(",")
        );
        let v = parse(big.as_bytes()).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 2000);
        assert_eq!(
            parse(b"[1, 2]").unwrap(),
            Value::Array(vec![Value::U64(1), Value::U64(2)])
        );
        // Error paths return the buffers too (Drop runs on `?`).
        assert!(parse(b"{").is_err());
        let v = parse(b"{ \"a\": 1, \"b\": \"x\" }").unwrap();
        let m = v.as_object().unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(m.get_index(1).unwrap().1.as_str(), Some("x"));
        // Direct scalar index build still works after pooled parses.
        let mut index = Vec::new();
        let mut spans = Vec::new();
        let mut dirty_spans = Vec::new();
        build_index(br#"{"a":1}"#, &mut index, &mut spans, &mut dirty_spans).unwrap();
        assert_eq!(index.first(), Some(&0));
        assert_eq!(spans.len(), 1);
    }

    #[test]
    fn pool_nested_take_returns_and_keeps_largest() {
        let mut outer = Stage1Buffers::take(0);
        outer.index.reserve_exact(64);
        outer.spans.reserve_exact(8);
        outer.dirty_spans.reserve_exact(8);
        {
            // While outer buffers are live the pool is empty, so a nested
            // take gets fresh vectors.
            let mut inner = Stage1Buffers::take(0);
            assert_eq!(inner.index.len(), 0);
            assert_eq!(inner.spans.len(), 0);
            assert_eq!(inner.dirty_spans.len(), 0);
            inner.index.extend_from_slice(&[1, 2]);
            inner.spans.push(Span { open: 2, close: 3 });
            inner.dirty_spans.push(Span { open: 4, close: 5 });
        }
        let reused = Stage1Buffers::take(0);
        assert_eq!(reused.index.len(), 0);
        assert_eq!(reused.spans.len(), 0);
        assert_eq!(reused.dirty_spans.len(), 0);
        assert!(reused.index.capacity() >= 2);
        assert!(reused.spans.capacity() >= 1);
        assert!(reused.dirty_spans.capacity() >= 1);
        drop(reused);
        drop(outer);
        // Outer's larger buffers replace the smaller pooled ones.
        let after = Stage1Buffers::take(0);
        assert_eq!(after.index.len(), 0);
        assert_eq!(after.spans.len(), 0);
        assert_eq!(after.dirty_spans.len(), 0);
        assert!(after.index.capacity() >= 64);
        assert!(after.spans.capacity() >= 8);
        assert!(after.dirty_spans.capacity() >= 8);
    }

    #[test]
    fn pool_returns_buffers_after_unwind() {
        let result = std::panic::catch_unwind(|| {
            let mut bufs = Stage1Buffers::take(0);
            bufs.index.reserve_exact(32);
            bufs.spans.reserve_exact(4);
            bufs.dirty_spans.reserve_exact(4);
            panic!("intentional unwind");
        });
        assert!(result.is_err());
        let after = Stage1Buffers::take(0);
        assert_eq!(after.index.len(), 0);
        assert_eq!(after.spans.len(), 0);
        assert_eq!(after.dirty_spans.len(), 0);
        assert!(after.index.capacity() >= 32);
        assert!(after.spans.capacity() >= 4);
        assert!(after.dirty_spans.capacity() >= 4);
    }

    #[test]
    fn pool_drops_oversized_buffers() {
        // Hold any previously pooled buffers so the checks observe an empty
        // pool.
        let _held = Stage1Buffers::take(0);
        {
            let oversized = Stage1Buffers {
                index: Vec::with_capacity(POOL_MAX_ELEMS + 1),
                spans: Vec::with_capacity(POOL_MAX_ELEMS / 2 + 1),
                dirty_spans: Vec::with_capacity(POOL_MAX_ELEMS / 2 + 1),
            };
            drop(oversized);
        }
        let empty = Stage1Buffers::take(0);
        assert_eq!(empty.index.capacity(), 0);
        assert_eq!(empty.spans.capacity(), 0);
        assert_eq!(empty.dirty_spans.capacity(), 0);
        drop(empty);

        let at_cap = Stage1Buffers {
            index: Vec::with_capacity(POOL_MAX_ELEMS),
            spans: Vec::with_capacity(POOL_MAX_ELEMS / 2),
            dirty_spans: Vec::with_capacity(POOL_MAX_ELEMS / 2),
        };
        drop(at_cap);
        let kept = Stage1Buffers::take(0);
        assert!(kept.index.capacity() >= POOL_MAX_ELEMS);
        assert!(kept.spans.capacity() >= POOL_MAX_ELEMS / 2);
        assert!(kept.dirty_spans.capacity() >= POOL_MAX_ELEMS / 2);
    }

    #[test]
    fn dirty_span_pool_returns_and_clears() {
        let big = format!("[{}]", vec![r#""a\nb""#; 1000].join(","));
        let v = parse(big.as_bytes()).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 1000);
        assert_eq!(v[0].as_str(), Some("a\nb"));
        let bufs = Stage1Buffers::take(0);
        assert_eq!(bufs.index.len(), 0);
        assert_eq!(bufs.spans.len(), 0);
        assert_eq!(bufs.dirty_spans.len(), 0);
        assert!(bufs.dirty_spans.capacity() >= 1000);
        drop(bufs);
        // Reusing the pooled dirty span buffer must not leak stale entries
        // into a later document's span cursors.
        let v = parse(br#"["clean","dirty\n"]"#).unwrap();
        assert_eq!(v[0].as_str(), Some("clean"));
        assert_eq!(v[1].as_str(), Some("dirty\n"));
    }
}
