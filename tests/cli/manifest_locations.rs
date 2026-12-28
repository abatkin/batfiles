//! Where an error in `batfiles.toml` is reported: the exact line and column, the location of what
//! it conflicts with, and the line itself unless that could show a credential. Nothing is
//! executed, so every case runs on every platform.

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
    // A character of several bytes earlier on the line counts as one.
    assert_eq!(
        error_for(&second_action("type = \"run\"\ncommand = [\"é日本\", 2]\n")),
        "invalid TOML in MANIFEST:\n\
         TOML parse error at line 7, column 19\n  |\n\
         7 | command = [\"é日本\", 2]\n  \
           |                   ^\n\
         invalid type: integer `2`, expected a string"
    );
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
}

#[test]
fn a_credential_is_never_shown_where_an_error_is() {
    // The rejected value itself.
    assert_eq!(
        error_for(
            "[forges.corp]\n\
             origin = \"https://me:hunter2@ghe.example\"\n\
             api = \"https://ghe.example/api/v3\"\n"
        ),
        "invalid configuration in MANIFEST: forge `corp`: origin contains credentials before `@`; \
         Git supplies a forge's credential\n\
         at line 2, column 10"
    );
    // Another field on its line, whether its type or its value is wrong.
    assert_eq!(
        error_for("[forges]\ncorp = { api = 3, origin = \"https://me:hunter2@ghe.example\" }\n"),
        "invalid TOML in MANIFEST:\n\
         TOML parse error at line 2, column 16\n\
         invalid type: integer `3`, expected a string"
    );
    assert_eq!(
        error_for(
            "[remotes]\n\
             a = { type = \"file\", url = \"https://me:hunter2@e.example\", sha256 = \"00\" }\n"
        ),
        "invalid configuration in MANIFEST: remote `a`: sha256 `00` is not 64 hexadecimal digits\n\
         at line 2, column 69"
    );
    // Text that is not TOML at all.
    let error = error_for("[vars]\na = { b = , c = \"https://me:hunter2@e.example\" }\n");
    assert!(error.contains("at line 2, column 11\n"), "{error}");
    assert!(!error.contains("hunter2"), "{error}");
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
