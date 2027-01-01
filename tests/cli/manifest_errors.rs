//! What batfiles says about a manifest it refuses: where the error is, what it conflicts with, and
//! the line itself, in terms of what the author wrote. Nothing is executed, so every case runs on
//! every platform.

use std::fs;

use crate::support::*;

/// Words that would send the author to TOML's syntax, or to how a manifest is stored.
const MISLEADING: [&str; 6] = ["TOML", " table", "[[", "`type`", "[remotes.", " = true"];

fn assert_in_the_authors_terms(stderr: &str) {
    for misleading in MISLEADING {
        assert!(!stderr.contains(misleading), "`{misleading}` in:\n{stderr}");
    }
}

/// A leaf with the manifest `manifest`.
fn leaf(manifest: &str) -> Tree {
    let tree = Tree::new();
    tree.write_manifest(manifest);
    tree
}

/// The whole error `sync` stops with on `tree`, with its leaf manifest named `MANIFEST`.
fn refused(tree: &Tree) -> String {
    let assertion = tree.batfiles().arg("sync").assert().code(1);
    let stderr = stderr_of(&assertion).replace(&display(&tree.manifest()), "MANIFEST");
    assert_in_the_authors_terms(&stderr);
    stderr
}

#[test]
fn a_syntax_error_shows_the_file_place_and_line() {
    assert_eq!(
        refused(&leaf(
            "[actions]\nzshrc: symlink files/zshrc ~/.zshrc\nvimrc: symlink 'files/vimrc ~/.vimrc\n"
        )),
        "error: invalid manifest in MANIFEST: this quote is never closed: \
         end the text with `'` on the same line, or start it with `'''` to go on to the next\n\
         at line 3, column 16\n  |\n\
         3 | vimrc: symlink 'files/vimrc ~/.vimrc\n  \
           |                ^\n"
    );
}

#[test]
fn a_schema_error_shows_the_file_place_and_line() {
    assert_eq!(
        refused(&leaf(
            "[remotes]\ntool: file url=https://e.example/tool executable=yes\n"
        )),
        "error: invalid manifest in MANIFEST: `executable` must be `true` or `false`, not \
         `yes`\n\
         at line 2, column 50\n  |\n\
         2 | tool: file url=https://e.example/tool executable=yes\n  \
           |                                                  ^^^\n"
    );
}

#[test]
fn a_validation_error_shows_the_file_place_and_line() {
    assert_eq!(
        refused(&leaf(
            "[actions]\ntool: symlink @mise/bin/mise ~/.local/bin/mise\n"
        )),
        "error: invalid configuration in MANIFEST: action 1: source `@mise/bin/mise` names remote `mise`, \
         which this manifest does not declare; add it to `[remotes]`, such as `mise: git <url>`\n\
         at line 2, column 15\n  |\n\
         2 | tool: symlink @mise/bin/mise ~/.local/bin/mise\n  \
           |               ^^^^^^^^^^^^^^\n"
    );
}

#[test]
fn a_wrong_source_is_answered_for_its_own_action_type() {
    let repository = "a repository path or `@remote/path`";
    for (action, expected) in [
        ("fetch-file [https://example.org/a] ~/a", "one URL"),
        ("fetch-archive [a] ~/a", "one URL"),
        (
            "git-clone [repo] ~/dir",
            "the URL or path of one Git repository",
        ),
        ("symlink [files/a] ~/a", repository),
        ("git-clone-list [list.txt] ~/dir", repository),
    ] {
        let error = refused(&leaf(&format!("[actions]\n{action}\n")));
        assert!(
            error.contains(&format!("`source` must be {expected}, not a list\n")),
            "{action}: {error}"
        );
    }
}

#[test]
fn an_unknown_value_attribute_is_answered_with_what_the_record_takes() {
    let error = refused(&leaf("[actions]\ncopy a ~/b value=foo\n"));
    assert!(
        error.contains(
            "unknown attribute `value`: `copy` takes `group`, `when`, `unless`, `include`, \
             `exclude`, `trigger`\nat line 2, column 12\n"
        ),
        "{error}"
    );
}

#[test]
fn a_part_of_a_key_that_holds_a_dot_keeps_its_quotes() {
    for (action, expected) in [
        ("run foo env.\"A.B\"=[a,b]", "`env.\"A.B\"` must be"),
        (
            "copy a ~/b trigger.\"a.b\"=c",
            "unknown attribute `trigger.\"a.b\"`",
        ),
    ] {
        let error = refused(&leaf(&format!("[actions]\n{action}\n")));
        assert!(error.contains(expected), "{action}: {error}");
    }
}

