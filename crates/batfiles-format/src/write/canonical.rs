//! What both writers make of a document before writing it: one spelling for what has several, the
//! fields of each record in order, and a place for each comment.
//!
//! Every comment is where the format can write it when this returns, so that no writer moves one to
//! make room or measures a line that a comment is still to leave. A comment on something that the
//! format does not write goes to what it writes instead: one above or beside a container to the
//! first thing in it, one after the last thing in it to the lines above what comes next, or in a
//! small table to that last thing. The only choice left is whether a small table has a line of its
//! own.
//!
//! Whatever takes a container away gives all of its comments one place:
//!
//! | What takes it | Above or beside it | After the last thing in it |
//! | --- | --- | --- |
//! | [`hand_to_first`]: a dotted key for each field of a table | above the first field, or beside an only one | above the last field |
//! | [`hand_to_items`]: a header for each table of a list | above the first table | above the last table |
//! | [`lift_fields`]: a table on a line of its own | on the table, with those of its fields | above the table |
//! | [`all_lines`]: another spelling, or none | above the record, with every comment within | above the record |

use super::expression::{is_unwritable, rewritten};
use super::{Format, notes};
use crate::document::{Comments, Content, Document, Entry, Line, Table, Value};
use crate::native::literal_of_template;
use crate::records::{
    ACTIONS, CANDIDATES, CASE, FORGE, Kind, REMOTES, RecordType, VARIABLE, typed,
};

/// The sections of `document` as they are written in `target`.
pub(super) fn canonical(document: &Document, target: Format) -> Table {
    let mut sections = Vec::new();
    // What goes above the next section, since nothing before it can hold it.
    let mut owed = Vec::new();
    for mut section in document.sections.entries.iter().cloned() {
        section.value.comments.above.splice(0..0, owed.drain(..));
        // What comes after the last record of a section is above the next one in either format.
        let closing = match &mut section.value.content {
            Content::Table(table) => notes(&std::mem::take(&mut table.closing)),
            _ => Vec::new(),
        };
        let is_written = match section.key.as_str() {
            "actions" => actions(&mut section.value, target, &mut owed),
            "remotes" => {
                for_each_field(&mut section.value, |remote| {
                    record(remote, typed(REMOTES, remote), target);
                });
                true
            }
            "forges" => {
                for_each_field(&mut section.value, |forge| {
                    record(forge, Some(&FORGE), target)
                });
                true
            }
            "vars" => {
                for_each_field(&mut section.value, |value| variable(value, target));
                true
            }
            "default-disabled" => {
                candidates(&mut section.value, target, &mut owed);
                true
            }
            _ => true,
        };
        owed.extend(closing);
        let has_headers = has_headers(&section.key, &section.value.content);
        if target == Format::Toml && !has_headers {
            for_each(&mut section.value, settle);
        }
        if document.format == Format::Toml && target == Format::Native && has_headers {
            under_one_header(&mut section.value);
        }
        if is_written {
            sections.push(section);
        }
    }
    owed.extend(document.sections.closing.iter().cloned());
    // Only the native format is read with blank lines that group the entries of a block.
    if (document.format, target) != (Format::Native, Format::Native) {
        for section in &mut sections {
            for_each(&mut section.value, |record| {
                if let Content::Table(record) = &mut record.content {
                    let blocks = record.entries.iter_mut();
                    blocks
                        .filter(|entry| ["values", "cases"].contains(&entry.key.as_str()))
                        .for_each(|entry| for_each(&mut entry.value, space_only_comments));
                }
            });
        }
    }
    Table {
        entries: sections,
        closing: owed,
    }
}

/// Take the blank lines above `value` unless a comment is there too. TOML has one above each
/// header whether or not it separates anything.
fn space_only_comments(value: &mut Value) {
    if notes(&value.comments.above).is_empty() {
        value.comments.above.clear();
    }
}

/// Change what is in `value`, whether it is a list or a table. Only for what is the same in any
/// value, since nothing in the wrong one of the two is a record.
fn for_each(value: &mut Value, mut change: impl FnMut(&mut Value)) {
    for_each_item(value, &mut change);
    for_each_field(value, change);
}

/// Change each item of `value` if it is a list.
fn for_each_item(value: &mut Value, change: impl FnMut(&mut Value)) {
    if let Content::List(list) = &mut value.content {
        list.items.iter_mut().for_each(change);
    }
}

/// Change the value of each field of `value` if it is a table.
fn for_each_field(value: &mut Value, change: impl FnMut(&mut Value)) {
    if let Content::Table(table) = &mut value.content {
        let values = table.entries.iter_mut().map(|entry| &mut entry.value);
        values.for_each(change);
    }
}

