//! Read TOML, which data is written in, into a [`Document`]. `toml_edit` decides what the text means;
//! this puts its tables back in the order they were written, and gives each comment within brackets
//! or braces to the value it goes with.

use std::collections::BTreeMap;
use std::ops::Range;

use toml_edit::{InlineTable, Item, Key, TableLike};

use crate::depth;
use crate::document::{Comments, Content, Document, Entry, Line, List, Table, Value};
use crate::lines::{comments_between, line_around, whole_lines};
use crate::syntax::{SyntaxError, moved};

/// Read a whole document. The comments on its headers and on the lines of its fields are left out.
pub(crate) fn read(text: &str) -> Result<Document, SyntaxError> {
    Ok(convert(text, &parse(text)?))
}

/// Read the part of `text` at `range` as a TOML document of its own, locating it in the whole.
pub(crate) fn read_part(text: &str, range: Range<usize>) -> Result<Document, SyntaxError> {
    let offset = range.start;
    let mut document = read(&text[range]).map_err(|error| error.moved(offset))?;
    move_spans(&mut document.sections, offset);
    Ok(document)
}

/// Read the part of `text` at `range` as one TOML `key = value`, whose key has no dots, for its
/// value, locating it in the whole.
pub(crate) fn read_value(text: &str, range: Range<usize>) -> Result<Value, SyntaxError> {
    let offset = range.start;
    let part = &text[range.clone()];
    let parsed = parse(part).map_err(|error| error.moved(offset))?;
    let mut fields = table(part, parsed.as_table(), &Placed::Lines);
    move_spans(&mut fields, offset);
    match fields.entries.pop() {
        Some(entry) => Ok(entry.value),
        None => Err(SyntaxError::new(range, "expected a key and its value")),
    }
}

fn parse(text: &str) -> Result<toml_edit::Document<&str>, SyntaxError> {
    depth::guard(text)?;
    toml_edit::Document::parse(text).map_err(|error| {
        let span = error.span().unwrap_or(0..0);
        SyntaxError {
            message: error.message().to_owned(),
            first: earlier_key(text, &span),
            span,
        }
    })
}

/// Move the place of everything in `table` by `offset`.
fn move_spans(table: &mut Table, offset: usize) {
    fn move_value(value: &mut Value, offset: usize) {
        value.span = value.span.take().map(|span| moved(span, offset));
        match &mut value.content {
            Content::List(list) => {
                for item in &mut list.items {
                    move_value(item, offset);
                }
            }
            Content::Table(table) => move_spans(table, offset),
            _ => {}
        }
    }
    for entry in &mut table.entries {
        entry.key_span = entry.key_span.take().map(|span| moved(span, offset));
        move_value(&mut entry.value, offset);
    }
}

/// If what is wrong at `span` is a key its table already has, where that table first has it. The
/// parser reports only the later one, so give that one a name of its own, and likewise any key
/// repeated after it, and look beside it. Text with an error of another kind after its line is
/// read only as far as that line, and None is the answer if one is on that line.
fn earlier_key(text: &str, span: &Range<usize>) -> Option<Range<usize>> {
    let repeated: Key = text.get(span.clone())?.parse().ok()?;
    let mut name = "repeated".to_owned();
    while text.contains(&name) {
        name.push('-');
    }
    let (_, line_end) = line_around(text, span.end);
    [text.len(), line_end].into_iter().find_map(|end| {
        let document = with_repeats_renamed(&text[..end], span.clone(), &name)?;
        table_with(&document.sections, &format!("{name}0"))?
            .entry(repeated.get())?
            .key_span
            .clone()
            .filter(|first| first.end <= span.start)
    })
}

/// `text` with the key at `span`, and each later one that is refused in turn, renamed to `name`
/// and a number from 0. None if something else is wrong too.
fn with_repeats_renamed(text: &str, mut span: Range<usize>, name: &str) -> Option<Document> {
    let mut renamed = text.to_owned();
    for number in 0.. {
        let new = format!("{name}{number}");
        renamed.replace_range(span.clone(), &new);
        let after = span.start + new.len();
        span = match toml_edit::Document::parse(renamed.as_str()) {
            Ok(parsed) => return Some(convert(&renamed, &parsed)),
            Err(error) => error.span()?,
        };
        if span.start < after || renamed.get(span.clone())?.parse::<Key>().is_err() {
            return None;
        }
    }
    None
}

/// `table`, or the first table at any depth in it, that has `key`.
fn table_with<'t>(table: &'t Table, key: &str) -> Option<&'t Table> {
    fn within<'t>(content: &'t Content, key: &str) -> Option<&'t Table> {
        match content {
            Content::List(list) => list
                .items
                .iter()
                .find_map(|item| within(&item.content, key)),
            content => table_with(content.as_table()?, key),
        }
    }
    match table.entry(key) {
        Some(_) => Some(table),
        None => table
            .entries
            .iter()
            .find_map(|entry| within(&entry.value.content, key)),
    }
}

fn convert(text: &str, parsed: &toml_edit::Document<&str>) -> Document {
    Document {
        sections: table(text, parsed.as_table(), &Placed::Lines),
    }
}

