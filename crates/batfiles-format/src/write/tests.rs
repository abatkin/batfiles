mod generated;

use super::*;
use crate::document::Content;

const FORMATS: [Format; 2] = [Format::Native, Format::Toml];

fn read(text: &str, format: Format) -> Document {
    let document = match format {
        Format::Native => Document::from_native(text),
        Format::Toml => Document::from_toml(text),
    };
    document.unwrap_or_else(|error| {
        panic!(
            "{} at {:?}\n{text}",
            error.message,
            &text[error.span.clone()]
        )
    })
}

fn write(document: &Document, format: Format, width: usize) -> String {
    match document.write(format, width) {
        Ok(text) => text,
        Err(error) => panic!("{error:?}"),
    }
}

/// `document` written in each format and read again.
fn written_both(document: &Document, width: usize) -> [Document; 2] {
    FORMATS.map(|format| read(&write(document, format, width), format))
}

/// Check that `text` in `format` is what `document` says with all its comments, and is written the
/// same again. Return what it is read as.
#[track_caller]
fn assert_says(
    text: &str,
    format: Format,
    document: &Document,
    width: usize,
    what: &str,
) -> Document {
    let read = read(text, format);
    let shown = || format!("{what}\n--- as {format:?}\n{text}");
    assert!(read.says_the_same_as(document), "{}", shown());
    assert_eq!(read.comments(), document.comments(), "{}", shown());
    assert_eq!(write(&read, format, width), text, "{}", shown());
    read
}

/// Check that `document` keeps what it says in both formats, and through each in the other.
#[track_caller]
fn assert_round_trips(document: &Document, width: usize, what: &str) {
    for first in FORMATS {
        let text = write(document, first, width);
        let once = assert_says(&text, first, document, width, what);
        for second in FORMATS.into_iter().filter(|second| *second != first) {
            let twice = write(&once, second, width);
            let twice = assert_says(&twice, second, document, width, what);
            let text = write(&twice, first, width);
            assert_says(&text, first, document, width, what);
        }
    }
}

/// Check that `document`, valid or not, can be written in the `format` it was read from, and that
/// the other has the same or an error.
#[track_caller]
fn assert_reformats(document: &Document, format: Format, width: usize, what: &str) {
    for target in FORMATS {
        match document.write(target, width) {
            Ok(text) => {
                assert_says(&text, target, document, width, what);
            }
            Err(error) => assert_ne!(target, format, "{error:?}\n{what}"),
        }
    }
}

/// Check that `text` is what the native format makes of itself, and `toml` what TOML makes of it and
/// of itself, at `width`.
#[track_caller]
fn assert_twins(text: &str, toml: &str, width: usize) {
    for (from, format) in [(text, Format::Native), (toml, Format::Toml)] {
        let document = read(from, format);
        assert_eq!(
            write(&document, Format::Toml, width),
            toml,
            "from {format:?}"
        );
        assert_eq!(
            write(&document, Format::Native, width),
            text,
            "from {format:?}"
        );
    }
}

/// What the TOML manifest `text` is in the native format, after checking that both keep it.
#[track_caller]
fn native_of(text: &str) -> String {
    let document = read(text, Format::Toml);
    assert_round_trips(&document, 120, text);
    write(&document, Format::Native, 120)
}

/// What the native manifest `text` is in TOML, after checking that both keep it.
#[track_caller]
fn toml_of(text: &str) -> String {
    let document = read(text, Format::Native);
    assert_round_trips(&document, 120, text);
    write(&document, Format::Toml, 120)
}

/// An `edit-config` action in TOML with the lines `values`.
fn editing(values: &[&str]) -> String {
    let values: String = values.iter().map(|value| format!("  {value},\n")).collect();
    format!("[[actions]]\ntype = \"edit-config\"\ndest = \"~/a.json\"\nvalues = [\n{values}]\n")
}

