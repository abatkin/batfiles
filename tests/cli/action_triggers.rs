//! CLI tests for `trigger` on `copy`, `copy-dir`, `fetch-file`, and `fetch-archive`: when each
//! checks its destinations, what `apply-action` and `--refresh-content` override, and what
//! `runs.toml` keeps. `run_action.rs` covers the same triggers on commands.

use std::fs;

use jiff::{SignedDuration, Timestamp};

use crate::support::*;

/// A `copy` of `source` to `~/<id>`, with `trigger` written as TOML.
fn copy(id: &str, source: &str, trigger: &str) -> String {
    format!(
        "{}id = \"{id}\"\ngroup = \"files\"\ntrigger = {trigger}\n\n",
        one_copy(source, &format!("~/{id}"))
    )
}

/// A `copy-dir` of `seed` into `~/seeds`, with the ID `seeds` and `trigger` written as TOML.
fn copy_dir(trigger: &str) -> String {
    format!(
        "{}id = \"seeds\"\ntrigger = {trigger}\n\n",
        one_copy_dir("seed", "~/seeds", false)
    )
}

/// A `fetch-file` of `/<path>` from `server` to `~/<id>`, with `trigger` written as TOML.
fn fetch(id: &str, server: &Server, path: &str, trigger: &str) -> String {
    format!(
        r#"[[actions]]
type = "fetch-file"
id = "{id}"
group = "files"
source = "{}/{path}"
dest = "~/{id}"
trigger = {trigger}

"#,
        server.address()
    )
}

fn serving_tool() -> Server {
    Server::new(&[("/tool", Reply::Body("tool\n"))])
}

fn leaf(manifest: &str) -> Tree {
    let tree = Tree::new();
    tree.write_manifest(manifest);
    tree
}

fn read(tree: &Tree, name: &str) -> String {
    fs::read_to_string(tree.home(name)).unwrap_or_else(|error| panic!("`{name}`: {error}"))
}

/// The record `runs.toml` keeps for the action at `address`, or an empty table without one.
fn record(tree: &Tree, address: &str) -> toml::Table {
    if !runs_toml(tree).exists() {
        return toml::Table::new();
    }
    let document: toml::Table = toml::from_str(&runs_document(tree)).expect("a TOML document");
    document
        .get("actions")
        .and_then(|actions| actions.get(address))
        .and_then(toml::Value::as_table)
        .cloned()
        .unwrap_or_default()
}

fn has_succeeded(tree: &Tree, address: &str) -> bool {
    record(tree, address).contains_key("success-generation")
}

fn changed_in(tree: &Tree, address: &str) -> Option<i64> {
    record(tree, address)
        .get("last-changed")
        .and_then(toml::Value::as_integer)
}

/// Every trigger but `missing`, as TOML, for a manifest declaring an earlier action `first`.
const SCHEDULES: [&str; 5] = [
    r#""always""#,
    r#""bootstrap""#,
    r#""once""#,
    r#"{ every = "24h" }"#,
    r#"{ after = "first" }"#,
];

#[test]
fn a_missing_trigger_seeds_vacant_destinations_and_keeps_an_edited_one() {
    for trigger in ["", "trigger = \"missing\"\n"] {
        let tree = leaf(&format!(
            "{}id = \"rc\"\ngroup = \"files\"\n{trigger}",
            one_copy("rc", "~/rc")
        ));
        tree.repo_file("rc", "theirs\n");
        ok(&tree, &["sync"]);
        fs::write(tree.home("rc"), "mine\n").expect("the user's edit");

        for args in [
            &["sync"][..],
            &["apply-group", "--group", "files"],
            &["apply-action", "--id", "rc"],
        ] {
            let stderr = ok(&tree, &[args, &["-v"]].concat());
            assert_eq!(read(&tree, "rc"), "mine\n", "{trigger}{args:?}");
            assert!(stderr.contains("kept "), "{trigger}{args:?}\n{stderr}");
        }
        assert!(backups_of(&tree.home("rc")).is_empty());

        ok(&tree, &["apply-action", "--id", "rc", "--refresh-content"]);
        assert_eq!(read(&tree, "rc"), "theirs\n", "{trigger}");
        assert_eq!(backups_of(&tree.home("rc")).len(), 1, "{trigger}");

        fs::remove_file(tree.home("rc")).expect("the seed");
        ok(&tree, &["sync"]);
        assert_eq!(read(&tree, "rc"), "theirs\n", "a vacant seed is installed");
        assert!(!has_succeeded(&tree, "rc"), "`missing` keeps no success");
    }
}

