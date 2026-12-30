//! The document a manifest's text is read into: its sections, records, and fields in the order
//! they were written, each with the comments that belong to it and its place in the text.

use std::ops::Range;

use serde::Deserialize;
use toml_datetime::Datetime;

use crate::depth;
use crate::native;
use crate::path::{FieldPath, Part, Step};
use crate::read::{self, ReadError};
use crate::syntax::SyntaxError;
use crate::toml;
use crate::write::Format;

/// A manifest, a clone list, or a `data.toml` as written, valid or not. Every field may be edited but those of a
/// manifest's `[data]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    /// An entry for each section, whose key is the section's name, or for each top-level key of a
    /// `data.toml`. A clone list has the one section [`ENTRIES`](crate::records::ENTRIES).
    pub sections: Table,
    /// The format it was read from: TOML for a `data.toml`, and native for a clone list.
    pub(crate) format: Format,
}

/// A value, with the comments that belong to the field, record, or list item it is the value of.
#[derive(Debug, Clone, PartialEq)]
pub struct Value {
    pub content: Content,
    pub comments: Comments,
    /// Where it was read from: a record's header, or the value itself. Editing leaves it.
    pub(crate) span: Option<Range<usize>>,
}

/// What a value is: text, a number, or the values within it.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    String(String),
    Integer(i64),
    Float(f64),
    Boolean(bool),
    Datetime(Datetime),
    List(List),
    Table(Table),
    /// The `[data]` section.
    Data(Data),
}

/// Values with no keys: an array, or the records of a section such as `[[actions]]`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct List {
    pub items: Vec<Value>,
    /// The lines between the last item and the closing bracket.
    pub closing: Vec<Line>,
}

/// Keys and their values in the order they were written, each key once: the sections of a
/// document, the fields of a record, or an inline table.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    pub entries: Vec<Entry>,
    /// The lines after the last field: before the closing brace, or indented as part of a native
    /// record. In a document's sections, the lines after the last record.
    pub closing: Vec<Line>,
}

/// One key of a [`Table`]: a section's name or a field's.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub key: String,
    pub value: Value,
    pub(crate) key_span: Option<Range<usize>>,
}

/// The `[data]` section, which is read but never edited, so that its two forms always agree.
#[derive(Debug, Clone, PartialEq)]
pub struct Data {
    pub(crate) table: Table,
    pub(crate) text: String,
}

impl Data {
    /// Everything that declares data, exactly as written, comments and blank lines included:
    /// a TOML document of its own, without the sections written between its parts. The comments
    /// are only here, and not on the section's values.
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// The comments and blank lines that go with a value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Comments {
    /// The lines above it.
    pub above: Vec<Line>,
    /// The comment after it on its last line, or on its header's.
    pub beside: Option<String>,
}

/// A line that holds no value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Blank,
    /// A comment, from its `#` to the end of its line.
    Comment(String),
}

impl Document {
    /// Read the text of a `batfiles.toml`.
    pub fn from_toml(text: &str) -> Result<Self, SyntaxError> {
        let document = toml::read(text)?;
        depth::check(&document)?;
        Ok(document)
    }

    /// Read the text of a machine-local `data.toml`, whose every top-level key is data, one named
    /// `data` or `actions` included.
    pub fn from_data_toml(text: &str) -> Result<Self, SyntaxError> {
        let document = toml::read_data(text)?;
        depth::check_entries(&document.sections)?;
        Ok(document)
    }

    /// Read the text of a `batfiles.conf`. Values and records are the same as those of the
    /// `batfiles.toml` that says the same thing: a literal `${` in a
    /// [template](crate::records::Kind::Template) is escaped as it is there. Nothing is evaluated.
    pub fn from_native(text: &str) -> Result<Self, SyntaxError> {
        let document = native::read(text)?;
        depth::check(&document)?;
        Ok(document)
    }

    /// Read the text of a clone list: native records with no section header and no types, each
    /// written with what [`ENTRY`](crate::records::ENTRY) says. IDs are not checked: `is_id` says
    /// which text an error may suggest as one.
    pub fn from_clone_list(text: &str, is_id: fn(&str) -> bool) -> Result<Self, SyntaxError> {
        let document = native::read_clone_list(text, is_id)?;
        depth::check(&document)?;
        Ok(document)
    }

    /// Build a `T` from the document. An enum is read from a string that names its variant, or
    /// from a table whose `type` field does, with the table's other fields as its content.
    pub fn read<'de, T: Deserialize<'de>>(&'de self) -> Result<T, ReadError> {
        read::from_table(&self.sections)
    }

    /// The value at `path`, to edit. None if nothing is there, or if it is in a
    /// manifest's `[data]`.
    pub fn get_mut(&mut self, path: &FieldPath) -> Option<&mut Value> {
        let (first, rest) = path.steps().split_first()?;
        let Step::Key(section) = first else {
            return None;
        };
        let start = self.sections.get_mut(section)?;
        let value =
            rest.iter()
                .try_fold(start, |value, step| match (&mut value.content, step) {
                    (Content::Table(table), Step::Key(key)) => table.get_mut(key),
                    (Content::List(list), Step::Index(index)) => list.items.get_mut(*index),
                    _ => None,
                })?;
        (!matches!(value.content, Content::Data(_))).then_some(value)
    }

    /// The value at `path`, or None if nothing is there.
    pub fn get(&self, path: &FieldPath) -> Option<&Value> {
        let (first, rest) = path.steps().split_first()?;
        let Step::Key(section) = first else {
            return None;
        };
        rest.iter()
            .try_fold(self.sections.get(section)?, |value, step| match step {
                Step::Key(key) => value.content.as_table()?.get(key),
                Step::Index(index) => value.content.as_list()?.items.get(*index),
            })
    }

    /// Where `part` of the field at `path` was read from, as a byte range of the text. A field
    /// that is not there is located at the nearest record that would hold it, and one with no
    /// place of its own at the start.
    pub fn span(&self, path: &FieldPath, part: Part) -> Range<usize> {
        let mut span = 0..0;
        let mut key_span = None;
        let mut fields = Some(&self.sections);
        let mut items: Option<&List> = None;
        for step in path.steps() {
            let next = match step {
                Step::Key(key) => fields
                    .and_then(|table| table.entry(key))
                    .map(|entry| (entry.key_span.clone(), &entry.value)),
                Step::Index(index) => items
                    .and_then(|list| list.items.get(*index))
                    .map(|item| (None, item)),
            };
            let Some((next_key, value)) = next else {
                return span;
            };
            key_span = next_key;
            span = value.span.clone().unwrap_or(span);
            fields = value.content.as_table();
            items = value.content.as_list();
        }
        match (part, key_span) {
            (Part::Key, Some(key_span)) => key_span,
            _ => span,
        }
    }
}

impl Content {
    /// The fields of a table, `[data]` included.
    pub fn as_table(&self) -> Option<&Table> {
        match self {
            Self::Table(table) | Self::Data(Data { table, .. }) => Some(table),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&List> {
        match self {
            Self::List(list) => Some(list),
            _ => None,
        }
    }
}

impl Table {
    pub fn entry(&self, key: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.key == key)
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entry(key).map(|entry| &entry.value)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        self.entries
            .iter_mut()
            .find(|entry| entry.key == key)
            .map(|entry| &mut entry.value)
    }
}

#[cfg(test)]
mod tests;
