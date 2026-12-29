//! CLI tests for a leaf's [structured data](../../docs/variables.md#data): the values `[data]`
//! holds, how expressions read them, and machine-local `data.toml`.

use crate::support::*;

/// Data holding every kind of value.
const DATA: &str = r#"[vars]
key = "models"
which = "secret-key"

[data]
models = ["model-a", "model-b"]
none = []
debug = false
timeout = 30
ratio = 1.5
blank = ""
literal = "${env.TOKEN} $${x}"
"dotted.key" = "quoted"
nothing = {}

[[data.providers]]
name = "local"
models = ["model-a"]
limits = { ports = [80, 443] }

[[data.providers]]
name = "hosted"
"#;

fn leaf(manifest: &str) -> Tree {
    let tree = Tree::new();
    tree.write_manifest(manifest);
    tree
}

/// What `vars eval` prints for `template`, without the newline.
fn eval(tree: &Tree, template: &str) -> String {
    let assertion = tree
        .batfiles()
        .args(["--quiet", "vars", "eval", template])
        .assert()
        .success();
    stdout_of(&assertion)
        .strip_suffix('\n')
        .expect("a line")
        .to_owned()
}

/// Why `vars eval` cannot evaluate `template`.
fn refused(tree: &Tree, template: &str) -> String {
    let assertion = tree
        .batfiles()
        .args(["vars", "eval", template])
        .assert()
        .failure()
        .code(1);
    assert_eq!(stdout_of(&assertion), "");
    stderr_of(&assertion)
}

#[test]
fn expressions_read_every_kind_of_value() {
    let tree = leaf(DATA);
    for (template, expected) in [
        ("${data.models[1]}", "model-b"),
        ("${data['models'][0]}", "model-a"),
        ("${data[key][0]}", "model-a"),
        ("${data.models.length}", "2"),
        ("${data.none.length}", "0"),
        ("${data.nothing == {}}", "true"),
        ("${data.debug}", "false"),
        ("${data.timeout + 1}", "31"),
        ("${data.ratio * 2}", "3"),
        ("[${data.blank}]", "[]"),
        ("${data['dotted.key']}", "quoted"),
        ("${data.providers[0]['name']}", "local"),
        ("${data.providers[0]['limits']['ports'][1]}", "443"),
        ("${data.providers[1]['name']}", "hosted"),
    ] {
        assert_eq!(eval(&tree, template), expected, "{template}");
    }
}

#[test]
fn a_string_holding_template_syntax_is_literal() {
    let tree = leaf(DATA);
    let assertion = tree
        .batfiles()
        .args(["--quiet", "vars", "eval", "${data.literal}"])
        .env("TOKEN", "s3cret")
        .assert()
        .success();
    assert_eq!(stdout_of(&assertion), "${env.TOKEN} $${x}\n");
}

#[test]
fn a_bare_name_is_a_variable_and_never_data() {
    let tree =
        leaf("[vars]\nmodels = \"a variable\"\n\n[data]\nmodels = \"data\"\nother = \"x\"\n");
    assert_eq!(eval(&tree, "${models}/${data.models}"), "a variable/data");
    assert!(refused(&tree, "${other}").contains("`other` is not declared"));
}

#[test]
fn a_missing_key_fails_only_where_it_is_read() {
    let tree = leaf(DATA);
    assert_eq!(eval(&tree, "${false && data.nope}"), "false");
    let error = refused(&tree, "${data.nope}");
    assert!(error.contains("`data` has no key `nope`"), "{error}");
    for template in ["${data[which]}", "${data.providers[0][which]}"] {
        let error = refused(&tree, template);
        assert!(!error.contains("secret-key"), "{template}: {error}");
    }
}

#[test]
fn a_collection_and_the_namespace_are_not_text() {
    let tree = leaf(DATA);
    for template in [
        "${data}",
        "${data.models}",
        "${data.none}",
        "${data.nothing}",
    ] {
        let error = refused(&tree, template);
        assert!(
            error.contains("is not a string, number, or boolean"),
            "{template}: {error}"
        );
    }
}

