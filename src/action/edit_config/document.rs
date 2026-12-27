//! A structured file as text and the values in it: look a path up, compare it with a value, and
//! assign values by replacing or inserting only the bytes that hold them.

use std::collections::BTreeMap;
use std::ops::Range;

use super::{EditError, json, toml, yaml};
use crate::manifest::assignment::{ConfigFormat, ConfigPath};
use crate::manifest::data::DataValue;

/// How deeply a file may nest, which bounds every recursion over it.
pub(super) const MAX_DEPTH: usize = 128;

const BYTE_ORDER_MARK: char = '\u{feff}';

/// A value and where the text holds it.
pub(super) struct Node {
    /// The value's bytes. Empty for a TOML value that headers or dotted keys write.
    pub span: Range<usize>,
    pub layout: Layout,
    pub kind: Kind,
}

/// How a value is written, which decides how it is replaced and how entries join it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Layout {
    /// A scalar, or a collection between brackets.
    Inline,
    /// A YAML block collection, or a block scalar.
    Block,
    /// A TOML table that only dotted keys write.
    Dotted,
    /// A TOML table or array of tables with headers, or the top level.
    Section,
}

pub(super) enum Kind {
    Scalar(DataValue),
    /// A scalar that no assigned value equals, such as null, a date, or a number out of range.
    /// Compared by its text alone.
    Opaque,
    List(Vec<Node>),
    Map(Vec<Entry>),
}

pub(super) struct Entry {
    pub key: String,
    pub key_span: Range<usize>,
    /// Whether the key is a string. A plain YAML key such as `1` or `on` is not.
    pub string_key: bool,
    pub value: Node,
}

impl Node {
    pub fn is_empty_collection(&self) -> bool {
        match &self.kind {
            Kind::List(items) => items.is_empty(),
            Kind::Map(entries) => entries.is_empty(),
            Kind::Scalar(_) | Kind::Opaque => false,
        }
    }

    /// Whether this is a list or object with something in it.
    pub fn is_filled_collection(&self) -> bool {
        matches!(self.kind, Kind::List(_) | Kind::Map(_)) && !self.is_empty_collection()
    }

    /// Whether this is `value`, by type and content. The order of an object's keys is ignored.
    fn matches(&self, value: &DataValue) -> bool {
        match (&self.kind, value) {
            (Kind::Scalar(held), value) => held == value,
            (Kind::List(items), DataValue::List(values)) => {
                items.len() == values.len()
                    && items
                        .iter()
                        .zip(values)
                        .all(|(item, value)| item.matches(value))
            }
            (Kind::Map(entries), DataValue::Dictionary(values)) => {
                entries.len() == values.len()
                    && values.iter().all(|(key, value)| {
                        entries.iter().any(|entry| {
                            entry.string_key && entry.key == *key && entry.value.matches(value)
                        })
                    })
            }
            _ => false,
        }
    }
}

/// A value to assign at `path`.
pub(super) struct Change<'a> {
    pub path: &'a [String],
    pub value: DataValue,
}

/// A value to put in place of an entry's.
pub(super) struct Replacement<'a> {
    pub path: &'a [String],
    /// How the object that holds the entry is written.
    pub parent: Layout,
    pub entry: &'a Entry,
    pub value: &'a DataValue,
}

/// Entries to add to an object, none of whose keys it has.
pub(super) struct Insertion<'a> {
    /// Where the object is.
    pub path: &'a [String],
    pub object: &'a Node,
    pub entries: Vec<(String, DataValue)>,
}

impl Insertion<'_> {
    /// The path of the first entry, to name in a refusal.
    pub fn first_path(&self) -> ConfigPath {
        let mut path = self.path.to_vec();
        path.extend(self.entries.first().map(|(key, _)| key.clone()));
        path.as_slice().into()
    }
}

/// The text of a file being edited, or of one to create.
pub(super) struct Document {
    format: ConfigFormat,
    marked: bool,
    text: String,
    root: Node,
}

impl Document {
    /// A file that does not exist yet.
    pub fn vacant(format: ConfigFormat) -> Self {
        Self {
            format,
            marked: false,
            text: String::new(),
            root: Node {
                span: 0..0,
                layout: Layout::Section,
                kind: Kind::Map(Vec::new()),
            },
        }
    }

