//! Whether two documents say the same, and which comments one has. A caller checks a rewrite with
//! these, so they read the documents as they are and share nothing with what the writers make of
//! one but the few spellings listed here.

use toml_parser::Source;
use toml_parser::lexer::TokenKind;

use super::expression::rewritten;
use crate::document::{Comments, Content, Data, Document, Entry, Line, Table, Value};
use crate::native::literal_of_template;
use crate::records::{
    ACTIONS, CANDIDATES, CASE, FORGE, Field, Kind, REMOTES, RecordType, VARIABLE, typed,
};

/// Whether both documents have the same sections, in any order, apart from empty ones.
pub(super) fn is_same(one: &Document, other: &Document) -> bool {
    is_same_fields(
        &one.sections,
        &other.sections,
        is_empty_section,
        |name| match name {
            "actions" => {
                |one, other| is_same_list(one, other, |one, other| is_typed(ACTIONS, one, other))
            }
            "remotes" => {
                |one, other| is_same_table(one, other, |one, other| is_typed(REMOTES, one, other))
            }
            "forges" => {
                |one, other| is_same_table(one, other, |one, other| is_record(&FORGE, one, other))
            }
            "vars" => |one, other| {
                is_same_table(one, other, |one, other| is_record(&VARIABLE, one, other))
            },
            "default-disabled" => is_same_candidates,
            _ => is_same_value,
        },
    )
}

/// Whether `section` could have records and has none. An unknown section, or a list where a table
/// belongs, is something that batfiles refuses.
fn is_empty_section(section: &Entry) -> bool {
    match (section.key.as_str(), &section.value.content) {
        ("actions", Content::List(list)) => list.items.is_empty(),
        ("remotes" | "forges" | "vars", Content::Table(table)) => table.entries.is_empty(),
        ("data", content) => content
            .as_table()
            .is_some_and(|table| table.entries.is_empty()),
        ("default-disabled", Content::Table(table)) => {
            table.entries.iter().all(is_without_candidates)
        }
        _ => false,
    }
}

/// Whether `entry` is one of the lists of `[default-disabled]` and has nothing in it.
fn is_without_candidates(entry: &Entry) -> bool {
    let is_known = CANDIDATES.iter().any(|(name, _)| *name == entry.key);
    is_known && matches!(&entry.value.content, Content::List(list) if list.items.is_empty())
}

type Comparison = fn(&Value, &Value) -> bool;

/// Whether both tables have the same fields, in any order, apart from those that `is_nothing`. The
/// values of the field `name` are compared by `comparison(name)`.
fn is_same_fields(
    one: &Table,
    other: &Table,
    is_nothing: impl Fn(&Entry) -> bool,
    comparison: impl Fn(&str) -> Comparison,
) -> bool {
    let count = |table: &Table| {
        let fields = table.entries.iter();
        fields.filter(|entry| !is_nothing(entry)).count()
    };
    let mut fields = one.entries.iter().filter(|entry| !is_nothing(entry));
    count(one) == count(other)
        && fields.all(|entry| {
            let other = other.get(&entry.key);
            other.is_some_and(|other| comparison(&entry.key)(&entry.value, other))
        })
}

/// Whether both are lists of items that are the `same` in turn, or else the same value.
fn is_same_list(one: &Value, other: &Value, same: impl Fn(&Value, &Value) -> bool) -> bool {
    match (&one.content, &other.content) {
        (Content::List(one), Content::List(other)) => {
            one.items.len() == other.items.len()
                && one
                    .items
                    .iter()
                    .zip(&other.items)
                    .all(|(one, other)| same(one, other))
        }
        _ => is_same_value(one, other),
    }
}

/// Whether both are tables of fields that are the `same` in turn, or else the same value.
fn is_same_table(one: &Value, other: &Value, same: impl Fn(&Value, &Value) -> bool) -> bool {
    match (one.content.as_table(), other.content.as_table()) {
        (Some(one), Some(other)) => {
            one.entries.len() == other.entries.len()
                && one
                    .entries
                    .iter()
                    .zip(&other.entries)
                    .all(|(one, other)| one.key == other.key && same(&one.value, &other.value))
        }
        _ => is_same_value(one, other),
    }
}

