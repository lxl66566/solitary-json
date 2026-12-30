//! SIMD backends for the stage-1 structural indexer.
//!
//! This module implements the stage-1 contract (see the module documentation
//! of [`super::stage1`], the authoritative copy) with vector kernels built on
//! [`fearless_simd`]:
//!
//! - two kernels, monomorphized per ISA through `dispatch!`, which also enables each ISA's target
//!   features: a narrow-lane kernel shared by SSE2, SSE4.2, AVX2, NEON, and SIMD128, and a
//!   specialized 64-byte AVX-512 kernel (Ice-Lake on x86_64) with escape-aware dirty-block
//!   batching;
//! - the scalar `Fallback` level routes to the canonical [`super::stage1::build_index`]: emulated
//!   vectors lose to the scalar scan by a wide margin;
//! - byte classification runs through nibble lookup tables and dynamic byte shuffles (the simdjson
//!   pshufb scheme) where the ISA provides a native shuffle, a clamped 128-entry `vpermi2b` table
//!   on AVX-512, and through compare chains on SSE2 and the fallback, whose dynamic shuffles are
//!   emulated per lane.
//!
//! Kernel algorithm (one 64-byte block per iteration):
//!
//! 1. Classify the block, producing whitespace, token, and structural masks. Decision bytes are
//!    non-whitespace bytes that are neither token nor structural: quotes and illegal bytes outside
//!    strings.
//! 2. A block whose non-quote decision bytes all lie inside clean strings derives openers, closers
//!    and in-string suppression from the quote mask's prefix parity and emits the whole block's
//!    index and spans in one batch; a block with exactly two decision bytes that are a clean quote
//!    pair uses a direct one-string path. Otherwise, walk the set bits of the decision mask in
//!    order, bulk-emitting structural bytes and token starts before each decision byte; a quote
//!    whose closing quote lies in the same block and whose span has no backslash or raw control
//!    byte closes via one per-block mask lookup, while escapes, controls, UTF-8/DEL content and
//!    block-crossing strings dispatch to the vectorized string skipper (escape parity via
//!    simdjson's odd-backslash-run trick, see [`bits::odd_backslash_ends`]); any other decision
//!    byte is illegal outside a string and reports a syntax error.
//! 3. A string skip that crosses the block boundary moves the scan cursor with it; blocks are
//!    loaded unaligned, so arbitrary landings are fine.
//! 4. The final partial block is finished by the scalar tail ([`super::stage1::scan_scalar`]),
//!    carrying the in-token flag across the handoff.
//!
//! All backends produce byte-identical index output, clean-string span
//! tables and error values for the same input, down to the partial contents
//! left behind on error. The differential tests in this module enforce that
//! against the canonical scalar implementation.

// inline(always) on the kernel and every helper is load-bearing: the generic
// body must fold into the feature-enabled closure that `dispatch!` builds
// around each backend, or the vector code would be compiled without the ISA.
#![allow(clippy::inline_always)]

mod bits;
mod classify;
mod narrow;
mod strings;
#[cfg(test)]
mod tests;
#[cfg(target_arch = "x86_64")]
mod wide;

use fearless_simd::{Level, Simd, dispatch};

use super::stage1::{Span, check_input_len};
use crate::Result;

/// Dispatch entry for the parser: selects the best kernel for the current
/// CPU.
///
/// - every SIMD level: [`scan_simd`], which routes 64-byte AVX-512 to the wide kernel and every
///   narrower level to the narrow-lane kernel, with the ISA's target features enabled by
///   `dispatch!`;
/// - `Fallback`: the canonical scalar [`super::stage1::build_index`]. Its length check then runs
///   twice (once here, once inside); the duplicate comparison is cheaper than forking the canonical
///   entry.
pub(crate) fn build_index(
    bytes: &[u8],
    index: &mut Vec<u32>,
    spans: &mut Vec<Span>,
    dirty_spans: &mut Vec<Span>,
) -> Result<()> {
    check_input_len(bytes)?;
    let level = Level::new();
    if level.is_fallback() {
        return super::stage1::build_index(bytes, index, spans, dirty_spans);
    }
    dispatch!(level, simd => scan_simd(simd, bytes, index, spans, dirty_spans))
}

/// Stage-1 block scan; `dispatch!` monomorphizes this for each ISA inside a
/// feature-enabled closure, so the body and everything it calls fold in
/// through `#[inline(always)]`. The 64-byte AVX-512 level uses the wide
/// kernel; every narrower level keeps the generic narrow-lane kernel.
#[inline(always)]
fn scan_simd<S: Simd>(
    simd: S,
    bytes: &[u8],
    index: &mut Vec<u32>,
    spans: &mut Vec<Span>,
    dirty_spans: &mut Vec<Span>,
) -> Result<()> {
    #[cfg(target_arch = "x86_64")]
    if size_of::<S::u8s>() == 64 {
        return wide::scan_wide(simd, bytes, index, spans, dirty_spans);
    }
    narrow::scan_narrow(simd, bytes, index, spans, dirty_spans)
}
