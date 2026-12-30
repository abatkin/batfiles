//! Manifests made up from a seed, which a failure names: each is built with what it should be
//! read as, and written with any quotes, space, and comments that say the same.

use std::sync::atomic::{AtomicU64, Ordering};

use super::fields;
use crate::document::{Comments, Content, Document, Entry, List, Table, Value};
use crate::native::quoted::Quoted;
use crate::native::{check_characters, read, read_clone_list};
use crate::records::{ACTIONS, CANDIDATES, CASE, FORGE, Field, Kind, REMOTES, RecordType};
use crate::syntax::SyntaxError;
use crate::write::Format;
use crate::write::tests::{FORMATS, assert_reformats, assert_round_trips, written_both};

/// SplitMix64, so that a seed always makes the same manifest.
struct Random(u64);

impl Random {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((mixed ^ (mixed >> 31)) % bound as u64) as usize
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }

    fn pieces(&mut self, most: usize) -> String {
        (0..self.below(most + 1))
            .map(|_| self.pick(PIECES))
            .collect()
    }
}

/// What text is made of: all that means something in one format or the other.
const PIECES: &[&str] = &[
    "a", "é", "1", "\"", "'", "\"\"\"", "'''", "[", "]", "{", "}", "\n", "\r\n", " ", "\t", "#",
    "$", "${", "$${", "${x}", ",", "=", "\\", "\\n", "\\u0041", ":", ".", "-", "//", "/*", "\u{1}",
    "\u{7f}", "😀",
];

const SEEDS: u64 = 3000;

/// Run `check` for each seed, on every processor.
fn for_each_seed(check: impl Fn(u64) + Sync) {
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        for first in 0..threads {
            let check = &check;
            scope.spawn(move || (0..SEEDS).skip(first).step_by(threads).for_each(check));
        }
    });
}

const EXPRESSIONS: &[&str] = &[
    "${x}",
    "${ x // note}",
    "${data.a[\"b c\"]}",
    "${'//}'}",
    "${[\n  1,\n{'}': ']'}\n]}",
];

/// Literal text, or an expression with its braces.
enum Part {
    Text(String),
    Expression(&'static str),
}

/// Text with expressions in it only if it `is_template`.
fn parts(random: &mut Random, is_template: bool) -> Vec<Part> {
    let mut parts = Vec::new();
    for _ in 0..random.below(3) {
        let mut text = random.pieces(4);
        if is_template && random.chance(40) {
            // Nothing can write a literal `$` right before an expression.
            text.truncate(text.trim_end_matches('$').len());
            parts.push(Part::Text(text));
            parts.push(Part::Expression(random.pick(EXPRESSIONS)));
        } else {
            parts.push(Part::Text(text));
            break;
        }
    }
    parts
}

/// The parts one after another, with every literal `${` in them escaped.
fn escaped(parts: &[Part]) -> String {
    let parts = parts.iter().map(|part| match part {
        Part::Text(text) => text.replace("${", "$${"),
        Part::Expression(expression) => (*expression).to_owned(),
    });
    parts.collect()
}

/// The parts, if they are all literal, as one text.
fn plain(parts: &[Part]) -> Option<String> {
    let text = |part: &Part| match part {
        Part::Text(text) => Some(text.clone()),
        Part::Expression(_) => None,
    };
    parts.iter().map(text).collect()
}

/// `text` as a TOML string with escapes.
fn double_quoted(random: &mut Random, text: &str) -> String {
    let is_multiline = random.chance(30);
    let delimiter = if is_multiline { "\"\"\"" } else { "\"" };
    let mut written = delimiter.to_owned();
    if is_multiline && (text.starts_with('\n') || random.chance(30)) {
        written.push('\n');
    }
    for character in text.chars() {
        if is_multiline && !character.is_whitespace() && random.chance(5) {
            written.push_str("\\ \n\n \t");
        }
        let code = u32::from(character);
        let is_control = character.is_ascii_control() && character != '\t';
        match character {
            '\n' if is_multiline => written.push('\n'),
            '"' | '\\' => written.extend(['\\', character]),
            _ if !is_control && !random.chance(5) => written.push(character),
            _ if code < 0x100 && random.chance(50) => {
                written.push_str(&format!("\\x{code:02x}"));
            }
            _ => written.push_str(&format!("\\U{code:08X}")),
        }
    }
    written + delimiter
}

/// `text` as a TOML string without escapes, if there is one.
fn single_quoted(random: &mut Random, text: &str) -> Option<String> {
    let has_control = |but: &[char]| {
        text.chars()
            .any(|c| c.is_ascii_control() && !but.contains(&c))
    };
    if !text.contains('\'') && !has_control(&['\t']) && random.chance(70) {
        return Some(format!("'{text}'"));
    }
    let is_possible = !text.contains("'''") && !has_control(&['\t', '\n']);
    is_possible.then(|| format!("'''\n{text}'''"))
}

/// Where a word is, which decides what it can be without quotes.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Position,
    Attribute,
    List,
}

