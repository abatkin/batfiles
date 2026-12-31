//! Write a document in the native format: a line for each record, aligned with the ones around it,
//! or several for one that does not fit.

use super::canonical::{Dotted, dotted, every_line};
use super::data::{self, Strings, literal};
use super::layout::{INDENT, Item, ListNode, Node, columns};
use super::{Output, WriteError, notes, quote, unspaced};
use crate::document::{Comments, Content, Entry, Line, Table, Value};
use crate::native::{
    MAX_KEY_PARTS, OPENER, Place, as_template, is_expression, is_label, is_template, is_word,
    kind_at, literal_of_template, refused_character,
};
use crate::path::FieldPath;
use crate::records::{
    ACTIONS, CANDIDATES, CASE, FORGE, Kind, REMOTES, RecordType, SECTIONS, VARIABLE, typed,
};

/// The longest value that the ones below it are aligned past.
const MAX_ALIGNED: usize = 40;

/// A record whose words are decided, but not its lines.
struct Record {
    /// Its name and a colon.
    label: Option<String>,
    /// The type it writes.
    type_name: Option<&'static str>,
    /// Its values without a key.
    positional: Vec<Word>,
    /// Its values with a key, in the order they were written.
    attributes: Vec<Word>,
    block: Option<Block>,
    comments: Comments,
    /// The comments after its last field.
    closing: Vec<Line>,
}

/// The lines of a record after the brace that opens its block, through the one that closes it.
struct Block {
    text: String,
    /// The comment beside the closing brace.
    beside: Option<String>,
}

/// One line of a record without its indentation, or as many as a value on it takes.
struct RenderedLine {
    text: String,
    comments: Comments,
}

/// One value of a record.
struct Word {
    /// Its key and `=`, or nothing.
    key: String,
    node: Node,
    comments: Comments,
}

/// How wide the columns are that the records of one block share, each with the space after it.
#[derive(Default)]
struct Columns {
    label: usize,
    type_name: usize,
    value: usize,
}

pub(super) fn write(sections: Table, width: usize) -> Result<String, WriteError> {
    let mut output = Output::default();
    for section in &sections.entries {
        self::section(&mut output, section, width)?;
    }
    Ok(output.finish(&sections.closing))
}

fn section(output: &mut Output, section: &Entry, width: usize) -> Result<(), WriteError> {
    let Entry { key, value, .. } = section;
    let path = FieldPath::default().key(key);
    if let Content::Data(data) = &value.content {
        return data::section(output, value, data, width);
    }
    if !SECTIONS.contains(&key.as_str()) {
        let message = format!("the native format has no `{key}` section");
        return Err(WriteError::new(&path, message));
    }
    let records = records(key, &value.content, &path, width)?;
    output.blank();
    output.lines(unspaced(&value.comments.above), 0);
    output.line(0, &format!("[{key}]"), value.comments.beside.as_deref());
    write_records(output, records, 0, width);
    Ok(())
}

/// The records of the section `name`, which is at `path`.
fn records(
    name: &str,
    content: &Content,
    path: &FieldPath,
    width: usize,
) -> Result<Vec<Record>, WriteError> {
    let is_list = name == "actions";
    let mut records = Vec::new();
    match content {
        Content::List(actions) if is_list => {
            for (index, action) in actions.items.iter().enumerate() {
                let path = path.clone().index(index);
                let shape = record_type(ACTIONS, "action", action, &path)?;
                records.push(record(shape, None, action, &path, width)?);
            }
        }
        Content::Table(table) if name == "default-disabled" => {
            for entry in &table.entries {
                let path = path.clone().key(&entry.key);
                let shape = CANDIDATES.iter().find(|(name, _)| *name == entry.key);
                let (Some((_, shape)), Content::List(list)) = (shape, &entry.value.content) else {
                    return Err(unwritable(&path, &entry.value.content));
                };
                for (index, candidate) in list.items.iter().enumerate() {
                    let path = path.clone().index(index);
                    records.push(record(shape, None, candidate, &path, width)?);
                }
            }
        }
        Content::Table(table) if !is_list => {
            for Entry { key, value, .. } in &table.entries {
                let path = path.clone().key(key);
                let shape = match name {
                    "remotes" => record_type(REMOTES, "remote", value, &path)?,
                    "forges" => &FORGE,
                    _ => &VARIABLE,
                };
                records.push(record(shape, Some(key), value, &path, width)?);
            }
        }
        content => return Err(unwritable(path, content)),
    }
    Ok(records)
}