/// How the comments around the fields of a table are found.
enum Placed {
    /// The fields are lines of their own, whose comments are left out.
    Lines,
    /// The fields are between braces, and these are the comments of each, by where it starts.
    Between(BTreeMap<usize, Comments>),
}

/// The fields of `source` in the order they were written, which is not the order of a table that
/// was given its header after its first subtable.
fn table(text: &str, source: &dyn TableLike, placed: &Placed) -> Table {
    let mut entries: Vec<Entry> = source
        .iter()
        .filter_map(|(name, _)| source.get_key_value(name))
        .filter_map(|(key, item)| {
            Some(Entry {
                key: key.get().to_owned(),
                key_span: key.span(),
                value: field(text, key, item, placed)?,
            })
        })
        .collect();
    entries.sort_by_key(first_offset);
    Table {
        entries,
        closing: Vec::new(),
    }
}

/// Where `entry`, or the first of the fields within it, starts.
fn first_offset(entry: &Entry) -> usize {
    let own = entry
        .key_span
        .as_ref()
        .map_or(usize::MAX, |span| span.start);
    match &entry.value.content {
        Content::Table(table) => table.entries.iter().map(first_offset).fold(own, usize::min),
        _ => own,
    }
}

fn field(text: &str, key: &Key, item: &Item, placed: &Placed) -> Option<Value> {
    Some(match item {
        Item::None => return None,
        // The fields of a table written with dotted keys are placed as its own key is.
        Item::Value(toml_edit::Value::InlineTable(source)) if source.is_dotted() => Value {
            content: Content::Table(table(text, source, placed)),
            comments: Comments::default(),
            span: source.span(),
        },
        Item::Value(source) => {
            let comments = match placed {
                Placed::Lines => Comments::default(),
                Placed::Between(comments) => {
                    let mut comments = comments.get(&key_start(key)).cloned().unwrap_or_default();
                    // The parser allows line breaks around an `=` between braces.
                    for space in [key.leaf_decor().suffix(), source.decor().prefix()] {
                        let lines = whole_lines(written(text, space)).into_iter();
                        comments
                            .above
                            .extend(lines.filter(|line| *line != Line::Blank));
                    }
                    comments
                }
            };
            value(text, source, comments)
        }
        Item::Table(source) => header_table(text, source),
        Item::ArrayOfTables(source) => Value {
            content: Content::List(List {
                items: source
                    .iter()
                    .map(|table| header_table(text, table))
                    .collect(),
                closing: Vec::new(),
            }),
            comments: Comments::default(),
            span: source.iter().next().and_then(toml_edit::Table::span),
        },
    })
}

/// A table with a header, or one that a header or dotted key within it implies.
fn header_table(text: &str, source: &toml_edit::Table) -> Value {
    Value {
        content: Content::Table(table(text, source, &Placed::Lines)),
        comments: Comments::default(),
        span: source.span(),
    }
}

fn value(text: &str, source: &toml_edit::Value, comments: Comments) -> Value {
    use toml_edit::Value as Parsed;
    let span = source.span();
    let content = match source {
        Parsed::String(text) => Content::String(text.value().clone()),
        Parsed::Integer(integer) => Content::Integer(*integer.value()),
        Parsed::Float(float) => Content::Float(*float.value()),
        Parsed::Boolean(boolean) => Content::Boolean(*boolean.value()),
        Parsed::Datetime(datetime) => Content::Datetime(*datetime.value()),
        Parsed::Array(array) => {
            let starts: Vec<Range<usize>> =
                array.iter().filter_map(toml_edit::Value::span).collect();
            let (mut comments, closing) = comments_between(text, span.as_ref(), &starts);
            let items = array
                .iter()
                .map(|item| {
                    let start = item.span().map_or(0, |span| span.start);
                    value(text, item, comments.remove(&start).unwrap_or_default())
                })
                .collect();
            Content::List(List { items, closing })
        }
        Parsed::InlineTable(inline) => {
            let mut fields = Vec::new();
            fields_between(inline, &mut fields);
            fields.sort_by_key(|field| field.start);
            let (comments, closing) = comments_between(text, span.as_ref(), &fields);
            Content::Table(Table {
                closing,
                ..table(text, inline, &Placed::Between(comments))
            })
        }
    };
    Value {
        content,
        comments,
        span,
    }
}

/// Where each `key = value` between the braces of `source` is, dotted keys included.
fn fields_between(source: &InlineTable, fields: &mut Vec<Range<usize>>) {
    for (name, _) in source {
        match source.get_key_value(name) {
            Some((_, Item::Value(toml_edit::Value::InlineTable(dotted)))) if dotted.is_dotted() => {
                fields_between(dotted, fields);
            }
            Some((key, item)) => {
                fields.extend(item.span().map(|span| key_start(key)..span.end));
            }
            None => {}
        }
    }
}

/// Where the `key = value` whose key ends in `key` starts, at the first of its dotted parts.
fn key_start(key: &Key) -> usize {
    let before = key.leaf_decor().prefix().and_then(|space| space.span());
    before
        .or(key.span().map(|span| span.start..span.start))
        .map_or(0, |space| space.end)
}

fn written<'t>(text: &'t str, raw: Option<&toml_edit::RawString>) -> &'t str {
    raw.and_then(toml_edit::RawString::span)
        .map_or("", |span| &text[span])
}