/// A word that `parts` can be written as.
fn word(random: &mut Random, parts: &[Part], place: Place) -> String {
    let plain = plain(parts);
    if let Some(text) = &plain
        && random.chance(40)
        && let Some(word) = single_quoted(random, text)
    {
        return word;
    }
    let refused: &[char] = match place {
        Place::Position => &['=', ','],
        Place::Attribute => &[','],
        Place::List => &['[', ']', ','],
    };
    let is_unquoted = parts.iter().all(|part| match part {
        Part::Text(text) => !text.contains(|c: char| {
            c.is_whitespace()
                || c.is_ascii_control()
                || c == '"'
                || c == '\''
                || refused.contains(&c)
        }),
        Part::Expression(_) => true,
    });
    let word = escaped(parts);
    let is_unquoted =
        is_unquoted && !word.is_empty() && !word.starts_with(['[', ']', '{', '}', '#']);
    match is_unquoted && random.chance(70) {
        true => word,
        false => double_quoted(random, &word),
    }
}

fn of(content: Content) -> Value {
    Value {
        content,
        comments: Comments::default(),
        span: None,
    }
}

fn put(table: &mut Table, key: &str, content: Content) {
    table.entries.push(Entry {
        key: key.to_owned(),
        value: of(content),
        key_span: None,
    });
}

fn list(items: impl IntoIterator<Item = Content>) -> Content {
    Content::List(List {
        items: items.into_iter().map(of).collect(),
        closing: Vec::new(),
    })
}

/// A manifest as it is written, and how many comments it has.
struct Writer {
    random: Random,
    text: String,
    comments: usize,
}

impl Writer {
    fn comment(&mut self) {
        self.text.push_str(&format!("# c{} ", self.comments));
        self.comments += 1;
    }

    /// Space between words, any new line of which is indented by `indent`.
    fn space(&mut self, indent: &str) {
        self.text.push_str(
            self.random
                .pick(&[" ", "  ", "\t", " \t "])
                .to_owned()
                .as_str(),
        );
        if self.random.chance(80) {
            return;
        }
        if self.random.chance(40) {
            self.comment();
        }
        self.text.push('\n');
        while self.random.chance(30) {
            if self.random.chance(60) {
                self.text.push_str(indent);
                self.comment();
            }
            self.text.push('\n');
        }
        self.text.push_str(indent);
    }

    /// End a record or a line of a block, perhaps with lines after it.
    fn end(&mut self) {
        if self.random.chance(20) {
            self.text.push(' ');
            self.comment();
        }
        self.text.push('\n');
        while self.random.chance(15) {
            if self.random.chance(60) {
                self.comment();
            }
            self.text.push('\n');
        }
    }

    /// A value of `kind` that is text or a list of it.
    fn value(&mut self, kind: Kind, place: Place, indent: &str) -> Content {
        if kind == Kind::Boolean {
            let value = self.random.chance(50);
            self.text.push_str(if value { "true" } else { "false" });
            return Content::Boolean(value);
        }
        if self.random.chance(75) {
            return self.scalar(kind, place);
        }
        self.text.push('[');
        let mut items = Vec::new();
        for _ in 0..self.random.below(4) {
            self.space(indent);
            items.push(self.scalar(kind, Place::List));
            self.space(indent);
            self.text.push(',');
        }
        if self.random.chance(50) && !items.is_empty() {
            self.text.pop();
        }
        self.space(indent);
        self.text.push(']');
        list(items)
    }

