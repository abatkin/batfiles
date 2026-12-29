//! Say where in the text of a manifest, a clone list, or a `data.toml` an error is. See [reading the
//! manifest](../../docs/repoformat.md#reading-the-manifest).

use std::fmt;
use std::ops::Range;
use std::path::Path;

use batfiles_format::{Document, FieldPath, Part, ReadError, SyntaxError};
use thiserror::Error;
use unicode_width::UnicodeWidthStr as _;

use super::check::ManifestErrorKind;
use super::condition::{Position, escape_controls};
use super::file::ManifestFormat;
use super::wording::schema_message;

/// A rule the manifest breaks, and the fields that break it. A [`Document`] turns those into a
/// [`ManifestLocation`].
#[derive(Debug, Error)]
#[error("{kind}")]
pub(crate) struct ManifestError {
    /// Boxed to keep a check's result small.
    pub kind: Box<ManifestErrorKind>,
    /// The bad value or the record that lacks one, or everything in conflict, in any order.
    paths: Vec<FieldPath>,
    part: Part,
}

impl ManifestErrorKind {
    /// This error about the value at `path`, or about the record there if a field is missing.
    pub(super) fn at(self, path: FieldPath) -> ManifestError {
        self.between_values([path])
    }

    /// This error about several values, such as an ID used twice.
    pub(super) fn between_values(self, paths: impl Into<Vec<FieldPath>>) -> ManifestError {
        ManifestError {
            kind: Box::new(self),
            paths: paths.into(),
            part: Part::Value,
        }
    }

    /// This error about several fields that cannot be written together, whatever their values.
    pub(super) fn between_fields(self, paths: impl Into<Vec<FieldPath>>) -> ManifestError {
        ManifestError {
            part: Part::Key,
            ..self.between_values(paths)
        }
    }
}

/// Why the text of a manifest or of a `data.toml` was refused, and where. A `data.toml` is in the
/// TOML format.
#[derive(Debug, Error)]
pub(crate) enum LoadError {
    /// The text does not follow its format's syntax, or its values are not a manifest's or data.
    #[error("{message}")]
    Malformed {
        format: ManifestFormat,
        message: String,
        location: ManifestLocation,
    },

    /// The manifest breaks a rule that its values' types cannot express.
    #[error("{}", .kind.message(*.format))]
    Invalid {
        format: ManifestFormat,
        kind: Box<ManifestErrorKind>,
        location: ManifestLocation,
    },
}

impl LoadError {
    /// The whole message, for the file at `path`. What it quotes from the file cannot act
    /// on a terminal.
    pub fn in_file(&self, path: &Path) -> String {
        let path = path.display();
        match self {
            Self::Malformed {
                format,
                message,
                location,
            } => {
                let message = escape_controls(message);
                match format {
                    ManifestFormat::Native => {
                        format!("invalid native manifest in {path}: {message}\n{location}")
                    }
                    ManifestFormat::Toml => {
                        format!("invalid TOML in {path}:\nTOML parse error {location}\n{message}")
                    }
                }
            }
            Self::Invalid {
                format,
                kind,
                location,
            } => {
                let message = escape_controls(&kind.message(*format));
                format!("invalid configuration in {path}: {message}\n{location}")
            }
        }
    }

    pub(super) fn syntax(text: &str, format: ManifestFormat, error: SyntaxError) -> Self {
        Self::Malformed {
            format,
            location: ManifestLocation::new(text, &error.span, error.first.as_ref()),
            message: error.message,
        }
    }

    pub(super) fn schema(
        text: &str,
        document: &Document,
        format: ManifestFormat,
        error: &ReadError,
    ) -> Self {
        Self::Malformed {
            format,
            message: match format {
                ManifestFormat::Native => schema_message(document, error),
                ManifestFormat::Toml => error.to_string(),
            },
            location: ManifestLocation::new(text, &document.span(error.path(), error.part()), None),
        }
    }