    /// Read a whole file, which must hold one object. A byte-order mark is set aside.
    pub fn parse(format: ConfigFormat, bytes: &[u8]) -> Result<Self, EditError> {
        let text = std::str::from_utf8(bytes).map_err(|error| EditError::NotText {
            offset: error.valid_up_to(),
        })?;
        let (marked, text) = match text.strip_prefix(BYTE_ORDER_MARK) {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let root = parse(format, text)?;
        if !matches!(root.kind, Kind::Map(_)) {
            return Err(EditError::RootNotAnObject);
        }
        Ok(Self {
            format,
            marked,
            text: text.to_owned(),
            root,
        })
    }

    /// The value at `path`, whatever it is, or `None` if some key on the way is not there. A key
    /// on the way that is written twice, or whose value is not an object, is an error.
    pub fn get(&self, path: &[String]) -> Result<Option<&Node>, EditError> {
        Ok(match self.locate(path)? {
            Place::Entry { entry, .. } => Some(&entry.value),
            Place::Missing { .. } => None,
        })
    }

    /// Whether `path` holds `value`, by type and content.
    pub fn holds(&self, path: &[String], value: &DataValue) -> bool {
        matches!(self.get(path), Ok(Some(node)) if node.matches(value))
    }

    /// The text with `changes` made. No two of their paths overlap. Every byte that does not
    /// belong to an assigned value, or to the structure a new one needs, is the original's. The
    /// text is read back, and anything but the assigned values having changed is an error.
    pub fn with(&self, changes: &[Change<'_>]) -> Result<String, EditError> {
        let mut replacements = Vec::new();
        let mut insertions: Vec<Insertion<'_>> = Vec::new();
        for change in changes {
            match self.locate(change.path)? {
                Place::Entry { parent, entry } => replacements.push(Replacement {
                    path: change.path,
                    parent: parent.layout,
                    entry,
                    value: &change.value,
                }),
                Place::Missing { object, depth } => {
                    let (path, rest) = change.path.split_at(depth);
                    let index = match insertions.iter().position(|it| it.path == path) {
                        Some(index) => index,
                        None => {
                            insertions.push(Insertion {
                                path,
                                object,
                                entries: Vec::new(),
                            });
                            insertions.len() - 1
                        }
                    };
                    let entries = &mut insertions[index].entries;
                    match entries.iter_mut().find(|(key, _)| *key == rest[0]) {
                        Some((_, value)) => nest(value, &rest[1..], &change.value),
                        None => entries.push((rest[0].clone(), nested(&rest[1..], &change.value))),
                    }
                }
            }
        }

        let edited = match self.text.is_empty() {
            true => {
                let entries = insertions.into_iter().flat_map(|it| it.entries).collect();
                match self.format {
                    ConfigFormat::Json | ConfigFormat::Jsonc => json::create(entries),
                    ConfigFormat::Toml => toml::create(entries),
                    ConfigFormat::Yaml => yaml::create(entries),
                }
            }
            false => {
                let mut edits = Edits::default();
                let edit = match self.format {
                    ConfigFormat::Json | ConfigFormat::Jsonc => json::edit,
                    ConfigFormat::Toml => toml::edit,
                    ConfigFormat::Yaml => yaml::edit,
                };
                edit(
                    &self.text,
                    &self.root,
                    &replacements,
                    &insertions,
                    &mut edits,
                )?;
                edits.apply(&self.text)?
            }
        };

        let result = parse(self.format, &edited).map_err(|_| EditError::NotIsolated)?;
        let pending: Vec<(&[String], &DataValue)> = changes
            .iter()
            .map(|change| (change.path, &change.value))
            .collect();
        if !is_result((Some(&self.root), &self.text), (&result, &edited), &pending) {
            return Err(EditError::NotIsolated);
        }
        Ok(match self.marked {
            true => format!("{BYTE_ORDER_MARK}{edited}"),
            false => edited,
        })
    }

    /// Follow `path` as far as it goes.
    fn locate(&self, path: &[String]) -> Result<Place<'_>, EditError> {
        let mut object = &self.root;
        for (depth, key) in path.iter().enumerate() {
            let at = || ConfigPath::from(&path[..=depth]);
            let Kind::Map(entries) = &object.kind else {
                return Err(EditError::NotAnObject {
                    path: path.into(),
                    at: path[..depth].into(),
                });
            };
            let mut named = entries.iter().filter(|entry| entry.key == *key);
            let Some(entry) = named.next() else {
                return Ok(Place::Missing { object, depth });
            };
            if named.next().is_some() {
                return Err(EditError::RepeatedKey {
                    path: path.into(),
                    at: at(),
                });
            }
            if !entry.string_key {
                return Err(EditError::KeyNotAString { at: at() });
            }
            if depth + 1 == path.len() {
                return Ok(Place::Entry {
                    parent: object,
                    entry,
                });
            }
            object = &entry.value;
        }
        unreachable!("a validated path is not empty")
    }
}

/// Where a path leads.
enum Place<'a> {
    Entry {
        parent: &'a Node,
        entry: &'a Entry,
    },
    /// `object`, at the path's first `depth` keys, does not have the next one.
    Missing {
        object: &'a Node,
        depth: usize,
    },
}

