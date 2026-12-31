//! Generated manifests written in both formats: ones that start as native text, ones that start as
//! TOML with spellings that the TOML writer never chooses, and either after a random edit.

use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
use crate::document::{Entry, Table, Value};
use crate::native::tests::generated::{
    PIECES, Random, SEEDS, double_quoted, for_each_seed, list, manifest, put, single_quoted,
};
use crate::native::tests::{content, fields};
use crate::records::{ACTIONS, CANDIDATES, Kind, typed};

/// Expressions that only TOML can hold as they are, or that the native format has to change, with
/// how many comments each has.
const TOML_EXPRESSIONS: &[(&str, usize)] = &[
    ("1 // } example", 1),
    ("[ // one\n  1, // two }\n  '//}', // \u{1b}\n]", 3),
    ("'a\rb' // }", 1),
    ("[1,\r\n2] // }\r\n", 1),
    // The expression language ignores less space than Rust does.
    (" \t1 // a\r", 1),
    ("1 // }\u{b}", 1),
    ("1\r", 0),
    ("\u{a0}1", 0),
];

/// How many comments the `edit-config` expressions of a manifest's `sections` have.
fn noted(sections: &Table) -> usize {
    let mut count = 0;
    for action in items(sections.get("actions")) {
        for assignment in items(field(action, "values")) {
            if let Some(Content::String(text)) =
                field(assignment, "expression").map(|value| &value.content)
            {
                let own = TOML_EXPRESSIONS.iter().find(|(one, _)| one == text);
                count += own.map_or(usize::from(text.contains("// note")), |(_, count)| *count);
            }
        }
    }
    count
}

fn field<'v>(value: &'v Value, name: &str) -> Option<&'v Value> {
    value.content.as_table()?.get(name)
}

fn items(value: Option<&Value>) -> &[Value] {
    let list = value.and_then(|value| value.content.as_list());
    list.map_or(&[], |list| &list.items)
}

/// One and `depth` lists around it.
fn nested(depth: usize) -> Content {
    let one = list([Content::Integer(1)]);
    (1..depth).fold(one, |value, _| list([value]))
}

/// Make a table of the list `value`, or a list of the table.
fn misplace(value: &mut Value) {
    let content = std::mem::replace(&mut value.content, Content::Boolean(true));
    value.content = match content {
        Content::List(items) => {
            let mut table = Table::default();
            for (index, item) in items.items.into_iter().enumerate() {
                put(&mut table, &format!("a{index}"), item.content);
            }
            Content::Table(table)
        }
        Content::Table(table) => list(table.entries.into_iter().map(|entry| entry.value.content)),
        content => content,
    };
}

/// Put some records of `sections` where there are none, which a manifest can be written with but
/// batfiles refuses.
fn misplace_records(random: &mut Random, sections: &mut Table) {
    if let Some(Content::List(actions)) =
        sections.get_mut("actions").map(|value| &mut value.content)
    {
        for action in &mut actions.items {
            if let Content::Table(action) = &mut action.content
                && let Some(values) = action.get_mut("values")
                && random.chance(20)
            {
                misplace(values);
            }
        }
    }
    if let Some(Content::Table(variables)) =
        sections.get_mut("vars").map(|value| &mut value.content)
    {
        for variable in &mut variables.entries {
            if let Content::Table(variable) = &mut variable.value.content
                && let Some(cases) = variable.get_mut("cases")
                && random.chance(20)
            {
                misplace(cases);
            }
            if let Content::Table(variable) = &mut variable.value.content
                && random.chance(20)
            {
                let mut command = Table::default();
                for key in ["x", "y"] {
                    put(&mut command, key, Content::String("a".to_owned()));
                }
                variable.entries.retain(|entry| entry.key != "command");
                put(variable, "command", Content::Table(command));
            }
        }
    }
    for section in &mut sections.entries {
        if section.key != "data" && random.chance(20) {
            misplace(&mut section.value);
        }
    }
}

/// Put what only TOML can say, or says in more ways, into some of the records of `sections`.
fn add_toml_spellings(random: &mut Random, sections: &mut Table) {
    if let Some(Content::List(actions)) =
        sections.get_mut("actions").map(|value| &mut value.content)
    {
        for action in &mut actions.items {
            add_to_action(random, action);
        }
    }
    let Some(Content::Table(lists)) = sections
        .get_mut("default-disabled")
        .map(|value| &mut value.content)
    else {
        return;
    };
    for entry in &mut lists.entries {
        if let Content::List(candidates) = &mut entry.value.content {
            for candidate in &mut candidates.items {
                if let Content::String(id) = &candidate.content
                    && random.chance(50)
                {
                    let mut table = Table::default();
                    put(&mut table, "id", Content::String(id.clone()));
                    candidate.content = Content::Table(table);
                }
            }
        }
    }
    for (name, _) in CANDIDATES {
        if lists.get(name).is_none() && random.chance(20) {
            put(lists, name, list([]));
        }
    }
}