/// Which of `types` describes `record`, which is a `noun` in an error.
fn record_type(
    types: &'static [RecordType],
    noun: &str,
    record: &Value,
    path: &FieldPath,
) -> Result<&'static RecordType, WriteError> {
    if let Some(shape) = typed(types, record) {
        return Ok(shape);
    }
    let Content::Table(table) = &record.content else {
        return Err(unwritable(path, &record.content));
    };
    let field = path.clone().key("type");
    Err(match table.get("type").map(|value| &value.content) {
        Some(Content::String(name)) => WriteError::new(
            &field,
            format!(
                "`{}` is an unknown {noun} type, and the native format starts a record with its type",
                quote::dotted_key(&[name])
            ),
        ),
        Some(content) => unwritable(&field, content),
        None => WriteError::new(
            path,
            format!("this {noun} has no `type`, which the native format starts a record with"),
        ),
    })
}

/// Why `content` cannot be written at `path`.
fn unwritable(path: &FieldPath, content: &Content) -> WriteError {
    let what = match content {
        Content::String(_) => "this text",
        Content::Integer(_) | Content::Float(_) => "a number",
        Content::Boolean(_) => "`true` or `false` without quotes",
        Content::Datetime(_) => "a date or time",
        Content::List(_) => "a list",
        Content::Table(_) | Content::Data(_) => "a table",
    };
    WriteError::new(path, format!("the native format cannot write {what} here"))
}

/// The record at `path`, which `shape` describes and `label` names if it is given. A record that is
/// only a value has no table.
fn record(
    shape: &'static RecordType,
    label: Option<&str>,
    record: &Value,
    path: &FieldPath,
    width: usize,
) -> Result<Record, WriteError> {
    let is_candidate = CANDIDATES.iter().any(|(_, one)| one.name == shape.name);
    let mut written = Record {
        label: label.map(|label| self::label(label, path)).transpose()?,
        type_name: shape.writes_type().then_some(shape.name),
        positional: Vec::new(),
        attributes: Vec::new(),
        block: None,
        comments: record.comments.clone(),
        closing: Vec::new(),
    };
    let Content::Table(table) = &record.content else {
        let first = shape.positional.first();
        let Some(field) = first.filter(|_| is_candidate || shape.name == VARIABLE.name) else {
            return Err(unwritable(path, &record.content));
        };
        written.positional.push(Word {
            key: String::new(),
            node: word(&record.content, field.kind, Place::Position, path)?,
            comments: Comments::default(),
        });
        return Ok(written);
    };
    // One that is only an ID is read as that ID, and this is not one that can be.
    if is_candidate
        && let [Entry { key, value, .. }] = table.entries.as_slice()
        && key == "id"
    {
        return Err(unwritable(&path.clone().key(key), &value.content));
    }
    written.closing = notes(&table.closing);
    for (index, field) in shape.positional.iter().enumerate() {
        // The only values that can be left out have a command in their place.
        let is_alternative = field.name == "value";
        if table.get(field.name).is_none() && !is_alternative {
            return Err(WriteError::new(
                path,
                format!(
                    "`{}` is missing, and the native format writes value {} of this record without \
                     a name",
                    field.name,
                    index + 1
                ),
            ));
        }
    }
    for Entry { key, value, .. } in &table.entries {
        let path = path.clone().key(key);
        let position = shape.positional.iter().find(|field| field.name == key);
        match (key.as_str(), position) {
            ("id", None) if label.is_none() && shape.writes_type() => match &value.content {
                Content::String(id) => written.label = Some(self::label(id, &path)?),
                content => return Err(unwritable(&path, content)),
            },
            ("type", None) if shape.writes_type() && !is_candidate => {}
            // A variable that is a table is never only a value.
            (_, Some(field)) if shape.name != VARIABLE.name => written.positional.push(Word {
                key: String::new(),
                node: word(&value.content, field.kind, Place::Position, &path)?,
                comments: Comments::default(),
            }),
            (key, None) if shape.block == Some(key) => {
                written.block = Some(block(key, value, &path, width)?);
            }
            _ => attribute(shape, key, value, &path, &mut written.attributes)?,
        }
    }
    if let (Some(name), None) = (shape.block, &written.block)
        && shape.name != VARIABLE.name
    {
        let message = format!("`{name}` is missing, which the native format writes as a block");
        return Err(WriteError::new(path, message));
    }
    if written.starts_with_attribute() {
        if written.attributes.is_empty() && written.block.is_none() {
            return Err(WriteError::new(
                path,
                "the native format cannot write this without a value",
            ));
        }
        if shape.name == CASE.name && table.get("command").is_none() {
            return Err(WriteError::new(
                path,
                "a case that the native format can write has a value or a `command`",
            ));
        }
        // It is on the record's own line, and what is above or beside that is about the record.
        if let Some(first) = written.attributes.first_mut() {
            let lines = every_line(&mut first.comments);
            written.comments.above.extend(notes(&lines));
        }
    }
    Ok(written)
}

