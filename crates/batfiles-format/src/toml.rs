//! Read TOML into a [`Document`]. `toml_edit` decides what the text means; this puts its tables
//! back in the order they were written, and gives each comment to the value it goes with.

use std::collections::BTreeMap;
use std::ops::Range;

use toml_edit::{InlineTable, Item, Key, TableLike};
use toml_parser::lexer::TokenKind;

use crate::credentials::may_hold_credentials;
use crate::document::{Comments, Data, Document, Entry, Kind, Line, List, Table, Value};

/// The section kept as text.
const DATA: &str = "data";

/// Why text is not TOML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    /// What is wrong, without its place.
    pub message: String,
    /// The bytes of the text it is about.
    pub span: Range<usize>,
    /// For a key that cannot be written twice, the bytes of the one written first.
    pub first: Option<Range<usize>>,
}

pub(crate) fn read(text: &str) -> Result<Document, SyntaxError> {
    let parsed = toml_edit::Document::parse(text).map_err(|error| {
        let span = error.span().unwrap_or(0..0);
        SyntaxError {
            message: error.message().to_owned(),
            first: earlier_key(text, &span),
            span,
        }
    })?;
    Ok(convert(text, &parsed))
}

/// Whether the line of `text` that holds byte `at` may hold a credential, or a part of one whose
/// name or beginning is on an earlier line. `text` need not be valid.
pub fn line_may_hold_credentials(text: &str, at: usize) -> bool {
    let (start, _) = line_around(text, at);
    // The header the line is under, and the brackets open where it starts.
    let mut header = None;
    let mut open = Vec::new();
    let mut starts_statement = true;
    for token in toml_parser::Source::new(text).lex() {
        let position = token.span().start();
        if position >= start {
            break;
        }
        match token.kind() {
            TokenKind::Whitespace | TokenKind::Comment => continue,
            TokenKind::Newline => {
                starts_statement |= open.is_empty();
                continue;
            }
            TokenKind::LeftSquareBracket | TokenKind::LeftCurlyBracket => {
                if starts_statement {
                    header = Some(position);
                }
                open.push(position);
            }
            TokenKind::RightSquareBracket | TokenKind::RightCurlyBracket => {
                open.pop();
            }
            _ => {}
        }
        starts_statement = false;
    }
    let named_by_header = header.is_some_and(|header| {
        let line = line_in_full(text, header);
        may_hold_credentials(&line.replace(['[', ']'], " = "))
    });
    named_by_header
        || open
            .into_iter()
            .chain([at])
            .any(|at| may_hold_credentials(line_in_full(text, at)))
}

/// The line of `text` that holds byte `at`, with the lines before and after it that a string
/// joins to it.
fn line_in_full(text: &str, at: usize) -> &str {
    let (mut start, mut end) = line_around(text, at);
    let strings: Vec<_> = toml_parser::Source::new(text)
        .lex()
        .map(|token| token.span())
        .filter(|span| text[span.start()..span.end()].trim_end().contains('\n'))
        .collect();
    for string in strings.iter().rev() {
        if string.start() < end && string.end() > start {
            start = start.min(line_around(text, string.start()).0);
        }
    }
    for string in &strings {
        if string.start() < end && string.end() > start {
            end = end.max(line_around(text, string.end()).1);
        }
    }
    &text[start..end]
}

/// The bounds of the line that holds byte `at`, without its newline.
fn line_around(text: &str, at: usize) -> (usize, usize) {
    let start = text[..at].rfind('\n').map_or(0, |newline| newline + 1);
    let end = text[at..]
        .find('\n')
        .map_or(text.len(), |length| at + length);
    (start, end)
}

