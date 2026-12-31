mod generated;

use super::*;
use crate::document::{Content, List, Table, Value};
use crate::manifest::tests::content;

#[track_caller]
fn read(text: &str) -> Document {
    Document::from_manifest(text).unwrap_or_else(|error| {
        panic!(
            "{} at {:?}\n{text}",
            error.message,
            &text[error.span.clone()]
        )
    })
}

#[track_caller]
fn write(document: &Document, width: usize) -> String {
    match document.write(width) {
        Ok(text) => text,
        Err(error) => panic!("{error:?}"),
    }
}

/// Check that the manifest `text`, valid or not, keeps what it says and all its comments when it is
/// written at `width`, and is written the same again. Return what is written.
#[track_caller]
fn rewritten(text: &str, width: usize) -> String {
    let document = read(text);
    let written = write(&document, width);
    let shown = || format!("{text}\n--- is written as\n{written}");
    let again = read(&written);
    assert!(again.says_the_same_as(&document), "{}", shown());
    assert_eq!(again.comments(), document.comments(), "{}", shown());
    assert_eq!(write(&again, width), written, "{}", shown());
    written
}

/// The path spelled `a.b.0.c`, where a number is an index.
fn path(written: &str) -> FieldPath {
    let steps = written.split('.');
    steps.fold(FieldPath::default(), |path, step| match step.parse() {
        Ok(index) => path.index(index),
        Err(_) => path.key(step),
    })
}

/// The lines that an `edit-config` block with `lines` is written as.
#[track_caller]
fn edited(lines: &[&str]) -> Vec<String> {
    let block: String = lines.iter().map(|line| format!("  {line}\n")).collect();
    let text = format!("[actions]\nedit-config ~/a.json {{\n{block}}}\n");
    let written = rewritten(&text, 1000);
    let lines = written.strip_prefix("[actions]\nedit-config ~/a.json {\n");
    let lines = lines.and_then(|lines| lines.strip_suffix("}\n"));
    let lines = lines.expect("one action").lines();
    lines.map(|line| line.trim_start().to_owned()).collect()
}

/// A manifest as someone would write it, with every section.
const EVERY_SECTION: &str = r##"[remotes]
mise:      file    release=jdx/mise executable=true
fzf:       archive release.repo=junegunn/fzf release.tag=v0.65.2 executable=fzf
corporate: git     https://git.example.com/it/dotfiles.git ref=main when=work allow-commands=true

[actions]
# Short attributes stay on the line
mise:         symlink    @mise                  ~/.local/bin/mise
agent-models: template   agent/models.conf.tmpl ~/.config/agent/models.conf trigger=always mode=0600
-             create-dir ~/.cache/my-tools when="facts.os == 'linux'"

# Longer ones move to indented lines
theme: fetch-file https://downloads.example.com/editor/theme.toml ~/.config/my-editor/theme.toml
  trigger.every=24h
  sha256=22081ff92af408f11079f76879decb09a8120755b6564e09d52bf31c4bb05231

corp: include-remote corporate vars.profile=work data.packages=["git", "curl"] pass-data=[models]

[vars]
work:   false
is_mac: ${facts.os == 'macos'}
email:  command=[git, config, user.email] cache=1d

# One case per line; the first that matches wins
editor: {
  code when="facts.os == 'macos'"
  vim
}

[forges]
corp: https://ghe.example.com https://ghe.example.com/api/v3 credentials=git

[default-disabled]
action corp.zshrc
action gui-app unless="facts.os == 'macos'"
group  gui

[data]
# Plain TOML
models = ["model-a", "model-b"]

[data.ports]
web = 8080
"##;

#[test]
fn every_section_is_written_as_someone_would() {
    assert_eq!(rewritten(EVERY_SECTION, 120), EVERY_SECTION);
    for width in [1, 40, 80, 1000] {
        rewritten(EVERY_SECTION, width);
    }
}

#[test]
fn columns_line_up_within_a_block() {
    // A value of more than 40 characters is not aligned past, and a record of one value is not
    // aligned at all.
    let text = "\
[actions]
a:  symlink     files/a ~/a
bc: symlink-dir b       ~/b group=x
-   run         'make all' cwd=~/src
d:  fetch-file  https://downloads.example.com/a/long/address ~/d

symlink e  ~/e
copy    ff ~/f
";
    let expected = text.replace("'make all'", "\"make all\"");
    assert_eq!(rewritten(text, 120), expected);
}