    pub(super) fn invalid(
        text: &str,
        document: &Document,
        format: ManifestFormat,
        error: ManifestError,
    ) -> Self {
        let ManifestError { kind, paths, part } = error;
        Self::Invalid {
            format,
            kind,
            location: ManifestLocation::of(text, document, &paths, part),
        }
    }
}

/// A location in a manifest, and that of the earlier declaration it conflicts with. Displays as
/// `at line L, column C`, then the line itself.
#[derive(Debug)]
pub(crate) struct ManifestLocation {
    at: Position,
    first: Option<Position>,
    excerpt: ManifestExcerpt,
}

impl ManifestLocation {
    /// The location of `part` of the field at each of `paths`, which conflict if there are
    /// several, in any order.
    pub(super) fn of(text: &str, document: &Document, paths: &[FieldPath], part: Part) -> Self {
        let mut spans: Vec<_> = paths.iter().map(|path| document.span(path, part)).collect();
        spans.sort_unstable_by_key(|span| span.start);
        match spans.as_slice() {
            [] => Self::new(text, &(0..0), None),
            [only] => Self::new(text, only, None),
            [first, second, ..] => Self::new(text, second, Some(first)),
        }
    }

    pub(super) fn new(text: &str, span: &Range<usize>, first: Option<&Range<usize>>) -> Self {
        Self {
            at: position(text, span.start),
            first: first.map(|first| position(text, first.start)),
            excerpt: ManifestExcerpt::of(text, span),
        }
    }
}

impl fmt::Display for ManifestLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Position { line, column } = self.at;
        write!(f, "at line {line}, column {column}")?;
        if let Some(Position { line, column }) = self.first {
            write!(f, " (first at line {line}, column {column})")?;
        }
        let ManifestExcerpt { text, marker } = &self.excerpt;
        let number = line.to_string();
        let gutter = " ".repeat(number.len());
        write!(f, "\n{gutter} |\n{number} | {text}\n{gutter} | {marker}")
    }
}

/// The byte order mark a file may start with, which is not part of its first line.
const BYTE_ORDER_MARK: char = '\u{feff}';

/// Where the character that holds byte `offset` starts, or the first one after a byte order mark.
fn character_at(text: &str, offset: usize) -> usize {
    let marked = text.len() - without_mark(text).len();
    text.floor_char_boundary(offset).max(marked)
}

/// The position of the character that holds byte `offset` of a file's `text`.
pub(super) fn position(text: &str, offset: usize) -> Position {
    let unmarked = without_mark(text);
    let marked = text.len() - unmarked.len();
    Position::at(unmarked, character_at(text, offset) - marked)
}

fn without_mark(text: &str) -> &str {
    text.strip_prefix(BYTE_ORDER_MARK).unwrap_or(text)
}

/// The line an error is on, and carets that line up under the part it is about in a terminal,
/// where a character can take two cells or none.
#[derive(Debug)]
struct ManifestExcerpt {
    text: String,
    marker: String,
}

impl ManifestExcerpt {
    /// The line where `span` starts.
    fn of(text: &str, span: &Range<usize>) -> Self {
        let start = character_at(text, span.start);
        let line_start = text[..start].rfind('\n').map_or(0, |newline| newline + 1);
        let before = without_mark(&text[line_start..start]);
        let after = text[start..].split('\n').next().unwrap_or_default();
        let after = after.strip_suffix('\r').unwrap_or(after);
        let marked = &after[..after.floor_char_boundary(span.len())];
        let [before, after, marked] =
            [before, after, marked].map(|part| part.replace(is_hidden, "\u{fffd}"));
        let indent: Vec<String> = before
            .split('\t')
            .map(|part| " ".repeat(part.width()))
            .collect();
        Self {
            text: format!("{before}{after}"),
            marker: indent.join("\t") + &"^".repeat(marked.width().max(1)),
        }
    }
}

/// Whether a character of a line would act on a terminal instead of showing in it.
fn is_hidden(character: char) -> bool {
    character.is_control() && character != '\t'
}

#[cfg(test)]
mod tests;
