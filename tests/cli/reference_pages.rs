//! The documentation's manifests, loaded and formatted through the binary, and the reference entries
//! of actions and remotes, held to the record types that the manifest is read with.

use std::path::Path;

use batfiles_format::records::{ACTIONS, REMOTES, RecordType};
use batfiles_format::{Content, Document, Table};

use super::manifest_writing::{documentation, manifests};
use super::support::*;

/// The parameters that every action or remote takes, which are documented once for all of them.
const SHARED: [&str; 3] = ["group", "when", "unless"];

/// Every manifest loads as a leaf's on its own, which finds an undeclared reference, and `fmt` has
/// nothing to change in it. Neither fetches a remote or runs a command.
#[test]
fn every_documented_manifest_loads_alone_and_is_formatted() {
    for (page, text) in documentation() {
        for manifest in manifests(&text) {
            let tree = Tree::new();
            tree.write_manifest(&manifest);
            for args in [&["vars", "list", "--no-refresh"][..], &["fmt", "--check"]] {
                let output = tree.batfiles().args(args).output().expect("batfiles runs");
                assert!(
                    output.status.success(),
                    "{}: {args:?}\n{manifest}\n{}",
                    page.display(),
                    String::from_utf8_lossy(&output.stderr)
                );
            }
        }
    }
}

/// What a page or a section says about one type: its syntax, its parameters, and an example.
struct Entry<'a> {
    name: &'static str,
    text: &'a str,
}

impl<'a> Entry<'a> {
    /// The contents of the first block in `language`.
    fn block(&self, language: &str) -> &'a str {
        self.text
            .split_once(&format!("```{language}\n"))
            .and_then(|(_, rest)| rest.split_once("```"))
            .unwrap_or_else(|| panic!("{} has no `{language}` block", self.name))
            .0
    }

    /// The syntax after the type: the values without a key, and then the rest.
    fn syntax(&self) -> (Vec<&'a str>, &'a str) {
        let line = self.block("text");
        let record = line
            .strip_prefix("[<id>:] ")
            .or_else(|| line.strip_prefix("<id>: "))
            .and_then(|record| record.strip_prefix(self.name))
            .unwrap_or_else(|| panic!("{}'s syntax starts as its record does: {line}", self.name));
        let end = record.find(['[', '(', '{']).unwrap_or(record.len());
        let (values, rest) = record.split_at(end);
        let values = values.split_whitespace().map(|value| {
            value
                .strip_prefix('<')
                .and_then(|value| value.strip_suffix('>'))
                .unwrap_or_else(|| panic!("{}'s syntax has the value {value}", self.name))
        });
        (values.collect(), rest)
    }

    /// The first two cells of each row of the first table after the syntax.
    fn parameters(&self) -> Vec<(&'a str, &'a str)> {
        let (_, after) = self.text.split_once("```text\n").expect("the syntax");
        let rows = after
            .lines()
            .skip_while(|line| !line.starts_with('|'))
            .take_while(|line| line.starts_with('|'));
        let mut cells = rows.map(|row| {
            let mut cells = row.split('|').skip(1).map(str::trim);
            let mut cell = || cells.next().expect("a cell");
            (cell(), cell())
        });
        assert_eq!(
            cells.next(),
            Some(("Parameter", "How to write it")),
            "{}",
            self.name
        );
        cells.skip(1).collect()
    }
}

/// The keys written before an `=` in `text`, without the parts after a dot.
fn keys(text: &str) -> Vec<&str> {
    let ends = text.match_indices('=').map(|(end, _)| &text[..end]);
    let keys = ends.map(|before| {
        let in_key = |letter: char| letter.is_ascii_alphanumeric() || "-.<>".contains(letter);
        let key = before.rsplit(|letter| !in_key(letter)).next();
        key.and_then(|key| key.split('.').next()).expect("a part")
    });
    keys.filter(|key| !key.is_empty()).collect()
}

/// Whether `manifest` has a record of the type in `section`.
fn uses(manifest: &str, section: &str, name: &str) -> bool {
    let document = Document::from_manifest(manifest).expect("a manifest");
    let Some(section) = document.sections().get(section) else {
        return false;
    };
    let is_it = |record: &Table| {
        record
            .get("type")
            .is_some_and(|value| value.content == Content::String(name.to_owned()))
    };
    match &section.content {
        Content::List(list) => list
            .items
            .iter()
            .filter_map(|record| record.content.as_table())
            .any(is_it),
        Content::Table(table) => table
            .entries
            .iter()
            .filter_map(|entry| entry.value.content.as_table())
            .any(is_it),
        _ => false,
    }
}