fn label(label: &str, path: &FieldPath) -> Result<String, WriteError> {
    match is_label(label) {
        true => Ok(format!("{label}:")),
        false => Err(WriteError::new(
            path,
            format!(
                "the native format cannot start a record with the name {}",
                quote::double(label)
            ),
        )),
    }
}

/// Add the attribute `name`, with a word for each field if it is a table.
fn attribute(
    shape: &RecordType,
    name: &str,
    value: &Value,
    path: &FieldPath,
    words: &mut Vec<Word>,
) -> Result<(), WriteError> {
    let field = shape.attributes().find(|field| field.name == name);
    // The reader takes these for something else, or for a value whose quotes are missing.
    let is_refused = ["id", "type"].contains(&name)
        || shape.positional.iter().any(|field| field.name == "value");
    if field.is_none() && is_refused {
        return Err(WriteError::new(
            path,
            format!("the native format has no `{name}` here"),
        ));
    }
    let is_data = field.is_some_and(|field| field.kind == Kind::Data);
    let goes_on = |key: &[String], value: &Value| {
        let is_only =
            || matches!(&value.content, Content::Table(table) if table.entries.len() == 1);
        // The braces of a table can be one level more than is read.
        let is_too_deep = || literal(value, Strings::Plain, path).is_err();
        key.len() < MAX_KEY_PARTS && (!is_data || key.len() == 1 || is_only() || is_too_deep())
    };
    let mut fields = Vec::new();
    dotted(vec![name.to_owned()], value.clone(), &goes_on, &mut fields);
    for Dotted { key, value } in fields {
        let path = key[1..]
            .iter()
            .fold(path.clone(), |path, part| path.key(part));
        let node = if is_data && key.len() > 1 {
            literal(&value, Strings::Plain, &path)?
        } else {
            let kind = kind_at(field, key.get(1).map(String::as_str));
            word(&value.content, kind, Place::Attribute, &path)?
        };
        words.push(Word {
            key: format!("{}=", quote::dotted_key(&key)),
            node,
            comments: value.comments,
        });
    }
    Ok(())
}

/// `content`, which is read as `kind` says, at `place`.
fn word(content: &Content, kind: Kind, place: Place, path: &FieldPath) -> Result<Node, WriteError> {
    let text = match content {
        Content::Table(_) if kind == Kind::RepositoryPath => {
            return Err(WriteError::new(
                path,
                "the native format writes a remote's path as `@remote/path`, which cannot say what \
                 this table does",
            ));
        }
        Content::List(list) if place != Place::Item => {
            let items = list.items.iter().enumerate().map(|(index, item)| {
                let path = path.clone().index(index);
                Ok(Item {
                    node: word(&item.content, kind, Place::Item, &path)?,
                    comments: item.comments.clone(),
                })
            });
            return Ok(Node::List(ListNode {
                items: items.collect::<Result<_, _>>()?,
                closing: list.closing.clone(),
                is_block: false,
            }));
        }
        Content::Boolean(boolean) => boolean.to_string(),
        Content::String(text) => {
            let is_template = [Kind::Template, Kind::Templates].contains(&kind);
            // The last spelling can hold any text, so what is wrong in that is wrong in the text.
            let mut why = None;
            for written in spellings(text, is_template) {
                match is_word(&written, kind, place, content) {
                    Ok(true) => return Ok(Node::Text(written)),
                    Ok(false) => why = None,
                    Err(error) => why = Some(error.message),
                }
            }
            return Err(match why {
                Some(why) => WriteError::new(
                    path,
                    format!("the native format cannot write this text: {why}"),
                ),
                None => unwritable(path, content),
            });
        }
        content => return Err(unwritable(path, content)),
    };
    match is_word(&text, kind, place, content) {
        Ok(true) => Ok(Node::Text(text)),
        _ => Err(unwritable(path, content)),
    }
}

