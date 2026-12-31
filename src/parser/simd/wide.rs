//! 64-byte AVX-512 stage-1 block scan.

use fearless_simd::Simd;

use super::{
    bits::{
        BATCH_MIN_QUOTES, INDEX_RESERVE_BLOCKS, block_escaped_mask, push_bit_offsets, quote_parity,
        write_bit_offsets_compress,
    },
    classify::{backslash_mask, classifier, classify_avx512_block, string_masks},
    strings::skip_string_simd,
};
use crate::{
    Error, Result,
    parser::stage1::{Span, scan_scalar},
};

/// AVX-512 block scan: 64-byte blocks with the clean and escape-aware dirty
/// batch fast paths in a hot inner loop and the general walk outside it.
/// `dispatch!` monomorphizes this inside a feature-enabled closure.
#[allow(clippy::cast_possible_truncation)] // guarded by check_input_len
#[allow(clippy::too_many_lines)]
#[inline(always)]
pub(super) fn scan_wide<S: Simd>(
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
    while pos + 64 <= len {
        let blocks = ((len - pos) / 64).min(INDEX_RESERVE_BLOCKS);
        let limit = pos + blocks * 64;
        index.reserve(blocks * 64);
        let mut out_ptr = index.as_mut_ptr();
        let mut out_len = index.len();
        loop {
            // Blocks that need the general walk leave the hot loop; the slow
            // section recomputes their state so the hot loop carries no masks
            // across the break.
            let state = 'hot: {
                while pos + 64 <= limit {
                    let (first, tok, special) = classify_avx512_block(bytes, pos);
                    let mut emit = special | (tok & !(tok << 1) & !in_token);
                    let rare = first;
                    if rare == 0 {
                        in_token = tok >> 63;
                        if emit != 0 {
                            out_len += unsafe {
                                write_bit_offsets_compress(simd, out_ptr.add(out_len), pos, emit)
                            };
                        }
                        pos += 64;
                        continue;
                    }
                    let rare_count = rare.count_ones() as usize;
                    let (dirty, quotes) = if rare_count >= BATCH_MIN_QUOTES as usize {
                        string_masks::<_, true>(&classifier, bytes, pos)
                    } else if rare_count == 2 {
                        (string_masks::<_, false>(&classifier, bytes, pos).0, 0)
                    } else {
                        (0, 0)
                    };
                    if rare_count == 2 {
                        // With two decision bits, the lowest bit opens and clearing
                        // it leaves the closing bit.
                        let open_mask = rare & rare.wrapping_neg();
                        let close_mask = rare & (rare - 1);
                        let p = pos + open_mask.trailing_zeros() as usize;
                        let q = pos + close_mask.trailing_zeros() as usize;
                        // SAFETY: both offsets lie inside the block.
                        let (bp, bq) =
                            unsafe { (*bytes.get_unchecked(p), *bytes.get_unchecked(q)) };
                        let inside = close_mask - open_mask;
                        if bp == b'"' && bq == b'"' && dirty & inside == 0 {
                            let out = (emit & !inside) | open_mask;
                            out_len += unsafe {
                                write_bit_offsets_compress(simd, out_ptr.add(out_len), pos, out)
                            };
                            spans.push(Span {
                                open: p as u32,
                                close: q as u32,
                            });
                            in_token = tok >> 63;
                            pos += 64;
                            continue;
                        }
                        break 'hot Some(());
                    }
                    if rare_count >= BATCH_MIN_QUOTES as usize {
                        let parity = quote_parity(true, quotes);
                        let inside = parity & !quotes;
                        if (rare & !quotes & !parity) == 0 && (dirty & inside) == 0 {
                            let opens = quotes & parity;
                            let closers = quotes & !parity;
                            emit = (emit & !inside) | opens;
                            if emit != 0 {
                                out_len += unsafe {
                                    write_bit_offsets_compress(
                                        simd,
                                        out_ptr.add(out_len),
                                        pos,
                                        emit,
                                    )
                                };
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
                                let p = pos + o.trailing_zeros() as usize;
                                let (jump, clean) = match skip_string_simd(simd, bytes, p) {
                                    Ok(result) => result,
                                    Err(err) => {
                                        unsafe { index.set_len(out_len) };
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
                                in_token = 0;
                                pos = jump;
                                continue;
                            }
                            in_token = tok >> 63;
                            pos += 64;
                            continue;
                        }
                        if (rare & !quotes & !parity) == 0 && dirty & inside != 0 {
                            // Escape-aware dirty batch: escaped quotes do not delimit,
                            // and each paired span is clean or dirty depending on
                            // whether a backslash or raw control byte lies between its
                            // delimiters. A backslash outside the string ranges keeps
                            // the walk for invalid delimiter state.
                            let bs = backslash_mask(&classifier, bytes, pos);
                            let real = quotes & !block_escaped_mask(bs);
                            let parity = quote_parity(true, real);
                            let inside = parity & !real;
                            if (rare & !quotes & !parity) == 0 && (bs & !inside) == 0 {
                                let opens = real & parity;
                                let closers = real & !parity;
                                emit = (emit & !inside) | opens;
                                if emit != 0 {
                                    out_len += unsafe {
                                        write_bit_offsets_compress(
                                            simd,
                                            out_ptr.add(out_len),
                                            pos,
                                            emit,
                                        )
                                    };
                                }
                                let count = closers.count_ones() as usize;
                                spans.reserve(count);
                                dirty_spans.reserve(count);
                                let mut sp_len = spans.len();
                                let mut dirty_len = dirty_spans.len();
                                let sp_ptr = spans.as_mut_ptr();
                                let dirty_ptr = dirty_spans.as_mut_ptr();
                                let mut o = opens;
                                let mut c = closers;
                                while c != 0 {
                                    let open = o.trailing_zeros() as usize;
                                    let close = c.trailing_zeros() as usize;
                                    let between = (!0_u64 << open) & (!0_u64 >> (63 - close));
                                    let span = Span {
                                        open: (pos + open) as u32,
                                        close: (pos + close) as u32,
                                    };
                                    // SAFETY: both vectors reserved `count` slots and
                                    // fewer than `count` pairs have been written.
                                    unsafe {
                                        if dirty & between == 0 {
                                            sp_ptr.add(sp_len).write(span);
                                            sp_len += 1;
                                        } else {
                                            dirty_ptr.add(dirty_len).write(span);
                                            dirty_len += 1;
                                        }
                                    }
                                    o &= o - 1;
                                    c &= c - 1;
                                }
                                // SAFETY: every written slot below each cursor is a Span.
                                unsafe {
                                    spans.set_len(sp_len);
                                    dirty_spans.set_len(dirty_len);
                                }
                                if parity >> 63 != 0 {
                                    let p = pos + o.trailing_zeros() as usize;
                                    let (jump, clean) = match skip_string_simd(simd, bytes, p) {
                                        Ok(result) => result,
                                        Err(err) => {
                                            unsafe { index.set_len(out_len) };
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
                                    in_token = 0;
                                    pos = jump;
                                    continue;
                                }
                                in_token = tok >> 63;
                                pos += 64;
                                continue;
                            }
                        }
                        break 'hot Some(());
                    }
                    if rare_count == 1 {
                        // One decision byte: a quote opens a string that closes
                        // past this block; any other byte is illegal. Everything
                        // before it is outside the string and emits first.
                        let open_bit = rare;
                        let p = pos + rare.trailing_zeros() as usize;
                        // SAFETY: `p < block_end <= bytes.len()`.
                        let b = unsafe { *bytes.get_unchecked(p) };
                        if b != b'"' {
                            let prefix = emit & (open_bit - 1);
                            if prefix != 0 {
                                out_len += unsafe {
                                    write_bit_offsets_compress(
                                        simd,
                                        out_ptr.add(out_len),
                                        pos,
                                        prefix,
                                    )
                                };
                            }
                            unsafe { index.set_len(out_len) };
                            return Err(Error::syntax("unexpected character", bytes, p));
                        }
                        let out = (emit & (open_bit - 1)) | open_bit;
                        if out != 0 {
                            out_len += unsafe {
                                write_bit_offsets_compress(simd, out_ptr.add(out_len), pos, out)
                            };
                        }
                        let (jump, clean) = match skip_string_simd(simd, bytes, p) {
                            Ok(result) => result,
                            Err(err) => {
                                unsafe { index.set_len(out_len) };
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
                        in_token = 0;
                        pos = jump;
                        continue;
                    }
                    break 'hot Some(());
                }
                None
            };
            // The batch reserve keeps index writes in place across the hot
            // loop; commit the raw cursor before the slow section or the next
            // batch observes the vector length.
            unsafe { index.set_len(out_len) };
            if state.is_none() {
                break;
            }
            // Recompute the block state with an opaque position so no masks
            // stay live out of the hot loop.
            pos = core::hint::black_box(pos);
            let (first, tok, special) = classify_avx512_block(bytes, pos);
            let mut emit = special | (tok & !(tok << 1) & !in_token);
            let mut rare = first;
            let rare_count = rare.count_ones() as usize;
            let dirty = if rare_count >= 2 {
                string_masks::<_, false>(&classifier, bytes, pos).0
            } else {
                0
            };
            let block_end = pos + 64;
            // The batch reserve covers every entry emitted in this block: each
            // emitted byte contributes at most one index entry, and each string
            // closes at most one span pair. The burst writes below never
            // reallocate. String openers write through a raw cursor so the hot
            // per-string path pays no capacity check; `push_bit_offsets` commits
            // the cursor first because it updates the vector length itself.
            let mut index_len = index.len();
            let index_ptr = index.as_mut_ptr();
            let jumped = 'walk: {
                while rare != 0 {
                    let cut = rare.trailing_zeros() as usize;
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
                        unsafe { index.set_len(index_len) };
                        return Err(Error::syntax("unexpected character", bytes, p));
                    }
                    // SAFETY: the block reserve covers this opener.
                    unsafe { index_ptr.add(index_len).write(p as u32) };
                    index_len += 1;
                    in_token = 0;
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
                        unsafe { index.set_len(index_len) };
                        pos = jump;
                        break 'walk true;
                    }
                    let keep = !((1_u64 << (jump - pos)) - 1);
                    rare &= keep;
                    emit &= keep;
                }
                false
            };
            if jumped {
                out_len = index.len();
                out_ptr = index.as_mut_ptr();
                continue;
            }
            // SAFETY: `index_len <= index.len()` and the reserve above keeps 64
            // entries ahead of it; entries in between were written through
            // `index_ptr`.
            unsafe { index.set_len(index_len) };
            if emit != 0 {
                push_bit_offsets(index, pos, emit);
            }
            in_token = tok >> 63;
            pos = block_end;
            out_len = index.len();
            out_ptr = index.as_mut_ptr();
        }
    }
    // Finish the partial trailing block scalar, carrying the token-run state.
    scan_scalar(bytes, pos, in_token != 0, index, spans, dirty_spans)
}
