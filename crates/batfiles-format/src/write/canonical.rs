//! What both writers make of a document before writing it: one spelling for what has several, the
//! fields of each record in order, and a place for each comment that the format can write it in.

use toml_parser::Source;
use toml_parser::lexer::TokenKind;

use super::{Format, notes};
use crate::document::{Comments, Content, Data, Document, Entry, Line, Table, Value};
use crate::native::literal_of_template;
use crate::records::{ACTIONS, CANDIDATES, CASE, DATA, FORGE, Kind, REMOTES, RecordType, VARIABLE};

/// The sections of `document` as they are written in `target`.
pub(super) fn canonical(document: &Document, target: Format) -> Table {
    let mut sections = Vec::new();
    // What goes above the next section, since nothing before it can hold it.
    let mut owed = Vec::new();
    for mut section in document.sections.entries.iter().cloned() {
        section.value.comments.above.splice(0..0, owed.drain(..));
        let is_written = match section.key.as_str() {
            "actions" => actions(&mut section.value, target, &mut owed),
            "remotes" => {
                for_each(&mut section.value, |remote| {
                    record(remote, typed(REMOTES, remote), target);
                });
                true
            }
            "forges" => {
                for_each(&mut section.value, |forge| {
                    record(forge, Some(&FORGE), target)
                });
                true
            }
            "vars" => {
                for_each(&mut section.value, |value| variable(value, target));
                true
            }
            "default-disabled" => {
                candidates(&mut section.value, target, &mut owed);
                true
            }
            _ => true,
        };
        let has_headers = ["actions", "remotes", "forges"].contains(&section.key.as_str());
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

fn for_each(value: &mut Value, mut change: impl FnMut(&mut Value)) {
    match &mut value.content {
        Content::List(list) => list.items.iter_mut().for_each(change),
        Content::Table(table) => {
            for entry in &mut table.entries {
                change(&mut entry.value);
            }
        }
        _ => {}
    }
}

/// The description of `record` that its `type` names.
pub(super) fn typed(types: &'static [RecordType], record: &Value) -> Option<&'static RecordType> {
    match &record.content.as_table()?.get("type")?.content {
        Content::String(name) => types.iter().find(|shape| shape.name == name),
        _ => None,
    }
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
    for_each(section, |action| {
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
fn every_line(comments: &mut Comments) -> Vec<Line> {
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
            let is_path = field.kind == Kind::Literal && field.name.starts_with("source");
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
    table
        .entries
        .sort_by_key(|entry| place(&entry.key, shape).unwrap_or(usize::MAX - 1));
    if shape.is_some_and(|shape| shape.block == Some("values"))
        && let Some(values) = table.get_mut("values")
    {
        for_each(values, |value| assignment(value, target));
    }
    match target {
        Format::Native => {
            for (index, entry) in table.entries.iter_mut().enumerate() {
                let is_block = shape.is_some_and(|shape| shape.block == Some(&entry.key));
                // Without a type or a value, a record starts with its first attribute.
                let is_start = index == 0 && shape.is_some_and(RecordType::has_no_type);
                if !is_start && place(&entry.key, shape).is_none() {
                    continue;
                }
                let comments = &mut entry.value.comments;
                above.extend(notes(&std::mem::take(&mut comments.above)));
                if !is_block {
                    above.extend(comments.beside.take().map(Line::Comment));
                }
            }
        }
        // A comment after the last field would be above whatever comes next.
        Format::Toml => above.extend(notes(&std::mem::take(&mut table.closing))),
    }
    record.comments.above.extend(above);
}

/// Where the field `key` goes in a record if that is fixed: its label, its type, and what it
/// requires come first, and a block last.
fn place(key: &str, shape: Option<&RecordType>) -> Option<usize> {
    let position = |name: &str| {
        let mut fields = shape?.positional.iter();
        fields.position(|field| field.name == name)
    };
    match key {
        "id" => Some(0),
        "type" => Some(1),
        _ if shape.is_some_and(|shape| shape.block == Some(key)) => Some(usize::MAX),
        // A command takes the place of a value.
        "command" if position("value").is_some() => Some(3),
        _ => position(key).map(|position| 2 + position),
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

/// Write `{ remote = "core", path = "x" }` as `@core/x`.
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
        [Some(remote), None | Some("")] => Some(format!("@{remote}")),
        [Some(remote), Some(path)] if !remote.contains('/') => Some(format!("@{remote}/{path}")),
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
            (Content::String(expression), "expression") => {
                let mut kept = expression.trim().to_owned();
                if target == Format::Native {
                    let (without, comments) = without_brace_comments(&kept);
                    kept = without;
                    above.extend(comments.into_iter().map(Line::Comment));
                }
                *expression = kept;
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
        let lines = every_line(&mut entry.value.comments);
        value.comments.above.extend(notes(&lines));
    }
    let closing = std::mem::take(&mut table.closing);
    value.comments.above.extend(notes(&closing));
}

/// `expression` without each comment that has a `}` in it, which would end the comment inside
/// `${...}`, and those comments as a manifest writes them.
fn without_brace_comments(expression: &str) -> (String, Vec<String>) {
    let mut kept = String::new();
    let mut comments = Vec::new();
    let mut quote = None;
    let mut rest = expression;
    while let Some(character) = rest.chars().next() {
        if quote.is_none() && rest.starts_with("//") {
            let comment = rest.split('\n').next().unwrap_or(rest);
            rest = &rest[comment.len()..];
            if comment.contains('}') {
                kept.truncate(kept.trim_end_matches([' ', '\t']).len());
                comments.push(format!("#{}", comment[2..].trim_end()));
            } else {
                kept.push_str(comment);
            }
            continue;
        }
        let mut length = character.len_utf8();
        match quote {
            Some(_) if character == '\\' => {
                length += rest[1..].chars().next().map_or(0, char::len_utf8);
            }
            Some(open) if character == open => quote = None,
            None if ['"', '\''].contains(&character) => quote = Some(character),
            _ => {}
        }
        kept.push_str(&rest[..length]);
        rest = &rest[length..];
    }
    (kept.trim().to_owned(), comments)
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
        for_each(cases, |case| {
            record(case, Some(&CASE), target);
            if target == Format::Toml {
                lift_fields(case);
            }
        });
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
        for_each(value, |candidate| self::candidate(candidate, shape, target));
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

/// Whether both documents say the same, however it is written.
pub(super) fn is_same(one: &Document, other: &Document) -> bool {
    let sections = |document: &Document| {
        let mut sections = canonical(document, Format::Native).entries;
        sections.retain(|section| match &section.value.content {
            Content::List(list) => !list.items.is_empty(),
            content => content
                .as_table()
                .is_none_or(|table| !table.entries.is_empty()),
        });
        sections.sort_by(|one, other| one.key.cmp(&other.key));
        Table {
            entries: sections,
            closing: Vec::new(),
        }
    };
    is_same_table(&sections(one), &sections(other))
}

fn is_same_table(one: &Table, other: &Table) -> bool {
    one.entries.len() == other.entries.len()
        && one
            .entries
            .iter()
            .zip(&other.entries)
            .all(|(one, other)| one.key == other.key && is_same_value(&one.value, &other.value))
}

fn is_same_value(one: &Value, other: &Value) -> bool {
    match (&one.content, &other.content) {
        (Content::List(one), Content::List(other)) => {
            one.items.len() == other.items.len()
                && one
                    .items
                    .iter()
                    .zip(&other.items)
                    .all(|(one, other)| is_same_value(one, other))
        }
        (Content::Float(one), Content::Float(other)) => {
            one.to_bits() == other.to_bits() || one.is_nan() && other.is_nan()
        }
        (one, other) => match (one.as_table(), other.as_table()) {
            (Some(one), Some(other)) => is_same_table(one, other),
            _ => one == other,
        },
    }
}

pub(super) fn comments(document: &Document) -> Vec<String> {
    let mut lines = Vec::new();
    for section in &document.sections.entries {
        let mut value = section.value.clone();
        if section.key == "actions" {
            for_each(&mut value, |action| {
                if let Content::Table(action) = &mut action.content
                    && let Some(values) = action.get_mut("values")
                {
                    // This moves the comments of an expression above its assignment.
                    for_each(values, |value| assignment(value, Format::Native));
                }
            });
        }
        if let Content::Data(Data { text, .. }) = &value.content
            && section.key == DATA
        {
            let tokens = Source::new(text).lex();
            let comments = tokens.filter(|token| token.kind() == TokenKind::Comment);
            lines.extend(comments.map(|token| {
                let comment = &text[token.span().start()..token.span().end()];
                Line::Comment(comment.trim_end().to_owned())
            }));
        }
        lines.extend(all_lines(&mut value));
    }
    lines.extend(notes(&document.sections.closing));
    let mut comments: Vec<String> = lines
        .into_iter()
        .filter_map(|line| match line {
            Line::Blank => None,
            Line::Comment(comment) => Some(comment),
        })
        .collect();
    comments.sort();
    comments
}

/// A field with the keys that lead to it, once its table is written with dotted keys.
pub(super) struct Dotted {
    pub key: Vec<String>,
    pub value: Value,
}

/// The fields within `value` at any depth, for as long as one `goes_on`, with the comments of each
/// table that is no longer written on a field of it.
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
    let Content::Table(Table {
        mut entries,
        closing,
    }) = std::mem::replace(&mut value.content, Content::Boolean(false))
    else {
        return;
    };
    if let [only] = entries.as_mut_slice()
        && only.value.comments.beside.is_none()
    {
        only.value.comments.beside = value.comments.beside.take();
    }
    if let Some(first) = entries.first_mut() {
        let lines = every_line(&mut value.comments);
        first.value.comments.above.splice(0..0, lines);
    }
    if let Some(last) = entries.last_mut() {
        last.value.comments.above.extend(notes(&closing));
    }
    for entry in entries {
        let mut key = key.clone();
        key.push(entry.key);
        dotted(key, entry.value, goes_on, fields);
    }
}