fn assert_describes(text: &str, section: &str, record: &RecordType) {
    let name = record.name;
    let entry = Entry { name, text };
    let (values, rest) = entry.syntax();
    let positional: Vec<&str> = record.positional.iter().map(|field| field.name).collect();
    assert_eq!(values, positional, "the values in {name}'s syntax");
    assert_eq!(
        rest.contains('{'),
        record.block.is_some(),
        "the block in {name}'s syntax"
    );

    let written = keys(rest);
    let mut sorted = written.clone();
    sorted.sort_unstable();
    let mut attributes: Vec<&str> = record
        .attributes()
        .map(|field| field.name)
        .filter(|name| !SHARED.contains(name))
        .collect();
    attributes.sort_unstable();
    assert_eq!(sorted, attributes, "the keys in {name}'s syntax");

    let parameters = entry.parameters();
    let (ordered, keyed) = parameters.split_at(values.len().min(parameters.len()));
    let places: Vec<&str> = ordered.iter().map(|&(_, written)| written).collect();
    assert_eq!(
        places,
        ["1st value", "2nd value"][..values.len()],
        "the values in {name}'s table"
    );
    // Such as: Source (`source`), required
    let described: Vec<&str> = ordered
        .iter()
        .map(|(parameter, _)| {
            parameter
                .strip_suffix("`), required")
                .and_then(|parameter| parameter.split_once(" (`"))
                .unwrap_or_else(|| panic!("{name}'s table has the parameter {parameter}"))
                .1
        })
        .collect();
    assert_eq!(described, positional, "the values {name}'s table describes");
    // The first code span says how a parameter is written; any other is an alternative to it.
    let listed: Vec<&str> = keyed
        .iter()
        .flat_map(|(_, written)| keys(written.split('`').nth(1).expect("how to write it")))
        .collect();
    assert_eq!(listed, written, "the keys in {name}'s table");

    let example = entry.block("conf");
    assert!(uses(example, section, name), "{name}'s example:\n{example}");
}

#[test]
fn every_action_page_describes_its_record() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/actions");
    let mut pages: Vec<String> = ACTIONS.iter().map(|it| format!("{}.md", it.name)).collect();
    pages.sort_unstable();
    assert_eq!(entries(&dir), pages);
    for action in ACTIONS {
        let page = std::fs::read_to_string(dir.join(format!("{}.md", action.name)));
        assert_describes(&page.expect("a page"), "actions", action);
    }
}

#[test]
fn every_remote_type_has_a_section_that_describes_its_record() {
    let page = include_str!("../../docs/remotes.md");
    for remote in REMOTES {
        let (_, section) = page
            .split_once(&format!("\n### `{}`\n", remote.name))
            .unwrap_or_else(|| panic!("no section for {}", remote.name));
        let end = section.find("\n### ").unwrap_or(section.len());
        assert_describes(&section[..end], "remotes", remote);
    }
}

/// The tables of the format's interpolation section, run with `env.HOME` as they say it is.
#[cfg(unix)]
mod interpolation {
    use super::super::support::*;

    /// The rows under `header`, as the code in each cell. Spans that `<br>` separates are lines, and
    /// text after the code is a remark. A cell with no code is its text.
    fn rows(header: &str) -> Vec<Vec<String>> {
        let page = include_str!("../../docs/format.md");
        let (_, table) = page.split_once(header).expect("the table");
        let rows = table
            .lines()
            .skip(2)
            .take_while(|line| line.starts_with('|'));
        let cell = |cell: &str| {
            let lines = cell.split("<br>").map(|line| match line.split('`').nth(1) {
                Some(code) => code,
                None => line.trim(),
            });
            lines.collect::<Vec<_>>().join("\n")
        };
        rows.map(|row| {
            let row = row.trim_start_matches('|').trim_end_matches('|');
            row.split('|').map(cell).collect()
        })
        .collect()
    }

