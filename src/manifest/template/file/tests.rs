use super::*;
use crate::env::Environment;
use crate::manifest::condition::{Bindings, HostNamespaces};
use crate::manifest::item::ItemId;
use crate::manifest::template::EnvAccess;
use crate::vars::data::ScopeData;
use crate::vars::name::VarName;
use crate::vars::scope::{VarScope, VarValue};
use std::collections::BTreeMap;
use std::rc::Rc;

/// Structured data every test's scope holds.
const DATA: &str = r#"
token = "${env.TOKEN}"
none = []
ratio = 1.5
off = false

[models]
standard = ["model-a", "model-b"]
experimental = []

[[providers]]
name = "local"
ports = [80, 443]
"#;

/// A scope holding [`DATA`] and `vars`, each a literal or a template. One that cannot be
/// evaluated has no value.
fn scope(vars: &[(&str, &str)], host: &HostNamespaces) -> Rc<VarScope> {
    let manifest = vars
        .iter()
        .map(|(name, value)| {
            (
                VarName::try_from((*name).to_owned()).expect("valid name"),
                VarValue::written(&(*value).to_owned().into()),
            )
        })
        .collect();
    let data = toml::from_str(DATA).expect("valid data");
    let data = ScopeData::leaf(&data, &toml::from_str("").expect("no data"));
    VarScope::layered(
        crate::vars::scope::ManifestVars::leaf(manifest),
        BTreeMap::new(),
        BTreeMap::new(),
        &[],
        data,
        host,
    )
    .expect("no cycle")
}

fn host() -> HostNamespaces {
    HostNamespaces::capture(&Environment::from_pairs([("TOKEN", "s3cret")]))
}

fn parse(source: &str) -> Result<FileTemplate, Error> {
    FileTemplate::parse(Path::new("agent/models.tmpl"), source)
}

fn render_as(source: &str, vars: &[(&str, &str)], env: EnvAccess<'_>) -> Result<String, String> {
    let host = host();
    let scope = scope(vars, &host);
    parse(source)
        .expect("a valid template")
        .render(&TemplateScope::new(&Bindings::new(&scope, &host), env))
        .map_err(|error| error.to_string())
}

fn rendered(source: &str, vars: &[(&str, &str)]) -> String {
    render_as(source, vars, EnvAccess::Allowed).expect(source)
}

/// Why `source` cannot be rendered.
fn failed(source: &str, vars: &[(&str, &str)]) -> String {
    render_as(source, vars, EnvAccess::Allowed).expect_err(source)
}

fn invalid(source: &str) -> String {
    parse(source).expect_err(source).to_string()
}

#[test]
fn a_loop_writes_the_list_a_variable_selects() {
    let source =
        "{% for i, model in data.models[PROFILE] %}\nmodel.${i} = ${model}\n{% endfor %}\n";
    assert_eq!(
        rendered(source, &[("PROFILE", "standard")]),
        "model.0 = model-a\nmodel.1 = model-b\n"
    );
    assert_eq!(rendered(source, &[("PROFILE", "experimental")]), "");
}

#[test]
fn scalars_are_written_as_inline_templates_write_them_and_never_parsed_again() {
    assert_eq!(
        rendered("${data.token} ${data.ratio} ${data.off} ${1 + 2}", &[]),
        "${env.TOKEN} 1.5 false 3"
    );
    assert_eq!(
        rendered("${value}", &[("value", "{% if $${x} %}")]),
        "{% if ${x} %}"
    );
}

#[test]
fn a_predicate_follows_batfiles_truthiness() {
    let source = "{% if work %}on{% else %}off{% endif %}";
    for (value, expected) in [("yes", "on"), ("1", "on"), ("no", "off"), ("", "off")] {
        assert_eq!(rendered(source, &[("work", value)]), expected, "{value:?}");
    }
    let error = failed(source, &[("work", "s3cret")]);
    assert!(error.contains("a value in it is not a boolean"), "{error}");
    assert!(!error.contains("s3cret"), "{error}");
}

#[test]
fn a_collection_or_namespace_is_not_written_as_text() {
    for source in [
        "${data.none}",
        "${data.models}",
        "${data}",
        "${env}",
        "${data.none.join}",
    ] {
        let error = failed(&format!("a\n {source}"), &[]);
        assert_eq!(
            error,
            "agent/models.tmpl cannot be rendered at line 2, column 2: its value is not a \
             string, number, or boolean"
        );
    }
}