/// The ways to write `text`, the best first. Not every one is always read as `text` again.
fn spellings(text: &str, is_template: bool) -> Vec<String> {
    let is_bare = !text.contains('\n') && !quote::needs_escape(text);
    let bare = is_bare.then(|| text.to_owned());
    let plain = match is_template {
        true => literal_of_template(text),
        false => Some(text.to_owned()),
    };
    let quoted = match plain {
        None => vec![quote::double(text)],
        Some(plain) if plain.contains(OPENER) => {
            let escaped = as_template(&plain);
            let literal = quote::single(&plain).into_iter();
            return literal.chain([quote::double(&escaped)]).collect();
        }
        Some(plain) => vec![quote::string(&plain)],
    };
    bare.into_iter().chain(quoted).collect()
}

/// The block that the field `name` is written as.
fn block(name: &str, value: &Value, path: &FieldPath, width: usize) -> Result<Block, WriteError> {
    let Content::List(list) = &value.content else {
        return Err(unwritable(path, &value.content));
    };
    let mut output = Output::default();
    if name == "values" {
        for (index, item) in list.items.iter().enumerate() {
            let line = assignment(item, &path.clone().index(index), width)?;
            let above = &item.comments.above;
            let above = if index == 0 { unspaced(above) } else { above };
            output.lines(above, INDENT);
            output.line(INDENT, &line, item.comments.beside.as_deref());
        }
    } else {
        let cases = list.items.iter().enumerate();
        let cases = cases.map(|(index, case)| {
            let path = path.clone().index(index);
            match &case.content {
                Content::Table(_) => record(&CASE, None, case, &path, width),
                content => Err(unwritable(&path, content)),
            }
        });
        write_records(&mut output, cases.collect::<Result<_, _>>()?, INDENT, width);
    }
    let last = list.closing.iter().rposition(|line| *line != Line::Blank);
    let closing = &list.closing[..last.map_or(0, |last| last + 1)];
    let closing = if list.items.is_empty() {
        unspaced(closing)
    } else {
        closing
    };
    output.lines(closing, INDENT);
    output.text.push('}');
    Ok(Block {
        text: output.text,
        beside: value.comments.beside.clone(),
    })
}

/// One line of an `edit-config` block, or as many as its value takes.
fn assignment(value: &Value, path: &FieldPath, width: usize) -> Result<String, WriteError> {
    let Content::Table(table) = &value.content else {
        return Err(unwritable(path, &value.content));
    };
    let mut keys = Vec::new();
    if let Some(Content::List(list)) = table.get("path").map(|path| &path.content) {
        for (index, key) in list.items.iter().enumerate() {
            match &key.content {
                Content::String(key) => keys.push(key),
                content => return Err(unwritable(&path.clone().key("path").index(index), content)),
            }
        }
    }
    if keys.is_empty() {
        return Err(WriteError::new(
            path,
            "the native format cannot write an assignment without a `path`",
        ));
    }
    let key = quote::dotted_key(&keys);
    let sources: Vec<&Entry> = table
        .entries
        .iter()
        .filter(|entry| entry.key != "path")
        .collect();
    let [
        Entry {
            key: source, value, ..
        },
    ] = sources.as_slice()
    else {
        let names: Vec<String> = sources
            .iter()
            .map(|entry| format!("`{}`", entry.key))
            .collect();
        return Err(WriteError::new(
            path,
            format!(
                "the assignment to `{key}` has {}, and the native format writes exactly one of \
                 `value`, `expression`, and `template`",
                match names.is_empty() {
                    true => "none of them".to_owned(),
                    false => names.join(" and "),
                }
            ),
        ));
    };
    let path = path.clone().key(source);
    let refused = |why: &str| {
        WriteError::new(
            &path,
            format!("the native format cannot write the `{source}` assigned to `{key}`: {why}"),
        )
    };
    let node = match (source.as_str(), &value.content) {
        ("value", _) => literal(value, Strings::Escaped, &path)?,
        ("template", Content::String(template)) => {
            let written = quote::double(template);
            match is_template(&written, template) {
                Ok(true) => Node::Text(written),
                Ok(false) => return Err(refused("it is read as something else")),
                Err(error) => return Err(refused(&error.message)),
            }
        }
        ("expression", Content::String(expression)) => {
            // One in a string or a comment has an escape by now.
            if let Some(character) = refused_character(expression) {
                return Err(refused(&format!(
                    "it has the control character U+{:04X} after a backslash or outside a string, \
                     where no expression can have one",
                    u32::from(character)
                )));
            }
            let written = format!("{OPENER}{expression}}}");
            match is_expression(&written, expression) {
                Ok(true) => Node::Text(written),
                Ok(false) => return Err(refused("it is read as something else")),
                Err(error) => return Err(refused(&error.message)),
            }
        }
        _ => return Err(refused("no such assignment is valid")),
    };
    let start = format!("{key} = ");
    let text = node.laid_out(INDENT, INDENT + columns(&start), 0, width);
    Ok(start + &text)
}