#[test]
fn conditions_guards_and_fields_read_data() {
    let tree = leaf(
        r#"[vars.size]
cases = [
  { when = "data.models.length > 1", value = "${data.names['large']}" },
  { value = "small" },
]

[data]
models = ["a", "b"]
on = "yes"
off = 0
names = { large = "big" }

[[actions]]
type = "create-dir"
dest = "~/${size}-${data.models[0]}"
when = "data.on"

[[actions]]
type = "create-dir"
dest = "~/not-off"
unless = "data.off"

[[actions]]
type = "create-dir"
dest = "~/on-off"
when = "data.off"

[[actions]]
type = "create-dir"
id = "unknown"
dest = "~/unknown"
unless = "data.nope"
"#,
    );
    let assertion = tree.batfiles().arg("sync").assert().success();
    assert!(tree.home("big-a").is_dir());
    assert!(tree.home("not-off").is_dir());
    assert!(!tree.home("on-off").exists());
    assert!(!tree.home("unknown").exists());
    let stderr = stderr_of(&assertion);
    assert!(stderr.contains("`data` has no key `nope`"), "{stderr}");
}

#[test]
// Runs `echo`.
#[cfg(unix)]
fn a_dynamic_command_reads_data() {
    let tree = leaf(
        "[vars]\nfirst = { command = [\"echo\", \"${data.models[0]}\"] }\n\n[data]\nmodels = [\"a\"]\n",
    );
    assert_eq!(eval(&tree, "${first}"), "a");
}

#[test]
fn data_is_reserved_wherever_a_variable_is_named() {
    for manifest in [
        "[vars]\ndata = \"x\"\n",
        r#"[remotes.corporate]
type = "git"
url = "https://git.example.com/dotfiles.git"

[[actions]]
type = "include-remote"
remote = "corporate"
vars = { data = "x" }
"#,
    ] {
        let error = rejected(manifest);
        assert!(
            error.contains("`data`") && error.contains("reserved"),
            "{error}"
        );
    }

    let tree = leaf("[data]\nx = \"kept\"\n");
    for args in [
        ["vars", "set", "data", "x"].as_slice(),
        &["vars", "get", "data"],
        &["sync", "--var", "data=x"],
    ] {
        let assertion = tree.batfiles().args(args).assert().failure();
        let stderr = stderr_of(&assertion);
        assert!(stderr.contains("reserved"), "{args:?}: {stderr}");
    }
    let assertion = tree
        .batfiles()
        .args(["vars", "eval", "${data.x}"])
        .env("BATFILES_VAR_data", "hunter2")
        .assert()
        .success();
    assert_eq!(stdout_of(&assertion), "kept\n");
    let stderr = stderr_of(&assertion);
    // Windows uppercases the name at capture, which makes it an ordinary variable.
    #[cfg(unix)]
    assert!(stderr.contains("BATFILES_VAR_data"), "{stderr}");
    assert!(!stderr.contains("hunter2"), "{stderr}");

    tree.write_machine_vars("data = \"x\"\n");
    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    assert!(stderr_of(&assertion).contains("reserved"));
}

/// Values no data may hold, with what the error calls each.
const UNSUPPORTED: [(&str, &str, &str); 8] = [
    ("when = 2026-01-02", "`when`", "a date or time"),
    ("when = 2026-01-02T03:04:05Z", "`when`", "a date or time"),
    ("when = 03:04:05", "`when`", "a date or time"),
    ("a = nan", "`a`", "NaN or an infinity"),
    ("a = -inf", "`a`", "NaN or an infinity"),
    ("a = [1, [inf]]", "`a[1][0]`", "NaN or an infinity"),
    (
        "a = { b = [{ c = 03:04:05 }] }",
        "`a.b[0].c`",
        "a date or time",
    ),
    ("a.b = nan", "`a.b`", "NaN or an infinity"),
];

