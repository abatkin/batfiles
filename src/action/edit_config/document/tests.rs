use super::*;
use crate::manifest::assignment::Assignment;
use crate::manifest::file::ManifestFormat;
use ConfigFormat::{Json, Jsonc, Toml, Yaml};
use serde::Deserialize;

#[derive(Deserialize)]
struct Values {
    values: Vec<Assignment>,
}

/// A refusal as a TOML manifest's author sees it.
fn shown(error: &EditError) -> String {
    error.message(ManifestFormat::Toml)
}

/// Assignments written as inline tables, one to a line.
fn assignments(lines: &str) -> Vec<Assignment> {
    let lines: Vec<&str> = lines.lines().map(str::trim).collect();
    let document = format!("values = [{}]", lines.join(", "));
    ::toml::from_str::<Values>(&document)
        .unwrap_or_else(|error| panic!("{document}: {error}"))
        .values
}

fn changes(assignments: &[Assignment]) -> Vec<Change<'_>> {
    assignments
        .iter()
        .map(|it| Change {
            path: it.path.keys(),
            value: it.value.clone().expect("a literal"),
        })
        .collect()
}

/// `text` with the assignments `lines` made, after checking that every value is then there and
/// that nothing further would change.
#[track_caller]
fn edited(format: ConfigFormat, text: &str, lines: &str) -> String {
    let assignments = assignments(lines);
    let changes = changes(&assignments);
    let edited = Document::parse(format, text.as_bytes())
        .and_then(|document| document.with(&changes))
        .unwrap_or_else(|error| panic!("{format}: {}\n{text}", shown(&error)));
    let again = Document::parse(format, edited.as_bytes()).expect("the edited text");
    for change in &changes {
        assert!(again.holds(change.path, &change.value), "{edited}");
    }
    edited
}

#[track_caller]
fn refused(format: ConfigFormat, text: &str, lines: &str) -> String {
    let assignments = assignments(lines);
    let changes = changes(&assignments);
    match Document::parse(format, text.as_bytes()).and_then(|document| document.with(&changes)) {
        Ok(edited) => panic!("{format}: edited\n{text}\nto\n{edited}"),
        Err(error) => shown(&error),
    }
}

/// The same edit in every format: values replaced and added at several depths, between comments
/// where the format has them, and with each line ending and with no final newline.
#[test]
fn an_edit_keeps_every_byte_around_it() {
    let lines = r#"{ path = ["models"], value = ["b", "c"] }
        { path = ["server", "port"], value = 9090 }
        { path = ["server", "tls", "on"], value = false }
        { path = ["server", "tls", "ca"], value = [] }
        { path = ["added", "deep"], value = "x y" }"#;
    for (format, before, after) in [
        (
            Json,
            r#"{
    "token" : "s3cret",
    "models": ["a", "b"],
    "server": {
        "port": 8080, "host":"h"
    }
}
"#,
            r#"{
    "token" : "s3cret",
    "models": ["b", "c"],
    "server": {
        "port": 9090, "host":"h", "tls": {"ca": [], "on": false}
    },
    "added": {
        "deep": "x y"
    }
}
"#,
        ),
        (
            Jsonc,
            r#"// Top.
{
  /* mine */ "token" : "s3cret", // keep
  "models": [
    "a",
    "b", // last
  ],
  "server": {
    "port": 8080, // was 80
    // "tls": {},
  },
  // The end.
}
"#,
            r#"// Top.
{
  /* mine */ "token" : "s3cret", // keep
  "models": [
    "b",
    "c"
  ],
  "server": {
    "port": 9090, // was 80
    // "tls": {},
    "tls": {
      "ca": [],
      "on": false
    },
  },
  // The end.
  "added": {
    "deep": "x y"
  },
}
"#,
        ),
        (
            Toml,
            r#"# Top.
token   = 's3cret' # keep
models = [
  "a",
  "b", # last
]

# The server.
[server] # here
  port = 8_080 # was 80
# tls = {}

[other]
at = 2026-01-01
"#,
            r#"# Top.
token   = 's3cret' # keep
models = [
  "b",
  "c",
]

# The server.
[server] # here
  port = 9090 # was 80
# tls = {}

[server.tls]
ca = []
on = false

[other]
at = 2026-01-01

[added]
deep = "x y"
"#,
        ),
        (
            Yaml,
            r#"# Top.
token:   's3cret' # keep
models:
    - a
    - "b" # last
# The server.
server:
    port: 8080 # was 80
    # tls: {}
other: ~
"#,
            r#"# Top.
token:   's3cret' # keep
models:
    - b
    - c
# The server.
server:
    port: 9090 # was 80
    tls:
        ca: []
        on: false
    # tls: {}
other: ~
added:
    deep: x y
"#,
        ),
    ] {
        // YAML 1.1 reads a plain `on` as a boolean, so as a key it is quoted.
        let after = match format {
            Yaml => after.replace(" on:", " \"on\":"),
            _ => after.to_owned(),
        };
        assert_eq!(edited(format, before, lines), after, "{format}");

        let (before, after) = (before.trim_end(), after.trim_end());
        assert_eq!(edited(format, before, lines), after, "{format}, unended");

        let crlf = |text: &str| text.replace('\n', "\r\n");
        assert_eq!(
            edited(format, &crlf(before), lines),
            crlf(after),
            "{format}"
        );

        let marked = |text: &str| format!("\u{feff}{text}");
        assert_eq!(edited(format, &marked(before), lines), marked(after));
    }
}

