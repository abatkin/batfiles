//! Read one record: its label, its type, and its fields in the order they are written.

use std::ops::Range;

use super::text::{Continues, Gap, KeyPart, Named, Reader};
use super::{ACTIONS, example};
use crate::document::{Comments, Content, Entry, Line, Table, Value};
use crate::records::{
    self, CANDIDATES, DATA, ENTRY, FORGE, Field, Kind, REMOTES, RecordType, VARIABLE,
};
use crate::syntax::SyntaxError;
use crate::toml;

/// The field that names a record's type.
const TYPE: &str = "type";
/// The field that holds an action's label.
const ID: &str = "id";
/// The field a variable or a case holds text in.
const VALUE: &str = "value";

/// The most parts a dotted key has, as in TOML, which bounds how deep a document can nest.
pub(crate) const MAX_KEY_PARTS: usize = 80;

/// Asked about a line at the left margin that cannot start a record.
const UNINDENTED: &str =
    "is this line missing its indentation? a line that continues a record is indented";

/// A gap of nothing, with a word right after it.
pub(super) const HERE: Gap = Gap {
    beside: None,
    above: Vec::new(),
    more: true,
};

/// A record as far as it is read.
pub(super) struct Record {
    /// What an error about the whole record points to: its label, type, or first word.
    pub header: Range<usize>,
    pub table: Table,
    pub comments: Comments,
}

/// The word of a record that was read last.
struct Word {
    /// Its key, as written, unless its position names it.
    key: Option<Range<usize>>,
    span: Range<usize>,
}

/// How a record says which field a value is for.
enum FieldName {
    /// By where it is, which is where the field of this name goes.
    Position(&'static str),
    /// By a dotted key.
    Written(Vec<KeyPart>),
}

impl Record {
    pub fn new(header: Range<usize>, above: Vec<Line>) -> Self {
        Self {
            header,
            table: Table::default(),
            comments: Comments {
                above,
                beside: None,
            },
        }
    }

    pub fn into_value(self) -> Value {
        Value {
            content: Content::Table(self.table),
            comments: self.comments,
            span: Some(self.header),
        }
    }

    /// The value of `field` with every comment of the record, if that is the only field, and
    /// otherwise the record.
    fn into_only(mut self, field: &str) -> Value {
        if self.table.entries.len() != 1 {
            return self.into_value();
        }
        let Some(entry) = self.table.entries.pop_if(|entry| entry.key == field) else {
            return self.into_value();
        };
        let mut value = entry.value;
        let mut above = self.comments.above;
        above.append(&mut value.comments.above);
        above.append(&mut self.table.closing);
        if let Some(beside) = self.comments.beside {
            above.extend(value.comments.beside.replace(beside).map(Line::Comment));
        }
        value.comments.above = above;
        value
    }
}

/// How an error names the type of a record.
fn shown(shape: &RecordType) -> String {
    match shape.writes_type() {
        true => format!("`{}`", shape.name),
        false => shape.name.to_owned(),
    }
}

/// How an error names the values a record has without a key.
fn positions(shape: &RecordType) -> String {
    let names: Vec<String> = shape
        .positional
        .iter()
        .map(|field| format!("`{}`", field.name))
        .collect();
    match shape.positional {
        [] => "no value without a key".to_owned(),
        [field] if field.name == VALUE => "one value".to_owned(),
        _ => names.join(" then "),
    }
}

/// How the value of an attribute is read whose key has `part` right after the name of its
/// `field`, or nothing. One that `field` does not describe is a template.
pub(crate) fn kind_at(field: Option<&Field>, part: Option<&str>) -> Kind {
    let Some(field) = field else {
        return Kind::Template;
    };
    match (field.kind, part) {
        (Kind::Data, _) => Kind::Data,
        (Kind::Templates, _) => Kind::Template,
        (kind, None) => kind,
        (_, Some(part)) => field
            .fields
            .iter()
            .find(|inner| inner.name == part)
            .map_or(Kind::Template, |inner| inner.kind),
    }
}

impl Reader<'_> {
    /// Pass the record here, which has `above` over it, and add it to `section`.
    pub(super) fn record(
        &mut self,
        section: &mut Entry,
        above: Vec<Line>,
    ) -> Result<(), SyntaxError> {
        if let Some((parts, equals, is_spaced)) = self.assigned_key() {
            return Err(self.assignment(&section.key, &parts, equals, is_spaced));
        }
        let start = self.at;
        let name = section.key.as_str();
        let label = match name {
            "default-disabled" => None,
            _ => self.label(),
        };
        let mut record = Record::new(
            label.as_ref().map_or(self.word(), |id| id.span.clone()),
            above,
        );
        let table = match &mut section.value.content {
            Content::Table(table) => table,
            Content::List(actions) => {
                let gap = self.identified(label, &mut record);
                let record = self.typed("an action type", records::ACTIONS, start, record, gap)?;
                actions.items.push(record.into_value());
                return Ok(());
            }
            _ => return Ok(()),
        };
        if name == "default-disabled" {
            return self.candidate(table, record);
        }
        let Some(label) = label else {
            return Err(SyntaxError::new(
                self.word(),
                format!(
                    "a record of `[{name}]` starts with its name, a colon, and a space, as in {}; \
                     if this goes with the record above, {UNINDENTED}",
                    example(name, None)
                ),
            ));
        };
        if let Some(first) = table.entry(&label.name) {
            return Err(SyntaxError {
                first: first.key_span.clone(),
                ..SyntaxError::new(
                    label.span,
                    format!("`{}` is already in `[{name}]`", label.name),
                )
            });
        }
        let gap = self.gap(Continues::Indented);
        let value = match name {
            "remotes" => self
                .typed("a remote type", REMOTES, start, record, gap)?
                .into_value(),
            "forges" => {
                let record = self.fields(&FORGE, Continues::Indented, start, record, gap)?;
                self.require(&FORGE, &record)?;
                record.into_value()
            }
            _ => self.variable(&label.name, start, record, gap)?,
        };
        table.entries.push(Entry {
            key: label.name,
            value,
            key_span: Some(label.span),
        });
        Ok(())
    }