/// Whether TOML has a header for each record of the section `name`.
pub(super) fn has_headers(name: &str, content: &Content) -> bool {
    let is_container = match name {
        "actions" => matches!(content, Content::List(_)),
        "remotes" | "forges" => matches!(content, Content::Table(_)),
        _ => false,
    };
    is_container && is_tables(content)
}

/// Whether a section's `content` is records that TOML gives a header each.
pub(super) fn is_tables(content: &Content) -> bool {
    let is_table = |value: &Value| matches!(value.content, Content::Table(_));
    match content {
        Content::List(list) => list.items.iter().all(is_table),
        Content::Table(table) => table.entries.iter().all(|entry| is_table(&entry.value)),
        _ => false,
    }
}

/// Settle the actions, and return whether there is still a section to write. The lines after the
/// last go to `owed`.
fn actions(section: &mut Value, target: Format, owed: &mut Vec<Line>) -> bool {
    for_each_item(section, |action| {
        record(action, typed(ACTIONS, action), target);
    });
    let has_tables = is_tables(&section.content);
    let Content::List(list) = &mut section.content else {
        return true;
    };
    if !has_tables {
        return true;
    }
    owed.extend(notes(&list.closing));
    list.closing.clear();
    if target == Format::Native {
        return true;
    }
    // TOML has no header for the section itself.
    let mut above = every_line(&mut section.comments);
    let Some(first) = list.items.first_mut() else {
        owed.splice(0..0, above);
        return false;
    };
    if !above.is_empty() {
        above.push(Line::Blank);
        first.comments.above.splice(0..0, above);
    }
    true
}

/// Take a value's own comments, as lines above it.
pub(super) fn every_line(comments: &mut Comments) -> Vec<Line> {
    let mut lines = std::mem::take(&mut comments.above);
    lines.extend(comments.beside.take().map(Line::Comment));
    lines
}

/// Settle records that each had a TOML header, for one header above them all. The blank line that
/// TOML has between any two is only kept above a comment, and what is not about the first record
/// alone goes above the section.
fn under_one_header(section: &mut Value) {
    for_each(section, space_only_comments);
    let first = match &mut section.content {
        Content::List(list) => list.items.first_mut(),
        Content::Table(table) => table.entries.first_mut().map(|entry| &mut entry.value),
        _ => None,
    };
    if let Some(first) = first
        && notes(&every_line(&mut section.comments.clone())).is_empty()
    {
        section.comments.above = paragraphs_before(&mut first.comments.above);
    }
}

/// Take the comments of `above` that a blank line separates from what they are above.
pub(super) fn paragraphs_before(above: &mut Vec<Line>) -> Vec<Line> {
    let blank = above.iter().rposition(|line| *line == Line::Blank);
    let own = above.split_off(blank.map_or(0, |blank| blank + 1));
    let before = std::mem::replace(above, own);
    match notes(&before).is_empty() {
        true => Vec::new(),
        false => before,
    }
}

/// Settle a record, whose type `shape` describes if there is one.
fn record(record: &mut Value, shape: Option<&'static RecordType>, target: Format) {
    let Content::Table(table) = &mut record.content else {
        return;
    };
    let mut above = Vec::new();
    if let Some(shape) = shape {
        for field in shape.positional {
            let is_path = field.kind == Kind::RepositoryPath;
            if let Some(value) = table.get_mut(field.name).filter(|_| is_path) {
                repository_path(value);
            }
        }
        table.entries.retain_mut(|entry| {
            let is_table = shape.attributes().any(|field| {
                field.name == entry.key && [Kind::Templates, Kind::Data].contains(&field.kind)
            });
            let is_kept = !is_table
                || !matches!(&entry.value.content, Content::Table(table) if table.entries.is_empty());
            if !is_kept {
                above.extend(all_lines(&mut entry.value));
            }
            is_kept
        });
    }
    table.entries.sort_by_key(|entry| place(&entry.key, shape));
    if shape.is_some_and(|shape| shape.block == Some("values"))
        && let Some(values) = table.get_mut("values")
    {
        for_each_item(values, |value| assignment(value, target));
    }
    for entry in &mut table.entries {
        settle(&mut entry.value);
    }
    match target {
        Format::Native => {
            for entry in &mut table.entries {
                let place = place(&entry.key, shape);
                if place == Place::Attribute {
                    continue;
                }
                let comments = &mut entry.value.comments;
                above.extend(notes(&std::mem::take(&mut comments.above)));
                if place != Place::Block {
                    above.extend(comments.beside.take().map(Line::Comment));
                }
            }
        }
        // A comment after the last field would be above whatever comes next.
        Format::Toml => above.extend(notes(&std::mem::take(&mut table.closing))),
    }
    record.comments.above.extend(above);
}

/// Where a field goes in a record, in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    /// The label of an action.
    Id,
    Type,
    /// A value that the native format writes without a key, by its position.
    Positional(usize),
    /// Any other field, in the order the author chose.
    Attribute,
    Block,
}

