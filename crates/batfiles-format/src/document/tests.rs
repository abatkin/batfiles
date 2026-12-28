use serde::Deserialize;

use super::*;

fn document(text: &str) -> Document {
    Document::from_toml(text).unwrap_or_else(|error| panic!("{}\n{text}", error.message))
}

/// The path spelled `a.b.0.c`, where a number is an index.
fn path(written: &str) -> FieldPath {
    written
        .split('.')
        .fold(FieldPath::default(), |path, step| match step.parse() {
            Ok(index) => path.index(index),
            Err(_) => path.key(step),
        })
}

/// The value at `written` in `document`.
fn at(document: &Document, written: &str) -> Value {
    let mut document = document.clone();
    document
        .get_mut(&path(written))
        .unwrap_or_else(|| panic!("nothing at {written}"))
        .clone()
}

fn keys(content: &Content) -> Vec<&str> {
    let table = content.as_table().expect("a table");
    table
        .entries
        .iter()
        .map(|entry| entry.key.as_str())
        .collect()
}

fn note(text: &str) -> Line {
    Line::Comment(text.to_owned())
}

const DOCUMENT: &str = r##"# about vars
[vars] # beside vars
# above work
work = "false" # beside work

email = { command = ["git", "config"], cache = "1h" }

# about the first
[[actions]] # beside the first
type = "run"
# above command
command = [
  # above mise
  "mise", # beside mise

  "install",
  # after the items
]

[[actions]]
type = "copy"
trigger.after = "a"
trigger.every = "1h" # beside every

# at the end
"##;

#[test]
fn values_keep_their_types_and_written_order() {
    let document = document("z = 1\na = [1.5, true, 2026-01-02]\nm = { y = 'x', b = -3 }\n");
    assert_eq!(
        keys(&Content::Table(document.sections.clone())),
        ["z", "a", "m"]
    );
    assert_eq!(at(&document, "z").content, Content::Integer(1));
    assert_eq!(at(&document, "a.0").content, Content::Float(1.5));
    assert_eq!(at(&document, "a.1").content, Content::Boolean(true));
    assert!(matches!(at(&document, "a.2").content, Content::Datetime(_)));
    assert_eq!(at(&document, "m.b").content, Content::Integer(-3));
    assert_eq!(keys(&at(&document, "m").content), ["y", "b"]);
}

#[test]
fn a_table_written_after_its_subtable_keeps_its_place() {
    let document = document("[b.c]\nx = 1\n[a]\n[b]\ny = 2\n[b.a]\n");
    assert_eq!(keys(&Content::Table(document.sections.clone())), ["b", "a"]);
    assert_eq!(keys(&at(&document, "b").content), ["c", "y", "a"]);
}

#[test]
fn comments_and_blank_lines_stay_with_what_they_are_written_by() {
    let document = document(DOCUMENT);
    for (written, above, beside) in [
        ("vars", vec![note("# about vars")], Some("# beside vars")),
        (
            "vars.work",
            vec![note("# above work")],
            Some("# beside work"),
        ),
        ("vars.email", vec![Line::Blank], None),
        (
            "actions.0",
            vec![Line::Blank, note("# about the first")],
            Some("# beside the first"),
        ),
        ("actions.0.type", vec![], None),
        ("actions.0.command", vec![note("# above command")], None),
        (
            "actions.0.command.0",
            vec![note("# above mise")],
            Some("# beside mise"),
        ),
        ("actions.0.command.1", vec![Line::Blank], None),
        ("actions.1", vec![Line::Blank], None),
        ("actions.1.trigger", vec![], None),
        ("actions.1.trigger.every", vec![], Some("# beside every")),
    ] {
        let expected = Comments {
            above,
            beside: beside.map(str::to_owned),
        };
        assert_eq!(at(&document, written).comments, expected, "{written}");
    }
    let command = at(&document, "actions.0.command");
    let command = command.content.as_list().expect("a list");
    assert_eq!(command.closing, [note("# after the items")]);
    assert_eq!(
        document.sections.closing,
        [Line::Blank, note("# at the end")]
    );
}

