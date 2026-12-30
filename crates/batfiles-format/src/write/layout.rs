//! Lay out a value whose text is decided: on the rest of a line if it fits, and otherwise with each
//! item of a list on a line of its own.

use super::{Output, unspaced};
use crate::document::{Comments, Line};

/// How much further each line inside brackets is indented.
pub(super) const INDENT: usize = 2;

/// A value as written.
pub(super) enum Node {
    /// Text that is never split, though it can have line breaks of its own.
    Text(String),
    List(ListNode),
    Table(Vec<(String, Item)>, Vec<Line>),
}

pub(super) struct ListNode {
    pub items: Vec<Item>,
    /// The lines after the last item.
    pub closing: Vec<Line>,
    /// Whether each item has a line even if they all fit on one.
    pub is_block: bool,
}

/// A value within another, with its comments.
pub(super) struct Item {
    pub node: Node,
    pub comments: Comments,
}

/// How many columns `text` takes.
pub(super) fn columns(text: &str) -> usize {
    text.chars().count()
}

/// Whether there is more than blank lines among `comments`.
pub(super) fn has_comment(comments: &Comments) -> bool {
    comments.beside.is_some() || !unspaced(&comments.above).is_empty()
}

impl Node {
    /// The value on one line, if that loses no comment and splits no text.
    pub fn one_line(&self) -> Option<String> {
        let within = |item: &Item| match has_comment(&item.comments) {
            true => None,
            false => item.node.one_line(),
        };
        match self {
            Self::Text(text) => (!text.contains('\n')).then(|| text.clone()),
            Self::List(list) => {
                let is_whole = unspaced(&list.closing).is_empty();
                if !is_whole || list.is_block && !list.items.is_empty() {
                    return None;
                }
                let items: Option<Vec<String>> = list.items.iter().map(within).collect();
                Some(format!("[{}]", items?.join(", ")))
            }
            Self::Table(_, closing) if !unspaced(closing).is_empty() => None,
            Self::Table(fields, _) if fields.is_empty() => Some("{}".to_owned()),
            Self::Table(fields, _) => {
                let fields: Option<Vec<String>> = fields
                    .iter()
                    .map(|(key, item)| Some(format!("{key} = {}", within(item)?)))
                    .collect();
                Some(format!("{{ {} }}", fields?.join(", ")))
            }
        }
    }

    /// How many brackets and braces are within one another here.
    pub fn brackets(&self) -> usize {
        let deepest = match self {
            Self::Text(_) => return 0,
            Self::List(list) => list.items.iter().map(|item| item.node.brackets()).max(),
            Self::Table(fields, _) => fields.iter().map(|(_, item)| item.node.brackets()).max(),
        };
        1 + deepest.unwrap_or(0)
    }

    /// The value where a line indented by `indent` has already `column` columns, and `after` more
    /// come after the value.
    pub fn laid_out(&self, indent: usize, column: usize, after: usize, width: usize) -> String {
        let has_items = match self {
            Self::Text(_) => false,
            Self::List(list) => !list.items.is_empty(),
            Self::Table(fields, _) => !fields.is_empty(),
        };
        if let Some(line) = self.one_line()
            && (!has_items || column + columns(&line) + after <= width)
        {
            return line;
        }
        let mut output = Output::default();
        match self {
            Self::Text(text) => return text.clone(),
            Self::List(ListNode { items, closing, .. }) => {
                output.line(0, "[", None);
                let items = items.iter().map(|item| ("", item));
                within(&mut output, items, closing, indent, width);
                output.text.push(']');
            }
            Self::Table(fields, closing) => {
                let is_plain = unspaced(closing).is_empty()
                    && fields.iter().all(|(_, item)| !has_comment(&item.comments));
                if is_plain {
                    return on_one_line(fields, indent, column, after, width);
                }
                output.line(0, "{", None);
                let fields = fields.iter().map(|(key, item)| (key.as_str(), item));
                within(&mut output, fields, closing, indent, width);
                output.text.push('}');
            }
        }
        output.text
    }
}

/// Write a line for each of `items`, with its key if it has one, and the lines of `closing`, up to
/// the closing bracket.
fn within<'n>(
    output: &mut Output,
    items: impl Iterator<Item = (&'n str, &'n Item)>,
    closing: &[Line],
    indent: usize,
    width: usize,
) {
    let inner = indent + INDENT;
    let mut is_first = true;
    let mut lines = |output: &mut Output, lines: &[Line]| {
        // A blank line right after the bracket separates nothing.
        let lines = if is_first { unspaced(lines) } else { lines };
        is_first = false;
        output.lines(lines, inner);
    };
    for (key, item) in items {
        lines(output, &item.comments.above);
        let mut line = match key {
            "" => String::new(),
            key => format!("{key} = "),
        };
        let column = inner + columns(&line);
        line.push_str(&item.node.laid_out(inner, column, 1, width));
        line.push(',');
        output.line(inner, &line, item.comments.beside.as_deref());
    }
    let last = closing.iter().rposition(|line| *line != Line::Blank);
    lines(output, &closing[..last.map_or(0, |last| last + 1)]);
    output.text.extend(std::iter::repeat_n(' ', indent));
}

/// A table whose fields have no comments, of which only the lists are split.
fn on_one_line(
    fields: &[(String, Item)],
    indent: usize,
    column: usize,
    after: usize,
    width: usize,
) -> String {
    let mut text = "{ ".to_owned();
    for (index, (key, item)) in fields.iter().enumerate() {
        let is_last = index + 1 == fields.len();
        text.push_str(key);
        text.push_str(" = ");
        let at = match text.rsplit_once('\n') {
            Some((_, line)) => columns(line),
            None => column + columns(&text),
        };
        let after = if is_last { after + 2 } else { 1 };
        text.push_str(&item.node.laid_out(indent, at, after, width));
        text.push_str(if is_last { " }" } else { ", " });
    }
    text
}
