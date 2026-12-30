//! Error type for parsing and serialization failures.

use core::fmt;

/// Convenience alias used throughout the crate.
pub type Result<T> = core::result::Result<T, Error>;

/// Classification of an [`Error`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// Input ended before a complete value or container closed.
    UnexpectedEof,
    /// Input is not valid UTF-8.
    InvalidUtf8,
    /// A number literal is malformed or out of the supported range.
    InvalidNumber,
    /// A string contains an invalid escape sequence.
    InvalidEscape,
    /// A `\u` escape is malformed or encodes a lone surrogate.
    InvalidUnicodeEscape,
    /// A string is missing its closing quote.
    UnterminatedString,
    /// Additional non-whitespace data follows the root value.
    TrailingCharacters,
    /// Containers are nested deeper than [`crate::MAX_DEPTH`].
    DepthLimitExceeded,
    /// A syntax error with a human-readable description.
    Syntax(Box<str>),
    /// A serde layer error.
    Custom(Box<str>),
}

/// Parse or serialization error carrying the byte offset and line/column.
///
/// The payload is boxed so `Result<T, Error>` shrinks from 48 bytes to 16
/// bytes (8 bytes for unit `T`) and returns in registers on hot `Ok` paths.
#[derive(Clone, PartialEq, Eq)]
pub struct Error {
    inner: Box<ErrorInner>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ErrorInner {
    kind: ErrorKind,
    offset: usize,
    line: usize,
    column: usize,
}

impl Error {
    /// Build an error located at byte `offset` in `input`.
    ///
    /// Kept out of line so the line/column scan does not duplicate into every
    /// error branch compiled into hot functions.
    #[cold]
    #[inline(never)]
    #[must_use]
    pub(crate) fn at(kind: ErrorKind, input: &[u8], offset: usize) -> Self {
        Self::at_inline(kind, input, offset)
    }

    /// Inline form of [`Self::at`] for the lazy validation walk, whose hot-loop
    /// register allocation depends on these error branches staying inline.
    #[inline(always)]
    #[allow(clippy::inline_always)]
    #[must_use]
    pub(crate) fn at_inline(kind: ErrorKind, input: &[u8], offset: usize) -> Self {
        let end = offset.min(input.len());
        let mut line = 1usize;
        let mut line_start = 0usize;
        for (i, &b) in input[..end].iter().enumerate() {
            if b == b'\n' {
                line += 1;
                line_start = i + 1;
            }
        }
        Self {
            inner: Box::new(ErrorInner {
                kind,
                offset,
                line,
                column: end - line_start + 1,
            }),
        }
    }

    /// Build a syntax error with a message located at byte `offset`.
    #[cold]
    #[must_use]
    pub(crate) fn syntax(message: impl Into<Box<str>>, input: &[u8], offset: usize) -> Self {
        Self::at(ErrorKind::Syntax(message.into()), input, offset)
    }

    /// Build an unlocated custom error, e.g. from `serde::de::Error::custom`.
    #[cold]
    #[must_use]
    pub fn custom(message: impl Into<Box<str>>) -> Self {
        Self {
            inner: Box::new(ErrorInner {
                kind: ErrorKind::Custom(message.into()),
                offset: 0,
                line: 0,
                column: 0,
            }),
        }
    }

    /// Return this error with location attached if it has none.
    #[must_use]
    #[allow(dead_code)] // used by the serde deserializer to locate custom errors
    pub(crate) fn with_location(self, input: &[u8], offset: usize) -> Self {
        if self.inner.line != 0 || !matches!(self.inner.kind, ErrorKind::Custom(_)) {
            return self;
        }
        let ErrorInner { kind, .. } = *self.inner;
        let ErrorKind::Custom(message) = kind else {
            unreachable!();
        };
        Self::at(ErrorKind::Custom(message), input, offset)
    }

    /// Classification of this error.
    #[must_use]
    pub fn kind(&self) -> &ErrorKind {
        &self.inner.kind
    }

    /// Byte offset into the input where the error was detected.
    #[must_use]
    pub fn offset(&self) -> usize {
        self.inner.offset
    }

    /// One-based line number of the error, or `0` for unlocated errors.
    #[must_use]
    pub fn line(&self) -> usize {
        self.inner.line
    }

    /// One-based byte column of the error, or `0` for unlocated errors.
    #[must_use]
    pub fn column(&self) -> usize {
        self.inner.column
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Error")
            .field("kind", &self.inner.kind)
            .field("offset", &self.inner.offset)
            .field("line", &self.inner.line)
            .field("column", &self.inner.column)
            .finish()
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.inner.kind {
            ErrorKind::UnexpectedEof => f.write_str("unexpected end of input")?,
            ErrorKind::InvalidUtf8 => f.write_str("invalid UTF-8")?,
            ErrorKind::InvalidNumber => f.write_str("invalid number")?,
            ErrorKind::InvalidEscape => f.write_str("invalid escape sequence")?,
            ErrorKind::InvalidUnicodeEscape => f.write_str("invalid unicode escape")?,
            ErrorKind::UnterminatedString => f.write_str("unterminated string")?,
            ErrorKind::TrailingCharacters => f.write_str("trailing characters")?,
            ErrorKind::DepthLimitExceeded => {
                write!(f, "nesting depth limit {} exceeded", crate::MAX_DEPTH)?;
            },
            ErrorKind::Syntax(message) | ErrorKind::Custom(message) => f.write_str(message)?,
        }
        if self.inner.line != 0 {
            write!(
                f,
                " at line {} column {}",
                self.inner.line, self.inner.column
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_location_attaches_once() {
        let unlocated = Error::custom("inner");
        assert_eq!(unlocated.line(), 0);
        let located = unlocated.with_location(b"a\nb", 2);
        assert_eq!(located.offset(), 2);
        assert_eq!(located.line(), 2);
        assert_eq!(located.column(), 1);
        // A custom error that already carries a location keeps it.
        assert_eq!(located.clone().with_location(b"other\ninput", 0), located);
        // Non-custom errors are constructed with their location already set.
        let syntax = Error::at(ErrorKind::TrailingCharacters, b"x", 1);
        assert_eq!(syntax.clone().with_location(b"y", 0), syntax);
    }
}
