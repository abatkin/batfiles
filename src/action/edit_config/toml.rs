//! TOML. A table is written by headers, by dotted keys, or between braces, and each is edited in
//! kind.

use std::collections::BTreeMap;
use std::ops::Range;

use batfiles_format::depth;
use toml_edit::{Item, Table, TableLike, Value};

use super::EditError;
use super::braces::{Notation, Shape, double_quoted, shape_replacing};
use super::document::{
    Edits, Entry, Insertion, Kind, Layout, MAX_DEPTH, Node, Replacement, content_end, indentation,
    line_end, line_number, line_start, malformed, newline_near,
};
use crate::manifest::assignment::ConfigFormat;
use crate::manifest::data::DataValue;

const NOTATION: Notation = Notation {
    key,
    string,
    assign: " = ",
    comma: ", ",
    padding: " ",
    line_comment: "#",
    block_comments: false,
    tall_objects: false,
    trailing_comma: true,
};

/// What the items of an array written over several lines are indented by.
const UNIT: &str = "    ";

fn string(text: &str) -> String {
    double_quoted(text, |character| {
        character
            .is_control()
            .then(|| format!("\\u{:04X}", u32::from(character)))
    })
}

fn key(key: &str) -> String {
    let bare = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    match !key.is_empty() && key.chars().all(bare) {
        true => key.to_owned(),
        false => string(key),
    }
}

/// `keys` as a header or a dotted key names them.
fn dotted<'k>(keys: impl IntoIterator<Item = &'k String>) -> String {
    let keys: Vec<String> = keys.into_iter().map(|name| key(name)).collect();
    keys.join(".")
}

/// One `key = value` line. The value is on one line too.
fn line(name: &str, value: &DataValue) -> String {
    NOTATION.entry(name, value, Shape::Wide)
}

/// A new file holding `entries`.
pub(super) fn create(entries: Vec<(String, DataValue)>) -> String {
    let (lines, sections) = divide(entries.iter().map(|(key, value)| (key, value)));
    let mut blocks = Vec::new();
    if !lines.is_empty() {
        blocks.push(lines.join("\n"));
    }
    for (key, value) in sections {
        write_sections(std::slice::from_ref(key), value, "\n", &mut blocks);
    }
    format!("{}\n", blocks.join("\n\n"))
}

/// The entries of a table written as lines under its header, in `key = value` form, and those
/// with headers of their own: filled tables, and filled arrays of nothing but tables.
fn divide<'e>(
    entries: impl Iterator<Item = (&'e String, &'e DataValue)>,
) -> (Vec<String>, Vec<(&'e String, &'e DataValue)>) {
    let (sections, lines): (Vec<_>, Vec<_>) = entries.partition(|(_, value)| match value {
        DataValue::Dictionary(entries) => !entries.is_empty(),
        DataValue::List(_) => tables(value).is_some(),
        _ => false,
    });
    let lines = lines
        .into_iter()
        .map(|(name, value)| line(name, value))
        .collect();
    (lines, sections)
}