    fn scalar(&mut self, kind: Kind, place: Place) -> Content {
        let is_template = kind == Kind::Template;
        let parts = parts(&mut self.random, is_template);
        self.text.push_str(&word(&mut self.random, &parts, place));
        Content::String(match plain(&parts) {
            Some(text) if !is_template => text,
            _ => escaped(&parts),
        })
    }

    /// A part of a key, whose text no other in the manifest has.
    fn key(&mut self) -> String {
        let key = format!("{}k{}", self.random.pieces(2), self.text.len());
        let is_bare = key.bytes().all(|byte| byte.is_ascii_alphanumeric());
        let written = match is_bare {
            true => key.clone(),
            // A key is on one line.
            false => {
                let quoted = double_quoted(&mut Random(0), "");
                let written: String = key
                    .chars()
                    .map(|c| format!("\\U{:08x}", u32::from(c)))
                    .collect();
                format!("{0}{written}{0}", &quoted[..1])
            }
        };
        self.text.push_str(&written);
        key
    }

    /// A TOML value, in which `$${` is `${` in double quotes if it `is_config`.
    fn toml(&mut self, depth: usize, is_config: bool) -> Content {
        match self.random.below(if depth == 0 { 4 } else { 6 }) {
            0 => {
                self.text.push_str("-12");
                Content::Integer(-12)
            }
            1 => {
                self.text.push_str("true");
                Content::Boolean(true)
            }
            2 | 3 => {
                let text = self.random.pieces(5);
                let written = match single_quoted(&mut self.random, &text) {
                    Some(written) if self.random.chance(50) => written,
                    _ if is_config => double_quoted(&mut self.random, &text.replace("${", "$${")),
                    _ => double_quoted(&mut self.random, &text),
                };
                self.text.push_str(&written);
                Content::String(text)
            }
            4 => {
                self.text.push('[');
                let mut items = Vec::new();
                for _ in 0..self.random.below(3) {
                    items.push(self.toml(depth - 1, is_config));
                    let separator = self.random.pick(&[",", ", ", ",\n"]);
                    self.text.push_str(separator);
                }
                self.text.push(']');
                list(items)
            }
            _ => {
                self.text.push_str("{ ");
                let mut table = Table::default();
                if self.random.chance(70) {
                    let key = self.key();
                    self.text.push_str(" = ");
                    let value = self.toml(depth - 1, is_config);
                    put(&mut table, &key, value);
                }
                self.text.push_str(" }");
                Content::Table(table)
            }
        }
    }

    fn attribute(&mut self, field: &Field, indent: &str) -> Content {
        self.text.push_str(field.name);
        let mut table = Table::default();
        match field.kind {
            Kind::Templates | Kind::Data => {
                self.text.push('.');
                let key = self.key();
                self.text.push('=');
                let value = match field.kind {
                    Kind::Data => self.toml(2, false),
                    _ => self.value(Kind::Template, Place::Attribute, indent),
                };
                put(&mut table, &key, value);
            }
            kind if field.fields.is_empty() || self.random.chance(50) => {
                self.text.push('=');
                return self.value(kind, Place::Attribute, indent);
            }
            _ => {
                for (index, inner) in field.fields.iter().enumerate() {
                    if index > 0 {
                        self.space(indent);
                        self.text.push_str(field.name);
                    }
                    self.text.push('.');
                    let value = self.attribute(inner, indent);
                    put(&mut table, inner.name, value);
                }
            }
        }
        Content::Table(table)
    }

    /// The fields of a record, whose last word is written.
    fn record(&mut self, table: &mut Table, shape: &RecordType, indent: &str) {
        for field in shape.positional {
            self.space(indent);
            let value = self.value(field.kind, Place::Position, indent);
            put(table, field.name, value);
        }
        self.attributes(table, shape, indent);
        if shape.block.is_none() {
            return;
        }
        self.space(indent);
        self.text.push('{');
        self.end();
        let assignments = self.block(Self::assignment);
        put(table, "values", list(assignments));
    }

