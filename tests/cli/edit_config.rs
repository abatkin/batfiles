//! CLI tests for the `edit-config` action: when it edits, what it leaves alone, which files and
//! manifests it refuses, what its expressions and templates can read, and what its output may show. The bytes
//! each format's edits produce are covered beside the editor, in `src/action/edit_config/`.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::support::*;

/// A value a destination or the environment holds, which no output may show.
const SECRET: &str = "hunter2-secret";

/// The same settings in every format: a credential the user keeps there, a list, and a flag.
const FORMATS: [(&str, &str); 4] = [
    (
        "json",
        "{\n  \"token\": \"hunter2-secret\",\n  \"models\": [\"old\"],\n  \"on\": true\n}\n",
    ),
    (
        "jsonc",
        "{\n  // Mine.\n  \"token\": \"hunter2-secret\",\n  \"models\": [\"old\"],\n  \
         \"on\": true,\n}\n",
    ),
    (
        "toml",
        "# Mine.\ntoken = 'hunter2-secret'\nmodels = [\"old\"]\non = true\n",
    ),
    (
        "yaml",
        "# Mine.\ntoken: 'hunter2-secret'\nmodels: [old]\n\"on\": true\n",
    ),
];

/// One `edit-config` of `~/<dest>`, with the ID `edit`, `fields` added, and each of `values`
/// written as an inline table.
fn edit(dest: &str, fields: &str, values: &[&str]) -> String {
    format!(
        "[[actions]]\ntype = \"edit-config\"\nid = \"edit\"\ndest = \"~/{dest}\"\n{fields}\n\
         values = [\n{}\n]\n",
        values.join(",\n")
    )
}

fn leaf(manifest: &str) -> Tree {
    let tree = Tree::new();
    tree.write_manifest(manifest);
    tree
}

fn read(tree: &Tree, name: &str) -> String {
    fs::read_to_string(tree.home(name)).unwrap_or_else(|error| panic!("`{name}`: {error}"))
}

fn write(tree: &Tree, name: &str, text: &str) {
    fs::write(tree.home(name), text).expect("a destination");
}

fn json(tree: &Tree, name: &str) -> serde_json::Value {
    serde_json::from_str(&read(tree, name)).expect("JSON")
}

/// The file's modification time after setting it to a moment no run would.
fn age(path: &Path) -> SystemTime {
    let then = SystemTime::now() - Duration::from_secs(3600);
    let file = fs::File::options()
        .write(true)
        .open(path)
        .expect("the file");
    file.set_modified(then).expect("an old timestamp");
    modified(path)
}

fn modified(path: &Path) -> SystemTime {
    fs::metadata(path)
        .and_then(|found| found.modified())
        .expect("a timestamp")
}

fn has_succeeded(tree: &Tree) -> bool {
    runs_toml(tree).exists() && runs_document(tree).contains("success-generation")
}

/// Everything a run could have left in the home or in `runs.toml`.
fn traces(tree: &Tree) -> (Vec<String>, Option<String>) {
    let runs = fs::read_to_string(runs_toml(tree)).ok();
    (snapshot(&tree.path("home")), runs)
}