#[test]
fn a_loop_may_bind_the_name_of_a_namespace_it_then_indexes() {
    assert_eq!(
        rendered(
            "{% for i, vars in [['a'], ['b']] %}${vars[0]}{% endfor %}",
            &[]
        ),
        "ab"
    );
    assert!(invalid("{% for vars in [['a']] %}{% endfor %}${vars[0]}").contains("must name a"));
}

#[test]
fn a_loop_binding_shadows_a_variable_and_a_namespace_only_in_its_body() {
    assert_eq!(
        rendered(
            "${x}{% for x in ['in'] %}${x}{% endfor %}${x}\
             {% for env in ['bound'] %}${env}{% endfor %}${env.TOKEN}",
            &[("x", "-")]
        ),
        "-in-bounds3cret"
    );
}

#[test]
fn a_skipped_branch_reads_nothing() {
    let host = host();
    let scope = scope(&[("on", "true"), ("broken", "${nope}")], &host);
    let bindings = Bindings::new(&scope, &host);
    let text = parse("{% if on %}a{% else %}${broken}${data.nope}{% endif %}${vars.broken}")
        .expect("valid")
        .render(&TemplateScope::new(&bindings, EnvAccess::Allowed))
        .expect("the failing branch is skipped");
    assert_eq!(text, "a");
    assert_eq!(
        bindings.reads().into_iter().collect::<Vec<_>>(),
        ["broken", "on"],
        "`data` is not a variable, and `vars.broken` is the only read of `broken`"
    );
    let error = failed("${broken}", &[("broken", "${nope}")]);
    assert!(
        error.contains("`broken` has no value (`nope` is not declared)"),
        "{error}"
    );
}

#[test]
fn a_denied_environment_fails_where_it_is_read_and_only_if_it_is() {
    let corporate = ItemId::try_from("corporate".to_owned()).expect("valid ID");
    let denied = EnvAccess::DeniedBy(&corporate);
    for (source, column) in [
        ("${env.TOKEN}", 7),
        ("{% if env['TOKEN'] == 'x' %}{% endif %}", 7),
        ("{% for x in [env.TOKEN] %}{% endfor %}", 14),
        ("${ {'e': env}['e'].TOKEN }", 4),
        ("{% for e in [env] %}${e.TOKEN}{% endfor %}", 23),
    ] {
        let error = render_as(source, &[], denied).expect_err(source);
        assert!(
            error.contains("sets `allow-env-templates = true`") && !error.contains("s3cret"),
            "{source}: {error}"
        );
        // The failing subexpression, which starts at or before the lookup itself.
        let start = error
            .split_once("line 1, column ")
            .and_then(|(_, rest)| rest.split_once(':'))
            .and_then(|(column, _)| column.parse::<usize>().ok())
            .expect("a location");
        assert!(start <= column, "{source}: {error}");
        assert!(
            render_as(source, &[], EnvAccess::Allowed).is_ok(),
            "{source}"
        );
    }
    let skipped = "{% if false %}${env.TOKEN}{% endif %}${false && env.TOKEN}";
    assert_eq!(render_as(skipped, &[], denied).as_deref(), Ok("false"));
}

#[test]
fn what_cannot_be_iterated_is_named_by_type() {
    for (source, what) in [
        ("{% for x in data.token %}{% endfor %}", "a string"),
        ("{% for x in data %}{% endfor %}", "a data namespace"),
        (
            "{% for x in data.models %}{% endfor %}",
            "a dictionary with one name",
        ),
    ] {
        let error = failed(source, &[]);
        assert!(
            error.starts_with(&format!(
                "agent/models.tmpl cannot be rendered at line 1, column 13: cannot iterate {what}"
            )),
            "{error}"
        );
    }
}

#[test]
fn a_nested_dictionary_entry_takes_an_explicit_key() {
    assert_eq!(rendered("${data.providers[0]['name']}", &[]), "local");
    let error = failed("${data.providers[0].name}", &[]);
    assert!(error.contains("write `['name']` to read"), "{error}");
}

