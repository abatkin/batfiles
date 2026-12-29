//! Read a native manifest into a [`Document`]: its sections, and what is in each.

mod block;
mod quoted;
mod record;
mod text;

use std::ops::Range;

use toml_parser::Source;
use toml_parser::lexer::TokenKind;

use self::text::{KeyPart, Reader};
use crate::document::{Content, Document, Entry, List, Table};
use crate::records::{DATA, SECTIONS};
use crate::syntax::SyntaxError;
use crate::toml;

/// The byte order mark a file may start with.
const BYTE_ORDER_MARK: &str = "\u{feff}";

/// The section whose records are a list. Every other one is a table.
const ACTIONS: &str = "actions";

pub(crate) fn read(text: &str) -> Result<Document, SyntaxError> {
    check_characters(text)?;
    let mut reader = Reader::new(text);
    if text.starts_with(BYTE_ORDER_MARK) {
        reader.at = BYTE_ORDER_MARK.len();
    }
    reader.document()
}

/// Refuse the control characters that TOML does, so that either format can hold any text.
fn check_characters(text: &str) -> Result<(), SyntaxError> {
    let refused = text.char_indices().find(|(at, character)| match character {
        '\t' | '\n' => false,
        '\r' => !text[at + 1..].starts_with('\n'),
        character => character.is_ascii_control(),
    });
    let Some((at, character)) = refused else {
        return Ok(());
    };
    let code = u32::from(character);
    Err(SyntaxError::new(
        at..at + 1,
        format!(
            "a manifest cannot hold the control character U+{code:04X}: write it as \
             `\\u{code:04X}` in double quotes"
        ),
    ))
}

/// The name in `line` if it is the header of a section other than `[data]`, whose tables may hold
/// arrays that look like one but for the quotes.
fn other_section(line: &str) -> Option<&str> {
    let (name, rest) = line.strip_prefix('[')?.split_once(']')?;
    let name = name.trim();
    let rest = rest.trim();
    let is_header = rest.is_empty() || rest.starts_with('#');
    (is_header && name != DATA && SECTIONS.contains(&name)).then_some(name)
}

