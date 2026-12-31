//! CLI tests for the [structured data](../../docs/environment.md#data-precedence) an inclusion
//! sees: its remote's own defaults, and what the leaf hands it.

use crate::support::*;

/// A remote whose data names the directories it creates. `missing` and `isolated` close where
/// `extra` and `private` are missing.
const REMOTE: &str = r#"[vars]
models_seen: ${data.models.length}

[data]
name = "default"
models = ["remote-a", "remote-b"]
nested = { keep = "kept", other = 1 }

[actions]
models:   create-dir ~/${data.name}/${data.models[0]}-${models_seen}
extra:    create-dir ~/${data.name}/extra-${data.extra['a'][0]} when="data.extra['a'].length == 1"
nested:   create-dir ~/${data.name}/nested-${data.nested['keep']} when="data.nested['keep'] != ''"
isolated: create-dir ~/${data.name}/leaked unless="data.private == ''"
"#;

const LEAF_DATA: &str = r#"[data]
name = "leaf"
models = ["leaf-a"]
extra = { a = ["x"] }
private = "hunter2"
"#;

fn publish(manifest: &str) -> BareRepo {
    let origin = BareRepo::new();
    origin.publish("batfiles.conf", manifest, "data and the records reading it");
    origin
}

/// A leaf holding `leaf` and `records`, whose inclusions are of [`REMOTE`].
fn including(leaf: &str, records: &[&str]) -> (BareRepo, Tree) {
    let origin = publish(REMOTE);
    let tree = Tree::new();
    tree.write_manifest(&format!(
        "[remotes]\ncorporate: git \"{{origin}}\"\n\n{leaf}\n[actions]\n{}\n",
        records.join("\n")
    ));
    tree.point_at_origin(&origin);
    (origin, tree)
}

fn sync(tree: &Tree) -> String {
    stderr_of(&tree.batfiles().arg("sync").assert().success())
}

/// The names in `~/<directory>`, sorted, or none if it does not exist.
fn made(tree: &Tree, directory: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(tree.home(directory)) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .map(|entry| {
            let entry = entry.expect("an entry");
            entry.file_name().to_string_lossy().into_owned()
        })
        .collect();
    names.sort();
    names
}

#[test]
fn a_manifest_means_the_same_alone_and_included() {
    let alone = Tree::new();
    alone.write_manifest(REMOTE);
    sync(&alone);

    let (_origin, included) = including(LEAF_DATA, &["include-remote corporate"]);
    included.write_machine_data("name = \"machine\"\nmodels = []\n");
    let stderr = sync(&included);

    let expected = ["nested-kept", "remote-a-2"];
    assert_eq!(made(&alone, "default"), expected);
    assert_eq!(
        made(&included, "default"),
        expected,
        "the leaf's or this machine's data reached the inclusion:\n{stderr}"
    );
    assert!(!stderr.contains("hunter2"), "{stderr}");
}