#[test]
fn comments_between_braces_go_with_the_field_beside_or_below_them() {
    let document = document(
        "t = { # first\n  # above a\n  a.x = 1, # beside a\n  b = 2 # beside b\n  # last\n}\n",
    );
    assert_eq!(
        at(&document, "t.a.x").comments,
        Comments {
            above: vec![note("# first"), note("# above a")],
            beside: Some("# beside a".to_owned()),
        }
    );
    let beside = at(&document, "t.b").comments.beside;
    assert_eq!(beside.as_deref(), Some("# beside b"));
    let table = at(&document, "t").content;
    assert_eq!(table.as_table().expect("a table").closing, [note("# last")]);
}

#[test]
fn a_field_is_located_by_its_path() {
    let document = document(DOCUMENT);
    let located = |written: &str, part| &DOCUMENT[document.span(&path(written), part)];
    let email = "{ command = [\"git\", \"config\"], cache = \"1h\" }";
    for (written, value, key) in [
        ("vars", "[vars]", "vars"),
        ("vars.work", "\"false\"", "work"),
        ("vars.email.command.1", "\"config\"", "\"config\""),
        ("actions.0.command.1", "\"install\"", "\"install\""),
        ("actions.1.trigger.after", "\"a\"", "after"),
        // What is not there is located at the record that lacks it.
        ("vars.email.value", email, email),
        ("vars.work.0", "\"false\"", "\"false\""),
        ("actions.1.dest", "[[actions]]", "[[actions]]"),
    ] {
        assert_eq!(located(written, Part::Value), value, "{written}");
        assert_eq!(located(written, Part::Key), key, "{written}");
    }
    let second = DOCUMENT.rfind("[[actions]]").expect("the second action");
    assert_eq!(document.span(&path("actions.1"), Part::Value).start, second);
    assert_eq!(document.span(&path("remotes.core"), Part::Value), 0..0);
}

#[test]
fn a_nested_field_can_be_edited_and_removed() {
    let mut document = document(DOCUMENT);
    let trigger = document.get_mut(&path("actions.1.trigger")).expect("there");
    let Content::Table(trigger) = &mut trigger.content else {
        panic!("a table");
    };
    trigger.get_mut("after").expect("there").content = Content::String("b".to_owned());
    trigger.entries.remove(1);
    assert_eq!(
        at(&document, "actions.1.trigger.after").content,
        Content::String("b".to_owned())
    );
    assert_eq!(document.get_mut(&path("actions.1.trigger.every")), None);
    assert_eq!(document.get_mut(&path("actions.2")), None);
    assert_eq!(document.get_mut(&FieldPath::default()), None);
}

/// Data in every way TOML can write it, with other sections between its parts.
const SCATTERED: &str = r##"# about a
data.a = 1 # beside a
other.x = 1
data.b.c = "two" # beside c

# about vars
[vars]
v = "x"

# about data
[data.nested] # beside data
key = """
[vars]
"""

[[actions]]
type = "run"

[[data.list]]
n = 1
# between
[[data.list]]
n = 2

[[actions]]
type = "run"
[data.last.of]
all = { x = [1, 2] }

# at the end
"##;

#[test]
fn data_keeps_its_own_text_without_what_is_written_between_its_parts() {
    let mut document = document(SCATTERED);
    let data = |document: &Document| {
        let data = document.sections.get("data").expect("data");
        let Content::Data(data) = &data.content else {
            panic!("the data section");
        };
        data.clone()
    };
    let read = data(&document);
    assert_eq!(
        read.text(),
        r##"# about a
data.a = 1 # beside a
data.b.c = "two" # beside c

# about data
[data.nested] # beside data
key = """
[vars]
"""

[[data.list]]
n = 1
# between
[[data.list]]
n = 2
[data.last.of]
all = { x = [1, 2] }
"##
    );
    let again = data(&Document::from_toml(read.text()).expect("a document of its own"));
    assert_eq!(again.text(), read.text());
    for data in [read, again] {
        assert_eq!(
            keys(&Content::Data(data)),
            ["a", "b", "nested", "list", "last"]
        );
    }
    assert_eq!(
        document.sections.closing,
        [Line::Blank, note("# at the end")]
    );

    let span = document.span(&path("data.last.of.all.x.1"), Part::Value);
    assert_eq!(&SCATTERED[span], "2");
    // Editing the values would leave the text behind.
    assert_eq!(document.get_mut(&path("data")), None);
    assert_eq!(document.get_mut(&path("data.a")), None);
}