#[test]
fn an_unsupported_value_is_a_load_error_naming_its_key() {
    for (line, key, what) in UNSUPPORTED {
        let in_manifest = rejected(&format!("[data]\n{line}\n"));
        let in_inclusion = rejected(&format!(
            r#"[remotes.corporate]
type = "git"
url = "https://git.example.com/dotfiles.git"

[[actions]]
type = "include-remote"
remote = "corporate"

[actions.data]
{line}
"#
        ));
        for error in [in_manifest, in_inclusion] {
            assert!(
                error.contains(key) && error.contains(what),
                "{line}: {error}"
            );
        }

        let tree = leaf("");
        tree.write_machine_data(&format!("{line}\n"));
        let error = refused(&tree, "x");
        assert!(
            error.contains("data.toml") && error.contains(key) && error.contains(what),
            "{line}: {error}"
        );
    }
    let too_large = rejected("[data]\na = 9223372036854775808\n");
    assert!(too_large.contains("line 2"), "{too_large}");
}

/// The start of an action including a remote, for a field to follow.
const INCLUSION: &str = r#"[remotes.corporate]
type = "git"
url = "https://git.example.com/dotfiles.git"

[[actions]]
type = "include-remote"
remote = "corporate"
"#;

/// What refuses a value that nests too deep.
const TOO_DEEP: &str = "a value cannot nest more than 128 arrays and tables";

#[test]
fn data_nested_too_deep_is_a_load_error() {
    let value = nested_tables(40, 50);
    let error = refused(&leaf(&format!("[data]\na = {value}\n")), "x");
    assert!(error.contains(TOO_DEEP), "{error}");

    let deepest = nested_tables(2, 64);
    let assigned = |value: &str| {
        format!(
            "[[actions]]\ntype = \"edit-config\"\ndest = \"~/x.json\"\n\
             values = [{{ path = [\"a\"], value = {value} }}]\n"
        )
    };
    let data = |value: &str| format!("[data]\na = {value}\n");
    for manifest in [data(&deepest), assigned(&deepest)] {
        assert_eq!(eval(&leaf(&manifest), "x"), "x");
    }
    let past = format!("[{deepest}]");
    for manifest in [data(&past), assigned(&past)] {
        let error = refused(&leaf(&manifest), "x");
        assert!(error.contains(TOO_DEEP), "{error}");
    }
}

#[test]
fn machine_data_nested_too_deep_is_a_load_error() {
    let deepest = nested_tables(2, 64);
    let past = format!("[{deepest}]");
    let tree = leaf("");
    // A manifest's sections are keys like any other here.
    for key in ["a", "data", "actions"] {
        tree.write_machine_data(&format!("b = 1\n{key} = {deepest}\n"));
        assert_eq!(eval(&tree, "x"), "x");
        // Past the limit by one, and far enough to overflow the stack if it were parsed.
        for value in [&past, &nested_tables(40, 50)] {
            tree.write_machine_data(&format!("b = 1\n{key} = {value}\n"));
            let error = refused(&tree, "x");
            assert!(
                error.contains("data.toml")
                    && error.contains("at line 2, column ")
                    && error.contains(TOO_DEEP),
                "{key}: {error}"
            );
        }
    }

    // The same depths, half of each written with a header.
    let header = |parts: usize| {
        let name = vec!["data"; parts].join(".");
        format!("[{name}]\nx = {}\n", nested_tables(1, 64))
    };
    tree.write_machine_data(&header(64));
    assert_eq!(eval(&tree, "x"), "x");
    tree.write_machine_data(&header(65));
    let error = refused(&tree, "x");
    assert!(error.contains(TOO_DEEP), "{error}");
}