#[test]
fn literal_and_passed_data_replace_whole_values_in_one_inclusion() {
    let (_origin, tree) = including(
        LEAF_DATA,
        &[
            r#"one: include-remote corporate pass-data=[models, extra] data.name="one" data.nested={ keep = "new" }"#,
            r#"two: include-remote corporate
  data.name="two"
  data.models=["literal", "${env.TOKEN}", "c"]
  data.nested.keep="""#,
            "three: include-remote corporate",
        ],
    );
    sync(&tree);
    assert_eq!(made(&tree, "one"), ["extra-x", "leaf-a-1", "nested-new"]);
    assert_eq!(made(&tree, "two"), ["literal-3"]);
    assert_eq!(made(&tree, "default"), ["nested-kept", "remote-a-2"]);
}

#[test]
fn machine_values_are_forwarded_with_their_types() {
    let (_origin, tree) = including(
        LEAF_DATA,
        &["include-remote corporate pass-data=[name, models, extra]"],
    );
    tree.write_machine_data(
        "name = \"machine\"\nmodels = [\"m\", 2, 3.5, true]\nextra.a = [\"y\"]\n",
    );
    sync(&tree);
    assert_eq!(made(&tree, "machine"), ["extra-y", "m-4", "nested-kept"]);
}

#[test]
fn an_inclusion_changes_neither_the_leaf_nor_its_own_gate() {
    let (_origin, tree) = including(
        "[data]\nname = \"leaf\"\n",
        &[
            r#"closed: include-remote corporate data.name="closed" when="data.name == 'closed'""#,
            r#"open: include-remote corporate data.name="open" when="data.name == 'leaf'""#,
            "create-dir ~/after-${data.name}",
        ],
    );
    sync(&tree);
    assert!(made(&tree, "closed").is_empty());
    assert_eq!(made(&tree, "open"), ["nested-kept", "remote-a-2"]);
    assert!(tree.home("after-leaf").is_dir());
}

#[test]
fn a_missing_passed_key_fails_when_its_inclusion_opens() {
    let (_origin, tree) = including(
        LEAF_DATA,
        &[
            "create-dir ~/first",
            "corp: include-remote corporate pass-data=[models, nope]",
        ],
    );
    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    let stderr = stderr_of(&assertion);
    assert!(
        stderr.contains("include-remote `corp`") && stderr.contains("\"nope\""),
        "{stderr}"
    );
    assert!(!stderr.contains("hunter2"), "{stderr}");
    assert!(
        !tree.home("first").exists(),
        "an action ran before the plan was assembled"
    );

    tree.write_machine_data("nope = 1\n");
    sync(&tree);
}

#[test]
fn a_closed_inclusion_looks_nothing_up() {
    let (_origin, tree) = including(
        LEAF_DATA,
        &["corp: include-remote corporate pass-data=[nope] when=false"],
    );
    sync(&tree);
    assert!(made(&tree, "default").is_empty());
}

#[test]
fn a_name_in_pass_data_is_a_whole_top_level_key() {
    let (_origin, tree) = including(
        "[data]\n\"extra.a\" = 1\nextra = { a = 1 }\n",
        &["include-remote corporate pass-data=[extra.a]"],
    );
    sync(&tree);
    let (_origin, tree) = including(
        "[data]\nextra = { a = 1 }\n",
        &["include-remote corporate pass-data=[extra.a]"],
    );
    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    assert!(stderr_of(&assertion).contains("\"extra.a\""));
}

#[test]
fn repeated_and_overlapping_names_are_load_errors() {
    for (attributes, name) in [
        ("pass-data=[models, x, models]", "\"models\""),
        ("pass-data=[models] data.models=1", "\"models\""),
        ("pass-data=[a] data.a={ b = 1 }", "\"a\""),
    ] {
        let error = rejected(&format!(
            "[remotes]
corporate: git https://git.example.com/dotfiles.git

[actions]
corp: include-remote corporate when=false {attributes}
"
        ));
        assert!(
            error.contains("pass-data") && error.contains(name) && error.contains("action 1"),
            "{attributes}: {error}"
        );
    }
}

#[test]
fn only_an_inclusion_takes_data() {
    for attribute in ["data.a=1", "pass-data=[a]"] {
        let error = rejected(&format!("[actions]\ncreate-dir ~/x {attribute}\n"));
        assert!(error.contains("unknown attribute"), "{error}");
    }
}

#[test]
fn an_included_record_still_reads_a_leaf_variable_built_from_private_data() {
    let origin = publish(
        "[actions]\ncreate-dir ~/${derived}\n\
         create-dir ~/leaked unless=\"data.private == ''\"\n",
    );
    let tree = Tree::new();
    tree.write_manifest(
        r#"[remotes]
corporate: git "{origin}"

[vars]
derived: from-${data.private}

[data]
private = "leaf"

[actions]
include-remote corporate
"#,
    );
    tree.point_at_origin(&origin);
    sync(&tree);
    assert!(tree.home("from-leaf").is_dir());
    assert!(!tree.home("leaked").exists());
}

#[test]
fn an_environment_read_reached_through_data_needs_the_permission() {
    let remote = r#"[data]
name = "TOKEN"

[actions]
create-dir ~/skipped-${false && env[data.name]}
create-dir ~/${ {'e': env}['e'][data.name] }
"#;
    for (permission, allowed) in [("", false), ("allow-env-templates=true", true)] {
        let origin = publish(remote);
        let tree = Tree::new();
        tree.write_manifest(&format!(
            "[remotes]\ncorporate: git \"{{origin}}\" {permission}\n\n\
             [actions]\ninclude-remote corporate\n"
        ));
        tree.point_at_origin(&origin);
        let assertion = tree
            .batfiles()
            .arg("sync")
            .env("TOKEN", "from-token")
            .assert();
        let assertion = if allowed {
            assertion.success()
        } else {
            assertion.failure().code(1)
        };
        let stderr = stderr_of(&assertion);
        assert!(tree.home("skipped-false").is_dir(), "{stderr}");
        assert_eq!(tree.home("from-token").exists(), allowed, "{stderr}");
        assert_eq!(stderr.contains("allow-env-templates"), !allowed, "{stderr}");
    }
}
