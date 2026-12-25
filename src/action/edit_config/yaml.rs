//! YAML, in block and flow style. Files that use anchors, aliases, tags, merge keys, directives,
//! or several documents are refused, because an edit in one place could change another.

use std::ops::Range;

use saphyr_parser::{Event, Parser, ScalarStyle, StrInput};

use super::EditError;
use super::braces::{Notation, Shape, double_quoted, shape_replacing};
use super::document::{
    Edits, Entry, Insertion, Kind, Layout, MAX_DEPTH, Node, Replacement, content_end, float,
    line_end, line_number, line_start, malformed, newline_near, starts_line,
};
use crate::manifest::assignment::ConfigFormat;
use crate::manifest::data::DataValue;

mod plain;

const FLOW: Notation = Notation {
    key: string,
    string,
    assign: ": ",
    comma: ", ",
    padding: "",
    line_comment: "#",
    block_comments: false,
    tall_objects: false,
    trailing_comma: false,
};

/// A string, plain where every YAML version reads it back as that string and it needs no thought
/// about context, and otherwise double-quoted on one line.
fn string(text: &str) -> String {
    let inner = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ' ');
    let simple = text.starts_with(|c: char| c.is_ascii_alphabetic())
        && text.chars().all(inner)
        && !text.ends_with(' ')
        && !matches!(text, "y" | "Y" | "n" | "N")
        && matches!(plain::read(text), Kind::Scalar(DataValue::String(_)));
    if simple {
        return text.to_owned();
    }
    double_quoted(text, |character| match u32::from(character) {
        code @ (0..=0x1f | 0x7f..=0x9f) => Some(format!("\\x{code:02x}")),
        // Line and paragraph separators, which YAML 1.1 folds, and what YAML does not print.
        code @ (0x2028 | 0x2029 | 0xfeff | 0xfffe | 0xffff) => Some(format!("\\u{code:04x}")),
        _ => None,
    })
}

/// How a file indents: what a nested mapping adds, and what a list adds to the key that holds it.
#[derive(Clone, Copy)]
struct Indents {
    mapping: usize,
    list: usize,
}

impl Indents {
    const DEFAULT: Self = Self {
        mapping: 2,
        list: 2,
    };

    /// Going by the first block mapping, and the first block list, inside a block mapping.
    fn of(text: &str, root: &Node) -> Self {
        let (mut mapping, mut list) = (None, None);
        observe(text, root, &mut mapping, &mut list);
        let mapping = mapping
            .or(list.filter(|list| *list > 0))
            .unwrap_or(Self::DEFAULT.mapping);
        Self {
            mapping,
            list: list.unwrap_or(mapping),
        }
    }
}

fn observe(text: &str, node: &Node, mapping: &mut Option<usize>, list: &mut Option<usize>) {
    match &node.kind {
        Kind::Map(entries) => {
            for entry in entries {
                let value = &entry.value;
                if node.layout == Layout::Block && value.layout == Layout::Block {
                    let added = column(text, value.span.start)
                        .checked_sub(column(text, entry.key_span.start));
                    match value.kind {
                        Kind::Map(_) => *mapping = mapping.or(added),
                        Kind::List(_) => *list = list.or(added),
                        Kind::Scalar(_) | Kind::Opaque => {}
                    }
                }
                observe(text, value, mapping, list);
            }
        }
        Kind::List(items) => {
            for item in items {
                observe(text, item, mapping, list);
            }
        }
        Kind::Scalar(_) | Kind::Opaque => {}
    }
}

/// How many characters come before `at` on its line.
fn column(text: &str, at: usize) -> usize {
    text[line_start(text, at)..at].chars().count()
}

/// The lines of `key: value` in a block mapping at `column`, the first without its indentation.
fn block_entry(key: &str, value: &DataValue, column: usize, indents: Indents) -> Vec<String> {
    let key = string(key);
    if !is_filled(value) {
        return vec![format!("{key}: {}", inline(value))];
    }
    let inner = column + inner_indent(value, indents);
    let mut lines = vec![format!("{key}:")];
    lines.extend(
        block(value, inner, indents)
            .into_iter()
            .map(|line| format!("{}{line}", " ".repeat(inner - column))),
    );
    lines
}

