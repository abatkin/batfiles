//! How deep a value nests. Reading, converting, reading into a type, and dropping one all recurse.

use std::ops::Range;

use toml_parser::Source;
use toml_parser::lexer::TokenKind;

use crate::document::{Content, Document, Table, Value};
use crate::records::DATA;
use crate::syntax::SyntaxError;

/// How many arrays and tables a value of data, or one that `edit-config` assigns, may nest.
const MAX_DEPTH: usize = 128;

/// The most arrays and tables that a manifest puts around such a value on one line, as in
/// `actions = [{ values = [{ value = … }] }]`.
const MAX_AROUND: usize = 4;

/// Refuse `document` if an entry of its data or of an inclusion's, or a literal that `edit-config`
/// assigns, nests more than [`MAX_DEPTH`] arrays and tables, however they are written.
pub(crate) fn check(document: &Document) -> Result<(), SyntaxError> {
    check_data(document.sections.get(DATA))?;
    for action in items(document.sections.get("actions")) {
        let Some(action) = action.content.as_table() else {
            continue;
        };
        check_data(action.get(DATA))?;
        for assignment in items(action.get("values")) {
            if let Some(assignment) = assignment.content.as_table()
                && let Some(literal) = assignment.entry("value")
            {
                check_value(&literal.value, literal.key_span.as_ref())?;
            }
        }
    }
    Ok(())
}

fn items(value: Option<&Value>) -> &[Value] {
    value
        .and_then(|value| value.content.as_list())
        .map_or(&[], |list| &list.items)
}

fn check_data(data: Option<&Value>) -> Result<(), SyntaxError> {
    match data.and_then(|data| data.content.as_table()) {
        Some(table) => check_entries(table),
        None => Ok(()),
    }
}

/// Refuse `table` if one of its entries, which are values each on its own, nests too deep.
pub(crate) fn check_entries(table: &Table) -> Result<(), SyntaxError> {
    for entry in &table.entries {
        check_value(&entry.value, entry.key_span.as_ref())?;
    }
    Ok(())
}

/// Refuse `value`, whose key is at `key`, at the first array or table in it that is too deep.
fn check_value(value: &Value, key: Option<&Range<usize>>) -> Result<(), SyntaxError> {
    let mut pending = vec![(value, 1, key)];
    while let Some((value, depth, place)) = pending.pop() {
        let place = place.or(value.span.as_ref());
        let first = pending.len();
        match &value.content {
            Content::List(list) => {
                let items = list.items.iter();
                pending.extend(items.map(|item| (item, depth + 1, item.span.as_ref().or(place))));
            }
            Content::Table(table) => {
                let entries = table.entries.iter();
                pending.extend(entries.map(|entry| {
                    let key = entry.key_span.as_ref();
                    (&entry.value, depth + 1, key.or(place))
                }));
            }
            _ => continue,
        }
        if depth > MAX_DEPTH {
            return Err(too_deep(place.cloned().unwrap_or_default()));
        }
        // The last is taken next, and the first one written is to be.
        pending[first..].reverse();
    }
    Ok(())
}

fn too_deep(span: Range<usize>) -> SyntaxError {
    SyntaxError::new(
        span,
        format!("a value cannot nest more than {MAX_DEPTH} arrays and tables"),
    )
}

/// Refuse TOML that nests so deep that parsing it could overflow the stack, whatever is in it and
/// whether or not it is valid. Call this before giving `toml_edit` text from a file: its own
/// limits on brackets and on the parts of one key do not bound the two together. Text that passes
/// can still nest somewhat deeper than a value may.
pub fn guard(text: &str) -> Result<(), SyntaxError> {
    // This counts the brackets and dotted keys around each place in the text. That is never more
    // than `MAX_AROUND` past the depth that `check` finds, so it refuses nothing that would pass
    // there. It can be less, by one for each array of tables that a header leads through, and a
    // header has no more of those than a key has parts.

    /// The line or the brackets that a key is in.
    struct Level {
        /// The dots of the key being read or assigned to, each a table of its own.
        dots: usize,
        is_key: bool,
        /// Whether it is an array, which has no keys: the dots in one are those of numbers.
        is_array: bool,
    }
    let within = |is_array: bool| Level {
        dots: 0,
        is_key: !is_array,
        is_array,
    };
    let mut levels = vec![within(false)];
    let mut header = 0;
    let mut depth = 0;
    let mut starts_line = true;
    let mut is_header = false;
    for token in Source::new(text).lex() {
        let is_line = levels.len() == 1;
        let kind = token.kind();
        if is_line && starts_line && kind == TokenKind::LeftSquareBracket {
            is_header = true;
            depth -= header;
            header = 0;
        }
        starts_line = kind == TokenKind::Newline || starts_line && kind == TokenKind::Whitespace;
        let Some(level) = levels.last_mut() else {
            break;
        };
        match kind {
            TokenKind::Newline if is_line => {
                depth -= level.dots;
                *level = within(false);
                is_header = false;
            }
            TokenKind::Dot if is_header => {
                header += 1;
                depth += 1;
            }
            _ if is_header => {}
            TokenKind::Dot if level.is_key => {
                level.dots += 1;
                depth += 1;
            }
            TokenKind::Equals => level.is_key = false,
            TokenKind::Comma if !is_line => {
                depth -= level.dots;
                *level = within(level.is_array);
            }
            TokenKind::LeftSquareBracket | TokenKind::LeftCurlyBracket => {
                levels.push(within(kind == TokenKind::LeftSquareBracket));
                depth += 1;
            }
            TokenKind::RightSquareBracket | TokenKind::RightCurlyBracket if !is_line => {
                depth -= level.dots + 1;
                levels.pop();
            }
            _ => {}
        }
        if depth > MAX_DEPTH + MAX_AROUND {
            return Err(too_deep(token.span().start()..token.span().end()));
        }
    }
    Ok(())
}
