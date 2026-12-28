//! Where an error in `batfiles.toml` is reported: the exact line and column, the location of what
//! it conflicts with, and the line itself. Nothing is executed, so every case runs on every
//! platform.

use crate::support::*;

/// The error for `manifest`, from its heading on, without the manifest's own path.
fn error_for(manifest: &str) -> String {
    let tree = Tree::new();
    tree.write_manifest(manifest);
    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    let stderr = stderr_of(&assertion).replace(&display(&tree.manifest()), "MANIFEST");
    let heading = stderr.find("invalid ").expect("an error heading");
    stderr[heading..].trim_end().to_owned()
}

/// Two actions, of which the second is `fields` from line 6 on.
fn second_action(fields: &str) -> String {
    format!(
        "[[actions]]\ntype = \"create-dir\"\nid = \"one\"\ndest = \"~/one\"\n[[actions]]\n{fields}"
    )
}

#[test]
fn a_bad_template_in_the_second_assignment_of_the_second_action() {
    let error = error_for(&second_action(
        "type = \"edit-config\"\n\
         dest = \"~/a.json\"\n\
         values = [\n  \
           { path = [\"a\"], value = 1 },\n  \
           { path = [\"b\"], template = \"${\" },\n\
         ]\n",
    ));
    assert!(
        error.starts_with("invalid configuration in MANIFEST: action 2: template \"${\" is not a")
            && error.ends_with(
                "\nat line 10, column 30\n   |\n\
                 10 |   { path = [\"b\"], template = \"${\" },\n   \
                    |                              ^^^^"
            ),
        "{error}"
    );
}

#[test]
fn a_bad_second_item_of_a_trigger_or_a_command() {
    assert_eq!(
        error_for(&second_action(
            "type = \"run\"\nid = \"two\"\ncommand = \"true\"\ntrigger.after = [\"one\", \"three\"]\n"
        )),
        "invalid configuration in MANIFEST: action 2: `after` names `three`, which no action in \
         this manifest declares; write `@three` to follow a remote\n\
         at line 9, column 25\n  |\n\
         9 | trigger.after = [\"one\", \"three\"]\n  \
           |                         ^^^^^^^"
    );
    // A character of several bytes counts as one, and the mark allows for two cells.
    assert_eq!(
        error_for(&second_action("type = \"run\"\ncommand = [\"é日本\", 2]\n")),
        "invalid TOML in MANIFEST:\n\
         TOML parse error at line 7, column 19\n  |\n\
         7 | command = [\"é日本\", 2]\n  \
           |                     ^\n\
         invalid type: integer `2`, expected a string"
    );
}

#[test]
fn a_field_that_names_a_choice_takes_only_a_string() {
    for (record, field, choice) in [
        (
            "[forges.corp]\norigin = \"https://g.example\"\napi = \"https://g.example\"\n",
            "credentials",
            "git",
        ),
        (
            "[[actions]]\ntype = \"edit-config\"\ndest = \"~/a.json\"\n\
             values = [{ path = [\"a\"], value = 1 }]\n",
            "format",
            "json",
        ),
        ("[vars.a]\ncommand = \"true\"\n", "capture", "status"),
    ] {
        let line = record.lines().count() + 1;
        for table in [
            format!("{{ type = \"{choice}\" }}"),
            format!("{{ type = \"{choice}\", typo = true }}"),
            "{ type = \"typo\" }".to_owned(),
            "{ typo = true }".to_owned(),
        ] {
            let error = error_for(&format!("{record}{field} = {table}\n"));
            assert!(
                error.contains(&format!("at line {line}, column {}\n", field.len() + 4))
                    && error.ends_with("\ninvalid type: map, expected a string"),
                "{error}"
            );
        }
        let tree = Tree::new();
        tree.write_manifest(&format!("{record}{field} = \"{choice}\"\n"));
        tree.batfiles()
            .args(["sync", "--dry-run"])
            .assert()
            .success();
    }
}

#[test]
fn a_missing_field_points_to_the_record_that_lacks_it() {
    assert_eq!(
        error_for(&second_action("type = \"create-dir\"\nid = \"two\"\n")),
        "invalid TOML in MANIFEST:\n\
         TOML parse error at line 5, column 1\n  |\n\
         5 | [[actions]]\n  \
           | ^^^^^^^^^^^\n\
         missing field `dest`"
    );
    assert!(
        error_for("[vars]\nemail = { cases = [{ when = \"work\" }] }\n").starts_with(
            "invalid configuration in MANIFEST: variable `email` case 1: a case needs `value` or \
             `command`\nat line 2, column 20\n"
        )
    );
}

