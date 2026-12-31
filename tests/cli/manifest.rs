//! Reading `batfiles.conf`. Every case here is refused before anything is
//! executed, so all of them run on every platform.

use std::fs;

use crate::support::*;

#[test]
fn a_repository_without_a_manifest_fails_and_names_the_file() {
    let tree = Tree::new();
    fs::remove_file(tree.manifest()).expect("the fixture manifest");

    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    let stderr = stderr_of(&assertion);
    assert!(
        stderr.contains(&format!(
            "{} has no batfiles.conf",
            display(&tree.path("repo"))
        )),
        "the missing file was not named:\n{stderr}"
    );
}

#[test]
fn a_malformed_manifest_names_the_file_and_where_it_broke() {
    let tree = Tree::new();
    fs::write(tree.manifest(), "[actions\n").expect("a malformed manifest");

    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    let stderr = stderr_of(&assertion);
    for expected in [display(&tree.manifest()), "line 1".to_owned()] {
        assert!(stderr.contains(&expected), "no `{expected}` in:\n{stderr}");
    }
}

// Variable schema validation; condition evaluation is covered in `conditions.rs`.

#[test]
fn a_vars_section_alone_changes_nothing() {
    let tree = Tree::new();
    tree.write_manifest(
        r#"[vars]
work:    false
profile: personal
_rank:   3
empty:   ""

[actions]
create-dir ~/.config
"#,
    );

    tree.batfiles().arg("sync").assert().success();

    assert!(
        tree.home(".config").is_dir(),
        "the run did not install what the manifest asked for"
    );
}

#[test]
fn a_variable_name_follows_its_own_rule_rather_than_the_id_rule() {
    for name in ["oh-my-zsh", "1up", "has.dot"] {
        let stderr = rejected(&format!("[vars]\n{name}: x\n"));
        for expected in [name, "a variable name must start with"] {
            assert!(stderr.contains(expected), "no `{expected}` in:\n{stderr}");
        }
    }
}

#[test]
fn a_name_the_expression_language_owns_is_rejected() {
    for reserved in ["facts", "env", "vars", "true", "false"] {
        let stderr = rejected(&format!("[vars]\n{reserved}: x\n"));
        assert!(
            stderr.contains("reserved by the expression language"),
            "`{reserved}` was accepted:\n{stderr}"
        );
    }
}

#[test]
fn a_list_is_not_a_variables_value_and_is_rejected_where_it_is_written() {
    let stderr = rejected("[vars]\nnames: [a]\n");
    for expected in ["a variable holds one string", "line 2"] {
        assert!(stderr.contains(expected), "no `{expected}` in:\n{stderr}");
    }
}

#[test]
fn a_malformed_dynamic_variable_declaration_is_rejected_by_line() {
    for (document, expected) in [
        (
            "[vars]\nhas_op: command=true chache=1h\n",
            "a variable takes no `chache`",
        ),
        (
            "[vars]\nemail: cache=1h\n",
            "needs a value, `command=`, or a block of cases",
        ),
        ("[vars]\nemail: command=[]\n", "has nothing to run"),
        (
            "[vars]\nemail: command=true cache=-1h\n",
            "cannot be negative",
        ),
        (
            "[vars]\nemail: command=true command-timeout=0s\n",
            "must be greater than zero",
        ),
        (
            "[vars]\nemail: command=true capture=stderr\n",
            "`capture` must be `stdout` or `status`, not `stderr`",
        ),
    ] {
        let stderr = rejected(document);
        assert!(stderr.contains(expected), "no `{expected}` in:\n{stderr}");
        assert!(stderr.contains("line"), "no line in:\n{stderr}");
    }
}

// Default-disabled schema validation; adoption is covered in `bootstrap.rs`.