/// What `value`, a filled collection, adds to the indentation of the key that holds it.
fn inner_indent(value: &DataValue, indents: Indents) -> usize {
    match value {
        DataValue::List(_) => indents.list,
        _ => indents.mapping,
    }
}

/// The lines of `value`, a filled collection, in block style at `column`, without that much
/// indentation.
fn block(value: &DataValue, column: usize, indents: Indents) -> Vec<String> {
    match value {
        DataValue::Dictionary(entries) => entries
            .iter()
            .flat_map(|(key, value)| block_entry(key, value, column, indents))
            .collect(),
        DataValue::List(items) => items
            .iter()
            .flat_map(|item| {
                let lines = match is_filled(item) {
                    true => block(item, column + 2, indents),
                    false => vec![inline(item)],
                };
                lines.into_iter().enumerate().map(|(index, line)| {
                    let lead = if index == 0 { "- " } else { "  " };
                    format!("{lead}{line}")
                })
            })
            .collect(),
        value => vec![inline(value)],
    }
}

fn is_filled(value: &DataValue) -> bool {
    match value {
        DataValue::List(items) => !items.is_empty(),
        DataValue::Dictionary(entries) => !entries.is_empty(),
        _ => false,
    }
}

fn inline(value: &DataValue) -> String {
    match value {
        DataValue::Float(value) => float(*value),
        value => FLOW.value(value, Shape::Wide),
    }
}

/// `lines` at `column`, each after the first with its indentation and preceded by `newline`.
fn joined(lines: &[String], column: usize, newline: &str) -> String {
    lines.join(&format!("{newline}{}", " ".repeat(column)))
}

/// The lines of a block mapping of `entries` at `column`.
fn block_entries(entries: &[(String, DataValue)], column: usize, indents: Indents) -> Vec<String> {
    entries
        .iter()
        .flat_map(|(key, value)| block_entry(key, value, column, indents))
        .collect()
}

/// A new file holding `entries`.
pub(super) fn create(entries: Vec<(String, DataValue)>) -> String {
    let lines = block_entries(&entries, 0, Indents::DEFAULT);
    format!("{}\n", joined(&lines, 0, "\n"))
}

