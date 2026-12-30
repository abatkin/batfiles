//! Write a manifest [`Document`] as text in either format, in one canonical form. Nothing is
//! evaluated, and what the format does not say is not checked.

mod canonical;
mod data;
mod layout;
mod native;
mod quote;
mod toml;

use crate::document::{Document, Line};
use crate::path::FieldPath;

pub use quote::dotted_key;

/// A format that a manifest is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// `batfiles.conf`.
    Native,
    /// `batfiles.toml`.
    Toml,
}

/// What a format cannot say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteError {
    /// The field or record of the document that cannot be written.
    pub path: FieldPath,
    /// Why, without its place. An assignment of `edit-config` is named by its key.
    pub message: String,
}

impl WriteError {
    fn new(path: &FieldPath, message: impl Into<String>) -> Self {
        Self {
            path: path.clone(),
            message: message.into(),
        }
    }
}

/// The most brackets and braces that the TOML parser reads within one another.
const MAX_BRACKETS: usize = 80;

/// The most parts of a key that either reader takes.
const MAX_KEY_PARTS: usize = 79;

impl Document {
    /// This manifest as text in `format`, wrapped where it can be to `width` columns. Writing what
    /// that text is read as gives the same text. A manifest that validation refuses can be written
    /// in the format it was read from, and in the other if that has a way to say the same.
    pub fn write(&self, format: Format, width: usize) -> Result<String, WriteError> {
        let sections = canonical::canonical(self, format);
        match format {
            Format::Native => native::write(sections, width),
            Format::Toml => toml::write(sections, width),
        }
    }

    /// Whether this manifest and `other` say the same thing, whichever format each was read from.
    /// Their comments, the order of their sections, and whether an empty section is there do not
    /// count, and neither does a spelling that [`write`](Self::write) replaces.
    pub fn says_the_same_as(&self, other: &Self) -> bool {
        canonical::is_same(self, other)
    }

    /// The text of every comment from its `#`, sorted, with one that is repeated there as often as
    /// it was written. A comment in an `edit-config` expression is part of the expression, unless
    /// the native format has to write it above the assignment.
    pub fn comments(&self) -> Vec<String> {
        canonical::comments(self)
    }
}

/// Text written so far.
#[derive(Default)]
struct Output {
    text: String,
}

impl Output {
    /// Leave a blank line between what is written and what comes next.
    fn blank(&mut self) {
        if !self.text.is_empty() && !self.text.ends_with("\n\n") {
            self.text.push('\n');
        }
    }

    /// Write `lines`, each indented by `indent`, with no more than one blank line in a row.
    fn lines(&mut self, lines: &[Line], indent: usize) {
        for line in lines {
            match line {
                Line::Blank => self.blank(),
                Line::Comment(comment) => self.line(indent, comment, None),
            }
        }
    }

    /// Write `text`, which can have line breaks of its own, and the comment `beside` its end.
    fn line(&mut self, indent: usize, text: &str, beside: Option<&str>) {
        self.text.extend(std::iter::repeat_n(' ', indent));
        self.text.push_str(text);
        if let Some(comment) = beside {
            self.text.push(' ');
            self.text.push_str(comment);
        }
        self.text.push('\n');
    }

    /// End the document with `closing`, the lines after its last record.
    fn finish(mut self, closing: &[Line]) -> String {
        self.lines(closing, 0);
        let length = self.text.trim_end_matches('\n').len();
        self.text.truncate(length);
        if !self.text.is_empty() {
            self.text.push('\n');
        }
        self.text
    }
}

/// `lines` without the blank ones at the start.
fn unspaced(lines: &[Line]) -> &[Line] {
    let blank = lines.iter().take_while(|line| **line == Line::Blank);
    &lines[blank.count()..]
}

/// The comments among `lines`.
fn notes(lines: &[Line]) -> Vec<Line> {
    let comments = lines.iter().filter(|line| **line != Line::Blank);
    comments.cloned().collect()
}

#[cfg(test)]
pub(crate) mod tests;