#[test]
fn a_repeated_key_is_located_with_its_first() {
    for (text, repeated, first) in [
        ("a = 1\nb = 2\na = 3\n", 12, 0),
        ("[a]\nx = 1\n[b]\n[a]\n", 15, 1),
        ("t = { x = 1, y = 2, x = 3 }\n", 20, 6),
        ("[[a]]\nx = 1\n[[a]]\nx = 1\n'x' = 2\n", 24, 18),
        // The rest of the text need not be valid.
        ("a = 1\na = 2\nb = \n", 6, 0),
        // Other repeats after it, on its line and in a list that ends on another.
        ("t = [{ x = 1, x = 2, y = 1, y = 2, x = 3 }]\n", 14, 7),
        ("t = [\n{ x = 1, x = 2 },\n{ x = 1, x = 2 },\n]\n", 15, 8),
    ] {
        let error = Document::from_toml(text).expect_err(text);
        assert_eq!(error.message, "duplicate key", "{text}");
        assert_eq!(error.span.start, repeated, "{text}");
        assert_eq!(error.first.expect(text).start, first, "{text}");
    }
    let error = Document::from_toml("a = 1\nb = \n").expect_err("no value");
    assert_eq!((error.span.start, error.first), (10, None));
    // Another error on its line hides the first.
    let error = Document::from_toml("t = { a = 1, a = 2, b = }").expect_err("no value");
    assert_eq!(error.first, None);
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Shape {
    Circle(Circle),
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Circle {
    radius: i64,
    names: Option<Vec<String>>,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Shapes {
    shapes: Vec<Shape>,
}

#[test]
fn a_type_field_names_the_variant_of_a_table() {
    let shapes: Shapes = document("shapes = [{ radius = 1, type = 'circle' }]")
        .read()
        .expect("a circle");
    let circle = Circle {
        radius: 1,
        names: None,
    };
    assert_eq!(shapes.shapes, [Shape::Circle(circle)]);
}

#[test]
fn a_refused_value_is_reported_by_its_path() {
    let error = document("shapes = ['circle']")
        .read::<Shapes>()
        .expect_err("a circle has a radius");
    assert_eq!(
        error.to_string(),
        "invalid type: string \"circle\", expected a table with a `type` field"
    );
    for (shape, message, written, part) in [
        (
            "type = 'circle'",
            "missing field `radius`",
            "shapes.0",
            Part::Value,
        ),
        (
            "radius = 1",
            "missing field `type`",
            "shapes.0",
            Part::Value,
        ),
        (
            "type = 'square'",
            "unknown variant `square`, expected `circle`",
            "shapes.0.type",
            Part::Value,
        ),
        (
            "type = 'circle', radius = 'x'",
            "invalid type: string \"x\", expected i64",
            "shapes.0.radius",
            Part::Value,
        ),
        (
            "type = 'circle', radius = 1, names = ['a', 2]",
            "invalid type: integer `2`, expected a string",
            "shapes.0.names.1",
            Part::Value,
        ),
        (
            "type = 'circle', size = 1",
            "unknown field `size`, expected `radius` or `names`",
            "shapes.0.size",
            Part::Key,
        ),
    ] {
        let error = document(&format!("shapes = [{{ {shape} }}]"))
            .read::<Shapes>()
            .expect_err(shape);
        assert_eq!(error.to_string(), message, "{shape}");
        assert_eq!(error.path(), &path(written), "{shape}");
        assert_eq!(error.part(), part, "{shape}");
    }
}