#[test]
fn a_value_matches_by_type_and_content_however_it_is_written() {
    let lines = r#"{ path = ["s"], value = "a\"b" }
        { path = ["i"], value = 10 }
        { path = ["f"], value = 100.0 }
        { path = ["l"], value = [1, "x", {}] }
        { path = ["o"], value = { a = true, b = [] } }"#;
    for (format, text) in [
        (
            Json,
            r#"{"o":{"b":[ ],"a":true},"l":[1,"\u0078",{ }],"f":1.0E2,"i":10,"s":"a\"b"}"#,
        ),
        (
            Jsonc,
            "{\"o\": {\"b\": [/* none */], \"a\": true,}, // c\n\"l\": [1, \"x\", {},], \
             \"f\": 100.0, \"i\": 10, \"s\": \"a\\u0022b\"}",
        ),
        (
            Toml,
            "s = '''a\"b'''\ni = 0xA\nf = 1e2\nl = [1, 'x',\n{}]\no.b = []\no.a = true\n",
        ),
        (
            Toml,
            "s = 'a\"b'\ni = +1_0\nf = 100.0\nl = [1, \"\\x78\", {}]\n[o]\nb = []\na = true\n",
        ),
        (
            Yaml,
            "s: a\"b\ni: 0xA\nf: 1.0e+2\nl:\n- 1\n- x\n- {}\no: {\"b\": [], a: True}\n",
        ),
        (
            Yaml,
            "s: |-\n  a\"b\ni: +10\nf: 100.\nl: [1, \"\\x78\", {}]\no:\n  b: []\n  a: TRUE\n",
        ),
    ] {
        let document = Document::parse(format, text.as_bytes()).expect(text);
        for assignment in &assignments(lines) {
            let value = assignment.value.as_ref().expect("a literal");
            assert!(document.holds(assignment.path.keys(), value), "{text}");
        }
        for other in [
            r#"{ path = ["i"], value = 10.0 }"#,
            r#"{ path = ["f"], value = 100 }"#,
            r#"{ path = ["i"], value = "10" }"#,
            r#"{ path = ["l"], value = ["x", 1, {}] }"#,
            r#"{ path = ["l"], value = [1, "x", []] }"#,
            r#"{ path = ["o"], value = { a = true } }"#,
        ] {
            let other = assignments(other);
            let value = other[0].value.as_ref().expect("a literal");
            assert!(!document.holds(other[0].path.keys(), value), "{text}");
        }
    }
}