/// Write `records`, each indented by `indent`, aligning those with no blank line between them.
fn write_records(output: &mut Output, mut records: Vec<Record>, indent: usize, width: usize) {
    if let Some(first) = records.first_mut() {
        first.comments.above = unspaced(&first.comments.above).to_vec();
    }
    let mut rest = records.as_mut_slice();
    while !rest.is_empty() {
        let starts_block = |record: &Record| record.comments.above.contains(&Line::Blank);
        let next = rest.iter().skip(1).position(starts_block);
        let (block, after) = rest.split_at_mut(next.map_or(rest.len(), |next| next + 1));
        if block.iter().any(|record| record.label.is_some()) {
            for record in block.iter_mut() {
                record.label.get_or_insert_with(|| "-".to_owned());
            }
        }
        let shared = Columns::of(block);
        for record in block {
            record.write(output, &shared, indent, width);
        }
        rest = after;
    }
}

impl Columns {
    fn of(block: &[Record]) -> Self {
        let widest = |of: &dyn Fn(&Record) -> usize| match block.iter().map(of).max() {
            None | Some(0) => 0,
            Some(widest) => widest + 1,
        };
        Self {
            label: widest(&|record| record.label.as_deref().map_or(0, columns)),
            type_name: widest(&|record| record.type_name.map_or(0, columns)),
            value: widest(&|record| match record.positional.as_slice() {
                [first, _, ..] => first
                    .node
                    .one_line()
                    .map(|value| columns(&value))
                    .filter(|length| *length <= MAX_ALIGNED)
                    .unwrap_or(0),
                _ => 0,
            }),
        }
    }
}

/// Add `word` to the line `text` at `column`, or after a space if the line is longer than that.
fn align(text: &mut String, column: usize, word: &str) {
    if !text.is_empty() {
        let missing = column.saturating_sub(columns(text)).max(1);
        text.extend(std::iter::repeat_n(' ', missing));
    }
    text.push_str(word);
}

impl RenderedLine {
    fn plain(text: String) -> Self {
        Self {
            text,
            comments: Comments::default(),
        }
    }
}

impl Record {
    /// Whether nothing comes before its first attribute but a label.
    fn starts_with_attribute(&self) -> bool {
        self.type_name.is_none() && self.positional.is_empty()
    }

    /// The words that are always on the first line if they fit, and the attributes that have lines
    /// of their own if not all fit.
    fn words(&self) -> (&[Word], &[Word]) {
        match self.starts_with_attribute() {
            true => self.attributes.split_at(self.attributes.len().min(1)),
            false => (&self.positional, &self.attributes),
        }
    }

