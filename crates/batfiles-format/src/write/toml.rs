//! Write a document as TOML: a table with a header for each action, remote, and forge, a line for
//! each field of those and of every other section, and all else inline.

use super::canonical::{
    Dotted, dotted, hand_to_first, hand_to_items, has_headers, is_tables, lift_first,
};
use super::data::{self, Strings, literal};
use super::layout::{Node, columns, has_comment};
use super::{MAX_TOML_KEY_PARTS, Output, WriteError, notes, quote, unspaced};
use crate::document::{Comments, Content, Entry, Table, Value};
use crate::path::{FieldPath, Step};

/// How the fields of one table are written, each on a line of its own.
pub(super) struct Statements<'a> {
    pub width: usize,
    /// Where the table is, for an error.
    pub path: &'a FieldPath,
    /// Whether a table within it is always written with dotted keys, and not only one that has
    /// comments or does not fit on a line.
    pub is_dotted: bool,
}

pub(super) fn write(sections: Table, width: usize) -> Result<String, WriteError> {
    let mut output = Output::default();
    // Any value that is not under a header has to come before the first one.
    let (headed, bare): (Vec<Entry>, Vec<Entry>) =
        sections.entries.into_iter().partition(has_header);
    let root = FieldPath::default();
    fields(&mut output, &[], &root, &bare, Spacing::Kept, width)?;
    for section in &headed {
        self::section(&mut output, section, width)?;
    }
    Ok(output.finish(&sections.closing))
}

fn has_header(section: &Entry) -> bool {
    match &section.value.content {
        Content::Table(_) | Content::Data(_) => true,
        content => has_headers(&section.key, content),
    }
}

fn section(output: &mut Output, section: &Entry, width: usize) -> Result<(), WriteError> {
    let Entry { key, value, .. } = section;
    let path = FieldPath::default().key(key);
    let name = [key.clone()];
    let table = match &value.content {
        Content::Data(data) => return data::section(output, value, data, width),
        Content::List(_) => return headed(output, &name, &path, value, Spacing::Dropped, width),
        Content::Table(table) => table,
        _ => return Ok(()),
    };
    if !has_headers(key, &value.content) {
        return headed(output, &name, &path, value, Spacing::Kept, width);
    }
    if table.entries.is_empty() || has_comment(&value.comments) {
        header(
            output,
            &format!("[{}]", quote::dotted_key(&name)),
            &value.comments,
        );
    }
    for entry in &table.entries {
        let name = [key.clone(), entry.key.clone()];
        let path = path.clone().key(&entry.key);
        headed(output, &name, &path, &entry.value, Spacing::Dropped, width)?;
    }
    Ok(())
}

/// Write `header` with its `comments`, and a blank line before it all.
fn header(output: &mut Output, header: &str, comments: &Comments) {
    output.blank();
    output.lines(unspaced(&comments.above), 0);
    output.line(0, header, comments.beside.as_deref());
}

/// What happens to the blank lines between the fields of a table.
#[derive(Clone, Copy)]
enum Spacing {
    Kept,
    Dropped,
}

