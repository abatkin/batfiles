//! The words of a record: keys, values, and lists, and the space and comments between them.

use std::ops::Range;
use std::sync::Arc;

use toml_parser::Source;
use toml_parser::lexer::TokenKind;

use super::quoted::{
    OPENER, Quoted, as_template, interpolation_end, not_a_template, without_braces,
};
use crate::document::{Comments, Content, Line, List, Value};
use crate::lines::{comment, comments_between};
use crate::records::Kind;
use crate::syntax::SyntaxError;

/// What separates words on a line. A carriage return is only ever part of a newline.
const SPACE: [char; 3] = [' ', '\t', '\r'];

/// A place in a manifest's text, which reading moves forward.
#[derive(Clone)]
pub(super) struct Reader<'t> {
    pub text: &'t str,
    /// The same text, which every expression parsed from it shares.
    shared: Arc<str>,
    pub at: usize,
    /// Whether text is an ID, for a hint that suggests one. Nothing is until the caller says so.
    pub is_id: fn(&str) -> bool,
}

/// One part of a dotted key.
pub(super) struct KeyPart {
    pub name: String,
    pub span: Range<usize>,
}

/// Which lines belong to a record that started on one before them.
#[derive(Clone, Copy)]
pub(super) enum Continues<'t> {
    /// Every indented one, for a record that starts at the left margin.
    Indented,
    /// Every one indented by this and more, for a case.
    Past(&'t str),
}

impl Continues<'_> {
    fn on(self, indent: &str) -> bool {
        let base = match self {
            Self::Indented => "",
            Self::Past(base) => base,
        };
        indent.len() > base.len() && indent.starts_with(base)
    }
}

/// What comes between two words of a record, or after its last.
#[derive(Default)]
pub(super) struct Gap {
    /// The comment on the line the gap starts on, and where it is.
    pub beside: Option<(usize, String)>,
    /// The lines above the next word, or those that end the record.
    pub above: Vec<Line>,
    /// Whether another word follows. If not, reading goes on at the line after the record.
    pub more: bool,
}

/// A value's place in the manifest's words, for an error to name.
#[derive(Clone, Copy)]
pub(super) struct Named<'a> {
    /// The key as written, or the name of the field if it has a position.
    pub name: &'a str,
    pub has_key: bool,
    /// Whether it can only be one value, and neither a list nor a table.
    pub is_scalar: bool,
}

impl<'t> Reader<'t> {
    pub fn new(text: &'t str) -> Self {
        Self {
            text,
            shared: Arc::from(text),
            at: 0,
            is_id: |_| false,
        }
    }

    /// A reader of the same text at `at`.
    pub fn from(&self, at: usize) -> Self {
        Self { at, ..self.clone() }
    }

