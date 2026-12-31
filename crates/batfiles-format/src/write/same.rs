//! Whether two documents say the same, and which comments one has. A caller checks a rewrite with
//! these, so they read the documents as they are and share nothing with the writer.

use toml_parser::Source;
use toml_parser::lexer::TokenKind;

use crate::document::{Comments, Content, Data, Document, Line, Table, Value};

/// Whether both tables have the same fields in the same order, whatever comments they have.
pub(super) fn is_same_table(one: &Table, other: &Table) -> bool {
    one.entries.len() == other.entries.len()
        && one
            .entries
            .iter()
            .zip(&other.entries)
            .all(|(one, other)| one.key == other.key && is_same_value(&one.value, &other.value))
}

/// Whether both hold the same, with the same type and order at every depth.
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
        (left, right) => match (left.as_table(), right.as_table()) {
            (Some(one), Some(other)) => is_same_table(one, other),
            _ => left == right,
        },
    }
}

/// The text of every comment of `document`, sorted, as [`Document::comments`] says.
pub(super) fn comments(document: &Document) -> Vec<String> {
    let mut found = Vec::new();
    in_table(&document.sections, &mut found);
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
