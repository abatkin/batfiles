//! Write `[data]`, which is the same plain TOML in either format. Its text is kept, except for
//! what only a TOML manifest can write before its first header.

use toml_parser::Source;
use toml_parser::lexer::TokenKind;

use super::canonical::{dotted, lift_first, paragraphs_before, settle};
use super::layout::{Item, ListNode, Node};
use super::toml::Statements;
use super::{MAX_BRACKETS, MAX_KEY_PARTS, Output, WriteError, notes, quote, unspaced};
use crate::document::{Content, Data, Table, Value};
use crate::lines::line_around;
use crate::native::{BYTE_ORDER_MARK, OPENER, as_template};
use crate::path::FieldPath;
use crate::records::DATA;
use crate::toml;

/// What a string of plain TOML values means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Strings {
    /// Its text and nothing more, as in all data.
    Plain,
    /// In double quotes, text in which `${` is escaped, as in a native `edit-config` block.
    Escaped,
}

/// `value`, at `path`, as TOML.
pub(super) fn literal(
    value: &Value,
    strings: Strings,
    path: &FieldPath,
) -> Result<Node, WriteError> {
    // Dotted keys take fewer brackets, but say less about what is in what.
    for is_dotted in [false, true] {
        let node = node(value, strings, is_dotted);
        if node.brackets() <= MAX_BRACKETS {
            return Ok(node);
        }
    }
    Err(WriteError::new(
        path,
        format!(
            "this value nests more than {MAX_BRACKETS} arrays and tables where each has brackets of \
             its own, which is more than can be read"
        ),
    ))
}

fn node(value: &Value, strings: Strings, is_dotted: bool) -> Node {
    let item = |value: &Value| Item {
        node: node(value, strings, is_dotted),
        comments: value.comments.clone(),
    };
    Node::Text(match &value.content {
        Content::String(text) => string(text, strings),
        Content::Integer(integer) => integer.to_string(),
        Content::Float(float) if float.is_nan() => "nan".to_owned(),
        Content::Float(float) => format!("{float:?}"),
        Content::Boolean(boolean) => boolean.to_string(),
        Content::Datetime(datetime) => datetime.to_string(),
        Content::List(list) => {
            return Node::List(ListNode {
                items: list.items.iter().map(item).collect(),
                closing: list.closing.clone(),
                is_block: false,
            });
        }
        Content::Table(table) | Content::Data(Data { table, .. }) => {
            let mut fields = Vec::new();
            for entry in &table.entries {
                let goes_on = |key: &[String], _: &Value| is_dotted && key.len() < MAX_KEY_PARTS;
                let key = vec![entry.key.clone()];
                let mut value = entry.value.clone();
                if is_dotted {
                    settle(&mut value);
                }
                dotted(key, value, &goes_on, &mut fields);
            }
            let fields = fields
                .iter()
                .map(|field| (quote::dotted_key(&field.key), item(&field.value)));
            return Node::Table(fields.collect(), table.closing.clone());
        }
    })
}

fn string(text: &str, strings: Strings) -> String {
    match strings {
        Strings::Escaped if text.contains(OPENER) => {
            quote::single(text).unwrap_or_else(|| quote::double(&as_template(text)))
        }
        _ => quote::string(text),
    }
}

/// Write the section that `value` holds, which starts with a header.
pub(super) fn section(
    output: &mut Output,
    value: &Value,
    data: &Data,
    width: usize,
) -> Result<(), WriteError> {
    output.blank();
    output.lines(unspaced(&value.comments.above), 0);
    let text = data.text.trim_start_matches(BYTE_ORDER_MARK);
    let (first, headed) = text.split_at(first_header(text));
    let rest = match toml::read_data(first) {
        Ok(first) if first.sections.get(DATA).is_some() => {
            fields(output, first.sections, !headed.is_empty(), width)?;
            headed
        }
        _ => text,
    };
    output.text.push_str(&tidy(rest));
    Ok(())
}

