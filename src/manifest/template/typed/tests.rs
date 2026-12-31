use super::*;
use crate::env::Environment;
use crate::manifest::actions::Action;
use crate::manifest::assignment::AssignmentSource;
use crate::manifest::condition::{Bindings, HostNamespaces};
use crate::manifest::item::ItemId;
use crate::manifest::template::EnvAccess;
use crate::manifest::template::file::FileTemplate;
use crate::manifest::{Manifest, ReadAs};
use crate::vars::data::ScopeData;
use crate::vars::name::VarName;
use crate::vars::scope::{VarScope, VarValue};
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

const DATA: &str = r#"
[models]
lightweight = ["model-b", "model-a"]
standard = [{ name = "model-a", rank = 0, ratio = 2.0, on = false, tags = [], more = {} }]
"#;

fn expression(source: &str) -> TypedExpression {
    TypedExpression::from(source.to_owned())
}

fn host() -> HostNamespaces {
    HostNamespaces::capture(&Environment::from_pairs([("TOKEN", "s3cret")]))
}

/// A scope holding [`DATA`], `profile`, and `broken`, which has no value.
fn scope(profile: &str, host: &HostNamespaces) -> Rc<VarScope> {
    let var = |name: &str| VarName::try_from(name.to_owned()).expect("valid name");
    let manifest = BTreeMap::from([
        (var("profile"), VarValue::Static(profile.to_owned())),
        (
            var("broken"),
            VarValue::Template("${nope}".to_owned().into()),
        ),
    ]);
    let data = toml::from_str(DATA).expect("valid data");
    let data = ScopeData::leaf(&data, &toml::from_str("").expect("no data"));
    VarScope::layered(
        Some(manifest),
        BTreeMap::new(),
        BTreeMap::new(),
        &[],
        data,
        host,
    )
    .expect("no cycle")
}

fn evaluate_as(source: &str, profile: &str, env: EnvAccess<'_>) -> Result<DataValue, String> {
    let host = host();
    expression(source)
        .evaluate(&TemplateScope::new(
            &Bindings::new(&scope(profile, &host), &host),
            env,
        ))
        .map_err(|error| error.to_string())
}

fn evaluated(source: &str) -> DataValue {
    evaluate_as(source, "standard", EnvAccess::Allowed).expect(source)
}

fn failed(source: &str) -> String {
    evaluate_as(source, "standard", EnvAccess::Allowed).expect_err(source)
}

/// The value TOML writes as `literal`.
fn literal(literal: &str) -> DataValue {
    let mut table: BTreeMap<String, toml::Value> =
        toml::from_str(&format!("v = {literal}")).expect("valid TOML");
    fn convert(value: toml::Value) -> DataValue {
        match value {
            toml::Value::String(text) => DataValue::String(text),
            toml::Value::Integer(integer) => DataValue::Integer(integer),
            toml::Value::Float(float) => DataValue::Float(float),
            toml::Value::Boolean(boolean) => DataValue::Boolean(boolean),
            toml::Value::Array(items) => DataValue::List(items.into_iter().map(convert).collect()),
            toml::Value::Table(entries) => DataValue::Dictionary(
                entries
                    .into_iter()
                    .map(|(key, value)| (key, convert(value)))
                    .collect(),
            ),
            toml::Value::Datetime(_) => panic!("not data"),
        }
    }
    convert(table.remove("v").expect("the value"))
}