fn add_to_action(random: &mut Random, action: &mut Value) {
    let shape = typed(ACTIONS, action);
    let (Some(shape), Content::Table(action)) = (shape, &mut action.content) else {
        panic!("a typed action");
    };
    for described in shape.positional {
        if described.kind == Kind::RepositoryPath && random.chance(50) {
            let mut table = Table::default();
            let remote = random.pick(&["core", "core", "core/x", ""]);
            put(&mut table, "remote", Content::String(remote.to_owned()));
            if random.chance(70) {
                let path = random.pick(&["x", "", "/a//b", "@c"]);
                put(&mut table, "path", Content::String(path.to_owned()));
            }
            if let Some(value) = action.get_mut(described.name) {
                value.content = Content::Table(table);
            }
        }
    }
    for described in shape.attributes() {
        let is_table = [Kind::Templates, Kind::Data].contains(&described.kind);
        if is_table && action.get(described.name).is_none() && random.chance(20) {
            put(action, described.name, Content::Table(Table::default()));
        }
    }
    let has_data = shape.attributes().any(|field| field.kind == Kind::Data);
    if has_data && action.get("data").is_none() && random.chance(30) {
        let mut inner = Table::default();
        let deep = nested(random.below(6) + 75);
        if random.chance(50) {
            put(&mut inner, "a", deep);
            put(&mut inner, "b", Content::Integer(1));
        } else {
            put(&mut inner, "b", Content::Integer(1));
            let mut item = Table::default();
            put(&mut item, "a", deep);
            put(&mut inner, "items", list([Content::Table(item)]));
        }
        let mut data = Table::default();
        put(&mut data, "x", Content::Table(inner));
        put(action, "data", Content::Table(data));
        if action.get("group").is_none() {
            put(action, "group", Content::String("g".to_owned()));
        }
    }
    let Some(Content::List(values)) = action.get_mut("values").map(|value| &mut value.content)
    else {
        return;
    };
    for assignment in &mut values.items {
        let Content::Table(assignment) = &mut assignment.content else {
            continue;
        };
        if random.chance(70) {
            continue;
        }
        assignment.entries.retain(|entry| entry.key == "path");
        if random.chance(50) {
            let (expression, _) = TOML_EXPRESSIONS[random.below(TOML_EXPRESSIONS.len())];
            put(
                assignment,
                "expression",
                Content::String(expression.to_owned()),
            );
        } else {
            // This many brackets fit in a value, and not all fit on a line with what is around it.
            let mut value = nested(random.below(5) + 75);
            if random.chance(50) {
                let mut table = Table::default();
                put(&mut table, "k", value);
                if random.chance(50) {
                    let inner = list([Content::Table(std::mem::take(&mut table))]);
                    put(&mut table, "items", inner);
                    put(&mut table, "last", Content::Integer(1));
                }
                value = match random.chance(50) {
                    true => Content::Table(table),
                    false => list([Content::Table(table)]),
                };
            }
            put(assignment, "value", value);
        }
    }
}

/// TOML text as it is written, and each comment in it.
struct Writer {
    random: Random,
    text: String,
    comments: Vec<String>,
}

impl Writer {
    /// A comment, which others can have the text of.
    fn comment(&mut self) {
        let comment = format!("# c{}", self.random.below(5));
        self.text.push_str(&comment);
        self.comments.push(comment);
    }

    /// Lines of nothing but space and comments.
    fn lines(&mut self) {
        while self.random.chance(20) {
            self.text.push_str(self.random.pick(&["", "  ", "\t"]));
            if self.random.chance(70) {
                self.comment();
            }
            self.newline();
        }
    }

    fn newline(&mut self) {
        let newline = self.random.pick(&["\n", "\n", "\n", "\r\n"]);
        self.text.push_str(newline);
    }

    /// End a line, perhaps with a comment on it and more lines after it.
    fn end(&mut self) {
        if self.random.chance(20) {
            self.text.push(' ');
            self.comment();
        }
        self.newline();
        self.lines();
    }