    /// Pass the clone-list entry here, which has `above` over it.
    pub(super) fn clone_list_entry(&mut self, above: Vec<Line>) -> Result<Value, SyntaxError> {
        if let Some((parts, equals, _)) = self.assigned_key() {
            if parts[0].name == ID {
                return Err(self.id_attribute(equals, &Table::default()));
            }
            let written = self.text[self.at..equals].trim_end();
            return Err(SyntaxError::new(
                self.at..equals + 1,
                format!(
                    "a clone-list entry cannot start with `{written}=`: {UNINDENTED}, and a \
                     repository with an `=` in it needs quotes"
                ),
            ));
        }
        let start = self.at;
        let label = self.label();
        let header = label.as_ref().map_or(self.word(), |id| id.span.clone());
        let mut record = Record::new(header, above);
        let gap = self.identified(label, &mut record);
        let record = self.fields(&ENTRY, Continues::Indented, start, record, gap)?;
        self.require(&ENTRY, &record)?;
        Ok(record.into_value())
    }

    /// Refuse the `id` attribute here, whose `=` is at `equals`, showing the label to write
    /// instead, with its ID if that is one and the repository if it is before here.
    fn id_attribute(&self, equals: usize, entry: &Table) -> SyntaxError {
        let mut value = self.from(equals + 1);
        if self.text[..equals].ends_with([' ', '\t']) {
            value.space();
        }
        let named = Named {
            name: ID,
            has_key: true,
            is_scalar: true,
        };
        let id = match value.value(Kind::Literal, named) {
            Ok(Value {
                content: Content::String(id),
                ..
            }) if (self.is_id)(&id) => id,
            _ => "<id>".to_owned(),
        };
        let repository = entry
            .get(ENTRY.positional[0].name)
            .filter(|value| matches!(&value.content, Content::String(text) if !text.is_empty()))
            .and_then(|value| self.text.get(value.span.clone()?))
            .filter(|written| !written.contains('\n'))
            .unwrap_or("<repository>");
        SyntaxError::new(
            self.at..equals + 1,
            format!(
                "an entry's ID goes before its repository, with a colon and a space after it: \
                 `{id}: {repository}`"
            ),
        )
    }

    /// Pass the `label` before here or the `-` that stands in for one, and what comes after it.
    /// A label is the `id` of `record`.
    fn identified(&mut self, label: Option<KeyPart>, record: &mut Record) -> Gap {
        match label {
            Some(id) => record.table.entries.push(Entry {
                key: ID.to_owned(),
                value: Value {
                    content: Content::String(id.name),
                    comments: Comments::default(),
                    span: Some(id.span),
                },
                key_span: None,
            }),
            None if self.word().len() == 1 && self.next() == Some('-') => self.at += 1,
            None => return HERE,
        }
        self.gap(Continues::Indented)
    }