impl Reader<'_> {
    fn document(mut self) -> Result<Document, SyntaxError> {
        let mut sections = Table::default();
        loop {
            let above_at = self.at;
            let above = self.lines();
            let is_indented = !self.space().is_empty();
            if self.next().is_none() {
                sections.closing = above;
                return Ok(Document { sections });
            }
            if is_indented {
                return Err(SyntaxError::new(
                    self.word(),
                    "is this line indented by mistake? no record above it goes on here, and a \
                     record or section starts at the left margin",
                ));
            }
            if self.next() != Some('[') {
                match sections.entries.last_mut() {
                    Some(section) => self.record(section, above)?,
                    None => return Err(self.outside_sections()),
                }
                continue;
            }
            let mut section = self.header()?;
            if let Some(first) = sections.entry(&section.key) {
                return Err(SyntaxError {
                    first: first.key_span.clone(),
                    ..SyntaxError::new(
                        section.key_span.unwrap_or_default(),
                        format!(
                            "`[{0}]` is already a section: put all of `[{0}]` in one place",
                            section.key
                        ),
                    )
                });
            }
            if section.key == DATA {
                section = self.data(above_at)?;
            } else {
                section.value.comments.above = above;
                self.end_line();
            }
            sections.entries.push(section);
        }
    }

    /// The section whose header is here, with nothing in it, passing nothing.
    fn header(&self) -> Result<Entry, SyntaxError> {
        let span = self.at..self.at + self.line().trim_end().len();
        let refused = |message: String| Err(SyntaxError::new(span.clone(), message));
        let Some(mut section) = toml::read_part(self.text, span.clone())
            .ok()
            .and_then(|document| document.sections.entries.into_iter().next())
        else {
            return refused(
                "a section starts with its name in brackets, on a line of its own, such as \
                 `[actions]`"
                    .to_owned(),
            );
        };
        let name = section.key.as_str();
        if name == DATA {
            return Ok(section);
        }
        if !SECTIONS.contains(&name) {
            return refused(format!(
                "there is no `{name}` section: a manifest has `[{}]`",
                SECTIONS.join("]`, `[")
            ));
        }
        let inner = match &section.value.content {
            Content::Table(table) => table.entries.first().map(|entry| entry.key.as_str()),
            _ => None,
        };
        let is_plain = matches!(section.value.content, Content::Table(_)) && inner.is_none();
        if !is_plain {
            return refused(format!(
                "this is how TOML starts a record: write `[{name}]` once, and below it {}",
                example(name, inner)
            ));
        }
        if name == ACTIONS {
            section.value.content = Content::List(List::default());
        }
        Ok(section)
    }

    /// Pass the data whose first header is here, and return it with the lines from `above_at`.
    fn data(&mut self, above_at: usize) -> Result<Entry, SyntaxError> {
        let mut end = self.at;
        let mut starts_line = true;
        for token in Source::new(self.rest()).lex() {
            let at = self.at + token.span().start();
            if starts_line {
                let line = self.text[at..].split('\n').next().unwrap_or_default();
                let unindented = line.trim_start_matches([' ', '\t']);
                if let Some(name) = other_section(unindented) {
                    let indent = line.len() - unindented.len();
                    if indent == 0 {
                        break;
                    }
                    return Err(SyntaxError::new(
                        at + indent..at + line.trim_end().len(),
                        format!(
                            "is this line indented by mistake? `[{name}]` starts a section only \
                             at the left margin"
                        ),
                    ));
                }
            }
            starts_line = token.kind() == TokenKind::Newline;
            if !matches!(
                token.kind(),
                TokenKind::Newline | TokenKind::Whitespace | TokenKind::Comment | TokenKind::Eof
            ) {
                end = self.at + token.span().end();
            }
        }
        self.at = end;
        self.end_line();
        let part = above_at..self.at;
        let document = toml::read_part(self.text, part.clone())?;
        let mut data = None;
        for entry in document.sections.entries {
            if entry.key != DATA {
                return Err(SyntaxError::new(
                    entry.key_span.unwrap_or_default(),
                    format!(
                        "`{0}` is neither a section nor part of `[data]`, whose tables are \
                         written `[data.{0}]`",
                        entry.key
                    ),
                ));
            }
            data = Some(entry);
        }
        data.ok_or_else(|| SyntaxError::new(part, "this holds no data"))
    }

    /// What is wrong with the line here, which no section comes before.
    fn outside_sections(&self) -> SyntaxError {
        if let Some((parts, equals, _)) = self.assigned_key() {
            return match parts[0].name == DATA {
                true => self.root_data(&parts, equals),
                false => SyntaxError::new(
                    self.at..equals + 1,
                    "this is a TOML assignment outside any section: start a section first, such \
                     as `[vars]`, and write its records below it",
                ),
            };
        }
        SyntaxError::new(
            self.word(),
            "a record goes in a section: write its header first, such as `[actions]`",
        )
    }

    /// Refuse the data assigned here outside `[data]`, showing how to write it.
    pub(super) fn root_data(&self, parts: &[KeyPart], equals: usize) -> SyntaxError {
        let end = self.toml_end(equals + 1, true).unwrap_or(equals + 1);
        let shown = match parts.get(1) {
            Some(part) => &self.text[part.span.start..end],
            None => self.first_field(self.at..end).unwrap_or_default(),
        };
        let shown = match shown.lines().next() {
            Some(line) if line.contains('=') => line,
            _ => "port = 8080",
        };
        SyntaxError::new(
            self.at..equals + 1,
            format!(
                "data goes in a section of its own: write `[data]`, and on a line below it \
                 `{shown}`"
            ),
        )
    }

    /// The first field, as written, of the table that `key = value` at `span` holds.
    fn first_field(&self, span: Range<usize>) -> Option<&str> {
        let value = toml::read_value(self.text, span, 1).ok()?;
        let entries = &value.content.as_table()?.entries;
        let start = entries.first()?.key_span.as_ref()?.start;
        let end = match entries.get(1) {
            Some(next) => next.key_span.as_ref()?.start,
            None => value.span?.end - 1,
        };
        Some(self.text.get(start..end)?.trim_end_matches([' ', ',']))
    }
}

/// How the native format writes a record of `section`, called `name` if it has one.
fn example(section: &str, name: Option<&str>) -> String {
    let named = |rest: &str| format!("`{}: {rest}`", name.unwrap_or("name"));
    match section {
        ACTIONS => "a line for each action, such as `zshrc: symlink files/zshrc ~/.zshrc`".into(),
        "vars" => named("value"),
        "remotes" => named("git <url>"),
        "forges" => named("<origin> <api>"),
        _ => "`action <id>` or `group <id>`".into(),
    }
}

#[cfg(test)]
mod tests;