#[test]
fn a_record_and_a_list_that_do_not_fit_are_wrapped() {
    let text = "[actions]\ntools: run [make, install, 'PREFIX=/usr/local'] cwd=~/src trigger=once\n\
                theme: fetch-file https://e.example/theme.toml ~/.config/theme.toml mode=0600\n";
    assert_eq!(
        rewritten(text, 60),
        "[actions]
tools: run        [make, install, PREFIX=/usr/local]
  cwd=~/src
  trigger=once
theme: fetch-file https://e.example/theme.toml
  ~/.config/theme.toml
  mode=0600
"
    );
    assert_eq!(
        rewritten(text, 40),
        "[actions]
tools: run        [
  make,
  install,
  PREFIX=/usr/local,
]
  cwd=~/src
  trigger=once
theme: fetch-file https://e.example/theme.toml
  ~/.config/theme.toml
  mode=0600
"
    );
}

#[test]
fn what_cannot_be_split_is_wider_than_the_width() {
    let comment = format!("# {}", "a long comment ".repeat(10).trim_end());
    let word = "x".repeat(130);
    let text = format!("[actions]\n{comment}\n- run {word} group={word} # beside\n");
    for width in [30, 120] {
        let written = rewritten(&text, width);
        assert!(written.contains(&format!("{comment}\n")), "{written}");
        assert_eq!(written.matches(&word).count(), 2, "{written}");
    }
}

#[test]
fn a_literal_keeps_what_it_means_under_other_quotes() {
    for (text, expected) in [
        ("'echo ${HOME}'", "'echo ${HOME}'"),
        ("\"echo $${HOME}\"", "'echo ${HOME}'"),
        ("\"echo ${x}\"", "\"echo ${x}\""),
        ("\"echo $${HOME} ${x}\"", "\"echo $${HOME} ${x}\""),
        ("\"it's $${HOME}\"", "\"it's $${HOME}\""),
        ("'$${HOME}'", "'$${HOME}'"),
        ("'command -v op >/dev/null'", "\"command -v op >/dev/null\""),
        (
            "[sh, -c, 'echo ${HOME} \"$1\"', \"it's\", '']",
            "[sh, -c, 'echo ${HOME} \"$1\"', \"it's\", \"\"]",
        ),
        (
            "[echo, \"#x\", ${x}, 'a,b']",
            "[echo, \"#x\", ${x}, \"a,b\"]",
        ),
    ] {
        let written = rewritten(&format!("[actions]\nrun {text}\n"), 120);
        assert_eq!(written, format!("[actions]\nrun {expected}\n"));
    }
}

#[test]
fn a_static_variable_that_looks_like_a_dynamic_one_stays_static() {
    let text = "[vars]\na: \"command=whoami\"\nb: command=whoami\nc: \"{\"\nd: '${x}'\n";
    assert_eq!(rewritten(text, 120), text);
}

#[test]
fn an_assignment_keeps_whether_it_is_an_expression_a_template_or_text() {
    let lines = [
        r#"a = "${data.port}""#,
        "b = ${data.port}",
        "c = '${data.port}'",
        r#"d = "${data.port} $${x}""#,
        "e = '${x}'",
        "f = '$${x}'",
        r#"g = "it's $${x}""#,
        r#"h = { a = ['${x}', { b = "it's $$${y}" }], c = 1.0 }"#,
        r#"i = "8080""#,
        "j = 8080",
        "k = ${'//}'}",
        "l = ${1 // a note}",
    ];
    assert_eq!(edited(&lines), lines);
    assert_eq!(edited(&["a = \"$${x}\""]), ["a = '${x}'"]);
    assert_eq!(edited(&["a = '8080'"]), ["a = \"8080\""]);
    assert_eq!(edited(&["a.\"b\".'c d' = 0x10"]), ["a.b.\"c d\" = 16"]);
}

#[test]
fn repeated_and_overlapping_assignments_keep_their_order() {
    let lines = ["a.b = 1", "a = {}", "a.b = 1", "A = []", "a.b = 2"];
    assert_eq!(edited(&lines), lines);
}