/// Write the data of `sections`, which has no header, under one.
fn fields(
    output: &mut Output,
    mut sections: Table,
    goes_on: bool,
    width: usize,
) -> Result<(), WriteError> {
    let Some(data) = sections.get_mut(DATA) else {
        return Ok(());
    };
    let comments = std::mem::take(&mut data.comments);
    let mut above = comments.above;
    let Content::Table(table) = &mut data.content else {
        return Ok(());
    };
    for entry in &mut table.entries {
        settle(&mut entry.value);
        lift_first(&mut entry.value);
    }
    if let Some(first) = table.entries.first_mut() {
        above.extend(paragraphs_before(&mut first.value.comments.above));
    }
    output.lines(unspaced(&above), 0);
    output.line(0, &format!("[{DATA}]"), comments.beside.as_deref());
    let path = FieldPath::default().key(DATA);
    let statements = Statements {
        width,
        path: &path,
        // A header below can add to a table that has dotted keys, and not to an inline one.
        is_dotted: goes_on,
    };
    statements.write_all(output, &table.entries)?;
    // These are read as what is above the next header.
    let closing = [notes(&table.closing), notes(&sections.closing)].concat();
    if !closing.is_empty() {
        output.blank();
        output.lines(&closing, 0);
    }
    Ok(())
}

/// Where the line with the first header of `text` starts, or its end if it has none.
fn first_header(text: &str) -> usize {
    let mut depth = 0_usize;
    let mut starts_line = true;
    for token in Source::new(text).lex() {
        let kind = token.kind();
        match kind {
            TokenKind::LeftSquareBracket if starts_line && depth == 0 => {
                return line_around(text, token.span().start()).0;
            }
            TokenKind::LeftSquareBracket | TokenKind::LeftCurlyBracket => depth += 1,
            TokenKind::RightSquareBracket | TokenKind::RightCurlyBracket => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
        starts_line = kind == TokenKind::Newline || starts_line && kind == TokenKind::Whitespace;
    }
    text.len()
}

/// `text`, which starts with a header or with what is above one, with its lines ended alike, and
/// each header at the left margin with no quotes around the section's name, as the native format
/// needs them. The comments above the first header are at the margin too, since an indented one
/// would belong to the native record before it.
fn tidy(text: &str) -> String {
    let mut written = String::new();
    let mut depth = 0_usize;
    let mut starts_line = true;
    let mut is_name = false;
    let mut has_header = false;
    for token in Source::new(text).lex() {
        let kind = token.kind();
        let raw = &text[token.span().start()..token.span().end()];
        let is_header = kind == TokenKind::LeftSquareBracket && starts_line && depth == 0;
        if is_header || kind == TokenKind::Comment && !has_header {
            // Any indentation is on this line alone.
            written.truncate(written.trim_end_matches([' ', '\t']).len());
        }
        if is_header {
            is_name = true;
            has_header = true;
        }
        match kind {
            TokenKind::Newline => {
                written.truncate(written.trim_end_matches([' ', '\t']).len());
                written.push('\n');
            }
            TokenKind::Comment => written.push_str(raw.trim_end()),
            TokenKind::LeftSquareBracket | TokenKind::Whitespace if is_name => {
                written.push_str(raw.trim());
            }
            _ if is_name => {
                written.push_str(DATA);
                is_name = false;
            }
            _ => written.push_str(raw),
        }
        match kind {
            TokenKind::LeftSquareBracket | TokenKind::LeftCurlyBracket => depth += 1,
            TokenKind::RightSquareBracket | TokenKind::RightCurlyBracket => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
        starts_line = kind == TokenKind::Newline || starts_line && kind == TokenKind::Whitespace;
    }
    let start = written.len() - written.trim_start().len();
    written.replace_range(..start, "");
    written.truncate(written.trim_end().len());
    if !written.is_empty() {
        written.push('\n');
    }
    written
}