/// The lines that the native format writes for the values of [`editing`].
#[track_caller]
fn edited(values: &[&str]) -> Vec<String> {
    let written = native_of(&editing(values));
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

/// [`EVERY_SECTION`] in TOML.
const EVERY_SECTION_IN_TOML: &str = r##"[remotes.mise]
type = "file"
release = "jdx/mise"
executable = true

[remotes.fzf]
type = "archive"
release = { repo = "junegunn/fzf", tag = "v0.65.2" }
executable = "fzf"

[remotes.corporate]
type = "git"
url = "https://git.example.com/it/dotfiles.git"
ref = "main"
when = "work"
allow-commands = true

# Short attributes stay on the line
[[actions]]
id = "mise"
type = "symlink"
source = "@mise"
dest = "~/.local/bin/mise"

[[actions]]
id = "agent-models"
type = "template"
source = "agent/models.conf.tmpl"
dest = "~/.config/agent/models.conf"
trigger = "always"
mode = "0600"

[[actions]]
type = "create-dir"
dest = "~/.cache/my-tools"
when = "facts.os == 'linux'"

# Longer ones move to indented lines
[[actions]]
id = "theme"
type = "fetch-file"
source = "https://downloads.example.com/editor/theme.toml"
dest = "~/.config/my-editor/theme.toml"
trigger = { every = "24h" }
sha256 = "22081ff92af408f11079f76879decb09a8120755b6564e09d52bf31c4bb05231"

[[actions]]
id = "corp"
type = "include-remote"
remote = "corporate"
vars = { profile = "work" }
data = { packages = ["git", "curl"] }
pass-data = ["models"]

[vars]
work = "false"
is_mac = "${facts.os == 'macos'}"
email = { command = ["git", "config", "user.email"], cache = "1d" }

# One case per line; the first that matches wins
editor.cases = [
  { value = "code", when = "facts.os == 'macos'" },
  { value = "vim" },
]

[forges.corp]
origin = "https://ghe.example.com"
api = "https://ghe.example.com/api/v3"
credentials = "git"

[default-disabled]
actions = ["corp.zshrc", { id = "gui-app", unless = "facts.os == 'macos'" }]
groups = ["gui"]

[data]
# Plain TOML
models = ["model-a", "model-b"]

[data.ports]
web = 8080
"##;

#[test]
fn every_section_is_written_in_both_formats() {
    let native = read(EVERY_SECTION, Format::Native);
    assert_eq!(write(&native, Format::Native, 120), EVERY_SECTION);
    assert_eq!(write(&native, Format::Toml, 120), EVERY_SECTION_IN_TOML);
    let toml = read(EVERY_SECTION_IN_TOML, Format::Toml);
    assert_eq!(write(&toml, Format::Toml, 120), EVERY_SECTION_IN_TOML);
    for width in [1, 40, 80, 120, 1000] {
        assert_round_trips(&native, width, "native");
        assert_round_trips(&toml, width, "TOML");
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
    let document = read(text, Format::Native);
    assert_eq!(
        write(&document, Format::Native, 120),
        text.replace("'make all'", "\"make all\"")
    );
    assert_round_trips(&document, 120, text);
}

#[test]
fn a_record_and_a_list_that_do_not_fit_are_wrapped() {
    let native = read(
        "[actions]\ntools: run [make, install, 'PREFIX=/usr/local'] cwd=~/src trigger=once\n\
         theme: fetch-file https://e.example/theme.toml ~/.config/theme.toml mode=0600\n",
        Format::Native,
    );
    assert_eq!(
        write(&native, Format::Native, 60),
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
        write(&native, Format::Native, 40),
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
    assert_eq!(
        write(&native, Format::Toml, 40),
        r#"[[actions]]
id = "tools"
type = "run"
command = [
  "make",
  "install",
  "PREFIX=/usr/local",
]
cwd = "~/src"
trigger = "once"

[[actions]]
id = "theme"
type = "fetch-file"
source = "https://e.example/theme.toml"
dest = "~/.config/theme.toml"
mode = "0600"
"#
    );
    assert_round_trips(&native, 40, "at 40 columns");
}

#[test]
fn what_cannot_be_split_is_wider_than_the_width() {
    let comment = format!("# {}", "a long comment ".repeat(10).trim_end());
    let word = "x".repeat(130);
    let text = format!("[actions]\n{comment}\n- run {word} group={word} # beside\n");
    let document = read(&text, Format::Native);
    for (format, width) in [
        (Format::Native, 30),
        (Format::Native, 120),
        (Format::Toml, 30),
        (Format::Toml, 120),
    ] {
        let written = write(&document, format, width);
        assert!(written.contains(&format!("{comment}\n")), "{written}");
        assert_eq!(written.matches(&word).count(), 2, "{written}");
        assert_round_trips(&document, width, &text);
    }
}

#[test]
fn a_literal_keeps_what_it_means_under_the_quotes_of_either_format() {
    for (native, toml) in [
        ("run 'echo ${HOME}'", r#"command = "echo $${HOME}""#),
        ("run \"echo ${x}\"", r#"command = "echo ${x}""#),
        (
            "run \"echo $${HOME} ${x}\"",
            r#"command = "echo $${HOME} ${x}""#,
        ),
        ("run \"it's $${HOME}\"", r#"command = "it's $${HOME}""#),
        ("run '$${HOME}'", r#"command = "$$${HOME}""#),
        (
            "run \"command -v op >/dev/null\"",
            r#"command = "command -v op >/dev/null""#,
        ),
        (
            "run [sh, -c, 'echo ${HOME} \"$1\"', \"it's\", '']",
            r#"command = ["sh", "-c", 'echo $${HOME} "$1"', "it's", ""]"#,
        ),
        ("run [echo, \"#x\", ${x}, 'a,b']", ""),
    ] {
        let text = format!("[actions]\n{native}\n");
        let written = toml_of(&text);
        let expected = format!("[[actions]]\ntype = \"run\"\n{toml}\n");
        assert!(
            toml.is_empty() || written == expected,
            "{written}{expected}"
        );
        let document = read(&written, Format::Toml);
        assert!(
            document.says_the_same_as(&read(&text, Format::Native)),
            "{native}"
        );
    }
}

#[test]
fn a_static_variable_that_looks_like_a_dynamic_one_stays_static() {
    assert_twins(
        "[vars]\na: \"command=whoami\"\nb: command=whoami\nc: \"{\"\nd: '${x}'\n",
        "[vars]\na = \"command=whoami\"\nb = { command = \"whoami\" }\nc = \"{\"\nd = \"$${x}\"\n",
        120,
    );
}

#[test]
fn an_assignment_keeps_whether_it_is_an_expression_a_template_or_text() {
    assert_eq!(
        edited(&[
            r#"{ path = ["a"], template = "${data.port}" }"#,
            r#"{ path = ["b"], expression = "data.port" }"#,
            r#"{ path = ["c"], value = "${data.port}" }"#,
            r#"{ path = ["d"], template = "${data.port} $${x}" }"#,
            r#"{ path = ["e"], template = "$${x}" }"#,
            r#"{ path = ["f"], value = "$${x}" }"#,
            r#"{ path = ["g"], value = "it's ${x}" }"#,
            r#"{ path = ["h"], value = { a = ["${x}", { b = "it's $${y}" }], c = 1.0 } }"#,
            r#"{ path = ["i"], value = "8080" }"#,
            r#"{ path = ["j"], value = 8080 }"#,
        ]),
        [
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
        ]
    );
}

#[test]
fn repeated_and_overlapping_assignments_keep_their_order() {
    let text = "[actions]\nedit-config ~/a.json {\n  a.b = 1\n  c = 2\n}\n";
    let toml = toml_of(text);
    assert!(
        toml.contains("[\"a\", \"b\"], value = 1 },\n  { path = [\"c\"]"),
        "{toml}"
    );
    assert_eq!(
        edited(&[
            r#"{ path = ["a", "b"], value = 1 }"#,
            r#"{ path = ["a"], value = {} }"#,
            r#"{ path = ["a", "b"], value = 1 }"#,
            r#"{ path = ["A"], value = [] }"#,
            r#"{ path = ["a", "b"], value = 2 }"#,
        ]),
        ["a.b = 1", "a = {}", "a.b = 1", "A = []", "a.b = 2"]
    );
}

#[test]
fn a_comment_with_a_brace_moves_out_of_an_expression() {
    let lines = edited(&[
        "# above\n  { path = [\"a\"], expression = \"1 // } example\" }",
        r#"{ path = ["b"], expression = "[ // one\n  1, // two }\n  '//}', // }\n]" }"#,
        r#"{ path = ["c"], expression = "'//}'" }"#,
        r#"{ path = ["d"], expression = "'\\'//}' // it's }" }"#,
    ]);
    assert_eq!(
        lines,
        [
            "# above",
            "# } example",
            "a = ${1}",
            "# two }",
            "# }",
            "b = ${[ // one",
            "1,",
            "'//}',",
            "]}",
            "c = ${'//}'}",
            "# it's }",
            r"d = ${'\'//}'}",
        ]
    );
    // It stays in the expression when nothing has to move it.
    let text = editing(&[r#"{ path = ["a"], expression = "1 // } example" }"#]);
    assert_eq!(write(&read(&text, Format::Toml), Format::Toml, 120), text);
}

#[test]
fn keys_are_the_same_whatever_characters_they_have() {
    let keys = [
        "a\u{a0}b", "\0", "", "a.b", "it's", "\"", "\\", "é", "a b", "x-1_y", "\u{202e}",
    ];
    let quoted: Vec<String> = keys.iter().map(|key| quote::double(key)).collect();
    let text = editing(&[&format!("{{ path = [{}], value = 1 }}", quoted.join(", "))]);
    let written = native_of(&text);
    assert!(
        written.contains(
            r#"  "a\u00A0b"."\u0000".""."a.b"."it's".'"'.'\'."é"."a b".x-1_y."\u202E" = 1"#
        ),
        "{written}"
    );
    for format in FORMATS {
        let document = read(&write(&read(&text, Format::Toml), format, 120), format);
        let path = FieldPath::default().key("actions").index(0).key("values");
        let path = document.get(&path.index(0).key("path")).expect("a path");
        let path = path.content.as_list().expect("a list").items.iter();
        let path: Vec<&Content> = path.map(|key| &key.content).collect();
        let expected = keys.map(|key| Content::String(key.to_owned()));
        assert_eq!(path, expected.iter().collect::<Vec<_>>(), "{format:?}");
    }
}

#[test]
fn data_before_the_first_header_is_written_under_one() {
    for (root, expected) in [
        ("data.port = 8080\n", "[data]\nport = 8080\n"),
        ("data = { port = 8080 }\n", "[data]\nport = 8080\n"),
        (
            "vars.profile = \"work\"\ndata.port = 8080\n",
            "[vars]\nprofile: work\n\n[data]\nport = 8080\n",
        ),
        (
            "# ports\ndata.ports.web = 0x50 # web\ndata.\"a b\" = '${x} $${y}'\n\n\
             # more\n[data.ports.other]\nc = [1, # one\n]\n",
            "[data]\n# ports\nports.web = 80 # web\n\"a b\" = \"${x} $${y}\"\n\n\
             # more\n[data.ports.other]\nc = [1, # one\n]\n",
        ),
        (
            "[\"data\".ports] # quoted\nweb = 8080\n\n  [[ data . \"a b\" ]]\n  x = 0o755\n",
            "[data.ports] # quoted\nweb = 8080\n\n[[data . \"a b\" ]]\n  x = 0o755\n",
        ),
        (
            "data = { a = [\n  1, # one\n], b = {} } # all\n",
            "[data] # all\na = [\n  1, # one\n]\nb = {}\n",
        ),
    ] {
        let written = native_of(root);
        assert_eq!(written, expected, "{root}");
        // Nothing comes before the first header.
        let first = written.lines().find(|line| !line.starts_with('#'));
        assert!(first.is_some_and(|line| line.starts_with('[')), "{written}");
    }
}

#[test]
fn data_keeps_its_types_and_its_placeholders() {
    let data = "a = \"${x}\"\nb = '$${x}'\nc = \"it's $${x} ${y}\"\nd = [\"${x}\", { e = '${z}' }]\n\
                f = 0o755\ng = \"755\"\nh = 1.0\ni = 1979-05-27\nj = -inf\nk = true\n";
    let text = format!(
        "[data]\n{data}\n[[actions]]\ntype = \"include-remote\"\nremote = \"core\"\n\n\
         [actions.data]\n{data}"
    );
    let native = native_of(&text);
    let included = native.lines().last().expect("a line");
    assert!(native.contains(data), "{native}");
    for written in [
        "data.a=\"${x}\"",
        "data.b=\"$${x}\"",
        "data.f=493",
        "data.g=\"755\"",
        "data.h=1.0",
    ] {
        assert!(native.contains(written), "{written}\n{included}");
    }
    let value = |document: &Document, key: &str| {
        let action = FieldPath::default().key("actions").index(0);
        [FieldPath::default(), action].map(|path| {
            let path = path.key("data").key(key);
            format!("{:?}", document.get(&path).map(|value| &value.content))
        })
    };
    let original = read(&text, Format::Toml);
    let rewritten = read(&native, Format::Native);
    for key in ["a", "b", "c", "f", "g", "h", "i", "j", "k"] {
        let [one, other] = value(&original, key);
        assert_eq!(one, other, "{key}");
        assert_eq!(value(&rewritten, key), [one, other], "{key}");
    }
}

#[test]
fn spellings_that_mean_the_same_become_one() {
    let text = r#"[[actions]]
dest = "~/a"
group = "g"
source = { remote = "core", path = "x" }
type = "symlink"
id = "a"

[[actions]]
type = "copy"
source = { remote = "core" }
dest = "~/b"

[[actions]]
type = "run"
command = "make"
env = {}

[[actions]]
type = "include-remote"
remote = "core"
vars = {}
data = {}

[default-disabled]
groups = [{ id = "gui" }]
actions = [{ id = "a", when = "x" }, { id = "b" }]
"#;
    assert_eq!(
        native_of(text),
        "[actions]
a: symlink        @core/x ~/a group=g
-  copy           @core   ~/b
-  run            make
-  include-remote core

[default-disabled]
action a when=x
action b
group  gui
"
    );
    let toml = write(&read(text, Format::Toml), Format::Toml, 120);
    for written in [
        "id = \"a\"\ntype = \"symlink\"\nsource = \"@core/x\"\ndest = \"~/a\"\ngroup = \"g\"\n",
        "actions = [{ id = \"a\", when = \"x\" }, \"b\"]\ngroups = [\"gui\"]\n",
    ] {
        assert!(toml.contains(written), "{toml}");
    }
    assert!(!toml.contains("{}"), "{toml}");
}

#[test]
fn sections_records_and_attributes_keep_their_order() {
    let text = "\
[data]
z = 1
a = 2

[actions]
- run b when=x group=g cwd=~/ allow-failure=true
- run a group=g when=x
- run b

[vars]
z: 1
a: 2
";
    let toml = toml_of(text);
    let positions: Vec<Option<usize>> = [
        "[data]",
        "z = 1",
        "a = 2",
        "\"b\"",
        "when",
        "group",
        "cwd",
        "allow",
        "\"a\"",
        "[vars]",
        "z = \"1\"",
        "a = \"2\"",
    ]
    .iter()
    .map(|written| toml.find(written))
    .collect();
    assert!(positions.is_sorted() && positions[0].is_some(), "{toml}");
    let written = write(&read(&toml, Format::Toml), Format::Native, 120);
    // `-` is only written where another record in the block has an ID.
    assert_eq!(written, text.replace("- run", "run"));
}

#[test]
fn every_comment_is_kept_as_often_as_it_is_written() {
    let text = "\
# same
[remotes] # same
# same
[remotes.core] # core
# same
type = \"git\" # type
# url
url = \"x\" # same
ref = \"main\" # ref
# after the ref

[[actions]]
# the source
source = \"a\" # beside
# the group
group = \"g\" # group
type = \"symlink\"
# the dest
dest = \"~/a\"

[data] # data
# same
a = [ # open
  1, # same
  # end
]
# same
";
    let document = read(text, Format::Toml);
    let same = |document: &Document| {
        let comments = document.comments();
        comments
            .iter()
            .filter(|comment| *comment == "# same")
            .count()
    };
    assert_eq!(same(&document), 8);
    assert_eq!(document.comments().len(), text.matches('#').count());
    let native = native_of(text);
    assert_eq!(native.matches("# same").count(), 8, "{native}");
    // What is about a positional field goes above the record, and an attribute keeps its own.
    assert!(
        native.contains(
            "[actions]
# the source
# beside
# the dest
symlink a ~/a
  # the group
  group=g # group
"
        ),
        "{native}"
    );
}

#[test]
fn documents_that_say_or_note_something_else_are_told_apart() {
    let one = read("[actions]\n# a\n- run a # b\n", Format::Native);
    for (other, is_same, has_same_comments) in [
        (
            "# b\n[[actions]] # a\ncommand = 'a'\ntype = 'run'\n",
            true,
            true,
        ),
        ("[[actions]]\ntype = 'run'\ncommand = 'a'\n", true, false),
        (
            "# a\n# a\n# b\n[[actions]]\ntype = 'run'\ncommand = 'a'\n",
            true,
            false,
        ),
        (
            "# a\n# b\n[[actions]]\ntype = 'run'\ncommand = ['a']\n",
            false,
            true,
        ),
        (
            "# a\n# b\n[[actions]]\ntype = 'run'\ncommand = 'a'\ngroup = 'g'\n",
            false,
            true,
        ),
        ("# a\n# b\n[data]\nx = 1\n", false, true),
    ] {
        let other_document = read(other, Format::Toml);
        assert_eq!(one.says_the_same_as(&other_document), is_same, "{other}");
        assert_eq!(other_document.says_the_same_as(&one), is_same, "{other}");
        let has_same = one.comments() == other_document.comments();
        assert_eq!(has_same, has_same_comments, "{other}");
    }
    // The order of actions and data counts, and that of the sections does not.
    let two = |text| read(text, Format::Native);
    for (one, other, is_same) in [
        (
            "[actions]\nrun a\nrun b\n",
            "[actions]\nrun b\nrun a\n",
            false,
        ),
        ("[data]\na = 1\nb = 2\n", "[data]\nb = 2\na = 1\n", false),
        ("[data]\na = 1\n", "[data]\na = 1.0\n", false),
        ("[data]\na = 1\n", "[data]\na = 0x1\n", true),
        (
            "[vars]\na: 1\n[data]\na = 1\n",
            "[data]\na = 1\n[vars]\na: 1\n",
            true,
        ),
    ] {
        assert_eq!(
            two(one).says_the_same_as(&two(other)),
            is_same,
            "{one}{other}"
        );
    }
}

#[test]
fn a_manifest_that_is_not_valid_is_kept_in_its_own_format_and_an_error_names_what_the_other_lacks()
{
    for (text, path, message) in [
        (
            editing(&[
                r#"{ path = ["a"], value = 1 }"#,
                r#"{ path = ["b", "c d"], value = 1, template = "x" }"#,
            ]),
            FieldPath::default()
                .key("actions")
                .index(0)
                .key("values")
                .index(1),
            "`b.\"c d\"`",
        ),
        (
            "[[actions]]\ntype = \"run\"\ncommand = \"a\"\n\n[[actions]]\ntype = \"nope\"\nx = 1\n"
                .to_owned(),
            FieldPath::default().key("actions").index(1).key("type"),
            "`nope` is an unknown action type",
        ),
        (
            "[default-disabled]\nactions = [{ id = [\"a\"] }]\n".to_owned(),
            FieldPath::default()
                .key("default-disabled")
                .key("actions")
                .index(0)
                .key("id"),
            "a list",
        ),
        (
            "[nope]\nx = 1\n".to_owned(),
            FieldPath::default().key("nope"),
            "no `nope` section",
        ),
        (
            "[[actions]]\ntype = \"run\"\ncommand = \"a\"\ngroup = 1979-05-27\n".to_owned(),
            FieldPath::default().key("actions").index(0).key("group"),
            "",
        ),
        (
            "[[actions]]\ntype = \"symlink\"\ndest = \"~/a\"\n".to_owned(),
            FieldPath::default().key("actions").index(0),
            "source",
        ),
    ] {
        let document = read(&text, Format::Toml);
        assert_reformats(&document, Format::Toml, 120, &text);
        assert_eq!(write(&document, Format::Toml, 120), text);
        let error = document.write(Format::Native, 120).expect_err(&text);
        assert_eq!(error.path, path, "{error:?}");
        assert!(error.message.contains(message), "{error:?}");
    }
    // Fields of a record of no known type can be in any order too.
    let text = "[remotes.a]\nurl = \"x\"\ntype = \"nope\"\nb = 1\n";
    let document = read(text, Format::Toml);
    assert_reformats(&document, Format::Toml, 120, text);
    let text = "[actions]\na: symlink a ~/a colour=red\na: run x trigger.nope=[1, 2]\n";
    assert_reformats(&read(text, Format::Native), Format::Native, 120, text);
}

/// An action whose `values` has the one assignment of `depth` nested lists, under a header.
fn nested(depth: usize) -> String {
    let (open, close) = ("[".repeat(depth), "]".repeat(depth));
    format!(
        "[[actions]]\ntype = \"edit-config\"\ndest = \"~/a.json\"\n\n# above\n\
         [[actions.values]] # beside\npath = [\"k\"]\nvalue = {open}0{close}\n"
    )
}

#[test]
fn an_assignment_that_nests_too_deep_for_a_line_has_a_header() {
    for depth in [77, 78, 79, 80] {
        let text = nested(depth);
        let document = read(&text, Format::Toml);
        assert_round_trips(&document, 120, &text);
        let has_header = write(&document, Format::Toml, 120).contains("[[actions.values]]");
        assert_eq!(has_header, depth > 78, "{depth}");
    }
    // Tables under headers of their own can nest deeper than one value can, up to what is read.
    let text = "[[actions]]
type = \"edit-config\"
dest = \"~/a.json\"
group = \"g\"

[[actions.values]]
path = [\"a\"]
value = 1

# deep
[[actions.values]]
path = [\"k\"]

# within
[[actions.values.value.a]] # item
b = 1

[[actions.values.value.a]]
# far
c = DEEP
d = 2

[[actions]]
type = \"include-remote\"
remote = \"core\"

[[actions.data.list]]
x = DEEP

[actions.vars]
y = \"z\"
"
    .replace("DEEP", &format!("{}{}", "[".repeat(80), "]".repeat(80)));
    let document = read(&text, Format::Toml);
    assert_reformats(&document, Format::Toml, 120, &text);
    assert!(document.write(Format::Native, 120).is_err());
}

#[test]
fn a_remote_that_the_short_form_would_change_is_kept_apart() {
    for fields in [
        r#"{ remote = "core/x" }"#,
        r#"{ remote = "core/x", path = "" }"#,
        r#"{ remote = "core/x", path = "y" }"#,
        r#"{ remote = "", path = "y" }"#,
        r#"{ remote = "core", path = "y", ref = "z" }"#,
    ] {
        let action = |source: &str| {
            format!("[[actions]]\ntype = \"symlink\"\nsource = {source}\ndest = \"~/a\"\n")
        };
        let text = action(fields);
        let document = read(&text, Format::Toml);
        assert_reformats(&document, Format::Toml, 120, &text);
        assert_eq!(write(&document, Format::Toml, 120), text);
        let error = document.write(Format::Native, 120).expect_err(fields);
        let action_path = FieldPath::default().key("actions").index(0);
        assert_eq!(error.path, action_path.key("source"), "{error:?}");
        for other in ["\"@core/x\"", "\"@core/x/y\"", "\"@core/y\"", "\"@/y\""] {
            let other = read(&action(other), Format::Toml);
            assert!(!document.says_the_same_as(&other), "{fields} {other:?}");
        }
    }
}

#[test]
fn a_control_character_in_a_comment_of_an_expression_is_escaped_where_it_moves() {
    for (expression, expected) in [
        (r"1 // } x\u001By", ["# } x\\u001By", "a = ${1}"]),
        (r"1 // x\u001By", ["# x\\u001By", "a = ${1}"]),
        (r"1 // x\ry }", ["# x\\ry }", "a = ${1}"]),
    ] {
        let value = format!("{{ path = [\"a\"], expression = \"{expression}\" }}");
        assert_eq!(edited(&[&value]), expected);
        // TOML can hold it where it is.
        let text = editing(&[&value]);
        assert_eq!(write(&read(&text, Format::Toml), Format::Toml, 120), text);
    }
}

#[test]
fn a_comment_after_the_last_field_of_an_inline_table_is_kept() {
    for text in [
        "vars = {\n  profile = \"work\",\n  # keep\n}\n",
        "vars = {\n  # keep\n}\n",
        "vars = {\n  profile = \"work\", # keep\n  # keep\n\n  # keep\n} # keep\n# keep\n[data]\n",
        "remotes = {\n  a = { type = \"git\", url = \"x\" },\n  # keep\n}\n",
        "remotes = {\n  # keep\n}\n",
        "remotes.a = {\n  type = \"git\",\n  url = \"x\",\n  # keep\n}\n",
        "forges = {\n  a = { origin = \"x\", api = \"y\" }, # keep\n  # keep\n}\nvars.a = \"b\"\n",
        "default-disabled = {\n  groups = [\n    \"a\",\n    # keep\n  ],\n  # keep\n}\n",
        "default-disabled = {\n  # keep\n}\n[vars]\n",
        "data = {\n  a = 1,\n  # keep\n}\n",
        "data = {\n  # keep\n}\n",
        "actions = [\n  { type = \"run\", command = \"a\" },\n  # keep\n]\n",
    ] {
        let kept = text.matches("# keep").count();
        for written in [
            native_of(text),
            write(&read(text, Format::Toml), Format::Toml, 120),
        ] {
            assert_eq!(written.matches("# keep").count(), kept, "{text}{written}");
        }
    }
}

#[test]
fn a_comment_within_a_small_table_settles_at_once() {
    let action = |field: &str| format!("[[actions]]\ntype = \"run\"\ncommand = \"a\"\n{field}\n");
    for (field, expected) in [
        (
            "env = {\n  FOO = \"bar\",\n  # keep\n}",
            "# keep\nenv = { FOO = \"bar\" }",
        ),
        (
            "trigger = { # one\n  every = \"1d\", # two\n  # keep\n} # three",
            "# one\n# keep\n# three\ntrigger = { every = \"1d\" } # two",
        ),
        (
            "env = {\n  A = \"b\",\n  C = \"d\",\n  # keep\n}",
            "env.A = \"b\"\n# keep\nenv.C = \"d\"",
        ),
    ] {
        let text = action(field);
        let document = read(&text, Format::Toml);
        assert_eq!(write(&document, Format::Toml, 120), action(expected));
        assert_round_trips(&document, 120, &text);
    }
}

#[test]
fn columns_are_as_wide_as_they_show() {
    let text = "[actions]
symlink \u{6587}\u{6863} ~/a
symlink code ~/b
symlink e\u{301}    ~/c
";
    assert_eq!(
        write(&read(text, Format::Native), Format::Native, 120),
        text
    );
    // Each of these takes two columns, so that the list is 25 wide.
    let text =
        "[data]\n[[actions]]\ntype = \"run\"\ncommand = [\"\u{6587}\u{6863}\", \"e\u{301}\"]\n";
    let document = read(text, Format::Toml);
    let line = "command = [\"\u{6587}\u{6863}\", \"e\u{301}\"]\n";
    assert!(write(&document, Format::Toml, 23).contains(line));
    assert!(!write(&document, Format::Toml, 22).contains(line));
}

#[test]
fn a_table_that_does_not_fit_has_a_line_for_each_field() {
    let value = "{ first = true, second = [1, 2], third = { a = 1 }, fourth = false }";
    let toml = editing(&[
        &format!("{{ path = [\"a\"], value = {value} }}"),
        r#"{ path = ["b"], value = { c = 1, d = 2 } }"#,
    ]);
    let document = read(&toml, Format::Toml);
    assert_eq!(write(&document, Format::Toml, 120), toml);
    assert_eq!(
        write(&document, Format::Toml, 50),
        r#"[[actions]]
type = "edit-config"
dest = "~/a.json"
values = [
  { path = ["a"], value = {
    first = true,
    second = [1, 2],
    third = { a = 1 },
    fourth = false,
  } },
  { path = ["b"], value = { c = 1, d = 2 } },
]
"#
    );
    let native = r#"[actions]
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
    assert_eq!(write(&document, Format::Native, 50), native);
    // A comment in it breaks the lines alike.
    let noted = native.replace("  second", "  # note\n    second");
    assert_eq!(
        write(&read(&noted, Format::Native), Format::Native, 120),
        noted
    );
    assert_round_trips(&document, 50, &toml);
}

#[test]
fn a_control_character_in_a_string_of_an_expression_is_escaped_in_native() {
    for (expression, written) in [
        (r"'a\rb'", r"'a\u000Db'"),
        (
            r#"[\"\u0000\\\" \u001b\", '//\u007f']"#,
            r#"["\u0000\" \u001B", '//\u007F']"#,
        ),
        // Each keeps what a manifest can hold, and an escape that is there already.
        (r"'a\r\nb\tc'", "'a\r\nb\tc'"),
        (r"'\\u000d\\\\\r'", r"'\u000d\\\u000D'"),
    ] {
        let assigned = format!(r#"{{ path = ["key"], expression = "{expression}" }}"#);
        let document = read(&editing(&[&assigned]), Format::Toml);
        let native = write(&document, Format::Native, 120);
        assert!(
            native.contains(&format!("key = ${{{written}}}")),
            "{native}"
        );
        assert_round_trips(&document, 120, expression);
    }
}

/// An escape there would make a valid expression of one that is not.
#[test]
fn a_control_character_that_no_expression_can_have_is_an_error_in_native() {
    for expression in [r"'\\\u001b'", r"1 +\u001b 2"] {
        let assigned = format!(r#"{{ path = ["key"], expression = "{expression}" }}"#);
        let document = read(&editing(&[&assigned]), Format::Toml);
        assert_reformats(&document, Format::Toml, 120, expression);
        let error = document.write(Format::Native, 120).expect_err("an error");
        let values = FieldPath::default().key("actions").index(0).key("values");
        assert_eq!(error.path, values.index(0).key("expression"));
        assert!(error.message.contains("U+001B"), "{error:?}");
    }
}

/// The expression language has fewer characters of space than Rust or Unicode.
#[test]
fn an_expression_loses_no_character_that_its_language_does_not_ignore() {
    for expression in [
        r"1\r",
        r"\r1",
        r"1\r\r\n",
        r"\u00A01",
        r"1\u2003",
        r"1\u000B // a",
        // Without the comment, the carriage return would be before a line feed.
        r"1\r // }\n",
        r"1\r// }\n+2",
    ] {
        let text = editing(&[&format!(
            r#"{{ path = ["key"], expression = "{expression}" }}"#
        )]);
        let document = read(&text, Format::Toml);
        assert_reformats(&document, Format::Toml, 120, expression);
        let plain = read(
            &editing(&[r#"{ path = ["key"], expression = "1" }"#]),
            Format::Toml,
        );
        assert!(!document.says_the_same_as(&plain), "{expression}");
        let error = document.write(Format::Native, 120).expect_err(expression);
        let values = FieldPath::default().key("actions").index(0).key("values");
        assert_eq!(error.path, values.index(0).key("expression"));
    }
    for (expression, lines) in [
        (r" \t\r\n1 \r\n\n", vec!["key = ${1}"]),
        (r"1 // }\u000B", vec![r"# }\u000B", "key = ${1}"]),
        (r"1 // a\r", vec![r"# a\r", "key = ${1}"]),
        (r"1 // a\u00A0", vec!["key = ${1 // a}"]),
    ] {
        let assigned = format!(r#"{{ path = ["key"], expression = "{expression}" }}"#);
        assert_eq!(edited(&[&assigned]), lines, "{expression}");
        let document = read(&editing(&[&assigned]), Format::Toml);
        let content = |document: &Document| {
            let values = FieldPath::default().key("actions").index(0).key("values");
            let path = values.index(0).key("expression");
            document.get(&path).expect("an expression").content.clone()
        };
        let written = read(&write(&document, Format::Toml, 120), Format::Toml);
        assert_eq!(content(&written), content(&document), "{expression}");
    }
}

/// None of these is where it is written as a record, so nothing in it has another spelling.
#[test]
fn records_in_the_wrong_kind_of_container_are_kept_as_they_are() {
    let edit = "type = \"edit-config\", dest = \"a\"";
    let path = "source = { remote = \"core\", path = \"x\" }";
    for text in [
        format!(
            "actions = [{{ {edit}, values = {{ a = {{ path = [\"k\"], template = \"hi\" }} }} }}]\n"
        ),
        format!(
            "actions = [{{ {edit}, values = {{ a = {{ expression = \"1 // }}\", path = [\"k\"] }} }} }}]\n"
        ),
        format!("actions = {{ a = {{ type = \"copy\", {path}, dest = \"a\" }} }}\n"),
        "actions = { a = { type = \"run\", command = \"a\", env = {} } } # one\n".to_owned(),
        "[actions.a]\ntype = \"run\"\nenv = { A = \"b\", # one\n}\n# two\n".to_owned(),
        "remotes = [{ url = \"a\", type = \"git\", # one\n}]\n".to_owned(),
        "forges = [{ api = \"a\", origin = \"b\" }]\nvars = [{ when = \"a\", value = \"b\" }]\n"
            .to_owned(),
        "[vars.a]\ncases = { a = { env = {}, command = \"a\", # one\n} }\n".to_owned(),
        "[default-disabled]\nactions = { a = { id = \"b\" } }\ngroups = {}\n".to_owned(),
    ] {
        let document = read(&text, Format::Toml);
        assert_reformats(&document, Format::Toml, 120, &text);
        assert!(document.write(Format::Native, 120).is_err(), "{text}");
    }
}

#[test]
fn an_empty_section_is_only_none_at_all_if_it_could_have_something() {
    let nothing = read("", Format::Toml);
    for text in [
        "actions = []",
        "remotes = {}",
        "forges = {}",
        "vars = {}",
        "data = {}",
        "default-disabled = {}",
        "default-disabled = { actions = [], groups = [] }",
    ] {
        assert!(
            read(text, Format::Toml).says_the_same_as(&nothing),
            "{text}"
        );
    }
    for text in [
        "actions = {}",
        "remotes = []",
        "forges = []",
        "vars = []",
        "data = []",
        "default-disabled = []",
        "default-disabled = { actions = {} }",
        "default-disabled = { typo = [] }",
        "unknown = []",
        "unknown = {}",
    ] {
        let document = read(text, Format::Toml);
        assert!(!document.says_the_same_as(&nothing), "{text}");
        assert!(!nothing.says_the_same_as(&document), "{text}");
        assert_reformats(&document, Format::Toml, 120, text);
    }
}

#[test]
fn data_that_nests_too_deep_beside_another_key_has_an_attribute_for_each() {
    let deep = |depth: usize| format!("{}0{}", "[".repeat(depth), "]".repeat(depth));
    for depth in [78, 79, 80] {
        let deep = deep(depth);
        for (data, is_split) in [
            (format!("data.x.a={deep} data.x.b=1"), depth == 80),
            (
                format!("data.x.y.a={deep} data.x.y.b=1 data.x.c=2"),
                depth == 80,
            ),
        ] {
            let text = format!("[actions]\ninclude-remote core {data}\n");
            let document = read(&text, Format::Native);
            assert_round_trips(&document, 120, &text);
            let native = write(&document, Format::Native, 120);
            assert_eq!(native.contains("data.x="), !is_split, "{native}");
        }
    }
    let text = format!(
        "[actions]\ninclude-remote core data.x.a={} data.x.b=1\n",
        deep(81)
    );
    assert!(Document::from_native(&text).is_err());
}

/// Lists nested `depth` deep around a number.
fn lists(depth: usize) -> String {
    format!("{}1{}", "[".repeat(depth), "]".repeat(depth))
}

/// TOML can declare a table after what is in it, which is the only way to write a value there that
/// is too deep for its line and has a plain one after it.
#[test]
fn a_deep_value_before_a_plain_one_has_its_header_first() {
    let start = "[[actions]]\ntype = \"edit-config\"\ndest = \"~/a.json\"\n\n\
                 [[actions.values]]\npath = [\"a\"]\n";
    let deep = lists(79);
    for (value, has_native) in [
        (
            format!(
                "[[actions.values.value.items]]\nx = {deep}\n\n\
                 [actions.values.value]\ny = 2\n"
            ),
            false,
        ),
        (
            format!(
                "[actions.values.value.small]\na = 1\n\n\
                 # one\n[[actions.values.value.b.items]] # two\nx = {deep}\n\n\
                 [actions.values.value.b]\ny = 2 # three\n\n\
                 [actions.values.value]\nz = 3\n\n\
                 [[actions.values.value.last]]\nx = {deep}\n"
            ),
            false,
        ),
    ] {
        let text = format!("{start}\n{value}");
        let document = read(&text, Format::Toml);
        let written = write(&document, Format::Toml, 1000);
        assert_eq!(written, text);
        assert_says(&written, Format::Toml, &document, 1000, &text);
        match document.write(Format::Native, 120) {
            Ok(_) => assert!(has_native, "{text}"),
            Err(error) => {
                let values = FieldPath::default().key("actions").index(0).key("values");
                assert_eq!(error.path, values.index(0).key("value"));
                assert!(error.message.contains("80"), "{error:?}");
            }
        }
    }
    // The same in the data of an inclusion, and in a section that batfiles does not know.
    for text in [
        format!(
            "[[actions]]\ntype = \"include-remote\"\nremote = \"a\"\n\n\
             [[actions.data.items]]\nx = {deep}\n\n[actions.data]\ny = 2\n"
        ),
        format!("[[nope.items]]\nx = {deep}\n\n# above\n[nope] # beside\ny = 2\n"),
    ] {
        let document = read(&text, Format::Toml);
        assert_eq!(write(&document, Format::Toml, 1000), text);
        assert_reformats(&document, Format::Toml, 40, &text);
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
        let document = read(text, Format::Native);
        assert_eq!(write(&document, Format::Native, 120), wide);
        for width in [1, 20, 120] {
            assert_reformats(&document, Format::Native, width, text);
        }
    }
    let toml = "[[actions]]\ntype = \"run\"\ncommand = \"a\"\n# one\n\
                trigger = { # two\n  every = \"1d\", # three\n  after = [\"b\"],\n  # four\n} # five\n";
    assert_eq!(
        native_of(toml),
        "[actions]\nrun a\n  # one\n  # five\n  # two\n  trigger.every=1d # three\n  # four\n  trigger.after=[b]\n"
    );
}

#[test]
fn a_case_needs_a_value_or_a_command_and_not_a_name_like_one() {
    let path = FieldPath::default().key("vars").key("a").key("cases");
    for case in [
        r#"command-timeout = "1m""#,
        r#"when = "x", command-timeout = "1m""#,
    ] {
        let text = format!("[vars]\na = {{ cases = [{{ {case} }}] }}\n");
        let document = read(&text, Format::Toml);
        assert_reformats(&document, Format::Toml, 120, &text);
        let error = document.write(Format::Native, 120).expect_err(&text);
        assert_eq!(error.path, path.clone().index(0), "{error:?}");
    }
    let text = "[vars]\na = { cases = [{ command-timeout = \"1m\", command = \"b\" }] }\n";
    assert_eq!(
        native_of(text),
        "[vars]\na: {\n  command=b command-timeout=1m\n}\n"
    );
}

#[test]
fn a_key_has_as_many_parts_as_each_reader_takes() {
    for parts in [78, 79, 80] {
        let key = vec!["k"; parts].join(".");
        let text = format!("[actions]\ncopy x y {key}=val\n");
        let document = read(&text, Format::Native);
        assert_eq!(write(&document, Format::Native, 1000), text);
        assert_round_trips(&document, 120, &text);
    }
    let key = vec!["k"; 81].join(".");
    assert!(Document::from_native(&format!("[actions]\ncopy x y {key}=val\n")).is_err());
}

#[test]
fn an_error_says_what_is_wrong_with_text_or_a_type() {
    let action = FieldPath::default().key("actions").index(0);
    for (text, path, message) in [
        (
            "actions = [{ type = \"run\", command = \"echo ${broken\" }]",
            action.clone().key("command"),
            "unclosed interpolation, expected '}'",
        ),
        (
            "actions = [{ type = \"run\", command = \"a\", env = { A = \"${1 +}\" } }]",
            action.clone().key("env").key("A"),
            "expected an expression",
        ),
        (
            "actions = [{ type = \"rnu\", command = \"a\" }]",
            action.clone().key("type"),
            "`rnu` is an unknown action type",
        ),
        (
            "remotes = { a = { type = \"gti\" } }",
            FieldPath::default().key("remotes").key("a").key("type"),
            "`gti` is an unknown remote type",
        ),
        (
            "actions = [{ type = 1 }]",
            action.clone().key("type"),
            "a number",
        ),
        (
            "actions = [{ command = \"a\" }]",
            action,
            "this action has no `type`",
        ),
    ] {
        let document = read(text, Format::Toml);
        let error = document.write(Format::Native, 120).expect_err(text);
        assert_eq!(error.path, path, "{error:?}");
        assert!(error.message.contains(message), "{error:?}");
        // Quotes do not change what TOML text means.
        assert!(!error.message.contains("quotes"), "{error:?}");
    }
}

/// Such a line is read as above the field within, and the next writing has it above the table.
#[test]
fn a_blank_line_above_a_dotted_key_is_kept() {
    for text in [
        "[remotes]\na = 1\n\nsource.remote = \"x\"\n",
        "[remotes]\na = 1\n\n# one\n\nsource.remote = \"x\"\nb = 2\n",
        "[vars]\na = 1\n\nb.cases = [\n  { value = \"x\" },\n]\n",
    ] {
        let document = read(text, Format::Toml);
        assert_eq!(write(&document, Format::Toml, 1), text);
        for width in [1, 40, 120] {
            assert_reformats(&document, Format::Toml, width, text);
        }
    }
}

/// TOML has no line breaks there, but the parser that batfiles reads it with takes them.
#[test]
fn a_comment_beside_an_equals_sign_is_kept() {
    for (text, count) in [
        ("[vars]\na = { command = # one\n  \"b\" }\n", 1),
        (
            "[vars]\na = { command # one\n # two\n = # three\n\n # four\n \"b\" } # five\n",
            5,
        ),
        ("data = { a = { b # one\n = 1, c.d # one\n = [] } }\n", 2),
        ("[data]\na = { b # one\n = 1 }\n", 1),
        (
            "[[actions]]\ntype = \"run\"\ncommand = \"a\"\ntrigger = { every # one\n = \"1d\" }\n",
            1,
        ),
    ] {
        let document = read(text, Format::Toml);
        assert_eq!(document.comments().len(), count, "{text}");
        for width in [1, 120] {
            assert_round_trips(&document, width, text);
        }
    }
    // Not between the parts of a key.
    for key in ["command # one\n . b", "command . # one\n b"] {
        assert!(Document::from_toml(&format!("[vars]\na = {{ {key} = 1 }}\n")).is_err());
    }
}

/// A field that is only partly too deep for a line has a dotted key for the rest, so that what is
/// after it can still have a line.
#[test]
fn a_partly_deep_table_has_a_place_among_plain_fields() {
    let deep = lists(79);
    let start = "[[actions]]\ntype = \"include-remote\"\nremote = \"core\"\n";
    for text in [
        format!(
            "{start}data.a = 1\ngroup = \"foo\"\n\n\
             # 79 nested arrays\n[[actions.data.items]]\nx = {deep}\n"
        ),
        format!(
            "{start}# one\ndata.a = 1 # two\ndata.m.b = 1\ndata.n = {{ c = 1 }}\n# three\ngroup = \"foo\"\n\n\
             # four\n[[actions.data.m.items]] # five\nx = {deep}\n"
        ),
        format!(
            "[nope.a]\n\n[[nope.a.items]]\nx = {deep}\n\n[nope]\nb = 1\n\n# one\nc.d = 1\n\ne = 1\n\n\
             [[nope.c.items]]\nx = {deep}\n"
        ),
    ] {
        let document = read(&text, Format::Toml);
        assert_eq!(write(&document, Format::Toml, 1000), text);
        for width in [1, 120] {
            assert_reformats(&document, Format::Toml, width, &text);
        }
    }
}

/// A record's canonical order can have a deep field before a plain one with no way to write that.
/// The order says nothing there, so the plain one is first.
#[test]
fn a_deep_field_that_a_record_requires_is_written_after_plain_ones() {
    let deep = lists(79);
    for text in [
        format!(
            "[[actions]]\ntype = \"copy\"\ndest = \"~/a\"\ngroup = \"b\"\n\n\
             [actions.source]\n\n[[actions.source.items]]\nx = {deep}\n"
        ),
        format!(
            "[vars]\na.command = \"b\"\nc = \"d\"\n\n[vars.a.value]\n\n[[vars.a.value.items]]\nx = {deep}\n"
        ),
        format!(
            "[default-disabled]\nactions = 1\nnope = 2\n\n[default-disabled.groups]\n\n[[default-disabled.groups.items]]\nx = {deep}\n"
        ),
    ] {
        let document = read(&text, Format::Toml);
        assert_eq!(write(&document, Format::Toml, 1000), text);
        for width in [1, 120] {
            assert_reformats(&document, Format::Toml, width, &text);
        }
    }
}