#[test]
fn data_must_be_a_table() {
    for (value, what) in [
        ("[1]", "sequence"),
        ("\"text\"", "string \"text\""),
        ("12345", "integer `12345`"),
        ("1.5", "floating point `1.5`"),
        ("true", "boolean `true`"),
        ("2026-12-23", "a date or time"),
        ("12:12:00", "a date or time"),
        ("2026-12-23T12:12:00Z", "a date or time"),
    ] {
        for before in ["", INCLUSION] {
            let error = rejected(&format!("{before}data = {value}\n"));
            assert!(
                error.contains(&format!("invalid type: {what}, expected a table of data")),
                "{before}{value}: {error}"
            );
        }
    }
}

#[test]
fn an_error_in_data_names_its_place_and_quotes_the_line() {
    // An unsupported value, a missing one, and one with no quotes.
    for (value, problem) in [
        ("2026-12-23", "`access.since` holds a date or time"),
        ("", "invalid"),
        ("unquoted", ""),
    ] {
        let line = format!("access = {{ kind = \"token\", since = {value} }}");

        let tree = leaf("");
        tree.write_machine_data(&format!("\n{line}\n"));
        let in_machine_file = refused(&tree, "x");
        assert!(in_machine_file.contains("data.toml"), "{in_machine_file}");

        let in_manifest = rejected(&format!("[data]\n{line}\n"));
        for error in [&in_machine_file, &in_manifest] {
            assert!(
                error.contains("at line 2, column ")
                    && error.contains(&format!("2 | {line}\n"))
                    && error.contains(problem),
                "{line}: {error}"
            );
        }

        let in_inclusion = rejected(&format!("{INCLUSION}\n[actions.data]\n{line}\n"));
        assert!(in_inclusion.contains("at line "), "{in_inclusion}");
    }
}

/// A manifest whose data a machine overrides.
const DEFAULTS: &str = r#"[data]
packages = ["git", "curl"]
debug = false

[data.models]
best = "big-model"
worst = "bad-model"
"#;

#[test]
fn a_machine_key_replaces_the_whole_value() {
    // One value, in the three ways TOML writes it.
    for document in [
        "models.best = \"some-okay-model\"\n",
        "models = { best = \"some-okay-model\" }\n",
        "[models]\nbest = \"some-okay-model\"\n",
    ] {
        let tree = leaf(DEFAULTS);
        tree.write_machine_data(document);
        assert_eq!(eval(&tree, "${data.models['best']}"), "some-okay-model");
        assert_eq!(eval(&tree, "${data.models.keys().length}"), "1");
        refused(&tree, "${data.models['worst']}");
        assert_eq!(eval(&tree, "${data.packages.length}"), "2");
    }
}

#[test]
fn a_machine_key_can_be_new_empty_or_of_another_type() {
    let tree = leaf(DEFAULTS);
    tree.write_machine_data("packages = []\ndebug = \"verbose\"\nmodels = 3\nextra = { a = 1 }\n");
    assert_eq!(eval(&tree, "${data.packages.length}"), "0");
    assert_eq!(eval(&tree, "${data.debug}"), "verbose");
    assert_eq!(eval(&tree, "${data.models}"), "3");
    assert_eq!(eval(&tree, "${data.extra['a']}"), "1");
}

#[test]
fn a_machine_file_has_no_wrapper_and_an_empty_one_overrides_nothing() {
    let tree = leaf(DEFAULTS);
    tree.write_machine_data("");
    assert_eq!(eval(&tree, "${data.debug}"), "false");
    tree.write_machine_data("[data]\ndebug = true\n");
    assert_eq!(
        eval(&tree, "${data.debug}/${data.data['debug']}"),
        "false/true"
    );
}

#[test]
fn the_configuration_directory_decides_which_machine_file_is_read() {
    let tree = leaf(DEFAULTS);
    tree.write_machine_data("debug = \"default\"\n");
    let other = tree.path("other");
    std::fs::create_dir(&other).expect("a directory");
    std::fs::write(other.join("data.toml"), "debug = \"other\"\n").expect("a file");
    let assertion = tree
        .batfiles()
        .arg("--config-dir")
        .arg(&other)
        .args(["vars", "eval", "${data.debug}"])
        .assert()
        .success();
    assert_eq!(stdout_of(&assertion), "other\n");
}

