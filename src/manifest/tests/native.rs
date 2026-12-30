//! Native manifests: the fixtures in both formats, and the format package's record descriptions
//! held to the types in this one.

use batfiles_format::records::{self, CANDIDATES, CASE, FORGE, Field, Kind, RecordType, VARIABLE};
use batfiles_format::{Data, Problem, ReadError};

use super::*;

/// A fixture's name, and its manifest in each format.
type Twin = (&'static str, &'static str, &'static str);

macro_rules! twins {
    ($($name:literal),+ $(,)?) => {
        [$((
            $name,
            include_str!(concat!("../../../tests/fixtures/", $name, "/batfiles.toml")),
            include_str!(concat!("../../../tests/fixtures-native/", $name, "/batfiles.conf")),
        )),+]
    };
}

include!("../../../tests/common/fixture_names.rs");

/// Every fixture.
const TWINS: &[Twin] = &every_fixture!(twins);

/// `text` with the address that its tests put in place of a `{placeholder}`.
fn addressed(text: &str) -> String {
    text.replace("{server}", "http://localhost")
}

fn native(text: &str) -> Document {
    Document::from_native(text)
        .unwrap_or_else(|error| panic!("{} at {:?}\n{text}", error.message, error.span))
}

fn load(text: &str) -> Result<Manifest, LoadError> {
    Manifest::parse(text, ManifestFormat::Native, ReadAs::Leaf)
}

#[test]
fn both_manifests_of_a_fixture_are_the_same() {
    for (name, toml, conf) in TWINS {
        let toml = built(&document(&addressed(toml)));
        assert_eq!(built(&native(&addressed(conf))), toml, "{name}");
    }
}

fn read(text: &str, format: Format) -> Document {
    match format {
        Format::Native => native(text),
        Format::Toml => document(text),
    }
}

/// Check that `document` declares the same, with the same comments, once it is written in each
/// format, and once that is written in each again.
fn assert_rewritten(document: &Document, what: &str) {
    let declared = built(document);
    for width in [120, 60] {
        for first in [Format::Native, Format::Toml] {
            let text = document.write(first, width).expect(what);
            let once = read(&text, first);
            for second in [Format::Native, Format::Toml] {
                let text = once.write(second, width).expect(what);
                let twice = read(&text, second);
                for read in [&once, &twice] {
                    assert!(read.says_the_same_as(document), "{what}\n{text}");
                    assert_eq!(built(read), declared, "{what}\n{text}");
                    assert_eq!(read.comments(), document.comments(), "{what}\n{text}");
                }
                assert_eq!(twice.write(second, width).expect(what), text, "{what}");
            }
        }
    }
}

#[test]
fn a_fixture_declares_the_same_when_it_is_written_in_either_format() {
    for (name, toml, conf) in TWINS {
        assert_rewritten(&document(&addressed(toml)), name);
        assert_rewritten(&native(&addressed(conf)), name);
    }
    assert_rewritten(&native(INDENTED), "INDENTED");
    assert_rewritten(&document(TWO_ACTIONS), "TWO_ACTIONS");
}

/// What `document` declares, or none if batfiles refuses it.
fn declared(document: &Document) -> Option<String> {
    let manifest = Manifest::from_document(document, ManifestFormat::Toml, ReadAs::Leaf);
    manifest.ok().map(|manifest| format!("{manifest:#?}"))
}

/// The writers' own comparison is not asked here, since it could share a mistake with them.
#[test]
fn a_rewritten_manifest_is_valid_only_if_the_original_was() {
    let remote = "[remotes.core]\ntype = \"git\"\nurl = \"https://e.example/a.git\"\n\n";
    let action = |fields: &str| format!("{remote}[[actions]]\n{fields}\n");
    let mut texts = Vec::new();
    for source in [
        r#""files/a""#,
        r#""@core""#,
        r#""@core/x""#,
        r#""@/x""#,
        r#"{ remote = "core" }"#,
        r#"{ remote = "core", path = "" }"#,
        r#"{ remote = "core", path = "x" }"#,
        r#"{ remote = "core", path = "/x" }"#,
        r#"{ remote = "core", path = "../x" }"#,
        r#"{ remote = "core/x" }"#,
        r#"{ remote = "core/x", path = "" }"#,
        r#"{ remote = "core/x", path = "y" }"#,
        r#"{ remote = "" }"#,
        r#"{ remote = "", path = "core/x" }"#,
        r#"{ remote = "@core", path = "x" }"#,
        r#"{ remote = "core", path = "x", ref = "main" }"#,
        r#"{ path = "x" }"#,
        r#"{ path = "@core/x" }"#,
        "{}",
    ] {
        for (kind, from, to) in [
            ("symlink", "source", "dest"),
            ("copy-dir", "source-dir", "dest-dir"),
            ("git-clone-list", "source", "dest-dir"),
        ] {
            let fields = format!("type = \"{kind}\"\n{from} = {source}\n{to} = \"~/a\"");
            texts.push(action(&fields));
        }
    }
    let deep = |depth: usize| format!("{}0{}", "[".repeat(depth), "]".repeat(depth));
    for value in [
        r#"value = "${x}""#.to_owned(),
        r#"template = "$${x}", value = 1"#.to_owned(),
        r#"template = "${facts.os}""#.to_owned(),
        r#"expression = "1""#.to_owned(),
        format!("value = {}", deep(75)),
    ] {
        texts.push(action(&format!(
            "type = \"edit-config\"\ndest = \"~/a.json\"\nvalues = [{{ path = [\"k\"], {value} }}]"
        )));
    }
    for depth in [78, 79, 80] {
        texts.push(action(&format!(
            "type = \"edit-config\"\ndest = \"~/a.json\"\n[[actions.values]]\npath = [\"k\"]\n\
             value = {}",
            deep(depth)
        )));
    }
    texts.push(action(
        "type = \"include-remote\"\nremote = \"core\"\nvars = {}\ndata = {}",
    ));
    texts.push(action(
        "type = \"run\"\ncommand = \"a\"\nenv = {}\ntrigger = {}",
    ));
    texts.push("[default-disabled]\nactions = [{ id = \"a\" }, { id = \"b/c\" }]\n".to_owned());
    texts.push("[default-disabled]\ngroups = [{ id = \"a\" }]\nactions = []\n".to_owned());
    texts.push("[vars]\na = { value = \"x\" }\n".to_owned());
    for text in [
        "actions = {}",
        "remotes = []",
        "vars = []",
        "data = []",
        "unknown = []",
        "default-disabled = { typo = [] }",
        "default-disabled = { actions = { a = { id = \"b\" } } }",
        "vars = { a = { cases = { b = { value = \"c\" } } } }",
        "actions = [{ type = \"edit-config\", dest = \"~/a.json\", \
         values = { a = { path = [\"k\"], template = \"hi\" } } }]",
    ] {
        texts.push(format!("{text}\n"));
    }

    let (mut valid, mut invalid) = (0, 0);
    for text in texts {
        let document = document(&text);
        let expected = declared(&document);
        match &expected {
            Some(_) => valid += 1,
            None => invalid += 1,
        }
        for format in [Format::Native, Format::Toml] {
            let written = match document.write(format, 120) {
                Ok(written) => written,
                // Only what is not valid can have no native form here.
                Err(error) => {
                    let is_allowed = format == Format::Native && expected.is_none();
                    assert!(is_allowed, "{error:?}\n{text}");
                    continue;
                }
            };
            assert_eq!(
                declared(&read(&written, format)),
                expected,
                "{text}\n{written}"
            );
        }
    }
    assert!(valid > 15 && invalid > 40, "{valid} and {invalid}");
}

/// These are declared in another way once they are native: a comment moves out of an expression, a
/// control character in a string of one is escaped, and a template with nothing to evaluate is a value.
#[test]
fn an_assignment_that_is_declared_in_another_way_is_as_valid_as_it_was() {
    for (assigned, is_valid) in [
        (r#"expression = "1 // } x\u001By""#, true),
        (r#"expression = "[1, // }\n 2] // }""#, true),
        (r#"expression = "'//}' // }""#, true),
        (r#"expression = "1 // }\n 2""#, false),
        (r#"expression = "'a\rb'""#, true),
        (r#"expression = "1\r""#, false),
        (r#"expression = "1\r // }\n""#, false),
        (r#"expression = "\u00A01""#, false),
        (r#"expression = "1 // }\u000B""#, true),
        (r#"expression = "'\\\u001b'""#, false),
        (r#"expression = "// }""#, false),
        (r#"template = "$${x} it's""#, true),
    ] {
        let text = format!(
            "[[actions]]\ntype = \"edit-config\"\ndest = \"~/a.json\"\n\
             values = [{{ path = [\"k\"], {assigned} }}]\n"
        );
        let document = document(&text);
        assert_eq!(declared(&document).is_some(), is_valid, "{text}");
        match document.write(Format::Native, 120) {
            Ok(written) => {
                let declared = declared(&native(&written));
                assert_eq!(declared.is_some(), is_valid, "{text}\n{written}");
            }
            Err(error) => assert!(!is_valid, "{error:?}"),
        }
    }
}

/// Every comment and blank line in `document`, in any order.
fn lines_of(document: &Document) -> Vec<String> {
    fn add(lines: &mut Vec<String>, more: &[Line]) {
        lines.extend(more.iter().map(|line| match line {
            Line::Blank => String::new(),
            Line::Comment(comment) => comment.clone(),
        }));
    }
    fn table(lines: &mut Vec<String>, table: &Table) {
        for entry in &table.entries {
            value(lines, &entry.value);
        }
        add(lines, &table.closing);
    }
    fn value(lines: &mut Vec<String>, value_of: &Value) {
        add(lines, &value_of.comments.above);
        lines.extend(value_of.comments.beside.clone());
        match &value_of.content {
            Content::List(list) => {
                for item in &list.items {
                    value(lines, item);
                }
                add(lines, &list.closing);
            }
            Content::Table(inner) => table(lines, inner),
            Content::Data(data) => lines.extend(written_lines(Data::text(data))),
            _ => {}
        }
    }
    let mut lines = Vec::new();
    table(&mut lines, &document.sections);
    lines.sort();
    lines
}

/// Every blank line of `text` and comment on a line of its own.
fn written_lines(text: &str) -> impl Iterator<Item = String> {
    text.lines()
        .map(str::trim)
        .filter(|line| line.is_empty() || line.starts_with('#'))
        .map(str::to_owned)
}

#[test]
fn every_comment_and_blank_line_of_a_fixture_is_kept_once() {
    for (name, _, conf) in TWINS {
        let mut written: Vec<String> = written_lines(conf).collect();
        written.sort();
        assert_eq!(lines_of(&native(conf)), written, "{name}");
    }
}

/// More of what indentation matters to than the fixtures hold.
const INDENTED: &str = r#"[remotes]
corporate: git https://git.example.com/dotfiles.git
mise: file
  release.repo=jdx/mise
  executable=true
fzf: archive release=junegunn/fzf

[data.ports]
web = 8080
list = [
  1,
  2,
]
[[data.servers]]
name = "a"

[vars]
work: false
email: command=[git, config, user.email]
  cache=1d
editor: {
  # on a Mac
  code when="facts.os == 'macos'"
  command=[which, vi]
    cache=1h
    when="env.DISPLAY != ''"
  vim
}
shell: {
  sh
}
home:
  ~/projects

[default-disabled]
action zsh
  when=work
group gui

[actions]
theme: fetch-file https://downloads.example.com/theme.toml
  ~/.config/theme.toml
  trigger.every=24h
zsh: symlink files/zsh ~/.zsh
settings: edit-config ~/.config/settings.json
  group=gui
  trigger=always {
  models = ${[
    "a", // it's first
    "b"
  ]}
  patterns = [
    'x',
    'y'
  ]
  size = 3
}
tools: run [
  make,
  'install all'
]
  cwd=~/src
corp: include-remote corporate when=work
  data.packages=["git",
    "curl"]
"#;

/// `expression` without the indentation of its lines, but for those that start within a string. The
/// line breaks stay, since one ends a comment.
fn unindented(expression: &str) -> String {
    let mut kept = String::new();
    let mut quote = None;
    let mut is_escaped = false;
    let mut is_comment = false;
    for character in expression.chars() {
        let is_indentation = quote.is_none()
            && [' ', '\t'].contains(&character)
            && (kept.is_empty() || kept.ends_with('\n'));
        if is_indentation {
            continue;
        }
        kept.push(character);
        match quote {
            _ if is_comment => is_comment = character != '\n',
            _ if is_escaped => is_escaped = false,
            Some(_) if character == '\\' => is_escaped = true,
            Some(open) if character == open => quote = None,
            None if ['"', '\''].contains(&character) => quote = Some(character),
            None => is_comment = kept.ends_with("//"),
            _ => {}
        }
    }
    kept
}

/// `document` with each `edit-config` expression [`unindented`], since a manifest keeps one as it is
/// written.
fn with_expressions_unindented(mut document: Document) -> Document {
    let actions = match document.sections.get_mut("actions") {
        Some(Value {
            content: Content::List(actions),
            ..
        }) => &mut actions.items,
        _ => return document,
    };
    for action in actions {
        let Content::Table(action) = &mut action.content else {
            continue;
        };
        let Some(Content::List(values)) = action.get_mut("values").map(|value| &mut value.content)
        else {
            continue;
        };
        for value in &mut values.items {
            if let Content::Table(value) = &mut value.content
                && let Some(expression) = value.get_mut("expression")
                && let Content::String(expression) = &mut expression.content
            {
                *expression = unindented(expression);
            }
        }
    }
    document
}

#[test]
fn only_the_indentation_of_an_expression_is_ignored() {
    let shown = |argument: &str, expression: &str| {
        built(&with_expressions_unindented(native(&format!(
            "[actions]\n- run [a, {argument}]\n- edit-config ~/a.json {{\n  b = ${{{expression}}}\n}}\n"
        ))))
    };
    // Building a manifest refuses an expression that does not parse.
    for (one, other) in [
        ("[1, // first item\n  2]", "[1, // first item\n\t    2]"),
        (
            "[1, // it's\n  'a', // \"b\n  2]",
            "[1, // it's\n'a', // \"b\n 2]",
        ),
        ("[ 'a//b',\n  2]", "[ 'a//b',\n 2]"),
    ] {
        assert_eq!(shown("a", one), shown("a", other), "{one}");
    }
    let original = shown("'b c'", "[x,\n  'd e']");
    assert_eq!(shown("'b c'", "[x,\n\t'd e']"), original);
    for (argument, expression) in [
        ("'bc'", "[x,\n  'd e']"),
        ("'b  c'", "[x,\n  'd e']"),
        ("\"b\\tc\"", "[x,\n  'd e']"),
        ("'b c'", "[x,\n  'de']"),
        ("'b c'", "[x,\n  'd  e']"),
        ("'b c'", "[x,\n  'd\n e']"),
        ("'b c'", "[x, 'd e']"),
    ] {
        assert_ne!(
            shown(argument, expression),
            original,
            "{argument} {expression}"
        );
    }
}

#[test]
fn a_line_with_the_wrong_indentation_is_refused_or_means_the_same() {
    let manifests = TWINS
        .iter()
        .map(|(_, _, conf)| addressed(conf))
        .chain([INDENTED.to_owned()]);
    let mut refused = 0;
    for text in manifests {
        let expected = built(&with_expressions_unindented(native(&text)));
        let lines: Vec<&str> = text.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            for indent in ["", " ", "  ", "   ", "    ", "      ", "\t"] {
                let line = format!("{indent}{}", line.trim_start());
                let mut changed = lines.clone();
                changed[index] = &line;
                let changed = changed.join("\n");
                let document = Document::from_native(&changed).map(with_expressions_unindented);
                match Manifest::of(&changed, document, ManifestFormat::Toml, ReadAs::Leaf) {
                    Ok(manifest) => {
                        assert!(
                            format!("{manifest:#?}") == expected,
                            "line {}, `{line}`, reads as something else",
                            index + 1
                        );
                    }
                    Err(_) => refused += 1,
                }
            }
        }
    }
    assert!(refused > 200, "only {refused} were refused");
}

/// What a native manifest is refused with, and where.
fn refused(text: &str) -> String {
    load(text).expect_err(text).to_string()
}

fn refused_location(text: &str) -> String {
    match load(text).expect_err(text) {
        LoadError::Malformed { location, .. } | LoadError::Invalid { location, .. } => {
            location.to_string()
        }
    }
}

#[test]
fn a_bad_value_or_repeated_key_is_located_where_it_is_written() {
    for (text, message, location) in [
        (
            "[actions]\n- fetch-file https://e.example/é ~/a executable=yes\n",
            "`executable` must be `true` or `false`, not `yes`",
            "at line 2, column 49\n",
        ),
        (
            "[actions]\na: copy a ~/a\nb: copy b ~/b\n  trigger.after=[a, 'b c']\n",
            "`after` target `b c`",
            "at line 4, column 21\n",
        ),
        (
            "[actions]\n- symlink a ~/a group=x\n  when=work group=y\n",
            "`group` is written twice",
            "at line 3, column 13 (first at line 2, column 17)\n",
        ),
        (
            "[remotes]\na: git x\n\n# again\na: git y\n",
            "`a` is already in `[remotes]`",
            "at line 5, column 1 (first at line 2, column 1)\n",
        ),
        (
            "[actions]\na: symlink a ~/a\na: symlink b ~/b\n",
            "`a`",
            "at line 3, column 1 (first at line 2, column 1)\n",
        ),
        (
            "[actions]\n- symlink a ~/a colour=red\n",
            "unknown attribute `colour`: `symlink` takes `group`",
            "at line 2, column 17\n",
        ),
        (
            "[actions]\n- edit-config ~/a.json {\n  a.b = 1\n  c = 2\n  a = {}\n}\n",
            "a",
            "at line 5, column 3 (first at line 3, column 3)\n",
        ),
        (
            "[data]\na = 1\nb = nan\n",
            "data key `b` holds NaN",
            "at line 3, column 5\n",
        ),
        (
            "[actions]\n- include-remote a data.x=[1, nan]\n",
            "data key `x[1]` holds NaN",
            "at line 2, column 31\n",
        ),
        (
            "[remotes]\na: file release.tag=v1\n",
            "`release.repo` is missing",
            "at line 2, column 9\n",
        ),
    ] {
        assert!(refused(text).contains(message), "{}", refused(text));
        let found = refused_location(text);
        assert!(found.starts_with(location), "{text}\n{found}");
    }
}

/// A placeholder that is only text is that text after the escapes of both formats.
#[test]
fn a_literal_placeholder_in_a_template_is_the_text_it_was_written_as() {
    for (written, literal) in [
        ("'${x}'", Some("${x}")),
        ("\"$${x}\"", Some("${x}")),
        ("$${x}", Some("${x}")),
        ("'$${x}'", Some("$${x}")),
        ("'${x'", Some("${x")),
        ("'$$${'", Some("$$${")),
        ("\"Sam's $${w}\"", Some("Sam's ${w}")),
        ("\"$${x} ${y}\"", None),
        ("${x}", None),
    ] {
        let manifest = load(&format!("[vars]\na: {written}\n")).expect(written);
        let [VarSpec::Static(value)] = &manifest.vars.values().collect::<Vec<_>>()[..] else {
            panic!("{written} is not a static value");
        };
        assert_eq!(value.literal(), literal, "{written}");
    }
}

/// The names that reading `text` as a manifest's fields says were expected instead of `nope`.
fn expected(text: &str) -> Vec<String> {
    let error = read_fields(text).expect_err(text);
    match error.problem() {
        Problem::UnknownField(names) => names.iter().map(|name| (*name).to_owned()).collect(),
        // The types of a record are the variants of an enum, which come as one text.
        Problem::WrongValue(variants) => {
            let names = variants.split('`').skip(1).step_by(2);
            names.map(str::to_owned).collect()
        }
        _ => panic!("{text}\n{error}"),
    }
}

/// What a manifest in TOML is read as before it is checked, or what its schema refuses it with.
fn read_fields(text: &str) -> Result<String, ReadError> {
    let fields: ManifestFields = document(text).read()?;
    let vars: Vec<_> = fields
        .vars
        .into_iter()
        .map(|(name, fields)| fields.into_spec(&name))
        .collect();
    let (remotes, forges, actions) = (fields.remotes, fields.forges, fields.actions);
    let disabled = fields.default_disabled;
    Ok(format!(
        "{remotes:?} {forges:?} {actions:?} {vars:?} {disabled:?}"
    ))
}

/// A record type, and the TOML around the fields of one such record.
struct Described {
    shape: RecordType,
    around: (String, &'static str),
}

impl Described {
    /// Whether what the record starts with is an alternative to a `command`, and not required.
    fn is_alternative(&self) -> bool {
        [VARIABLE.name, CASE.name].contains(&self.shape.name)
    }

    /// A record that has `field` before its required fields, but not `without`.
    fn record(&self, field: &str, without: &str) -> String {
        let positional = self.shape.positional.iter().map(|field| field.name);
        let required = positional.map(|name| (name, "'a'"));
        let block = self.shape.block.map(|name| (name, "[]"));
        let required = required
            .chain(block)
            .filter(|(name, _)| !self.is_alternative() && *name != without)
            .map(|(name, value)| format!("{name} = {value}"));
        let fields: Vec<String> = Some(field.to_owned())
            .into_iter()
            .chain(required)
            .filter(|field| !field.is_empty())
            .collect();
        format!("{}{}{}", self.around.0, fields.join(", "), self.around.1)
    }

    /// What the record is read as when its field `name` is `value`.
    fn with(&self, name: &str, value: &str) -> Result<String, ReadError> {
        read_fields(&self.record(&format!("{name} = {value}"), name))
    }

    /// Check that `field` holds what it is described to, where `value` makes its value, or that
    /// of the table it is in, from its own.
    fn check(&self, name: &str, field: &Field, value: impl Fn(&str) -> String) {
        let what = format!("`{}` of `{}`", field.name, self.shape.name);
        let given = |own: &str| self.with(name, &value(own));
        let is_template =
            |own: &str| given(own).is_ok_and(|shown| shown.contains("TemplateString(\"mark/er\")"));
        let is_boolean =
            given("'x'").is_err_and(|error| error.to_string().ends_with("expected a boolean"));
        assert_eq!(is_boolean, field.kind == Kind::Boolean, "{what}");
        assert_eq!(
            is_template("'mark/er'"),
            field.kind == Kind::Template,
            "{what}"
        );

        let is_table_of_templates = is_template("{ nope = 'mark/er' }");
        assert_eq!(
            is_table_of_templates,
            field.kind == Kind::Templates,
            "{what}"
        );
        let is_table_of_data = given("{ nope = [1, { a = true }] }").is_ok();
        assert_eq!(is_table_of_data, field.kind == Kind::Data, "{what}");

        let is_table = given("{ nope = 1 }")
            .is_err_and(|error| matches!(error.problem(), Problem::UnknownField(_)));
        if !is_table {
            assert!(field.fields.is_empty(), "{what}");
            assert_ne!(field.kind, Kind::RepositoryPath, "{what}");
            return;
        }
        let names = expected(&self.record(&format!("{name} = {}", value("{ nope = 1 }")), name));
        let is_path = names == ["remote", "path"];
        assert_eq!(is_path, field.kind == Kind::RepositoryPath, "{what}");
        if !is_path {
            let described = field.fields.iter().map(|field| field.name).collect();
            assert_same(names, described, &what);
        }
    }
}

fn assert_same(mut expected: Vec<String>, mut described: Vec<&str>, what: &str) {
    expected.sort();
    described.sort_unstable();
    assert_eq!(described, expected, "{what}");
}

/// Every record type the format package describes.
fn described() -> Vec<Described> {
    let typed = |section: &str, shape: &RecordType, after| Described {
        shape: *shape,
        around: (format!("{section}{{ type = '{}', ", shape.name), after),
    };
    let actions = records::ACTIONS.iter();
    let remotes = records::REMOTES.iter();
    let plain = |shape, before: &str, after| Described {
        shape,
        around: (before.to_owned(), after),
    };
    actions
        .map(|shape| typed("actions = [", shape, "}]"))
        .chain(remotes.map(|shape| typed("remotes.a = ", shape, "}")))
        .chain([
            plain(FORGE, "forges.a = {", "}"),
            plain(VARIABLE, "vars.a = {", "}"),
            plain(CASE, "vars.a = { cases = [{", "}] }"),
        ])
        .chain(CANDIDATES.iter().map(|(list, shape)| Described {
            shape: *shape,
            around: (format!("default-disabled.{list} = [{{"), "}]"),
        }))
        .collect()
}

#[test]
fn records_are_described_as_the_manifest_types_read_them() {
    assert_same(expected("nope = 1"), records::SECTIONS.to_vec(), "sections");
    let lists = CANDIDATES.iter().map(|(list, _)| *list).collect();
    assert_same(
        expected("default-disabled = { nope = 1 }"),
        lists,
        "candidates",
    );
    for (text, types) in [
        ("actions = [{ type = 'nope' }]", records::ACTIONS),
        ("remotes.a = { type = 'nope' }", records::REMOTES),
    ] {
        let types = types.iter().map(|shape| shape.name).collect();
        assert_same(expected(text), types, text);
    }

    for record in described() {
        let shape = &record.shape;
        let is_action = records::ACTIONS.iter().any(|one| one.name == shape.name)
            && record.around.0.starts_with("actions");
        // A variable with only a value is that string and has no table.
        let has_value = shape.name != VARIABLE.name;
        let positional = || shape.positional.iter().filter(|_| has_value);

        let expected = expected(&record.record("nope = 1", ""));
        let mut names: Vec<&str> = positional().map(|field| field.name).collect();
        let in_order: Vec<&String> = expected
            .iter()
            .filter(|name| names.contains(&name.as_str()))
            .collect();
        assert_eq!(in_order, names, "positions of `{}`", shape.name);
        names.extend(shape.attributes().map(|field| field.name));
        names.extend(shape.block);
        names.extend(is_action.then_some("id"));
        assert_same(expected, names, shape.name);

        for field in positional().map(|field| field.name).chain(shape.block) {
            if !record.is_alternative() {
                let error = read_fields(&record.record("", field)).expect_err(field);
                let expected = format!("missing field `{field}`");
                assert_eq!(error.to_string(), expected, "{}", shape.name);
            }
        }
        if !record.is_alternative() {
            let read = read_fields(&record.record("", ""));
            assert!(read.is_ok(), "{read:?}");
        }

        for field in positional().chain(shape.attributes()) {
            record.check(field.name, field, str::to_owned);
            for inner in field.fields {
                record.check(field.name, inner, |own| {
                    let repository = match field.name == "release" && inner.name != "repo" {
                        true => ", repo = 'a/b'",
                        false => "",
                    };
                    format!("{{ {} = {own}{repository} }}", inner.name)
                });
            }
        }
    }
}

/// A native record of each type the format package describes, as the text that comes before its
/// values and the text that comes after its attributes.
fn native_records() -> Vec<(&'static RecordType, String, &'static str)> {
    let block = |shape: &RecordType| match shape.block {
        Some("values") => " {\n  a = 1\n}",
        _ => "",
    };
    let actions = records::ACTIONS.iter().map(|shape| {
        let start = format!("[remotes]\na: git a\n\n[actions]\na: {}", shape.name);
        (shape, start, block(shape))
    });
    let remotes = records::REMOTES
        .iter()
        .map(|shape| (shape, format!("[remotes]\na: {}", shape.name), ""));
    let candidates = CANDIDATES
        .iter()
        .map(|(_, shape)| (shape, format!("[default-disabled]\n{}", shape.name), ""));
    actions
        .chain(remotes)
        .chain(candidates)
        .chain([
            (&FORGE, "[forges]\na:".to_owned(), ""),
            (&VARIABLE, "[vars]\na:".to_owned(), ""),
            (&CASE, "[vars]\na: {\n ".to_owned(), "\n}"),
        ])
        .collect()
}

#[test]
fn a_bad_value_is_refused_in_the_native_formats_own_terms() {
    /// What only a TOML manifest's author writes, or only the implementation knows.
    const FOREIGN: [&str; 9] = [
        "TOML",
        " table",
        "`type`",
        " map",
        "sequence",
        "integer",
        "string \"",
        "variant",
        "= {",
    ];
    let wrong = [
        "3", "1.5", "true", "nope", "''", "'a b'", "[]", "[a, 3]", "[[a]]",
    ];
    let mut refusals = 0;
    for (shape, start, end) in native_records() {
        let mut check = |values: &[&str]| {
            let text = format!("{start} {}{end}\n", values.join(" "));
            let Err(error) = load(&text) else {
                return;
            };
            refusals += 1;
            let shown = error.in_file(Path::new("m"));
            let (message, _) = shown.split_once("\nat line ").expect("a location");
            for foreign in FOREIGN {
                assert!(!message.contains(foreign), "{text}\n{message}");
            }
        };
        let positional: Vec<&str> = shape.positional.iter().map(|_| "a").collect();
        for position in 0..positional.len() {
            for value in wrong {
                let mut values = positional.clone();
                values[position] = value;
                check(&values);
            }
            check(&positional[..position]);
        }
        let is_alternative = [VARIABLE.name, CASE.name].contains(&shape.name);
        for field in shape.attributes() {
            let keys = [field.name.to_owned(), format!("{}.nope", field.name)];
            let inner = field.fields.iter();
            let inner = inner.map(|inner| format!("{}.{}", field.name, inner.name));
            for key in keys.into_iter().chain(inner) {
                for value in wrong {
                    let attribute = format!("{key}={value}");
                    let command = match is_alternative && field.name != "command" {
                        true => "command=a",
                        false => "",
                    };
                    let mut values = match is_alternative {
                        true => vec![command],
                        false => positional.clone(),
                    };
                    values.push(&attribute);
                    check(&values);
                }
            }
        }
        check(&[positional.as_slice(), &["nope=1"]].concat());
    }
    assert!(refusals > 500, "{refusals}");
}

#[test]
fn a_field_is_read_as_its_own_record_type_says() {
    let kind = |types: &[RecordType], name: &str, field: &str| {
        let shape = types.iter().find(|shape| shape.name == name)?;
        let mut fields = shape.positional.iter().chain(shape.attributes());
        fields.find(|one| one.name == field).map(|one| one.kind)
    };
    let remotes = records::REMOTES;
    assert_eq!(kind(remotes, "file", "executable"), Some(Kind::Boolean));
    assert_eq!(kind(remotes, "archive", "executable"), Some(Kind::Literal));
    let actions = records::ACTIONS;
    assert_eq!(kind(actions, "fetch-file", "source"), Some(Kind::Template));
    let path = Some(Kind::RepositoryPath);
    assert_eq!(kind(actions, "symlink", "source"), path);
}
