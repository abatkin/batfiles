//! Write values between brackets, and add entries to an object written between braces: JSON,
//! YAML flow collections, and TOML inline tables, which differ only in their [`Notation`].

use super::document::{
    Edits, Entry, Kind, Node, float, indentation, line_start, newline_near, starts_line,
};
use crate::manifest::data::DataValue;

/// How one format writes values between brackets.
pub(super) struct Notation {
    pub key: fn(&str) -> String,
    pub string: fn(&str) -> String,
    /// What separates a key from its value, spaces included.
    pub assign: &'static str,
    /// What separates two items on one line.
    pub comma: &'static str,
    /// What pads the braces of an object on one line.
    pub padding: &'static str,
    /// What starts a comment that runs to the end of its line.
    pub line_comment: &'static str,
    /// Whether `/* */` is a comment.
    pub block_comments: bool,
    /// Whether an object may be written over several lines.
    pub tall_objects: bool,
    /// Whether the last item of a list written over several lines is followed by a comma.
    pub trailing_comma: bool,
}

/// How to lay a collection out.
#[derive(Clone, Copy)]
pub(super) enum Shape<'a> {
    /// On one line.
    Wide,
    /// One item to a line. Empty collections stay on one.
    Tall {
        /// What the line the collection starts on is indented by.
        indent: &'a str,
        /// What each level adds.
        unit: &'a str,
        newline: &'static str,
    },
}

impl Notation {
    pub fn value(&self, value: &DataValue, shape: Shape<'_>) -> String {
        match value {
            DataValue::String(text) => (self.string)(text),
            DataValue::Boolean(boolean) => boolean.to_string(),
            DataValue::Integer(integer) => integer.to_string(),
            DataValue::Float(value) => float(*value),
            DataValue::List(items) => self.collection(
                ["[", "]"],
                "",
                items,
                shape,
                self.trailing_comma,
                |item, shape| self.value(item, shape),
            ),
            DataValue::Dictionary(entries) => {
                let shape = match self.tall_objects {
                    true => shape,
                    false => Shape::Wide,
                };
                let entries: Vec<_> = entries.iter().collect();
                self.collection(
                    ["{", "}"],
                    self.padding,
                    &entries,
                    shape,
                    false,
                    |(key, value), shape| self.entry(key, value, shape),
                )
            }
        }
    }

    /// `key` and `value` as an object holds them.
    pub fn entry(&self, key: &str, value: &DataValue, shape: Shape<'_>) -> String {
        format!(
            "{}{}{}",
            (self.key)(key),
            self.assign,
            self.value(value, shape)
        )
    }

    fn collection<T>(
        &self,
        [open, close]: [&str; 2],
        padding: &str,
        items: &[T],
        shape: Shape<'_>,
        trailing_comma: bool,
        write: impl Fn(&T, Shape<'_>) -> String,
    ) -> String {
        if items.is_empty() {
            return format!("{open}{close}");
        }
        let Shape::Tall {
            indent,
            unit,
            newline,
        } = shape
        else {
            let items: Vec<String> = items.iter().map(|item| write(item, Shape::Wide)).collect();
            return format!("{open}{padding}{}{padding}{close}", items.join(self.comma));
        };
        let inner = format!("{indent}{unit}");
        let shape = Shape::Tall {
            indent: &inner,
            unit,
            newline,
        };
        let items: Vec<String> = items
            .iter()
            .map(|item| format!("{newline}{inner}{}", write(item, shape)))
            .collect();
        let last = if trailing_comma { "," } else { "" };
        format!("{open}{}{last}{newline}{indent}{close}", items.join(","))
    }

    /// Put `entries` at the end of `object`, laid out like its last entry. Those of an empty
    /// object go one to a line if it already spans lines or `spread` says so, each level indented
    /// by `unit`.
    pub fn insert(
        &self,
        text: &str,
        object: &Node,
        entries: &[(String, DataValue)],
        unit: &str,
        spread: bool,
        edits: &mut Edits,
    ) {
        let Kind::Map(existing) = &object.kind else {
            unreachable!("entries are added to an object");
        };
        let close = object.span.end - 1;
        let newline = newline_near(text, object.span.start);
        let Some(last) = existing.last() else {
            let gap = self.gap(text, object.span.start + 1, close);
            let outer = indentation(text, object.span.start);
            if !spread && !text[object.span.clone()].contains('\n') {
                let lead = if gap.comment.is_some() {
                    " "
                } else {
                    self.padding
                };
                let written = self.entries(entries, Shape::Wide).join(self.comma);
                edits.replace(gap.end..close, format!("{lead}{written}{}", self.padding));
                return;
            }
            let indent = format!("{outer}{unit}");
            let shape = Shape::Tall {
                indent: &indent,
                unit,
                newline,
            };
            let lines: Vec<String> = self
                .entries(entries, shape)
                .into_iter()
                .map(|entry| format!("{newline}{indent}{entry}"))
                .collect();
            let lines = lines.join(",");
            match text[gap.end..close].contains('\n') {
                true => edits.insert(gap.end, lines),
                false => edits.replace(gap.end..close, format!("{lines}{newline}{outer}")),
            }
            return;
        };

        let value_end = last.value.span.end;
        let gap = self.gap(text, value_end, close);
        let tall = starts_line(text, last.key_span.start);
        // An entry on the line of a comment that ends with it would be part of the comment.
        let own_line = tall || gap.comment == Some(Comment::Line);
        let indent = indentation(text, last.key_span.start);
        let shape = match tall {
            true => Shape::Tall {
                indent,
                unit,
                newline,
            },
            false => Shape::Wide,
        };
        let lead = match own_line {
            true => format!("{newline}{indent}"),
            false => self.space_after_comma(text, existing).to_owned(),
        };
        let written: Vec<String> = self
            .entries(entries, shape)
            .into_iter()
            .map(|entry| format!("{lead}{entry}"))
            .collect();
        match gap.comma {
            true => edits.insert(gap.end, format!("{},", written.join(","))),
            false => {
                edits.insert(value_end, ",");
                edits.insert(gap.end, written.join(","));
            }
        }
    }

    fn entries(&self, entries: &[(String, DataValue)], shape: Shape<'_>) -> Vec<String> {
        entries
            .iter()
            .map(|(key, value)| self.entry(key, value, shape))
            .collect()
    }

    /// What an object on one line puts after a comma.
    fn space_after_comma(&self, text: &str, entries: &[Entry]) -> &'static str {
        match entries {
            [.., before, last] => {
                let between = &text[before.value.span.end..last.key_span.start];
                match between.ends_with(',') {
                    true => "",
                    false => " ",
                }
            }
            _ => &self.comma[1..],
        }
    }