#[test]
fn a_new_file_is_written_in_its_formats_own_style() {
    let lines = r#"{ path = ["top", "models"], value = ["a", "10"] }
        { path = ["top", "servers"], value = [{ name = "x", options = { port = 1, tags = [] } }] }
        { path = ["ratio"], value = 1e100 }
        { path = ["a.b"], value = {} }"#;
    let values = assignments(lines);
    for (format, expected) in [
        (
            Json,
            r#"{
  "a.b": {},
  "ratio": 1.0e+100,
  "top": {
    "models": [
      "a",
      "10"
    ],
    "servers": [
      {
        "name": "x",
        "options": {
          "port": 1,
          "tags": []
        }
      }
    ]
  }
}
"#,
        ),
        (
            Toml,
            r#"ratio = 1.0e+100
"a.b" = {}

[top]
models = ["a", "10"]

[[top.servers]]
name = "x"

[top.servers.options]
port = 1
tags = []
"#,
        ),
        (
            Yaml,
            r#"top:
  models:
    - a
    - "10"
  servers:
    - name: x
      options:
        port: 1
        tags: []
ratio: 1.0e+100
a.b: {}
"#,
        ),
    ] {
        let changes = changes(&values);
        let created = Document::vacant(format).with(&changes).expect("a file");
        assert_eq!(created, expected);
        // An empty file is the same start, except in JSON, where it is not valid.
        if format == Json {
            assert!(refused(Json, "", lines).contains("not valid JSON at line 1, column 1"));
        } else {
            assert_eq!(edited(format, "", lines), expected);
        }
    }
}

