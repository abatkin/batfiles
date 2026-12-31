//! Read the lines between a record's braces: the assignments of an `edit-config`, or the cases of
//! a variable.

use super::quoted::{OPENER, Quoted};
use super::record::{HERE, Record};
use super::text::{Continues, Reader, unclosed};
use crate::document::{Comments, Content, Entry, Line, List, Table, Value};
use crate::lines::comment;
use crate::records::CASE;
use crate::syntax::SyntaxError;
use crate::toml;

impl<'t> Reader<'t> {
    /// Pass the line after the `{` at `open`, and return the comment on it.
    pub(super) fn block_opening(&mut self, open: usize) -> Result<Option<String>, SyntaxError> {
        self.space();
        let beside = match self.next() {
            None => return Err(unclosed(open, "{")),
            Some('\n') => None,
            Some('#') => comment(self.line()),
            Some(_) => {
                return Err(SyntaxError::new(
                    self.word(),
                    "a block starts on the line after its `{` and has one entry to a line; if the \
                     `{` is text, put it in quotes",
                ));
            }
        };
        self.end_line();
        Ok(beside)
    }

    /// Pass the lines of the block that `{` at `open` starts, through its `}`, for the value of
    /// the field called `name`. The first line has `above` over it.
    pub(super) fn block(
        &mut self,
        open: usize,
        name: &str,
        mut above: Vec<Line>,
    ) -> Result<Value, SyntaxError> {
        let mut items = Vec::new();
        let mut case_indent: Option<&'t str> = None;
        loop {
            above.extend(self.lines());
            let indent = self.space();
            let entry_above = std::mem::take(&mut above);
            match self.next() {
                None => return Err(unclosed(open, "{")),
                Some('}') => {
                    self.at += 1;
                    return Ok(Value {
                        content: Content::List(List {
                            items,
                            closing: entry_above,
                        }),
                        comments: Comments::default(),
                        span: Some(open..self.at),
                    });
                }
                Some(_) if indent.is_empty() => {
                    return Err(SyntaxError {
                        first: Some(open..open + 1),
                        ..SyntaxError::new(
                            self.word(),
                            "the block above is still open at this line, which is at the left \
                             margin: indent the line if it is part of the block, or close the \
                             block with `}` before it",
                        )
                    });
                }
                Some(_) => {}
            }
            items.push(if name == "values" {
                self.config_assignment(entry_above)?
            } else {
                let first = *case_indent.get_or_insert(indent);
                if first != indent {
                    return Err(SyntaxError::new(
                        self.word(),
                        "is this line indented by mistake? every case is indented as far as the \
                         first, and a line that continues a case is indented further",
                    ));
                }
                self.case(indent, entry_above)?
            });
        }
    }

    fn case(&mut self, indent: &str, above: Vec<Line>) -> Result<Value, SyntaxError> {
        let record = Record::new(self.word(), above);
        let continues = Continues::Past(indent);
        let record = self.fields(&CASE, continues, self.at, record, HERE)?;
        let has_payload = ["value", "command"]
            .iter()
            .any(|field| record.table.entry(field).is_some());
        if !has_payload {
            return Err(SyntaxError::new(
                record.header,
                "this case has neither a value nor a `command=`; if it goes with the line above, \
                 is it missing some indentation? a line that continues a case is indented further",
            ));
        }
        Ok(record.into_value())
    }