    fn write(&mut self, output: &mut Output, shared: &Columns, indent: usize, width: usize) {
        let inner = indent + INDENT;
        // What the comment beside a word goes after ends its line, so a brace cannot follow it.
        if self.block.is_some()
            && let Some(last) = self.attributes.last_mut()
        {
            let beside = last.comments.beside.take().map(Line::Comment);
            last.comments.above.extend(beside);
        }
        let mut lines = match self.one_line(shared) {
            Some(line) if indent + columns(&line) + self.brace().len() <= width => {
                vec![RenderedLine::plain(line)]
            }
            _ => self.many_lines(shared, indent, width),
        };
        if let Some(last) = lines.last_mut() {
            last.text.push_str(self.brace());
        }
        // A comment on the first line is the record's only while that line is not a longer value.
        if lines[0].text.contains('\n') {
            let beside = self.comments.beside.take().map(Line::Comment);
            self.comments.above.extend(beside);
        }
        output.lines(&self.comments.above, indent);
        for (index, RenderedLine { text, comments }) in lines.iter().enumerate() {
            let (indent, beside) = match index {
                0 => (indent, &self.comments.beside),
                _ => (inner, &comments.beside),
            };
            output.lines(&comments.above, inner);
            output.line(indent, text, beside.as_deref());
        }
        if let Some(Block { text, beside }) = &self.block {
            output.line(0, text, beside.as_deref());
        }
        output.lines(&self.closing, inner);
    }

    /// What the last line before the block ends with.
    fn brace(&self) -> &'static str {
        match self.block {
            Some(_) => " {",
            None => "",
        }
    }

    /// The label and the type.
    fn start(&self, shared: &Columns) -> String {
        let mut line = self.label.clone().unwrap_or_default();
        if let Some(type_name) = self.type_name {
            align(&mut line, shared.label, type_name);
        }
        line
    }

    /// Where the first value starts.
    fn value_column(&self, shared: &Columns) -> usize {
        shared.label + shared.type_name
    }

    /// The first line with the words that are always on it, if they can be.
    fn first_line(&self, shared: &Columns) -> Option<String> {
        let mut line = self.start(shared);
        let mut column = self.value_column(shared);
        for word in self.words().0 {
            let value = format!("{}{}", word.key, word.node.one_line()?);
            align(&mut line, column, &value);
            column += shared.value;
        }
        Some(line)
    }

    fn one_line(&self, shared: &Columns) -> Option<String> {
        let mut line = self.first_line(shared)?;
        let (first, rest) = self.words();
        for (index, word) in rest.iter().enumerate() {
            if word.comments.beside.is_some() || !notes(&word.comments.above).is_empty() {
                return None;
            }
            let value = format!("{}{}", word.key, word.node.one_line()?);
            let column = match index == 0 && first.is_empty() {
                true => self.value_column(shared),
                false => 0,
            };
            align(&mut line, column, &value);
        }
        Some(line)
    }

    /// Every line up to the block, the first of which has only the record's comments.
    fn many_lines(&self, shared: &Columns, indent: usize, width: usize) -> Vec<RenderedLine> {
        let inner = indent + INDENT;
        let brace = self.brace().len();
        let (first, rest) = self.words();
        let last_value = rest.is_empty();
        let mut lines = Vec::new();
        let after = if last_value { brace } else { 0 };
        match self.first_line(shared) {
            Some(line) if indent + columns(&line) + after <= width => {
                lines.push(RenderedLine::plain(line));
            }
            _ => {
                let mut line = self.start(shared);
                for (index, word) in first.iter().enumerate() {
                    let after = if last_value && index + 1 == first.len() {
                        brace
                    } else {
                        0
                    };
                    if index == 0 {
                        align(&mut line, self.value_column(shared), &word.key);
                        let column = indent + columns(&line);
                        line.push_str(&word.node.laid_out(indent, column, after, width));
                    } else {
                        lines.push(RenderedLine::plain(line));
                        line = word.node.laid_out(inner, inner, after, width);
                    }
                }
                lines.push(RenderedLine::plain(line));
            }
        }
        for (index, word) in rest.iter().enumerate() {
            let after = if index + 1 == rest.len() { brace } else { 0 };
            let column = inner + columns(&word.key);
            let value = word.node.laid_out(inner, column, after, width);
            lines.push(RenderedLine {
                text: format!("{}{value}", word.key),
                comments: Comments {
                    above: notes(&word.comments.above),
                    beside: word.comments.beside.clone(),
                },
            });
        }
        lines
    }
}