    fn attributes(&mut self, table: &mut Table, shape: &RecordType, indent: &str) {
        for field in shape.attributes() {
            if self.random.chance(30) {
                self.space(indent);
                let value = self.attribute(field, indent);
                put(table, field.name, value);
            }
        }
    }

    /// The rest of a block, with an entry to a line, that ends with its brace.
    fn block(&mut self, entry: fn(&mut Self) -> Content) -> Vec<Content> {
        let mut entries = Vec::new();
        for _ in 0..self.random.below(3) + 1 {
            self.text.push_str("  ");
            entries.push(entry(self));
            self.end();
        }
        self.text.push('}');
        entries
    }

    fn assignment(&mut self) -> Content {
        let mut path = vec![Content::String(self.key())];
        while self.random.chance(30) {
            self.text.push('.');
            path.push(Content::String(self.key()));
        }
        self.text
            .push_str(self.random.pick(&["=", " = "]).to_owned().as_str());
        let mut table = Table::default();
        put(&mut table, "path", list(path));
        if self.random.chance(20) {
            let expression = self.random.pick(EXPRESSIONS);
            self.text.push_str(expression);
            let expression = expression[2..expression.len() - 1].trim().to_owned();
            put(&mut table, "expression", Content::String(expression));
        } else if self.random.chance(30) {
            let mut parts = parts(&mut self.random, true);
            parts.push(Part::Text("-".to_owned()));
            parts.push(Part::Expression("${x}"));
            let template = escaped(&parts);
            let written = double_quoted(&mut self.random, &template);
            self.text.push_str(&written);
            put(&mut table, "template", Content::String(template));
        } else {
            let value = self.toml(2, true);
            put(&mut table, "value", value);
        }
        Content::Table(table)
    }

    fn case(&mut self) -> Content {
        let mut table = Table::default();
        if self.random.chance(50) {
            let value = self.value(Kind::Template, Place::Position, "    ");
            put(&mut table, "value", value);
        } else {
            self.text.push_str("command=");
            let value = self.value(Kind::Template, Place::Attribute, "    ");
            put(&mut table, "command", value);
        }
        let when = CASE.attributes().find(|field| field.name == "when");
        if let Some(when) = when.filter(|_| self.random.chance(50)) {
            self.space("   ");
            let value = self.attribute(when, "    ");
            put(&mut table, "when", value);
        }
        Content::Table(table)
    }

    fn typed(&mut self, table: &mut Table, types: &[RecordType]) {
        let shape = &types[self.random.below(types.len())];
        self.space(" ");
        self.text.push_str(shape.name);
        put(table, "type", Content::String(shape.name.to_owned()));
        self.record(table, shape, "\t");
    }

    fn action(&mut self, id: String) -> Content {
        let mut table = Table::default();
        if self.random.chance(50) {
            self.text.push_str(&format!("{id}:"));
            put(&mut table, "id", Content::String(id));
        } else {
            self.text.push('-');
        }
        self.typed(&mut table, ACTIONS);
        self.end();
        Content::Table(table)
    }

    fn variable(&mut self) -> Content {
        self.space("  ");
        let mut table = Table::default();
        match self.random.below(3) {
            0 => {
                let value = self.value(Kind::Template, Place::Position, "  ");
                self.end();
                return value;
            }
            1 => {
                self.text.push_str("command=");
                let command = self.value(Kind::Template, Place::Attribute, "  ");
                put(&mut table, "command", command);
            }
            _ => {
                self.text.push('{');
                self.end();
                let cases = self.block(Self::case);
                put(&mut table, "cases", list(cases));
            }
        }
        self.end();
        Content::Table(table)
    }

