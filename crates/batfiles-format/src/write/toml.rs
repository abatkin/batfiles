//! Write a document as TOML: a table with a header for each action, remote, and forge, a line for
//! each field of those and of every other section, and all else inline.

use super::canonical::{Dotted, dotted, hand_to_items, has_headers, is_tables, lift_first};
use super::data::{self, Strings, literal};
use super::layout::{Node, columns, has_comment};
use super::{MAX_TOML_KEY_PARTS, Output, WriteError, notes, quote, unspaced};
use crate::document::{Comments, Content, Entry, Table, Value};
use crate::path::FieldPath;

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
            under_headers(output, name, path, before, width)?;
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
/// to keep their order. One that nests too deep for a line has a header of its own, and nothing
/// after that is a plain field of this table unless its header is still to come. Only a table can
/// have that, since the header of a table in a list starts the table.
fn before_header(name: &[String], path: &FieldPath, entries: &[Entry], width: usize) -> usize {
    let can_have_header = |entry: &Entry| has_tables(&entry.value.content);
    let Some(last) = entries.iter().rposition(|entry| !can_have_header(entry)) else {
        return 0;
    };
    let statements = Statements {
        width,
        path,
        is_dotted: false,
    };
    let is_too_deep = |entry: &Entry| {
        let key = vec![entry.key.clone()];
        let written = statements.write(&mut Output::default(), key, entry.value.clone());
        written.is_err()
    };
    let count = entries[..last].iter().rposition(is_too_deep);
    let count = count.map_or(0, |index| index + 1);
    let is_possible =
        name.len() < MAX_TOML_KEY_PARTS && entries[..count].iter().all(can_have_header);
    if is_possible { count } else { 0 }
}

/// Write `entries`, the fields of the table at `path` whose header is `name`, each on a line. One
/// that nests too deep for that has a header of its own, and so does each after it.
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
    let mut rest = entries;
    while let [entry, after @ ..] = rest {
        let start = output.text.len();
        let key = vec![entry.key.clone()];
        let written = match spacing {
            Spacing::Kept => statements.write_spaced(output, entry, rest.len() == entries.len()),
            Spacing::Dropped => statements.write(output, key, entry.value.clone()),
        };
        match written {
            Ok(()) => {}
            Err(error) => {
                output.text.truncate(start);
                let can_have_headers = |entry: &Entry| has_tables(&entry.value.content);
                if name.len() >= MAX_TOML_KEY_PARTS || !rest.iter().all(can_have_headers) {
                    return Err(error);
                }
                break;
            }
        }
        rest = after;
    }
    under_headers(output, name, path, rest, width)
}

/// Write `entries`, which are tables and lists of them in the table at `path` whose header is
/// `name`, each under a header of its own.
fn under_headers(
    output: &mut Output,
    name: &[String],
    path: &FieldPath,
    entries: &[Entry],
    width: usize,
) -> Result<(), WriteError> {
    for entry in entries {
        let mut value = entry.value.clone();
        hand_to_items(&mut value);
        let name = [name, std::slice::from_ref(&entry.key)].concat();
        let path = path.clone().key(&entry.key);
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
            self.write_spaced(output, entry, index == 0)?;
        }
        Ok(())
    }

    /// Write `entry` with its comments and the blank lines above it, unless it `is_first`.
    fn write_spaced(
        &self,
        output: &mut Output,
        entry: &Entry,
        is_first: bool,
    ) -> Result<(), WriteError> {
        let mut value = entry.value.clone();
        lift_first(&mut value);
        let above = std::mem::take(&mut value.comments.above);
        output.lines(if is_first { unspaced(&above) } else { &above }, 0);
        self.write(output, vec![entry.key.clone()], value)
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

    fn node(&self, key: &[String], value: &Value) -> Result<Node, WriteError> {
        let path = key
            .iter()
            .fold(self.path.clone(), |path, key| path.key(key));
        let mut node = literal(value, Strings::Plain, &path)?;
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