#[test]
fn a_default_disabled_section_is_accepted_and_changes_nothing() {
    let tree = Tree::new();
    tree.write_manifest(
        "[default-disabled]
action p10k
action core.zshrc when=work
group  gui

[actions]
create-dir ~/.config
",
    );

    tree.batfiles().arg("sync").assert().success();

    assert!(
        tree.home(".config").is_dir(),
        "the run did not install what the manifest asked for"
    );
    assert!(
        !tree.disabled().exists(),
        "the candidates were adopted, which is `clone`'s to do"
    );
}

#[test]
fn a_default_disabled_candidate_does_not_disable_anything_under_sync() {
    let tree = Tree::new();
    tree.write_manifest(
        "[default-disabled]
action config

[actions]
config: create-dir ~/.config
",
    );

    tree.batfiles().arg("sync").assert().success();

    assert!(
        tree.home(".config").is_dir(),
        "the candidate disabled the action it names"
    );
}

#[test]
fn a_candidate_takes_a_condition_and_still_changes_nothing_under_sync() {
    let tree = Tree::new();
    tree.write_manifest(
        r#"[default-disabled]
action config when=work

group gui unless="facts.os == 'macos'"

[actions]
config: create-dir ~/.config
"#,
    );

    tree.batfiles().arg("sync").assert().success();

    assert!(
        tree.home(".config").is_dir(),
        "the candidate's condition took effect on the action it names"
    );
}

#[test]
fn a_candidate_writing_both_conditions_is_rejected() {
    for entry in [
        "[default-disabled]\naction p10k when=work unless=work\n",
        "[default-disabled]\ngroup gui when=work unless=work\n",
    ] {
        let stderr = rejected(entry);
        assert!(
            stderr.contains("writes both `when` and `unless`"),
            "the entry was accepted:\n{stderr}"
        );
    }
}

#[test]
fn a_candidates_condition_is_parsed_where_it_is_written() {
    let stderr = rejected(
        r#"[default-disabled]
action p10k when="work &&"
"#,
    );
    assert!(
        stderr.contains("is not a valid condition"),
        "the condition was accepted:\n{stderr}"
    );
}

#[test]
fn a_candidate_may_name_a_qualified_address() {
    let tree = Tree::new();
    fs::write(
        tree.manifest(),
        "[default-disabled]
action core.p10k

group core.gui
",
    )
    .expect("a manifest");

    tree.batfiles().arg("sync").assert().success();
}

#[test]
fn a_candidate_naming_a_malformed_address_is_rejected() {
    for entry in [
        "[default-disabled]\naction core..p10k\n",
        "[default-disabled]\ngroup \"my group\"\n",
        "[default-disabled]\naction p10k\naction core..p10k\n",
    ] {
        let stderr = rejected(entry);
        assert!(
            stderr.contains("not a valid address"),
            "the name was accepted:\n{stderr}"
        );
    }
}

#[test]
fn a_candidate_without_the_field_that_names_it_is_rejected() {
    for record in ["action when=work", "group unless=work"] {
        let stderr = rejected(&format!("[default-disabled]\n{record}\n"));
        assert!(stderr.contains("`id` is missing"), "{record}:\n{stderr}");
    }
}

#[test]
fn the_default_disabled_records_are_closed_like_every_other() {
    for (document, field) in [
        ("[default-disabled]\nremote core\n", "remote"),
        ("[default-disabled]\naction p10k reason=slow\n", "reason"),
        ("[default-disabled]\ngroup gui reason=slow\n", "reason"),
        ("[default-disabled]\ngroup gui group=gui\n", "group"),
    ] {
        let stderr = rejected(document);
        assert!(stderr.contains(field), "`{field}` was not named:\n{stderr}");
    }
}

#[test]
fn the_two_symlink_types_do_not_share_a_field_set() {
    let stderr = rejected("[actions]\nsymlink files ~ source-dir=files\n");
    assert!(
        stderr.contains("source-dir"),
        "the field was not named:\n{stderr}"
    );

    let stderr = rejected("[actions]\nsymlink-dir files ~ source=files/zshrc\n");
    assert!(
        stderr.contains("`source`"),
        "the field was not named:\n{stderr}"
    );
}

