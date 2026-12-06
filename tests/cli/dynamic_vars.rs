//! CLI tests for dynamic variables and their cache. Command marker files distinguish execution
//! from cache reuse.

use std::fs;

use jiff::{SignedDuration, Timestamp};

use crate::support::*;

/// A leaf declaring `profile` by `command`, and one directory its condition
/// decides: `~/work` exists exactly when `profile` read `work`.
fn declaring(declaration: &str) -> Tree {
    let tree = Tree::new();
    tree.write_manifest(&format!(
        r#"[vars]
profile = {declaration}

[[actions]]
type = "create-dir"
dest = "~/work"
when = "profile == 'work'"
"#
    ));
    tree
}

/// A declaration that records its run and prints `work`.
const COUNTED: &str = r#"{ command = "echo ran >> runs; printf work" }"#;

/// The resolution of [`COUNTED`], whose fingerprint its entry records.
const COUNTED_FROM: &str = r#"{ command = "echo ran >> runs; printf work", capture = "stdout" }"#;

/// How many times the leaf's commands ran.
fn runs(tree: &Tree) -> usize {
    fs::read_to_string(tree.path("repo/runs"))
        .map(|text| text.lines().count())
        .unwrap_or_default()
}

fn cache(tree: &Tree) -> std::path::PathBuf {
    tree.path("cache").join("dynamic-vars.toml")
}

fn cache_document(tree: &Tree) -> String {
    fs::read_to_string(cache(tree)).expect("dynamic-vars.toml should exist")
}

/// Put one entry for `profile` in the cache, captured `ago` before now by the resolved
/// declaration `from`.
fn seed(tree: &Tree, from: &str, value: &str, ago: SignedDuration) {
    let captured = Timestamp::now() - ago;
    fs::write(
        cache(tree),
        format!(
            "[[profile]]\nvalue = \"{value}\"\ncaptured-at = \"{captured}\"\nfrom = {}\n",
            fingerprint(from)
        ),
    )
    .expect("a cache document");
}

fn two_days() -> SignedDuration {
    SignedDuration::from_hours(48)
}

fn sync(tree: &Tree, args: &[&str]) -> String {
    let assertion = tree.batfiles().arg("sync").args(args).assert().success();
    stderr_of(&assertion)
}

