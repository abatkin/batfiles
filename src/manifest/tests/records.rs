//! The format package's descriptions of records, held to the types that read them.

use batfiles_format::records::{self, CASE, FORGE, Field, Kind, RecordType, VARIABLE};
use batfiles_format::{Problem, ReadError};

use super::*;

/// The names that reading `text` as a manifest's fields says were expected instead of `nope`.
fn expected(text: &str) -> Vec<String> {
    let error = shown_fields(text).expect_err(text);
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

/// What the document that the TOML `text` spells out is read as before it is checked, or what the
/// schema refuses it with. A manifest's syntax cannot give a field another field's kind of value, as
/// these tests must.
fn shown_fields(text: &str) -> Result<String, ReadError> {
    let document =
        Document::from_data_toml(text).unwrap_or_else(|error| panic!("{}\n{text}", error.message));
    let fields: ManifestFields = document.read()?;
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
        self.shape.takes_command()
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
        shown_fields(&self.record(&format!("{name} = {value}"), name))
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
            return;
        }
        let names = expected(&self.record(&format!("{name} = {}", value("{ nope = 1 }")), name));
        let described = field.fields.iter().map(|field| field.name).collect();
        assert_same(names, described, &what);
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
        .chain(
            records::CANDIDATES
                .iter()
                .map(|shape| typed("default-disabled = [", shape, "}]")),
        )
        .chain([
            plain(FORGE, "forges.a = {", "}"),
            plain(VARIABLE, "vars.a = {", "}"),
            plain(CASE, "vars.a = { cases = [{", "}] }"),
        ])
        .collect()
}

#[test]
fn records_are_described_as_the_manifest_types_read_them() {
    assert_same(
        expected("nope = 1"),
        records::section_names().collect(),
        "sections",
    );
    for (text, types) in [
        ("actions = [{ type = 'nope' }]", records::ACTIONS),
        ("remotes.a = { type = 'nope' }", records::REMOTES),
        (
            "default-disabled = [{ type = 'nope' }]",
            records::CANDIDATES,
        ),
    ] {
        let types = types.iter().map(|shape| shape.name).collect();
        assert_same(expected(text), types, text);
    }

    for record in described() {
        let shape = &record.shape;
        let is_in = |section: &str| record.around.0.starts_with(section);
        let positional = || shape.positional.iter();

        let expected = expected(&record.record("nope = 1", ""));
        let mut names: Vec<&str> = positional().map(|field| field.name).collect();
        let in_order: Vec<&String> = expected
            .iter()
            .filter(|name| names.contains(&name.as_str()))
            .collect();
        assert_eq!(in_order, names, "positions of `{}`", shape.name);
        names.extend(shape.attributes().map(|field| field.name));
        names.extend(shape.block);
        names.extend(is_in("actions").then_some("id"));
        // The type of the others is an enum's variant, and no field.
        names.extend(is_in("default-disabled").then_some("type"));
        assert_same(expected, names, shape.name);

        for field in positional().map(|field| field.name).chain(shape.block) {
            if !record.is_alternative() {
                let error = shown_fields(&record.record("", field)).expect_err(field);
                let expected = format!("missing field `{field}`");
                assert_eq!(error.to_string(), expected, "{}", shape.name);
            }
        }
        if !record.is_alternative() {
            let read = shown_fields(&record.record("", ""));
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

/// A record of each type the format package describes, as the text that comes before its
/// values and the text that comes after its attributes.
fn written_records() -> Vec<(&'static RecordType, String, &'static str)> {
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
    let candidates = records::CANDIDATES
        .iter()
        .map(|shape| (shape, format!("[default-disabled]\n{}", shape.name), ""));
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
fn a_bad_value_is_refused_in_the_terms_of_the_syntax() {
    /// What only the implementation knows.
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
    for (shape, start, end) in written_records() {
        let mut check = |values: &[&str]| {
            let text = format!("{start} {}{end}\n", values.join(" "));
            let Err(error) = Manifest::parse(&text, ReadAs::Leaf) else {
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
        let is_alternative = shape.takes_command();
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