    fn section(&mut self, name: &str) -> Content {
        self.text.push_str(&format!("[{name}]"));
        self.end();
        let mut table = Table::default();
        let ids = (0..self.random.below(4)).map(|index| format!("id{index}"));
        match name {
            "actions" => return list(ids.map(|id| self.action(id)).collect::<Vec<_>>()),
            "data" => {
                for id in ids {
                    self.text.push_str(&format!("{id} = "));
                    let value = self.toml(3, false);
                    self.text.push('\n');
                    put(&mut table, &id, value);
                }
            }
            "default-disabled" => {
                for (list_name, shape) in CANDIDATES {
                    let mut items = Vec::new();
                    for id in ids.clone() {
                        self.text.push_str(&format!("{} {id}", shape.name));
                        let mut candidate = Table::default();
                        put(&mut candidate, "id", Content::String(id.clone()));
                        self.attributes(&mut candidate, shape, "  ");
                        self.end();
                        items.push(match candidate.entries.len() {
                            1 => Content::String(id),
                            _ => Content::Table(candidate),
                        });
                    }
                    if !items.is_empty() {
                        put(&mut table, list_name, list(items));
                    }
                }
            }
            _ => {
                for id in ids {
                    self.text.push_str(&format!("{id}:"));
                    let value = match name {
                        "vars" => self.variable(),
                        _ => {
                            let mut record = Table::default();
                            match name {
                                "forges" => self.record(&mut record, &FORGE, " "),
                                _ => self.typed(&mut record, REMOTES),
                            }
                            self.end();
                            Content::Table(record)
                        }
                    };
                    put(&mut table, &id, value);
                }
            }
        }
        Content::Table(table)
    }
}

/// The manifest that `seed` makes, and what it should be read as.
fn manifest(seed: u64) -> (Writer, Table) {
    let mut writer = Writer {
        random: Random(seed),
        text: String::new(),
        comments: 0,
    };
    let mut expected = Table::default();
    for name in crate::records::SECTIONS {
        if writer.random.chance(60) {
            let section = writer.section(name);
            put(&mut expected, name, section);
        }
    }
    (writer, expected)
}

#[test]
fn a_generated_manifest_is_read_as_what_it_was_written_from() {
    for seed in 0..3000 {
        let (writer, expected) = manifest(seed);
        let text = &writer.text;
        let document = match read(text) {
            Ok(document) => document,
            Err(error) => panic!("seed {seed}: {error:?}\n{text}"),
        };
        assert_eq!(
            fields(&document.sections),
            fields(&expected),
            "seed {seed}\n{text}"
        );
        // The comments of `[data]` are in its text and nowhere else.
        let shown = format!("{document:?}");
        for comment in 0..writer.comments {
            let is_kept = |end: &str| shown.matches(&format!("# c{comment}{end}")).count();
            assert_eq!(
                is_kept("\"") + is_kept(" \\n"),
                1,
                "seed {seed}: # c{comment}\n{text}"
            );
        }
    }
}

/// A generated manifest is the same after it is written in either format and read again.
#[test]
fn a_generated_manifest_is_written_as_what_it_says() {
    for_each_seed(|seed| {
        let (writer, _) = manifest(seed);
        let document = read(&writer.text).expect("a manifest");
        let width = [1, 40, 120][seed as usize % 3];
        assert_eq!(document.comments().len(), writer.comments, "seed {seed}");
        let what = format!("seed {seed}\n{}", writer.text);
        assert_round_trips(&document, width, &what);
        // An empty section says nothing, and TOML has no way to write one for the actions.
        let said = |document: &Document| {
            let mut sections = document.sections.clone();
            sections
                .entries
                .retain(|section| !["{}", "[]"].contains(&super::content(&section.value).as_str()));
            fields(&sections)
        };
        for written in written_both(&document, width) {
            assert_eq!(said(&written), said(&document), "{what}");
        }
    });
}