pub(super) fn edit(
    text: &str,
    root: &Node,
    replacements: &[Replacement<'_>],
    insertions: &[Insertion<'_>],
    edits: &mut Edits,
) -> Result<(), EditError> {
    let indents = Indents::of(text, root);
    for replacement in replacements {
        replace(text, replacement, indents, edits)?;
    }
    for insertion in insertions {
        match insertion.object.layout {
            Layout::Block => insert_in_block(text, insertion, indents, edits)?,
            // Only the top level of a file that holds nothing.
            Layout::Section => insert_in_empty(text, insertion, edits)?,
            Layout::Inline | Layout::Dotted => {
                FLOW.insert(text, insertion.object, &insertion.entries, "", false, edits);
            }
        }
    }
    Ok(())
}

fn replace(
    text: &str,
    replacement: &Replacement<'_>,
    indents: Indents,
    edits: &mut Edits,
) -> Result<(), EditError> {
    let Replacement {
        entry,
        value,
        parent,
        ..
    } = replacement;
    let old = &entry.value;
    let refusal = |why| EditError::NotSeparable {
        path: replacement.path.into(),
        why,
    };
    let newline = newline_near(text, entry.key_span.start);
    let old_is_block = old.layout == Layout::Block && old.is_filled_collection();

    if *parent != Layout::Block {
        // Where a key in braces has no value, it may have no colon either.
        if old.span.is_empty() {
            if !text[..old.span.start].ends_with(':') {
                return Err(refusal("the key is written without a value"));
            }
            edits.insert(old.span.start, format!(" {}", inline(value)));
        } else {
            let shape = shape_replacing(text, entry.key_span.start, old, None, false);
            let written = match shape {
                Shape::Wide => inline(value),
                Shape::Tall { .. } => FLOW.value(value, shape),
            };
            edits.replace(old.span.clone(), written);
        }
        return Ok(());
    }

    let key_column = column(text, entry.key_span.start);
    if old_is_block {
        let start = line_start(text, old.span.start);
        if !starts_line(text, old.span.start) {
            return Err(refusal("the value there does not start on its own line"));
        }
        let end = last_line_end(text, old);
        let end = match end.starts_line {
            true => without_line_ending(text, end.at),
            false => end.at,
        };
        if is_filled(value) {
            let mut column = column(text, old.span.start);
            if matches!(value, DataValue::Dictionary(_)) && column <= key_column {
                column = key_column + indents.mapping;
            }
            let lines = joined(&block(value, column, indents), column, newline);
            edits.replace(start..end, format!("{}{lines}", " ".repeat(column)));
        } else {
            let colon = after_colon(text, entry)
                .ok_or_else(|| refusal("no colon follows the key directly"))?;
            edits.insert(colon, format!(" {}", inline(value)));
            // Up to the end of the line above, whose own ending is kept for the last line.
            let above = line_end(text, line_start(text, start - 1));
            edits.replace(above..end, "");
        }
        return Ok(());
    }

    let kept_flow = old.layout == Layout::Inline && old.is_filled_collection();
    if is_filled(value) && !kept_flow {
        let colon =
            after_colon(text, entry).ok_or_else(|| refusal("no colon follows the key directly"))?;
        let end = scalar_end(text, old);
        if end > colon {
            edits.replace(colon..end, "");
        }
        let column = key_column + inner_indent(value, indents);
        let lines = joined(&block(value, column, indents), column, newline);
        edits.insert(
            line_end(text, end),
            format!("{newline}{}{lines}", " ".repeat(column)),
        );
        return Ok(());
    }
    if old.span.is_empty() {
        edits.insert(old.span.start, format!(" {}", inline(value)));
    } else {
        edits.replace(old.span.start..scalar_end(text, old), inline(value));
    }
    Ok(())
}

/// Just after the colon that follows an entry's key on its line.
fn after_colon(text: &str, entry: &Entry) -> Option<usize> {
    let rest = &text[entry.key_span.end..];
    let spaces = rest.len() - rest.trim_start_matches([' ', '\t']).len();
    rest[spaces..]
        .starts_with(':')
        .then(|| entry.key_span.end + spaces + 1)
}

/// Where a scalar or flow collection ends, without the line breaks a block scalar's span takes in.
fn scalar_end(text: &str, node: &Node) -> usize {
    match node.layout {
        Layout::Block => node.span.start + text[node.span.clone()].trim_end().len(),
        _ => node.span.end,
    }
}

/// Where a line can be added below a value.
struct Below {
    at: usize,
    /// Whether `at` starts a line, rather than ending the value's last one.
    starts_line: bool,
}

/// Where the last line of `node` ends, or, for a block scalar whose trailing blank lines are
/// part of it, where the line after those starts.
fn last_line_end(text: &str, node: &Node) -> Below {
    let last = match &node.kind {
        Kind::Map(entries) if node.layout == Layout::Block => entries.last().map(|it| &it.value),
        Kind::List(items) if node.layout == Layout::Block => items.last(),
        _ => None,
    };
    if let Some(last) = last {
        return last_line_end(text, last);
    }
    if node.layout == Layout::Block {
        let written = &text[node.span.clone()];
        if block_header(written).contains('+') && written.ends_with('\n') {
            return Below {
                at: node.span.end,
                starts_line: true,
            };
        }
    }
    Below {
        at: line_end(text, scalar_end(text, node)),
        starts_line: false,
    }
}

/// Where the line that `at` follows ends, before its line ending.
fn without_line_ending(text: &str, at: usize) -> usize {
    let line = &text[..at];
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line).len()
}

/// Add entries below the last one of a block mapping.
fn insert_in_block(
    text: &str,
    insertion: &Insertion<'_>,
    indents: Indents,
    edits: &mut Edits,
) -> Result<(), EditError> {
    let object = insertion.object;
    let start = object.span.start;
    let lead = &text[line_start(text, start)..start];
    if !lead.bytes().all(|byte| byte == b' ') {
        return Err(EditError::NotSeparable {
            path: insertion.first_path(),
            why: "the mapping there does not start on its own line",
        });
    }
    let column = lead.len();
    let newline = newline_near(text, start);
    let lines = block_entries(&insertion.entries, column, indents);
    let lines = format!("{lead}{}", joined(&lines, column, newline));
    let below = last_line_end(text, object);
    // Entries of a mapping inside another that ends on the same line come first.
    let rank = usize::MAX - column;
    let added = match below.starts_line {
        true => format!("{lines}{newline}"),
        false => format!("{newline}{lines}"),
    };
    edits.ranked(below.at..below.at, rank, added);
    Ok(())
}

/// Write the first entries of a file that has none, below its comments and any `---`.
fn insert_in_empty(
    text: &str,
    insertion: &Insertion<'_>,
    edits: &mut Edits,
) -> Result<(), EditError> {
    if text.lines().any(|line| line.starts_with("...")) {
        return Err(EditError::NotSeparable {
            path: insertion.first_path(),
            why: "the document is empty and has an end marker",
        });
    }
    let lines = block_entries(&insertion.entries, 0, Indents::DEFAULT);
    let newline = newline_near(text, text.len());
    let lines = joined(&lines, 0, newline);
    match content_end(text, text.len()) {
        Some(end) => edits.insert(end, format!("{newline}{lines}")),
        None => edits.insert(text.len(), format!("{lines}{newline}")),
    }
    Ok(())
}

/// Read a whole file. One that holds nothing but comments is an empty mapping.
pub(super) fn parse(text: &str) -> Result<Node, EditError> {
    // The parser accepts what YAML does not call printable.
    let unprintable = |c: char| matches!(u32::from(c), 0..=0x08 | 0x0b | 0x0c | 0x0e..=0x1f | 0x7f..=0x84 | 0x86..=0x9f | 0xfffe | 0xffff);
    if let Some(at) = text.find(unprintable) {
        return Err(malformed(ConfigFormat::Yaml, text, at));
    }

    let mut reader = Reader {
        text,
        parser: Parser::new_from_str(text),
        // The parser counts characters.
        offsets: text
            .char_indices()
            .map(|(offset, _)| offset)
            .chain([text.len()])
            .collect(),
        documents: 0,
    };
    let root = match reader.next()? {
        Some((event, span)) => Some(reader.node(event, span, false, 0)?),
        None => None,
    };
    // What follows the document must be valid too, and not be another one.
    while reader.next()?.is_some() {}
    Ok(match root {
        Some(root) if !(matches!(root.kind, Kind::Opaque) && root.span.is_empty()) => root,
        _ => Node {
            span: 0..0,
            layout: Layout::Section,
            kind: Kind::Map(Vec::new()),
        },
    })
}

/// Builds nodes from the parser's events, with their bytes in the text.
struct Reader<'t> {
    text: &'t str,
    parser: Parser<'t, StrInput<'t>>,
    /// The offset of each character, and the text's length.
    offsets: Vec<usize>,
    documents: usize,
}