#[test]
fn computed_keys_and_source_text_are_left_out_of_errors() {
    for source in [
        "${data[secret]}",
        "${data.models[secret]}",
        "${data.none[secret]}",
        "${'marker' == 'x' && secret}${1 + secret}",
    ] {
        let error = failed(source, &[("secret", "hunter2")]);
        assert!(error.contains("line 1, column "), "{error}");
        assert!(
            !error.contains("hunter2") && !error.contains("marker") && !error.contains("secret"),
            "{source}: {error}"
        );
    }
}

#[test]
fn a_syntax_error_gives_its_place_and_no_snippet() {
    assert_eq!(
        invalid("{% if a %}\n  {% elif b %}{% endfor secret %}"),
        "agent/models.tmpl is not a valid template at line 2, column 25: expected '%}', found \
         'secret'"
    );
    // The message may quote the directive it is about, and nothing around it.
    let error = invalid(
        "MARKER\n{% for x in y %} MARKER\n{% elif env.PASSWORD\t== 'x' %}{% endfor %} MARKER",
    );
    assert!(
        error.starts_with(
            "agent/models.tmpl is not a valid template at line 3, column 1: unexpected"
        ),
        "{error}"
    );
    assert!(error.contains("line 2"), "{error}");
    assert!(!error.contains("MARKER") && !error.contains('^'), "{error}");
    assert!(!error.contains(['\n', '\t']), "{error}");

    let error = invalid("é ${vars[which]}");
    assert!(
        error.starts_with(
            "agent/models.tmpl is not a valid template at line 1, column 5: `vars` must name a \
             variable"
        ),
        "{error}"
    );
}

#[test]
fn a_value_from_the_environment_is_left_out_of_errors() {
    for source in [
        "MARKER ${1 + env.TOKEN}",
        "MARKER ${data[env.TOKEN]}",
        "MARKER ${data.models[env.TOKEN]}",
        "MARKER ${env.TOKEN}{% if env.TOKEN %}{% endif %}",
        "MARKER {% for x in env.TOKEN %}{% endfor %}",
    ] {
        let error = failed(source, &[]);
        assert!(error.contains("line 1, column "), "{error}");
        assert!(
            !error.contains("s3cret") && !error.contains("MARKER"),
            "{source}: {error}"
        );
    }
}

#[test]
fn a_byte_order_mark_is_kept_and_is_not_part_of_the_first_line() {
    assert_eq!(rendered("\u{feff}", &[]), "\u{feff}");
    assert_eq!(
        rendered("\u{feff}{% if true %}\r\nx\r\n{% endif %}", &[]),
        "\u{feff}x\r\n"
    );
    let error = failed("\u{feff}${data.nope}", &[]);
    assert!(error.contains("line 1, column 3"), "{error}");
}

#[test]
fn blocks_nest_to_a_fixed_depth() {
    let nested = |depth: usize| {
        format!(
            "{}x{}",
            "{% if true %}".repeat(depth),
            "{% endif %}".repeat(depth)
        )
    };
    assert_eq!(rendered(&nested(MAX_BLOCK_DEPTH), &[]), "x");
    let error = invalid(&nested(MAX_BLOCK_DEPTH + 1));
    assert!(
        error.contains("block nesting exceeds 256 levels"),
        "{error}"
    );
}

/// A template running its innermost, empty loop body 10^`digits` times, after `before`.
fn counting(digits: usize, before: &str) -> String {
    format!(
        "{before}{}{}",
        "{% for x in [0,1,2,3,4,5,6,7,8,9] %}".repeat(digits),
        "{% endfor %}".repeat(digits)
    )
}

#[test]
fn iterations_are_counted_over_every_loop_of_a_render() {
    // 11,110 iterations, in nested loops.
    let block = counting(4, "");
    assert_eq!(rendered(&block.repeat(9), &[]), "");
    let error = failed(&block.repeat(10), &[]);
    assert!(
        error.contains("template iteration limit exceeded; a template file may run 100,000 loop"),
        "{error}"
    );
}

#[test]
fn output_bytes_count_literal_text() {
    // Two bytes of UTF-8 per character.
    let mut text = "é".repeat(MAX_OUTPUT_BYTES / 2);
    assert_eq!(rendered(&text, &[]).len(), MAX_OUTPUT_BYTES);
    text.push_str("\n${'x'}");
    let error = failed(&text, &[]);
    assert!(
        error.contains("template output bytes limit exceeded; a template file may run")
            && error.contains("16 MiB")
            && !error.contains('é'),
        "{}",
        &error[..200.min(error.len())]
    );
}