#[test]
fn a_symlink_dir_filter_matches_child_names_and_so_refuses_a_slash() {
    let stderr = rejected("[actions]\nsymlink-dir files ~ exclude=[README.md, config/private]\n");
    assert!(
        stderr.contains("exclude pattern `config/private` contains `/`"),
        "the pattern was not named:\n{stderr}"
    );
}

#[test]
fn a_filter_pattern_that_is_not_a_glob_is_rejected() {
    for (pattern, expected) in [
        ("[abc", "is not a glob"),
        ("", "a pattern is empty"),
        ("/zshrc", "starts with `/`"),
    ] {
        let stderr = rejected(&format!(
            "[actions]\nsymlink-dir files ~ include=\"{pattern}\"\n"
        ));
        assert!(
            stderr.contains(expected),
            "no `{expected}` for `{pattern}`:\n{stderr}"
        );
    }
}

#[test]
fn a_symlink_dir_missing_a_required_field_is_rejected() {
    let stderr = rejected("[actions]\nsymlink-dir files\n");
    assert!(
        stderr.contains("dest-dir"),
        "the field was not named:\n{stderr}"
    );
}

#[test]
fn a_symlink_dirs_paths_follow_the_same_rules_as_a_symlinks() {
    for (source_dir, dest_dir, expected) in [
        ("../secrets", "~", "resolves outside the repository"),
        ("/etc", "~", "not relative to the repository root"),
        (".", "~", "names the whole repository"),
        ("", "~", "source is empty"),
        ("files", "", "dest-dir is empty"),
        ("files", "~other/x", "another user's home"),
    ] {
        let stderr = rejected(&one_symlink_dir(source_dir, dest_dir, false));
        assert!(
            stderr.contains(expected),
            "no `{expected}` for `{source_dir}` -> `{dest_dir}` in:\n{stderr}"
        );
    }
}

#[test]
fn a_create_dir_has_nothing_to_install_and_so_takes_no_source() {
    let stderr = rejected("[actions]\ncreate-dir ~/.config source=files\n");
    assert!(
        stderr.contains("source"),
        "the field was not named:\n{stderr}"
    );
}

#[test]
fn a_create_dir_without_a_destination_is_rejected() {
    let stderr = rejected("[actions]\ncreate-dir\n");
    assert!(
        stderr.contains("dest"),
        "the field was not named:\n{stderr}"
    );
}

#[test]
fn a_create_dirs_destination_follows_the_same_rules_as_a_symlinks() {
    for (dest, expected) in [
        ("", "dest is empty"),
        ("~other/.config", "another user's home"),
    ] {
        let stderr = rejected(&one_create_dir(dest));
        assert!(
            stderr.contains(expected),
            "no `{expected}` for dest `{dest}` in:\n{stderr}"
        );
    }
}

#[test]
fn dot_prefix_is_not_a_field_a_copy_has() {
    let stderr = rejected("[actions]\ncopy seed ~/.config dot-prefix=true\n");
    assert!(
        stderr.contains("dot-prefix"),
        "the field was not named:\n{stderr}"
    );
}

#[test]
fn the_two_copy_types_do_not_share_a_field_set() {
    let stderr = rejected("[actions]\ncopy seed ~ source-dir=seed\n");
    assert!(
        stderr.contains("source-dir"),
        "the field was not named:\n{stderr}"
    );

    let stderr = rejected("[actions]\ncopy-dir seed ~ source=seed/gitconfig\n");
    assert!(
        stderr.contains("`source`"),
        "the field was not named:\n{stderr}"
    );
}