impl<'t> Reader<'t> {
    fn unsupported(&self, what: &'static str, at: usize) -> EditError {
        EditError::Unsupported {
            what,
            line: line_number(self.text, at),
        }
    }

    /// The next node's start, or collection's end. Anything whose meaning depends on another
    /// part of the file is refused.
    fn next(&mut self) -> Result<Option<(Event<'t>, Range<usize>)>, EditError> {
        for event in self.parser.by_ref() {
            let offset = |index: usize| self.offsets.get(index).copied().unwrap_or(self.text.len());
            let (event, span) = event.map_err(|error| {
                malformed(
                    ConfigFormat::Yaml,
                    self.text,
                    offset(error.marker().index()),
                )
            })?;
            let span = offset(span.start.index())..offset(span.end.index());
            match &event {
                Event::Nothing | Event::StreamStart | Event::StreamEnd | Event::DocumentEnd => {
                    continue;
                }
                Event::DocumentStart(_) => {
                    self.documents += 1;
                    if self.documents > 1 {
                        return Err(self.unsupported("a second document", span.start));
                    }
                    let above = &self.text[..span.start];
                    if above.lines().any(|line| line.starts_with('%')) {
                        return Err(self.unsupported("a directive", 0));
                    }
                    continue;
                }
                Event::Alias(_) => return Err(self.unsupported("an alias", span.start)),
                Event::Scalar(_, _, anchor, tag)
                | Event::SequenceStart(anchor, tag)
                | Event::MappingStart(anchor, tag) => {
                    if *anchor > 0 {
                        return Err(self.unsupported("an anchor", span.start));
                    }
                    if tag.is_some() {
                        return Err(self.unsupported("a tag", span.start));
                    }
                }
                Event::SequenceEnd | Event::MappingEnd => {}
            }
            return Ok(Some((event, span)));
        }
        Ok(None)
    }