/// Where the field `key` goes in a record of the type `shape`.
fn place(key: &str, shape: Option<&RecordType>) -> Place {
    let position = |name: &str| {
        let mut fields = shape?.positional.iter();
        fields.position(|field| field.name == name)
    };
    match key {
        "id" => Place::Id,
        "type" => Place::Type,
        _ if shape.is_some_and(|shape| shape.block == Some(key)) => Place::Block,
        // A command takes the place of a value.
        "command" if let Some(value) = position("value") => Place::Positional(value + 1),
        _ => position(key).map_or(Place::Attribute, Place::Positional),
    }
}

/// Take every comment on `value` and in it, at any depth.
fn all_lines(value: &mut Value) -> Vec<Line> {
    let mut lines = notes(&std::mem::take(&mut value.comments.above));
    let closing = match &mut value.content {
        Content::List(list) => {
            for item in &mut list.items {
                lines.extend(all_lines(item));
            }
            std::mem::take(&mut list.closing)
        }
        Content::Table(table) => {
            for entry in &mut table.entries {
                lines.extend(all_lines(&mut entry.value));
            }
            std::mem::take(&mut table.closing)
        }
        _ => Vec::new(),
    };
    lines.extend(notes(&closing));
    lines.extend(value.comments.beside.take().map(Line::Comment));
    lines
}

/// Write `{ remote = "core", path = "x" }` as `@core/x`, unless that would name something else. No
/// valid ID is empty or has a `/` in it.
fn repository_path(value: &mut Value) {
    let Content::Table(table) = &value.content else {
        return;
    };
    let mut fields = [None, None];
    for entry in &table.entries {
        let index = ["remote", "path"]
            .iter()
            .position(|name| *name == entry.key);
        let (Some(index), Content::String(text)) = (index, &entry.value.content) else {
            return;
        };
        fields[index] = Some(text.as_str());
    }
    let written = match fields {
        [Some(remote), _] if remote.is_empty() || remote.contains('/') => None,
        [Some(remote), None | Some("")] => Some(format!("@{remote}")),
        [Some(remote), Some(path)] => Some(format!("@{remote}/{path}")),
        _ => None,
    };
    if let Some(written) = written {
        let above = all_lines(value);
        value.comments.above = above;
        value.content = Content::String(written);
    }
}

/// Settle one `values` of an `edit-config`.
fn assignment(value: &mut Value, target: Format) {
    let Content::Table(table) = &mut value.content else {
        return;
    };
    let mut above = Vec::new();
    table.entries.sort_by_key(|entry| entry.key != "path");
    let has_value = table.get("value").is_some();
    for entry in &mut table.entries {
        match (&mut entry.value.content, entry.key.as_str()) {
            (_, "path") => above.extend(all_lines(&mut entry.value)),
            (Content::String(template), "template") => {
                if let Some(literal) = literal_of_template(template).filter(|_| !has_value) {
                    *template = literal;
                    entry.key = "value".to_owned();
                }
            }
            (Content::String(expression), "expression") if target == Format::Native => {
                let (written, comments) = rewritten(expression, is_unwritable);
                *expression = written;
                above.extend(comments.into_iter().map(Line::Comment));
            }
            _ => {}
        }
    }
    value.comments.above.extend(above);
    lift_fields(value);
}

/// Put the comments on the fields of `value`, and those after its last, above it.
fn lift_fields(value: &mut Value) {
    let Content::Table(table) = &mut value.content else {
        return;
    };
    for entry in &mut table.entries {
        settle(&mut entry.value);
        let lines = every_line(&mut entry.value.comments);
        value.comments.above.extend(notes(&lines));
    }
    let closing = std::mem::take(&mut table.closing);
    value.comments.above.extend(notes(&closing));
}

/// Settle a variable, whose first field can start a line that is the variable's own.
fn variable(value: &mut Value, target: Format) {
    lift_first(value);
    record(value, Some(&VARIABLE), target);
    // Another field may be first now.
    lift_first(value);
    let cases = match &mut value.content {
        Content::Table(table) => table.get_mut("cases"),
        _ => None,
    };
    if let Some(cases) = cases {
        for_each_item(cases, |case| {
            record(case, Some(&CASE), target);
            if target == Format::Toml {
                lift_fields(case);
            }
        });
    }
}