    /// What is wrong with the `key=value` here, where a record of `section` should start.
    fn assignment(
        &self,
        section: &str,
        parts: &[KeyPart],
        equals: usize,
        is_spaced: bool,
    ) -> SyntaxError {
        let is_field = section == ACTIONS && !is_spaced;
        if parts[0].name == DATA && !is_field {
            return self.root_data(parts, equals);
        }
        let written = self.text[self.at..equals].trim_end();
        let message = match is_spaced {
            true => format!(
                "`{written} =` is TOML: `[{section}]` takes {}",
                example(section, Some(written))
            ),
            false => format!(
                "a record cannot start with `{written}=`: {UNINDENTED}, and `[{section}]` takes {}",
                example(section, None)
            ),
        };
        SyntaxError::new(self.at..equals + 1, message)
    }

    /// Pass the label here and return it without its colon, if there is one.
    pub(super) fn label(&mut self) -> Option<KeyPart> {
        let word = self.word();
        let name = self.text[word.clone()].strip_suffix(':')?;
        if name.is_empty() || name.starts_with(['"', '\'']) {
            return None;
        }
        self.at = word.end;
        Some(KeyPart {
            name: name.to_owned(),
            span: word.start..word.end - 1,
        })
    }

    /// Read the type after `gap`, which is one of `types`, and then its fields.
    fn typed(
        &mut self,
        what: &str,
        types: &[RecordType],
        start: usize,
        mut record: Record,
        gap: Gap,
    ) -> Result<Record, SyntaxError> {
        let names = || {
            let names: Vec<&str> = types.iter().map(|shape| shape.name).collect();
            names.join("`, `")
        };
        if !gap.more {
            return Err(SyntaxError::new(
                record.header,
                format!("this needs {what}, one of `{}`", names()),
            ));
        }
        self.comment_beside(start, gap.beside, &mut record.comments, None);
        let word = self.word();
        let name = &self.text[word.clone()];
        let Some(shape) = types.iter().find(|shape| shape.name == name) else {
            let hint = match () {
                () if name.contains(':') => {
                    "; an ID before it ends with a colon and a space".into()
                }
                () if word.start == start => {
                    format!("; if this goes with the record above, {UNINDENTED}")
                }
                () => String::new(),
            };
            return Err(SyntaxError::new(
                word,
                format!(
                    "`{name}` is not {what}, which is one of `{}`{hint}",
                    names()
                ),
            ));
        };
        self.at = word.end;
        record.header = start..word.end;
        let mut value = Value {
            content: Content::String(shape.name.to_owned()),
            comments: Comments {
                above: gap.above,
                beside: None,
            },
            span: Some(word),
        };
        let mut gap = self.gap(Continues::Indented);
        let beside = gap.beside.take();
        self.comment_beside(
            start,
            beside,
            &mut record.comments,
            Some(&mut value.comments),
        );
        record.table.entries.push(Entry {
            key: TYPE.to_owned(),
            value,
            key_span: None,
        });
        let record = self.fields(shape, Continues::Indented, start, record, gap)?;
        self.require(shape, &record)?;
        Ok(record)
    }

    /// Give a comment to the record that starts at `start` if it is on the same line, and
    /// otherwise to `word`, the last one before it.
    fn comment_beside(
        &self,
        start: usize,
        beside: Option<(usize, String)>,
        record: &mut Comments,
        word: Option<&mut Comments>,
    ) {
        if let Some((at, comment)) = beside {
            match word {
                Some(word) if self.text[start..at].contains('\n') => word.beside = Some(comment),
                _ => record.beside = Some(comment),
            }
        }
    }

    /// Refuse a record that lacks what every one of its type has.
    fn require(&self, shape: &RecordType, record: &Record) -> Result<(), SyntaxError> {
        let is_missing = |name: &str| record.table.entry(name).is_none();
        let missing = shape.positional.iter().find(|field| is_missing(field.name));
        let message = match (missing, shape.block) {
            (Some(field), _) => format!(
                "`{}` is missing: {} needs {}{}",
                field.name,
                shown(shape),
                positions(shape),
                match self.record_follows() {
                    true => "; is the next line missing its indentation?",
                    false => "",
                }
            ),
            (None, Some(block)) if is_missing(block) => format!(
                "{} needs a block: end its first lines with `{{`, write each `key = value` on a \
                 line of its own, and close it with `}}`",
                shown(shape)
            ),
            _ => return Ok(()),
        };
        Err(SyntaxError::new(record.header.clone(), message))
    }

