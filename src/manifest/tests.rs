use std::fmt::Write as _;
use std::path::Path;

use batfiles_format::{Comments, Content, Line, List, Table, Value};

use super::*;

mod native;

/// The path spelled `a.b.0.c`, where a number is an index.
fn path(written: &str) -> FieldPath {
    written
        .split('.')
        .fold(FieldPath::default(), |path, step| match step.parse() {
            Ok(index) => path.index(index),
            Err(_) => path.key(step),
        })
}

fn document(text: &str) -> Document {
    Document::from_toml(text).unwrap_or_else(|error| panic!("{}\n{text}", error.message))
}

/// What `document` declares, for comparison. It is taken as TOML whatever it was read from, since
/// the format changes only messages.
fn built(document: &Document) -> String {
    match Manifest::from_document(document, ManifestFormat::Toml, ReadAs::Leaf) {
        Ok(manifest) => format!("{manifest:#?}"),
        Err(Refusal::Schema(error)) => panic!("{error}"),
        Err(Refusal::Invalid(error)) => panic!("{error}"),
    }
}

/// Write `document` as TOML: each section and action under a header, and all else inline.
fn write(document: &Document) -> String {
    let mut text = String::new();
    for section in &document.sections.entries {
        match &section.value.content {
            Content::Data(data) => text.push_str(data.text()),
            Content::List(records) => {
                for record in &records.items {
                    write_record(&mut text, &format!("[[{}]]", section.key), record);
                }
            }
            _ => write_record(&mut text, &format!("[{}]", section.key), &section.value),
        }
    }
    write_lines(&mut text, &document.sections.closing);
    text
}

fn write_record(text: &mut String, header: &str, record: &Value) {
    let Content::Table(table) = &record.content else {
        panic!("a table");
    };
    write_lines(text, &record.comments.above);
    write_ending(text, header, &record.comments);
    for entry in &table.entries {
        write_lines(text, &entry.value.comments.above);
        let field = format!("{} = {}", key(&entry.key), inline(&entry.value));
        write_ending(text, &field, &entry.value.comments);
    }
    write_lines(text, &table.closing);
}

fn write_lines(text: &mut String, lines: &[Line]) {
    for line in lines {
        match line {
            Line::Blank => text.push('\n'),
            Line::Comment(comment) => writeln!(text, "{comment}").expect("a string"),
        }
    }
}

/// `written`, the comment beside it, and the end of the line.
fn write_ending(text: &mut String, written: &str, comments: &Comments) {
    let beside = comments.beside.iter().map(|comment| format!(" {comment}"));
    writeln!(text, "{written}{}", beside.collect::<String>()).expect("a string");
}

fn key(key: &str) -> String {
    toml::Value::String(key.to_owned()).to_string()
}

fn inline(value: &Value) -> String {
    let (open, close, items, closing): (_, _, Vec<(String, &Value)>, _) = match &value.content {
        Content::String(text) => return toml::Value::String(text.clone()).to_string(),
        Content::Integer(integer) => return integer.to_string(),
        Content::Float(float) => return format!("{float:?}"),
        Content::Boolean(boolean) => return boolean.to_string(),
        Content::Datetime(datetime) => return datetime.to_string(),
        Content::List(List { items, closing }) => {
            let items = items.iter().map(|item| (String::new(), item));
            ('[', ']', items.collect(), closing)
        }
        Content::Table(Table { entries, closing }) => {
            let fields = entries
                .iter()
                .map(|entry| (format!("{} = ", key(&entry.key)), &entry.value));
            ('{', '}', fields.collect(), closing)
        }
        Content::Data(_) => panic!("data is only a section"),
    };
    // One item to a line, so that a comment beside one cannot swallow the next.
    let mut text = format!("{open}\n");
    for (key, item) in items {
        write_lines(&mut text, &item.comments.above);
        write_ending(
            &mut text,
            &format!("{key}{},", inline(item)),
            &item.comments,
        );
    }
    write_lines(&mut text, closing);
    text.push(close);
    text
}

const TWO_ACTIONS: &str = r##"# variables
[vars]
work = "false"

# data stays as written
[data]
tokens = [ 1,2 ]   # spaced

# installs tools
[[actions]] # first
type = "run"
id = "tools"
# where they come from
command = [
  "mise", # the manager
  # everything
  "install",
]

# edits settings
[[actions]]
type = "edit-config"
id = "editor"
# the editor's own file
dest = "~/.config/editor.json"
trigger.after = ["tools"] # once they are there
values = [
  { path = ["theme"], value = "dark" },
  # who I am
  { path = ["name"], template = "${work}" }, # a template
]
# the end
"##;

