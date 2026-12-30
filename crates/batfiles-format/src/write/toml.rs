//! Write a document as TOML: a table with a header for each action, remote, and forge, a line for
//! each field of those and of every other section, and all else inline.

use super::canonical::{Dotted, dotted, is_tables, lift_first};
use super::data::{self, Strings, literal};
use super::layout::{Node, columns, has_comment};
use super::{MAX_KEY_PARTS, Output, WriteError, notes, quote, unspaced};
use crate::document::{Comments, Content, Entry, Line, Table, Value};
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
    let statements = Statements {
        width,
        path: &root,
        is_dotted: false,
    };
    statements.write_all(&mut output, &bare)?;
    for section in &headed {
        self::section(&mut output, section, width)?;
    }
    Ok(output.finish(&sections.closing))
}

fn has_header(section: &Entry) -> bool {
    match &section.value.content {
        Content::Table(_) | Content::Data(_) => true,
        Content::List(_) => section.key == "actions" && is_tables(&section.value.content),
        _ => false,
    }
}

fn section(output: &mut Output, section: &Entry, width: usize) -> Result<(), WriteError> {
    let Entry { key, value, .. } = section;
    let path = FieldPath::default().key(key);
    let name = quote::dotted_key(&[key]);
    let table = match &value.content {
        Content::Data(data) => return data::section(output, value, data, width),
        Content::List(actions) => {
            for (index, action) in actions.items.iter().enumerate() {
                let path = path.clone().index(index);
                record(output, &format!("[[{name}]]"), action, &path, width)?;
            }
            return Ok(());
        }
        Content::Table(table) => table,
        _ => return Ok(()),
    };
    let has_headers = ["remotes", "forges"].contains(&key.as_str()) && is_tables(&value.content);
    if !has_headers || table.entries.is_empty() || has_comment(&value.comments) {
        header(output, &format!("[{name}]"), &value.comments);
    }
    if has_headers {
        for entry in &table.entries {
            let header = format!("[{}]", quote::dotted_key(&[key, &entry.key]));
            let path = path.clone().key(&entry.key);
            record(output, &header, &entry.value, &path, width)?;
        }
    } else {
        let statements = Statements {
            width,
            path: &path,
            is_dotted: false,
        };
        statements.write_all(output, &table.entries)?;
    }
    output.lines(&notes(&table.closing), 0);
    Ok(())
}

/// Write `header` with its `comments`, and a blank line before it all.
fn header(output: &mut Output, header: &str, comments: &Comments) {
    output.blank();
    output.lines(unspaced(&comments.above), 0);
    output.line(0, header, comments.beside.as_deref());
}

/// Write a table of its own, at `path`.
fn record(
    output: &mut Output,
    header: &str,
    record: &Value,
    path: &FieldPath,
    width: usize,
) -> Result<(), WriteError> {
    self::header(output, header, &record.comments);
    let statements = Statements {
        width,
        path,
        is_dotted: false,
    };
    if let Content::Table(table) = &record.content {
        for entry in &table.entries {
            statements.write(output, vec![entry.key.clone()], entry.value.clone())?;
        }
    }
    Ok(())
}

impl Statements<'_> {
    /// Write each of `entries` with its comments and the blank lines between them.
    pub fn write_all(&self, output: &mut Output, entries: &[Entry]) -> Result<(), WriteError> {
        for (index, entry) in entries.iter().enumerate() {
            let mut value = entry.value.clone();
            lift_first(&mut value);
            let above = std::mem::take(&mut value.comments.above);
            output.lines(if index == 0 { unspaced(&above) } else { &above }, 0);
            self.write(output, vec![entry.key.clone()], value)?;
        }
        Ok(())
    }

    /// Write `value` under `key` with its comments, and no blank line among those above it.
    fn write(&self, output: &mut Output, key: Vec<String>, value: Value) -> Result<(), WriteError> {
        let value = with_only_comments(value);
        let mut fields = Vec::new();
        let goes_on = |key: &[String], value: &Value| {
            key.len() < MAX_KEY_PARTS && (self.is_dotted || !self.is_line(key, value))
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

/// `value` with the comments of the only field in it, if it has no more, as its own. That is where
/// a table on one line can have them.
fn with_only_comments(mut value: Value) -> Value {
    if let Content::Table(table) = &mut value.content
        && let [only] = table.entries.as_mut_slice()
    {
        only.value = with_only_comments(only.value.clone());
        let inner = std::mem::take(&mut only.value.comments);
        value.comments.above.extend(inner.above);
        if let Some(beside) = inner.beside {
            let above = value.comments.beside.replace(beside);
            value.comments.above.extend(above.map(Line::Comment));
        }
    }
    value
}
