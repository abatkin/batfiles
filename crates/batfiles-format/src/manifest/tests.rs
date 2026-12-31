pub(crate) mod generated;

use crate::document::{Content, Document, Line, Table, Value};
use crate::path::{FieldPath, Part};
use crate::syntax::SyntaxError;

fn read_manifest(text: &str) -> Document {
    Document::from_manifest(text)
        .unwrap_or_else(|error| panic!("{} at {:?}\n{text}", error.message, error.span))
}

fn refused(text: &str) -> SyntaxError {
    match Document::from_manifest(text) {
        Ok(document) => panic!("{text}\nis read as {}", said(&document)),
        Err(error) => error,
    }
}

/// What a value holds, without its comments and places.
pub(crate) fn content(value: &Value) -> String {
    match &value.content {
        Content::String(text) => format!("{text:?}"),
        Content::List(list) => {
            let items: Vec<String> = list.items.iter().map(content).collect();
            format!("[{}]", items.join(", "))
        }
        Content::Table(inner) => fields(inner),
        Content::Data(data) => fields(&data.table),
        other => format!("{other:?}"),
    }
}

pub(crate) fn fields(table: &Table) -> String {
    let fields: Vec<String> = table
        .entries
        .iter()
        .map(|entry| format!("{:?} = {}", entry.key, content(&entry.value)))
        .collect();
    format!("{{{}}}", fields.join(", "))
}

/// What a document holds, without its comments and places.
fn said(document: &Document) -> String {
    fields(&document.sections)
}