fn parse(format: ConfigFormat, text: &str) -> Result<Node, EditError> {
    match format {
        ConfigFormat::Json | ConfigFormat::Jsonc => json::parse(format, text),
        ConfigFormat::Toml => toml::parse(text),
        ConfigFormat::Yaml => yaml::parse(text),
    }
}

/// `value` inside one new object for each of `keys`.
fn nested(keys: &[String], value: &DataValue) -> DataValue {
    keys.iter().rev().fold(value.clone(), |value, key| {
        DataValue::Dictionary(BTreeMap::from([(key.clone(), value)]))
    })
}

/// Put `value` at `keys` inside `object`, one of the objects [`nested`] made.
fn nest(object: &mut DataValue, keys: &[String], value: &DataValue) {
    let (DataValue::Dictionary(entries), Some((key, rest))) = (object, keys.split_first()) else {
        unreachable!("validated paths do not overlap");
    };
    match entries.get_mut(key) {
        Some(object) => nest(object, rest, value),
        None => {
            entries.insert(key.clone(), nested(rest, value));
        }
    }
}

/// Whether `result` is `original` with exactly the `pending` values assigned. Each node comes
/// with the text it is from.
fn is_result(
    original: (Option<&Node>, &str),
    result: (&Node, &str),
    pending: &[(&[String], &DataValue)],
) -> bool {
    if let [(path, value)] = pending
        && path.is_empty()
    {
        return result.0.matches(value);
    }
    let none = Vec::new();
    let before = match original.0 {
        Some(node) if pending.is_empty() => return is_same((node, original.1), result),
        Some(Node {
            kind: Kind::Map(entries),
            ..
        }) => entries,
        Some(_) => return false,
        None => &none,
    };
    let Kind::Map(after) = &result.0.kind else {
        return false;
    };
    let mut added: Vec<&String> = pending
        .iter()
        .map(|(path, _)| &path[0])
        .filter(|key| !before.iter().any(|entry| entry.key == **key))
        .collect();
    added.sort();
    added.dedup();
    after.len() == before.len() + added.len()
        && after.iter().enumerate().all(|(index, entry)| {
            let earlier = after[..index].iter().filter(|it| it.is_like(entry)).count();
            let original_value = before
                .iter()
                .filter(|it| it.is_like(entry))
                .nth(earlier)
                .map(|it| &it.value);
            let inside: Vec<(&[String], &DataValue)> = pending
                .iter()
                .filter(|(path, _)| entry.string_key && path[0] == entry.key)
                .map(|(path, value)| (&path[1..], *value))
                .collect();
            (original_value.is_some() || (!inside.is_empty() && earlier == 0))
                && is_result(
                    (original_value, original.1),
                    (&entry.value, result.1),
                    &inside,
                )
        })
}

impl Entry {
    /// Whether the two have the same key.
    fn is_like(&self, other: &Self) -> bool {
        self.string_key == other.string_key && self.key == other.key
    }
}

/// Whether two nodes hold the same thing. Each comes with the text it is from.
fn is_same(one: (&Node, &str), other: (&Node, &str)) -> bool {
    match (&one.0.kind, &other.0.kind) {
        (Kind::Scalar(a), Kind::Scalar(b)) => a == b,
        (Kind::Opaque, Kind::Opaque) => one.1[one.0.span.clone()] == other.1[other.0.span.clone()],
        (Kind::List(a), Kind::List(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(a, b)| is_same((a, one.1), (b, other.1)))
        }
        (Kind::Map(a), Kind::Map(b)) => {
            a.len() == b.len()
                && b.iter().enumerate().all(|(index, entry)| {
                    let earlier = b[..index].iter().filter(|it| it.is_like(entry)).count();
                    a.iter()
                        .filter(|it| it.is_like(entry))
                        .nth(earlier)
                        .is_some_and(|it| is_same((&it.value, one.1), (&entry.value, other.1)))
                })
        }
        _ => false,
    }
}

