//! Why text could not be read, whichever format it is in.

use std::ops::Range;

/// What is wrong with the syntax of a manifest, a clone list, or a `data.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    /// What is wrong, without its place.
    pub message: String,
    /// The bytes of the text it is about.
    pub span: Range<usize>,
    /// For a key or section that cannot be written twice, the bytes of the one written first.
    pub first: Option<Range<usize>>,
}

impl SyntaxError {
    pub(crate) fn new(span: Range<usize>, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            span,
            first: None,
        }
    }

    /// This error in a text whose first `offset` bytes the one it was found in lacks.
    pub(crate) fn moved(self, offset: usize) -> Self {
        Self {
            span: moved(self.span, offset),
            first: self.first.map(|first| moved(first, offset)),
            ..self
        }
    }
}

/// `span`, `offset` bytes later.
pub(crate) fn moved(span: Range<usize>, offset: usize) -> Range<usize> {
    span.start + offset..span.end + offset
}