#[test]
fn the_copy_types_take_filters_that_may_reach_below_a_child() {
    let tree = Tree::new();
    tree.repo_file("seed/a/b", "b\n");
    tree.write_manifest(
        "[actions]
copy     seed ~/one include=a/*
copy-dir seed ~/two exclude=[a/c, **/*.bak]
",
    );
    tree.batfiles().arg("sync").assert().success();
    assert!(tree.home("one/a/b").is_file());
    assert!(tree.home("two/a/b").is_file());
}

#[test]
fn the_copy_types_paths_follow_the_same_rules_as_every_other() {
    for (manifest, expected) in [
        (
            one_copy("../secrets", "~/.x"),
            "resolves outside the repository",
        ),
        (one_copy(".", "~/.x"), "names the whole repository"),
        (one_copy("seed", ""), "dest is empty"),
        (one_copy("seed", "~other/x"), "another user's home"),
        (
            one_copy_dir("/etc", "~", false),
            "not relative to the repository root",
        ),
        (one_copy_dir("", "~", false), "source is empty"),
    ] {
        let stderr = rejected(&manifest);
        assert!(
            stderr.contains(expected),
            "no `{expected}` in:\n{stderr}\nfor manifest:\n{manifest}"
        );
    }
}

/// Every action that installs from a repository path, with the names of its source and
/// destination.
const INSTALLING: [(&str, &str, &str); 6] = [
    ("symlink", "source", "dest"),
    ("copy", "source", "dest"),
    ("template", "source", "dest"),
    ("git-clone-list", "source", "dest-dir"),
    ("symlink-dir", "source-dir", "dest-dir"),
    ("copy-dir", "source-dir", "dest-dir"),
];

/// A `create-dir` that would succeed, followed by one action of type `kind` reading `source`, in
/// a manifest declaring the tree remote `core`.
fn installing(kind: &str, source: &str) -> String {
    format!(
        "[remotes]\ncore: git https://127.0.0.1:1/core.git\n\n\
         [actions]\ncreate-dir ~/made\n{kind} {source} files/zshrc\n"
    )
}

#[test]
fn a_source_in_the_home_is_rejected_before_anything_changes() {
    for (kind, source_field, dest_field) in INSTALLING {
        for (source, tree_name) in [
            ("~", "the repository"),
            ("~/file", "the repository"),
            ("@core/~", "remote `core`"),
            ("@core/~/file", "remote `core`"),
        ] {
            let tree = Tree::new();
            tree.write_manifest(&installing(kind, source));
            let state = || {
                ["repo", "home", "config", "state"].map(|name| {
                    let root = tree.path(name);
                    root.exists().then(|| snapshot(&root))
                })
            };
            let before = state();
            let stderr = fails(&tree, &["sync"]);
            let expected = format!(
                "action 2: {source_field} `{source}` uses `~`, the home directory, but \
                 `{source_field}` must be a path within {tree_name}; are `{source_field}` and \
                 `{dest_field}` swapped?"
            );
            assert!(stderr.contains(&expected), "no `{expected}` in:\n{stderr}");
            assert_eq!(state(), before, "{kind}: {source}");
            assert_eq!(entries(&tree.path("cache")), ["run.lock"]);
        }
    }
}

#[test]
#[cfg(unix)]
fn a_tilde_elsewhere_in_a_source_is_ordinary_text() {
    for source in ["~foo", "files/~/foo"] {
        let tree = Tree::new();
        tree.repo_file(&format!("{source}/child"), "text\n");
        tree.repo_file(&format!("{source}.txt"), "# nothing to clone\n");
        let mut manifest = "[actions]\n".to_owned();
        for (index, (kind, _, _)) in INSTALLING.iter().enumerate() {
            // A template's source and a clone list are files.
            let suffix = match *kind {
                "template" | "git-clone-list" => ".txt",
                _ => "",
            };
            manifest.push_str(&format!("{kind} {source}{suffix} ~/{index}\n"));
        }
        tree.write_manifest(&manifest);
        ok(&tree, &["sync"]);
        for installed in ["0/child", "1/child", "2", "4/child", "5/child"] {
            assert!(
                tree.home(installed).exists(),
                "`{installed}` from `{source}`"
            );
        }
    }
}