/// Check that a manifest's sections, records, and fields are the values that `data` spells out.
fn assert_says(manifest: &str, data: &str) {
    let expected =
        Document::from_data_toml(data).unwrap_or_else(|error| panic!("{}\n{data}", error.message));
    assert_eq!(
        said(&read_manifest(manifest)),
        said(&expected),
        "{manifest}"
    );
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

/// The value at `written` in the document `text` holds.
fn at(text: &str, written: &str) -> Value {
    read_manifest(text)
        .get_mut(&path(written))
        .unwrap_or_else(|| panic!("nothing at {written}\n{text}"))
        .clone()
}

/// The text `words` says after `[vars]\na: `, as the document holds it.
fn template(words: &str) -> String {
    match at(&format!("[vars]\na: {words}\n"), "vars.a.value").content {
        Content::String(text) => text,
        other => panic!("{words} is read as {other:?}"),
    }
}

/// The source of a symlink, which is not a template, as the document holds it.
fn literal(words: &str) -> String {
    match at(
        &format!("[actions]\n- symlink {words} ~/a\n"),
        "actions.0.source",
    )
    .content
    {
        Content::String(text) => text,
        other => panic!("{words} is read as {other:?}"),
    }
}

/// What `assignment` alone in an `edit-config` block says.
fn assigned(assignment: &str) -> String {
    let text = format!("[actions]\n- edit-config ~/a {{\n  {assignment}\n}}\n");
    content(&at(&text, "actions.0.values.0"))
}

fn comment(text: &str) -> Line {
    Line::Comment(text.to_owned())
}

#[test]
fn every_section_is_read_as_its_records() {
    assert_says(
        r#"[remotes]
mise:      file    release=jdx/mise executable=true
fzf:       archive release.repo=junegunn/fzf release.tag=v0.65.2 executable=fzf
corporate: git     https://git.example.com/dotfiles.git ref=main when=work allow-commands=true

[actions]
mise:         symlink     @mise                  ~/.local/bin/mise
mise-install: run         [~/.local/bin/mise, install] trigger.after=@mise
rcfiles:      symlink-dir files                  ~ dot-prefix=true exclude=README.md
-             create-dir  ~/.cache/my-tools when="facts.os == 'linux'"
create-dir ~/a
tools: run "make install"
  cwd=~/src/tools
  env.PREFIX=${env.HOME}/.local
  env.PATH=${env.HOME}/.local/bin:${env.PATH}
  allow-failure=true

corp: include-remote corporate
  when=work
  install-groups=[shell, editor]
  vars.profile=work
  data.packages=["git", "curl"] data.port=8080
  pass-data=[models]
reload: run "tmux source-file ~/.tmux.conf" trigger.after=[corp, @mise]

[vars]
work:    false
is_mac:  ${facts.os == 'macos'}
email:   command=[git, config, user.email] cache=1d
has_op:  command="command -v op >/dev/null" capture=status
editor: {
  code when="facts.os == 'macos'"
  command=[which, vi]
    cache=1h
  vim
}

[forges]
corp: https://ghe.example.com https://ghe.example.com/api/v3 credentials=git

[default-disabled]
action corp.zshrc
group  gui
action gui-app unless="facts.os == 'macos'"

[data]
models = ["model-a", 1.5]
[data.ports]
web = 8080
"#,
        r#"
remotes.mise = { type = "file", release = "jdx/mise", executable = true }
remotes.fzf = { type = "archive", release = { repo = "junegunn/fzf", tag = "v0.65.2" }, executable = "fzf" }
remotes.corporate = { type = "git", url = "https://git.example.com/dotfiles.git", ref = "main", when = "work", allow-commands = true }
actions = [
  { id = "mise", type = "symlink", source = "@mise", dest = "~/.local/bin/mise" },
  { id = "mise-install", type = "run", command = ["~/.local/bin/mise", "install"], trigger = { after = "@mise" } },
  { id = "rcfiles", type = "symlink-dir", source-dir = "files", dest-dir = "~", dot-prefix = true, exclude = "README.md" },
  { type = "create-dir", dest = "~/.cache/my-tools", when = "facts.os == 'linux'" },
  { type = "create-dir", dest = "~/a" },
  { id = "tools", type = "run", command = "make install", cwd = "~/src/tools", env = { PREFIX = "${env.HOME}/.local", PATH = "${env.HOME}/.local/bin:${env.PATH}" }, allow-failure = true },
  { id = "corp", type = "include-remote", remote = "corporate", when = "work", install-groups = ["shell", "editor"], vars = { profile = "work" }, data = { packages = ["git", "curl"], port = 8080 }, pass-data = ["models"] },
  { id = "reload", type = "run", command = "tmux source-file ~/.tmux.conf", trigger = { after = ["corp", "@mise"] } },
]
vars.work = { value = "false" }
vars.is_mac = { value = "${facts.os == 'macos'}" }
vars.email = { command = ["git", "config", "user.email"], cache = "1d" }
vars.has_op = { command = "command -v op >/dev/null", capture = "status" }
vars.editor = { cases = [
  { value = "code", when = "facts.os == 'macos'" },
  { command = ["which", "vi"], cache = "1h" },
  { value = "vim" },
] }
forges.corp = { origin = "https://ghe.example.com", api = "https://ghe.example.com/api/v3", credentials = "git" }
default-disabled = [
  { type = "action", id = "corp.zshrc" },
  { type = "group", id = "gui" },
  { type = "action", id = "gui-app", unless = "facts.os == 'macos'" },
]
data.models = ["model-a", 1.5]
data.ports = { web = 8080 }
"#,
    );
}

#[test]
fn space_and_line_endings_mean_nothing() {
    let text = "[vars]\na: {\n  x when=b # one\n  # two\n  y\n}\n\n[actions]\n- run [a,\n  b]\n  cwd=~\n\
                [data]\na = 1\n";
    let expected = said(&read_manifest(text));
    assert_eq!(said(&read_manifest(&text.replace('\n', "\r\n"))), expected);
    assert_eq!(said(&read_manifest(&format!("\u{feff}{text}"))), expected);
    let spaced = text
        .replace("  x when=b", "\t x  \t when=b  ")
        .replace("  y", "\t y ")
        .replace("[a,", "[ \t a ,");
    assert_eq!(said(&read_manifest(&spaced)), expected);
    assert_eq!(said(&read_manifest(text.trim_end())), expected);
    assert_eq!(said(&read_manifest("")), "{}");
    assert_eq!(said(&read_manifest("\u{feff}# only this")), "{}");
}

#[test]
fn quotes_decide_what_is_text() {
    assert_says(
        r#"[vars]
label:   'command=whoami'         # The text command=whoami
user:    command=whoami           # Run whoami
list:    command=[whoami]
home:    '${env.HOME}/projects'
expand:  '~'
work:    false
quoted:  'false'
cases: {
  'command=whoami' when='a = b'
  command='a=b'
  "when=x"
}
[actions]
example: symlink 'files/${name}' ~/example
shell:   run 'echo ${HOME}'
"#,
        r"
vars.label = { value = 'command=whoami' }
vars.user = { command = 'whoami' }
vars.list = { command = ['whoami'] }
vars.home = { value = '$${env.HOME}/projects' }
vars.expand = { value = '~' }
vars.work = { value = 'false' }
vars.quoted = { value = 'false' }
vars.cases = { cases = [
  { value = 'command=whoami', when = 'a = b' },
  { command = 'a=b' },
  { value = 'when=x' },
] }
[[actions]]
id = 'example'
type = 'symlink'
source = 'files/${name}'
dest = '~/example'
[[actions]]
id = 'shell'
type = 'run'
command = 'echo $${HOME}'
",
    );
    assert_eq!(template(r"C:\tools"), r"C:\tools");
    assert_eq!(template(r#""C:\\tools\t""#), "C:\\tools\t");
    assert_eq!(template(r"'C:\tools\t'"), r"C:\tools\t");
    assert_eq!(template("'''it's'''"), "it's");
    assert_eq!(template("\"\"\"\na \\\n   b\n  c\"\"\""), "a b\n  c");
    assert_eq!(template(r#""""a""""""#), "a\"\"");
    assert_eq!(template(r#""""#), "");
    assert_eq!(template(r#""\u00e9\x41\U0001F600\e""#), "éA😀\u{1b}");
    assert_eq!(literal("a#b=c{d}"), "a#b=c{d}");
}

/// In a template, a literal `${` is escaped as it is in TOML. Elsewhere nothing is.
#[test]
fn placeholders_are_literal_in_single_quotes_and_after_a_dollar() {
    for (words, in_template, elsewhere) in [
        ("'${x}'", "$${x}", "${x}"),
        ("\"$${x}\"", "$${x}", "${x}"),
        ("$${x}", "$${x}", "${x}"),
        ("'$${x}'", "$$${x}", "$${x}"),
        ("\"$$${x}\"", "$$${x}", "$${x}"),
        ("$$${x}", "$$${x}", "$${x}"),
        ("'${'", "$${", "${"),
        ("\"$${\"", "$${", "${"),
        ("$${", "$${", "${"),
        ("'${x}${'", "$${x}$${", "${x}${"),
        ("\"\\u0024${x}\"", "$${x}", "${x}"),
        (
            "\"Sam's $${workspaceFolder}\"",
            "Sam's $${workspaceFolder}",
            "Sam's ${workspaceFolder}",
        ),
        ("$x{}$", "$x{}$", "$x{}$"),
    ] {
        assert_eq!(template(words), in_template, "{words}");
        assert_eq!(literal(words), elsewhere, "{words}");
        let list = format!("[actions]\n- run [{words}, b]\n");
        let expected = format!("{:?}", [in_template, "b"]);
        assert_eq!(content(&at(&list, "actions.0.command")), expected);
        let list = format!("[actions]\n- copy a b exclude=[{words}]\n");
        let expected = format!("{:?}", [elsewhere]);
        assert_eq!(content(&at(&list, "actions.0.exclude")), expected);
    }
    assert_eq!(
        template(r#""${env.HOME}/\"$${x}\"/${vars["a"]}""#.replace(r#""a""#, "'a'").as_str()),
        r#"${env.HOME}/"$${x}"/${vars['a']}"#
    );
}

#[test]
fn an_interpolation_is_one_unit_wherever_its_expression_ends() {
    for words in [
        "~/${data.paths[\"notes\"]}/today",
        "${x // note}",
        "${'//}'}",
        "${{'a': ['}', \"]\"]}['a'][0]}",
        "a${x}b${ y }c$${z",
        "${facts.os == 'macos' && x != ''}",
        "${[\n\"a\",\n 'b'\n][0]}/c",
    ] {
        assert_eq!(template(words), words);
        let text = format!("[actions]\n- run a cwd={words} group=b\n");
        assert_eq!(content(&at(&text, "actions.0.cwd")), format!("{words:?}"));
        assert_eq!(content(&at(&text, "actions.0.group")), "\"b\"");
        let text = format!("[actions]\n- run [{words}, b]\n");
        let expected = format!("{:?}", [words, "b"]);
        assert_eq!(content(&at(&text, "actions.0.command")), expected);
    }

    let text =
        "[actions]\n- create-dir ~/${data.paths[\"notes\"]}/today group=work # ${unfinished\n";
    let action = at(text, "actions.0");
    assert_eq!(
        content(&action),
        r#"{"type" = "create-dir", "dest" = "~/${data.paths[\"notes\"]}/today", "group" = "work"}"#
    );
    assert_eq!(action.comments.beside.as_deref(), Some("# ${unfinished"));
}

#[test]
fn an_edit_config_block_says_what_each_value_comes_from() {
    for (assignment, expected) in [
        (
            "models = ${data.models}",
            r#"{"path" = ["models"], "expression" = "data.models"}"#,
        ),
        (
            r#"line.command = "bash ${env.HOME}/line.sh""#,
            r#"{"path" = ["line", "command"], "template" = "bash ${env.HOME}/line.sh"}"#,
        ),
        (
            "workspace = '${workspaceFolder}'",
            r#"{"path" = ["workspace"], "value" = "${workspaceFolder}"}"#,
        ),
        (r#"a = "$${x}""#, r#"{"path" = ["a"], "value" = "${x}"}"#),
        (r"a = '$${x}'", r#"{"path" = ["a"], "value" = "$${x}"}"#),
        (
            r#"a = "$${x} ${y}""#,
            r#"{"path" = ["a"], "template" = "$${x} ${y}"}"#,
        ),
        (
            "patterns = ['${foo}', \"$${bar}\", '$${x}']",
            r#"{"path" = ["patterns"], "value" = ["${foo}", "${bar}", "$${x}"]}"#,
        ),
        (
            r#"editor = { root = '${w}', "a.b" = [{ c = "\t$${d}" }] }"#,
            r#"{"path" = ["editor"], "value" = {"root" = "${w}", "a.b" = [{"c" = "\t${d}"}]}}"#,
        ),
        (
            "a.\"b.c\".'d' = 3 # x",
            r#"{"path" = ["a", "b.c", "d"], "value" = Integer(3)}"#,
        ),
        ("a=true", r#"{"path" = ["a"], "value" = Boolean(true)}"#),
        ("a = 1.5", r#"{"path" = ["a"], "value" = Float(1.5)}"#),
        (
            "a = ${ {'}': [1]} // x} # y",
            r#"{"path" = ["a"], "expression" = "{'}': [1]} // x"}"#,
        ),
        (
            "a = ${[\n{\"b\": env.HOME + \"/c\"},\n]}",
            r#"{"path" = ["a"], "expression" = "[\n{\"b\": env.HOME + \"/c\"},\n]"}"#,
        ),
        (
            "a = [ # x\n 1,\n]",
            r#"{"path" = ["a"], "value" = [Integer(1)]}"#,
        ),
        (
            "a = '''\n${x}\n}'''",
            r#"{"path" = ["a"], "value" = "${x}\n}"}"#,
        ),
    ] {
        assert_eq!(assigned(assignment), expected, "{assignment}");
    }
}

#[test]
fn an_edit_config_block_keeps_repeated_and_overlapping_paths_in_order() {
    let text = "[actions]\n- edit-config ~/a {\n  b.c = 1\n  a = 2\n  b = {}\n  b.c = 3\n}\n";
    assert_eq!(
        content(&at(text, "actions.0.values")),
        "[{\"path\" = [\"b\", \"c\"], \"value\" = Integer(1)}, \
         {\"path\" = [\"a\"], \"value\" = Integer(2)}, \
         {\"path\" = [\"b\"], \"value\" = {}}, \
         {\"path\" = [\"b\", \"c\"], \"value\" = Integer(3)}]"
    );
    let document = read_manifest(text);
    let written = |field: &str| &text[document.span(&path(field), Part::Value)];
    assert_eq!(written("actions.0.values.0"), "b.c =");
    assert_eq!(written("actions.0.values.0.path"), "b.c");
    assert_eq!(written("actions.0.values.0.path.1"), "c");
    assert_eq!(written("actions.0.values.3.value"), "3");
}

/// Data is TOML at any depth, and `$${` in it is three characters.
#[test]
fn data_is_never_interpolated_or_unescaped() {
    for value in [
        r#""${env.HOME}""#,
        "'${env.HOME}'",
        r#""$${env.HOME}""#,
        "'$${env.HOME}'",
        r#"{ a = ["${x", '$${x}', "\t"], b = 8080 }"#,
        "'''\n[actions]\n'''",
        "8080",
        "\"8080\"",
        "1979-05-27",
        "[\n 1, # x\n 2\n]",
    ] {
        let toml = Document::from_data_toml(&format!("[data]\na = {value}\n"));
        let expected = said(&toml.expect(value));
        let section = read_manifest(&format!("[data]\na = {value}\n\n[vars]\n"));
        assert_eq!(
            said(&section),
            format!("{}, \"vars\" = {{}}}}", &expected[..expected.len() - 1])
        );
        let inclusion = format!("[actions]\n- include-remote b data.a={value} data.\"x.y\".z=1\n");
        let inclusion = content(&at(&inclusion, "actions.0"));
        let data = &expected["{\"data\" = {".len()..expected.len() - 2];
        assert_eq!(
            inclusion,
            format!(
                "{{\"type\" = \"include-remote\", \"remote\" = \"b\", \"data\" = {{{data}, \
                 \"x.y\" = {{\"z\" = Integer(1)}}}}}}"
            )
        );
    }
}

/// The path is a list, so how long it is does not depend on what is assigned to it.
#[test]
fn an_assigned_path_can_be_long_whatever_its_value() {
    let path = vec!["x"; 81].join(".");
    for (value, field, expected) in [
        ("'one'", "value", "\"one\""),
        ("\"${one}\"", "template", "\"${one}\""),
        ("${1}", "expression", "\"1\""),
        ("1", "value", "Integer(1)"),
        ("[1]", "value", "[Integer(1)]"),
        ("{ y.z = 1 }", "value", "{\"y\" = {\"z\" = Integer(1)}}"),
    ] {
        let text = format!("[actions]\nedit-config ~/x.json {{\n  {path} = {value}\n}}\n");
        let assignment = at(&text, "actions.0.values.0");
        let table = assignment.content.as_table().expect("a table");
        let read = |key: &str| &table.entry(key).expect(key).value;
        assert_eq!(content(read(field)), expected);
        assert_eq!(
            content(read("path")),
            format!("[{}]", vec!["\"x\""; 81].join(", "))
        );
        let span = read(field).span.clone().expect("a place");
        assert!(value.contains(&text[span.clone()]), "{value}: {span:?}");
        assert!(!text[span].is_empty(), "{value}");
    }
    let text = format!("[actions]\nedit-config ~/x.json {{\n  {path} = [1, oops]\n}}\n");
    assert_eq!(
        refused(&text).span.start,
        text.find("oops").expect("written")
    );
}

#[test]
fn data_can_start_with_any_of_its_headers() {
    for (text, expected) in [
        ("[data]\na = 1\n", r#"{"data" = {"a" = Integer(1)}}"#),
        (
            "[data.a]\nb = 1\n[data]\nc = 2\n",
            r#"{"data" = {"a" = {"b" = Integer(1)}, "c" = Integer(2)}}"#,
        ),
        (
            "[[data.a]]\nb = 1\n[[data.a]]\nb = 2\n[data.a.c]\n",
            r#"{"data" = {"a" = [{"b" = Integer(1)}, {"b" = Integer(2), "c" = {}}]}}"#,
        ),
        (
            "[data.\"b c\"]\n\"d.e\" = 1\n[[data.'actions']]\n",
            r#"{"data" = {"b c" = {"d.e" = Integer(1)}, "actions" = [{}]}}"#,
        ),
        (
            "[data]\na = \"\"\"\n[actions]\n\"\"\" # x\nb = [\n['actions']\n]\n[vars]\nc: d\n",
            r#"{"data" = {"a" = "[actions]\n", "b" = [["actions"]]}, "vars" = {"c" = {"value" = "d"}}}"#,
        ),
        (
            "[ data ] # x\n[actions] # y\n",
            r#"{"data" = {}, "actions" = []}"#,
        ),
    ] {
        assert_eq!(said(&read_manifest(text)), expected, "{text}");
    }
    let document = read_manifest(
        "[vars]\n\n# about data\n[data] # beside\na = 1\n# last\n\n# vars\n[actions]\n",
    );
    let data = &document.sections.get("data").expect("data").content;
    let Content::Data(data) = data else {
        panic!("{data:?}");
    };
    assert_eq!(data.text(), "\n# about data\n[data] # beside\na = 1\n");
    let actions = document.sections.get("actions").expect("actions");
    let above = [comment("# last"), Line::Blank, comment("# vars")];
    assert_eq!(actions.comments.above, above);
}

#[test]
fn a_quoted_part_of_a_key_is_one_field() {
    let text = "[actions]\n- run a env.\"A.B\"=1 env.A.B=2 env.'C D'=3\n";
    assert_eq!(
        content(&at(text, "actions.0.env")),
        r#"{"A.B" = "1", "A" = {"B" = "2"}, "C D" = "3"}"#
    );
}

#[test]
fn comments_and_blank_lines_stay_with_what_they_are_written_by() {
    let text = "\
# actions
[actions] # beside actions
# first

# second
a: # beside a
  # above type
  run
  # above command
  [ # in the list
    # above x
    x, # beside x

    # end of list
  ] # beside command
  # above cwd
  cwd=~ # beside cwd
  # end of a
# not a's

b: symlink c d # beside b
[vars]
c: { # beside c
  # above case
  d when=e # beside case

  # end of block
} # beside block
f:
  # above g
  g # beside g
[default-disabled]
action h # beside h
# end
";
    let above = |field: &str| at(text, field).comments.above;
    let beside = |field: &str| at(text, field).comments.beside;
    assert_eq!(above("actions"), [comment("# actions")]);
    assert_eq!(beside("actions").as_deref(), Some("# beside actions"));
    let first = [comment("# first"), Line::Blank, comment("# second")];
    assert_eq!(above("actions.0"), first);
    assert_eq!(beside("actions.0").as_deref(), Some("# beside a"));
    assert_eq!(above("actions.0.type"), [comment("# above type")]);
    assert_eq!(above("actions.0.command"), [comment("# above command")]);
    let command = at(text, "actions.0.command");
    assert_eq!(command.comments.beside.as_deref(), Some("# beside command"));
    let list = command.content.as_list().expect("a list");
    assert_eq!(list.closing, [Line::Blank, comment("# end of list")]);
    let x = [comment("# in the list"), comment("# above x")];
    assert_eq!(list.items[0].comments.above, x);
    assert_eq!(list.items[0].comments.beside.as_deref(), Some("# beside x"));
    assert_eq!(above("actions.0.cwd"), [comment("# above cwd")]);
    assert_eq!(beside("actions.0.cwd").as_deref(), Some("# beside cwd"));
    let a = at(text, "actions.0").content;
    let closing = &a.as_table().expect("a table").closing;
    assert_eq!(closing, &[comment("# end of a")]);
    assert_eq!(above("actions.1"), [comment("# not a's"), Line::Blank]);
    assert_eq!(beside("actions.1").as_deref(), Some("# beside b"));

    assert_eq!(beside("vars.c").as_deref(), Some("# beside c"));
    assert_eq!(above("vars.c.cases.0"), [comment("# above case")]);
    assert_eq!(beside("vars.c.cases.0").as_deref(), Some("# beside case"));
    let cases = at(text, "vars.c.cases");
    assert_eq!(cases.comments.beside.as_deref(), Some("# beside block"));
    let closing = &cases.content.as_list().expect("a list").closing;
    assert_eq!(closing, &[Line::Blank, comment("# end of block")]);
    assert_eq!(above("vars.f.value"), [comment("# above g")]);
    assert_eq!(beside("vars.f.value").as_deref(), Some("# beside g"));

    assert_eq!(beside("default-disabled.0").as_deref(), Some("# beside h"));
    assert_eq!(read_manifest(text).sections.closing, [comment("# end")]);
}

#[test]
fn a_field_is_located_by_its_path() {
    let text = "[actions]\na: copy é [b,\n  'c d'] trigger.after=[x, \"y\"]\n[vars]\nf: g\nh: {\n  i when=j\n}\n\
                [default-disabled]\ngroup k when=l\n[data]\nm = [1, 2]\n";
    let document = read_manifest(text);
    for (field, key, value) in [
        ("actions.0", "a: copy", "a: copy"),
        ("actions.0.id", "a", "a"),
        ("actions.0.type", "copy", "copy"),
        ("actions.0.source", "é", "é"),
        ("actions.0.dest", "[b,\n  'c d']", "[b,\n  'c d']"),
        ("actions.0.dest.1", "'c d'", "'c d'"),
        ("actions.0.trigger", "trigger", "trigger.after=[x, \"y\"]"),
        ("actions.0.trigger.after", "after", "[x, \"y\"]"),
        ("actions.0.trigger.after.1", "\"y\"", "\"y\""),
        ("actions.0.group", "a: copy", "a: copy"),
        ("vars.f", "f", "f"),
        ("vars.f.value", "g", "g"),
        ("vars.h", "h", "h"),
        ("vars.h.cases.0", "i", "i"),
        ("vars.h.cases.0.when", "when", "j"),
        ("default-disabled.0", "group", "group"),
        ("default-disabled.0.when", "when", "l"),
        ("data.m", "m", "[1, 2]"),
        ("data.m.1", "2", "2"),
    ] {
        let written = |part| &text[document.span(&path(field), part)];
        assert_eq!(
            (written(Part::Key), written(Part::Value)),
            (key, value),
            "{field}"
        );
    }
}

/// The text an error points to is between the first pair of `«»`, and what it calls the first of
/// two is between the second.
#[test]
fn errors_say_what_to_write_instead_and_point_to_it() {
    let mut wrong = Vec::new();
    for (marked, message) in [
        // Data outside its section.
        (
            "«data.port =» 8080\n",
            "write `[data]`, and on a line below it `port = 8080`",
        ),
        (
            "«data =» { port = 8080 }\n",
            "write `[data]`, and on a line below it `port = 8080`",
        ),
        (
            "[vars]\na: b\n«data.a.b =» [1]\n",
            "on a line below it `a.b = [1]`",
        ),
        (
            "[actions]\n«data =» {}\n",
            "on a line below it `port = 8080`",
        ),
        // TOML where a record goes.
        ("«work =» 'x'\n", "start a section first"),
        ("[vars]\n«work =» 'x'\n", "`[vars]` takes `work: value`"),
        (
            "«[[actions]]»\n",
            "write `[actions]` once, and below it a line for each action",
        ),
        (
            "«[vars.name]»\n",
            "write `[vars]` once, and below it `name: value`",
        ),
        ("«[remotes.a]»\n", "below it `a: git <url>`"),
        (
            "[actions]\n- copy a b «trigger =» once\n",
            "write `trigger=<value>`",
        ),
        (
            "[actions]\n- copy a b trigger=«{» after = 'x' }\n",
            "as `trigger.<field>=<value>`",
        ),
        (
            "[actions]\n- copy «{path='x'}» b\n",
            "`source` is written as text",
        ),
        ("[actions]\n- run [«{» a = 1 }]\n", "no TOML tables"),
        (
            "[actions]\n- copy «source=»a b\n",
            "`copy` starts with `source` then `dest`",
        ),
        ("[actions]\n- «type=copy» a b\n", "is not an action type"),
        // Indentation.
        ("[vars]\n  «a:» b\n", "indented by mistake?"),
        ("[vars]\na: b\n  «c:» d\n", "indented by mistake?"),
        (
            "[actions]\n- copy a b\n  «-» copy c d\n",
            "indented by mistake?",
        ),
        ("[vars]\na: b\n  «[actions]»\n", "indented by mistake?"),
        ("[data]\na = 1\n  «[actions]»\n", "indented by mistake?"),
        (
            "[actions]\n- copy a b\n«trigger=»once\n",
            "missing its indentation?",
        ),
        (
            "[actions]\n«- copy» a\n~/b\n",
            "is the next line missing its indentation?",
        ),
        ("[remotes]\na: git b\n«main»\n", "missing its indentation?"),
        (
            "[default-disabled]\naction a\n«when=»b\n",
            "missing its indentation?",
        ),
        (
            "[vars]\n«a»:\nb\n",
            "is the next line missing its indentation?",
        ),
        (
            "[vars]\na: {\n  b when=c\n    «d»\n}\n",
            "every case is indented as far as the first",
        ),
        (
            "[vars]\na: {\n    b when=c\n  «d»\n}\n",
            "every case is indented as far as the first",
        ),
        ("[vars]\na: {\n  b\n  «when=c»\n}\n", "indented further"),
        ("[vars]\na: «{»\n  b\n«c:» d\n", "close the block with `}`"),
        ("[actions]\n- run «[»a,\n«b]»\n", "close the list with `]`"),
        // Values that need quotes or brackets.
        (
            "[actions]\n- copy a b exclude=a«,»b\n",
            "as in `exclude=[a, b]`",
        ),
        ("[actions]\n- run a«,»b\n", "as in `[a, b]`"),
        (
            "[actions]\n- copy a b when=facts.os «==» 'macos' group=x\n",
            "as in `when=\"facts.os == 'macos'\"`",
        ),
        ("[actions]\n- run a cwd=b «\"c\"»\n", "as in `cwd=\"...\"`"),
        (
            "[actions]\n- run make «install»\n",
            "one value too many: `run` takes `command`",
        ),
        (
            "[actions]\n- run a cwd='b' «c»\n",
            "goes before the first `key=value`",
        ),
        ("[vars]\na: it«'»s\n", "needs quotes around all of it"),
        ("[vars]\na: 'b'«c»\n", "put a space before this"),
        ("[vars]\na: «]»\n", "needs quotes"),
        (
            "[vars]\na: «b=»c\n",
            "if this is the value, put it in quotes",
        ),
        ("[vars]\na: b «cache»=1h\n", "already has a value"),
        (
            "[actions]\n- run [a «b]»\n",
            "an item with a space in it needs quotes",
        ),
        (
            "[actions]\n- run [a«[»1]]\n",
            "square brackets in it needs quotes",
        ),
        (
            "[actions]\n- run [a,«,»b]\n",
            "write `\"\"` for an empty item",
        ),
        ("[actions]\n- run a «cwd=»\n", "`\"\"` for an empty one"),
        // Types and positions.
        (
            "[actions]\n- «copyy» a b\n",
            "one of `symlink`, `symlink-dir`, `create-dir`, `copy`",
        ),
        ("[actions]\n«a:copy» a b\n", "ends with a colon and a space"),
        (
            "[remotes]\na: «https://x»\n",
            "one of `git`, `file`, `archive`",
        ),
        ("[actions]\n«a»:\n", "this needs an action type"),
        (
            "[actions]\n- copy a b «c»\n",
            "one value too many: `copy` takes `source` then `dest`",
        ),
        (
            "[remotes]\na: file «b»\n",
            "`file` takes no value without a key",
        ),
        (
            "[actions]\n«- copy»\n",
            "`source` is missing: `copy` needs `source` then `dest`",
        ),
        (
            "[forges]\n«a»: b\n",
            "`api` is missing: a forge needs `origin` then `api`",
        ),
        ("[default-disabled]\n«action»\n", "`id` is missing"),
        ("[default-disabled]\n«a»\n", "`action <id>` or `group <id>`"),
        (
            "[actions]\n- edit-config ~/a «values=»1\n",
            "written as a block of lines",
        ),
        ("[actions]\n«- edit-config» ~/a\n", "needs a block"),
        (
            "[actions]\n- edit-config ~/a { «b» = 1 }\n",
            "starts on the line after its `{`",
        ),
        (
            "[actions]\n- edit-config ~/a {\n} «group=b»\n",
            "an attribute goes before the `{`",
        ),
        ("[actions]\n- copy a b «{»\n}\n", "`copy` takes no block"),
        // Interpolation.
        (
            "[actions]\n- symlink a«${»b} c\n",
            "in single quotes, or write `$${`",
        ),
        (
            "[actions]\n- copy a b exclude=[\"\\\"«${»b}\"]\n",
            "in single quotes, or write `$${`",
        ),
        (
            "[vars]\na: é${1 + «*» 2}\n",
            "for text that is not an expression",
        ),
        (
            "[vars]\na: \"é\\\"\\u0041${1 + «*» 2}\"\n",
            "for text that is not an expression",
        ),
        (
            "[vars]\na: ${1 +\n 2\n «3»}\n",
            "for text that is not an expression",
        ),
        (
            "[vars]\na: \"\"\"\nb\\\n  c${1 +\n 2\n «3»}\"\"\"\n",
            "for text that is not an expression",
        ),
        ("[vars]\na: «${»x", "for text that is not an expression"),
        (
            "[vars]\na: \"«${»x\"\n",
            "for text that is not an expression",
        ),
        ("[actions]\n- edit-config ~/a {\n  b = ${x + «*»}\n}\n", ""),
        (
            "[actions]\n- edit-config ~/a {\n  b = [\"«${»x}\"]\n}\n",
            "in single quotes, or write `$${`",
        ),
        (
            "[actions]\n- edit-config ~/a {\n  b = [«${»x}]\n}\n",
            "make the whole value one",
        ),
        (
            "[actions]\n- edit-config ~/a {\n  b = ${x}«/c»\n}\n",
            "in double quotes",
        ),
        (
            "[actions]\n- edit-config ~/a {\n  b = «null»\n}\n",
            "there is no `null`",
        ),
        (
            "[actions]\n- edit-config ~/a {\n  «b = »\n}\n",
            "`\"\"` for empty text",
        ),
        (
            "[actions]\n- edit-config ~/a {\n  «b»\n}\n",
            "expected `key = value`",
        ),
        // Anything left open.
        ("[vars]\na: «\"»b\n", "never closed"),
        ("[vars]\na: «'''»b\n", "never closed"),
        ("[actions]\n- run «[»a,\n", "never closed"),
        ("[vars]\na: «{»\n  b\n", "never closed"),
        (
            "[actions]\n- edit-config ~/a {\n  b = «[»1,\n}\n",
            "never closed",
        ),
        (
            "[vars]\na: \"b«\\q»\"\n",
            "single quotes, which have no escapes",
        ),
        (
            "[vars]\na: b«\u{1}»c\n",
            "write it as `\\u0001` in double quotes",
        ),
        // What is written twice.
        ("[actions]\n- copy a b «group»=c «group»=d\n", ""),
        (
            "[«actions»]\n[«actions»]\n",
            "put all of `[actions]` in one place",
        ),
        ("[vars]\n«a»: b\n«a»: c\n", "`a` is already in `[vars]`"),
        (
            "[actions]\n- copy a b «trigger»=once\n  «trigger».after=x\n",
            "not both",
        ),
        (
            "[actions]\n- copy a b «trigger».after=x «trigger»=once\n",
            "not both",
        ),
        (
            "[actions]\n- include-remote a data.«b»={} data.«b».c=1\n",
            "",
        ),
        ("[data]\n«a» = 1\n«a» = 2\n", "duplicate key"),
        // Sections.
        ("«[data] x»\n", "on a line of its own"),
        ("[data]\na = 1\n«[actions] x»\n", "on a line of its own"),
        // The name of a section has no quotes, wherever the section is.
        (
            "«[\"actions\"]»\n- create-dir a\n[data]\na = 1\n",
            "as in `[actions]`",
        ),
        (
            "[data]\na = 1\n«[\"actions\"] # b»\n- create-dir a\n",
            "as in `[actions]`",
        ),
        (
            "[data]\na = [\n['actions']\n]\n«['actions']»\n",
            "as in `[actions]`",
        ),
        ("[data]\na = 1\n  «[ 'vars' ]»\n", "indented by mistake?"),
        ("«['data']»\na = 1\n", "as in `[data]`"),
        ("[data]\na = 1\n«[\"data\".b]»\n", "write `data`"),
        ("[data]\na = 1\n«[[actions]]»\n", "write `[actions]` once"),
        ("[data]\na = 1\n«[vars.name]»\n", "write `[vars]` once"),
        ("«[nope]»\n", "there is no `nope` section"),
        ("[data]\n[«nope»]\n", "written `[data.nope]`"),
        ("«-» copy a b\n", "a record goes in a section"),
    ] {
        let (text, marks) = unmarked(marked);
        let error = refused(&text);
        // Of two marked places, the first is what was written first.
        let place = [error.first, Some(error.span)];
        let place: Vec<_> = place.into_iter().flatten().collect();
        if place != marks || !error.message.contains(message) {
            wrong.push(format!("{marked}{place:?} {}", error.message));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// A rule for IDs that is a caller's own.
fn is_id(text: &str) -> bool {
    text.starts_with("p10")
}

fn clone_list(text: &str) -> Document {
    Document::from_clone_list(text, is_id)
        .unwrap_or_else(|error| panic!("{} at {:?}\n{text}", error.message, error.span))
}

/// What a clone list's entries hold.
fn listed(text: &str) -> String {
    said(&clone_list(text))
}

#[test]
fn a_clone_list_holds_records_with_no_header_or_type() {
    assert_eq!(
        listed(
            r#"# plugins
https://example.com/a.git#part # note
p10k: git@github.com:user/repo.git
  dest-name=powerlevel10k # beside
  when="facts.os == 'linux'"

-     C:\src\repo ref='${x}' unless=work
"$${a} \u00e9" dest-name=$${b} ref='$${c}'
"#
        ),
        "{\"entries\" = [\
         {\"repository\" = \"https://example.com/a.git#part\"}, \
         {\"id\" = \"p10k\", \"repository\" = \"git@github.com:user/repo.git\", \
         \"dest-name\" = \"powerlevel10k\", \"when\" = \"facts.os == 'linux'\"}, \
         {\"repository\" = \"C:\\\\src\\\\repo\", \"ref\" = \"${x}\", \"unless\" = \"work\"}, \
         {\"repository\" = \"${a} é\", \"dest-name\" = \"${b}\", \"ref\" = \"$${c}\"}]}"
    );
    assert_eq!(listed(""), "{\"entries\" = []}");
}

#[test]
fn a_dash_and_the_space_after_it_mean_nothing() {
    let plain = listed("a ref=b\nc\n");
    for text in [
        "- a ref=b\n-   c\n",
        "-\n  a\n  ref=b\n- c",
        "\u{feff}- a\r\n\tref=b\r\nc\r\n",
    ] {
        assert_eq!(listed(text), plain, "{text:?}");
    }
}

#[test]
fn a_clone_list_keeps_its_comments_and_blank_lines() {
    let mut document = clone_list("# top\n\na: b # beside\n  # own\n\n# end\n");
    let entry = document.get_mut(&path("entries.0")).expect("an entry");
    assert_eq!(entry.comments.above, [comment("# top"), Line::Blank]);
    assert_eq!(entry.comments.beside.as_deref(), Some("# beside"));
    let table = entry.content.as_table().expect("a table");
    assert_eq!(table.closing, [comment("# own")]);
    assert_eq!(document.sections.closing, [Line::Blank, comment("# end")]);
}

#[test]
fn a_clone_list_line_with_the_wrong_indentation_is_refused_or_means_the_same() {
    let text = "a: b ref=c\n# note\nd:\n  e\n  ref=f\n- g\n  dest-name=h\n-\n  i when=j\nk\n";
    let lines: Vec<&str> = text.lines().collect();
    let expected = listed(text);
    for changed in 0..lines.len() {
        for indent in ["", " ", "    ", "\t"] {
            let mut lines: Vec<String> = lines.iter().map(|line| (*line).to_owned()).collect();
            lines[changed] = format!("{indent}{}", lines[changed].trim_start());
            let text = lines.join("\n");
            if let Ok(document) = Document::from_clone_list(&text, is_id) {
                assert_eq!(said(&document), expected, "{text}");
            }
        }
    }
}

#[test]
fn clone_list_errors_say_what_to_write_instead_and_point_to_it() {
    let mut wrong = Vec::new();
    for (marked, message) in [
        // An ID that is not a label.
        (
            "https://e.example/a «id=»p10k\n",
            "`p10k: https://e.example/a`",
        ),
        ("'my repo' ref=b\n  «id =» \"a.b\"\n", "`<id>: 'my repo'`"),
        ("a: b «id=»\n", "`<id>: b`"),
        ("«id=»p10k https://e.example/a\n", "`p10k: <repository>`"),
        ("'' «id=»[a]\n", "`<id>: <repository>`"),
        // Values.
        ("«a»:\n", "`repository` is missing"),
        ("«-»\na\n", "is the next line missing its indentation?"),
        (
            "a «b»\n",
            "one value too many: a clone-list entry takes `repository`",
        ),
        ("a ref=b «c»\n", "as in `ref=\"b c\"`"),
        ("a ref=\"b\" «c»\n", "goes before the first `key=value`"),
        (
            "a «repository=»b\n",
            "`repository` is written without a key",
        ),
        ("a «ref=»\n", "write it right after the `=`"),
        ("a «ref =» b\n", "write `ref=<value>`"),
        ("a «ref»=b «ref»=c\n", "`ref` is written twice"),
        ("a «{»\n", "takes no block"),
        ("a ref=«'»b\n", "this quote is never closed"),
        // One value, and never a list or a table.
        (
            "foo.git ref=a«,»b when=c\n",
            "`ref` takes one value: a value with a comma in it needs quotes, as in `ref=\"a,b\"`",
        ),
        ("a ref=b«,»\\c\n", "as in `ref=\"...\"`"),
        (
            "a«,»b\n",
            "`repository` takes one value: a value with a comma in it needs quotes, as in `\"a,b\"`",
        ),
        (
            "a ref=«{b}»\n",
            "`ref` takes one value: a value that starts with `{` needs quotes, as in `ref=\"{b}\"`",
        ),
        ("«{a}»\n", "as in `\"{a}\"`"),
        ("a ref=«{» b = 1 }\n", "as in `ref=\"...\"`"),
        ("a ref=b«,» c\n", "as in `ref=\"...\"`"),
        ("a ref=\"b«\\q»\"\n", "not an escape"),
        (
            "a ref=\"b«\u{7}»\"\n",
            "the control character U+0007 cannot be in the text: write it as `\\u0007`",
        ),
        (
            "a\n  dest-name=\"b«\0»\"\n",
            "U+0000 cannot be in a clone list: remove it",
        ),
        // Interpolation.
        ("«${»x}\n", "put the text in single quotes"),
        ("a dest-name=x«${»y}\n", "put the text in single quotes"),
        ("a ref=\"é \\\" «${»y}\"\n", "put the text in single quotes"),
        // Indentation.
        ("  «a»\n", "a clone-list entry starts at the left margin"),
        ("a\n  «b:» c\n", "an entry starts at the left margin"),
        ("a ref=x\n  «b»\n", "an entry starts at the left margin"),
        ("a\n«ref=»b\n", "missing its indentation?"),
    ] {
        let (text, marks) = unmarked(marked);
        let Err(error) = Document::from_clone_list(&text, is_id) else {
            wrong.push(format!("{marked}is read"));
            continue;
        };
        let place: Vec<_> = [error.first, Some(error.span)]
            .into_iter()
            .flatten()
            .collect();
        if place != marks || !error.message.contains(message) {
            wrong.push(format!("{marked}{place:?} {}", error.message));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// `marked` without its `«»`, and where each pair was.
fn unmarked(marked: &str) -> (String, Vec<std::ops::Range<usize>>) {
    let mut text = String::new();
    let mut marks = Vec::new();
    let mut start = 0;
    for character in marked.chars() {
        match character {
            '«' => start = text.len(),
            '»' => marks.push(start..text.len()),
            _ => text.push(character),
        }
    }
    (text, marks)
}