/// A key with characters that do not show is reported as the manifest can hold it.
#[test]
fn a_reported_key_can_be_pasted_back() {
    let assigning = |key: &str| {
        let manifest = "[actions]\nedit-config ~/a.json {\n  KEY = 1\n  KEY = 1\n}\n";
        refused(&leaf(&manifest.replace("KEY", key)))
    };
    let key = r#""a\u00A0b"."\u001B[31m".'"'.c"#;
    // The same key again, with characters the reader takes as they are.
    for written in [key, "\"a\u{a0}b\".\"\\u001b[31m\".\"\\\"\".c"] {
        let stderr = assigning(written);
        assert!(
            stderr.contains(&format!("assigns `{key}` more than once")),
            "{stderr}"
        );
    }
}

#[test]
fn a_swapped_source_and_dest_are_asked_about() {
    let error = refused(&leaf("[actions]\nzshrc: symlink ~/.zshrc files/zshrc\n"));
    assert!(
        error.contains("are `source` and `dest` swapped?\nat line 2, column 16\n"),
        "{error}"
    );
}

#[test]
fn a_literal_that_cannot_be_assigned_is_named_by_its_setting() {
    // The value is plain TOML, whose terms the reason may use.
    let refused = |assignment: &str| {
        let tree = leaf(&format!(
            "[actions]\nsettings: edit-config ~/settings.json {{\n  {assignment}\n}}\n"
        ));
        let assertion = tree.batfiles().args(["sync", "--dry-run"]).assert().code(1);
        stderr_of(&assertion).replace(&display(&tree.manifest()), "MANIFEST")
    };
    assert_eq!(
        refused("editor.start = [\n    1,\n    inf\n  ]"),
        "error: invalid manifest in MANIFEST: `editor.start[1]` holds NaN or an infinity; \
         data holds strings, booleans, integers, finite floats, arrays, and tables\n\
         at line 5, column 5\n  |\n\
         5 |     inf\n  \
           |     ^^^\n"
    );
    for (assignment, expected) in [
        ("editor.start = nan", "`editor.start` holds NaN"),
        (
            "editor.\"tab.size\" = { \"a.b\" = [1979-05-27] }",
            "`editor.\"tab.size\".\"a.b\"[0]` holds a date or time",
        ),
    ] {
        let error = refused(assignment);
        assert!(error.contains(expected), "no `{expected}` in:\n{error}");
    }
}

#[test]
fn an_error_in_data_may_speak_of_the_toml_it_holds() {
    let tree = leaf("[data]\nports = { web = }\n");
    let stderr = stderr_of(&tree.batfiles().arg("sync").assert().code(1));
    assert!(
        stderr.starts_with(&format!(
            "error: invalid manifest in {}: ",
            display(&tree.manifest())
        )) && stderr.contains("\nat line 2, column "),
        "{stderr}"
    );
}

/// A leaf that includes the manifest `included`, and where that is materialized.
fn including(included: &str) -> (BareRepo, Tree) {
    let origin = BareRepo::from_fixture("corporate");
    origin.publish("batfiles.conf", included, "the manifest");
    let tree = Tree::fixture("inclusion");
    tree.point_at_origin(&origin);
    (origin, tree)
}

#[test]
fn a_malformed_interpolation_in_an_ignored_remote_fails_where_it_is_written() {
    let (_origin, tree) = including(
        "[remotes]\nshared: git https://e.example/shared.git ref=${branch +}\n\n\
         [actions]\ncache: create-dir ~/.cache/corp\n",
    );

    let error = refused(&tree);

    let manifest = tree.path("repo/remotes/corporate/batfiles.conf");
    assert!(
        error.contains(&format!("invalid manifest in {}: ", display(&manifest)))
            && error.contains("\nat line 2, column 56\n")
            && error.contains("\n2 | shared: git https://e.example/shared.git ref=${branch +}\n"),
        "{error}"
    );
    assert!(!tree.home(".cache/corp").exists());
}

#[test]
fn an_ignored_remote_with_an_invalid_value_is_still_not_validated() {
    let (_origin, tree) = including(
        "[remotes]\nshared: git ''\nvendor: file url=ftp://e.example/v.vim sha256=00 when=\"work &&\"\n\n\
         [actions]\ncache: create-dir ~/.cache/corp\n",
    );

    let assertion = tree.batfiles().arg("sync").assert().success();

    let stderr = stderr_of(&assertion);
    assert_eq!(
        stderr.matches("ignoring the remotes").count(),
        1,
        "{stderr}"
    );
    assert!(tree.home(".cache/corp").is_dir());
}

