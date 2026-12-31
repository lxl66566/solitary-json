//! Stage 2: semantic parser over the structural index produced by stage 1.
//!
//! Walks the index with an explicit container stack (no recursion), enforces
//! the RFC 8259 grammar and container shape, and builds a [`crate::Value`]
//! borrowing from the input bytes.
//!
//! Everything between index entries is separators (RFC 8259 whitespace),
//! already classified by stage 1, so only bytes at entry offsets plus string
//! and token bodies are inspected here.

mod arrays;
mod objects;
mod state;
pub(crate) mod strings;
#[cfg(test)]
mod tests;
pub(crate) mod tokens;
mod walk;

pub(crate) use strings::StringSpans;
pub(crate) use tokens::parse_token_at;
pub(crate) use walk::build;