/// If what is wrong at `span` is a key its table already has, where that table first has it. The
/// parser reports only the later one, so give that one a name of its own and look beside it. Text
/// with another error after its line is read only as far as that line.
fn earlier_key(text: &str, span: &Range<usize>) -> Option<Range<usize>> {
    let repeated: Key = text.get(span.clone())?.parse().ok()?;
    let mut name = "repeated".to_owned();
    while text.contains(&name) {
        name.push('-');
    }
    let (_, line_end) = line_around(text, span.end);
    [text.len(), line_end].into_iter().find_map(|end| {
        let renamed = format!("{}{name}{}", &text[..span.start], &text[span.end..end]);
        let parsed = toml_edit::Document::parse(renamed.as_str()).ok()?;
        let document = convert(&renamed, &parsed);
        table_with(&document.sections, &name)?
            .entry(repeated.get())?
            .key_span
            .clone()
            .filter(|first| first.end <= span.start)
    })
}

/// `table`, or the first table at any depth in it, that has `key`.
fn table_with<'t>(table: &'t Table, key: &str) -> Option<&'t Table> {
    fn within<'t>(kind: &'t Kind, key: &str) -> Option<&'t Table> {
        match kind {
            Kind::List(list) => list.items.iter().find_map(|item| within(&item.kind, key)),
            kind => table_with(kind.as_table()?, key),
        }
    }
    match table.entry(key) {
        Some(_) => Some(table),
        None => table
            .entries
            .iter()
            .find_map(|entry| within(&entry.value.kind, key)),
    }
}

fn convert(text: &str, parsed: &toml_edit::Document<&str>) -> Document {
    let trailing = parsed.trailing().span();
    let mut sections = table(text, parsed.as_table(), &Placed::Lines);
    if let Some(section) = sections.get_mut(DATA)
        && let Kind::Table(table) = &mut section.kind
    {
        let end = trailing.as_ref().map_or(text.len(), |span| span.start);
        let table = without_comments(std::mem::take(table));
        section.comments = Comments::default();
        section.kind = Kind::Data(Data {
            table,
            text: data_text(text, parsed.as_table(), end),
        });
    }
    Document {
        sections,
        closing: whole_lines(trailing.map_or("", |span| &text[span])),
    }
}

/// How the comments around the fields of a table are found.
enum Placed {
    /// The fields are lines of their own, which the parser gives their comments.
    Lines,
    /// The fields are between braces, and these are the comments of each, by where it starts.
    Between(BTreeMap<usize, Comments>),
}

/// The fields of `source` in the order they were written, which is not the order of a table that
/// was given its header after its first subtable.
fn table(text: &str, source: &dyn TableLike, placed: &Placed) -> Table {
    let mut entries: Vec<Entry> = source
        .iter()
        .filter_map(|(name, _)| source.get_key_value(name))
        .filter_map(|(key, item)| {
            Some(Entry {
                key: key.get().to_owned(),
                key_span: key.span(),
                value: field(text, key, item, placed)?,
            })
        })
        .collect();
    entries.sort_by_key(first_offset);
    Table {
        entries,
        closing: Vec::new(),
    }
}

/// Where `entry`, or the first of the fields within it, starts.
fn first_offset(entry: &Entry) -> usize {
    let own = entry
        .key_span
        .as_ref()
        .map_or(usize::MAX, |span| span.start);
    match &entry.value.kind {
        Kind::Table(table) => table.entries.iter().map(first_offset).fold(own, usize::min),
        _ => own,
    }
}

fn field(text: &str, key: &Key, item: &Item, placed: &Placed) -> Option<Value> {
    Some(match item {
        Item::None => return None,
        // The fields of a table written with dotted keys are placed as its own key is.
        Item::Value(toml_edit::Value::InlineTable(source)) if source.is_dotted() => Value {
            kind: Kind::Table(table(text, source, placed)),
            comments: Comments::default(),
            span: source.span(),
        },
        Item::Value(source) => {
            let comments = match placed {
                Placed::Lines => Comments {
                    above: whole_lines(written(text, key.leaf_decor().prefix())),
                    beside: comment(written(text, source.decor().suffix())),
                },
                Placed::Between(comments) => {
                    comments.get(&key_start(key)).cloned().unwrap_or_default()
                }
            };
            value(text, source, comments)
        }
        Item::Table(source) => header_table(text, source),
        Item::ArrayOfTables(source) => Value {
            kind: Kind::List(List {
                items: source
                    .iter()
                    .map(|table| header_table(text, table))
                    .collect(),
                closing: Vec::new(),
            }),
            comments: Comments::default(),
            span: source.iter().next().and_then(toml_edit::Table::span),
        },
    })
}