#[test]
fn one_selected_list_feeds_a_loop_and_a_typed_value() {
    let host = host();
    let scope = scope("lightweight", &host);
    let bindings = Bindings::new(&scope, &host);

    let value = expression("data.models[profile]")
        .evaluate(&TemplateScope::new(&bindings, EnvAccess::Allowed))
        .expect("a list");
    let text = FileTemplate::parse(
        Path::new("models.tmpl"),
        "{% for model in data.models[profile] %}${model};{% endfor %}",
    )
    .expect("valid")
    .render(&TemplateScope::new(&bindings, EnvAccess::Allowed))
    .expect("a list of strings");

    assert_eq!(value, literal(r#"["model-b", "model-a"]"#));
    assert_eq!(text, "model-b;model-a;");
}

#[test]
fn nested_types_and_empty_collections_are_kept() {
    assert_eq!(
        evaluated("data.models[profile]"),
        literal(
            r#"[{ name = "model-a", rank = 0, ratio = 2.0, on = false, tags = [], more = {} }]"#
        )
    );
    assert_eq!(evaluated("[]"), literal("[]"));
    assert_eq!(evaluated("{}"), literal("{}"));
    assert_eq!(evaluated("data.models[profile][0]['tags']"), literal("[]"));
    assert_eq!(
        evaluated("['1', 1, 1.0, true]"),
        literal(r#"["1", 1, 1.0, true]"#)
    );
    assert_eq!(evaluated("profile"), literal("'standard'"));
}

#[test]
fn a_value_that_is_not_data_is_refused_at_any_depth() {
    for source in [
        "data",
        "facts",
        "[env]",
        "{'a': [profile.toUpper]}",
        "10.0 ^ 400",
        "[-(10.0 ^ 400)]",
    ] {
        assert_eq!(
            failed(source),
            "cannot be evaluated: its value is not, or holds something that is not, a string, \
             boolean, finite number, list, or dictionary",
            "{source}"
        );
    }
}

#[test]
fn coercions_and_missing_values_are_those_of_a_template() {
    assert_eq!(evaluated("!'off'"), DataValue::Boolean(true));
    assert_eq!(evaluated("vars.broken"), literal("''"));
    assert!(failed("broken").contains("`broken` has no value"));
    assert!(failed("nope").contains("`nope` is not declared"));
    assert!(failed("data.nope").contains("`data` has no key `nope`"));
    assert!(!failed("data.models[profile + 'x']").contains("standard"));
}

#[test]
fn only_the_variables_an_evaluation_reached_are_recorded_and_not_data() {
    let host = host();
    let scope = scope("standard", &host);
    let bindings = Bindings::new(&scope, &host);
    expression("true || nope || data.models[profile]")
        .evaluate(&TemplateScope::new(&bindings, EnvAccess::Allowed))
        .expect("the rest is skipped");
    assert!(bindings.reads().is_empty(), "{:?}", bindings.reads());
    expression("data.models[profile]")
        .evaluate(&TemplateScope::new(&bindings, EnvAccess::Allowed))
        .expect("a list");
    assert_eq!(
        bindings.reads().into_iter().collect::<Vec<_>>(),
        ["profile"]
    );
}

#[test]
fn an_expression_that_does_not_parse_or_computes_a_variable_name_is_kept_with_its_error() {
    for (source, problem) in [
        ("data.", "is not a valid expression: expected a member name"),
        ("vars[profile]", "`vars` must name a variable"),
    ] {
        let expression = expression(source);
        let error = expression.syntax().expect_err(source).problem();
        assert!(error.contains(problem), "{error}");
        assert_eq!(failed(source), error);
    }
}

#[test]
fn a_denied_environment_is_refused_only_when_it_is_read() {
    let corporate = ItemId::try_from("corporate".to_owned()).expect("valid ID");
    let denied = EnvAccess::DeniedBy(&corporate);
    for source in ["env.TOKEN", "['x', env['TOKEN']]", "[env][0].TOKEN"] {
        let error = evaluate_as(source, "standard", denied).expect_err(source);
        assert!(
            error.contains("sets `allow-env-templates=true`") && !error.contains("s3cret"),
            "{error}"
        );
        assert!(evaluate_as(source, "standard", EnvAccess::Allowed).is_ok());
    }
    assert_eq!(
        evaluate_as("false && env.TOKEN", "standard", denied),
        Ok(DataValue::Boolean(false))
    );
}

/// The value of the expression that a manifest assigns as `${source}`.
fn evaluated_from_manifest(source: &str) -> DataValue {
    let text = format!("[actions]\n- edit-config ~/x.json {{\n  items = ${{{source}}}\n}}\n");
    let manifest =
        Manifest::parse(&text, ReadAs::Leaf).unwrap_or_else(|error| panic!("{source}: {error}"));
    let [Action::EditConfig(action)] = &manifest.actions[..] else {
        panic!("{source}: not one edit-config");
    };
    let AssignmentSource::Expression(expression) = &action.values[0].source else {
        panic!("{source}: not an expression");
    };
    evaluated(expression.source())
}

/// A comment ends at a `}` in an interpolation, and only with its line in an expression.
#[test]
fn an_expression_means_the_same_without_the_braces_of_its_interpolation() {
    for (source, expected) in [
        (
            "[{\"a\": 1 // note}, {\"b\": 2\n  }]",
            "[{ a = 1 }, { b = 2 }]",
        ),
        ("[{'a': 1 // it's}, {'b': 2}]", "[{ a = 1 }, { b = 2 }]"),
        (
            "{'a': {'b': 1 // one}, 'c': 2 // two}",
            "{ a = { b = 1 }, c = 2 }",
        ),
        ("['// }', \"\\\"// }\", 1 // c\n]", "['// }', '\"// }', 1]"),
        ("['a', // first\n 'b']", "['a', 'b']"),
        ("[1, 2] // last ", "[1, 2]"),
    ] {
        assert_eq!(
            evaluated_from_manifest(source),
            literal(expected),
            "{source}"
        );
    }
}