#[test]
fn a_type_the_format_does_not_specify_is_not_an_action_at_all() {
    let stderr = rejected("[actions]\nrsync a\n");
    assert!(
        stderr.contains("rsync"),
        "the type was not named:\n{stderr}"
    );
}

#[test]
fn an_action_missing_a_required_field_is_rejected() {
    let stderr = rejected("[actions]\nsymlink files/zshrc\n");
    assert!(
        stderr.contains("dest"),
        "the field was not named:\n{stderr}"
    );
}

#[test]
fn an_id_that_breaks_the_id_rule_is_rejected() {
    let stderr = rejected("[actions]\ncore.zshrc: symlink files/zshrc ~/.zshrc\n");
    for expected in ["core.zshrc", "not a valid ID"] {
        assert!(stderr.contains(expected), "no `{expected}` in:\n{stderr}");
    }
}

#[test]
fn a_source_outside_the_repository_is_rejected() {
    for source in ["../secrets", "shell/../../secrets", "/etc/hosts"] {
        let stderr = rejected(&one_symlink(source, "~/.zshrc"));
        assert!(
            stderr.contains(source),
            "`{source}` was not named:\n{stderr}"
        );
    }
}

#[test]
fn a_source_naming_the_whole_repository_is_rejected() {
    for (source, expected) in [
        ("", "source is empty"),
        (".", "names the whole repository"),
        ("shell/..", "names the whole repository"),
    ] {
        let stderr = rejected(&one_symlink(source, "~/.zshrc"));
        assert!(
            stderr.contains(expected),
            "no `{expected}` for source `{source}` in:\n{stderr}"
        );
    }
}

#[test]
fn a_path_within_a_remote_may_not_start_the_reference_over() {
    let stderr = rejected(&format!(
        "[remotes]\ncore: git https://git.example/core.git\n\n{}",
        one_symlink("@core/@work/zshrc", "~/.zshrc")
    ));
    for expected in ["@core/@work/zshrc", "starts with `@`"] {
        assert!(stderr.contains(expected), "no `{expected}` in:\n{stderr}");
    }
}

#[test]
fn an_empty_dest_is_rejected_in_favor_of_writing_the_home_out() {
    let stderr = rejected(&one_symlink("shell/zshrc", ""));
    for expected in ["dest is empty", "write `~`"] {
        assert!(stderr.contains(expected), "no `{expected}` in:\n{stderr}");
    }
}

#[test]
fn a_dest_naming_another_users_home_is_rejected() {
    let stderr = rejected(&one_symlink("shell/zshrc", "~other/.zshrc"));
    assert!(
        stderr.contains("~other/.zshrc"),
        "the destination was not named:\n{stderr}"
    );
}

#[test]
fn a_rejected_path_names_the_action_it_was_written_on() {
    // Keep the first action valid to check that the error identifies the second.
    let stderr = rejected("[actions]\nsymlink shell/zshrc ~/.zshrc\nsymlink \"\" ~/.zshenv\n");
    assert!(
        stderr.contains("action 2"),
        "the offending action was not located:\n{stderr}"
    );
}

#[test]
fn a_repeated_action_id_is_rejected_and_both_uses_located() {
    let stderr = rejected(
        "[actions]
zshrc: symlink files/zshrc       ~/.zshrc
zshrc: symlink files/zshrc.local ~/.zshrc.local
",
    );
    for expected in ["zshrc", "action 2", "action 1"] {
        assert!(stderr.contains(expected), "no `{expected}` in:\n{stderr}");
    }
}

#[test]
fn a_command_that_does_not_need_the_manifest_does_not_read_it() {
    let tree = Tree::new();
    fs::write(tree.manifest(), "[actions\n").expect("a malformed manifest");

    tree.batfiles()
        .args(["vars", "set", "profile", "work"])
        .assert()
        .success();
}