/// A table with a header, or one that a header or dotted key within it implies, which has no
/// comments of its own.
fn header_table(text: &str, source: &toml_edit::Table) -> Value {
    Value {
        kind: Kind::Table(table(text, source, &Placed::Lines)),
        comments: Comments {
            above: whole_lines(written(text, source.decor().prefix())),
            beside: comment(written(text, source.decor().suffix())),
        },
        span: source.span(),
    }
}

fn value(text: &str, source: &toml_edit::Value, comments: Comments) -> Value {
    use toml_edit::Value as Source;
    let span = source.span();
    let kind = match source {
        Source::String(text) => Kind::String(text.value().clone()),
        Source::Integer(integer) => Kind::Integer(*integer.value()),
        Source::Float(float) => Kind::Float(*float.value()),
        Source::Boolean(boolean) => Kind::Boolean(*boolean.value()),
        Source::Datetime(datetime) => Kind::Datetime(*datetime.value()),
        Source::Array(array) => {
            let starts: Vec<Range<usize>> =
                array.iter().filter_map(toml_edit::Value::span).collect();
            let (mut comments, closing) = comments_between(text, span.as_ref(), &starts);
            let items = array
                .iter()
                .map(|item| {
                    let start = item.span().map_or(0, |span| span.start);
                    value(text, item, comments.remove(&start).unwrap_or_default())
                })
                .collect();
            Kind::List(List { items, closing })
        }
        Source::InlineTable(inline) => {
            let mut fields = Vec::new();
            fields_between(inline, &mut fields);
            fields.sort_by_key(|field| field.start);
            let (comments, closing) = comments_between(text, span.as_ref(), &fields);
            Kind::Table(Table {
                closing,
                ..table(text, inline, &Placed::Between(comments))
            })
        }
    };
    Value {
        kind,
        comments,
        span,
    }
}

/// Where each `key = value` between the braces of `source` is, dotted keys included.
fn fields_between(source: &InlineTable, fields: &mut Vec<Range<usize>>) {
    for (name, _) in source {
        match source.get_key_value(name) {
            Some((_, Item::Value(toml_edit::Value::InlineTable(dotted)))) if dotted.is_dotted() => {
                fields_between(dotted, fields);
            }
            Some((key, item)) => {
                fields.extend(item.span().map(|span| key_start(key)..span.end));
            }
            None => {}
        }
    }
}

/// Where the `key = value` whose key ends in `key` starts, at the first of its dotted parts.
fn key_start(key: &Key) -> usize {
    let before = key.leaf_decor().prefix().and_then(|space| space.span());
    before
        .or(key.span().map(|span| span.start..span.start))
        .map_or(0, |space| space.end)
}

/// The comments of the items at `spans`, by where each starts, and the lines after the last one,
/// within the brackets or braces at `outer`. What separates two items is only space, comments,
/// and a comma: a comment on the line where an item ends is beside it, and the lines after that
/// are above the next.
fn comments_between(
    text: &str,
    outer: Option<&Range<usize>>,
    spans: &[Range<usize>],
) -> (BTreeMap<usize, Comments>, Vec<Line>) {
    let mut comments: BTreeMap<usize, Comments> = BTreeMap::new();
    let Some(outer) = outer else {
        return (comments, Vec::new());
    };
    let mut from = outer.start + 1;
    let mut previous: Option<usize> = None;
    for span in spans {
        let (beside, above) = separated(&text[from..span.start]);
        let above = give_beside(&mut comments, previous, beside, above);
        comments.entry(span.start).or_default().above = above;
        from = span.end;
        previous = Some(span.start);
    }
    let (beside, closing) = separated(&text[from..outer.end - 1]);
    let closing = give_beside(&mut comments, previous, beside, closing);
    (comments, closing)
}

/// Put `beside` on the item that starts at `previous`, or first among `lines` if there is none.
fn give_beside(
    comments: &mut BTreeMap<usize, Comments>,
    previous: Option<usize>,
    beside: Option<String>,
    mut lines: Vec<Line>,
) -> Vec<Line> {
    match previous {
        Some(previous) => comments.entry(previous).or_default().beside = beside,
        None => lines.splice(0..0, beside.map(Line::Comment)).for_each(drop),
    }
    lines
}