    /// What `text` holds between the last value of a collection, or its opening bracket, at
    /// `start`, and its closing one at `close`.
    fn gap(&self, text: &str, start: usize, close: usize) -> Gap {
        let mut gap = Gap {
            comma: false,
            comment: None,
            end: start,
        };
        let mut at = start;
        while at < close {
            let rest = &text[at..close];
            let (length, comment) = if rest.starts_with(self.line_comment) {
                let length = rest.find(['\r', '\n']).unwrap_or(rest.len());
                (length, Some(Comment::Line))
            } else if self.block_comments && rest.starts_with("/*") {
                let length = rest.find("*/").map_or(rest.len(), |end| end + 2);
                (length, Some(Comment::Block))
            } else {
                let next = rest.chars().next().map_or(1, char::len_utf8);
                (next, None)
            };
            at += length;
            if comment.is_some() || rest.starts_with(',') {
                gap.comma |= comment.is_none();
                gap.comment = comment.or(gap.comment);
                gap.end = at;
            }
        }
        gap
    }

    /// Where the collection whose last value, or opening bracket, ends at `start` is closed by
    /// `bracket`: the offset of that bracket.
    pub fn closing(&self, text: &str, start: usize, bracket: char) -> Option<usize> {
        let mut at = start;
        loop {
            let rest = &text[at..];
            if rest.starts_with(self.line_comment) {
                at += rest.find('\n')?;
                continue;
            }
            let next = rest.chars().next()?;
            if next == bracket {
                return Some(at);
            }
            at += next.len_utf8();
        }
    }
}

/// What comes after the last value of a collection.
struct Gap {
    /// Whether a comma follows the value.
    comma: bool,
    /// The kind of the last comment.
    comment: Option<Comment>,
    /// Where the last comma or comment ends, or the gap's start if it has neither.
    end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Comment {
    Line,
    Block,
}

/// What each level of an object or list written over several lines is indented by, going by its
/// first item to start a line, or `None` if none does.
pub(super) fn unit_of<'a>(text: &'a str, node: &Node) -> Option<&'a str> {
    let first = match &node.kind {
        Kind::Map(entries) => entries.first()?.key_span.start,
        Kind::List(items) => items.first()?.span.start,
        Kind::Scalar(_) | Kind::Opaque => return None,
    };
    let inner = &text[line_start(text, first)..first];
    let outer = indentation(text, node.span.start);
    let unit = inner.strip_prefix(outer)?;
    let indents = !unit.is_empty() && unit.chars().all(|c| matches!(c, ' ' | '\t'));
    (indents && node.span.start < line_start(text, first)).then_some(unit)
}

/// The shape of a collection that goes in place of `old`, the value of an entry whose key is at
/// `key`: that of a filled collection it replaces, or else over several lines where the entry has
/// a line of its own and `spread` allows it. Without a `unit` to fall back on, a collection whose
/// own cannot be told goes on one line.
pub(super) fn shape_replacing<'a>(
    text: &'a str,
    key: usize,
    old: &Node,
    unit: Option<&'a str>,
    spread: bool,
) -> Shape<'a> {
    let tall = match old.is_filled_collection() {
        true => text[old.span.clone()].contains('\n'),
        false => spread && starts_line(text, key),
    };
    match unit_of(text, old).or(unit) {
        Some(unit) if tall => Shape::Tall {
            indent: indentation(text, old.span.start),
            unit,
            newline: newline_near(text, old.span.start),
        },
        _ => Shape::Wide,
    }
}

/// `text` between double quotes, with the escapes JSON, TOML, and YAML all read alike. `escape`
/// writes any other character that cannot stand for itself, or `None` for one that can.
pub(super) fn double_quoted(text: &str, escape: fn(char) -> Option<String>) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            _ => match escape(character) {
                Some(escaped) => quoted.push_str(&escaped),
                None => quoted.push(character),
            },
        }
    }
    quoted.push('"');
    quoted
}