/// Whether both hold the same, with the same type and order at every depth.
fn is_same_value(one: &Value, other: &Value) -> bool {
    match (&one.content, &other.content) {
        (Content::List(_), Content::List(_)) => is_same_list(one, other, is_same_value),
        (Content::Float(one), Content::Float(other)) => {
            one.to_bits() == other.to_bits() || one.is_nan() && other.is_nan()
        }
        (left, right) => match (left.as_table(), right.as_table()) {
            (Some(_), Some(_)) => is_same_table(one, other, is_same_value),
            _ => left == right,
        },
    }
}

fn is_typed(types: &'static [RecordType], one: &Value, other: &Value) -> bool {
    match typed(types, one) {
        Some(shape) => is_record(shape, one, other),
        // Nothing is known of its fields but that they are a record's.
        None => is_same_parts(one, other),
    }
}

/// Whether both are the same record of the type `shape`, whose fields can be in any order. An empty
/// `vars`, `env`, or `data` is none at all.
fn is_record(shape: &'static RecordType, one: &Value, other: &Value) -> bool {
    let (Content::Table(left), Content::Table(right)) = (&one.content, &other.content) else {
        return is_same_value(one, other);
    };
    let is_nothing = |entry: &Entry| {
        let field = shape.field(&entry.key);
        let is_table =
            field.is_some_and(|field| [Kind::Templates, Kind::Data].contains(&field.kind));
        is_table
            && matches!(&entry.value.content, Content::Table(table) if table.entries.is_empty())
    };
    is_same_fields(left, right, is_nothing, |name| match shape.field(name) {
        Some(Field {
            kind: Kind::RepositoryPath,
            ..
        }) => is_same_path,
        Some(field) if !field.fields.is_empty() => is_same_parts,
        None if shape.block == Some(name) && name == "values" => {
            |one, other| is_same_list(one, other, is_same_assignment)
        }
        None if shape.block == Some(name) => {
            |one, other| is_same_list(one, other, |one, other| is_record(&CASE, one, other))
        }
        _ => is_same_value,
    })
}

/// Whether both are the same table of fields that can be in any order, such as a `trigger`.
fn is_same_parts(one: &Value, other: &Value) -> bool {
    match (&one.content, &other.content) {
        (Content::Table(one), Content::Table(other)) => {
            is_same_fields(one, other, |_| false, |_| is_same_value)
        }
        _ => is_same_value(one, other),
    }
}

/// Whether both name the same path in the same remote, as `@remote/path` or as a table.
fn is_same_path(one: &Value, other: &Value) -> bool {
    match (remote_path(one), remote_path(other)) {
        (Some(one), Some(other)) => one == other,
        _ => is_same_value(one, other),
    }
}

