//! Narrow-lane stage-1 block scan.

use fearless_simd::Simd;

use super::{
    bits::{
        BATCH_MIN_QUOTES, INDEX_RESERVE_BLOCKS, prefix_xor, prefix_xor_clmul, push_bit_offsets,
    },
    classify::{classifier, classify_with, string_masks},
    strings::skip_string_simd,
};
use crate::{
    Error, Result,
    parser::stage1::{Span, scan_scalar},
};

/// Narrow-lane block scan for the non-AVX-512 SIMD levels: `dispatch!`
/// monomorphizes this for each ISA inside a feature-enabled closure, so the
/// whole body (and everything it calls) must fold in through
/// `#[inline(always)]`.
#[allow(clippy::cast_possible_truncation)] // guarded by check_input_len
#[inline(always)]
pub(super) fn scan_narrow<S: Simd>(
    simd: S,
    bytes: &[u8],
    index: &mut Vec<u32>,
    spans: &mut Vec<Span>,
    dirty_spans: &mut Vec<Span>,
) -> Result<()> {
    debug_assert!(u32::try_from(bytes.len()).is_ok());
    let len = bytes.len();
    let mut pos = 0usize;
    // Carry bit when the previous byte outside strings was a token byte, so
    // the byte at `pos` continues a token run instead of starting one.
    let mut in_token = 0_u64;
    let classifier = classifier(simd);
    // Prefer the carry-less multiply on CPUs that have AVX and PCLMULQDQ;
    // the scalar chain covers earlier x86 levels and other architectures.
    #[cfg(target_arch = "x86_64")]
    let pclmul = std::arch::is_x86_feature_detected!("avx")
        && std::arch::is_x86_feature_detected!("pclmulqdq");
    #[cfg(not(target_arch = "x86_64"))]
    let pclmul = false;
    while pos + 64 <= len {
        let blocks = ((len - pos) / 64).min(INDEX_RESERVE_BLOCKS);
        let limit = pos + blocks * 64;
        index.reserve(blocks * 64);
        'blocks: while pos + 64 <= limit {
            let (first, tok, special) = classify_with(&classifier, bytes, pos);
            let block_end = pos + 64;
            // Push bits: structural bytes and token-run starts. A start is a tok
            // bit whose predecessor is not a token byte; adjacency in the mask
            // already encodes whitespace gaps, and a run continuing from the
            // previous block suppresses bit 0.
            let mut emit = special | (tok & !(tok << 1) & !in_token);
            let non_rare = first | special | tok;
            if non_rare == u64::MAX {
                // No decision bytes in the whole block: push the batch and carry
                // the token state from the last byte, skipping the walk below.
                in_token = tok >> 63;
                if emit != 0 {
                    push_bit_offsets(index, pos, emit);
                }
                pos = block_end;
                continue;
            }
            let mut rare = !non_rare;
            // A dense block pays for the backslash/control and quote masks once;
            // the batch path handles blocks whose decision bytes are clean quotes
            // or non-ASCII content inside clean strings, and the walk falls back
            // for escapes, raw controls and illegal bytes.
            let rare_count = rare.count_ones() as usize;
            let (dirty, quotes) = if rare_count >= BATCH_MIN_QUOTES as usize {
                string_masks::<_, true>(&classifier, bytes, pos)
            } else if rare_count == 2 {
                (string_masks::<_, false>(&classifier, bytes, pos).0, 0)
            } else {
                (0, 0)
            };
            if rare_count == 2 {
                // One string in the block: find its two quotes directly. Any
                // illegal, dirty or crossed string falls through to the walk.
                let open_bit = rare.trailing_zeros() as usize;
                let open_mask = 1_u64 << open_bit;
                let close_mask = rare ^ open_mask;
                let p = pos + open_mask.trailing_zeros() as usize;
                let q = pos + close_mask.trailing_zeros() as usize;
                // SAFETY: both offsets lie inside the block.
                let (bp, bq) = unsafe { (*bytes.get_unchecked(p), *bytes.get_unchecked(q)) };
                let inside = close_mask - open_mask;
                if bp == b'"' && bq == b'"' && dirty & inside == 0 {
                    let out = (emit & !inside) | open_mask;
                    push_bit_offsets(index, pos, out);
                    spans.push(Span {
                        open: p as u32,
                        close: q as u32,
                    });
                    in_token = tok >> 63;
                    pos = block_end;
                    continue;
                }
            }
            if rare_count >= BATCH_MIN_QUOTES as usize {
                let parity = if pclmul {
                    // SAFETY: the feature check above proved AVX and
                    // PCLMULQDQ.
                    unsafe { prefix_xor_clmul(quotes) }
                } else {
                    prefix_xor(quotes)
                };
                let inside = parity & !quotes;
                if (rare & !quotes & !parity) == 0 && (dirty & inside) == 0 {
                    // Every string in the block is clean and closed inside it,
                    // except possibly one opener trailing past block end. The
                    // prefix parity marks the in-string byte range, so all
                    // structural/token starts inside strings drop out at once and
                    // clean spans pair consecutive quotes. Non-quote decision
                    // bytes inside strings (non-ASCII content) are suppressed by
                    // the same range.
                    let opens = quotes & parity;
                    let closers = quotes & !parity;
                    emit = (emit & !inside) | opens;
                    if emit != 0 {
                        push_bit_offsets(index, pos, emit);
                    }
                    let count = closers.count_ones() as usize;
                    spans.reserve(count);
                    let sp_ptr = spans.as_mut_ptr();
                    let mut sp_len = spans.len();
                    let mut o = opens;
                    let mut c = closers;
                    while c != 0 {
                        let open = pos + o.trailing_zeros() as usize;
                        let close = pos + c.trailing_zeros() as usize;
                        // SAFETY: the reserve above covers every closer.
                        unsafe {
                            sp_ptr.add(sp_len).write(Span {
                                open: open as u32,
                                close: close as u32,
                            });
                        }
                        sp_len += 1;
                        o &= o - 1;
                        c &= c - 1;
                    }
                    // SAFETY: every written slot below `sp_len` is a valid Span.
                    unsafe { spans.set_len(sp_len) };
                    if parity >> 63 != 0 {
                        // The remaining opener starts a string that closes past
                        // the block; the vector skip locates its end and records
                        // whether its whole content is clean.
                        let p = pos + o.trailing_zeros() as usize;
                        let (jump, clean) = skip_string_simd(simd, bytes, p)?;
                        let span = Span {
                            open: p as u32,
                            close: (jump - 1) as u32,
                        };
                        if clean {
                            spans.push(span);
                        } else {
                            dirty_spans.push(span);
                        }
                        in_token = 0;
                        pos = jump;
                        continue 'blocks;
                    }
                    in_token = tok >> 63;
                    pos = block_end;
                    continue;
                }
            }
            // The batch reserve covers every entry emitted in this block: each
            // emitted byte contributes at most one index entry, and each string
            // closes at most one span pair. The burst writes below never
            // reallocate. String openers write through a raw cursor so the hot
            // per-string path pays no capacity check; `push_bit_offsets` commits
            // the cursor first because it updates the vector length itself.
            let mut index_len = index.len();
            let index_ptr = index.as_mut_ptr();
            while rare != 0 {
                let cut = rare.trailing_zeros() as usize;
                // Bulk-push every structural and token start before the next
                // decision byte: a tight tzcnt loop with no byte loads and no
                // per-byte dispatch.
                if cut != 0 {
                    let low = u64::MAX >> (64 - cut);
                    let fast = emit & low;
                    emit &= !low;
                    if fast != 0 {
                        // SAFETY: `index_len <= index.len()` and the reserve above
                        // keeps 64 entries ahead of it; entries in between were
                        // written through `index_ptr`.
                        unsafe { index.set_len(index_len) };
                        push_bit_offsets(index, pos, fast);
                        index_len = index.len();
                    }
                }
                let p = pos + cut; // in bounds: p < block_end <= len
                // SAFETY: `p < block_end <= bytes.len()`.
                let b = unsafe { *bytes.get_unchecked(p) };
                if b != b'"' {
                    // ASCII reaching the decision walk is never a token,
                    // structural, quote or whitespace byte: it is illegal.
                    unsafe { index.set_len(index_len) };
                    return Err(Error::syntax("unexpected character", bytes, p));
                }
                // SAFETY: the block reserve covers this opener.
                unsafe { index_ptr.add(index_len).write(p as u32) };
                index_len += 1;
                in_token = 0;
                // Fast path: a clean string that closes inside this block. The
                // next rare byte must be the closing quote and the bytes before
                // it must carry no backslash or raw control. Anything else
                // (escapes, controls, UTF-8/DEL, block crossing) falls back to
                // the general vector skip.
                let after = rare & (rare - 1);
                if after != 0 {
                    let qcut = after.trailing_zeros() as usize;
                    let q = pos + qcut;
                    // SAFETY: `q < block_end <= bytes.len()`.
                    if dirty & ((1_u64 << qcut) - 1) & (u64::MAX << (cut + 1)) == 0
                        && unsafe { *bytes.get_unchecked(q) } == b'"'
                    {
                        spans.push(Span {
                            open: p as u32,
                            close: q as u32,
                        });
                        // Bits strictly above the closing quote; shifting in two
                        // steps stays defined when `qcut == 63`.
                        let keep = (u64::MAX << qcut) << 1;
                        rare &= keep;
                        emit &= keep;
                        continue;
                    }
                }
                let (jump, clean) = match skip_string_simd(simd, bytes, p) {
                    Ok(result) => result,
                    Err(err) => {
                        unsafe { index.set_len(index_len) };
                        return Err(err);
                    },
                };
                let span = Span {
                    open: p as u32,
                    close: (jump - 1) as u32,
                };
                if clean {
                    spans.push(span);
                } else {
                    dirty_spans.push(span);
                }
                if jump >= block_end {
                    // A string consumed past the block end: resume scanning at
                    // `jump` (loads are unaligned).
                    unsafe { index.set_len(index_len) };
                    pos = jump;
                    continue 'blocks;
                }
                // Consume this quote and the string bytes it swallowed.
                let keep = !((1_u64 << (jump - pos)) - 1);
                rare &= keep;
                emit &= keep;
            }
            // What remains are pushes and token continuations at the tail after
            // the last string. The block tail carries a token state iff its last
            // byte is a token byte (a whitespace tail leaves tok bit 63 clear,
            // which is the same answer).
            // SAFETY: `index_len <= index.len()` and the reserve above keeps 64
            // entries ahead of it; entries in between were written through
            // `index_ptr`.
            unsafe { index.set_len(index_len) };
            if emit != 0 {
                push_bit_offsets(index, pos, emit);
            }
            in_token = tok >> 63;
            pos = block_end;
        }
    }
    // Finish the partial trailing block scalar, carrying the token-run state.
    scan_scalar(bytes, pos, in_token != 0, index, spans, dirty_spans)
}