#[test]
fn an_always_trigger_checks_every_file_action_on_every_sync() {
    let server = Server::new(&[
        ("/tool", Reply::Body("tool\n")),
        (
            "/tool.tar.gz",
            Reply::Bytes(tarball(&[Member::File("README.md", 0o644, "# tool\n")])),
        ),
    ]);
    let tree = leaf(&format!(
        r#"{}{}{}[[actions]]
type = "fetch-archive"
id = "tree"
source = "{}/tool.tar.gz"
dest = "~/tree"
trigger = "always"
"#,
        copy("rc", "rc", r#""always""#),
        copy_dir(r#""always""#),
        fetch("tool", &server, "tool", r#""always""#),
        server.address()
    ));
    tree.repo_file("rc", "rc\n");
    tree.repo_file("seed/child", "child\n");
    let installed = [
        ("rc", "rc\n"),
        ("seeds/child", "child\n"),
        ("tool", "tool\n"),
        ("tree/README.md", "# tool\n"),
    ];
    ok(&tree, &["sync"]);
    let before = snapshot(&tree.path("home"));
    let history = runs_document(&tree);

    let stderr = ok(&tree, &["sync", "-v"]);
    assert_eq!(
        snapshot(&tree.path("home")),
        before,
        "a match is left alone"
    );
    assert_eq!(server.requests(), 4, "each sync checks");
    assert_eq!(
        runs_document(&tree),
        history,
        "a match under `always` records nothing"
    );
    for name in ["rc", "seeds/child", "tool", "tree"] {
        let expected = format!("unchanged {}", display(&tree.home(name)));
        assert!(stderr.contains(&expected), "no `{expected}` in:\n{stderr}");
    }

    for (name, _) in installed {
        fs::write(tree.home(name), "mine\n").expect("the user's edit");
    }
    ok(&tree, &["sync"]);
    for (name, content) in installed {
        assert_eq!(read(&tree, name), content);
    }
    for name in ["rc", "seeds/child", "tool", "tree"] {
        assert_eq!(backups_of(&tree.home(name)).len(), 1, "{name}");
    }
}

/// The staged copy a match discards holds the source's read-only directory, which must not leave
/// it in the next check's way.
#[cfg(unix)]
#[test]
fn a_matching_tree_with_a_read_only_directory_is_checked_on_every_sync() {
    use std::os::unix::fs::PermissionsExt;

    let set_mode = |path: &std::path::Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("a mode");
    };
    let tree = leaf(&copy("tree", "tree", r#""always""#));
    tree.repo_file("tree/locked/inner/file", "x\n");
    let locked = tree.path("repo/tree/locked");
    set_mode(&locked.join("inner"), 0o500);
    set_mode(&locked, 0o555);

    for _ in 0..3 {
        let stderr = ok(&tree, &["sync", "-v"]);
        assert!(!stderr.contains("could not remove"), "{stderr}");
        assert_eq!(entries(&tree.path("home")), ["tree"], "staging was left");
    }
    let mode = |path: &str| {
        let found = fs::metadata(tree.home(path)).expect("a directory");
        found.permissions().mode() & 0o777
    };
    assert_eq!(mode("tree/locked"), 0o555);
    assert_eq!(mode("tree/locked/inner"), 0o500);
    assert!(backups_of(&tree.home("tree")).is_empty());

    // Restore permissions for temporary-directory cleanup.
    for root in [locked, tree.home("tree/locked")] {
        set_mode(&root, 0o755);
        set_mode(&root.join("inner"), 0o755);
    }
}

/// `tool/` names nothing where `tool` is a file, though the two are equal as paths.
#[cfg(unix)]
#[test]
fn a_link_differing_only_in_a_trailing_slash_does_not_satisfy_once() {
    let server = Server::new(&[(
        "/tool.tar.gz",
        Reply::Bytes(tarball(&[
            Member::File("tool", 0o644, "tool\n"),
            Member::Symlink("current", "tool"),
        ])),
    )]);
    let tree = leaf(&format!(
        r#"[[actions]]
type = "fetch-archive"
id = "tree"
source = "{}/tool.tar.gz"
dest = "~/tree"
trigger = "once"
"#,
        server.address()
    ));
    ok(&tree, &["sync"]);
    fs::remove_file(runs_toml(&tree)).expect("the history");
    let link = tree.home("tree/current");
    fs::remove_file(&link).expect("the link");
    std::os::unix::fs::symlink("tool/", &link).expect("a broken link");

    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "tree/current"), "tool\n");
    assert_eq!(backups_of(&tree.home("tree")).len(), 1);
    assert_eq!(changed_in(&tree, "tree"), Some(1));
}

#[test]
fn a_bootstrap_trigger_checks_only_in_a_bootstrap() {
    let tree = leaf(&copy("rc", "rc", r#""bootstrap""#));
    tree.repo_file("rc", "theirs\n");
    let stderr = ok(&tree, &["sync", "-v"]);
    assert!(!tree.home("rc").exists());
    assert!(stderr.contains("not run: not a bootstrap run"), "{stderr}");

    fs::write(tree.home("rc"), "mine\n").expect("an existing file");
    ok(&tree, &["sync", "--bootstrap"]);
    assert_eq!(read(&tree, "rc"), "theirs\n");
    assert_eq!(backups_of(&tree.home("rc")).len(), 1);

    let origin = BareRepo::new();
    origin.publish("rc", "theirs\n", "a source");
    origin.publish(
        "batfiles.toml",
        &copy("rc", "rc", r#""bootstrap""#),
        "a manifest",
    );
    let fresh = Tree::roots();
    ok(&fresh, &["clone", &display(&origin.origin())]);
    assert_eq!(read(&fresh, "rc"), "theirs\n");
}

#[test]
fn a_once_seed_stays_deleted_where_a_missing_one_returns() {
    let server = serving_tool();
    let tree = leaf(&format!(
        "{}{}",
        fetch("once", &server, "tool", r#""once""#),
        copy("missing", "rc", r#""missing""#),
    ));
    tree.repo_file("rc", "rc\n");
    ok(&tree, &["sync"]);
    assert_eq!(server.requests(), 1);
    assert!(has_succeeded(&tree, "once"));

    for name in ["once", "missing"] {
        fs::remove_file(tree.home(name)).expect("an installed file");
    }
    let stderr = ok(&tree, &["sync", "-v"]);
    assert!(!tree.home("once").exists());
    assert_eq!(read(&tree, "missing"), "rc\n");
    assert!(stderr.contains("not run: already ran"), "{stderr}");
    assert_eq!(server.requests(), 1, "an action that is not due fetched");
}

#[test]
fn a_match_already_in_place_satisfies_once_without_a_change() {
    let tree = leaf(&copy("rc", "rc", r#""once""#));
    let source = tree.repo_file("rc", "same\n");
    fs::copy(&source, tree.home("rc")).expect("a file already in place");
    ok(&tree, &["sync"]);
    assert!(has_succeeded(&tree, "rc"));
    assert_eq!(changed_in(&tree, "rc"), None, "a match is not a change");
    assert!(backups_of(&tree.home("rc")).is_empty());

    // Neither a local edit nor a new source, even one under a changed declaration, matters now.
    tree.write_manifest(&copy("rc", "other", r#""once""#));
    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "rc"), "same\n");
}

#[test]
fn an_action_that_is_not_due_evaluates_no_field_and_reads_no_source() {
    let tree = leaf(
        r#"[[actions]]
type = "copy"
id = "rc"
source = "absent"
dest = "~/${missing}"
trigger = "once"
"#,
    );
    fails(&tree, &["sync"]);
    assert!(!runs_toml(&tree).exists(), "a failure records nothing");
    write_runs(&tree, &succeeded(&["rc"], Timestamp::now()));
    ok(&tree, &["sync"]);
}

#[test]
fn an_every_trigger_checks_when_its_last_success_is_old_enough() {
    let server = serving_tool();
    let tree = leaf(&fetch("tool", &server, "tool", r#"{ every = "24h" }"#));
    let hours_ago = |hours| Timestamp::now() - SignedDuration::from_hours(hours);

    write_runs(&tree, &succeeded(&["tool"], hours_ago(3)));
    let stderr = ok(&tree, &["sync", "-v"]);
    assert!(stderr.contains("not run: ran 3h ago"), "{stderr}");
    assert!(!tree.home("tool").exists());
    assert_eq!(server.requests(), 0);

    write_runs(&tree, &succeeded(&["tool"], hours_ago(25)));
    ok(&tree, &["sync"]);
    assert_eq!(server.requests(), 1);
    assert_eq!(changed_in(&tree, "tool"), Some(2));

    // A match restarts the interval too, and is not a change.
    write_runs(&tree, &succeeded(&["tool"], hours_ago(25)));
    ok(&tree, &["sync"]);
    assert_eq!(server.requests(), 2);
    assert_eq!(changed_in(&tree, "tool"), None);
    ok(&tree, &["sync"]);
    assert_eq!(
        server.requests(),
        2,
        "the match did not restart the interval"
    );
}

#[test]
fn a_failed_fetch_is_tried_again() {
    let server = Server::new(&[]);
    let tree = leaf(&fetch("tool", &server, "tool", r#""once""#));
    fails(&tree, &["sync"]);
    fails(&tree, &["sync"]);
    assert_eq!(server.requests(), 2);
    assert!(!runs_toml(&tree).exists());
}

/// `first`, always checked; `middle`, checked after `first` changes; and `last`, fetched after
/// `middle` changes. All three hold what `server` and the repository give, and have succeeded.
fn a_chain(server: &Server) -> Tree {
    let tree = leaf(&format!(
        "{}{}{}",
        copy("first", "first", r#""always""#),
        copy("middle", "middle", r#"{ after = "first" }"#),
        fetch("last", server, "tool", r#"{ after = ["middle"] }"#),
    ));
    tree.repo_file("first", "one\n");
    tree.repo_file("middle", "one\n");
    ok(&tree, &["sync"]);
    assert_eq!(server.requests(), 1, "a follower that never succeeded runs");
    tree
}

#[test]
fn an_identical_comparison_acknowledges_a_change_without_passing_it_on() {
    let server = serving_tool();
    let tree = a_chain(&server);
    ok(&tree, &["sync"]);
    assert_eq!(changed_in(&tree, "middle"), Some(1));

    tree.repo_file("first", "two\n");
    let stderr = ok(&tree, &["sync", "-v"]);
    assert_eq!(read(&tree, "first"), "two\n");
    assert!(
        stderr.contains(&format!("unchanged {}", display(&tree.home("middle")))),
        "the follower did not check:\n{stderr}"
    );
    assert_eq!(changed_in(&tree, "middle"), Some(1));
    assert!(backups_of(&tree.home("middle")).is_empty());
    assert_eq!(server.requests(), 1, "a match ran what follows it");

    // The match handled the change.
    let stderr = ok(&tree, &["sync", "-v"]);
    assert_eq!(
        stderr
            .matches("not run: nothing it follows changed")
            .count(),
        2,
        "{stderr}"
    );
}

#[test]
fn a_real_update_runs_what_follows_it_once() {
    let server = serving_tool();
    let tree = a_chain(&server);

    // The follower's own source is not what makes it due.
    tree.repo_file("middle", "two\n");
    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "middle"), "one\n");
    assert_eq!(server.requests(), 1);

    tree.repo_file("first", "two\n");
    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "middle"), "two\n");
    assert_eq!(backups_of(&tree.home("middle")).len(), 1);
    assert_eq!(server.requests(), 2);
    ok(&tree, &["sync"]);
    assert_eq!(server.requests(), 2);
}

#[test]
fn a_follower_catches_up_on_a_change_it_was_skipped_for() {
    let server = serving_tool();
    let tree = a_chain(&server);
    tree.repo_file("first", "two\n");
    tree.repo_file("middle", "two\n");
    ok(&tree, &["sync", "--skip-action", "middle"]);
    assert_eq!(read(&tree, "middle"), "one\n");
    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "middle"), "two\n");
}

/// An edited `~/tool` under `trigger`, whose action has already succeeded.
fn an_edited_download(server: &Server, trigger: &str) -> Tree {
    let tree = leaf(&format!(
        "{}{}",
        one_create_dir("~/first") + "id = \"first\"\n\n",
        fetch("tool", server, "tool", trigger)
    ));
    fs::create_dir(tree.home("first")).expect("a directory");
    fs::write(tree.home("tool"), "mine\n").expect("the user's file");
    write_runs(&tree, &succeeded(&["tool"], Timestamp::now()));
    tree
}

#[test]
fn commands_and_refresh_content_override_each_trigger_as_documented() {
    let server = serving_tool();
    let sync: &[&str] = &["sync"];
    let apply_group: &[&str] = &["apply-group", "--group", "files"];
    let apply_action: &[&str] = &["apply-action", "--id", "tool"];
    // Whether each command checks an occupied destination: without the option, and with it.
    let mut cases = vec![
        (r#""missing""#, sync, false, true),
        (r#""missing""#, apply_group, false, true),
        (r#""missing""#, apply_action, false, true),
    ];
    for trigger in SCHEDULES {
        let always = trigger == r#""always""#;
        cases.push((trigger, sync, always, always));
        cases.push((trigger, apply_group, always, always));
        cases.push((trigger, apply_action, true, true));
    }
    for (trigger, command, plain, refreshing) in cases {
        for (option, checks) in [(None, plain), (Some("--refresh-content"), refreshing)] {
            let args: Vec<&str> = command.iter().copied().chain(option).collect();
            let tree = an_edited_download(&server, trigger);
            let before = server.requests();
            ok(&tree, &args);
            let (content, requests) = if checks { ("tool\n", 1) } else { ("mine\n", 0) };
            assert_eq!(read(&tree, "tool"), content, "{trigger} {args:?}");
            assert_eq!(
                server.requests() - before,
                requests,
                "{trigger} {args:?} made the wrong number of requests"
            );
            assert_eq!(backups_of(&tree.home("tool")).len(), requests);
        }
    }
}

#[test]
fn a_forced_check_records_its_success() {
    let server = serving_tool();
    for trigger in [
        r#""once""#,
        r#"{ every = "24h" }"#,
        r#"{ after = "first" }"#,
    ] {
        let tree = an_edited_download(&server, trigger);
        let apply =
            |extra: &[&str]| ok(&tree, &[&["apply-action", "--id", "tool"], extra].concat());
        let generation = || record(&tree, "tool")["success-generation"].as_integer();

        apply(&[]);
        assert_eq!(generation(), Some(2), "{trigger}: an installation");
        apply(&[]);
        assert_eq!(generation(), Some(3), "{trigger}: a match");
        assert_eq!(changed_in(&tree, "tool"), Some(2), "{trigger}: a match");
        apply(&["--no-overwrite"]);
        assert_eq!(generation(), Some(3), "{trigger}: a skipped comparison");
    }
}

#[test]
fn a_dry_run_fetches_nothing_and_leaves_the_history_alone() {
    let server = serving_tool();
    for trigger in SCHEDULES {
        let tree = an_edited_download(&server, trigger);
        let tree_before = snapshot(&tree.path("home"));
        let history = runs_document(&tree);

        let stderr = ok(&tree, &["sync", "--dry-run", "-v"]);
        let expected = match trigger {
            r#""always""# => "would refresh ",
            r#""bootstrap""# => "not run: not a bootstrap run",
            r#""once""# => "not run: already ran",
            r#"{ every = "24h" }"# => "not run: ran ",
            _ => "fetch-file tool (group files): would run if `first` changes",
        };
        assert!(stderr.contains(expected), "{trigger}\n{stderr}");
        let stderr = ok(&tree, &["apply-action", "--id", "tool", "--dry-run"]);
        assert!(stderr.contains("would refresh "), "{trigger}\n{stderr}");

        assert_eq!(snapshot(&tree.path("home")), tree_before, "{trigger}");
        assert_eq!(runs_document(&tree), history, "{trigger}");
    }
    assert_eq!(server.requests(), 0);
}

#[test]
fn a_dry_run_of_a_due_action_records_no_success() {
    let tree = leaf(&copy("rc", "rc", r#""once""#));
    tree.repo_file("rc", "rc\n");
    let stderr = ok(&tree, &["sync", "--dry-run"]);
    assert!(stderr.contains("would copy "), "{stderr}");
    assert!(!runs_toml(&tree).exists());
    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "rc"), "rc\n");
}

#[test]
fn a_skipped_conflict_is_neither_a_success_nor_a_change() {
    let server = serving_tool();
    let tree = leaf(&fetch("tool", &server, "tool", r#""once""#));
    fs::write(tree.home("tool"), "mine\n").expect("the user's file");

    ok(&tree, &["sync", "--no-overwrite"]);
    assert_eq!(server.requests(), 0, "nothing there could be replaced");
    assert!(!runs_toml(&tree).exists());

    tree.batfiles()
        .args(["sync", "--interactive"])
        .write_stdin("s\n")
        .assert()
        .success();
    assert_eq!(server.requests(), 1);
    assert_eq!(read(&tree, "tool"), "mine\n");
    assert!(!runs_toml(&tree).exists());

    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "tool"), "tool\n", "the action was still due");
    assert!(has_succeeded(&tree, "tool"));
}

#[test]
fn a_skipped_parent_directory_leaves_a_once_action_due() {
    let tree = leaf(&format!(
        "{}id = \"rc\"\ntrigger = \"once\"\n",
        one_copy("rc", "~/dir/rc")
    ));
    tree.repo_file("rc", "rc\n");
    fs::write(tree.home("dir"), "in the way\n").expect("a file where a directory goes");
    ok(&tree, &["sync", "--no-overwrite"]);
    assert!(!runs_toml(&tree).exists());
    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "dir/rc"), "rc\n");
    assert!(has_succeeded(&tree, "rc"));
}

#[test]
fn a_partial_copy_dir_is_a_change_and_stays_due_until_every_child_is_settled() {
    let server = serving_tool();
    let tree = leaf(&format!(
        "{}{}",
        copy_dir(r#""once""#),
        fetch("follower", &server, "tool", r#"{ after = "seeds" }"#)
    ));
    tree.repo_file("seed/edited", "theirs\n");
    tree.repo_file("seed/vacant", "theirs\n");
    fs::create_dir(tree.home("seeds")).expect("the container");
    fs::write(tree.home("seeds/edited"), "mine\n").expect("the user's file");
    write_runs(&tree, &succeeded(&["follower"], Timestamp::now()));

    ok(&tree, &["sync", "--no-overwrite"]);
    assert_eq!(read(&tree, "seeds/vacant"), "theirs\n");
    assert_eq!(read(&tree, "seeds/edited"), "mine\n");
    assert_eq!(changed_in(&tree, "seeds"), Some(2));
    assert!(!has_succeeded(&tree, "seeds"));
    assert_eq!(server.requests(), 1, "the installed child is a change");

    // Nothing installed, and a child still kept: neither a change nor a success.
    ok(&tree, &["sync", "--no-overwrite"]);
    assert_eq!(changed_in(&tree, "seeds"), Some(2));
    assert!(!has_succeeded(&tree, "seeds"));

    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "seeds/edited"), "theirs\n");
    assert!(backups_of(&tree.home("seeds/vacant")).is_empty());
    assert!(has_succeeded(&tree, "seeds"));
    assert_eq!(server.requests(), 2);

    // A child added after the success does not make the action due.
    tree.repo_file("seed/later", "theirs\n");
    ok(&tree, &["sync"]);
    assert!(!tree.home("seeds/later").exists());
}

#[test]
fn a_copy_dir_that_only_creates_or_skips_its_container_says_so() {
    let tree = leaf(&copy_dir(r#""once""#));
    fs::create_dir(tree.path("repo/seed")).expect("an empty source");
    fs::write(tree.home("seeds"), "in the way\n").expect("a file where the container goes");
    ok(&tree, &["sync", "--no-overwrite"]);
    assert!(!runs_toml(&tree).exists(), "the container was skipped");

    ok(&tree, &["sync"]);
    assert!(tree.home("seeds").is_dir());
    assert!(has_succeeded(&tree, "seeds"));
    assert_eq!(changed_in(&tree, "seeds"), Some(1));
}

/// A leaf including, under the `include-remote` fields `inclusion`, a remote that copies its
/// `rc` to `~/rc` once.
fn including(inclusion: &str) -> (BareRepo, Tree) {
    let origin = BareRepo::new();
    origin.publish("rc", "theirs\n", "a source");
    origin.publish(
        "batfiles.toml",
        &copy("rc", "rc", r#""once""#),
        "a manifest",
    );
    let tree = leaf(&format!(
        r#"[remotes.corporate]
type = "git"
url = "{{origin}}"

[[actions]]
type = "include-remote"
remote = "corporate"
{inclusion}"#
    ));
    tree.point_at_origin(&origin);
    (origin, tree)
}

#[test]
fn a_contributed_action_keeps_state_under_its_qualified_address() {
    // Without `allow-commands`, which only a contributed `run` action needs.
    let (_origin, tree) = including("id = \"corp\"\n");
    ok(&tree, &["sync"]);
    assert!(has_succeeded(&tree, "corp.rc"));
    assert_eq!(changed_in(&tree, "corp"), Some(1));

    fs::write(tree.home("rc"), "mine\n").expect("the user's edit");
    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "rc"), "mine\n");
    ok(&tree, &["apply-action", "--id", "corp.rc"]);
    assert_eq!(read(&tree, "rc"), "theirs\n");
}

#[test]
fn a_stateful_action_from_an_unnamed_inclusion_is_refused() {
    let (_origin, tree) = including("");
    let stderr = fails(&tree, &["sync"]);
    assert!(
        stderr.contains("needs an `id` on include-remote action 1 of remote `corporate`"),
        "{stderr}"
    );
    assert!(!tree.home("rc").exists());
}

#[test]
fn load_errors() {
    for (manifest, expected) in [
        (
            format!("{}trigger = \"once\"\n", one_copy("a", "~/a")),
            "a `once` trigger records when the action last succeeded",
        ),
        (
            format!(
                "{}trigger = {{ every = \"1h\" }}\n",
                one_copy_dir("a", "~/a", false)
            ),
            "a `every` trigger records when the action last succeeded",
        ),
        (
            copy("a", "a", r#"{ after = "nothing" }"#),
            "`after` names `nothing`, which no action in this manifest declares",
        ),
        (
            copy("a", "a", r#"{ after = "a" }"#),
            "`after` names `a`, the action itself",
        ),
        (
            copy("a", "a", r#"{ after = "b" }"#) + &copy("b", "b", r#""missing""#),
            "`after` names `b`, which is action 2",
        ),
        (
            copy("a", "a", r#"{ after = "@nowhere" }"#),
            "`after` names `@nowhere`, which this manifest does not declare",
        ),
        (copy("a", "a", r#""daily""#), "`daily` is not a trigger"),
        (
            format!("{}trigger = \"always\"\n", one_create_dir("~/a")),
            "unknown field `trigger`",
        ),
    ] {
        let stderr = rejected(&manifest);
        assert!(stderr.contains(expected), "{manifest}\n{stderr}");
    }
}