/// The remote that `value` names and the path in it, which is empty for all of the remote.
fn remote_path(value: &Value) -> Option<(&str, &str)> {
    match &value.content {
        Content::String(text) => {
            let reference = text.strip_prefix('@')?;
            let parts = reference.split_once('/').unwrap_or((reference, ""));
            (!parts.0.is_empty()).then_some(parts)
        }
        Content::Table(table) => {
            let text = |name| match table.get(name).map(|value| &value.content) {
                Some(Content::String(text)) => Some(text.as_str()),
                _ => None,
            };
            match table.entries.len() {
                1 => Some((text("remote")?, "")),
                2 => Some((text("remote")?, text("path")?)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether both assign the same to the same path. A `template` with nothing to evaluate is the
/// `value` it stands for. The comments of an expression do not count, and a control character in one
/// of its strings can be the escape for it.
fn is_same_assignment(one: &Value, other: &Value) -> bool {
    let (Content::Table(left), Content::Table(right)) = (&one.content, &other.content) else {
        return is_same_value(one, other);
    };
    is_same_fields(
        &plain_sources(left),
        &plain_sources(right),
        |_| false,
        |_| is_same_value,
    )
}

fn plain_sources(assignment: &Table) -> Table {
    let mut plain = assignment.clone();
    let has_value = assignment.get("value").is_some();
    for entry in &mut plain.entries {
        let Content::String(text) = &mut entry.value.content else {
            continue;
        };
        if entry.key == "expression" {
            *text = rewritten(text, |_| true).0;
        } else if entry.key == "template"
            && !has_value
            && let Some(literal) = literal_of_template(text)
        {
            *text = literal;
            entry.key = "value".to_owned();
        }
    }
    plain
}

/// Whether both list the same actions and groups. One that is only an `id` can be that string.
fn is_same_candidates(one: &Value, other: &Value) -> bool {
    let (Content::Table(left), Content::Table(right)) = (&one.content, &other.content) else {
        return is_same_value(one, other);
    };
    is_same_fields(left, right, is_without_candidates, |name| match name {
        "actions" | "groups" => |one, other| is_same_list(one, other, is_same_candidate),
        _ => is_same_value,
    })
}

fn is_same_candidate(one: &Value, other: &Value) -> bool {
    match (address(one), address(other)) {
        (Some(one), Some(other)) => one == other,
        // Neither type takes a field that has another spelling.
        _ => is_record(&CANDIDATES[0].1, one, other),
    }
}

fn address(candidate: &Value) -> Option<&str> {
    let id = match &candidate.content {
        Content::Table(table) if table.entries.len() == 1 => &table.get("id")?.content,
        content => content,
    };
    match id {
        Content::String(id) => Some(id),
        _ => None,
    }
}

/// The text of every comment of `document`, sorted, as [`Document::comments`] says.
pub(super) fn comments(document: &Document) -> Vec<String> {
    let mut found = Vec::new();
    in_table(&document.sections, &mut found);
    if let Some(Content::List(actions)) = document
        .sections
        .get("actions")
        .map(|section| &section.content)
    {
        for action in &actions.items {
            in_expressions(action, &mut found);
        }
    }
    found.sort();
    found
}

fn in_table(table: &Table, found: &mut Vec<String>) {
    for entry in &table.entries {
        in_value(&entry.value, found);
    }
    in_lines(&table.closing, found);
}

fn in_value(value: &Value, found: &mut Vec<String>) {
    let Comments { above, beside } = &value.comments;
    in_lines(above, found);
    found.extend(beside.clone());
    match &value.content {
        Content::List(list) => {
            list.items.iter().for_each(|item| in_value(item, found));
            in_lines(&list.closing, found);
        }
        Content::Table(table) => in_table(table, found),
        // The table has none of the comments in the text.
        Content::Data(Data { text, .. }) => {
            let tokens = Source::new(text).lex();
            let comments = tokens.filter(|token| token.kind() == TokenKind::Comment);
            found.extend(comments.map(|token| {
                let comment = &text[token.span().start()..token.span().end()];
                comment.trim_end().to_owned()
            }));
        }
        _ => {}
    }
}

fn in_lines(lines: &[Line], found: &mut Vec<String>) {
    found.extend(lines.iter().filter_map(|line| match line {
        Line::Blank => None,
        Line::Comment(comment) => Some(comment.clone()),
    }));
}

fn in_expressions(action: &Value, found: &mut Vec<String>) {
    let is_edit = typed(ACTIONS, action).is_some_and(|shape| shape.block == Some("values"));
    let values = action
        .content
        .as_table()
        .filter(|_| is_edit)
        .and_then(|action| action.get("values")?.content.as_list());
    for assignment in values.iter().flat_map(|values| &values.items) {
        let expression = assignment
            .content
            .as_table()
            .and_then(|assignment| assignment.get("expression"));
        if let Some(Content::String(expression)) = expression.map(|value| &value.content) {
            found.extend(rewritten(expression, |_| true).1);
        }
    }
}