/// The comment on the first line of `gap`, and the whole lines after it.
fn separated(gap: &str) -> (Option<String>, Vec<Line>) {
    match gap.split_once('\n') {
        Some((first, rest)) => (comment(first), whole_lines(rest)),
        None => (comment(gap), Vec::new()),
    }
}

/// The lines of `space` that end in a newline, and a comment on the last if there is one, which
/// is otherwise only the indentation of what follows.
fn whole_lines(space: &str) -> Vec<Line> {
    let mut lines: Vec<Line> = space
        .split('\n')
        .map(|line| comment(line).map_or(Line::Blank, Line::Comment))
        .collect();
    if let Some(Line::Blank) = lines.last() {
        lines.pop();
    }
    lines
}

/// The comment on a line that holds nothing else but space and a comma.
fn comment(line: &str) -> Option<String> {
    let start = line.find('#')?;
    Some(line[start..].trim_end().to_owned())
}

fn written<'t>(text: &'t str, raw: Option<&toml_edit::RawString>) -> &'t str {
    raw.and_then(toml_edit::RawString::span)
        .map_or("", |span| &text[span])
}

/// Every statement of `text` that declares data, up to `end`, where the last statement ends. A
/// statement is a header with the fields under it, or a field before any header, each with the
/// lines above it, so the statements of one section in order are a document too.
fn data_text(text: &str, root: &toml_edit::Table, end: usize) -> String {
    let mut statements = Vec::new();
    for (name, _) in root {
        if let Some((key, item)) = root.get_key_value(name) {
            statements_of(text, key, item, name == DATA, false, &mut statements);
        }
    }
    statements.sort_unstable();
    let ends = statements
        .iter()
        .skip(1)
        .map(|(start, _)| *start)
        .chain([end]);
    statements
        .iter()
        .zip(ends)
        .filter(|((_, is_data), _)| *is_data)
        .map(|((start, _), end)| &text[*start..end])
        .collect()
}

/// Add where each statement of `item`, written under `key`, starts, and whether it is data.
/// `under_header` is whether a field of its table is part of a header's statement.
fn statements_of(
    text: &str,
    key: &Key,
    item: &Item,
    is_data: bool,
    under_header: bool,
    statements: &mut Vec<(usize, bool)>,
) {
    // Any space and comments above a statement start at the beginning of a line.
    let mut start_at = |above: Option<&toml_edit::RawString>, span: Option<Range<usize>>| {
        let start = above
            .and_then(toml_edit::RawString::span)
            .or(span)
            .map_or(0, |span| span.start);
        statements.push((line_around(text, start).0, is_data));
    };
    match item {
        Item::Value(_) if !under_header => start_at(key.leaf_decor().prefix(), key.span()),
        Item::Value(_) | Item::None => {}
        Item::Table(table) => {
            let has_header = table.position().is_some();
            if has_header {
                start_at(table.decor().prefix(), table.span());
            }
            let under_header = under_header || has_header;
            for (name, _) in table {
                if let Some((key, item)) = table.get_key_value(name) {
                    statements_of(text, key, item, is_data, under_header, statements);
                }
            }
        }
        Item::ArrayOfTables(tables) => {
            for table in tables {
                let table = Item::Table(table.clone());
                statements_of(text, key, &table, is_data, under_header, statements);
            }
        }
    }
}

/// `table` with no comments at any depth.
fn without_comments(mut table: Table) -> Table {
    fn clear(value: &mut Value) {
        value.comments = Comments::default();
        match &mut value.kind {
            Kind::List(list) => {
                list.closing.clear();
                list.items.iter_mut().for_each(clear);
            }
            Kind::Table(table) => *table = without_comments(std::mem::take(table)),
            _ => {}
        }
    }
    table.closing.clear();
    for entry in &mut table.entries {
        clear(&mut entry.value);
    }
    table
}

#[cfg(test)]
mod tests;
