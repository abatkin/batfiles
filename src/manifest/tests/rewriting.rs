//! What the fixtures declare, once they are written again or a line of theirs is indented otherwise.

use batfiles_format::{Data, Table};

use super::*;

macro_rules! fixtures {
    ($($name:literal),+ $(,)?) => {
        [$((
            $name,
            include_str!(concat!("../../../tests/fixtures/", $name, "/batfiles.conf")),
        )),+]
    };
}

/// Fixtures' names and manifests.
const FIXTURES: &[(&str, &str)] = &fixtures![
    "alpha",
    "beta",
    "clonelist",
    "cloning",
    "composed",
    "corporate",
    "fetching",
    "inclusion",
    "leaf",
];

/// `text` with the address that its tests put in place of a `{placeholder}`.
fn addressed(text: &str) -> String {
    text.replace("{server}", "http://localhost")
}

/// Check that `text` declares the same, with the same comments, once it is written, and is written
/// the same again.
fn assert_rewritten(text: &str, what: &str) {
    let document = document(text);
    let declared = built(&document);
    for width in [120, 60] {
        let written = document.write(width).expect(what);
        let again = self::document(&written);
        assert!(again.says_the_same_as(&document), "{what}\n{written}");
        assert_eq!(built(&again), declared, "{what}\n{written}");
        assert_eq!(again.comments(), document.comments(), "{what}\n{written}");
        assert_eq!(again.write(width).expect(what), written, "{what}");
    }
}

#[test]
fn a_fixture_declares_the_same_when_it_is_written_again() {
    for (name, text) in FIXTURES {
        assert_rewritten(&addressed(text), name);
    }
    assert_rewritten(INDENTED, "INDENTED");
    assert_rewritten(TWO_ACTIONS, "TWO_ACTIONS");
}

/// The writer's own comparison is not asked here, since it could share a mistake with it.
#[test]
fn a_rewritten_manifest_is_valid_only_if_the_original_was() {
    let action = |record: &str| {
        format!("[remotes]\ncore: git https://e.example/a.git\n\n[actions]\n{record}\n")
    };
    let mut texts = Vec::new();
    for source in [
        "files/a",
        "@core",
        "@core/x",
        "@/x",
        "@core//x",
        "@core/../x",
        "@none/x",
        "../x",
        "/x",
        "''",
        "'a b'",
    ] {
        for (kind, to) in [
            ("symlink", "~/a"),
            ("copy-dir", "~/a"),
            ("git-clone-list", "~/a"),
        ] {
            texts.push(action(&format!("- {kind} {source} {to}")));
        }
    }
    let deep = |depth: usize| format!("{}0{}", "[".repeat(depth), "]".repeat(depth));
    let assigned = |lines: &str| action(&format!("- edit-config ~/a.json {{\n{lines}\n}}"));
    for value in [
        "'${x}'".to_owned(),
        "\"$${x}\"".to_owned(),
        "\"${facts.os}\"".to_owned(),
        "\"${nope()}\"".to_owned(),
        "${1}".to_owned(),
        "${[1, // it's }\n    2] // }\n  }".to_owned(),
        "\"$${x} it's\"".to_owned(),
        "2026-01-01".to_owned(),
        "[1, nan]".to_owned(),
        deep(75),
        deep(120),
    ] {
        texts.push(assigned(&format!("  k = {value}")));
    }
    for lines in [
        "",
        "  a.b = 1\n  a.c = 2",
        "  a.b = 1\n  a = 2",
        "  a = 1\n  a.b = 2",
        "  a = 1\n  a = 2",
        "  \"a.b\" = 1\n  a.b = 2",
    ] {
        texts.push(assigned(lines));
    }
    for record in [
        "- include-remote core",
        "- include-remote core data.a=1 pass-data=[a]",
        "- include-remote core data.a=1 pass-data=[b]",
        "- run a",
        "- run a trigger=once",
        "a: run a trigger=once",
        "a: run a trigger.every=1h trigger.after=a",
        "a: run a\na: run b",
        "- symlink a ~/a when=b unless=c",
        "- symlink a ~/a when='b &&'",
    ] {
        texts.push(action(record));
    }
    for text in [
        "[default-disabled]\naction a\ngroup a\naction a when=b",
        "[default-disabled]\naction a when=b unless=c",
        "[default-disabled]\naction a..b",
        "[vars]\na: x",
        "[vars]\na:",
        "[vars]\na: {\n}",
        "[vars]\na: {\n  x\n  y\n}",
        "[vars]\na: {\n  x when=b\n  command=y cache=1h\n}",
        "[vars]\na: cache=1h",
        "[vars]\nfacts: x",
    ] {
        texts.push(format!("{text}\n"));
    }

    let (mut valid, mut invalid) = (0, 0);
    for text in texts {
        // What does not follow the syntax cannot be written.
        let Ok(document) = Document::from_manifest(&text) else {
            continue;
        };
        let expected = declared(&document);
        match &expected {
            Some(_) => valid += 1,
            None => invalid += 1,
        }
        for width in [120, 50] {
            let written = document.write(width).expect(&text);
            assert_eq!(
                declared(&self::document(&written)),
                expected,
                "{text}\n{written}"
            );
        }
    }
    assert!(valid > 20 && invalid > 25, "{valid} and {invalid}");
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
    for (name, conf) in FIXTURES {
        let mut written: Vec<String> = written_lines(conf).collect();
        written.sort();
        assert_eq!(lines_of(&document(conf)), written, "{name}");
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
        built(&with_expressions_unindented(document(&format!(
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
    let manifests = FIXTURES
        .iter()
        .map(|(_, conf)| addressed(conf))
        .chain([INDENTED.to_owned()]);
    let mut refused = 0;
    for text in manifests {
        let expected = built(&with_expressions_unindented(document(&text)));
        let lines: Vec<&str> = text.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            for indent in ["", " ", "  ", "   ", "    ", "      ", "\t"] {
                let line = format!("{indent}{}", line.trim_start());
                let mut changed = lines.clone();
                changed[index] = &line;
                let changed = changed.join("\n");
                let read = Document::from_manifest(&changed)
                    .ok()
                    .and_then(|document| declared(&with_expressions_unindented(document)));
                match read {
                    Some(read) => assert!(
                        read == expected,
                        "line {}, `{line}`, reads as something else",
                        index + 1
                    ),
                    None => refused += 1,
                }
            }
        }
    }
    assert!(refused > 200, "only {refused} were refused");
}