/// A manifest with something wrong in it is still written in its own format, and in the other one
/// as what it says or not at all.
#[test]
fn a_changed_manifest_that_can_be_read_can_be_written() {
    let written = AtomicU64::new(0);
    for_each_seed(|seed| {
        let (writer, _) = manifest(seed);
        let native = read(&writer.text).expect("a manifest");
        let mut random = Random(seed);
        for format in FORMATS {
            let text = native.write(format, 100).expect("a text");
            for _ in 0..5 {
                let changed = changed(&mut random, &text);
                let read = match format {
                    Format::Native => read(&changed),
                    Format::Toml => Document::from_toml(&changed),
                };
                let Ok(document) = read else { continue };
                written.fetch_add(1, Ordering::Relaxed);
                let what = format!("seed {seed}\n{changed}");
                assert_reformats(&document, format, 40, &what);
            }
        }
    });
    let written = written.into_inner();
    assert!(written > SEEDS, "only {written} could be read");
}

/// `text` with a word or a piece of one replaced, repeated, or removed.
fn changed(random: &mut Random, text: &str) -> String {
    let mut words: Vec<&str> = text
        .split_inclusive([' ', '\n', '=', '.', ',', '"'])
        .collect();
    for _ in 0..random.below(3) + 1 {
        let at = random.below(words.len().max(1));
        let other = random.below(words.len().max(1));
        match random.below(4) {
            _ if words.is_empty() => {}
            0 => words[at] = words[other],
            1 => words[at] = random.pick(PIECES),
            2 => words.insert(at, words[other]),
            _ => {
                words.remove(at);
            }
        }
    }
    words.concat()
}

/// Reading a string in quotes agrees with TOML about what it holds, and what is not one.
#[test]
fn quotes_hold_what_they_do_in_toml() {
    for seed in 0..20_000 {
        let mut random = Random(seed);
        let quote = random.pick(&["\"", "'", "\"\"\"", "'''"]);
        let written = format!("{quote}{}{quote}", random.pieces(6));
        let toml = Document::from_toml(&format!("vars = {{ a = {written} }}")).ok();
        let toml = toml.and_then(|toml| match &toml.sections.entries[0].value.content {
            Content::Table(table) => match &table.get("a")?.content {
                Content::String(text) => Some(text.clone()),
                _ => None,
            },
            _ => None,
        });
        let string = check_characters(&written).and_then(|()| Quoted::read(&written, 0));
        let string = string
            .ok()
            .filter(|string| string.span.end == written.len());
        let text = string.map(|string| string.text);
        assert_eq!(text, toml, "seed {seed}: {written:?}");
    }
}

/// Nothing a file can hold makes reading panic, and every error is somewhere in it.
fn check(text: &str) {
    for error in [read(text), read_clone_list(text, |_| true)]
        .into_iter()
        .filter_map(Result::err)
    {
        let first = error.first.unwrap_or_default();
        for span in [error.span, first] {
            assert!(text.get(span.clone()).is_some(), "{span:?} of\n{text}");
        }
    }
}

#[test]
fn a_manifest_cut_short_or_changed_anywhere_is_read_or_refused() {
    for seed in 0..40 {
        let (writer, _) = manifest(seed);
        let text = &writer.text;
        let mut random = Random(seed);
        for (at, character) in text.char_indices() {
            check(&text[..at]);
            let after = &text[at + character.len_utf8()..];
            check(&format!("{}{}{after}", &text[..at], random.pick(PIECES)));
        }
    }
    for seed in 0..20_000 {
        let mut random = Random(seed);
        let start = random.pick(&[
            "[vars]\na: ",
            "[vars]\na: {\n  ",
            "[actions]\n- copy a b ",
            "[actions]\n- run [",
            "[actions]\n- edit-config a {\n  a = ",
            "[actions]\n- include-remote a data.b=",
            "[data]\n",
            "a: b\n  ref=",
            "",
        ]);
        check(&format!("{start}{}", random.pieces(12)));
    }
}