#[test]
fn an_edit_that_fails_names_the_key_as_it_is_written() {
    for (existing, assignment, expected) in [
        (
            "{\"editor\": 1}",
            "editor.\"tab.size\" = 2",
            "`editor.\"tab.size\"` leads through `editor`, which is not an object",
        ),
        (
            "{}",
            "editor.font = ${nope}",
            "`editor.font` \"nope\" cannot be evaluated at character 1: `nope` is not declared. \
             Add `nope: false` to [vars] in batfiles.conf",
        ),
        (
            "{}",
            "editor.font = \"a ${nope}\"",
            "`editor.font` \"a ${nope}\" cannot be evaluated at character 5: `nope` is not \
             declared. Add `nope: false` to [vars] in batfiles.conf",
        ),
        (
            "{ // mine\n}",
            "editor.font = 'a'",
            "for a file with comments or trailing commas, set `format=jsonc`",
        ),
    ] {
        let tree = leaf(&format!(
            "[actions]\nsettings: edit-config ~/settings.json {{\n  {assignment}\n}}\n"
        ));
        fs::write(tree.home("settings.json"), existing).expect("an existing file");

        let error = refused(&tree);

        assert!(error.contains(expected), "no `{expected}` in:\n{error}");
        for field in ["expression", "template"] {
            assert!(!error.contains(field), "`{field}` in:\n{error}");
        }
        assert_eq!(
            fs::read_to_string(tree.home("settings.json")).expect("the file"),
            existing
        );
    }
}

#[test]
fn a_hint_to_declare_a_variable_names_the_file_only_if_it_was_read() {
    let tree = leaf("");
    let eval = |args: &[&str]| {
        let assertion = tree
            .batfiles()
            .args(["vars", "eval", "${nope}"])
            .args(args)
            .assert()
            .code(1);
        stderr_of(&assertion)
    };

    let read = eval(&[]);
    assert!(
        read.contains("Add `nope: false` to [vars] in batfiles.conf, run `batfiles vars set nope"),
        "{read}"
    );
    let unread = eval(&["--no-manifest-vars"]);
    assert!(
        unread.contains("`nope` is not declared. Run `batfiles vars set nope <value>`, or write"),
        "{unread}"
    );
    assert!(!unread.contains("[vars]"), "{unread}");
    for error in [read, unread] {
        assert_in_the_authors_terms(&error);
    }
}

#[test]
fn a_permission_and_missing_data_are_asked_of_the_leaf() {
    let origin = BareRepo::new();
    origin.publish(
        "batfiles.conf",
        "[vars]\ntoken: ${env.HOME}\n\n[actions]\ncache: create-dir ~/${env.HOME}\n",
        "an included repository",
    );
    let remote = format!(
        "[remotes]\ncorporate: git '{}'\n\n[actions]\ncorp: include-remote corporate",
        display(&origin.origin())
    );

    let error = refused(&leaf(&format!("{remote}\n")));
    assert!(
        error.contains("allow-env-templates=true")
            && error.contains("the leaf's `corporate` remote"),
        "{error}"
    );

    let error = refused(&leaf(&format!("{remote} pass-data=[models]\n")));
    assert!(
        error.contains("models") && error.contains("batfiles.conf"),
        "{error}"
    );
}

// Where an error is reported

/// The error for `manifest`, from its message on.
fn error_for(manifest: &str) -> String {
    let error = refused(&leaf(manifest));
    let message = error.split_once("MANIFEST: ").expect("a heading").1;
    message.trim_end().to_owned()
}

/// Two actions, of which the second is `record`, from line 3 on.
fn second_action(record: &str) -> String {
    format!("[actions]\none: create-dir ~/one\n{record}\n")
}

#[test]
fn a_bad_template_in_the_second_assignment_of_the_second_action() {
    let error = error_for(&second_action(
        "edit-config ~/a.json {\n  a = 1\n  b = \"${\"\n}",
    ));
    assert_eq!(
        error,
        "unclosed interpolation, expected '}'; for text that is not an expression, use single \
         quotes or `$${`\n\
         at line 5, column 8\n  |\n\
         5 |   b = \"${\"\n  \
           |        ^^"
    );
}

#[test]
fn a_bad_second_item_of_a_list_and_a_wide_character_before_it() {
    assert_eq!(
        error_for(&second_action(
            "two: run true\n  trigger.after=[one, three]"
        )),
        "action 2: `after` names `three`, which no action in this manifest declares; write \
         `@three` to follow a remote\n\
         at line 4, column 23\n  |\n\
         4 |   trigger.after=[one, three]\n  \
           |                       ^^^^^"
    );
    // A character of several bytes counts as one, and the mark allows for two cells.
    let error = error_for(&second_action("create-dir ~/日本 mode=true"));
    assert!(
        error.ends_with(
            "\nat line 3, column 17\n  |\n\
             3 | create-dir ~/日本 mode=true\n  \
               |                   ^^^^"
        ),
        "{error}"
    );
}