    /// Whether what comes next is a record, and not a section or the end.
    fn record_follows(&self) -> bool {
        let next = self
            .rest()
            .lines()
            .map(str::trim_start)
            .find(|line| !line.is_empty() && !line.starts_with('#'));
        next.is_some_and(|line| !line.starts_with(['[', '}']))
    }

    /// Read the fields after `gap` into `record`, which starts at `start`.
    pub(super) fn fields(
        &mut self,
        shape: &RecordType,
        continues: Continues<'_>,
        start: usize,
        mut record: Record,
        mut gap: Gap,
    ) -> Result<Record, SyntaxError> {
        if let Some((_, comment)) = gap.beside.take() {
            record.comments.beside = Some(comment);
        }
        let mut positions = shape.positional.iter();
        let mut last: Option<Word> = None;
        while gap.more {
            let at = self.at;
            if self.word().len() == 1 && self.next() == Some('{') {
                self.block_field(shape, continues, start, &mut record, gap)?;
                return Ok(record);
            }
            let (field, mut value) = match self.assigned_key() {
                Some((parts, equals, is_spaced)) => {
                    if shape.is_clone_list_entry() && parts[0].name == ID {
                        return Err(self.id_attribute(equals, &record.table));
                    }
                    let value = self.attribute(shape, &parts, equals, is_spaced)?;
                    last = Some(Word {
                        key: Some(at..equals),
                        span: at..self.at,
                    });
                    (FieldName::Written(parts), value)
                }
                None => {
                    let has_key = last.as_ref().is_some_and(|word| word.key.is_some());
                    let field = positions.next().filter(|_| !has_key);
                    let Some(field) = field else {
                        return Err(self.misplaced(shape, continues, last));
                    };
                    let named = Named {
                        name: field.name,
                        has_key: false,
                        is_scalar: shape.is_clone_list_entry(),
                    };
                    let value = self.value(field.kind, named)?;
                    last = Some(Word {
                        key: None,
                        span: at..self.at,
                    });
                    (FieldName::Position(field.name), value)
                }
            };
            let end = self.at;
            value.comments.above = gap.above;
            gap = self.gap(continues);
            let beside = gap.beside.take();
            self.comment_beside(
                start,
                beside,
                &mut record.comments,
                Some(&mut value.comments),
            );
            match field {
                FieldName::Position(name) => record.table.entries.push(Entry {
                    key: name.to_owned(),
                    value,
                    key_span: None,
                }),
                FieldName::Written(path) => {
                    self.insert(&mut record.table, &path, value, at..end)?;
                }
            }
        }
        record.table.closing = gap.above;
        Ok(record)
    }

    /// Pass the block whose `{` is here, after `gap`, and the end of the `record` that starts at
    /// `start`, which it is the last field of.
    fn block_field(
        &mut self,
        shape: &RecordType,
        continues: Continues<'_>,
        start: usize,
        record: &mut Record,
        gap: Gap,
    ) -> Result<(), SyntaxError> {
        let at = self.at;
        let Some(field) = shape.block else {
            return Err(SyntaxError::new(
                self.word(),
                format!("{} takes no block of lines", shown(shape)),
            ));
        };
        self.at += 1;
        let mut opening = Vec::new();
        if let Some(comment) = self.block_opening(at)? {
            match self.text[start..at].contains('\n') {
                true => opening.push(Line::Comment(comment)),
                false => record.comments.beside = Some(comment),
            }
        }
        let mut value = self.block(at, field, opening)?;
        value.comments.above = gap.above;
        let end = self.gap(continues);
        if end.more {
            return Err(SyntaxError::new(
                self.word(),
                "the record above ended at its `}`: an attribute goes before the `{`, and another \
                 record starts at the left margin",
            ));
        }
        value.comments.beside = end.beside.map(|(_, comment)| comment);
        record.table.entries.push(Entry {
            key: field.to_owned(),
            value,
            key_span: None,
        });
        record.table.closing = end.above;
        Ok(())
    }