#[test]
fn an_edited_document_is_built_and_written_alike_and_keeps_its_comments() {
    let mut document = document(TWO_ACTIONS);
    let before = built(&document);
    assert_eq!(before.matches("${work}").count(), 1, "{before}");

    let template = document
        .get_mut(&path("actions.1.values.1.template"))
        .expect("the template");
    template.content = Content::String("${work} again".to_owned());

    let written = write(&document);
    let read = self::document(&written);
    let after = built(&document);
    assert_eq!(after, before.replace("${work}", "${work} again"));
    assert_eq!(built(&read), after);

    // Everything but the edit, in the same order and beside the same records and fields.
    assert_eq!(write(&read), written);
    for comment in TWO_ACTIONS
        .lines()
        .filter_map(|line| line.find('#').map(|start| &line[start..]))
    {
        assert_eq!(written.matches(comment).count(), 1, "{comment}\n{written}");
    }
    for (path_of, above, beside) in [
        (
            "actions.0",
            vec![Line::Blank, Line::Comment("# installs tools".to_owned())],
            Some("# first"),
        ),
        (
            "actions.0.command",
            vec![Line::Comment("# where they come from".to_owned())],
            None,
        ),
        (
            "actions.1",
            vec![Line::Blank, Line::Comment("# edits settings".to_owned())],
            None,
        ),
        (
            "actions.1.dest",
            vec![Line::Comment("# the editor's own file".to_owned())],
            None,
        ),
        (
            "actions.1.values.1",
            vec![Line::Comment("# who I am".to_owned())],
            Some("# a template"),
        ),
    ] {
        for document in [&document, &read] {
            let mut document = document.clone();
            let value = document.get_mut(&path(path_of)).expect(path_of);
            assert_eq!(value.comments.above, above, "{path_of}");
            assert_eq!(value.comments.beside.as_deref(), beside, "{path_of}");
        }
    }
    assert!(written.contains("# data stays as written\n[data]\ntokens = [ 1,2 ]   # spaced\n"));
}

#[test]
fn an_assignment_with_two_sources_is_kept_by_the_document_and_refused_by_the_manifest() {
    let text = "[[actions]]\n\
                type = \"edit-config\"\n\
                dest = \"~/a.json\"\n\
                values = [{ path = [\"a\"], value = 1, template = \"x\" }]\n";
    let written = write(&document(text));
    let read = document(&written);
    assert_eq!(write(&read), written);
    for (field, content) in [
        ("value", Content::Integer(1)),
        ("template", Content::String("x".to_owned())),
    ] {
        let mut read = read.clone();
        let value = read.get_mut(&path("actions.0.values.0").key(field));
        assert_eq!(value.expect(field).content, content);
    }
    assert_eq!(
        located(text),
        "action 1: the assignment to `[\"a\"]` must have exactly one of `value`, `expression`, and \
         `template`; it has `value` and `template` at 4:38 first 4:27"
    );
    let error =
        Manifest::parse(&written, ManifestFormat::Toml, ReadAs::Leaf).expect_err("two sources");
    assert!(error.to_string().contains("it has `value` and `template`"));
}

/// Why `text` is refused as a leaf manifest, and where: `<message> at L:C`, then
/// ` first L:C` for a conflict.
fn located(text: &str) -> String {
    let error = Manifest::parse(text, ManifestFormat::Toml, ReadAs::Leaf).expect_err(text);
    let shown = error.in_file(Path::new("m"));
    let (_, rest) = shown.split_once("at line ").expect("a place");
    let place = rest.split('\n').next().expect("a line");
    let place = place
        .replace(", column ", ":")
        .replace(" (first at line ", " first ")
        .replace(')', "");
    format!("{error} at {place}")
}

/// Check that `text`, without its marks, is refused with `message` at the byte after `▶`, and
/// that the first of a conflict is at the one after `▷`.
#[track_caller]
fn refused_at_mark(text: &str, message: &str) {
    let place = |mark: char| {
        let other = if mark == '▶' { '▷' } else { '▶' };
        let text = text.replace(other, "");
        let before = &text[..text.find(mark)?];
        let line = before.rsplit('\n').next().unwrap_or_default();
        Some(format!(
            "{}:{}",
            before.matches('\n').count() + 1,
            line.chars().count() + 1
        ))
    };
    let mut expected = format!("at {}", place('▶').expect("a mark"));
    if let Some(first) = place('▷') {
        write!(expected, " first {first}").expect("a string");
    }
    let located = located(&text.replace(['▶', '▷'], ""));
    assert!(located.contains(message), "{text}\n{located}");
    assert!(
        located.ends_with(&expected),
        "{text}\n{located}\n{expected}"
    );
}