    pub fn rest(&self) -> &'t str {
        &self.text[self.at..]
    }

    pub fn next(&self) -> Option<char> {
        self.rest().chars().next()
    }

    /// The rest of the line, without its newline. Finding its end takes as long as it is, so
    /// what reads one word of many looks no further than the word.
    pub fn line(&self) -> &'t str {
        self.rest().split('\n').next().unwrap_or_default()
    }

    /// Whether no word starts or goes on here.
    pub fn is_between_words(&self) -> bool {
        self.next()
            .is_none_or(|next| next == '\n' || SPACE.contains(&next))
    }

    /// Whether the word here is the first on its line.
    pub fn starts_line(&self, at: usize) -> bool {
        self.text[..at]
            .trim_end_matches(SPACE)
            .chars()
            .next_back()
            .is_none_or(|before| before == '\n')
    }

    /// The bytes up to the next space or the end of the line, which an error marks as a word.
    pub fn word(&self) -> Range<usize> {
        let rest = self.rest();
        let length = rest.find(|c| c == '\n' || SPACE.contains(&c));
        self.at..self.at + length.unwrap_or(rest.len())
    }

    /// Pass any space, and return it.
    pub fn space(&mut self) -> &'t str {
        let rest = self.rest();
        let space = &rest[..rest.len() - rest.trim_start_matches(SPACE).len()];
        self.at += space.len();
        space
    }

    /// Go to the start of the next line.
    pub fn end_line(&mut self) {
        self.at = (self.at + self.line().len() + 1).min(self.text.len());
    }

    /// Pass the blank lines and comments here, and return them.
    pub fn lines(&mut self) -> Vec<Line> {
        let mut lines = Vec::new();
        while let Some((_, line)) = self.blank_or_comment() {
            lines.push(line);
            self.end_line();
        }
        lines
    }

    /// The line here and its indentation, if it is blank or a comment.
    fn blank_or_comment(&self) -> Option<(&'t str, Line)> {
        let line = self.line();
        let content = line.trim_start_matches(SPACE);
        let indent = &line[..line.len() - content.len()];
        if content.starts_with('#') {
            return Some((indent, Line::Comment(comment(content)?)));
        }
        let is_line = self.at + line.len() < self.text.len();
        (content.is_empty() && is_line).then_some((indent, Line::Blank))
    }

    /// Pass what comes after a word of a record, up to its next word or the end of the record. A
    /// comment that `continues` the record after its last word is the record's, and the lines
    /// after that are not.
    pub fn gap(&mut self, continues: Continues<'_>) -> Gap {
        let mut gap = Gap::default();
        self.space();
        if self.next() == Some('#') {
            gap.beside = comment(self.line()).map(|comment| (self.at, comment));
        } else if self.next().is_some_and(|next| next != '\n') {
            gap.more = true;
            return gap;
        }
        self.end_line();
        let mut own = (0, self.at);
        while let Some((indent, line)) = self.blank_or_comment() {
            let is_own = line != Line::Blank && continues.on(indent);
            gap.above.push(line);
            self.end_line();
            if is_own {
                own = (gap.above.len(), self.at);
            }
        }
        if continues.on(self.space()) && self.next().is_some() {
            gap.more = true;
        } else {
            self.at = own.1;
            gap.above.truncate(own.0);
        }
        gap
    }

    /// The dotted key here and where it ends, if there is one, passing nothing.
    pub fn key(&self) -> Option<(Vec<KeyPart>, usize)> {
        let mut parts = Vec::new();
        let mut at = self.at;
        loop {
            let rest = &self.text[at..];
            let (name, end) = if rest.starts_with("\"\"\"") || rest.starts_with("'''") {
                return None;
            } else if rest.starts_with(['"', '\'']) {
                let quoted = Quoted::read(self.text, at).ok()?;
                (quoted.text, quoted.span.end)
            } else {
                let is_bare = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
                let end = rest.find(|c| !is_bare(c)).unwrap_or(rest.len());
                if end == 0 {
                    return None;
                }
                (rest[..end].to_owned(), at + end)
            };
            parts.push(KeyPart {
                name,
                span: at..end,
            });
            if !self.text[end..].starts_with('.') {
                return Some((parts, end));
            }
            at = end + 1;
        }
    }

    /// The key here if an `=` follows it, where the `=` is, and whether space comes before it.
    pub fn assigned_key(&self) -> Option<(Vec<KeyPart>, usize, bool)> {
        let (parts, end) = self.key()?;
        let rest = &self.text[end..];
        let spaceless = rest.trim_start_matches(SPACE);
        let equals = end + rest.len() - spaceless.len();
        let is_assigned = spaceless.starts_with('=');
        is_assigned.then_some((parts, equals, equals > end))
    }

    /// Pass the value here and return it, read as `kind` says.
    pub fn value(&mut self, kind: Kind, named: Named<'_>) -> Result<Value, SyntaxError> {
        let start = self.at;
        let content = match self.next() {
            Some('[') => Content::List(self.list(kind, named)?),
            Some('{') => return Err(self.table_refused(named)),
            _ => {
                let text = self.scalar(kind, false, named)?;
                match (kind, text.as_str()) {
                    (Kind::Boolean, "true") => Content::Boolean(true),
                    (Kind::Boolean, "false") => Content::Boolean(false),
                    _ => Content::String(text),
                }
            }
        };
        if !self.is_between_words() {
            return Err(self.joined());
        }
        Ok(Value {
            content,
            comments: Comments::default(),
            span: Some(start..self.at),
        })
    }

    /// Text with no space after a closing quote or bracket.
    fn joined(&self) -> SyntaxError {
        SyntaxError::new(
            self.word(),
            "a value ends at its closing quote or bracket: put a space before this, or put the \
             whole value in quotes",
        )
    }

    fn table_refused(&self, named: Named<'_>) -> SyntaxError {
        let Named { name, has_key, .. } = named;
        let message = if named.is_scalar {
            self.scalar_message(self.at, "that starts with `{`", named)
        } else if has_key {
            format!(
                "`{{` starts a TOML table, which a record writes a field at a time, as \
                 `{name}.<field>=<value>`; if this is text, put it in quotes"
            )
        } else {
            format!(
                "`{{` starts a TOML table, and `{name}` is written as text or a list; if this is \
                 text, put it in quotes"
            )
        };
        SyntaxError::new(self.word(), message)
    }

    /// How to write the one value at `start`, which `what` says needs quotes.
    fn scalar_message(&self, start: usize, what: &str, named: Named<'_>) -> String {
        let written = &self.text[start..self.word().end];
        let is_whole =
            !written.ends_with(',') && written.starts_with('{') == written.ends_with('}');
        let needs_escapes = written.contains(['"', '\\']) || written.contains(OPENER);
        let shown = match is_whole && !needs_escapes {
            true => written,
            false => "...",
        };
        let key = match named.has_key {
            true => format!("{}=", named.name),
            false => String::new(),
        };
        format!(
            "`{}` takes one value: a value {what} needs quotes, as in `{key}\"{shown}\"`",
            named.name
        )
    }

    /// Pass the text here, quoted or not, and return it as the document holds it.
    fn scalar(
        &mut self,
        kind: Kind,
        in_list: bool,
        named: Named<'_>,
    ) -> Result<String, SyntaxError> {
        let is_template = matches!(kind, Kind::Template | Kind::Templates);
        if self.rest().starts_with(['"', '\'']) {
            let quoted = Quoted::read(self.text, self.at)?;
            self.at = quoted.span.end;
            if !is_template {
                return quoted.plain();
            }
            quoted.interpolates()?;
            return Ok(match quoted.is_literal {
                true => as_template(&quoted.text),
                false => quoted.text,
            });
        }
        if let Some(first @ (']' | '}' | '#')) = self.next() {
            return Err(SyntaxError::new(
                self.at..self.at + 1,
                format!("a value that starts with `{first}` needs quotes"),
            ));
        }
        self.unquoted(is_template, in_list, named)
    }

    fn unquoted(
        &mut self,
        is_template: bool,
        in_list: bool,
        named: Named<'_>,
    ) -> Result<String, SyntaxError> {
        let start = self.at;
        let mut text = String::new();
        while let Some(next) = self.next() {
            let refused = |message: String| Err(SyntaxError::new(self.at..self.at + 1, message));
            let taken = if self.rest().starts_with("$${") {
                text.push_str(if is_template { "$${" } else { OPENER });
                3
            } else if self.rest().starts_with(OPENER) {
                if !is_template {
                    return Err(not_a_template(self.at..self.at + OPENER.len()));
                }
                let end = interpolation_end(&self.shared, self.at)?;
                text.push_str(&self.text[self.at..end]);
                end - self.at
            } else {
                match next {
                    '\n' => break,
                    next if SPACE.contains(&next) => break,
                    ',' | ']' if in_list => break,
                    ',' if named.is_scalar => {
                        return refused(self.scalar_message(start, "with a comma in it", named));
                    }
                    ',' if named.has_key => {
                        return refused(format!(
                            "a list needs brackets, as in `{}=[a, b]`; for one value with a \
                             comma in it, put the value in quotes",
                            named.name
                        ));
                    }
                    ',' => {
                        return refused(
                            "a value with a comma in it needs quotes, and a list needs brackets, \
                             as in `[a, b]`"
                                .to_owned(),
                        );
                    }
                    '"' | '\'' => {
                        return refused(format!(
                            "a value with `{next}` in it needs quotes around all of it"
                        ));
                    }
                    '[' if in_list => {
                        return refused(
                            "a list item with square brackets in it needs quotes, and a list \
                             cannot hold another"
                                .to_owned(),
                        );
                    }
                    next => text.push(next),
                }
                next.len_utf8()
            };
            self.at += taken;
        }
        Ok(text)
    }

    /// Pass the list whose `[` is here.
    fn list(&mut self, kind: Kind, named: Named<'_>) -> Result<List, SyntaxError> {
        let start = self.at;
        let mut items: Vec<Value> = Vec::new();
        let mut spans = Vec::new();
        self.at += 1;
        loop {
            self.list_space(start)?;
            if self.next() == Some(']') {
                break;
            }
            let item = self.at;
            let content = match self.next() {
                Some(',') => {
                    return Err(SyntaxError::new(
                        item..item + 1,
                        "nothing comes before this comma: write `\"\"` for an empty item",
                    ));
                }
                Some('{') => {
                    return Err(SyntaxError::new(
                        item..item + 1,
                        "a list here holds text and no TOML tables: put an item that starts with \
                         `{` in quotes",
                    ));
                }
                _ => Content::String(self.scalar(kind, true, named)?),
            };
            let span = item..self.at;
            spans.push(span.clone());
            items.push(Value {
                content,
                comments: Comments::default(),
                span: Some(span),
            });
            self.list_space(start)?;
            match self.next() {
                Some(',') => self.at += 1,
                Some(']') => break,
                _ => {
                    return Err(SyntaxError::new(
                        self.word(),
                        "a comma separates the items of a list, and an item with a space in it \
                         needs quotes",
                    ));
                }
            }
        }
        self.at += 1;
        let (mut comments, closing) = comments_between(self.text, Some(&(start..self.at)), &spans);
        for (item, span) in items.iter_mut().zip(spans) {
            item.comments = comments.remove(&span.start).unwrap_or_default();
        }
        Ok(List { items, closing })
    }

    /// Pass the space, lines, and comments inside the list that starts at `start`, which has more
    /// to come.
    fn list_space(&mut self, start: usize) -> Result<(), SyntaxError> {
        loop {
            let is_indented = !self.space().is_empty();
            match self.next() {
                None => return Err(unclosed(start, "[")),
                Some('\n' | '#') => self.end_line(),
                Some(next) => {
                    let is_margin = !is_indented && self.starts_line(self.at);
                    return match is_margin && next != ']' {
                        true => Err(SyntaxError {
                            first: Some(start..start + 1),
                            ..SyntaxError::new(
                                self.word(),
                                "the list above is still open at this line, which is at the left \
                                 margin: indent the line if it is part of the list, or close the \
                                 list with `]` before it",
                            )
                        }),
                        false => Ok(()),
                    };
                }
            }
        }
    }

    /// Where the TOML value at `from` ends: at the end of its line if `is_last` on it, and
    /// otherwise at a space. Neither counts inside brackets or quotes.
    pub fn toml_end(&self, from: usize, is_last: bool) -> Result<usize, SyntaxError> {
        let mut open: Vec<usize> = Vec::new();
        let mut end = from;
        for token in Source::new(&self.text[from..]).lex() {
            let start = from + token.span().start();
            match token.kind() {
                TokenKind::Newline | TokenKind::Comment if open.is_empty() => break,
                TokenKind::Eof => break,
                TokenKind::Whitespace if open.is_empty() && !is_last => break,
                TokenKind::Whitespace | TokenKind::Newline | TokenKind::Comment => continue,
                TokenKind::LeftSquareBracket | TokenKind::LeftCurlyBracket => open.push(start),
                kind @ (TokenKind::RightSquareBracket | TokenKind::RightCurlyBracket) => {
                    let is_square = kind == TokenKind::RightSquareBracket;
                    match open.pop() {
                        Some(start) if self.text[start..].starts_with('[') != is_square => {
                            return Err(unclosed(start, &self.text[start..start + 1]));
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
            end = from + token.span().end();
        }
        match open.first() {
            Some(&start) => Err(unclosed(start, &self.text[start..start + 1])),
            None => Ok(end),
        }
    }

    /// Pass the interpolation here, and return the expression in it as one of its own.
    pub fn expression(&mut self) -> Result<String, SyntaxError> {
        let start = self.at;
        self.at = interpolation_end(&self.shared, start)?;
        let expression = self.text[start + OPENER.len()..self.at - 1].trim();
        Ok(without_braces(expression))
    }
}

pub(super) fn unclosed(start: usize, bracket: &str) -> SyntaxError {
    SyntaxError::new(
        start..start + bracket.len(),
        format!("this `{bracket}` is never closed"),
    )
}