    /// What `batfiles` prints on standard output for `args`, with the home that the tables name.
    fn run(tree: &Tree, args: &[&str]) -> String {
        let assertion = tree
            .batfiles()
            .env("HOME", "/home/alex")
            .args(args)
            .assert()
            .success();
        stdout_of(&assertion)
    }

    fn eval(manifest: &str, template: &str) -> String {
        let tree = Tree::new();
        tree.write_manifest(manifest);
        let printed = run(&tree, &["vars", "eval", "--quiet", template]);
        printed.strip_suffix('\n').expect("a line").to_owned()
    }

    fn string(written: &str) -> String {
        let table: toml::Table = toml::from_str(&format!("it = {written}")).expect("TOML");
        table["it"].as_str().expect("a string").to_owned()
    }

    /// The command that reached the shell is the one the cache's fingerprint is of.
    fn assert_shell_receives(written: &str, command: &str) {
        let tree = Tree::new();
        tree.write_manifest(&format!("[vars]\nit: {written}\n"));
        run(&tree, &["vars", "eval", "${it}"]);
        let cache = std::fs::read_to_string(tree.path("cache/dynamic-vars.toml")).expect("a cache");
        let command = toml::Value::from(command);
        let from = fingerprint(&format!("{{ command = {command}, capture = \"stdout\" }}"));
        assert!(cache.contains(&from), "{written}\n{cache}");
    }

    fn assert_edit_assigns(written: &str, value: &str) {
        let tree = Tree::new();
        let lines = written.replace('\n', "\n  ");
        tree.write_manifest(&format!(
            "[actions]\nit: edit-config ~/out.toml {{\n  {lines}\n}}\n"
        ));
        run(&tree, &["apply-action", "--id", "it"]);
        let (key, _) = written.split_once(" = ").expect("an assignment");
        let edited = std::fs::read_to_string(tree.home("out.toml")).expect("the edited file");
        let edited: toml::Table = toml::from_str(&edited).expect("TOML");
        let expected: toml::Table = toml::from_str(&format!("{key} = {value}")).expect("TOML");
        assert_eq!(edited, expected, "{written}");
    }

    fn passed_to_an_inclusion(written: &str) -> String {
        let tree = Tree::new();
        tree.write_manifest(&format!(
            "[remotes]\nshared: git https://git.example.com/shared.git\n\n\
             [actions]\nteam: include-remote shared {written}\n"
        ));
        tree.repo_file(
            "remotes/shared/batfiles.conf",
            "[actions]\nit: template it.tmpl ~/out\n",
        );
        tree.repo_file("remotes/shared/it.tmpl", "${data.root}");
        run(&tree, &["apply-action", "--id", "team.it"]);
        std::fs::read_to_string(tree.home("out")).expect("the rendered file")
    }

    #[test]
    fn each_place_receives_what_the_table_says() {
        let rows = rows("| Where | What you write | What Batfiles expands | What arrives |");
        let mut places = Vec::new();
        for row in &rows {
            let [place, written, _, arrives] = &row[..] else {
                panic!("{row:?}");
            };
            match place.as_str() {
                "Variable" => {
                    let manifest = format!("[vars]\nit: {written}\n");
                    assert_eq!(&eval(&manifest, "${it}"), arrives, "{written}");
                }
                "Shell" => assert_shell_receives(written, arrives),
                "edit-config" => assert_edit_assigns(written, arrives),
                "[data]" => {
                    let manifest = format!("[data]\n{written}\n");
                    assert_eq!(eval(&manifest, "${data.root}"), string(arrives));
                }
                "Inclusion data" => assert_eq!(passed_to_an_inclusion(written), string(arrives)),
                _ => panic!("nothing checks {place}"),
            }
            places.push(place);
        }
        places.dedup();
        assert_eq!(places.len(), 5, "{places:?}");
    }

    #[test]
    fn each_escape_in_an_expression_gives_what_the_table_says() {
        let rows = rows("| What you write | What the expression is | What arrives |");
        assert!(rows.len() >= 3, "{rows:?}");
        for row in rows {
            let [written, expression, arrives] = &row[..] else {
                panic!("{row:?}");
            };
            let manifest = format!("[vars]\nit: {written}\n");
            assert_eq!(&eval(&manifest, "${it}"), arrives, "{written}");
            assert_eq!(&eval("", &format!("${{{expression}}}")), arrives);
        }
    }
}