    /// The node that `event` starts, at `span`. An empty one has no bytes, and is where the
    /// parser puts it.
    fn node(
        &mut self,
        event: Event<'t>,
        span: Range<usize>,
        in_braces: bool,
        depth: usize,
    ) -> Result<Node, EditError> {
        if depth > MAX_DEPTH {
            return Err(self.unsupported("values nested too deeply", span.start));
        }
        // Only brackets and braces have bytes of their own.
        let bracketed = !span.is_empty();
        let layout = match in_braces || bracketed {
            true => Layout::Inline,
            false => Layout::Block,
        };
        let inside = if bracketed { span.end } else { span.start };
        let (kind, end, bracket) = match event {
            // The parser accepts a block scalar between brackets, where YAML has none, or reads its
            // indicator as text.
            Event::Scalar(value, style, ..)
                if in_braces
                    && (matches!(style, ScalarStyle::Literal | ScalarStyle::Folded)
                        || style == ScalarStyle::Plain && value.starts_with(['|', '>'])) =>
            {
                return Err(malformed(ConfigFormat::Yaml, self.text, span.start));
            }
            Event::Scalar(value, style, ..) => return Ok(self.scalar(&value, style, span)),
            Event::SequenceStart(..) => {
                let mut items: Vec<Node> = Vec::new();
                while let Some((event, span)) = self.next()? {
                    if event == Event::SequenceEnd {
                        break;
                    }
                    items.push(self.node(event, span, layout == Layout::Inline, depth + 1)?);
                }
                let end = items.last().map_or(inside, |item| item.span.end);
                (Kind::List(items), end, ']')
            }
            _ => {
                let mut entries: Vec<Entry> = Vec::new();
                while let Some((event, span)) = self.next()? {
                    if event == Event::MappingEnd {
                        break;
                    }
                    let after = entries.last().map_or(inside, |entry| entry.value.span.end);
                    entries.push(self.entry(event, span, after, layout, depth)?);
                }
                let end = entries.last().map_or(inside, |entry| entry.value.span.end);
                (Kind::Map(entries), end, '}')
            }
        };
        let end = match bracketed {
            true => FLOW
                .closing(self.text, end, bracket)
                .map_or(end, |at| at + 1),
            false => end,
        };
        Ok(Node {
            span: span.start..end,
            layout,
            kind,
        })
    }

