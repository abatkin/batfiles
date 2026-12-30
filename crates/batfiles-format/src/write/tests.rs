use super::*;
use crate::document::Content;

pub(crate) const FORMATS: [Format; 2] = [Format::Native, Format::Toml];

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
pub(crate) fn written_both(document: &Document, width: usize) -> [Document; 2] {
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
pub(crate) fn assert_round_trips(document: &Document, width: usize, what: &str) {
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
pub(crate) fn assert_reformats(document: &Document, format: Format, width: usize, what: &str) {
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
            FieldPath::default().key("actions").index(1),
            "type",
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
    let text = "[actions]\na: symlink a ~/a colour=red\na: run x trigger.nope=[1, 2]\n";
    assert_reformats(&read(text, Format::Native), Format::Native, 120, text);
}