#[test]
fn an_edit_keeps_local_settings_and_a_local_edit_causes_none() {
    let follower = "[[actions]]\ntype = \"copy\"\nid = \"follower\"\nsource = \"seed\"\n\
                    dest = \"~/followed\"\ntrigger = { after = \"edit\" }\n";
    for (format, original) in FORMATS {
        let dest = format!("f.{format}");
        let tree = leaf(&format!(
            "[data]\nmodels = [\"old\"]\n\n{}{follower}",
            edit(
                &dest,
                "",
                &[r#"{ path = ["models"], expression = "data.models" }"#]
            )
        ));
        tree.repo_file("seed", "followed\n");
        write(&tree, &dest, original);
        // Whether the follower ran: it installs its file wherever it finds none.
        let followed = |args: &[&str]| {
            let _ = fs::remove_file(tree.home("followed"));
            let stderr = ok(&tree, args);
            (tree.home("followed").exists(), stderr)
        };
        // The follower's first success is owed to it alone.
        followed(&["sync"]);

        // The user's own edit elsewhere in the file: nothing to do, and nothing triggered.
        let local = original.replace("true", "false");
        write(&tree, &dest, &local);
        let before = age(&tree.home(&dest));
        let (ran, stderr) = followed(&["sync", "-v"]);
        assert!(!ran, "a match is not a change:\n{stderr}");
        assert!(stderr.contains("unchanged "), "{stderr}");
        assert_eq!(modified(&tree.home(&dest)), before);
        assert!(backups_of(&tree.home(&dest)).is_empty());

        // A new list in the machine's data replaces that value alone.
        tree.write_machine_data("models = [\"new\", \"old\"]\n");
        let (ran, stderr) = followed(&["sync"]);
        assert!(ran, "{stderr}");
        assert!(stderr.contains("edited "), "{stderr}");
        let expected = local
            .replace("[\"old\"]", "[\"new\", \"old\"]")
            .replace("[old]", "[new, old]");
        assert_eq!(read(&tree, &dest), expected);
        assert_eq!(
            fs::read_to_string(backup_of(&tree.home(&dest))).expect("the backup"),
            local
        );

        let (ran, stderr) = followed(&["sync"]);
        assert!(!ran, "{stderr}");
        assert_eq!(backups_of(&tree.home(&dest)).len(), 1);
    }
}

#[test]
fn a_profile_selects_the_same_models_for_a_template_and_an_array() {
    let tree = leaf(&format!(
        r#"[vars.MODEL_PROFILE]
cases = [{{ when = "facts.os == '{}'", value = "lightweight" }}, {{ value = "none" }}]

[data.models]
lightweight = ["model-c", "model-b"]
standard = ["model-a"]

[[actions]]
type = "template"
source = "models.tmpl"
dest = "~/models.txt"
trigger = "always"

{}"#,
        std::env::consts::OS,
        edit(
            "settings.json",
            "",
            &[
                r#"{ path = ["provider", "availableModels"], expression = "data.models[MODEL_PROFILE]" }"#
            ]
        )
    ));
    tree.repo_file(
        "models.tmpl",
        "{% for model in data.models[MODEL_PROFILE] %}${model}\n{% endfor %}",
    );
    let selected = |args: &[&str], expected: &[&str]| {
        ok(&tree, args);
        let listed = read(&tree, "models.txt");
        assert_eq!(listed.lines().collect::<Vec<_>>(), expected);
        assert_eq!(
            json(&tree, "settings.json")["provider"]["availableModels"],
            serde_json::json!(expected)
        );
    };
    selected(&["sync"], &["model-c", "model-b"]);
    selected(&["sync", "--var", "MODEL_PROFILE=standard"], &["model-a"]);
    tree.write_machine_data("[models]\nlightweight = [\"mine\"]\nstandard = []\n");
    selected(&["sync"], &["mine"]);
    selected(&["sync", "--var", "MODEL_PROFILE=standard"], &[]);
}

#[test]
fn a_literal_and_an_expression_assign_the_same_typed_value() {
    let value = r#"{ on = false, none = [], more = {}, zero = 0, ratio = 2.0, list = [{ name = "x", tags = [[], [1]] }] }"#;
    let tree = leaf(&format!(
        "[data]\nvalue = {value}\n\n{}{}",
        edit(
            "literal.json",
            "",
            &[&format!("{{ path = [\"v\"], value = {value} }}")]
        ),
        edit(
            "expression.json",
            "",
            &[r#"{ path = ["v"], expression = "data.value" }"#]
        )
        .replace("\"edit\"", "\"other\"")
    ));
    ok(&tree, &["sync"]);
    let literal = json(&tree, "literal.json");
    assert_eq!(
        literal["v"],
        serde_json::json!({
            "on": false, "none": [], "more": {}, "zero": 0, "ratio": 2.0,
            "list": [{ "name": "x", "tags": [[], [1]] }],
        })
    );
    assert!(literal["v"]["zero"].is_i64() && literal["v"]["ratio"].is_f64());
    assert_eq!(read(&tree, "expression.json"), read(&tree, "literal.json"));
}

#[test]
fn a_literal_is_not_a_template_and_a_key_is_not_a_path() {
    let tree = leaf(&edit(
        "f.json",
        "",
        &[
            r#"{ path = ["a.b"], value = "${env.TOKEN}" }"#,
            r#"{ path = ["a", "b"], value = 1 }"#,
            r#"{ path = ["*"], value = 2 }"#,
        ],
    ));
    ok(&tree, &["sync"]);
    assert_eq!(
        json(&tree, "f.json"),
        serde_json::json!({ "a.b": "${env.TOKEN}", "a": { "b": 1 }, "*": 2 })
    );
}

#[test]
fn a_template_assigns_text_where_an_expression_keeps_the_type() {
    let tree = leaf(&format!(
        "[data]\nport = 8080\n\n{}",
        edit(
            "f.json",
            "",
            &[
                r#"{ path = ["typed"], expression = "data.port" }"#,
                r#"{ path = ["text"], template = "${data.port}" }"#,
                r#"{ path = ["flag"], template = "${data.port == 8080}" }"#,
                r#"{ path = ["mixed"], template = "bash ${env.TOOLS}/line.sh $${workspace} $1" }"#,
                r#"{ path = ["plain"], template = "8080" }"#,
                r#"{ path = ["empty"], template = "" }"#,
                r#"{ path = ["literal"], value = "$${a} ${data.port}" }"#,
            ]
        )
    ));
    let assertion = tree.batfiles().env("TOOLS", "/opt/t").arg("sync").assert();
    assertion.success();
    assert_eq!(
        json(&tree, "f.json"),
        serde_json::json!({
            "typed": 8080,
            "text": "8080",
            "flag": "true",
            "mixed": "bash /opt/t/line.sh ${workspace} $1",
            "plain": "8080",
            "empty": "",
            "literal": "$${a} ${data.port}",
        })
    );

    // The text matches itself on the next run, and a number in its place does not.
    let assign = [r#"{ path = ["a"], template = "${data.port}" }"#];
    for dest in ["f.json", "f.jsonc", "f.toml", "f.yaml"] {
        let tree = leaf(&format!(
            "[data]\nport = 8080\n\n{}",
            edit(dest, "", &assign)
        ));
        ok(&tree, &["sync"]);
        let text = read(&tree, dest);
        let stderr = ok(&tree, &["sync", "-v"]);
        assert!(stderr.contains("unchanged "), "{dest}: {stderr}");
        let number = text.replace("\"8080\"", "8080").replace("'8080'", "8080");
        assert_ne!(number, text, "{dest}");
        write(&tree, dest, &number);
        let stderr = ok(&tree, &["sync"]);
        assert!(stderr.contains("edited "), "{dest}: {stderr}");
    }
}

#[test]
fn an_assignment_has_exactly_one_source() {
    let (value, expression, template) = ("value = 1", "expression = \"1\"", "template = \"1\"");
    for (sources, has) in [
        (&[][..], "none of them"),
        (&[value, expression], "`value` and `expression`"),
        (&[value, template], "`value` and `template`"),
        (&[expression, template], "`expression` and `template`"),
        (
            &[value, expression, template],
            "`value` and `expression` and `template`",
        ),
    ] {
        let fields: Vec<&str> = [&[r#"path = ["a"]"#], sources].concat();
        let stderr = rejected(&edit(
            "f.json",
            "",
            &[&format!("{{ {} }}", fields.join(", "))],
        ));
        let expected = format!(
            "the assignment to `[\"a\"]` must have exactly one of `value`, `expression`, and \
             `template`; it has {has}"
        );
        assert!(stderr.contains(&expected), "{expected}:\n{stderr}");
    }
}

#[test]
fn a_collection_or_null_is_not_text_a_template_assigns() {
    let not_text = "its value is not a string, number, or boolean";
    for (template, expected) in [
        ("x ${data.list}", not_text),
        ("x ${data.table}", not_text),
        // The expression language has no null, so its name is a variable's.
        ("x ${null}", "`null` is not declared"),
    ] {
        let data = "[data]\nlist = [1]\ntable = { a = 1 }\n\n";
        let assign = format!("{{ path = [\"a\"], template = \"{template}\" }}");
        let tree = leaf(&format!("{data}{}", edit("f.json", "", &[&assign])));
        let stderr = fails(&tree, &["sync"]);
        let problem = |stderr: &str, field: &str| {
            let at = format!("{field} \"{template}\" ");
            let (_, problem) = stderr.split_once(&at).unwrap_or_else(|| panic!("{stderr}"));
            problem.lines().next().map(str::to_owned)
        };
        assert!(stderr.contains(expected), "{expected}:\n{stderr}");
        assert!(!tree.home("f.json").exists());

        // Any other template field refuses it in the same words.
        let tree = leaf(&format!("{data}{}", one_create_dir(template)));
        let other = fails(&tree, &["sync"]);
        assert_eq!(problem(&stderr, "template"), problem(&other, "dest"));
    }
}

#[test]
fn removing_an_assignment_leaves_its_value() {
    let one = r#"{ path = ["one"], value = 1 }"#;
    let tree = leaf(&edit(
        "f.yaml",
        "",
        &[one, r#"{ path = ["two"], value = 2 }"#],
    ));
    ok(&tree, &["sync"]);
    tree.write_manifest(&edit("f.yaml", "", &[one]));
    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "f.yaml"), "one: 1\ntwo: 2\n");
}

#[test]
fn actions_on_one_file_run_in_order_and_each_backs_it_up() {
    let second = edit(
        "f.toml",
        "",
        &[
            r#"{ path = ["a"], value = "second" }"#,
            r#"{ path = ["b"], value = 2 }"#,
        ],
    );
    let tree = leaf(&format!(
        "{}{}",
        edit("f.toml", "", &[r#"{ path = ["a"], value = "first" }"#]),
        second.replace("\"edit\"", "\"other\"")
    ));
    write(&tree, "f.toml", "a = 0\n");
    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "f.toml"), "a = \"second\"\nb = 2\n");
    assert_eq!(backups_of(&tree.home("f.toml")).len(), 2);
}

#[test]
fn a_missing_trigger_fills_only_the_paths_with_no_value() {
    let values = [
        r#"{ path = ["null"], expression = "nope.never" }"#,
        r#"{ path = ["off"], expression = "nope.never" }"#,
        r#"{ path = ["zero"], expression = "nope.never" }"#,
        r#"{ path = ["empty"], expression = "nope.never" }"#,
        r#"{ path = ["list"], expression = "nope.never" }"#,
        r#"{ path = ["object"], template = "${nope.never}" }"#,
        r#"{ path = ["new", "key"], expression = "'x' + 'y'" }"#,
        r#"{ path = ["new", "text"], template = "x${1 + 1}" }"#,
    ];
    let held = "{\"null\": null, \"off\": false, \"zero\": 0, \"empty\": \"\", \"list\": [], \
                \"object\": {}}";
    let tree = leaf(&edit("f.json", "trigger = \"missing\"", &values));
    write(&tree, "f.json", held);
    ok(&tree, &["sync"]);
    let expected = held.replace("{}}", "{}, \"new\": {\"key\": \"xy\", \"text\": \"x2\"}}");
    assert_eq!(read(&tree, "f.json"), expected);

    // Every path has a value now, so there is nothing to compare or evaluate.
    for args in [&["sync", "-v"][..], &["apply-action", "--id", "edit", "-v"]] {
        let stderr = ok(&tree, args);
        assert!(stderr.contains("unchanged "), "{stderr}");
        assert_eq!(read(&tree, "f.json"), expected);
    }
    // Refreshing compares them all, so their expressions and templates are evaluated.
    let stderr = fails(&tree, &["sync", "--refresh-content"]);
    assert!(stderr.contains("`nope` is not declared"), "{stderr}");
    assert_eq!(read(&tree, "f.json"), expected);
}

#[test]
fn a_template_for_a_path_that_is_there_is_parsed_but_not_evaluated() {
    let manifest = |template: &str| {
        let assign = format!("{{ path = [\"a\"], template = \"{template}\" }}");
        edit("f.json", "trigger = \"missing\"", &[&assign])
    };
    let tree = leaf(&manifest("${nope}"));
    write(&tree, "f.json", "{\"a\": 1}");
    ok(&tree, &["sync"]);
    let stderr = fails(&tree, &["sync", "--refresh-content"]);
    assert!(
        stderr.contains("template \"${nope}\" cannot be evaluated at character 3"),
        "{stderr}"
    );

    tree.write_manifest(&manifest("x ${1 +}"));
    let stderr = fails(&tree, &["sync"]);
    assert!(stderr.contains(&display(&tree.manifest())), "{stderr}");
    assert!(
        stderr.contains("action 1: template \"x ${1 +}\" is not a valid template"),
        "{stderr}"
    );
    assert_eq!(read(&tree, "f.json"), "{\"a\": 1}");
}

#[test]
fn applying_an_action_assigns_what_is_missing_and_refreshing_assigns_the_rest() {
    let values = [
        r#"{ path = ["a"], value = 1 }"#,
        r#"{ path = ["b"], value = 1 }"#,
    ];
    let tree = leaf(&edit("f.json", "trigger = \"missing\"", &values));
    write(&tree, "f.json", "{\"a\": 0}");
    ok(&tree, &["apply-action", "--id", "edit"]);
    assert_eq!(read(&tree, "f.json"), "{\"a\": 0, \"b\": 1}");
    ok(
        &tree,
        &["apply-action", "--id", "edit", "--refresh-content"],
    );
    assert_eq!(read(&tree, "f.json"), "{\"a\": 1, \"b\": 1}");

    // A trigger that is not due is not made so.
    let tree = leaf(&edit("f.json", "trigger = \"once\"", &values));
    ok(&tree, &["sync"]);
    write(&tree, "f.json", "{\"a\": 0}");
    ok(&tree, &["sync", "--refresh-content"]);
    assert_eq!(read(&tree, "f.json"), "{\"a\": 0}");
    // But `apply-action` waives it, and the trigger compares every path.
    ok(&tree, &["apply-action", "--id", "edit"]);
    assert_eq!(read(&tree, "f.json"), "{\"a\": 1, \"b\": 1}");
}

#[test]
fn no_overwrite_keeps_an_occupied_destination_unread() {
    let tree = leaf(&edit(
        "f.json",
        "trigger = \"once\"",
        &[r#"{ path = ["a"], expression = "nope" }"#],
    ));
    write(&tree, "f.json", "{\"b\": not json");
    let stderr = ok(&tree, &["sync", "-v", "--no-overwrite"]);
    assert!(stderr.contains("kept "), "{stderr}");
    assert_eq!(read(&tree, "f.json"), "{\"b\": not json");
    assert!(!has_succeeded(&tree), "keeping it uncompared is no success");

    // A vacant one is still created.
    let tree = leaf(&edit("f.json", "", &[r#"{ path = ["a"], value = 1 }"#]));
    ok(&tree, &["sync", "--no-overwrite"]);
    assert_eq!(read(&tree, "f.json"), "{\n  \"a\": 1\n}\n");
}

#[test]
fn a_conflict_is_asked_about_once_for_the_whole_file() {
    let answer = |answer: &'static str| {
        let tree = leaf(&edit(
            "f.json",
            "trigger = \"once\"",
            &[
                r#"{ path = ["a"], value = 1 }"#,
                r#"{ path = ["b"], value = 2 }"#,
            ],
        ));
        write(&tree, "f.json", "{\"a\": 0}");
        let assertion = tree
            .batfiles()
            .args(["sync", "--interactive"])
            .write_stdin(answer)
            .assert()
            .success();
        let stderr = stderr_of(&assertion);
        assert_eq!(stderr.matches("back up and replace").count(), 1, "{stderr}");
        tree
    };
    let edited = "{\"a\": 1, \"b\": 2}";
    let tree = answer("s\n");
    assert_eq!(read(&tree, "f.json"), "{\"a\": 0}");
    assert_eq!(entries(&tree.path("home")), ["f.json"]);
    assert!(!has_succeeded(&tree));

    let tree = answer("b\n");
    assert_eq!(read(&tree, "f.json"), edited);
    assert_eq!(backups_of(&tree.home("f.json")).len(), 1);
    assert!(has_succeeded(&tree));

    let tree = answer("o\n");
    assert_eq!(read(&tree, "f.json"), edited);
    assert_eq!(entries(&tree.path("home")), ["f.json"]);

    // A match is not a conflict, and is a success without a change.
    let tree = leaf(&edit(
        "f.json",
        "trigger = \"once\"",
        &[r#"{ path = ["a"], value = 1 }"#],
    ));
    write(&tree, "f.json", "{\"a\":1}");
    ok(&tree, &["sync", "--interactive"]);
    assert!(has_succeeded(&tree));
    assert!(!runs_document(&tree).contains("last-changed"));
}

/// The edited text may hold credentials, so none is on disk before the user agrees to it, and
/// what another program writes meanwhile is not lost.
#[test]
fn nothing_is_staged_while_the_prompt_waits_and_a_file_changed_meanwhile_is_kept() {
    use std::io::{Read as _, Write as _};
    use std::process::{Command, Stdio};

    let tree = leaf(&edit("f.json", "", &[r#"{ path = ["a"], value = 1 }"#]));
    write(&tree, "f.json", "{\"a\": 0}");
    let mut child = Command::new(assert_cmd::cargo::cargo_bin("batfiles"))
        .args(["sync", "--interactive"])
        .env("BATFILES_HOME", tree.path("home"))
        .env("BATFILES_DIR", tree.path("repo"))
        .env("BATFILES_CONFIG_DIR", tree.path("config"))
        .env("BATFILES_CACHE_DIR", tree.path("cache"))
        .env("BATFILES_STATE_DIR", tree.path("state"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("batfiles starts");
    let mut stderr = child.stderr.take().expect("a piped standard error");
    let mut said = Vec::new();
    let mut byte = [0_u8; 1];
    while !said.ends_with(b"skip (s)? [b]") {
        let read = stderr.read(&mut byte).expect("standard error");
        assert_ne!(read, 0, "no prompt: {}", String::from_utf8_lossy(&said));
        said.push(byte[0]);
    }
    let waiting = entries(&tree.path("home"));
    write(&tree, "f.json", "{\"a\": 0, \"theirs\": 1}");

    let mut stdin = child.stdin.take().expect("a piped standard input");
    stdin.write_all(b"b\n").expect("the answer");
    stderr.read_to_end(&mut said).expect("the rest");
    let said = String::from_utf8_lossy(&said);
    assert_eq!(child.wait().expect("batfiles exits").code(), Some(1));
    assert_eq!(waiting, ["f.json"], "something was staged");
    assert!(said.contains("it changed after batfiles read it"), "{said}");
    assert_eq!(entries(&tree.path("home")), ["f.json"]);
    assert_eq!(read(&tree, "f.json"), "{\"a\": 0, \"theirs\": 1}");
}

#[test]
fn a_dry_run_tells_an_edit_from_a_creation_a_match_and_an_error() {
    let tree = leaf(&edit(
        "deep/f.json",
        "trigger = \"once\"",
        &[r#"{ path = ["a", "b"], value = 1 }"#],
    ));
    let dry = |args: &[&str]| {
        let before = traces(&tree);
        let assertion = tree
            .batfiles()
            .args(["sync", "--dry-run", "-v"])
            .args(args)
            .assert();
        assert_eq!(traces(&tree), before, "{args:?}");
        assertion
    };
    let stderr = stderr_of(&dry(&[]).success());
    assert!(stderr.contains("would create "), "{stderr}");
    assert!(stderr.contains(r#"would assign ["a", "b"]"#), "{stderr}");

    fs::create_dir(tree.home("deep")).expect("a parent");
    write(&tree, "deep/f.json", "{\"a\": {\"b\": 1}}");
    let stderr = stderr_of(&dry(&[]).success());
    assert!(stderr.contains("unchanged "), "{stderr}");
    assert!(!stderr.contains("would "), "{stderr}");

    write(&tree, "deep/f.json", "{\"a\": {}}");
    let stderr = stderr_of(&dry(&[]).success());
    assert!(stderr.contains("would back up "), "{stderr}");
    assert!(stderr.contains("would edit "), "{stderr}");
    let stderr = stderr_of(&dry(&["--no-overwrite"]).success());
    assert!(stderr.contains("would keep "), "{stderr}");

    write(&tree, "deep/f.json", "{\"a\": []}");
    let stderr = stderr_of(&dry(&[]).code(1));
    assert!(stderr.contains(r#"leads through `["a"]`"#), "{stderr}");
}

#[test]
fn a_toml_table_with_a_subtables_header_above_its_dotted_keys_is_edited() {
    let tree = leaf(&edit(
        "f.toml",
        "",
        &[r#"{ path = ["a", "b", "v"], value = 1 }"#],
    ));
    let original = "[a.b.c]\nx = 1\n[a]\nb.y = 2\n";
    write(&tree, "f.toml", original);
    let stderr = ok(&tree, &["sync", "--dry-run"]);
    assert!(stderr.contains("would edit "), "{stderr}");
    assert_eq!(read(&tree, "f.toml"), original);
    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "f.toml"), format!("{original}b.v = 1\n"));
}

#[test]
fn an_expression_that_fails_is_quoted_as_written() {
    let tree = leaf(&edit(
        "f.json",
        "",
        &[r#"{ path = ["a"], expression = "[env.TOKEN, data.absent]" }"#],
    ));
    let assertion = tree.batfiles().env("TOKEN", SECRET).arg("sync").assert();
    let stderr = stderr_of(&assertion.code(1));
    assert!(stderr.contains("[env.TOKEN, data.absent]"), "{stderr}");
    assert!(!stderr.contains(SECRET), "{stderr}");
}

#[test]
fn a_format_is_named_by_the_extension_or_the_field() {
    let value = [r#"{ path = ["a"], value = 1 }"#];
    for (dest, fields, expected) in [
        ("f.json", "", "{\n  \"a\": 1\n}\n"),
        ("f.JSONC", "", "{\n  \"a\": 1\n}\n"),
        ("f.toml", "", "a = 1\n"),
        ("f.yml", "", "a: 1\n"),
        ("f.yaml", "", "a: 1\n"),
        ("config", "format = \"yaml\"", "a: 1\n"),
        ("f.json", "format = \"toml\"", "a = 1\n"),
    ] {
        let tree = leaf(&edit(dest, fields, &value));
        ok(&tree, &["sync"]);
        assert_eq!(read(&tree, dest), expected);
    }

    // Comments need JSONC even in a file named `.json`.
    let text = "{ // c\n}\n";
    let tree = leaf(&edit("f.json", "", &value));
    write(&tree, "f.json", text);
    let stderr = fails(&tree, &["sync"]);
    assert!(stderr.contains("set `format = \"jsonc\"`"), "{stderr}");
    assert_eq!(read(&tree, "f.json"), text);
    tree.write_manifest(&edit("f.json", "format = \"jsonc\"", &value));
    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "f.json"), "{ // c\n  \"a\": 1\n}\n");

    // A templated destination's name is known only once it is evaluated.
    let manifest = |name: &str| {
        format!(
            "[vars]\nname = \"{name}\"\n\n{}",
            edit("${name}", "", &value)
        )
    };
    let tree = leaf(&manifest("f.toml"));
    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "f.toml"), "a = 1\n");
    tree.write_manifest(&manifest("config"));
    let stderr = fails(&tree, &["sync"]);
    assert!(stderr.contains("name its format with `format`"), "{stderr}");
}

#[test]
fn a_manifest_with_an_invalid_assignment_is_rejected_whole() {
    for (dest, fields, values, expected) in [
        ("f.json", "", &[][..], "`values` is empty"),
        (
            "f.json",
            "",
            &["{ path = [], value = 1 }"],
            "the `path` of value 1 is empty",
        ),
        (
            "f.json",
            "",
            &[
                r#"{ path = ["a", "b"], value = 1 }"#,
                r#"{ path = ["a", "b"], value = 1 }"#,
            ],
            r#"assigns `["a", "b"]` more than once"#,
        ),
        (
            "f.json",
            "",
            &[
                r#"{ path = ["a", "b"], value = 1 }"#,
                r#"{ path = ["a"], value = {} }"#,
            ],
            r#"assigns both `["a"]` and `["a", "b"]`"#,
        ),
        (
            "f.json",
            "",
            &[r#"{ path = ["a"], expression = "1 +" }"#],
            "is not a valid expression",
        ),
        (
            "f.json",
            "",
            &[r#"{ path = ["a"], value = [{ b = 2026-01-01 }] }"#],
            "`value[0].b` holds a date or time",
        ),
        (
            "f.json",
            "",
            &[r#"{ path = ["a"], value = nan }"#],
            "`value` holds NaN or an infinity",
        ),
        (
            "f.json",
            "",
            &[r#"{ path = ["a", 0], value = 1 }"#],
            "expected a string",
        ),
        (
            "f.json",
            "",
            &[r#"{ path = ["a"], value = 1, operation = "first" }"#],
            "unknown field `operation`",
        ),
        (
            "f.conf",
            "",
            &[r#"{ path = ["a"], value = 1 }"#],
            "does not end in `.json`",
        ),
        (
            "f.json",
            "format = \"ini\"",
            &[r#"{ path = ["a"], value = 1 }"#],
            "unknown variant `ini`",
        ),
    ] {
        let stderr = rejected(&edit(dest, fields, values));
        assert!(stderr.contains(expected), "{expected}:\n{stderr}");
    }
    // Neither a longer key nor one with a dot is inside a shorter one.
    let tree = leaf(&edit(
        "f.json",
        "",
        &[
            r#"{ path = ["a"], value = 1 }"#,
            r#"{ path = ["ab"], value = 1 }"#,
            r#"{ path = ["a.b"], value = 1 }"#,
        ],
    ));
    ok(&tree, &["sync"]);
}

#[test]
fn a_failed_edit_changes_nothing_and_shows_nothing_the_file_holds() {
    let first = r#"{ path = ["first"], value = 1 }"#;
    for (format, text, second, expected) in [
        (
            "json",
            format!("{{\"token\": \"{SECRET}\", {SECRET}}}"),
            first.replace("first", "second"),
            "is not valid JSON at line 1, column 29",
        ),
        (
            "jsonc",
            format!("{{\"token\": \"{SECRET}\"\n{SECRET}: 1}}"),
            first.replace("first", "second"),
            "is not valid JSONC at line 1, column 27",
        ),
        (
            "toml",
            format!("token = \"{SECRET}\"\n{SECRET} = {SECRET}\n"),
            first.replace("first", "second"),
            "is not valid TOML at line 2",
        ),
        (
            "yaml",
            format!("token: {SECRET}\n{SECRET}: {SECRET}: 1\n"),
            first.replace("first", "second"),
            "is not valid YAML at line 2",
        ),
        (
            "yaml",
            format!("token: &{SECRET} {SECRET}\nother: *{SECRET}\n"),
            first.replace("first", "second"),
            "has an anchor at line 1",
        ),
        (
            "json",
            format!("{{\"token\": \"{SECRET}\"}}"),
            r#"{ path = ["token", "inner"], value = 1 }"#.to_owned(),
            r#"`["token", "inner"]` leads through `["token"]`, which is not an object"#,
        ),
        (
            "json",
            format!("{{\"token\": \"{SECRET}\", \"token\": \"{SECRET}\"}}"),
            r#"{ path = ["token"], value = 1 }"#.to_owned(),
            r#"writes the key `["token"]` more than once"#,
        ),
        (
            "toml",
            format!("a.token = \"{SECRET}\"\n"),
            r#"{ path = ["a"], value = 1 }"#.to_owned(),
            r#"`["a"]` cannot be assigned"#,
        ),
        (
            "json",
            format!("{{\"token\": \"{SECRET}\"}}"),
            r#"{ path = ["second"], expression = "env.TOKEN + nope" }"#.to_owned(),
            "`nope` is not declared",
        ),
        (
            "json",
            format!("{{\"token\": \"{SECRET}\"}}"),
            r#"{ path = ["second"], expression = "[env]" }"#.to_owned(),
            "its value is not, or holds something that is not, a string",
        ),
        (
            "json",
            format!("{{\"token\": \"{SECRET}\"}}"),
            r#"{ path = ["second"], template = "${env.TOKEN} ${env.TOKEN + nope}" }"#.to_owned(),
            "template \"${env.TOKEN} ${env.TOKEN + nope}\" cannot be evaluated at character 28: \
             `nope` is not declared",
        ),
        (
            "json",
            format!("{{\"token\": \"{SECRET}\"}}"),
            r#"{ path = ["second"], template = "${env.TOKEN} ${[env.TOKEN]}" }"#.to_owned(),
            "its value is not a string, number, or boolean",
        ),
    ] {
        let dest = format!("f.{format}");
        let tree = leaf(&edit(&dest, "trigger = \"once\"", &[first, &second]));
        write(&tree, &dest, &text);
        let before = age(&tree.home(&dest));
        for args in [
            &["sync"][..],
            &["sync", "-vv"],
            &["sync", "-vv", "--dry-run"],
        ] {
            let assertion = tree
                .batfiles()
                .env("TOKEN", SECRET)
                .args(args)
                .assert()
                .code(1);
            let (stderr, stdout) = (stderr_of(&assertion), stdout_of(&assertion));
            assert!(stderr.contains(expected), "{expected}:\n{stderr}");
            let evaluated = ["expression", "template"]
                .iter()
                .any(|by| second.contains(by));
            assert!(stderr.contains(&display(&tree.home(&dest))) || evaluated);
            assert!(!stderr.contains(SECRET), "{stderr}");
            assert!(!stdout.contains(SECRET), "{stdout}");
        }
        assert_eq!(read(&tree, &dest), text);
        assert_eq!(modified(&tree.home(&dest)), before);
        assert_eq!(entries(&tree.path("home")), [dest]);
        assert!(!has_succeeded(&tree));
    }
}

/// Parsing the first of these overflows the stack, and the second does where the stack is small.
#[test]
fn a_toml_file_nested_too_deeply_is_refused_unchanged() {
    let tree = leaf(&edit("f.toml", "", &[r#"{ path = ["first"], value = 1 }"#]));
    for (tables, parts) in [(78, 79), (40, 50)] {
        let value = nested_tables(tables, parts);
        let text = format!("token = \"{SECRET}\"\n\na = {value} # {SECRET}\n");
        write(&tree, "f.toml", &text);
        let before = age(&tree.home("f.toml"));
        for args in [&["sync"][..], &["sync", "-vv", "--dry-run"]] {
            let assertion = tree.batfiles().args(args).assert().code(1);
            let (stderr, stdout) = (stderr_of(&assertion), stdout_of(&assertion));
            assert!(
                stderr.contains(&display(&tree.home("f.toml")))
                    && stderr.contains("has values nested too deeply at line 3"),
                "{stderr}"
            );
            assert!(!stderr.contains(SECRET), "{stderr}");
            assert!(!stdout.contains(SECRET), "{stdout}");
        }
        assert_eq!(read(&tree, "f.toml"), text);
        assert_eq!(modified(&tree.home("f.toml")), before);
        assert_eq!(entries(&tree.path("home")), ["f.toml"]);
    }

    // What the limit allows is still edited.
    let text = format!("a = {}\n", nested_tables(2, 64));
    write(&tree, "f.toml", &text);
    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "f.toml"), format!("{text}first = 1\n"));
}

#[test]
fn no_output_shows_a_value() {
    let tree = leaf(&edit(
        "f.json",
        "",
        &[
            r#"{ path = ["given"], expression = "env.TOKEN" }"#,
            r#"{ path = ["text"], template = "is ${env.TOKEN}" }"#,
        ],
    ));
    write(&tree, "f.json", "{\"held\": \"MARKER\"}");
    let mut said = String::new();
    let mut run = |args: &[&str], answer: &'static str| {
        let assertion = tree
            .batfiles()
            .env("TOKEN", SECRET)
            .args(args)
            .write_stdin(answer)
            .assert()
            .success();
        said.push_str(&stderr_of(&assertion));
        said.push_str(&stdout_of(&assertion));
    };
    run(&["sync", "-vvv", "--dry-run"], "");
    run(&["sync", "-vvv", "--interactive"], "b\n");
    run(&["sync", "-vvv"], "");
    assert_eq!(json(&tree, "f.json")["given"], SECRET);
    assert_eq!(json(&tree, "f.json")["text"], format!("is {SECRET}"));
    assert!(said.contains(r#"assigned ["given"]"#), "{said}");
    assert!(said.contains(r#"assigned ["text"]"#), "{said}");
    assert!(!said.contains(SECRET) && !said.contains("MARKER"), "{said}");
}

/// A leaf including a remote whose one action assigns `values`, with `fields` on the inclusion.
fn including(remote: &str, values: &[&str], fields: &str) -> (BareRepo, Tree) {
    let origin = BareRepo::new();
    let manifest = format!(
        "[data]\nmodels = [\"theirs\"]\n\n{}",
        edit("f.json", "", values)
    );
    origin.publish("batfiles.toml", &manifest, "the manifest");
    let tree = Tree::new();
    tree.write_manifest(&format!(
        "[data]\nmodels = [\"leaf\"]\nprivate = \"{SECRET}\"\n\n\
         [remotes.corp]\ntype = \"git\"\nurl = \"{{origin}}\"\n{remote}\n\n\
         [[actions]]\ntype = \"include-remote\"\nremote = \"corp\"\n{fields}\n"
    ));
    tree.point_at_origin(&origin);
    (origin, tree)
}

#[test]
fn an_included_action_reads_its_inclusions_data() {
    let models = [r#"{ path = ["models"], expression = "data.models" }"#];
    for (fields, expected) in [
        ("", "theirs"),
        ("data = { models = [\"literal\"] }", "literal"),
        ("pass-data = [\"models\"]", "machine"),
    ] {
        let (_origin, tree) = including("", &models, fields);
        tree.write_machine_data("models = [\"machine\"]\n");
        ok(&tree, &["sync"]);
        assert_eq!(
            json(&tree, "f.json"),
            serde_json::json!({ "models": [expected] })
        );
    }

    // A template reads the same scope.
    let first = [r#"{ path = ["model"], template = "is ${data.models[0]}" }"#];
    let (_origin, tree) = including("", &first, "");
    ok(&tree, &["sync"]);
    assert_eq!(json(&tree, "f.json")["model"], "is theirs");

    let private = [
        r#"{ path = ["models"], value = [] }"#,
        r#"{ path = ["private"], expression = "data.private" }"#,
    ];
    let (_origin, tree) = including("", &private, "");
    write(&tree, "f.json", "{\"models\": [1]}");
    let stderr = fails(&tree, &["sync"]);
    assert!(stderr.contains("`data` has no key `private`"), "{stderr}");
    assert!(!stderr.contains(SECRET), "{stderr}");
    assert_eq!(read(&tree, "f.json"), "{\"models\": [1]}");
    assert_eq!(entries(&tree.path("home")), ["f.json"]);
}

#[test]
fn an_included_action_reads_the_environment_only_by_permission() {
    let sync = |remote: &str, value: &str| {
        let (origin, tree) = including(remote, &[value], "");
        write(&tree, "f.json", "{\"kept\": 0}");
        let assertion = tree.batfiles().env("TOKEN", SECRET).arg("sync").assert();
        (origin, tree, assertion)
    };
    for reads in [
        r#"{ path = ["token"], expression = "env.TOKEN" }"#,
        r#"{ path = ["token"], template = "${env.TOKEN}" }"#,
    ] {
        let (_origin, tree, assertion) = sync("", reads);
        let stderr = stderr_of(&assertion.code(1));
        assert!(
            stderr.contains(
                "reads `env`, which a template or expression in an included manifest may do only \
                 if the leaf's `[remotes.corp]` sets `allow-env-templates = true`"
            ),
            "{stderr}"
        );
        assert!(!stderr.contains(SECRET), "{stderr}");
        assert_eq!(read(&tree, "f.json"), "{\"kept\": 0}");
        assert_eq!(entries(&tree.path("home")), ["f.json"]);

        let (_origin, tree, assertion) = sync("allow-env-templates = true", reads);
        assertion.success();
        assert_eq!(json(&tree, "f.json")["token"], SECRET);
    }

    // A read that is skipped needs no permission.
    for (skipped, expected) in [
        (
            r#"{ path = ["token"], expression = "false && env.TOKEN" }"#,
            serde_json::json!(false),
        ),
        (
            r#"{ path = ["token"], template = "${false && env.TOKEN}" }"#,
            serde_json::json!("false"),
        ),
    ] {
        let (_origin, tree, assertion) = sync("", skipped);
        assertion.success();
        assert_eq!(json(&tree, "f.json")["token"], expected);
    }
}

#[test]
fn only_a_regular_file_is_edited() {
    let tree = leaf(&edit("f.json", "", &[r#"{ path = ["a"], value = 1 }"#]));
    fs::create_dir(tree.home("f.json")).expect("a directory");
    let stderr = fails(&tree, &["sync"]);
    assert!(stderr.contains("it is a directory"), "{stderr}");
    assert!(tree.home("f.json").is_dir());
    assert_eq!(entries(&tree.path("home")), ["f.json"]);
}

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    use super::*;

    const ONE: [&str; 1] = [r#"{ path = ["a"], value = 1 }"#];

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path)
            .expect("a file")
            .permissions()
            .mode()
            & 0o7777
    }

    #[test]
    fn a_new_file_gets_the_umasks_permissions() {
        for (umask, expected) in [("022", 0o644), ("077", 0o600)] {
            let tree = leaf(&edit("f.json", "", &ONE));
            let program = display(&assert_cmd::cargo::cargo_bin("batfiles"));
            tree.batfiles_through("sh")
                .args(["-c", &format!("umask {umask}; exec \"$0\" sync"), &program])
                .assert()
                .success();
            assert_eq!(mode(&tree.home("f.json")), expected, "{umask}");
            assert_eq!(entries(&tree.path("home")), ["f.json"]);
        }
    }

    #[test]
    fn an_edited_file_keeps_its_permissions_but_not_its_special_bits() {
        let tree = leaf(&edit("f.json", "", &ONE));
        write(&tree, "f.json", "{}");
        let settable = fs::Permissions::from_mode(0o4640);
        fs::set_permissions(tree.home("f.json"), settable).expect("a mode");
        ok(&tree, &["sync"]);
        assert_eq!(mode(&tree.home("f.json")), 0o640);
        assert_eq!(mode(&backup_of(&tree.home("f.json"))), 0o4640);
    }

    #[test]
    fn a_destination_symlink_is_refused_wherever_it_leads() {
        let tree = leaf(&edit("f.json", "", &ONE));
        let managed = tree.repo_file("managed.json", "{}");
        let outside = tree.path("outside.json");
        fs::write(&outside, "{}").expect("a file outside");
        for target in [&managed, &outside, &tree.path("nowhere.json")] {
            let _ = fs::remove_file(tree.home("f.json"));
            symlink(target, tree.home("f.json")).expect("a link");
            for args in [&["sync"][..], &["sync", "--dry-run"]] {
                let stderr = fails(&tree, args);
                assert!(stderr.contains("it is a symlink to"), "{stderr}");
            }
            assert_eq!(&link_target(&tree.home("f.json")), target);
            assert_eq!(fs::read_to_string(target).unwrap_or("{}".into()), "{}");
            assert_eq!(entries(&tree.path("home")), ["f.json"]);
            ok(&tree, &["sync", "--no-overwrite"]);
        }
    }
}