#[test]
fn keys_are_the_same_whatever_characters_they_have() {
    let keys = [
        "a\u{a0}b", "\0", "", "a.b", "it's", "\"", "\\", "é", "a b", "x-1_y", "\u{202e}",
    ];
    let quoted: Vec<String> = keys.iter().map(|key| quote::double(key)).collect();
    let text = format!(
        "[actions]\nedit-config ~/a.json {{\n  {} = 1\n}}\n",
        quoted.join(".")
    );
    let written = rewritten(&text, 120);
    assert!(
        written.contains(
            r#"  "a\u00A0b"."\u0000".""."a.b"."it's".'"'.'\'."é"."a b".x-1_y."\u202E" = 1"#
        ),
        "{written}"
    );
}

#[test]
fn data_keeps_its_text_but_for_its_line_ends_and_margin() {
    for (text, expected) in [
        (
            "# ports\n[data.ports] # web\nweb = 0x50\n\n  [[ data . \"a b\" ]]  \n  x = 0o755 # y  \n\n\n",
            "# ports\n[data.ports] # web\nweb = 0x50\n\n[[ data . \"a b\" ]]\n  x = 0o755 # y\n",
        ),
        (
            "[data]\r\na  =  [1, # one\r\n]\r\n",
            "[data]\na  =  [1, # one\n]\n",
        ),
        (
            "[vars]\na: b\n[data.x]\ny = \"${x} $${y}\"\n",
            "[vars]\na: b\n\n[data.x]\ny = \"${x} $${y}\"\n",
        ),
    ] {
        assert_eq!(rewritten(text, 1), expected);
    }
}

#[test]
fn data_keeps_its_types_and_its_placeholders() {
    let values = [
        ("a", "\"${x}\"", "\"${x}\""),
        ("b", "'$${x}'", "\"$${x}\""),
        ("c", "\"it's $${x} ${y}\"", "\"it's $${x} ${y}\""),
        (
            "d",
            "[\"${x}\", { e = '${z}' }]",
            "[\"${x}\", { e = \"${z}\" }]",
        ),
        ("f", "0o755", "493"),
        ("g", "\"755\"", "\"755\""),
        ("h", "1.0", "1.0"),
        ("i", "1979-05-27", "1979-05-27"),
        ("j", "-inf", "-inf"),
        ("k", "true", "true"),
    ];
    let mut text = "[data]\n".to_owned();
    let mut action = "\n[actions]\ninclude-remote core".to_owned();
    let mut expected = action.clone();
    for (key, value, written) in values {
        text += &format!("{key} = {value}\n");
        action += &format!(" data.{key}={value}");
        expected += &format!(" data.{key}={written}");
    }
    let written = rewritten(&format!("{text}{action}\n"), 1000);
    assert_eq!(written, format!("{text}{expected}\n"));

    let document = read(&written);
    for (key, ..) in values {
        let [data, passed] = ["data", "actions.0.data"].map(|at| {
            let value = document.get(&path(at).key(key)).expect(key);
            content(value)
        });
        assert_eq!(data, passed, "{key}");
    }
}

#[test]
fn spellings_that_mean_the_same_become_one() {
    let text = "[actions] \n\n\na:   symlink   '@core/x'\n    ~/a\n    group='g'\n\
                -  copy @core \"~/b\"\n- run [\n make\n]\n\n\n\n\
                [default-disabled]\naction 'a'   when=\"x\"\naction b\ngroup gui";
    assert_eq!(
        rewritten(text, 120),
        "[actions]
a: symlink @core/x ~/a group=g
-  copy    @core   ~/b
-  run     [make]

[default-disabled]
action a when=x
action b
group  gui
"
    );
}

#[test]
fn sections_records_and_attributes_keep_their_order() {
    let text = "\
[data]
z = 1
a = 2

[actions]
run b when=x group=g cwd=~/ allow-failure=true
run a group=g when=x
run b

[default-disabled]
group  z
action b
group  a

[vars]
z: 1
a: 2
";
    assert_eq!(rewritten(text, 120), text);
}

#[test]
fn every_comment_is_kept_as_often_as_it_is_written() {
    let text = "\
# same
[remotes] # same
# same
core: git x # core
  # same
  ref=main # same
  # after the ref

[actions]
symlink a # beside
  # the dest
  ~/a # dest
  # the group
  group=g # group

[data] # data
# same
a = [ # open
  1, # same
  # end
]
# same
";
    let same = |document: &Document| {
        let comments = document.comments();
        let same = comments.iter().filter(|comment| *comment == "# same");
        same.count()
    };
    let document = read(text);
    assert_eq!(same(&document), 8);
    assert_eq!(document.comments().len(), text.matches('#').count());
    let written = rewritten(text, 120);
    assert_eq!(written.matches("# same").count(), 8, "{written}");
    // What is about a value without a key goes above the record, and an attribute keeps its own.
    let action = "\n# the dest\n# dest\nsymlink a ~/a # beside\n  # the group\n  group=g # group\n";
    assert!(written.contains(action), "{written}");
}

