//! Write plain TOML values, and `[data]`, whose text is kept.

use toml_parser::Source;
use toml_parser::lexer::TokenKind;

use super::dotted::dotted;
use super::layout::{Item, Node};
use super::{MAX_BRACKETS, MAX_TOML_KEY_PARTS, WriteError, quote};
use crate::document::{Content, Data, Value};
use crate::manifest::{OPENER, as_template};
use crate::path::FieldPath;

/// What a string of plain TOML values means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Strings {
    /// Its text and nothing more, as in all data.
    Plain,
    /// In double quotes, text in which `${` is escaped, as in an `edit-config` block.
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
            return Node::List(list.items.iter().map(item).collect(), list.closing.clone());
        }
        Content::Table(table) | Content::Data(Data { table, .. }) => {
            let mut fields = Vec::new();
            for entry in &table.entries {
                let goes_on =
                    |key: &[String], _: &Value| is_dotted && key.len() < MAX_TOML_KEY_PARTS;
                let key = vec![entry.key.clone()];
                dotted(key, entry.value.clone(), &goes_on, &mut fields);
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

/// The text of `[data]`, which starts with its first header or with what is above that, with its
/// lines ended alike and each header at the left margin. The comments above the first header are at
/// the margin too, since an indented one would belong to the record before it.
pub(super) fn tidy(text: &str) -> String {
    let mut written = String::new();
    let mut depth = 0_usize;
    let mut starts_line = true;
    let mut has_header = false;
    for token in Source::new(text).lex() {
        let kind = token.kind();
        let raw = &text[token.span().start()..token.span().end()];
        let is_header = kind == TokenKind::LeftSquareBracket && starts_line && depth == 0;
        let is_above = kind == TokenKind::Comment && !has_header;
        if is_header || is_above || kind == TokenKind::Newline {
            written.truncate(written.trim_end_matches([' ', '\t']).len());
        }
        has_header |= is_header;
        written.push_str(match kind {
            TokenKind::Newline => "\n",
            TokenKind::Comment => raw.trim_end(),
            _ => raw,
        });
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
    written.push('\n');
    written
}