/// The tables of a filled array that holds nothing else.
fn tables(value: &DataValue) -> Option<Vec<&BTreeMap<String, DataValue>>> {
    match value {
        DataValue::List(items) if !items.is_empty() => items
            .iter()
            .map(|item| match item {
                DataValue::Dictionary(entries) => Some(entries),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

/// Write `value`, a table or an array of tables, as one block of lines for each header.
fn write_sections(path: &[String], value: &DataValue, newline: &str, blocks: &mut Vec<String>) {
    match value {
        DataValue::Dictionary(entries) => {
            let header = format!("[{}]", dotted(path));
            write_table(path, header, entries, newline, blocks);
        }
        value => {
            for entries in tables(value).into_iter().flatten() {
                let header = format!("[[{}]]", dotted(path));
                write_table(path, header, entries, newline, blocks);
            }
        }
    }
}

fn write_table(
    path: &[String],
    header: String,
    entries: &BTreeMap<String, DataValue>,
    newline: &str,
    blocks: &mut Vec<String>,
) {
    let (lines, sections) = divide(entries.iter());
    // A table that holds only tables needs no header of its own, but an array's element does.
    if !lines.is_empty() || sections.is_empty() || header.starts_with("[[") {
        let mut block = vec![header];
        block.extend(lines);
        blocks.push(block.join(newline));
    }
    for (key, value) in sections {
        let mut path = path.to_vec();
        path.push(key.clone());
        write_sections(&path, value, newline, blocks);
    }
}

/// The lines from one header to the next, or those before the first header.
struct Block {
    /// The table the header names, or the top level.
    path: Vec<String>,
    /// Where the header is.
    header: Option<Range<usize>>,
    /// The full path and bytes of each entry under the header, the last key's start to its
    /// value's end.
    entries: Vec<(Vec<String>, Range<usize>)>,
}

impl Block {
    /// Where the line with the block's last entry, or else its header, ends. `None` for the top
    /// level with no entries.
    fn end(&self, text: &str) -> Option<usize> {
        let last = self.entries.last().map(|(_, span)| span);
        let last = last.or(self.header.as_ref())?;
        Some(line_end(text, last.end))
    }
}

/// The file's blocks, in the order it writes them. The first is the top level's.
struct Outline<'t> {
    text: &'t str,
    blocks: Vec<Block>,
}

impl<'t> Outline<'t> {
    fn of(text: &'t str) -> Result<Self, EditError> {
        let mut headers = vec![Block {
            path: Vec::new(),
            header: None,
            entries: Vec::new(),
        }];
        let mut entries = Vec::new();
        outline(&read(text)?, &mut Vec::new(), &mut headers, &mut entries);
        headers.sort_by_key(|block| block.header.as_ref().map(|header| header.start));
        entries.sort_by_key(|(_, span): &(_, Range<usize>)| span.start);
        for (path, span) in entries {
            let owner = headers
                .iter_mut()
                .rev()
                .find(|block| {
                    block
                        .header
                        .as_ref()
                        .is_none_or(|header| header.start < span.start)
                })
                .expect("the top level comes first");
            owner.entries.push((path, span));
        }
        Ok(Self {
            text,
            blocks: headers,
        })
    }

    /// Where the comment lines directly above the header of block `index` start, or the header's
    /// own line if it has none.
    fn start_with_comments(&self, index: usize) -> usize {
        let header = self.blocks[index].header.as_ref();
        let mut start = line_start(self.text, header.map_or(0, |header| header.start));
        while start > 0 {
            let above = line_start(self.text, start - 1);
            if !self.text[above..start].trim_start().starts_with('#') {
                break;
            }
            start = above;
        }
        start
    }

    /// Where the last line that belongs to block `index` ends: a line of its own, or a comment
    /// that is not directly above the next header.
    fn end_with_comments(&self, index: usize) -> usize {
        let limit = match index + 1 < self.blocks.len() {
            true => self.start_with_comments(index + 1),
            false => self.text.len(),
        };
        let own = self.blocks[index].end(self.text).unwrap_or(0);
        content_end(self.text, limit).unwrap_or(0).max(own)
    }

    /// The indices of the blocks that write the table or array of tables at `path`, from the
    /// first to the last of them.
    fn members(&self, path: &[String]) -> Option<(usize, usize)> {
        let belongs = |block: &Block| block.path.starts_with(path);
        let first = self.blocks.iter().position(belongs)?;
        let last = self.blocks.iter().rposition(belongs)?;
        Some((first, last))
    }
}

fn outline(
    table: &Table,
    path: &mut Vec<String>,
    headers: &mut Vec<Block>,
    entries: &mut Vec<(Vec<String>, Range<usize>)>,
) {
    let header = |table: &Table, path: &[String]| Block {
        path: path.to_vec(),
        header: table.span(),
        entries: Vec::new(),
    };
    for (name, item) in table.iter() {
        path.push(name.to_owned());
        match item {
            Item::None => {}
            Item::Value(value) => {
                let start = table.key(name).and_then(|key| key.span());
                if let (Some(key), Some(value)) = (start, value.span()) {
                    entries.push((path.clone(), key.start..value.end));
                }
            }
            Item::Table(inner) => {
                if !inner.is_dotted() && !inner.is_implicit() {
                    headers.push(header(inner, path));
                }
                outline(inner, path, headers, entries);
            }
            Item::ArrayOfTables(array) => {
                for inner in array {
                    headers.push(header(inner, path));
                    outline(inner, path, headers, entries);
                }
            }
        }
        path.pop();
    }
}

pub(super) fn edit(
    text: &str,
    _root: &Node,
    replacements: &[Replacement<'_>],
    insertions: &[Insertion<'_>],
    edits: &mut Edits,
) -> Result<(), EditError> {
    let outline = Outline::of(text)?;
    for replacement in replacements {
        let old = &replacement.entry.value;
        match old.layout {
            Layout::Dotted => {
                return Err(EditError::NotSeparable {
                    path: replacement.path.into(),
                    why: "dotted keys write the table that is there",
                });
            }
            Layout::Section => replace_sections(&outline, replacement, edits)?,
            Layout::Inline | Layout::Block => {
                let key = replacement.entry.key_span.start;
                let shape = shape_replacing(text, key, old, Some(UNIT), false);
                edits.replace(old.span.clone(), NOTATION.value(replacement.value, shape));
            }
        }
    }
    for insertion in insertions {
        match insertion.object.layout {
            Layout::Inline | Layout::Block => {
                let entries = &insertion.entries;
                NOTATION.insert(text, insertion.object, entries, UNIT, false, edits);
            }
            Layout::Dotted => insert_dotted(&outline, insertion, edits)?,
            Layout::Section => insert_in_section(&outline, insertion, edits),
        }
    }
    Ok(())
}

/// Replace a table or an array of tables that headers write.
fn replace_sections(
    outline: &Outline<'_>,
    replacement: &Replacement<'_>,
    edits: &mut Edits,
) -> Result<(), EditError> {
    let Outline { text, blocks } = outline;
    let path = replacement.path;
    let refusal = |why| EditError::NotSeparable {
        path: path.into(),
        why,
    };
    let (first, last) = outline
        .members(path)
        .ok_or_else(|| refusal("no header writes the table that is there"))?;
    if !blocks[first..=last]
        .iter()
        .all(|block| block.path.starts_with(path))
    {
        return Err(refusal(
            "the tables there are apart, with others between them",
        ));
    }
    let start = blocks[first]
        .header
        .as_ref()
        .map_or(0, |header| header.start);
    let start = line_start(text, start);
    let end = blocks[last].end(text).unwrap_or(start);
    let newline = newline_near(text, start);

    let value = replacement.value;
    let (_, sections) = divide(std::iter::once((&path[path.len() - 1], value)));
    if !sections.is_empty() || matches!(value, DataValue::Dictionary(_)) {
        let mut written = Vec::new();
        write_sections(path, value, newline, &mut written);
        edits.replace(start..end, written.join(&format!("{newline}{newline}")));
        return Ok(());
    }
    // Any other value is an entry of the table around it, which must be the one just above.
    let (name, parent) = path.split_last().expect("a validated path is not empty");
    if first == 0 || blocks[first - 1].path != parent {
        return Err(refusal(
            "headers write it now, and the value would have to move to another table",
        ));
    }
    edits.replace(start..end, line(name, value));
    Ok(())
}

/// Add entries to a table that only dotted keys write, after the last of those.
fn insert_dotted(
    outline: &Outline<'_>,
    insertion: &Insertion<'_>,
    edits: &mut Edits,
) -> Result<(), EditError> {
    let Outline { text, blocks } = outline;
    let inside = |path: &[String]| path.starts_with(insertion.path);
    // A table inside this one may have a header of its own, even above the dotted keys.
    let around =
        |path: &[String]| insertion.path.starts_with(path) && path.len() < insertion.path.len();
    let found = blocks
        .iter()
        .filter(|block| around(&block.path))
        .find_map(|block| {
            let entry = block.entries.iter().rfind(|(path, _)| inside(path))?;
            Some((block, &entry.1))
        });
    let Some((block, last)) = found else {
        return Err(EditError::NotSeparable {
            path: insertion.first_path(),
            why: "dotted keys inside an inline table write the table around it",
        });
    };
    let prefix = dotted(&insertion.path[block.path.len()..]);
    let lines = insertion
        .entries
        .iter()
        .map(|(name, value)| format!("{prefix}.{}", line(name, value)));
    insert_lines(text, last, lines, edits);
    Ok(())
}

/// Add `lines` below the entry or header at `after`, indented as it is.
fn insert_lines(
    text: &str,
    after: &Range<usize>,
    lines: impl IntoIterator<Item = String>,
    edits: &mut Edits,
) {
    let newline = newline_near(text, after.end);
    let indent = indentation(text, after.start);
    let lines: String = lines
        .into_iter()
        .map(|line| format!("{newline}{indent}{line}"))
        .collect();
    edits.insert(line_end(text, after.end), lines);
}

/// Add entries to a table that has a header, that only the headers of tables inside it imply, or
/// that is the top level: as lines after its last one, and as headers after its last table.
fn insert_in_section(outline: &Outline<'_>, insertion: &Insertion<'_>, edits: &mut Edits) {
    let Outline { text, blocks } = outline;
    let path = insertion.path;
    let entries = insertion.entries.iter().map(|(key, value)| (key, value));
    let (lines, sections) = divide(entries);
    let (_, last) = outline
        .members(path)
        .expect("a table with a layout of its own has a block");
    let own = blocks.iter().position(|block| block.path == path);

    let mut written = Vec::new();
    let newline = newline_near(text, outline.end_with_comments(last));
    if !lines.is_empty() {
        let after = own.and_then(|own| {
            let entry = blocks[own].entries.last().map(|(_, span)| span);
            entry.or(blocks[own].header.as_ref())
        });
        match (own, after) {
            (Some(_), Some(after)) => insert_lines(text, after, lines, edits),
            // The top level, with no entries, before its first header.
            (Some(_), None) if blocks.len() > 1 => {
                let at = outline.start_with_comments(1);
                let newline = newline_near(text, at);
                edits.insert(at, format!("{}{newline}{newline}", lines.join(newline)));
            }
            (Some(_), None) => written.push(lines.join(newline)),
            (None, _) => {
                let header = format!("[{}]", dotted(path));
                written.push(format!("{header}{newline}{}", lines.join(newline)));
            }
        }
    }
    for (name, value) in sections {
        let mut path = path.to_vec();
        path.push(name.clone());
        write_sections(&path, value, newline, &mut written);
    }
    if written.is_empty() {
        return;
    }
    let blank = format!("{newline}{newline}");
    match outline.end_with_comments(last) {
        0 => edits.insert(text.len(), format!("{}{newline}", written.join(&blank))),
        at => {
            let added = format!("{blank}{}", written.join(&blank));
            // After any line added at the same place, which belongs to the table above.
            edits.ranked(at..at, 1, added);
        }
    }
}

fn read(text: &str) -> Result<Table, EditError> {
    depth::guard(text).map_err(|error| too_deep(text, error.span.start))?;
    let parsed = toml_edit::Document::parse(text).map_err(|error| {
        let offset = error.span().map_or(0, |span| span.start);
        malformed(ConfigFormat::Toml, text, offset)
    })?;
    Ok(parsed.as_table().clone())
}

fn too_deep(text: &str, at: usize) -> EditError {
    EditError::Unsupported {
        what: "values nested too deeply",
        line: line_number(text, at),
    }
}

/// Read a whole file.
pub(super) fn parse(text: &str) -> Result<Node, EditError> {
    let table = read(text)?;
    let kind = map(text, &table, 0)?;
    Ok(Node {
        span: 0..0,
        layout: Layout::Section,
        kind,
    })
}

fn map(text: &str, table: &dyn TableLike, depth: usize) -> Result<Kind, EditError> {
    let mut entries = Vec::new();
    for (key, item) in table.iter() {
        let key_span = table.key(key).and_then(|key| key.span()).unwrap_or(0..0);
        if depth > MAX_DEPTH {
            return Err(too_deep(text, key_span.start));
        }
        let value = match item {
            Item::None => continue,
            Item::Value(value) => node(text, value, depth + 1)?,
            Item::Table(table) => section(text, table, depth + 1)?,
            Item::ArrayOfTables(array) => Node {
                span: 0..0,
                layout: Layout::Section,
                kind: Kind::List(
                    array
                        .iter()
                        .map(|table| section(text, table, depth + 1))
                        .collect::<Result<_, _>>()?,
                ),
            },
        };
        entries.push(Entry {
            key: key.to_owned(),
            key_span,
            string_key: true,
            value,
        });
    }
    Ok(Kind::Map(entries))
}

fn section(text: &str, table: &Table, depth: usize) -> Result<Node, EditError> {
    Ok(Node {
        span: 0..0,
        layout: match table.is_dotted() {
            true => Layout::Dotted,
            false => Layout::Section,
        },
        kind: map(text, table, depth)?,
    })
}

fn node(text: &str, value: &Value, depth: usize) -> Result<Node, EditError> {
    let kind = match value {
        Value::String(text) => Kind::Scalar(DataValue::String(text.value().clone())),
        Value::Integer(integer) => Kind::Scalar(DataValue::Integer(*integer.value())),
        Value::Float(float) if float.value().is_finite() => {
            Kind::Scalar(DataValue::Float(*float.value()))
        }
        Value::Float(_) | Value::Datetime(_) => Kind::Opaque,
        Value::Boolean(boolean) => Kind::Scalar(DataValue::Boolean(*boolean.value())),
        Value::Array(items) => Kind::List(
            items
                .iter()
                .map(|item| node(text, item, depth + 1))
                .collect::<Result<_, _>>()?,
        ),
        Value::InlineTable(table) => map(text, table, depth)?,
    };
    let layout = match value {
        Value::InlineTable(table) if table.is_dotted() => Layout::Dotted,
        _ => Layout::Inline,
    };
    Ok(Node {
        span: value.span().unwrap_or(0..0),
        layout,
        kind,
    })
}