#[test]
fn a_condition_is_decided_by_what_the_command_printed() {
    let tree = declaring(COUNTED);
    let stderr = sync(&tree, &["-vv"]);
    assert!(tree.home("work").is_dir(), "{stderr}");
    assert!(
        stderr.contains(r#"profile = "work" (batfiles.toml, command)"#),
        "{stderr}"
    );
    let document = cache_document(&tree);
    assert!(document.contains("[profile]"), "{document}");
    assert!(document.contains("value = \"work\""), "{document}");
    assert!(document.contains("captured-at = \""), "{document}");
}

#[test]
fn a_fresh_value_is_reused_and_a_stale_one_is_captured_again() {
    let tree = declaring(COUNTED);
    sync(&tree, &[]);
    let stderr = sync(&tree, &["-vv"]);
    assert_eq!(runs(&tree), 1, "a fresh value ran again");
    assert!(stderr.contains("(batfiles.toml, cached"), "{stderr}");

    seed(&tree, COUNTED_FROM, "old", two_days());
    sync(&tree, &[]);
    assert_eq!(runs(&tree), 2, "a stale value was not captured again");
    assert!(cache_document(&tree).contains("value = \"work\""));
}

#[test]
fn a_cache_duration_decides_what_is_fresh() {
    let tree = declaring(r#"{ command = "echo ran >> runs; printf work", cache = "0s" }"#);
    sync(&tree, &[]);
    sync(&tree, &[]);
    assert_eq!(runs(&tree), 2, "a zero duration is never fresh");
}

#[test]
fn refresh_vars_runs_a_command_whose_value_is_fresh() {
    let tree = declaring(COUNTED);
    sync(&tree, &[]);
    sync(&tree, &["--refresh-vars"]);
    assert_eq!(runs(&tree), 2);

    let assertion = tree
        .batfiles()
        .args(["apply-action", "--id", "missing", "--refresh-vars"])
        .assert()
        .failure()
        .code(1);
    assert_eq!(runs(&tree), 3, "{}", stderr_of(&assertion));
}

#[test]
fn a_failed_refresh_keeps_the_cached_value_and_says_so() {
    let tree = declaring(r#"{ command = "exit 3" }"#);
    seed(
        &tree,
        r#"{ command = "exit 3", capture = "stdout" }"#,
        "work",
        two_days(),
    );
    let stderr = sync(&tree, &["-vv"]);
    assert!(tree.home("work").is_dir(), "{stderr}");
    assert!(
        stderr.contains(
            "warning: dynamic variable `profile` could not be refreshed: exited with status 3; \
             using the value cached 2d ago"
        ),
        "{stderr}"
    );
    assert!(
        stderr.contains(r#"profile = "work" (batfiles.toml, command failed, cached 2d ago)"#),
        "{stderr}"
    );
}

#[test]
fn a_failure_with_nothing_cached_has_no_value() {
    let tree = Tree::new();
    tree.write_manifest(
        r#"[vars]
profile = { command = "exit 3" }

[[actions]]
type = "create-dir"
dest = "~/when"
when = "profile == ''"

[[actions]]
type = "create-dir"
dest = "~/unless"
unless = "profile == 'work'"

[[actions]]
type = "create-dir"
dest = "~/optional"
when = "vars.profile == ''"
"#,
    );
    let stderr = sync(&tree, &["-vv"]);
    assert!(!stderr.contains("could not be refreshed"), "{stderr}");
    assert!(
        stderr.contains("profile = no value (batfiles.toml, command exited with status 3)"),
        "{stderr}"
    );
    assert!(!tree.home("when").exists(), "`when` opened:\n{stderr}");
    assert!(!tree.home("unless").exists(), "`unless` opened:\n{stderr}");
    assert!(
        stderr.contains(
            "unless \"profile == 'work'\" cannot be evaluated, so it is not installed: \
             `profile` has no value (command exited with status 3); write `vars.profile` to \
             read it as empty"
        ),
        "{stderr}"
    );
    assert!(tree.home("optional").is_dir(), "{stderr}");
    assert!(!cache(&tree).exists(), "a failure was cached");
}

#[test]
fn a_status_capture_is_true_or_false() {
    let tree = Tree::new();
    tree.write_manifest(
        r#"[vars]
yes = { command = ["sh", "-c", "exit 0"], capture = "status" }
no = { command = ["sh", "-c", "exit 1"], capture = "status" }

[[actions]]
type = "create-dir"
dest = "~/decided"
when = "yes && !no"
"#,
    );
    let stderr = sync(&tree, &[]);
    assert!(tree.home("decided").is_dir(), "{stderr}");
    let document = cache_document(&tree);
    assert!(document.contains("value = \"true\""), "{document}");
    assert!(document.contains("value = \"false\""), "{document}");
}

#[test]
fn a_status_command_that_cannot_start_is_false_for_this_run_only() {
    let tree = Tree::new();
    tree.write_manifest(
        r#"[vars]
has_tool = { command = ["batfiles-no-such-program"], capture = "status" }

[[actions]]
type = "create-dir"
dest = "~/without"
unless = "has_tool"
"#,
    );
    let stderr = sync(&tree, &["-vv"]);
    assert!(tree.home("without").is_dir(), "{stderr}");
    assert!(
        stderr.contains("dynamic variable `has_tool` could not be started"),
        "{stderr}"
    );
    assert!(stderr.contains("assuming `false` for this run"), "{stderr}");
    assert!(
        stderr.contains(r#"has_tool = "false" (batfiles.toml, command could not start)"#),
        "{stderr}"
    );
    assert!(!cache(&tree).exists(), "an assumed value was cached");
}

#[test]
fn a_command_past_its_timeout_is_killed_and_fails() {
    let tree = declaring(r#"{ command = ["sleep", "10"], command-timeout = "200ms" }"#);
    let started = std::time::Instant::now();
    let stderr = sync(&tree, &[]);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert!(stderr.contains("timed out after 200ms"), "{stderr}");
    assert!(!tree.home("work").exists());
}

#[test]
fn a_command_runs_in_the_repository_that_declared_it() {
    let tree = declaring(r#"{ command = "cat profile.txt" }"#);
    tree.repo_file("profile.txt", "work\n");
    let stderr = sync(&tree, &[]);
    assert!(tree.home("work").is_dir(), "{stderr}");
}

#[test]
fn quiet_disconnects_a_commands_standard_error() {
    let tree = declaring(r#"{ command = "echo from-the-command >&2; printf work", cache = "0s" }"#);
    assert!(sync(&tree, &[]).contains("from-the-command"));
    assert!(!sync(&tree, &["--quiet"]).contains("from-the-command"));
}

#[test]
fn a_dry_run_runs_commands_and_writes_the_cache() {
    let tree = declaring(COUNTED);
    let stderr = sync(&tree, &["--dry-run"]);
    assert!(stderr.contains("would create"), "{stderr}");
    assert!(!tree.home("work").exists());
    assert_eq!(runs(&tree), 1);
    assert!(cache_document(&tree).contains("value = \"work\""));
}

#[test]
fn a_run_with_nothing_dynamic_leaves_the_cache_alone() {
    let tree = declaring("\"work\"");
    sync(&tree, &[]);
    assert!(tree.home("work").is_dir());
    assert!(!cache(&tree).exists());
    assert_eq!(tree.cache_entries(), ["run.lock"]);
}

#[test]
fn a_malformed_cache_fails_the_run_and_is_left_alone() {
    let tree = declaring(COUNTED);
    fs::write(cache(&tree), "[profile]\nvalue = 3\n").expect("a cache document");
    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    let stderr = stderr_of(&assertion);
    assert!(stderr.contains(&display(&cache(&tree))), "{stderr}");
    assert_eq!(runs(&tree), 0);
    assert_eq!(cache_document(&tree), "[profile]\nvalue = 3\n");
}

#[test]
fn the_cache_is_readable_only_by_its_owner_even_replacing_a_readable_one() {
    use std::os::unix::fs::PermissionsExt as _;

    let tree =
        declaring(r#"{ command = ["printf", "%s", "${env.BATFILES_TEST_TOKEN}"], cache = "0s" }"#);
    let mode = || {
        fs::metadata(cache(&tree))
            .expect("the cache")
            .permissions()
            .mode()
            & 0o777
    };
    let sync_with_token = || {
        tree.batfiles()
            .arg("sync")
            .env("BATFILES_TEST_TOKEN", "sekrit")
            .assert()
            .success();
    };
    sync_with_token();
    assert!(cache_document(&tree).contains("sekrit"));
    assert_eq!(mode(), 0o600);

    fs::set_permissions(cache(&tree), fs::Permissions::from_mode(0o644)).expect("made readable");
    sync_with_token();
    assert_eq!(mode(), 0o600);
}

#[test]
fn two_entries_for_one_resolution_are_a_malformed_cache() {
    let tree = declaring(COUNTED);
    let captured = Timestamp::now() - SignedDuration::from_hours(1);
    let entry = |value: &str| {
        format!(
            "[[profile]]\nvalue = \"{value}\"\ncaptured-at = \"{captured}\"\nfrom = {}\n",
            fingerprint(COUNTED_FROM)
        )
    };
    let document = format!("{}\n{}", entry("old"), entry("work"));
    fs::write(cache(&tree), &document).expect("a cache document");
    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    let stderr = stderr_of(&assertion);
    assert!(
        stderr.contains("`profile` holds two entries with the same `from`"),
        "{stderr}"
    );
    assert_eq!(runs(&tree), 0);
    assert_eq!(cache_document(&tree), document);
}

#[test]
fn the_cache_follows_the_selected_cache_root() {
    let tree = declaring(COUNTED);
    let elsewhere = tree.path("elsewhere");
    tree.batfiles()
        .arg("sync")
        .arg("--cache-dir")
        .arg(&elsewhere)
        .assert()
        .success();
    assert!(elsewhere.join("dynamic-vars.toml").is_file());
    assert!(!cache(&tree).exists());
}

// Provenance

/// Put `profile`'s entry in the cache, captured an hour ago by the command declaration `from`.
fn seed_from(tree: &Tree, value: &str, from: &str) {
    seed(tree, from, value, SignedDuration::from_hours(1));
}

#[test]
fn a_capture_records_a_fingerprint_of_the_declaration_that_made_it() {
    let tree = declaring(COUNTED);
    sync(&tree, &[]);
    let document = cache_document(&tree);
    assert!(
        document.contains(&format!("from = {}", fingerprint(COUNTED_FROM))),
        "{document}"
    );
    assert!(!document.contains("echo ran"), "{document}");
}

#[test]
fn a_value_another_command_or_capture_produced_is_captured_again() {
    for from in [
        r#"{ command = "printf lab", capture = "stdout" }"#,
        r#"{ command = ["sh", "-c", "echo ran >> runs; printf work"], capture = "stdout" }"#,
        r#"{ command = "echo ran >> runs; printf work", capture = "status" }"#,
    ] {
        let tree = declaring(COUNTED);
        seed_from(&tree, "lab", from);
        let stderr = sync(&tree, &["-vv"]);
        assert_eq!(runs(&tree), 1, "{from}: {stderr}");
        assert!(tree.home("work").is_dir(), "{from}: {stderr}");
    }
}

#[test]
fn a_failed_capture_never_falls_back_on_another_commands_value() {
    let tree = declaring(r#"{ command = "exit 3" }"#);
    seed_from(
        &tree,
        "work",
        r#"{ command = "printf work", capture = "stdout" }"#,
    );
    let stderr = sync(&tree, &["-vv"]);
    assert!(!tree.home("work").exists(), "{stderr}");
    assert!(
        stderr.contains("profile = no value (batfiles.toml, command exited with status 3)"),
        "{stderr}"
    );
}

#[test]
fn a_from_that_is_not_a_fingerprint_is_a_malformed_cache_and_is_left_alone() {
    let captured = Timestamp::now() - SignedDuration::from_hours(1);
    let digest = fingerprint(COUNTED_FROM).to_uppercase();
    for from in [COUNTED_FROM, "\"0123abcd\"", digest.as_str()] {
        let tree = declaring(COUNTED);
        let document =
            format!("[[profile]]\nvalue = \"lab\"\ncaptured-at = \"{captured}\"\nfrom = {from}\n");
        fs::write(cache(&tree), &document).expect("a cache document");
        let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
        let stderr = stderr_of(&assertion);
        assert!(stderr.contains("dynamic-vars.toml"), "{from}: {stderr}");
        assert_eq!(runs(&tree), 0, "{from}");
        assert_eq!(cache_document(&tree), document, "{from}");
    }
}

#[test]
fn an_entry_recording_no_declaration_or_in_the_old_format_is_a_malformed_cache() {
    let captured = Timestamp::now() - SignedDuration::from_hours(1);
    for document in [
        format!("[[profile]]\nvalue = \"work\"\ncaptured-at = \"{captured}\"\n"),
        format!(
            "[profile]\nvalue = \"work\"\ncaptured-at = \"{captured}\"\nfrom = {}\n",
            fingerprint(COUNTED_FROM)
        ),
    ] {
        let tree = declaring(COUNTED);
        fs::write(cache(&tree), &document).expect("a cache document");
        let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
        let stderr = stderr_of(&assertion);
        assert!(stderr.contains("dynamic-vars.toml"), "{document}: {stderr}");
        assert_eq!(runs(&tree), 0, "{document}");
        assert_eq!(cache_document(&tree), document);
    }
}

#[test]
fn no_refresh_reports_a_value_another_declaration_produced() {
    let tree = declaring(COUNTED);
    seed_from(
        &tree,
        "lab",
        r#"{ command = "printf lab", capture = "stdout" }"#,
    );
    assert_eq!(
        list(&tree, &["--no-refresh"]),
        "profile = no value (batfiles.toml, cached for a different declaration)\n"
    );
    assert_eq!(runs(&tree), 0);
}

// `vars list`

fn list(tree: &Tree, args: &[&str]) -> String {
    let assertion = tree
        .batfiles()
        .args(["vars", "list"])
        .args(args)
        .assert()
        .success();
    stdout_of(&assertion)
}

#[test]
fn a_listing_shows_how_each_dynamic_value_arrived() {
    let tree = declaring(COUNTED);
    assert_eq!(
        list(&tree, &[]),
        "profile = \"work\" (batfiles.toml, command)\n"
    );
    assert_eq!(
        list(&tree, &[]),
        "profile = \"work\" (batfiles.toml, cached just now)\n"
    );
    assert_eq!(runs(&tree), 1);
}

#[test]
fn a_declaration_a_machine_local_value_overrides_never_runs() {
    let tree = declaring(COUNTED);
    tree.write_machine_vars("profile = \"lab\"\n");
    assert_eq!(
        list(&tree, &[]),
        "profile = \"lab\" (vars.toml; over batfiles.toml)\n"
    );
    let stderr = sync(&tree, &["--refresh-vars"]);
    assert!(!tree.home("work").exists(), "{stderr}");
    assert_eq!(runs(&tree), 0);
    assert!(!cache(&tree).exists());
}

#[test]
fn a_declaration_a_command_line_or_environment_value_overrides_never_runs() {
    let tree = declaring(COUNTED);
    let stderr = sync(&tree, &["--refresh-vars", "--var", "profile=work"]);
    assert!(tree.home("work").is_dir(), "{stderr}");
    let assertion = tree
        .batfiles()
        .args(["sync", "--refresh-vars"])
        .env("BATFILES_VAR_profile", "work")
        .assert()
        .success();
    assert_eq!(runs(&tree), 0, "{}", stderr_of(&assertion));
    assert!(!cache(&tree).exists());
}

#[test]
fn a_declaration_an_action_field_reads_first_is_captured_before_any_action_reports() {
    let tree = Tree::new();
    tree.write_manifest(
        r#"[vars]
profile = { command = "echo capturing >&2; printf work" }

[[actions]]
type = "create-dir"
dest = "~/first"

[[actions]]
type = "create-dir"
dest = "~/${profile}"
"#,
    );
    let stderr = sync(&tree, &[]);
    assert!(tree.home("work").is_dir(), "{stderr}");
    let captured = stderr.find("capturing").expect("the command ran");
    let first = stderr.find("first").expect("the first action reported");
    assert!(captured < first, "{stderr}");
}

#[test]
fn a_failed_command_nothing_reads_warns_of_nothing_and_lists_why() {
    let tree = Tree::new();
    tree.write_manifest(
        r#"[vars]
unused = { command = "exit 3" }

[[actions]]
type = "create-dir"
dest = "~/made"
"#,
    );
    let stderr = sync(&tree, &[]);
    assert!(tree.home("made").is_dir(), "{stderr}");
    assert!(!stderr.contains("warning"), "{stderr}");
    assert!(!stderr.contains("unused"), "{stderr}");
    assert_eq!(
        list(&tree, &[]),
        "unused = no value (batfiles.toml, command exited with status 3)\n"
    );
}

/// A leaf declaring the counted `profile` beside `a` and `b`, which read each other unless
/// `fixed`, and one action.
fn counted_beside_a_cycle(tree: &Tree, fixed: bool) {
    let b = if fixed { "fine" } else { "${a}" };
    tree.write_manifest(&format!(
        r#"[vars]
profile = {COUNTED}
a = "${{b}}"
b = "{b}"

[[actions]]
type = "create-dir"
dest = "~/made"
"#
    ));
}

#[test]
fn a_cycle_fails_before_anything_in_its_scope_is_captured() {
    let failing: [&[&str]; 3] = [
        &["sync"],
        &["vars", "list"],
        &["vars", "eval", "${profile}"],
    ];
    for args in failing {
        let tree = Tree::new();
        counted_beside_a_cycle(&tree, false);
        let assertion = tree.batfiles().args(args).assert().failure().code(1);
        let stderr = stderr_of(&assertion);
        assert!(stderr.contains("cycle: a -> b -> a;"), "{args:?}: {stderr}");
        assert!(!tree.home("made").exists(), "{args:?}: {stderr}");
        assert_eq!(runs(&tree), 0, "{args:?}: {stderr}");
        assert!(!cache(&tree).exists(), "{args:?}: {stderr}");

        counted_beside_a_cycle(&tree, true);
        let stderr = sync(&tree, &[]);
        assert!(tree.home("made").is_dir(), "{args:?}: {stderr}");
        assert_eq!(runs(&tree), 1, "{args:?}: {stderr}");
        assert!(
            cache_document(&tree).contains("value = \"work\""),
            "{args:?}"
        );
    }
}

#[test]
fn a_malformed_cache_fails_only_a_command_with_a_winning_dynamic_declaration() {
    let malformed = |tree: &Tree| {
        fs::create_dir_all(tree.path("cache")).expect("the cache root");
        fs::write(cache(tree), "[profile]\nvalue = 3\n").expect("a cache");
    };
    let tree = declaring(COUNTED);
    malformed(&tree);
    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    let stderr = stderr_of(&assertion);
    assert!(stderr.contains("dynamic-vars.toml"), "{stderr}");
    assert_eq!(runs(&tree), 0);

    // Overridden, the only dynamic declaration does not read the cache.
    let stderr = sync(&tree, &["--var", "profile=work"]);
    assert!(tree.home("work").is_dir(), "{stderr}");
    assert_eq!(runs(&tree), 0);

    let tree = Tree::new();
    tree.write_manifest("[vars]\nprofile = \"work\"\n");
    malformed(&tree);
    sync(&tree, &[]);
    assert_eq!(cache_document(&tree), "[profile]\nvalue = 3\n");
}

#[test]
fn no_refresh_runs_nothing_and_reports_what_the_cache_holds() {
    let tree = declaring(COUNTED);
    assert_eq!(
        list(&tree, &["--no-refresh"]),
        "profile = no value (batfiles.toml, not cached)\n"
    );
    assert!(!cache(&tree).exists());

    seed(&tree, COUNTED_FROM, "old", two_days());
    let before = cache_document(&tree);
    assert_eq!(
        list(&tree, &["--no-refresh"]),
        "profile = \"old\" (batfiles.toml, stale, cached 2d ago)\n"
    );
    assert_eq!(runs(&tree), 0);
    assert_eq!(cache_document(&tree), before);
}

// Remotes

/// A remote whose manifest declares `team` by command, deciding one directory.
fn remote() -> BareRepo {
    let origin = BareRepo::new();
    origin.publish(
        "batfiles.toml",
        r#"[vars]
team = { command = "echo ran >> ../../runs; printf platform" }

[[actions]]
type = "create-dir"
id = "team-tools"
dest = "~/team"
when = "team == 'platform'"
"#,
        "a remote declaring a dynamic variable",
    );
    origin
}

/// A leaf including that remote twice, with `fields` on its `[remotes]` entry.
fn including(fields: &str) -> (BareRepo, Tree) {
    let origin = remote();
    let tree = Tree::new();
    tree.write_manifest(&format!(
        r#"[remotes.corporate]
type = "git"
url = "{{origin}}"
{fields}
[[actions]]
type = "include-remote"
id = "first"
remote = "corporate"

[[actions]]
type = "include-remote"
id = "second"
remote = "corporate"
"#
    ));
    tree.point_at_origin(&origin);
    (origin, tree)
}

#[test]
fn a_remote_runs_no_command_unless_the_leaf_allows_it() {
    let (_origin, tree) = including("");
    let stderr = sync(&tree, &["-v"]);
    assert_eq!(runs(&tree), 0);
    assert!(!tree.home("team").exists(), "{stderr}");
    assert!(
        stderr.contains(
            "remote `corporate` is not allowed to run dynamic-variable commands, so it does \
             not declare `team`"
        ),
        "{stderr}"
    );
    assert!(!cache(&tree).exists());
}

#[test]
fn an_allowed_remote_runs_its_command_once_for_every_inclusion() {
    let (_origin, tree) = including("allow-dynamic-vars = true\n");
    let stderr = sync(&tree, &["-vv"]);
    assert!(tree.home("team").is_dir(), "{stderr}");
    assert_eq!(runs(&tree), 1, "{stderr}");
    assert!(
        stderr.contains(r#"team = "platform" (batfiles.toml of include-remote `second`, command)"#),
        "{stderr}"
    );
    let document = cache_document(&tree);
    assert!(
        document.contains("[\"remote:corporate.team\"]"),
        "{document}"
    );
}

#[test]
fn a_remote_its_condition_excludes_runs_nothing() {
    let (_origin, tree) = including("allow-dynamic-vars = true\nwhen = \"false\"\n");
    sync(&tree, &[]);
    assert_eq!(runs(&tree), 0);
    assert!(!cache(&tree).exists());
}

#[test]
fn what_an_inclusion_captured_is_kept_when_a_later_one_fails() {
    let good = remote();
    let broken = BareRepo::new();
    broken.publish("batfiles.toml", "[[actions]]\n", "an invalid manifest");
    let tree = Tree::new();
    tree.write_manifest(
        r#"[remotes.corporate]
type = "git"
url = "{corporate}"
allow-dynamic-vars = true

[remotes.broken]
type = "git"
url = "{broken}"

[[actions]]
type = "include-remote"
remote = "corporate"

[[actions]]
type = "include-remote"
remote = "broken"
"#,
    );
    tree.point_remote_at("corporate", &good);
    tree.point_remote_at("broken", &broken);

    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    assert_eq!(runs(&tree), 1, "{}", stderr_of(&assertion));
    let document = cache_document(&tree);
    assert!(
        document.contains("[\"remote:corporate.team\"]"),
        "{document}"
    );
}

/// A leaf declaring the counted `profile` and `leaf_vars`, with one action, then an inclusion of
/// a remote that declares the counted `team` beside `remote_vars`.
fn including_with(leaf_vars: &str, remote_vars: &str) -> (BareRepo, Tree) {
    let origin = BareRepo::new();
    origin.publish(
        "batfiles.toml",
        &format!(
            r#"[vars]
team = {{ command = "echo remote >> ../../runs; printf platform" }}
{remote_vars}

[[actions]]
type = "create-dir"
dest = "~/team"
"#
        ),
        "a remote whose variables read each other",
    );
    let tree = Tree::new();
    tree.write_manifest(&format!(
        r#"[remotes.corporate]
type = "git"
url = "{{origin}}"
allow-dynamic-vars = true

[vars]
profile = {COUNTED}
{leaf_vars}

[[actions]]
type = "create-dir"
dest = "~/first"

[[actions]]
type = "include-remote"
remote = "corporate"
"#
    ));
    tree.point_at_origin(&origin);
    (origin, tree)
}

#[test]
fn a_remote_declaration_reading_a_leaf_value_that_reads_it_has_the_leafs_failure() {
    let (_origin, tree) = including_with("b = \"${a}\"", "a = \"${b}\"");
    let stderr = sync(&tree, &["-vv"]);
    assert!(tree.home("first").is_dir(), "{stderr}");
    assert!(tree.home("team").is_dir(), "{stderr}");
    assert!(
        stderr.contains(
            "a    = no value (batfiles.toml of include-remote action 2 of remote \
             `corporate`, template \"${b}\", reads `b`: `a` is not declared)"
        ),
        "{stderr}"
    );
    let runs = fs::read_to_string(tree.path("repo/runs")).unwrap_or_default();
    assert_eq!(runs, "ran\nremote\n", "{stderr}");
}

#[test]
fn a_remote_declaration_whose_field_reads_a_leaf_value_that_reads_it_has_no_value() {
    let (_origin, tree) = including_with(
        "b = \"${a}\"",
        "a = { command = [\"printf\", \"%s\", \"${b}\"] }",
    );
    let stderr = sync(&tree, &["-vv"]);
    assert!(tree.home("team").is_dir(), "{stderr}");
    assert!(
        stderr.contains(
            "a    = no value (batfiles.toml of include-remote action 2 of remote \
             `corporate`, command reads `b`: `a` is not declared)"
        ),
        "{stderr}"
    );
}

#[test]
fn a_cycle_in_an_inclusion_fails_before_its_commands_run_and_keeps_the_leaf_capture() {
    for remote_vars in [
        "a = \"${b}\"\nb = \"${a}\"",
        "a = { command = [\"printf\", \"%s\", \"${b}\"] }\nb = \"${a}\"",
    ] {
        let (_origin, tree) = including_with("", remote_vars);
        let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
        let stderr = stderr_of(&assertion);
        assert!(
            stderr.contains(
                "include-remote action 2 of remote `corporate`: variables refer to each other \
                 in a cycle: a -> b -> a;"
            ),
            "{remote_vars}: {stderr}"
        );
        assert!(!tree.home("first").exists(), "{stderr}");
        let runs = fs::read_to_string(tree.path("repo/runs")).unwrap_or_default();
        assert_eq!(runs, "ran\n", "{remote_vars}: {stderr}");
        let document = cache_document(&tree);
        assert!(document.contains("[[profile]]"), "{document}");
        assert!(!document.contains("remote:corporate.team"), "{document}");
    }
}

#[test]
fn a_remote_declaration_the_leaf_overrides_never_runs() {
    let (_origin, tree) = including("allow-dynamic-vars = true\n");
    let manifest = fs::read_to_string(tree.path("repo/batfiles.toml")).expect("the manifest");
    tree.write_manifest(&format!("[vars]\nteam = \"platform\"\n\n{manifest}"));
    let stderr = sync(&tree, &["--refresh-vars"]);
    assert!(tree.home("team").is_dir(), "{stderr}");
    assert_eq!(runs(&tree), 0, "{stderr}");
    assert!(!cache(&tree).exists());
}

/// `vars list` builds only the leaf's scope, so a remote's failed capture shows only in its
/// inclusion's block, once the remote is materialized.
#[test]
fn a_remote_value_left_missing_says_why_in_its_inclusion_block() {
    let origin = BareRepo::new();
    origin.publish(
        "batfiles.toml",
        r#"[vars]
team = { command = "exit 3" }

[[actions]]
type = "create-dir"
dest = "~/team"
"#,
        "a remote whose capture fails",
    );
    let tree = Tree::new();
    tree.write_manifest(
        r#"[remotes.corporate]
type = "git"
url = "{origin}"
allow-dynamic-vars = true

[[actions]]
type = "include-remote"
remote = "corporate"
"#,
    );
    tree.point_at_origin(&origin);

    let stdout = list(&tree, &[]);
    assert!(!stdout.contains("team"), "{stdout}");

    let stderr = sync(&tree, &[]);
    assert!(!stderr.contains("warning"), "{stderr}");
    let stderr = sync(&tree, &["--dry-run", "-vv"]);
    let block = stderr
        .split_once("include-remote action 1 of remote `corporate` variables:\n")
        .map(|(_, block)| block)
        .unwrap_or_else(|| panic!("an inclusion block:\n{stderr}"));
    let line = block.lines().next().unwrap_or_default();
    assert!(
        line.trim_start().starts_with("team = no value (")
            && line.ends_with("command exited with status 3)"),
        "{stderr}"
    );
}

#[test]
fn a_malformed_cache_fails_an_opened_inclusion_with_a_winning_dynamic_declaration() {
    let (_origin, tree) = including("allow-dynamic-vars = true\n");
    fs::create_dir_all(tree.path("cache")).expect("the cache root");
    fs::write(cache(&tree), "[profile]\nvalue = 3\n").expect("a cache");
    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    let stderr = stderr_of(&assertion);
    assert!(stderr.contains("dynamic-vars.toml"), "{stderr}");
    assert_eq!(runs(&tree), 0, "{stderr}");
    assert!(!tree.home("team").exists(), "{stderr}");
}

#[test]
fn a_relative_program_runs_under_a_relative_repository_path() {
    use std::os::unix::fs::PermissionsExt as _;

    let tree = declaring(r#"{ command = ["./probe"] }"#);
    tree.repo_file("probe", "#!/bin/sh\nprintf work\n");
    fs::set_permissions(tree.path("repo/probe"), fs::Permissions::from_mode(0o755))
        .expect("an executable probe");
    let relative = |args: &[&str]| {
        tree.batfiles()
            .current_dir(tree.root())
            .args(["--batfiles-dir", "repo"])
            .args(args)
            .assert()
            .success()
    };

    relative(&["vars", "list"]);
    relative(&["sync", "--refresh-vars"]);
    assert!(
        tree.home("work").is_dir(),
        "the command's value was not read"
    );
}
