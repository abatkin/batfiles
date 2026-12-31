//! Read a manifest into a [`Document`]: its sections, and what is in each. A clone list is
//! read here too, as the records of one section with no header.

mod block;
mod quoted;
mod record;
mod text;
mod written;

use std::ops::Range;

use toml_parser::Source;
use toml_parser::lexer::TokenKind;

use self::text::{KeyPart, Reader};
use crate::document::{Comments, Content, Data, Document, Entry, Line, List, Table, Value};
use crate::lines;
use crate::records::{DATA, ENTRIES, SECTIONS, is_list};
use crate::syntax::SyntaxError;
use crate::toml;

pub(crate) use self::quoted::{OPENER, as_template, literal_of_template};
pub(crate) use self::record::MAX_KEY_PARTS;
pub(crate) use self::record::kind_at;
pub(crate) use self::written::{Place, is_expression, is_label, is_template, is_word};

/// The byte order mark a file may start with.
pub(crate) const BYTE_ORDER_MARK: &str = "\u{feff}";

const ACTIONS: &str = "actions";
const CANDIDATES: &str = "default-disabled";

pub(crate) fn read(text: &str) -> Result<Document, SyntaxError> {
    check_characters(text)?;
    reader(text).document()
}

pub(crate) fn read_clone_list(
    text: &str,
    is_id: fn(&str) -> bool,
) -> Result<Document, SyntaxError> {
    // The escape that a manifest can hold a NUL as is no use to an entry.
    check_characters(text).map_err(|error| match &text[error.span.clone()] {
        "\0" => SyntaxError::new(
            error.span,
            "the NUL character U+0000 cannot be in a clone list: remove it",
        ),
        _ => error,
    })?;
    let mut reader = reader(text);
    reader.is_id = is_id;
    reader.clone_list()
}

/// A reader of `text` from its start.
fn reader(text: &str) -> Reader<'_> {
    let mut reader = Reader::new(text);
    if text.starts_with(BYTE_ORDER_MARK) {
        reader.at = BYTE_ORDER_MARK.len();
    }
    reader
}

/// Whether the first character of `text` is a control character that a manifest cannot hold as it
/// is.
pub(crate) fn starts_with_refused(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_control() && !['\t', '\n'].contains(&c))
        && !text.starts_with("\r\n")
}

/// Refuse the control characters that TOML does.
fn check_characters(text: &str) -> Result<(), SyntaxError> {
    let mut characters = text.char_indices();
    let Some((at, character)) = characters.find(|(at, _)| starts_with_refused(&text[*at..])) else {
        return Ok(());
    };
    let code = u32::from(character);
    Err(SyntaxError::new(
        at..at + 1,
        format!(
            "the control character U+{code:04X} cannot be in the text: write it as \
             `\\u{code:04X}` in double quotes"
        ),
    ))
}