#[test]
fn documents_that_say_or_note_something_else_are_told_apart() {
    let one = "[actions]\n# a\nrun a group=g # b\n";
    for (other, is_same, has_same_comments) in [
        ("[actions] # b\n- run 'a'\n  # a\n  group=g\n", true, true),
        ("[actions]\nrun a group=g\n", true, false),
        ("[actions]\n# a\n# a\nrun a group=g # b\n", true, false),
        ("[actions]\n# a\nrun [a] group=g # b\n", false, true),
        ("[actions]\n# a\nrun a group=h # b\n", false, true),
        ("[actions]\n# a\nrun a # b\n", false, true),
        ("[actions]\n# a\nx: run a group=g # b\n", false, true),
        ("# a\n# b\n[data]\nx = 1\n", false, true),
    ] {
        let [one, two] = [one, other].map(read);
        assert_eq!(one.says_the_same_as(&two), is_same, "{other}");
        assert_eq!(two.says_the_same_as(&one), is_same, "{other}");
        assert_eq!(
            one.comments() == two.comments(),
            has_same_comments,
            "{other}"
        );
    }
    // Order counts at every depth, and so does the type of a value.
    for (one, other, is_same) in [
        (
            "[actions]\nrun a\nrun b\n",
            "[actions]\nrun b\nrun a\n",
            false,
        ),
        (
            "[vars]\na: 1\n[data]\na = 1\n",
            "[data]\na = 1\n[vars]\na: 1\n",
            false,
        ),
        ("[data]\na = 1\nb = 2\n", "[data]\nb = 2\na = 1\n", false),
        ("[data]\na = 1\n", "[data]\na = 1.0\n", false),
        ("[data]\na = 1\n", "[data]\na = 0x1\n", true),
        ("[data]\na = 1\n", "[data]\na = \"1\"\n", false),
        ("[data]\na = nan\n", "[data]\na = -nan\n", true),
        ("[data]\na = 0.0\n", "[data]\na = -0.0\n", false),
        ("[data.a]\nb = 1\n", "[data]\na = { b = 1 }\n", true),
    ] {
        let is_found = read(one).says_the_same_as(&read(other));
        assert_eq!(is_found, is_same, "{one}{other}");
    }
}

/// Batfiles refuses each of these, but a manifest that is being worked on has to stay as it is.
#[test]
fn a_manifest_that_is_not_valid_is_written() {
    for text in [
        "[actions]\na: symlink a ~/a colour=red\na: run     x trigger.nope=[1, 2]\n",
        "[actions]\nedit-config ~/a.json {\n  a.b = 1\n  a = nan\n  a.b = ${nope.x}\n}\n",
        "[actions]\nedit-config ~/a.json {\n}\n",
        "[remotes]\na: file\nb: file release.tag=x\n",
        "[vars]\na: {\n}\nb: command=a cache=never\n",
    ] {
        for width in [1, 120] {
            assert_eq!(rewritten(text, width).is_empty(), text.is_empty());
        }
        assert_eq!(rewritten(text, 120), text);
    }
}

/// Lists nested `depth` deep around a number.
fn lists(depth: usize) -> String {
    format!("{}1{}", "[".repeat(depth), "]".repeat(depth))
}

#[test]
fn an_assignment_can_nest_as_deep_as_it_is_read() {
    let line = format!("a = {}", lists(80));
    assert_eq!(edited(&[&line]), [line.as_str()]);
    // A dotted key within a table can have more depth than its own braces would leave.
    let line = format!("a = {{ x.y.z = {} }}", lists(79));
    assert_eq!(edited(&[&line]), [line.as_str()]);
}

#[test]
fn data_that_nests_too_deep_beside_another_key_has_an_attribute_for_each() {
    for depth in [78, 79, 80] {
        let deep = lists(depth);
        for data in [
            format!("data.x.a={deep} data.x.b=1"),
            format!("data.x.y.a={deep} data.x.y.b=1 data.x.c=2"),
        ] {
            let text = format!("[actions]\ninclude-remote core {data}\n");
            let written = rewritten(&text, 120);
            assert_eq!(written.contains("data.x="), depth < 80, "{written}");
        }
    }
    let text = format!(
        "[actions]\ninclude-remote core data.x.a={} data.x.b=1\n",
        lists(81)
    );
    assert!(Document::from_manifest(&text).is_err());
}