    /// Pass the attribute here, whose key is `parts` and whose `=` is at `equals`, for its value.
    fn attribute(
        &mut self,
        shape: &RecordType,
        parts: &[KeyPart],
        equals: usize,
        is_spaced: bool,
    ) -> Result<Value, SyntaxError> {
        let start = self.at;
        let written = self.text[start..equals].trim_end();
        let refused = |message: String| Err(SyntaxError::new(start..equals + 1, message));
        let is_entry = shape.is_clone_list_entry();
        self.at = equals + 1;
        if is_spaced {
            return refused(format!(
                "`{written} =` is TOML: write `{written}=<value>`, with no space around the `=`"
            ));
        }
        if self.is_between_words() {
            let or_empty = match is_entry {
                true => "",
                false => ", or `\"\"` for an empty one",
            };
            return refused(format!(
                "`{written}=` has no value: write it right after the `=`{or_empty}"
            ));
        }
        if parts.len() > MAX_KEY_PARTS {
            return refused(format!(
                "a key has at most {MAX_KEY_PARTS} parts: put a part that has a dot in it in quotes"
            ));
        }
        let name = parts[0].name.as_str();
        let field = shape.attributes().find(|field| field.name == name);
        if field.is_none() {
            if shape.positional.iter().any(|field| field.name == name) {
                return refused(format!(
                    "`{name}` is written without a key: {} starts with {}",
                    shown(shape),
                    positions(shape)
                ));
            }
            if shape.block == Some(name) {
                return refused(format!(
                    "`{name}` is written as a block of lines between `{{` and `}}`, without a key"
                ));
            }
            if !is_entry && (name == TYPE || name == ID) {
                return refused(format!(
                    "`{name}` is written without a key, at the start of the record, as in \
                     `zshrc: symlink files/zshrc ~/.zshrc`"
                ));
            }
            if shape.positional.iter().any(|field| field.name == VALUE) {
                return refused(format!(
                    "{} takes no `{name}`: if this is the value, put it in quotes",
                    shown(shape)
                ));
            }
        }
        let kind = kind_at(field, parts.get(1).map(|part| part.name.as_str()));
        if kind == Kind::Data && parts.len() > 1 {
            let end = self.toml_end(self.at, false)?;
            let last = parts.last().map_or(start, |part| part.span.start);
            let value = toml::read_value(self.text, last..end)?;
            self.at = end;
            return Ok(value);
        }
        let named = Named {
            name: written,
            has_key: true,
            is_scalar: is_entry,
        };
        self.value(kind, named)
    }

    /// What is wrong with the value here, which has no key and no position left for it.
    fn misplaced(
        &self,
        shape: &RecordType,
        continues: Continues<'_>,
        last: Option<Word>,
    ) -> SyntaxError {
        let word = self.word();
        let refused = |message| SyntaxError::new(word.clone(), message);
        if self.starts_line(self.at) {
            let start = match continues {
                Continues::Indented if shape.is_clone_list_entry() => {
                    "an entry starts at the left margin"
                }
                Continues::Indented => "a record or section starts at the left margin",
                Continues::Past(_) => "every case is indented as far as the first",
            };
            return refused(format!(
                "is this line indented by mistake? {start}, and {} takes no more values here",
                shown(shape)
            ));
        }
        let previous = last.as_ref().map(|last| &self.text[last.span.clone()]);
        let is_quoted = previous.is_none_or(|text| text.ends_with(['"', '\'', ']']));
        match (last, previous) {
            (
                Some(Word {
                    key: Some(key),
                    span,
                }),
                _,
            ) if !is_quoted => {
                let whole = &self.text[key.end + 1..self.value_end()];
                let key = &self.text[span.start..key.end];
                let shown = match whole.contains(['"', '\\', '\n']) {
                    true => "...",
                    false => whole,
                };
                refused(format!(
                    "a value with a space in it needs quotes, as in `{key}=\"{shown}\"`"
                ))
            }
            (Some(Word { key: Some(_), .. }), _) => refused(format!(
                "a value without a key goes before the first `key=value`: {} starts with {}",
                shown(shape),
                positions(shape)
            )),
            _ => refused(format!(
                "one value too many: {} takes {}; a value with a space in it needs quotes",
                shown(shape),
                positions(shape)
            )),
        }
    }

    /// Where a value that goes on here without quotes seems to end: at the next attribute or
    /// comment, or with its line.
    fn value_end(&self) -> usize {
        let mut words = self.clone();
        let mut end = self.at;
        while words
            .next()
            .is_some_and(|next| !['\n', '#'].contains(&next))
        {
            let is_attribute = words
                .assigned_key()
                .is_some_and(|(_, _, is_spaced)| !is_spaced);
            if is_attribute {
                break;
            }
            end = words.word().end;
            words.at = end;
            words.space();
        }
        end
    }