    /// Pass the `key = value` here, and return a table of its `path`, a list of the key's parts, and
    /// of `value`, `template`, or `expression`, whichever the value is.
    fn config_assignment(&mut self, above: Vec<Line>) -> Result<Value, SyntaxError> {
        let start = self.at;
        let Some((parts, equals, _)) = self.assigned_key() else {
            return Err(SyntaxError::new(
                self.word(),
                "expected `key = value`: each line of this block assigns one, with quotes around \
                 a part of the key that is not letters, digits, `-`, or `_`",
            ));
        };
        let path = parts.iter().map(|part| Value {
            content: Content::String(part.name.clone()),
            comments: Comments::default(),
            span: Some(part.span.clone()),
        });
        let path = Value {
            content: Content::List(List {
                items: path.collect(),
                closing: Vec::new(),
            }),
            comments: Comments::default(),
            span: Some(start..parts.last().map_or(equals, |part| part.span.end)),
        };
        self.at = equals + 1;
        self.space();
        let last = parts.last().map_or(start, |part| part.span.start);
        let (source, value) = self.assigned(start, last)?;
        if !self.is_between_words() {
            return Err(self.after_assignment());
        }
        self.space();
        let beside = match self.next() {
            None | Some('\n') => None,
            Some('#') => comment(self.line()),
            Some(_) => return Err(self.after_assignment()),
        };
        self.end_line();
        let entries = [("path", path), (source, value)].map(|(key, value)| Entry {
            key: key.to_owned(),
            value,
            key_span: None,
        });
        Ok(Value {
            content: Content::Table(Table {
                entries: entries.into(),
                closing: Vec::new(),
            }),
            comments: Comments { above, beside },
            span: Some(start..equals + 1),
        })
    }

    fn after_assignment(&self) -> SyntaxError {
        SyntaxError::new(
            self.word(),
            "a value ends before this, and nothing but a comment can follow it: put text that has \
             an expression in it in double quotes, as in `\"${env.HOME}/bin\"`",
        )
    }

    /// Pass the value here, assigned to the key at `start` whose last part is at `last`, and return
    /// it with the field that says where it comes from.
    fn assigned(
        &mut self,
        start: usize,
        last: usize,
    ) -> Result<(&'static str, Value), SyntaxError> {
        let at = self.at;
        let (source, content) = match self.next() {
            None | Some('\n' | '#') => {
                return Err(SyntaxError::new(
                    start..at,
                    "this key has no value: write it on the same line, or `\"\"` for empty text",
                ));
            }
            Some('$') if self.rest().starts_with(OPENER) => {
                let expression = self.expression()?;
                ("expression", Content::String(expression))
            }
            Some('"' | '\'') => {
                let quoted = Quoted::read(self.text, at)?;
                self.at = quoted.span.end;
                match quoted.interpolates()? {
                    true => ("template", Content::String(quoted.text)),
                    false => ("value", Content::String(quoted.plain()?)),
                }
            }
            Some(_) => {
                let end = self.toml_end(at, true)?;
                self.at = end;
                let mut value = self.literal(last, at..end)?;
                self.unescape(&mut value)?;
                return Ok(("value", value));
            }
        };
        let value = Value {
            content,
            comments: Comments::default(),
            span: Some(at..self.at),
        };
        Ok((source, value))
    }

    /// The TOML value at `span`, assigned to a key whose last part is at `last`. The path is a list
    /// however long it is, so the parts before that are not read as tables.
    fn literal(&self, last: usize, span: std::ops::Range<usize>) -> Result<Value, SyntaxError> {
        toml::read_value(self.text, last..span.end).map_err(|error| {
            let is_word = self.text[span.start..].starts_with(|c: char| c.is_ascii_alphabetic());
            // To TOML the `$` is a value of its own, and the error is that `{` follows it.
            let dollar = error.span.start.saturating_sub(1);
            let is_expression = self
                .text
                .get(dollar..)
                .is_some_and(|rest| rest.starts_with(OPENER));
            let (message, span) = if is_word {
                let message = "text needs quotes here; without them a value is a number, `true` or `false`, a \
                 list, a table, or an expression in `${...}`, and there is no `null`";
                (message, error.span)
            } else if is_expression {
                let message = "an expression cannot be part of a list or table: make the whole value one, as in \
                 `${[facts.os, 'x']}`";
                (message, dollar..dollar + OPENER.len())
            } else {
                return error;
            };
            SyntaxError::new(span, message)
        })
    }

    /// Apply `$${` to every string in double quotes at any depth of `value`, a literal.
    fn unescape(&self, value: &mut Value) -> Result<(), SyntaxError> {
        match &mut value.content {
            Content::String(text) => {
                if let Some(span) = &value.span {
                    *text = Quoted::read(self.text, span.start)?.plain()?;
                }
            }
            Content::List(list) => {
                for item in &mut list.items {
                    self.unescape(item)?;
                }
            }
            Content::Table(table) => {
                for entry in &mut table.entries {
                    self.unescape(&mut entry.value)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}