#[test]
fn columns_are_as_wide_as_they_show() {
    // Each of the first two characters takes two columns, and an accent that is put on takes none.
    let text = "[actions]
symlink \u{6587}\u{6863} ~/a
symlink code ~/b
symlink e\u{301}    ~/c
";
    assert_eq!(rewritten(text, 120), text);
    let text = "[actions]\nrun [\u{6587}\u{6863}, e\u{301}] cwd=a\n";
    assert_eq!(rewritten(text, 19), text);
    assert_ne!(rewritten(text, 18), text);
}

#[test]
fn a_table_that_does_not_fit_has_a_line_for_each_field() {
    let text = r#"[actions]
edit-config ~/a.json {
  a = {
    first = true,
    second = [1, 2],
    third = { a = 1 },
    fourth = false,
  }
  b = { c = 1, d = 2 }
}
"#;
    assert_eq!(rewritten(text, 50), text);
    let wide = rewritten(text, 120);
    assert!(
        wide.contains(
            "  a = { first = true, second = [1, 2], third = { a = 1 }, fourth = false }\n"
        ),
        "{wide}"
    );
    assert_eq!(rewritten(&wide, 50), text);
    // A comment in it breaks the lines alike.
    let noted = text.replace("  second", "  # note\n    second");
    assert_eq!(rewritten(&noted, 120), noted);
}

#[test]
fn a_comment_after_the_last_field_of_a_table_is_kept() {
    for (lines, expected) in [
        (
            ["a = {", "b = 1,", "# keep", "}"].as_slice(),
            ["# keep", "a = { b = 1 }"].as_slice(),
        ),
        (
            &["a = { # one", "b = 1, # two", "# keep", "} # three"],
            &["# one", "# keep", "# two", "a = { b = 1 } # three"],
        ),
        (&["a = {", "# keep", "}"], &["# keep", "a = {}"]),
        (
            &["a = {", "b = 1,", "c = 2,", "# keep", "}"],
            &["a = {", "b = 1,", "# keep", "c = 2,", "}"],
        ),
    ] {
        assert_eq!(edited(lines), expected);
    }
}

/// Every comment on a table and in it has one place once a dotted key takes the table's.
#[test]
fn a_table_that_becomes_dotted_words_gives_them_its_comments() {
    for (text, wide) in [
        (
            "[vars]\nv:\n  command.x=a # keep\n  command.y=b\n",
            "[vars]\n# keep\nv: command.x=a command.y=b\n",
        ),
        (
            "[vars]\n# one\nv: # two\n  # three\n  command.x=a # four\n  # five\n  command.y=b # six\n  # seven\n",
            "[vars]\n# one\n# three\n# four\nv: command.x=a # two\n  # five\n  command.y=b # six\n  # seven\n",
        ),
        (
            "[vars]\nv: {\n  # one\n  command.x=a # two\n    command.y=b # three\n}\n",
            "[vars]\nv: {\n  # one\n  command.x=a # two\n    command.y=b # three\n}\n",
        ),
    ] {
        assert_eq!(rewritten(text, 120), wide);
        for width in [1, 20] {
            rewritten(text, width);
        }
    }
}

#[test]
fn a_key_has_as_many_parts_as_are_read() {
    for parts in [78, 79, 80] {
        let key = vec!["k"; parts].join(".");
        let text = format!("[actions]\ncopy x y {key}=val\n");
        assert_eq!(rewritten(&text, 1000), text);
        rewritten(&text, 120);
    }
    let key = vec!["k"; 81].join(".");
    assert!(Document::from_manifest(&format!("[actions]\ncopy x y {key}=val\n")).is_err());
}

#[test]
fn an_edited_document_keeps_its_comments_and_everything_else() {
    let text = "[vars]\nwork: false # mine\n\n[actions]\n# tools\n\
                tools: run [a, b] # first\n  # when\n  when=work\n";
    let mut document = read(text);
    document
        .get_mut(&path("actions.0.command.1"))
        .expect("an argument")
        .content = Content::String("c d".to_owned());
    assert_eq!(
        write(&document, 120),
        text.replace("[a, b]", "[a, \"c d\"]")
    );
}