    /// Put `value` in `table` at `path`, written at `written`.
    fn insert(
        &self,
        table: &mut Table,
        path: &[KeyPart],
        value: Value,
        written: Range<usize>,
    ) -> Result<(), SyntaxError> {
        let Some((part, rest)) = path.split_first() else {
            return Ok(());
        };
        let index = table
            .entries
            .iter()
            .position(|entry| entry.key == part.name);
        let index = match index {
            None if rest.is_empty() => {
                table.entries.push(Entry {
                    key: part.name.clone(),
                    value,
                    key_span: Some(part.span.clone()),
                });
                return Ok(());
            }
            None => {
                table.entries.push(Entry {
                    key: part.name.clone(),
                    value: Value {
                        content: Content::Table(Table::default()),
                        comments: Comments::default(),
                        span: Some(written.clone()),
                    },
                    key_span: Some(part.span.clone()),
                });
                table.entries.len() - 1
            }
            Some(index) => index,
        };
        let entry = &mut table.entries[index];
        // A table written as a value is whole, and only dotted keys add to one another's.
        let is_whole = entry
            .value
            .span
            .as_ref()
            .is_some_and(|span| self.text[span.clone()].starts_with('{'));
        match &mut entry.value.content {
            Content::Table(inner) if !rest.is_empty() && !is_whole => {
                self.insert(inner, rest, value, written)
            }
            content => {
                let name = &part.name;
                let is_repeat = rest.is_empty() && (is_whole || content.as_table().is_none());
                let message = match is_repeat {
                    true => format!("`{name}` is written twice"),
                    false => {
                        format!("`{name}` has either one value or fields of its own, not both")
                    }
                };
                Err(SyntaxError {
                    first: entry.key_span.clone(),
                    ..SyntaxError::new(part.span.clone(), message)
                })
            }
        }
    }

    /// Read the rest of the variable `name`: one value, a command, or a block of cases.
    fn variable(
        &mut self,
        name: &str,
        start: usize,
        record: Record,
        gap: Gap,
    ) -> Result<Value, SyntaxError> {
        let record = self.fields(&VARIABLE, Continues::Indented, start, record, gap)?;
        if record.table.entries.is_empty() {
            return Err(SyntaxError::new(
                record.header,
                format!(
                    "`{name}` has no value: write one after the colon, such as `\"\"` for an \
                     empty one{}",
                    match self.record_follows() {
                        true => "; is the next line missing its indentation?",
                        false => "",
                    }
                ),
            ));
        }
        let other = record.table.entries.iter().find(|entry| entry.key != VALUE);
        if let Some(other) = other
            && record.table.entry(VALUE).is_some()
        {
            let span = other.key_span.as_ref().or(other.value.span.as_ref());
            return Err(SyntaxError::new(
                span.cloned().unwrap_or_default(),
                format!(
                    "`{name}` already has a value, so it takes nothing else: write a command as \
                     `command=<command>`, or a choice as a block with one case to a line"
                ),
            ));
        }
        Ok(record.into_only(VALUE))
    }

    /// Pass the candidate here, and add it to its list in `lists`.
    fn candidate(&mut self, lists: &mut Table, record: Record) -> Result<(), SyntaxError> {
        let start = self.at;
        let word = self.word();
        let name = &self.text[word.clone()];
        let Some((list, shape)) = CANDIDATES.iter().find(|(_, shape)| shape.name == name) else {
            return Err(SyntaxError::new(
                word,
                format!(
                    "a record of `[default-disabled]` is `action <id>` or `group <id>`; if this \
                     goes with the record above, {UNINDENTED}"
                ),
            ));
        };
        self.at = word.end;
        let gap = self.gap(Continues::Indented);
        let record = self.fields(shape, Continues::Indented, start, record, gap)?;
        self.require(shape, &record)?;
        let value = record.into_only(ID);
        if lists.entry(list).is_none() {
            lists.entries.push(Entry {
                key: (*list).to_owned(),
                value: Value {
                    content: Content::List(Default::default()),
                    comments: Comments::default(),
                    span: value.span.clone(),
                },
                key_span: None,
            });
        }
        if let Some(Content::List(list)) = lists.get_mut(list).map(|value| &mut value.content) {
            list.items.push(value);
        }
        Ok(())
    }
}