/// Write `value`, at `path`, under the header `name`: a table, or a list of tables with a header
/// for each.
fn headed(
    output: &mut Output,
    name: &[String],
    path: &FieldPath,
    value: &Value,
    spacing: Spacing,
    width: usize,
) -> Result<(), WriteError> {
    let written = quote::dotted_key(name);
    match &value.content {
        Content::Table(table) => {
            let count = before_header(name, path, &table.entries, width);
            let (before, after) = table.entries.split_at(count);
            let before = before.iter().map(|entry| Part {
                key: vec![entry.key.clone()],
                value: entry.value.clone(),
            });
            under_headers(output, name, path, before.collect(), width)?;
            header(output, &format!("[{written}]"), &value.comments);
            fields(output, name, path, after, spacing, width)
        }
        Content::List(list) => {
            for (index, item) in list.items.iter().enumerate() {
                let path = path.clone().index(index);
                if let Content::Table(table) = &item.content {
                    header(output, &format!("[[{written}]]"), &item.comments);
                    fields(output, name, &path, &table.entries, spacing, width)?;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// How many of `entries`, the fields of the table at `path`, have to come before its header `name`
/// to keep their order. One with nothing on a line of its own has headers instead, and nothing after
/// those is a plain field of this table unless its header is still to come. Only a table can have
/// that, since the header of a table in a list starts the table.
fn before_header(name: &[String], path: &FieldPath, entries: &[Entry], width: usize) -> usize {
    let statements = Statements {
        width,
        path,
        is_dotted: false,
    };
    let can_have_header = |entry: &Entry| can_have_header(name, 1, &entry.value);
    let has_only_headers = |entry: &Entry| {
        let parts = divide(&statements, name, &[], std::slice::from_ref(entry));
        parts.is_ok_and(|parts| parts.lines.is_empty())
    };
    let last = entries.iter().rposition(|entry| !can_have_header(entry));
    let before = &entries[..last.unwrap_or(0)];
    let count = before.iter().rposition(has_only_headers);
    let count = count.map_or(0, |index| index + 1);
    if before[..count].iter().all(can_have_header) {
        count
    } else {
        0
    }
}

/// Write `entries`, the fields of the table at `path` whose header is `name`: first what has a line,
/// and then what nests too deep for one, under headers of its own.
fn fields(
    output: &mut Output,
    name: &[String],
    path: &FieldPath,
    entries: &[Entry],
    spacing: Spacing,
    width: usize,
) -> Result<(), WriteError> {
    let statements = Statements {
        width,
        path,
        is_dotted: false,
    };
    let Parts { lines, headed } = divide(&statements, name, &[], entries)?;
    for (index, Part { key, value, .. }) in lines.into_iter().enumerate() {
        match spacing {
            Spacing::Kept => statements.write_spaced(output, key, value, index == 0)?,
            Spacing::Dropped => statements.write(output, key, value)?,
        }
    }
    under_headers(output, name, path, headed, width)
}

/// A field, and the keys that lead to it from the table it is written in.
struct Part {
    key: Vec<String>,
    value: Value,
}

/// The fields of a table that have a line or more, and those that have headers after all of them.
#[derive(Default)]
struct Parts {
    lines: Vec<Part>,
    headed: Vec<Part>,
}

/// Divide `entries`, the fields at `key` in the table whose header is `name`, into what fits on
/// lines and what does not. A table with some of each has a line with a dotted key for what is
/// first in it, and that is its place among the others. After one with no line, any other has to
/// have headers too, which is an error for one that cannot, except in a record: the order of its
/// fields says nothing, and the canonical one may not be possible.
fn divide(
    statements: &Statements,
    name: &[String],
    key: &[String],
    entries: &[Entry],
) -> Result<Parts, WriteError> {
    let mut parts = Parts::default();
    let mut too_deep = None;
    for entry in entries {
        let key = [key, std::slice::from_ref(&entry.key)].concat();
        let value = entry.value.clone();
        let can_have_header = can_have_header(name, key.len(), &value);
        if let Some(error) = &too_deep {
            if can_have_header {
                parts.headed.push(Part { key, value });
                continue;
            }
            if !is_record(&statements.at(&key[..key.len() - 1])) {
                return Err(WriteError::clone(error));
            }
        }
        let written = statements.write(&mut Output::default(), key.clone(), value.clone());
        let Err(error) = written else {
            parts.lines.push(Part { key, value });
            continue;
        };
        if !can_have_header {
            return Err(error);
        }
        let mut within = value.clone();
        hand_to_first(&mut within);
        let inner = match &within.content {
            Content::Table(table) => divide(statements, name, &key, &table.entries).ok(),
            _ => None,
        };
        match inner.filter(|inner| !inner.lines.is_empty()) {
            Some(inner) => {
                parts.lines.extend(inner.lines);
                parts.headed.extend(inner.headed);
            }
            None => {
                parts.headed.push(Part { key, value });
                too_deep = Some(error);
            }
        }
    }
    Ok(parts)
}

/// Whether `value` can have headers, `depth` keys below the table whose header is `name`.
fn can_have_header(name: &[String], depth: usize, value: &Value) -> bool {
    name.len() + depth <= MAX_TOML_KEY_PARTS && has_tables(&value.content)
}

/// Whether what is at `path` is a record, or the section whose two lists have an order of their own.
fn is_record(path: &FieldPath) -> bool {
    let steps = path.steps();
    let Some(Step::Key(section)) = steps.first() else {
        return false;
    };
    let is_in = |name: &str| matches!(steps.get(2), Some(Step::Key(key)) if key == name);
    match (section.as_str(), steps.len()) {
        ("actions" | "remotes" | "forges" | "vars", 2) => true,
        ("actions", 4) => is_in("values"),
        ("vars", 4) => is_in("cases"),
        ("default-disabled", 1 | 3) => true,
        _ => false,
    }
}

/// Write `parts`, which are tables and lists of them in the table at `path` whose header is `name`,
/// each under a header of its own.
fn under_headers(
    output: &mut Output,
    name: &[String],
    path: &FieldPath,
    parts: Vec<Part>,
    width: usize,
) -> Result<(), WriteError> {
    for Part { key, mut value } in parts {
        hand_to_items(&mut value);
        let path = key.iter().fold(path.clone(), |path, key| path.key(key));
        let name = [name, key.as_slice()].concat();
        headed(output, &name, &path, &value, Spacing::Dropped, width)?;
    }
    Ok(())
}

/// Whether `content` is a table or a list of them, which a header can be for.
fn has_tables(content: &Content) -> bool {
    match content {
        Content::Table(_) => true,
        Content::List(list) => !list.items.is_empty() && is_tables(content),
        _ => false,
    }
}

impl Statements<'_> {
    /// Write each of `entries` with its comments and the blank lines between them.
    pub fn write_all(&self, output: &mut Output, entries: &[Entry]) -> Result<(), WriteError> {
        for (index, entry) in entries.iter().enumerate() {
            let key = vec![entry.key.clone()];
            self.write_spaced(output, key, entry.value.clone(), index == 0)?;
        }
        Ok(())
    }

    /// Write `value` under `key` with its comments and the blank lines above it, unless it
    /// `is_first`.
    fn write_spaced(
        &self,
        output: &mut Output,
        key: Vec<String>,
        mut value: Value,
        is_first: bool,
    ) -> Result<(), WriteError> {
        lift_first(&mut value);
        let above = std::mem::take(&mut value.comments.above);
        output.lines(if is_first { unspaced(&above) } else { &above }, 0);
        self.write(output, key, value)
    }

    /// Write `value` under `key` with its comments, and no blank line among those above it.
    fn write(&self, output: &mut Output, key: Vec<String>, value: Value) -> Result<(), WriteError> {
        let mut fields = Vec::new();
        let goes_on = |key: &[String], value: &Value| {
            key.len() < MAX_TOML_KEY_PARTS && (self.is_dotted || !self.is_line(key, value))
        };
        dotted(key, value, &goes_on, &mut fields);
        for Dotted { key, value } in &fields {
            let start = format!("{} = ", quote::dotted_key(key));
            let node = self.node(key, value)?;
            let text = node.laid_out(0, columns(&start), 0, self.width);
            output.lines(&notes(&value.comments.above), 0);
            output.line(0, &(start + &text), value.comments.beside.as_deref());
        }
        Ok(())
    }

    /// The path of the field at `key`.
    fn at(&self, key: &[String]) -> FieldPath {
        key.iter()
            .fold(self.path.clone(), |path, key| path.key(key))
    }

    fn node(&self, key: &[String], value: &Value) -> Result<Node, WriteError> {
        let mut node = literal(value, Strings::Plain, &self.at(key))?;
        if let Node::List(list) = &mut node
            && let Some(name) = key.last()
        {
            list.is_block = is_block(name, value);
        }
        Ok(node)
    }

    /// Whether `value`, a table, fits on a line under `key` with everything in it.
    fn is_line(&self, key: &[String], value: &Value) -> bool {
        let mut fields = value
            .content
            .as_table()
            .into_iter()
            .flat_map(|table| &table.entries);
        if fields.any(|entry| is_block(&entry.key, &entry.value)) {
            return false;
        }
        let line = match self.node(key, value) {
            Ok(node) => node.one_line(),
            Err(_) => None,
        };
        let start = columns(&quote::dotted_key(key)) + columns(" = ");
        line.is_some_and(|line| start + columns(&line) <= self.width)
    }
}

/// Whether the field `name` is one that the native format writes as a block, whose entries each
/// have a line here too.
fn is_block(name: &str, value: &Value) -> bool {
    let is_list = matches!(&value.content, Content::List(list) if !list.items.is_empty());
    is_list && ["values", "cases"].contains(&name) && is_tables(&value.content)
}