/// [`refused_at_mark`] for a second action of the type `kind` holding `fields`.
#[track_caller]
fn action_refused(kind: &str, fields: &str, message: &str) {
    let (header, fields) = match fields.strip_prefix('!') {
        Some(fields) => ("▶[[actions]]", fields),
        None => ("[[actions]]", fields),
    };
    refused_at_mark(
        &format!(
            "[remotes.core]\ntype = \"git\"\nurl = \"u\"\n\
             [remotes.file]\ntype = \"file\"\nurl = \"https://e.example\"\n\
             [[actions]]\ntype = \"create-dir\"\nid = \"one\"\ndest = \"~/a\"\n\n\
             {header}\ntype = \"{kind}\"\n{fields}\n\n\
             [[actions]]\ntype = \"create-dir\"\nid = \"three\"\ndest = \"~/a\"\n"
        ),
        message,
    );
}

#[test]
fn a_bad_action_field_is_located_at_its_value() {
    for (kind, fields, message) in [
        ("create-dir", "dest = ▶3", "expected a string"),
        ("create-dir", "dest = ▶\"\"", "dest is empty"),
        ("create-dir", "id = ▶\"a.b\"\ndest = \"~\"", "`a.b`"),
        ("create-dir", "dest = \"~\"\nwhen = ▶\"a &&\"", "when"),
        ("create-dir", "dest = \"~\"\n▶wehn = \"a\"", "unknown field"),
        (
            "create-dir",
            "dest = \"~\"\n▷unless = \"a\"\n▶when = \"b\"",
            "both `when` and `unless`",
        ),
        ("copy", "source = ▶\"../a\"\ndest = \"~/a\"", "outside"),
        (
            "copy",
            "source = { remote = \"core\", path = ▶\"../a\" }\ndest = \"~/a\"",
            "outside",
        ),
        (
            "copy",
            "source = { path = \"a\", remote = ▶\"none\" }\ndest = \"~/a\"",
            "does not declare",
        ),
        (
            "copy",
            "source = ▶\"@none/a\"\ndest = \"~/a\"",
            "does not declare",
        ),
        (
            "copy",
            "source = { remote = \"core\", ▶file = \"a\" }\ndest = \"~/a\"",
            "unknown field `file`",
        ),
        (
            "copy",
            "source = ▶{ path = \"a\" }\ndest = \"~/a\"",
            "missing field `remote`",
        ),
        (
            "copy",
            "source = \"a\"\ndest = \"~/a\"\ninclude = [\"a\", ▶\"/b\"]",
            "starts with `/`",
        ),
        (
            "symlink-dir",
            "source-dir = \"a\"\ndest-dir = \"~/a\"\nexclude = [\"a\", ▶\"b/c\"]",
            "contains `/`",
        ),
        (
            "symlink-dir",
            "source-dir = \"a\"\ndest-dir = \"~/a\"\nexclude = ▶\"b/c\"",
            "contains `/`",
        ),
        (
            "symlink-dir",
            "source-dir = ▶\"@file\"\ndest-dir = \"~/a\"",
            "single file",
        ),
        (
            "fetch-archive",
            "source = \"https://e.example\"\ndest = \"~/a\"\narchive-root = ▶\"/\"",
            "archive-root",
        ),
        ("run", "command = [\"a\", ▶\"${\"]", "command"),
        ("run", "command = [\"a\", ▶2]", "expected a string"),
        ("run", "command = ▶\"${\"", "command"),
        ("run", "command = ▶[]", "nothing to run"),
        (
            "run",
            "command = \"a\"\nenv = { A = \"\", B = ▶\"${\" }",
            "env",
        ),
        (
            "run",
            "command = \"a\"\nenv = { ▶\"A=\" = \"\" }",
            "variable name",
        ),
        (
            "run",
            "command = \"a\"\ncommand-timeout = ▶\"0s\"",
            "greater than zero",
        ),
        (
            "run",
            "command = \"a\"\ntrigger = ▶\"missing\"",
            "cannot be `missing`",
        ),
        (
            "run",
            "command = \"a\"\ntrigger = ▶\"daily\"",
            "not a trigger",
        ),
        (
            "run",
            "!command = \"a\"\ntrigger = \"once\"",
            "needs an `id`",
        ),
        ("run", "!id = \"two\"", "missing field `command`"),
    ] {
        action_refused(kind, fields, message);
    }
    refused_at_mark("[[actions]]\ntype = ▶\"ran\"\n", "unknown variant `ran`");
    refused_at_mark("▶[[actions]]\nid = \"a\"\n", "missing field `type`");
    refused_at_mark("actions = [▶{ id = \"a\" }]\n", "missing field `type`");
}