#[test]
fn a_machine_file_that_cannot_be_used_fails_the_command() {
    let tree = leaf(&format!("{DEFAULTS}\n{}", one_create_dir("~/made")));
    tree.write_machine_data("debug = \n");
    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    let stderr = stderr_of(&assertion);
    assert!(stderr.contains("data.toml"), "{stderr}");
    assert!(!tree.home("made").exists());

    let unreadable = leaf(DEFAULTS);
    std::fs::create_dir(unreadable.path("config").join("data.toml")).expect("a directory");
    let error = refused(&unreadable, "x");
    assert!(error.contains("data.toml"), "{error}");
}

#[test]
fn leaving_out_the_manifest_leaves_the_machine_file() {
    let tree = leaf(DEFAULTS);
    tree.write_machine_data("extra = \"machine\"\n");
    let run = |template: &str| {
        tree.batfiles()
            .args(["--quiet", "vars", "eval", "--no-manifest-vars", template])
            .assert()
    };
    assert_eq!(stdout_of(&run("${data.extra}").success()), "machine\n");
    let error = stderr_of(&run("${data.debug}").failure().code(1));
    assert!(error.contains("`data` has no key `debug`"), "{error}");
}

/// A manifest selecting one of its model lists through a variable.
const PROFILES: &str = r#"[vars.MODEL_PROFILE]
cases = [
  { when = "facts.arch == '{arch}'", value = "lightweight" },
  { value = "standard" },
]

[data.models]
lightweight = ["model-a", "model-b"]
standard = ["model-a", "model-b", "model-c"]
experimental = ["model-d", "model-e"]
"#;

#[test]
fn a_variable_selects_an_entry_from_every_layer_that_sets_it() {
    const FIRST_AND_LENGTH: &str =
        "${data.models[MODEL_PROFILE][0]}/${data.models[MODEL_PROFILE].length}";
    let here = leaf(&PROFILES.replace("{arch}", std::env::consts::ARCH));
    assert_eq!(eval(&here, FIRST_AND_LENGTH), "model-a/2");

    let tree = leaf(&PROFILES.replace("{arch}", "another"));
    assert_eq!(eval(&tree, FIRST_AND_LENGTH), "model-a/3");

    tree.batfiles()
        .args(["vars", "set", "MODEL_PROFILE", "experimental"])
        .assert()
        .success();
    assert_eq!(eval(&tree, FIRST_AND_LENGTH), "model-d/2");

    let mut from_environment = tree.batfiles();
    from_environment
        .args(["--quiet", "vars", "eval", FIRST_AND_LENGTH])
        .env("BATFILES_VAR_MODEL_PROFILE", "standard");
    assert_eq!(
        stdout_of(&from_environment.assert().success()),
        "model-a/3\n"
    );
    assert_eq!(
        stdout_of(
            &from_environment
                .args(["--var", "MODEL_PROFILE=lightweight"])
                .assert()
                .success()
        ),
        "model-a/2\n"
    );
}

#[test]
fn a_fact_indexes_data_directly() {
    let tree = leaf(&format!(
        "[data.packages]\n{} = [\"here\"]\n",
        std::env::consts::ARCH
    ));
    assert_eq!(eval(&tree, "${data.packages[facts.arch][0]}"), "here");
}

#[test]
fn a_variable_read_through_data_orders_evaluation_and_data_does_not() {
    // `a` reads `z`, which is worked out first although it sorts later.
    let tree = leaf(
        "[vars]\na = \"${data.of[z]}\"\nz = \"${'k'}\"\n\n[data]\na = \"no cycle\"\nof = { k = \"v\" }\n",
    );
    assert_eq!(eval(&tree, "${a}/${data.a}"), "v/no cycle");

    let cycle = leaf("[vars]\na = \"${data.of[a]}\"\n");
    assert!(refused(&cycle, "x").contains("cycle"));
}