/// The name in `line` if it is, as written, the header of a section other than `[data]`.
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
            let above = self.margin("record or section")?;
            if self.next().is_none() {
                sections.closing = above;
                return Ok(Document { sections });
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

    /// The entries of a clone list, as the one section of a document.
    fn clone_list(mut self) -> Result<Document, SyntaxError> {
        let mut entries = List::default();
        loop {
            let above = self.margin("clone-list entry")?;
            if self.next().is_none() {
                let section = Entry {
                    key: ENTRIES.to_owned(),
                    value: Value {
                        content: Content::List(entries),
                        comments: Comments::default(),
                        span: None,
                    },
                    key_span: None,
                };
                let sections = Table {
                    entries: vec![section],
                    closing: above,
                };
                return Ok(Document { sections });
            }
            entries.items.push(self.clone_list_entry(above)?);
        }
    }

    /// Pass the blank lines and comments here, and return them. The line they come before, if
    /// any, is not indented, since a `what` starts there.
    fn margin(&mut self, what: &str) -> Result<Vec<Line>, SyntaxError> {
        let above = self.lines();
        let is_indented = !self.space().is_empty();
        if is_indented && self.next().is_some() {
            return Err(SyntaxError::new(
                self.word(),
                format!(
                    "is this line indented by mistake? nothing above it goes on here, and a \
                     {what} starts at the left margin"
                ),
            ));
        }
        Ok(above)
    }

    /// The section whose header is here, with nothing in it, passing nothing.
    fn header(&self) -> Result<Entry, SyntaxError> {
        let span = self.at..self.at + self.line().trim_end().len();
        let refused = |message: String| Err(SyntaxError::new(span.clone(), message));
        if let Some((name, true)) = self.names_section() {
            return refused(format!(
                "a section's name takes no quotes: write `{name}`, as in `[{name}]`"
            ));
        }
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
        section.value.comments.beside = lines::comment(self.line());
        if is_list(name) {
            section.value.content = Content::List(List::default());
        }
        Ok(section)
    }

    /// The section that the header here names first, as `[[actions]]` and `[vars.x]` do too, and
    /// whether the name is in quotes.
    fn names_section(&self) -> Option<(String, bool)> {
        let mut reader = self.clone();
        for _ in 0..2 {
            if reader.next() == Some('[') {
                reader.at += 1;
                reader.space();
            }
        }
        let (parts, _) = reader.key()?;
        let first = parts.into_iter().next()?;
        let is_quoted = self.text[first.span].starts_with(['"', '\'']);
        SECTIONS
            .contains(&first.name.as_str())
            .then_some((first.name, is_quoted))
    }

    /// The section that the header at `at`, the start of a line within `[data]`, starts or was
    /// meant to. Inside brackets, only a name without quotes is one: what has quotes is an array.
    fn leaves_data(&self, at: usize, depth: usize) -> Option<String> {
        let line = self.text[at..].split('\n').next().unwrap_or_default();
        if depth > 0 {
            return other_section(line).map(str::to_owned);
        }
        if !line.starts_with('[') {
            return None;
        }
        let header = self.from(at);
        let (name, is_quoted) = header.names_section()?;
        (name != DATA || is_quoted).then_some(name)
    }

    /// Pass the data whose first header is here, and return it with the lines from `above_at`.
    fn data(&mut self, above_at: usize) -> Result<Entry, SyntaxError> {
        let mut end = self.at;
        let mut starts_line = true;
        let mut depth = 0_usize;
        for token in Source::new(self.rest()).lex() {
            let at = self.at + token.span().start();
            if starts_line {
                let mut header = self.from(at);
                let is_indented = !header.space().is_empty();
                if let Some(name) = self.leaves_data(header.at, depth) {
                    if !is_indented {
                        break;
                    }
                    return Err(SyntaxError::new(
                        header.at..header.at + header.line().trim_end().len(),
                        format!(
                            "is this line indented by mistake? `[{name}]` starts a section only \
                             at the left margin"
                        ),
                    ));
                }
            }
            starts_line = token.kind() == TokenKind::Newline;
            match token.kind() {
                TokenKind::LeftSquareBracket | TokenKind::LeftCurlyBracket => depth += 1,
                TokenKind::RightSquareBracket | TokenKind::RightCurlyBracket => {
                    depth = depth.saturating_sub(1);
                }
                _ => {}
            }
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
        let mut section = None;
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
            section = Some(entry);
        }
        match section {
            Some(Entry {
                key,
                value:
                    Value {
                        content: Content::Table(table),
                        span,
                        ..
                    },
                key_span,
            }) => Ok(Entry {
                key,
                value: Value {
                    content: Content::Data(Data {
                        table: without_comments(table),
                        text: self.text[part].to_owned(),
                    }),
                    comments: Comments::default(),
                    span,
                },
                key_span,
            }),
            _ => Err(SyntaxError::new(
                part,
                "data is a table, so its header is `[data]` or, for a table in it, `[data.x]`",
            )),
        }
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
        let value = toml::read_value(self.text, span).ok()?;
        let entries = &value.content.as_table()?.entries;
        let start = entries.first()?.key_span.as_ref()?.start;
        let end = match entries.get(1) {
            Some(next) => next.key_span.as_ref()?.start,
            None => value.span?.end - 1,
        };
        Some(self.text.get(start..end)?.trim_end_matches([' ', ',']))
    }
}

/// `table` with no comments at any depth.
fn without_comments(mut table: Table) -> Table {
    fn clear(value: &mut Value) {
        value.comments = Comments::default();
        match &mut value.content {
            Content::List(list) => {
                list.closing.clear();
                list.items.iter_mut().for_each(clear);
            }
            Content::Table(table) => *table = without_comments(std::mem::take(table)),
            _ => {}
        }
    }
    table.closing.clear();
    for entry in &mut table.entries {
        clear(&mut entry.value);
    }
    table
}

/// How a manifest writes a record of `section`, called `name` if it has one.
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
pub(crate) mod tests;
