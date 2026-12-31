//! Take a table that is a field apart into a dotted key for each value in it, with a place for each
//! comment that was on the table or between its braces.

use super::notes;
use crate::document::{Comments, Content, Line, Table, Value};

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
fn hand_to_first(value: &mut Value) {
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

/// Take a value's own comments, as lines above it.
pub(super) fn every_line(comments: &mut Comments) -> Vec<Line> {
    let mut lines = std::mem::take(&mut comments.above);
    lines.extend(comments.beside.take().map(Line::Comment));
    lines
}