#[test]
fn a_missing_argument_or_payload_points_to_the_record_that_lacks_it() {
    let error = error_for(&second_action("two: create-dir"));
    assert!(
        error.starts_with("`dest` is missing: ") && error.contains("\nat line 3, column "),
        "{error}"
    );
    let error = error_for("[vars]\nemail: {\n  when=work\n}\n");
    assert!(error.contains("\nat line 3, column 3\n"), "{error}");
}

#[test]
fn a_conflict_points_to_both_declarations() {
    assert_eq!(
        error_for(&second_action("one: create-dir ~/two")),
        "action 2 repeats the id `one`, which action 1 already uses\n\
         at line 3, column 1 (first at line 2, column 1)\n  |\n\
         3 | one: create-dir ~/two\n  \
           | ^^^"
    );
    for (manifest, place) in [
        (
            "[vars]\na: x\n\n[vars]\n",
            "at line 4, column 2 (first at line 1, column 2)",
        ),
        (
            "[vars]\na: x\na: y\n",
            "at line 3, column 1 (first at line 2, column 1)",
        ),
        (
            "[actions]\nrun a group=b group=c\n",
            "at line 2, column 15 (first at line 2, column 7)",
        ),
        (
            "[vars]\na: x cache=1h\n",
            "a variable is a value or runs a `command`, and each takes only its own attributes\n\
             at line 2, column 6 (first at line 2, column 4)",
        ),
        (
            "[vars]\na: x {\n  y\n}\n",
            "a variable either has cases, each with its own attributes, or is one declaration\n\
             at line 2, column 6 (first at line 2, column 4)",
        ),
    ] {
        let error = error_for(manifest);
        assert!(error.contains(place), "no `{place}` in:\n{error}");
    }
}

#[test]
fn a_rejected_forge_url_is_quoted_where_it_is_written() {
    assert_eq!(
        error_for("[forges]\ncorp: https://me:example==@ghe.example https://ghe.example/api/v3\n"),
        "forge `corp`: origin `https://me:example==@ghe.example` contains credentials before \
         `@`; Git supplies a forge's credential\n\
         at line 2, column 7\n  |\n\
         2 | corp: https://me:example==@ghe.example https://ghe.example/api/v3\n  \
           |       ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^"
    );
}

#[test]
fn control_characters_never_reach_the_terminal() {
    for manifest in [
        "[forges]\ncorp: \"https://me\\u001b[2J@e.example\" https://e.example\n",
        "[remotes]\na: file url=\"ftp://\\u001b[2J\"\n",
        "[vars]\n\"\\u001b[2J\": x\n",
        "[actions]\n\"\\u001b[2J\" a\n",
        "[vars]\na: \"\u{1b}[2J\"\n",
        "[\u{1b}[2J]\n",
    ] {
        let tree = leaf(manifest);
        let error = stderr_of(&tree.batfiles().arg("sync").assert().code(1));
        assert!(
            !error.contains(|c: char| c.is_control() && c != '\n'),
            "{error:?}"
        );
    }
}

/// Windows allows no control character in a name.
#[cfg(unix)]
#[test]
fn control_characters_in_a_path_are_escaped_in_errors() {
    let tree = Tree::new();
    let repo = tree.repository("re\npo\u{1b}[2J");
    let shown = display(&repo.join("batfiles.conf"))
        .replace('\n', "\\n")
        .replace('\u{1b}', "\\u{1b}");
    for (command, manifest, problem) in [
        ("sync", "[vars", "invalid manifest in"),
        ("fmt", "[vars", "invalid manifest in"),
        (
            "sync",
            "[actions]\nsymlink @a ~/a\n",
            "invalid configuration in",
        ),
        (
            "sync",
            "[actions]\nsymlink-dir batfiles.conf ~/a\n",
            "not a directory:",
        ),
    ] {
        fs::write(repo.join("batfiles.conf"), manifest).expect("a manifest");
        let assertion = tree
            .batfiles()
            .args([command, "--batfiles-dir"])
            .arg(&repo)
            .assert()
            .code(1);
        let error = stderr_of(&assertion);
        assert!(
            error.starts_with(&format!("error: {problem} {shown}")),
            "{error:?}"
        );
        assert!(!error.contains('\u{1b}'), "{error:?}");
    }
}

#[test]
fn an_error_in_an_included_manifest_is_located_there_past_its_ignored_remotes() {
    let (_origin, tree) = including(
        "[forges]\ngithub: '' ''\n[remotes]\nshared: git ''\n[actions]\ncopy @shared/a ~/a\n",
    );
    let error = refused(&tree);
    assert!(
        error.contains("action 1: source `@shared/a` names a remote")
            && error.contains("at line 6, column 6\n"),
        "{error}"
    );
}