#[test]
fn a_bad_trigger_is_located_at_the_target_or_field() {
    for (trigger, message) in [
        ("trigger.after = [\"one\", ▶\"-\"]", "`after` target `-`"),
        ("trigger.after = ▶\"-\"", "`after` target `-`"),
        ("trigger.after = [\"one\", ▶\"three\"]", "is action 3"),
        ("trigger.after = [\"one\", ▶\"two\"]", "the action itself"),
        ("trigger = { after = [\"one\", ▶\"four\"] }", "no action"),
        ("trigger = { after = ▶\"four\" }", "no action"),
        (
            "trigger.after = [\"@core\", ▶\"@none\"]",
            "`[remotes.none]`",
        ),
        ("trigger = { after = ▶[] }", "follows nothing"),
        ("trigger = { every = ▶\"soon\" }", "not a valid duration"),
        (
            "trigger = { ▷every = \"1h\", ▶after = \"one\" }",
            "not both",
        ),
        (
            "trigger = { ▷after = \"one\", ▶every = \"1h\" }",
            "not both",
        ),
        ("trigger = ▶{}", "writes `every` or `after`"),
    ] {
        let fields = format!("id = \"two\"\ncommand = \"true\"\n{trigger}");
        action_refused("run", &fields, message);
    }
}

#[test]
fn a_bad_assignment_is_located_inside_its_action() {
    for (values, message) in [
        ("values = ▶[]", "`values` is empty"),
        ("values = [▶{ path = [\"a\"] }]", "none of them"),
        ("values = [{ path = ▶[], value = 1 }]", "is empty"),
        (
            "values = [{ path = [\"a\", ▶1], value = 1 }]",
            "expected a string",
        ),
        (
            "values = [{ path = [\"a\"], ▷template = \"\", ▶value = 1, expression = \"1\" }]",
            "`value` and `expression` and `template`",
        ),
        (
            "values = [{ path = [\"a\"], value = 1 }, { path = [\"b\"], template = ▶\"${\" }]",
            "template",
        ),
        (
            "values = [{ path = [\"a\"], value = 1 }, { path = [\"b\"], expression = ▶\"1 +\" }]",
            "expression",
        ),
        (
            "values = [{ path = ▷[\"a\"], value = 1 }, { path = ▶[\"a\"], value = 2 }]",
            "more than once",
        ),
        (
            "values = [{ path = ▷[\"a\", \"b\"], value = 1 }, { path = ▶[\"a\"], value = 2 }]",
            "which is inside it",
        ),
        (
            "values = [{ path = [\"a\"], value = { b = [1, ▶nan] } }]",
            "`value.b[1]` holds NaN",
        ),
        (
            "[[actions.values]]\npath = [\"a\"]\nvalue = 1\n▶[[actions.values]]\nvalue = 1",
            "missing field `path`",
        ),
    ] {
        action_refused(
            "edit-config",
            &format!("dest = \"~/a.json\"\n{values}"),
            message,
        );
    }
    action_refused(
        "edit-config",
        "values = []\ndest = ▶\"~/a.ini\"",
        "does not end in",
    );
}

#[test]
fn a_bad_inclusion_is_located_at_the_filter_or_override() {
    for (fields, message) in [
        ("remote = ▶\"none\"", "not declared"),
        ("remote = ▶\"file\"", "is of type `file`"),
        (
            "remote = \"core\"\n▷exclude-groups = []\n▶install-groups = []",
            "writes both `install-groups` and `exclude-groups`",
        ),
        (
            "remote = \"core\"\ninstall-groups = [\"a\", ▶\"b c\"]",
            "`b c`",
        ),
        (
            "remote = \"core\"\nvars = { a = \"\", b = ▶\"${\" }",
            "for `b`",
        ),
        ("remote = \"core\"\nvars = { ▶facts = \"\" }", "reserved"),
        (
            "remote = \"core\"\npass-data = [▷\"a\", \"b\", ▶\"a\"]",
            "more than once",
        ),
        (
            "remote = \"core\"\npass-data = [\"a\", ▷\"b\"]\ndata = { ▶b = 1 }",
            "`data` also writes",
        ),
        (
            "remote = \"core\"\n[actions.data]\na.b = ▶nan",
            "`a.b` holds NaN",
        ),
    ] {
        action_refused("include-remote", fields, message);
    }
}