/// An edit can leave what no manifest says, and the error is at the field that has it.
#[test]
fn what_no_manifest_can_say_is_an_error() {
    let text = "[actions]
run a env.A=b
edit-config ~/a.json {
  a = 1
  b = ${x}
}

[remotes]
core: git x

[vars]
v: {
  command=x command-timeout=1m
}
w: x
";
    let string = |text: &str| Content::String(text.to_owned());
    let list = || Content::List(List::default());
    let table = || Content::Table(Table::default());
    for (at, content, error_at, message) in [
        ("actions.0.type", string("rnu"), None, "not one of them"),
        (
            "actions.0.type",
            Content::Integer(1),
            None,
            "not one of them",
        ),
        (
            "actions.0.command",
            string("echo ${broken"),
            None,
            "unclosed interpolation, expected '}'",
        ),
        ("actions.0.command", table(), None, "a table"),
        (
            "actions.0.env.A",
            string("${1 +}"),
            None,
            "expected an expression",
        ),
        ("actions.0.env.A", Content::Integer(1), None, "a number"),
        ("actions.0", list(), None, "a list"),
        ("actions", table(), None, "a table"),
        ("actions.1.dest", list(), Some(""), ""),
        ("actions.1.values", table(), None, "a table"),
        ("actions.1.values.0", table(), None, "an assignment has"),
        (
            "actions.1.values.0.path",
            list(),
            Some("actions.1.values.0"),
            "an assignment has",
        ),
        ("actions.1.values.0.value", string("\0"), Some(""), ""),
        (
            "actions.1.values.1.expression",
            string("1 // } x"),
            None,
            "",
        ),
        ("actions.1.values.1.expression", string("a\u{1b}"), None, ""),
        ("remotes", list(), None, "a list"),
        ("remotes.core.type", string("gti"), None, "not one of them"),
        ("vars.v.cases.0", table(), None, "cannot have these fields"),
        ("vars.w", table(), None, "cannot have these fields"),
        ("vars.w.value", Content::Boolean(true), None, "`true`"),
    ] {
        let mut document = read(text);
        document.get_mut(&path(at)).expect(at).content = content;
        let error_at = error_at.unwrap_or(at);
        match document.write(120) {
            Ok(written) => {
                assert!(error_at.is_empty(), "{at}\n{written}");
                assert!(read(&written).says_the_same_as(&document), "{at}");
            }
            Err(error) => {
                assert_eq!(error.path, path(error_at), "{error:?}");
                assert!(error.message.contains(message), "{error:?}");
                // The advice on quotes is for who wrote the text.
                assert!(!error.message.contains("single quotes"), "{error:?}");
            }
        }
    }
    let mut document = read(text);
    let mut unknown = document.sections.entries[0].clone();
    unknown.key = "nope".to_owned();
    document.sections.entries.push(unknown);
    let error = document.write(120).expect_err("an unknown section");
    assert_eq!(error.path, path("nope"));

    // `[data]` under a name that is another section's, or no section's.
    for name in ["vars", "nope"] {
        let mut document = read("[data]\na = 1\n");
        document.sections.entries[0].key = name.to_owned();
        let error = document.write(120).expect_err("data by another name");
        assert_eq!(error.path, path(name));
    }

    // A clone list's one section is not a manifest's.
    let entries = Document::from_clone_list("https://example.org/x.git\n", |_| true);
    let error = entries.expect("a clone list").write(120);
    assert_eq!(error.expect_err("a clone list").path, path("entries"));

    // Only an action has an `id` for a label.
    let mut document = read("[vars]\nv: {\n  abc when=x\n}\n");
    let Some(Value {
        content: Content::Table(case),
        ..
    }) = document.get_mut(&path("vars.v.cases.0"))
    else {
        panic!("a case");
    };
    let when = case.entries.iter_mut().find(|entry| entry.key == "when");
    when.expect("a condition").key = "id".to_owned();
    let error = document.write(120).expect_err("a case with an ID");
    assert_eq!(error.path, path("vars.v.cases.0.id"));

    // Two sources, of which an assignment has one.
    let mut document = read(text);
    let assignment = document.get_mut(&path("actions.1.values.0"));
    let Some(Value {
        content: Content::Table(assignment),
        ..
    }) = assignment
    else {
        panic!("an assignment");
    };
    let mut second = assignment.entries[1].clone();
    second.key = "template".to_owned();
    assignment.entries.push(second);
    let error = document.write(120).expect_err("two sources");
    assert_eq!(error.path, path("actions.1.values.0"));
}