/// Move the comments within a table that is a field to where they stay whether it is written on one
/// line or with a dotted key for each field: those after its last field above that, and those of an
/// only field to the table itself.
pub(super) fn settle(value: &mut Value) {
    let Content::Table(table) = &mut value.content else {
        return;
    };
    for entry in &mut table.entries {
        settle(&mut entry.value);
    }
    let closing = notes(&std::mem::take(&mut table.closing));
    let own = &mut value.comments;
    match table.entries.as_mut_slice() {
        [] => own.above.extend(closing),
        [only] => {
            let inner = std::mem::take(&mut only.value.comments);
            own.above.extend(inner.above);
            own.above.extend(closing);
            if let Some(beside) = inner.beside {
                let outer = own.beside.replace(beside);
                own.above.extend(outer.map(Line::Comment));
            }
        }
        [.., last] => last.value.comments.above.extend(closing),
    }
}

/// Give the comments of a table to the fields in it, for a dotted key for each.
pub(super) fn hand_to_first(value: &mut Value) {
    // This leaves no comment after the last field.
    settle(value);
    let Content::Table(table) = &mut value.content else {
        return;
    };
    if let [only] = table.entries.as_mut_slice() {
        only.value.comments.beside = value.comments.beside.take();
    }
    if let Some(first) = table.entries.first_mut() {
        let lines = every_line(&mut value.comments);
        first.value.comments.above.splice(0..0, lines);
    }
}

/// Give the comments of a list of tables to the tables, for a header for each and none for the list.
pub(super) fn hand_to_items(value: &mut Value) {
    let Content::List(list) = &mut value.content else {
        return;
    };
    list.items.iter_mut().for_each(settle);
    if let Some(first) = list.items.first_mut() {
        let lines = every_line(&mut value.comments);
        first.comments.above.splice(0..0, notes(&lines));
    }
    let closing = notes(&std::mem::take(&mut list.closing));
    if let Some(last) = list.items.last_mut() {
        last.comments.above.extend(closing);
    }
}

/// Put the lines above the first field within `value` above it instead. A dotted key has them on
/// the field.
pub(super) fn lift_first(value: &mut Value) {
    if let Content::Table(table) = &mut value.content
        && let Some(first) = table.entries.first_mut()
    {
        lift_first(&mut first.value);
        value.comments.above.append(&mut first.value.comments.above);
    }
}

/// Settle the two lists of `[default-disabled]`, and leave out an empty one. The lines after the
/// last list go to `owed`.
fn candidates(section: &mut Value, target: Format, owed: &mut Vec<Line>) {
    let Content::Table(lists) = &mut section.content else {
        return;
    };
    let order = |entry: &Entry| CANDIDATES.iter().position(|(name, _)| *name == entry.key);
    lists
        .entries
        .sort_by_key(|entry| order(entry).unwrap_or(CANDIDATES.len()));
    lists.entries.retain_mut(|entry| {
        let Some((_, shape)) = CANDIDATES.iter().find(|(name, _)| *name == entry.key) else {
            return true;
        };
        let value = &mut entry.value;
        for_each_item(value, |candidate| self::candidate(candidate, shape, target));
        let Content::List(list) = &mut value.content else {
            return true;
        };
        let Some(first) = list.items.first_mut() else {
            owed.extend(all_lines(value));
            return false;
        };
        if target == Format::Native {
            owed.append(&mut every_line(&mut value.comments));
            first.comments.above.splice(0..0, owed.drain(..));
            owed.extend(notes(&std::mem::take(&mut list.closing)));
        } else {
            value.comments.above.splice(0..0, owed.drain(..));
        }
        true
    });
}

fn candidate(value: &mut Value, shape: &'static RecordType, target: Format) {
    record(value, Some(shape), target);
    if let Content::Table(table) = &mut value.content
        && let [
            Entry {
                key,
                value:
                    Value {
                        content: content @ Content::String(_),
                        ..
                    },
                ..
            },
        ] = table.entries.as_mut_slice()
        && key == "id"
    {
        let id = std::mem::replace(content, Content::Boolean(false));
        let comments = std::mem::take(&mut value.comments);
        let own = all_lines(value);
        value.content = id;
        value.comments = comments;
        value.comments.above.extend(own);
    } else if target == Format::Toml {
        lift_fields(value);
    }
}

/// A field with the keys that lead to it, once its table is written with dotted keys.
pub(super) struct Dotted {
    pub key: Vec<String>,
    pub value: Value,
}

/// The fields within `value` at any depth, for as long as one `goes_on`.
pub(super) fn dotted(
    key: Vec<String>,
    mut value: Value,
    goes_on: &dyn Fn(&[String], &Value) -> bool,
    fields: &mut Vec<Dotted>,
) {
    let has_fields = matches!(&value.content, Content::Table(table) if !table.entries.is_empty());
    if !has_fields || !goes_on(&key, &value) {
        fields.push(Dotted { key, value });
        return;
    }
    hand_to_first(&mut value);
    let Content::Table(Table { entries, .. }) = value.content else {
        return;
    };
    for entry in entries {
        let mut key = key.clone();
        key.push(entry.key);
        dotted(key, entry.value, goes_on, fields);
    }
}