    /// The entry whose key `event` starts, at `span`, in a mapping whose previous entry ends at
    /// `after`.
    fn entry(
        &mut self,
        event: Event<'t>,
        span: Range<usize>,
        after: usize,
        layout: Layout,
        depth: usize,
    ) -> Result<Entry, EditError> {
        let Event::Scalar(key, style, ..) = event else {
            return Err(self.unsupported("a key that is not a scalar", span.start));
        };
        let marked = self.text[after..span.start.max(after)]
            .lines()
            .any(|line| line.split('#').next().unwrap_or_default().contains('?'));
        if marked {
            return Err(self.unsupported("a key marked with `?`", span.start));
        }
        if style == ScalarStyle::Plain && key == "<<" {
            return Err(self.unsupported("a merge key", span.start));
        }
        let written = self.scalar(&key, style, span);
        let value = match self.next()? {
            Some((event, span)) => self.node(event, span, layout == Layout::Inline, depth + 1)?,
            None => return Err(malformed(ConfigFormat::Yaml, self.text, self.text.len())),
        };
        let value = match value.kind {
            Kind::Opaque if value.span.is_empty() => {
                // An empty value goes after the key's colon, if it has one.
                let key_end = written.span.end;
                let rest = &self.text[key_end..];
                let trimmed = rest.trim_start();
                let at = match trimmed.starts_with(':') {
                    true => key_end + rest.len() - trimmed.len() + 1,
                    false => key_end,
                };
                Node {
                    span: at..at,
                    ..value
                }
            }
            // The parser puts a list that is not indented at its first item, not at its dash.
            Kind::List(_) if value.layout == Layout::Block => Node {
                span: self.first_dash(written.span.end, value.span.start)..value.span.end,
                ..value
            },
            _ => value,
        };
        Ok(Entry {
            string_key: matches!(written.kind, Kind::Scalar(DataValue::String(_))),
            key: key.into_owned(),
            key_span: written.span,
            value,
        })
    }

    /// Where the first dash between `from` and the end of the line holding `to` starts a line.
    fn first_dash(&self, from: usize, to: usize) -> usize {
        let mut at = line_end(self.text, from);
        while at < to {
            let start = at + self.text[at..].find('\n').map_or(1, |newline| newline + 1);
            let line = &self.text[start..line_end(self.text, start)];
            let indent = line.len() - line.trim_start_matches(' ').len();
            if line[indent..].starts_with('-') {
                return start + indent;
            }
            at = start + line.len();
        }
        to
    }

    fn scalar(&self, value: &str, style: ScalarStyle, span: Range<usize>) -> Node {
        let string = || Kind::Scalar(DataValue::String(value.to_owned()));
        let written = &self.text[span.clone()];
        let (kind, layout, end) = match style {
            ScalarStyle::Plain if value.is_empty() => (Kind::Opaque, Layout::Inline, span.start),
            ScalarStyle::Plain => (plain::read(value), Layout::Inline, span.end),
            // The parser takes in a comment after the closing quote.
            ScalarStyle::SingleQuoted | ScalarStyle::DoubleQuoted => {
                let length = quoted_length(written, style == ScalarStyle::DoubleQuoted);
                (string(), Layout::Inline, span.start + length)
            }
            // Parsers disagree on whether one that ends without a line break has one, unless `-`
            // says that it has none.
            ScalarStyle::Literal | ScalarStyle::Folded
                if !written.ends_with('\n') && !block_header(written).contains('-') =>
            {
                (Kind::Opaque, Layout::Block, span.end)
            }
            ScalarStyle::Literal | ScalarStyle::Folded => (string(), Layout::Block, span.end),
        };
        Node {
            span: span.start..end,
            layout,
            kind,
        }
    }
}

/// The indicators that start a block scalar, such as `|-`, without any comment after them.
fn block_header(written: &str) -> &str {
    let line = written.lines().next().unwrap_or_default();
    line.split('#').next().unwrap_or_default()
}

/// How much of `written`, which starts with a quote, is the quoted scalar.
fn quoted_length(written: &str, double: bool) -> usize {
    let bytes = written.as_bytes();
    let mut at = 1;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' if double => at += 2,
            b'\'' if !double && bytes.get(at + 1) == Some(&b'\'') => at += 2,
            b'"' if double => return at + 1,
            b'\'' if !double => return at + 1,
            _ => at += 1,
        }
    }
    bytes.len()
}