    /// Space between the parts of a value in brackets.
    fn space(&mut self) {
        match self.random.chance(80) {
            true => self.text.push(' '),
            false => self.end(),
        }
    }

    fn keys(&mut self, keys: &[String]) {
        for (index, key) in keys.iter().enumerate() {
            if index > 0 {
                self.text.push_str(self.random.pick(&[".", ".", " . "]));
            }
            if self.random.chance(80) {
                self.text.push_str(&dotted_key(&[key]));
            } else {
                let codes = key.chars().map(|c| format!("\\U{:08X}", u32::from(c)));
                let codes: String = codes.collect();
                self.text.push_str(&format!("\"{codes}\""));
            }
        }
    }

    fn value(&mut self, content: &Content) {
        match content {
            Content::String(text) => {
                let literal = single_quoted(&mut self.random, text);
                let literal = literal.filter(|_| self.random.chance(50));
                let written = literal.unwrap_or_else(|| double_quoted(&mut self.random, text));
                self.text.push_str(&written);
            }
            Content::List(list) => {
                self.text.push('[');
                for (index, item) in list.items.iter().enumerate() {
                    self.space();
                    self.value(&item.content);
                    if index + 1 < list.items.len() || self.random.chance(30) {
                        self.text.push(',');
                    }
                }
                self.space();
                self.text.push(']');
            }
            Content::Table(table) => {
                self.text.push('{');
                let count = table.entries.len();
                for (index, entry) in table.entries.iter().enumerate() {
                    self.assignments(vec![entry.key.clone()], &entry.value, true);
                    if index + 1 == count && self.random.chance(70) {
                        self.text.pop();
                    }
                }
                self.space();
                self.text.push('}');
            }
            Content::Integer(integer) => self.text.push_str(&integer.to_string()),
            Content::Boolean(boolean) => self.text.push_str(&boolean.to_string()),
            _ => panic!("{content:?}"),
        }
    }

    /// `value` under `keys`, or each field of it under those and its own key. Each is ended with a
    /// comma if it is `inline`, and with its line if not.
    fn assignments(&mut self, keys: Vec<String>, value: &Value, inline: bool) {
        if let Content::Table(table) = &value.content
            && !table.entries.is_empty()
            && self.random.chance(30)
        {
            for entry in &table.entries {
                let keys = [keys.as_slice(), std::slice::from_ref(&entry.key)].concat();
                self.assignments(keys, &entry.value, inline);
            }
            return;
        }
        if inline {
            self.space();
        }
        self.keys(&keys);
        self.text.push_str(" = ");
        self.value(&value.content);
        match inline {
            true => self.text.push(','),
            false => self.end(),
        }
    }

    /// `value` under `keys`, perhaps without what comes last in it, which goes to `later` to have
    /// headers.
    fn divided<'v>(
        &mut self,
        keys: Vec<String>,
        value: &'v Value,
        later: &mut Vec<(Vec<String>, &'v Value)>,
    ) {
        let entries = match &value.content {
            Content::Table(table) if self.random.chance(50) => table.entries.as_slice(),
            _ => &[],
        };
        let [first, rest @ ..] = entries else {
            return self.assignments(keys, value, false);
        };
        let under = |entry: &Entry| [keys.as_slice(), std::slice::from_ref(&entry.key)].concat();
        self.divided(under(first), &first.value, later);
        let count = rest
            .iter()
            .rev()
            .take_while(|entry| has_tables(&entry.value));
        let (lines, headed) = rest.split_at(rest.len() - count.count());
        for entry in lines {
            self.divided(under(entry), &entry.value, later);
        }
        later.extend(headed.iter().map(|entry| (under(entry), &entry.value)));
    }

    /// The table `value`, or each one of a list of them, under a header.
    fn headed(&mut self, keys: &[String], value: &Value) {
        let (tables, open, close) = match &value.content {
            Content::List(list) => (list.items.iter().collect(), "[[", "]]"),
            _ => (vec![value], "[", "]"),
        };
        for table in tables {
            let mut entries = table
                .content
                .as_table()
                .expect("a table")
                .entries
                .as_slice();
            // A table that is not in a list can be declared after what is first in it.
            while let [first, rest @ ..] = entries
                && open == "["
                && has_tables(&first.value)
                && self.random.chance(50)
            {
                let keys = [keys, std::slice::from_ref(&first.key)].concat();
                self.headed(&keys, &first.value);
                entries = rest;
            }
            self.text.push_str(open);
            self.keys(keys);
            self.text.push_str(close);
            self.end();
            // Only what comes last can have headers of its own without changing the order.
            let mut lines = entries.len();
            while lines > 0 && has_tables(&entries[lines - 1].value) && self.random.chance(60) {
                lines -= 1;
            }
            let mut later = Vec::new();
            for entry in &entries[..lines] {
                self.divided(vec![entry.key.clone()], &entry.value, &mut later);
            }
            for (inner, value) in later {
                self.headed(&[keys, &inner].concat(), value);
            }
            for entry in &entries[lines..] {
                self.headed(
                    &[keys, std::slice::from_ref(&entry.key)].concat(),
                    &entry.value,
                );
            }
        }
    }
}