/// Replacements of byte ranges, all of them against the original text.
#[derive(Default)]
pub(super) struct Edits(Vec<Edit>);

struct Edit {
    range: Range<usize>,
    rank: usize,
    text: String,
}

impl Edits {
    /// Put `text` in place of `range`.
    pub fn replace(&mut self, range: Range<usize>, text: impl Into<String>) {
        self.ranked(range, 0, text);
    }

    /// Put `text` at `at`.
    pub fn insert(&mut self, at: usize, text: impl Into<String>) {
        self.replace(at..at, text);
    }

    /// [`Self::replace`], where edits of a lower `rank` at the same place come first. Those of the
    /// same rank keep the order they were made in.
    pub fn ranked(&mut self, range: Range<usize>, rank: usize, text: impl Into<String>) {
        self.0.push(Edit {
            range,
            rank,
            text: text.into(),
        });
    }

    fn apply(mut self, original: &str) -> Result<String, EditError> {
        self.0
            .sort_by_key(|edit| (edit.range.start, edit.range.end, edit.rank));
        let mut edited = String::with_capacity(original.len());
        let mut done = 0;
        for edit in &self.0 {
            if edit.range.start < done {
                return Err(EditError::NotIsolated);
            }
            edited.push_str(&original[done..edit.range.start]);
            edited.push_str(&edit.text);
            done = edit.range.end;
        }
        edited.push_str(&original[done..]);
        Ok(edited)
    }
}

/// The refusal for text that is not `format` from the byte at `offset`.
pub(super) fn malformed(format: ConfigFormat, text: &str, offset: usize) -> EditError {
    let before = &text[..text.floor_char_boundary(offset)];
    EditError::Malformed {
        format,
        line: line_number(before, before.len()),
        column: before[line_start(before, before.len())..].chars().count() + 1,
        comments: false,
    }
}

/// The line, from 1, that holds the byte at `at`.
pub(super) fn line_number(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

/// Where the line holding `at` starts.
pub(super) fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |newline| newline + 1)
}

/// Where the line holding `at` ends, before its line ending.
pub(super) fn line_end(text: &str, at: usize) -> usize {
    match text[at..].find('\n') {
        Some(newline) if text[at..at + newline].ends_with('\r') => at + newline - 1,
        Some(newline) => at + newline,
        None => text.len(),
    }
}

/// The spaces and tabs that start the line holding `at`.
pub(super) fn indentation(text: &str, at: usize) -> &str {
    let line = &text[line_start(text, at)..];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// Whether only spaces and tabs come before `at` on its line.
pub(super) fn starts_line(text: &str, at: usize) -> bool {
    text[line_start(text, at)..at]
        .chars()
        .all(|c| matches!(c, ' ' | '\t'))
}

/// The line ending in use nearest `at`: the one before it, else the one after it, else LF.
pub(super) fn newline_near(text: &str, at: usize) -> &'static str {
    let newline = text[..at]
        .rfind('\n')
        .or_else(|| text[at..].find('\n').map(|offset| at + offset));
    match newline {
        Some(newline) if text[..newline].ends_with('\r') => "\r\n",
        _ => "\n",
    }
}

/// Where the last line at or before `at` that is not blank ends, or `None` if there is none.
pub(super) fn content_end(text: &str, at: usize) -> Option<usize> {
    let content = text[..at].trim_end_matches([' ', '\t', '\r', '\n']);
    (!content.is_empty()).then(|| line_end(text, content.len()))
}

/// A float as every format reads one: with a decimal point, and a sign on any exponent.
pub(super) fn float(value: f64) -> String {
    let written = format!("{value:?}");
    let Some((mantissa, exponent)) = written.split_once('e') else {
        return written;
    };
    let point = if mantissa.contains('.') { "" } else { ".0" };
    let sign = if exponent.starts_with('-') { "" } else { "+" };
    format!("{mantissa}{point}e{sign}{exponent}")
}

#[cfg(test)]
mod tests;