#[test]
fn json_objects_grow_as_they_are_written() {
    let one = r#"{ path = ["o", "n"], value = [1, 2] }"#;
    for (before, after) in [
        (r#"{"o":{"a":1}}"#, r#"{"o":{"a":1,"n":[1,2]}}"#),
        (r#"{"o": {}}"#, r#"{"o": {"n": [1, 2]}}"#),
        (
            r#"{ "o": { "a": 1 } }"#,
            r#"{ "o": { "a": 1, "n": [1, 2] } }"#,
        ),
        (
            "{\n\t\"o\": {}\n}",
            "{\n\t\"o\": {\n\t\t\"n\": [\n\t\t\t1,\n\t\t\t2\n\t\t]\n\t}\n}",
        ),
        (
            "{\n\n}",
            "{\n  \"o\": {\n    \"n\": [\n      1,\n      2\n    ]\n  }\n\n}",
        ),
    ] {
        assert_eq!(edited(Json, before, one), after);
    }
    for (before, after) in [
        ("{\"o\": {/* c */}}", "{\"o\": {/* c */ \"n\": [1, 2]}}"),
        (
            "{\"o\": {\"a\": 1 // c\n}}",
            "{\"o\": {\"a\": 1, // c\n\"n\": [1, 2]}}",
        ),
        (
            "{\"o\": {\"a\": \"//\", /* , */ }}",
            "{\"o\": {\"a\": \"//\", /* , */ \"n\": [1, 2], }}",
        ),
    ] {
        assert_eq!(edited(Jsonc, before, one).replace("\n}}", "}}"), after);
    }
}

#[test]
fn toml_tables_are_edited_as_they_are_written() {
    for (before, lines, after) in [
        // Dotted keys, and an inline table.
        (
            "a.b = 1\nc = { d = 1 }\n",
            r#"{ path = ["a", "x"], value = { y = 1 } }
               { path = ["c", "x.y"], value = [{ z = 1 }] }"#,
            "a.b = 1\na.x = { y = 1 }\nc = { d = 1, \"x.y\" = [{ z = 1 }] }\n",
        ),
        // A table that only the header of another implies, and a top level with no entries.
        (
            "# Of the table.\n[a.b]\nx = 1\n",
            r#"{ path = ["a", "k"], value = 1 }
               { path = ["top"], value = "v" }"#,
            "top = \"v\"\n\n# Of the table.\n[a.b]\nx = 1\n\n[a]\nk = 1\n",
        ),
        // Dotted keys below the header of a table inside the one they write.
        (
            "[a.b.c]\nx = 1\n[a]\nb.y = 2\n",
            r#"{ path = ["a", "b", "v"], value = 1 }"#,
            "[a.b.c]\nx = 1\n[a]\nb.y = 2\nb.v = 1\n",
        ),
        // An array of tables, and a table, each with others inside.
        (
            "[[s]] # one\nn = 1\n[s.o]\np = 1\n[[s]]\nn = 2\n\n# T.\n[t]\nx = 1\n[t.u]\ny = 1\n[v]\n",
            r#"{ path = ["s"], value = [{ n = 3, o = { p = 2 } }] }
               { path = ["t"], value = { x = 2 } }"#,
            "[[s]]\nn = 3\n\n[s.o]\np = 2\n\n# T.\n[t]\nx = 2\n[v]\n",
        ),
        // A list that no longer holds tables becomes an entry of the table above.
        (
            "[t]\nx = 1\n\n[[t.s]]\nn = 1\n",
            r#"{ path = ["t", "s"], value = [] }"#,
            "[t]\nx = 1\n\ns = []\n",
        ),
    ] {
        assert_eq!(edited(Toml, before, lines), after);
    }
}

#[test]
fn yaml_values_change_between_block_and_flow_only_where_they_must() {
    for (before, lines, after) in [
        // Lists beside their key, and an empty value.
        (
            "a:\n- x\nb: # none\nc:\n  # why\n  - y # last\nd: 1\n",
            r#"{ path = ["a"], value = ["z", { k = [[1], {}] }] }
               { path = ["b"], value = { m = 1 } }
               { path = ["c"], value = [] }"#,
            "a:\n- z\n- k:\n  - - 1\n  - {}\nb: # none\n  m: 1\nc: []\n  # why\nd: 1\n",
        ),
        // Block scalars, whose trailing lines may be their own.
        (
            "a: |+\n  x\n\nb:\n  c: >-\n    y\n    z\n\n",
            r#"{ path = ["b", "d"], value = "1" }
               { path = ["e"], value = "two\nlines" }"#,
            "a: |+\n  x\n\nb:\n  c: >-\n    y\n    z\n  d: \"1\"\ne: \"two\\nlines\"\n\n",
        ),
        (
            "a: |+\n  x\n\n",
            r#"{ path = ["b"], value = 1 }"#,
            "a: |+\n  x\n\nb: 1\n",
        ),
        // Flow collections stay so, and a scalar opens into a block.
        (
            "a: {b: [1], c: } # c\nd: 'x' # d\n",
            r#"{ path = ["a", "b"], value = [2, "a, b"] }
               { path = ["a", "c"], value = "x: y" }
               { path = ["a", "e"], value = { f = 1 } }
               { path = ["d"], value = [1] }"#,
            "a: {b: [2, \"a, b\"], c: \"x: y\", e: {f: 1} } # c\nd: # d\n  - 1\n",
        ),
        // Files with nothing in them yet.
        (
            "---\n# Nothing.\n",
            r#"{ path = ["a", "b"], value = 1 }"#,
            "---\n# Nothing.\na:\n  b: 1\n",
        ),
    ] {
        assert_eq!(edited(Yaml, before, lines), after);
    }
}

#[test]
fn a_yaml_flow_list_that_wraps_after_its_first_item_goes_on_one_line() {
    assert_eq!(
        edited(
            Yaml,
            "v: {list: [one,\n    two]}\n",
            r#"{ path = ["v", "list"], value = ["new", "other"] }"#
        ),
        "v: {list: [new, other]}\n"
    );
}

#[test]
fn replacing_a_yaml_value_that_ends_in_a_kept_block_scalar_leaves_a_line_ending() {
    for newline in ["\n", "\r\n"] {
        for (before, value, after) in [
            (
                "v:\n  old: |+\n    hello\nother: 2\n",
                "1",
                "v: 1\nother: 2\n",
            ),
            (
                "v:\n  - |+\n    hello\n\nother: 2\n",
                "[1]",
                "v:\n  - 1\nother: 2\n",
            ),
            ("v:\n  old: |+\n    hello\n", "1", "v: 1\n"),
        ] {
            let lines = format!("{{ path = [\"v\"], value = {value} }}");
            let written = |text: &str| text.replace('\n', newline);
            assert_eq!(edited(Yaml, &written(before), &lines), written(after));
        }
    }
}

#[test]
fn a_yaml_string_reads_back_as_one_under_every_version() {
    for text in [
        "yes",
        "No",
        "on",
        "y",
        "null",
        "~",
        "",
        "010",
        "1e3",
        "1_000",
        "0o7",
        "0b1",
        "1:30",
        ".inf",
        "2026-01-01",
        "0x1F",
        "-1",
        "1.5",
        "true",
        "<<",
        "=",
        " a",
        "a ",
        "a: b",
        "a #b",
        "- a",
        "[a",
        "\u{85}\u{2028}\u{7}\u{feff}",
        "é",
        "a\tb",
    ] {
        let assignment = vec![DataValue::String(text.to_owned())];
        let path = ["k".to_owned()];
        let changes = [Change {
            path: &path,
            value: DataValue::List(assignment),
        }];
        let written = Document::vacant(Yaml).with(&changes).expect(text);
        assert!(written.starts_with("k:\n  - \""), "{written}");
    }
    // Left plain, because no version reads them as anything else.
    for text in ["model-a", "a b", "v1.2/x", "Yesterday", "e3"] {
        let path = ["k".to_owned()];
        let changes = [Change {
            path: &path,
            value: DataValue::String(text.to_owned()),
        }];
        let written = Document::vacant(Yaml).with(&changes).expect(text);
        assert_eq!(written, format!("k: {text}\n"));
    }
}

#[test]
fn a_spelling_yaml_versions_disagree_on_matches_nothing_and_is_replaced() {
    for (written, value) in [
        ("yes", "true"),
        ("yes", "\"yes\""),
        ("010", "10"),
        ("010", "8"),
        ("1e3", "1000.0"),
        ("1_000", "1000"),
        ("0o10", "8"),
        ("2026-01-01", "\"2026-01-01\""),
    ] {
        let text = format!("k: {written}\n");
        let lines = format!("{{ path = [\"k\"], value = {value} }}");
        assert_ne!(edited(Yaml, &text, &lines), text);
    }
    let document =
        Document::parse(Yaml, b"v: 1.2.3\nt: 12:30pm\nd: -_-\nw: e3\n").expect("strings");
    for (key, value) in [("v", "1.2.3"), ("t", "12:30pm"), ("d", "-_-"), ("w", "e3")] {
        assert!(document.holds(&[key.to_owned()], &DataValue::String(value.to_owned())));
    }
}

#[test]
fn text_that_is_not_strictly_its_format_is_refused_at_its_position() {
    let lines = r#"{ path = ["a"], value = 1 }"#;
    for (format, text, expected) in [
        (
            Json,
            "{\"a\": 1,\n \"b\": x}",
            "not valid JSON at line 2, column 7",
        ),
        (Json, "{'a': 1}", "not valid JSON"),
        (Json, "{a: 1}", "not valid JSON"),
        (Json, "{\"a\": 0x1}", "not valid JSON"),
        (Json, "{\"a\": +1}", "not valid JSON"),
        (Json, "{\"a\": .5}", "not valid JSON"),
        (Json, "{\"a\": NaN}", "not valid JSON"),
        (Json, "{\"a\": \"\\x41\"}", "not valid JSON"),
        (Json, "{\"a\": \"\\ud800\"}", "not valid JSON"),
        (
            Json,
            "{\"a\": \"\t\"}",
            "not valid JSON at line 1, column 8",
        ),
        (
            Json,
            "{\"a\":\u{a0}1}",
            "not valid JSON at line 1, column 6",
        ),
        (Json, "{\"a\": 1 \"b\": 2}", "not valid JSON"),
        (Json, "{\"a\": 1} {}", "not valid JSON"),
        (
            Json,
            "{\n// c\n}",
            "at line 2, column 1; for a file with comments",
        ),
        (Json, "{\"a\": [1,]}", "set `format = \"jsonc\"`"),
        (Jsonc, "{'a': 1}", "not valid JSONC"),
        (Jsonc, "{\"a\": 1 \"b\": 2}", "not valid JSONC"),
        (Jsonc, "{\"a\": 1,,}", "not valid JSONC"),
        (Jsonc, "{\"a\": 0x1}", "not valid JSONC"),
        (Jsonc, "// only a comment\n", "not valid JSONC"),
        (Json, "[]", "not hold an object"),
        (Toml, "a = 1\na = 2\n", "not valid TOML at line 2, column 1"),
        (Toml, "a = \n", "not valid TOML at line 1"),
        (Yaml, "a: b: c\n", "not valid YAML at line 1"),
        (Yaml, "a:\n\t- 1\n", "not valid YAML at line 2"),
        (Yaml, "a: [1\n", "not valid YAML"),
        (Yaml, "a: 1\n b: 2\n", "not valid YAML at line 2"),
        (Yaml, "a: {b: | }\n", "not valid YAML"),
        (Yaml, "a: \u{7}\n", "not valid YAML at line 1, column 4"),
        (Yaml, "a: 1\n...\nb\n", "a second document at line 3"),
        (Yaml, "- a\n", "not hold an object"),
        (Yaml, "a: &x 1\n", "an anchor at line 1"),
        (Yaml, "b: 1\na: *x\n", "not valid YAML at line 2"),
        (Yaml, "b: &x 1\na: *x\n", "an anchor at line 1"),
        (Yaml, "b: !!str 1\n", "a tag at line 1"),
        (Yaml, "b: !custom {c: 1}\n", "a tag at line 1"),
        (Yaml, "b:\n  <<: {c: 1}\n", "a merge key at line 2"),
        (Yaml, "b: 1\n---\nc: 1\n", "a second document at line 2"),
        (Yaml, "%YAML 1.1\n---\nb: 1\n", "a directive at line 1"),
        (Yaml, "? b\n: 1\n", "a key marked with `?` at line 1"),
        (Yaml, "[b]: 1\n", "a key that is not a scalar at line 1"),
    ] {
        let error = refused(format, text, lines);
        assert!(error.contains(expected), "{text:?}: {error}");
    }
    for (format, text) in [(Json, vec!["["; 200].concat()), (Yaml, "- ".repeat(200))] {
        let error = refused(format, &text, lines);
        assert!(error.contains("not valid") || error.contains("nested too deeply"));
    }
    let error = Document::parse(Toml, b"a = '\xff'")
        .err()
        .expect("an error");
    assert!(shown(&error).contains("from byte offset 5"), "{error:?}");
}

#[test]
fn a_path_that_is_ambiguous_or_blocked_is_refused() {
    for (format, text) in [
        (
            Json,
            "{\"o\": {\"a\": 1}, \"n\": null, \"l\": [{}], \"o\": {}}",
        ),
        (Yaml, "o: {a: 1}\nn:\nl:\n  - {}\n\"o\": {}\n"),
    ] {
        for (path, expected) in [
            (r#"["o"]"#, "writes the key `[\"o\"]` more than once"),
            (r#"["o", "a"]"#, "writes the key `[\"o\"]` more than once"),
            (r#"["n", "a"]"#, "leads through `[\"n\"]`, which is not"),
            (r#"["l", "0"]"#, "leads through `[\"l\"]`, which is not"),
            (r#"["l", "0", "a"]"#, "leads through `[\"l\"]`, which is"),
        ] {
            let error = refused(format, text, &format!("{{ path = {path}, value = 1 }}"));
            assert!(error.contains(expected), "{error}");
        }
        // Elsewhere in the file a repeated key is only kept.
        let other = edited(format, text, r#"{ path = ["x"], value = 1 }"#);
        assert_eq!(other.matches('o').count(), 2);
    }
    let error = refused(Yaml, "on: 1\n", r#"{ path = ["on"], value = 1 }"#);
    assert!(
        error.contains("which YAML does not read as a string"),
        "{error}"
    );
}

#[test]
fn an_edit_that_cannot_be_made_in_one_place_is_refused() {
    for (format, text, path, expected) in [
        (Toml, "a.b = 1\n", r#"["a"]"#, "dotted keys write the table"),
        (
            Toml,
            "x = { a.b = 1 }\n",
            r#"["x", "a", "c"]"#,
            "dotted keys inside an inline table",
        ),
        (
            Toml,
            "[a]\nb = 1\n[x]\n[a.c]\n",
            r#"["a"]"#,
            "with others between them",
        ),
        (
            Toml,
            "[x]\n[[a.b]]\n",
            r#"["a", "b"]"#,
            "move to another table",
        ),
        (Yaml, "{a}\n", r#"["a"]"#, "written without a value"),
        (Yaml, "---\n...\n", r#"["a"]"#, "has an end marker"),
        // Adding a line would give the block scalar the line break it ends without.
        (
            Yaml,
            "b: |\n  x",
            r#"["a"]"#,
            "more than the assigned values",
        ),
    ] {
        let error = refused(format, text, &format!("{{ path = {path}, value = 1 }}"));
        assert!(error.contains(expected), "{text:?}: {error}");
    }
}