fn has_tables(value: &Value) -> bool {
    let is_table = |value: &Value| matches!(value.content, Content::Table(_));
    is_table(value) || !items(Some(value)).is_empty() && items(Some(value)).iter().all(is_table)
}

/// The TOML manifest that `seed` makes, and what it should be read as.
fn toml_manifest(seed: u64) -> (Writer, Document) {
    let mut random = Random(seed);
    let (_, mut sections) = manifest(seed);
    add_toml_spellings(&mut random, &mut sections);
    if random.chance(20) {
        misplace_records(&mut random, &mut sections);
    }
    let mut writer = Writer {
        random,
        text: String::new(),
        comments: Vec::new(),
    };
    writer.lines();
    // Any section can come before the first header, and one that is not a table has to.
    let (bare, headed): (Vec<_>, Vec<_>) = sections
        .entries
        .iter()
        .partition(|entry| !has_tables(&entry.value) || writer.random.chance(30));
    for entry in bare {
        writer.assignments(vec![entry.key.clone()], &entry.value, false);
    }
    for entry in headed {
        writer.headed(std::slice::from_ref(&entry.key), &entry.value);
    }
    let format = Format::Toml;
    (writer, Document { sections, format })
}

#[test]
fn a_generated_toml_manifest_is_written_as_what_it_says() {
    let converted = AtomicU64::new(0);
    for_each_seed(|seed| {
        let (writer, expected) = toml_manifest(seed);
        let what = format!("seed {seed}\n{}", writer.text);
        let document = match Document::from_toml(&writer.text) {
            Ok(document) => document,
            // The parser has a limit of its own, which some of these pass.
            Err(error) if error.message.contains("max recursion depth") => return,
            Err(error) => panic!("{error:?}\n{what}"),
        };
        assert!(document.says_the_same_as(&expected), "{what}");
        let mut comments = document.comments();
        assert_eq!(
            comments.len(),
            writer.comments.len() + noted(&expected.sections),
            "{what}"
        );
        for comment in &writer.comments {
            let at = comments.iter().position(|one| one == comment);
            comments.remove(at.expect(&what));
        }
        let width = [1, 40, 120][seed as usize % 3];
        assert_reformats(&document, Format::Toml, width, &what);
        if document.write(Format::Native, width).is_ok() {
            assert_round_trips(&document, width, &what);
            converted.fetch_add(1, Ordering::Relaxed);
        }
        let mut random = Random(seed);
        for _ in 0..5 {
            let changed = changed(&mut random, &writer.text);
            if let Ok(document) = Document::from_toml(&changed) {
                let what = format!("seed {seed}\n{changed}");
                assert_reformats(&document, Format::Toml, width, &what);
            }
        }
    });
    let converted = converted.into_inner();
    assert!(converted > SEEDS / 2, "only {converted} were converted");
}

/// A generated manifest is the same after it is written in either format and read again.
#[test]
fn a_generated_manifest_is_written_as_what_it_says() {
    for_each_seed(|seed| {
        let (writer, _) = manifest(seed);
        let document = Document::from_native(&writer.text).expect("a manifest");
        let width = [1, 40, 120][seed as usize % 3];
        let comments = writer.comments + noted(&document.sections);
        assert_eq!(document.comments().len(), comments, "seed {seed}");
        let what = format!("seed {seed}\n{}", writer.text);
        assert_round_trips(&document, width, &what);
        // An empty section says nothing, and TOML has no way to write one for the actions.
        let said = |document: &Document| {
            let mut sections = document.sections.clone();
            sections
                .entries
                .retain(|section| !["{}", "[]"].contains(&content(&section.value).as_str()));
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
        let native = Document::from_native(&writer.text).expect("a manifest");
        let mut random = Random(seed);
        for format in FORMATS {
            let text = native.write(format, 100).expect("a text");
            for _ in 0..5 {
                let changed = changed(&mut random, &text);
                let read = match format {
                    Format::Native => Document::from_native(&changed),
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