#[test]
fn deep_nesting_is_read_or_refused() {
    let deep = |piece: &str| piece.repeat(20_000);
    for start in [
        "",
        "[vars]\na: ",
        "[vars]\na: ${",
        "[vars]\na: \"${",
        "[vars]\na: {\n ",
        "[data]\na = ",
        "[data]\n",
        "[actions]\n- run ",
        "[actions]\n- run a ",
        "[actions]\n- run a env.",
        "[actions]\n- include-remote a data.b=",
        "[actions]\n- include-remote a data.",
        "[actions]\n- edit-config a {\n a = ",
        "[actions]\n- edit-config a {\n ",
    ] {
        for piece in [
            "[", "{", "(", "a.", "{a=", "{'a':", "-", "!", "a[", "${", "'", "[[",
        ] {
            check(&format!("{start}{}", deep(piece)));
            check(&format!("{start}{}a = 1", deep(piece)));
        }
        for (open, close) in [("[", "]"), ("(", ")"), ("{a=", "}"), ("{'a':", "}")] {
            check(&format!("{start}{}1{}}}\n}}", deep(open), deep(close)));
        }
        check(&format!("{start}a{}=1", deep(".a")));
        check(&format!("{start}a{}}}", deep("[0]")));
    }
}

/// `1` within `tables` inline tables, each assigning to a key of `parts` parts.
fn nested(parts: usize, tables: usize) -> String {
    let key = vec!["x"; parts].join(".");
    (0..tables).fold("1".to_owned(), |value, _| format!("{{{key}={value}}}"))
}

/// Every way to write data or an assignment that holds `value`, what each is, and what it gives.
fn holding(value: &str) -> Vec<(&'static str, String, Result<Document, SyntaxError>)> {
    let native = |name, text: String| (name, text.clone(), Document::from_native(&text));
    let toml = |name, text: String| (name, text.clone(), Document::from_toml(&text));
    let include = "type = \"include-remote\", remote = \"r\"";
    let edit = "type = \"edit-config\", dest = \"~/x.json\"";
    let assign = format!("{{ path = [\"a\"], value = {value} }}");
    let lines = |fields: &str| format!("[[actions]]\n{}\n", fields.replace(", ", "\n"));
    vec![
        native("native data", format!("[data]\na = {value}\n")),
        toml("data", format!("[data]\na = {value}\n")),
        toml("data at the root", format!("data.a = {value}\n")),
        toml("inline data", format!("data = {{ a = {value} }}\n")),
        native(
            "native inclusion",
            format!("[actions]\ninclude-remote r data.a={value}\n"),
        ),
        toml("inclusion", format!("{}data.a = {value}\n", lines(include))),
        toml(
            "inclusion with a header",
            format!("{}[actions.data]\na = {value}\n", lines(include)),
        ),
        toml(
            "inline inclusion",
            format!("actions = [{{ {include}, data = {{ a = {value} }} }}]\n"),
        ),
        native(
            "native assignment",
            format!("[actions]\nedit-config ~/x.json {{\n  a.b.c = {value}\n}}\n"),
        ),
        toml(
            "assignment",
            format!(
                "{}[[actions.values]]\npath = [\"a\"]\nvalue = {value}\n",
                lines(edit)
            ),
        ),
        toml(
            "assignment in a list",
            format!("{}values = [{assign}]\n", lines(edit)),
        ),
        toml(
            "inline assignment",
            format!("actions = [{{ {edit}, values = [{assign}] }}]\n"),
        ),
    ]
}

fn assert_too_deep(name: &str, text: &str, read: Result<Document, SyntaxError>) {
    let error = read.expect_err(name);
    assert_eq!(
        error.message, "a value cannot nest more than 128 arrays and tables",
        "{name}"
    );
    assert!(!text[error.span].is_empty(), "{name}: no place");
}

#[test]
fn a_value_nests_as_deep_however_it_is_written() {
    let outer = vec!["x"; 64].join(".");
    let inner = vec!["x"; 63].join(".");
    let siblings = |value: &str| format!("{{ a = {value}, b = {value}, c = 1.5 }}");
    for value in [
        format!("{{{outer}={{{inner}=1}}}}"),
        nested(64, 2),
        format!("{{{outer}={{{inner}=[]}}}}"),
        format!("{{{outer}={{{inner}={{}}}}}}"),
        siblings(&format!("{{{outer}={{{inner}=1.5}}}}")),
        format!("[1.5, {}, 2.5]", nested(1, 60)),
    ] {
        for (name, _, read) in holding(&value) {
            let error = read.err().map(|error| error.message);
            assert_eq!(error, None, "{name}: {value}");
        }
    }
    for value in [
        format!("[{}]", nested(64, 2)),
        format!("{{{outer}={{{outer}=[]}}}}"),
        siblings(&nested(64, 2)),
        format!("[1.5, {}]", nested(64, 2)),
    ] {
        for (name, text, read) in holding(&value) {
            assert_too_deep(name, &text, read);
        }
    }
}