#[test]
fn a_bad_section_entry_is_located_at_its_field() {
    for (text, message) in [
        ("[remotes.a]\ntype = \"git\"\nurl = ▶\"\"\n", "url is empty"),
        ("remotes.a = ▶{ type = \"git\" }\n", "missing field `url`"),
        (
            "[remotes.▷a]\ntype = \"git\"\nurl = \"u\"\n[remotes.▶A]\ntype = \"git\"\nurl = \"u\"\n",
            "differ only in case",
        ),
        ("[remotes.▶\"a b\"]\ntype = \"git\"\nurl = \"u\"\n", "`a b`"),
        (
            "▶[remotes.a]\ntype = \"file\"\n",
            "neither `url` nor `release`",
        ),
        (
            "[remotes.a]\ntype = \"file\"\n▷release = \"a/b\"\n▶url = \"u\"\n",
            "both `url` and `release`",
        ),
        (
            "[remotes.a]\ntype = \"file\"\nrelease = ▶\"a\"\n",
            "OWNER/REPO",
        ),
        (
            "[remotes.a]\ntype = \"file\"\nrelease = { repo = \"a/b\", tag = ▶\"\" }\n",
            "tag is empty",
        ),
        (
            "[remotes.a]\ntype = \"file\"\nrelease = { repo = \"a/b\", forge = ▶\"c\" }\n",
            "`[forges.c]`",
        ),
        (
            "[remotes.a]\ntype = \"file\"\nrelease = { repo = \"a/b\", ▷libc = \"gnu\", ▶asset = \"c\" }\n",
            "`libc` and `asset`",
        ),
        ("[forges.▶github]\norigin = \"\"\napi = \"\"\n", "built in"),
        (
            "[forges.a]\norigin = \"https://a.example\"\napi = ▶\"ftp://a.example\"\n",
            "not an http",
        ),
        (
            "[forges.a]\norigin = \"https://a.example\"\napi = ▶\"https://b.example\"\ncredentials = \"git\"\n",
            "elsewhere",
        ),
        (
            "[default-disabled]\nactions = [\"a\", ▶\"b..c\"]\n",
            "`b..c`",
        ),
        (
            "[default-disabled]\ngroups = [\"a\", { id = \"b\", when = ▶\"(\" }]\n",
            "group `b`",
        ),
        ("data = { a = [1, ▶2026-01-01] }\n", "`a[1]` holds a date"),
        ("vars.a = \"\"\n▶actoins = []\n", "unknown field `actoins`"),
        ("[data]\n▷a = 1\n▶a = 2\n", "duplicate key"),
        ("a = ▶\n", "string values must be quoted"),
    ] {
        refused_at_mark(text, message);
    }
}

#[test]
fn a_bad_variable_is_located_in_its_case() {
    for (vars, message) in [
        ("a = ▶3", "expected a string value"),
        ("a = \"\"\nb = ▶\"${\"", "variable `b`"),
        (
            "a = ▶{ cache = \"1h\" }",
            "needs `command`, or lists `cases`",
        ),
        (
            "a = { command = \"\", command-timeout = ▶\"0s\" }",
            "greater than zero",
        ),
        ("a = { command = [\"\", ▶\"${\"] }", "command"),
        (
            "a = { ▷cache = \"1h\", ▶cases = [{ value = \"\" }] }",
            "beside `cases`",
        ),
        ("a = { cases = ▶[] }", "`cases` is empty"),
        (
            "a = { cases = [▶{ value = \"\" }, { value = \"\" }] }",
            "case 1 has no `when`",
        ),
        (
            "a = { cases = [{ when = \"b\", value = \"\" }, ▶{ when = \"c\" }] }",
            "case 2: a case needs",
        ),
        (
            "[[vars.a.cases]]\nwhen = \"b\"\nvalue = \"\"\n▶[[vars.a.cases]]\nwhen = \"c\"",
            "case 2: a case needs",
        ),
        (
            "a = { cases = [{ when = \"b\", value = \"\" }, { ▷command = \"\", ▶value = \"\" }] }",
            "beside `value`",
        ),
        (
            "a = { cases = [{ when = \"b\", value = \"\" }, { value = ▶\"${\" }] }",
            "case 2: value",
        ),
        (
            "a = { cases = [{ when = \"b\", value = \"\" }, { when = ▶\"(\", value = \"\" }] }",
            "case 2: when",
        ),
        (
            "a = { cases = [{ command = \"\", cache = ▶\"XX\" }] }",
            "`XX` is not a valid duration",
        ),
        (
            "a = { cases = [{ value = \"\", ▶unless = \"\" }] }",
            "unknown field `unless`",
        ),
    ] {
        refused_at_mark(&format!("[vars]\n{vars}\n"), message);
    }
}