#[test]
fn a_repeated_id_points_to_both_declarations() {
    assert_eq!(
        error_for(&second_action(
            "type = \"create-dir\"\ndest = \"~/two\"\nid = \"one\"\n"
        )),
        "invalid configuration in MANIFEST: action 2 repeats the id `one`, which action 1 already \
         uses\n\
         at line 8, column 6 (first at line 3, column 6)\n  |\n\
         8 | id = \"one\"\n  \
           |      ^^^^^"
    );
}

#[test]
fn fields_in_conflict_point_to_the_later_one_as_written() {
    let error = error_for(&second_action(
        "type = \"edit-config\"\n\
         dest = \"~/a.json\"\n\
         values = [{ path = [\"a\"], template = \"x\", value = 1 }]\n",
    ));
    assert!(
        error.contains(
            "it has `value` and `template`\nat line 8, column 43 (first at line 8, column 27)\n"
        ),
        "{error}"
    );
    let error = error_for("[vars]\na = \"x\"\n\n[vars]\n");
    assert!(
        error.contains("TOML parse error at line 4, column 2 (first at line 1, column 2)\n")
            && error.ends_with("\nduplicate key"),
        "{error}"
    );
    // Another repeated key after it.
    let error = error_for(
        "actions = [{ type = \"run\", id = \"x\", id = \"y\", command = \"a\", command = \"b\" }]\n",
    );
    assert!(
        error.contains("TOML parse error at line 1, column 38 (first at line 1, column 28)\n"),
        "{error}"
    );
}

#[test]
fn a_rejected_forge_url_is_quoted_where_it_is_written() {
    assert_eq!(
        error_for(
            "[forges.corp]\n\
             origin = \"https://me:example==@ghe.example\"\n\
             api = \"https://ghe.example/api/v3\"\n"
        ),
        "invalid configuration in MANIFEST: forge `corp`: origin \
         `https://me:example==@ghe.example` contains credentials before `@`; Git supplies a \
         forge's credential\n\
         at line 2, column 10\n  |\n\
         2 | origin = \"https://me:example==@ghe.example\"\n  \
           |          ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^"
    );
    // A field beside it keeps the whole line too.
    assert_eq!(
        error_for("[forges]\ncorp = { api = 3, origin = \"https://me:example@ghe.example\" }\n"),
        "invalid TOML in MANIFEST:\n\
         TOML parse error at line 2, column 16\n  |\n\
         2 | corp = { api = 3, origin = \"https://me:example@ghe.example\" }\n  \
           |                ^\n\
         invalid type: integer `3`, expected a string"
    );
}

#[test]
fn ordinary_text_with_an_at_sign_or_a_secret_sounding_name_is_quoted() {
    assert_eq!(
        error_for("[vars]\nauthor = { value = 1, email = \"me@example.com\" }\n"),
        "invalid TOML in MANIFEST:\n\
         TOML parse error at line 2, column 12\n  |\n\
         2 | author = { value = 1, email = \"me@example.com\" }\n  \
           |            ^^^^^\n\
         unknown field `value`, expected one of `cases`, `command`, `capture`, \
         `command-timeout`, `cache`"
    );
    assert!(
        error_for("[vars]\ntoken = { command = \"gh auth token\", cache = 2 }\n")
            .contains("\n2 | token = { command = \"gh auth token\", cache = 2 }\n")
    );
}

#[test]
fn control_characters_never_reach_the_terminal() {
    for manifest in [
        "[forges.corp]\norigin = \"https://me\\u001b[2J@e.example\"\napi = \"https://e.example\"\n",
        "[remotes.a]\ntype = \"file\"\nurl = \"ftp://\\u001b[2J\"\n",
        "[vars]\n\"\\u001b[2J\" = \"x\"\n",
        "\"\\u001b[2J\" = 1\n",
        "[[actions]]\ntype = \"\\u001b[2J\"\n",
        "[vars]\na = \"\u{1b}[2J\"\n",
    ] {
        let error = error_for(manifest);
        assert!(
            !error.contains(|c: char| c.is_control() && c != '\n'),
            "{error:?}"
        );
    }
}

#[test]
fn an_error_in_an_included_manifest_is_located_there_past_its_ignored_remotes() {
    let origin = BareRepo::from_fixture("corporate");
    origin.publish(
        "batfiles.toml",
        "[forges.github]\norigin = \"\"\napi = \"\"\n\
         [remotes.shared]\ntype = \"git\"\nurl = \"\"\n\
         [[actions]]\ntype = \"copy\"\nsource = \"@shared/a\"\ndest = \"~/a\"\n",
        "install from a remote of its own",
    );
    let tree = Tree::fixture("inclusion");
    tree.point_at_origin(&origin);

    let assertion = tree.batfiles().arg("sync").assert().failure();
    let stderr = stderr_of(&assertion);
    assert!(
        stderr.contains("action 1: source `@shared/a` names a remote")
            && stderr.contains("at line 9, column 10\n"),
        "{stderr}"
    );
}