/// The parser limits the brackets and the parts of one key, and here neither is near its limit.
#[test]
fn dotted_keys_within_nested_brackets_are_refused_before_they_are_built() {
    for (parts, tables) in [(50, 40), (79, 78), (3, 70)] {
        let value = nested(parts, tables);
        for (name, text, read) in holding(&value) {
            assert_too_deep(name, &text, read);
        }
        for text in [
            format!("unknown = {value}\n"),
            format!("[vars]\na = {value}\n"),
            format!("[data]\na = {value} oops\n"),
            format!("[data]\na = {}", value.trim_end_matches('}')),
        ] {
            assert_too_deep(&text, &text, Document::from_toml(&text));
        }
    }
}

/// `count` headers of arrays of tables, each within the one before it.
fn arrays_of_tables(count: usize) -> String {
    (1..=count)
        .map(|parts| format!("[[data.{}]]\n", vec!["x"; parts].join(".")))
        .collect()
}

#[test]
fn an_array_of_tables_counts_as_both() {
    let both = |text: &str| [Document::from_toml(text), Document::from_native(text)];
    for read in both(&arrays_of_tables(64)) {
        assert!(read.is_ok());
    }
    let text = arrays_of_tables(65);
    let last = text.trim_end().rfind('\n').expect("a line before it");
    for read in both(&text) {
        assert!(read.as_ref().is_err_and(|error| error.span.start > last));
        assert_too_deep("65 headers", &text, read);
    }
    // 126 more in one of the two tables there makes 128, and 127 makes one too many.
    let siblings = "[[data.x]]\n".repeat(200);
    let more = |inner: usize| {
        let outer = vec!["x"; 64].join(".");
        let inner = vec!["x"; inner].join(".");
        format!("{siblings}a = {{{outer}={{{inner}=1}}}}\n")
    };
    for read in both(&more(62)) {
        assert!(read.is_ok());
    }
    for read in both(&more(63)) {
        assert_too_deep("a sibling", &more(63), read);
    }
}

/// The most that is built: what the guard cannot count, and then all that it allows.
#[test]
fn the_deepest_document_that_is_built_fits_a_small_stack() {
    let headers = arrays_of_tables(79);
    let key = |parts: usize| vec!["x"; parts].join(".");
    let text = format!("{headers}{} = {{{} = 1}}\n", key(30), key(23));
    let small = std::thread::Builder::new().stack_size(1024 * 1024);
    let read = small.spawn(move || {
        assert_too_deep("TOML", &text, Document::from_toml(&text));
        assert_too_deep("native", &text, Document::from_native(&text));
    });
    read.expect("a thread").join().expect("no overflow");
}

/// Only what holds a value counts toward how deep it is, and not what is written before it.
#[test]
fn depth_is_that_of_each_value_alone() {
    let floats = vec!["1.5"; 500].join(", ");
    let long = vec!["x"; 70].join(".");
    let lines: String = (0..20).map(|n| format!("{long}.y{n} = 1.5\n")).collect();
    let headers: String = (0..20)
        .map(|n| format!("[data.{long}.z{n}]\na.b = 1\n"))
        .collect();
    for text in [
        format!("[data]\na = [{floats}]\n"),
        format!("[data]\na = {{ {long} = [{floats}], b.c = 1.5 }}\n"),
        format!("[data]\n{lines}"),
        headers,
        format!("[[data.{long}]]\na = 1\n[[data.{long}]]\na = 1\n"),
    ] {
        let toml = Document::from_toml(&text);
        assert!(toml.is_ok(), "{text}: {:?}", toml.map(|_| ()));
        assert!(Document::from_native(&text).is_ok(), "{text}");
    }
}
