//! CLI tests for `vars refresh`, which marks entries of the dynamic-variable cache stale, and for
//! how the next evaluation of a marked declaration treats it. Command marker files record which
//! declarations ran.

use std::fs;

use jiff::{SignedDuration, Timestamp};

use crate::support::*;

fn cache(tree: &Tree) -> std::path::PathBuf {
    tree.path("cache").join("dynamic-vars.toml")
}

fn cache_document(tree: &Tree) -> String {
    fs::read_to_string(cache(tree)).expect("dynamic-vars.toml should exist")
}

/// The resolution of [`declaring`]'s `email`.
const EMAIL: &str =
    r#"{ command = "echo ran >> runs; test -f ok || exit 3; printf new", capture = "stdout" }"#;

/// One entry under `key`, captured `ago` by the resolution `from`.
fn entry_from(key: &str, value: &str, ago: SignedDuration, from: &str) -> String {
    let captured = Timestamp::now() - ago;
    format!(
        "[[{key}]]\nvalue = \"{value}\"\ncaptured-at = \"{captured}\"\nfrom = {}\n",
        fingerprint(from)
    )
}

/// One entry under `key`, captured `ago` by [`declaring`]'s `email`.
fn entry(key: &str, value: &str, ago: SignedDuration) -> String {
    entry_from(key, value, ago, EMAIL)
}

/// Two leaf entries under `email`, one under `shell`, and the remote entry `corporate.team`,
/// with no repository at all.
fn seeded() -> Tree {
    let tree = Tree::roots();
    let hour = SignedDuration::from_hours(1);
    fs::write(
        cache(&tree),
        [
            entry("email", "me@example.com", hour),
            entry_from(
                "email",
                "me@work.com",
                hour,
                r#"{ command = "printf me@work.com", capture = "stdout" }"#,
            ),
            entry("shell", "zsh", hour),
            entry_from(
                "\"remote:corporate.team\"",
                "platform",
                hour,
                r#"{ command = "printf platform", capture = "stdout" }"#,
            ),
        ]
        .join("\n"),
    )
    .expect("a cache document");
    tree
}

/// Whether the entry under `header` is marked, as the document spells it.
fn marked(document: &str, header: &str) -> bool {
    let start = document
        .find(&format!("{header}\n"))
        .unwrap_or_else(|| panic!("no {header} in:\n{document}"));
    let rest = &document[start + header.len()..];
    let end = rest.find("\n[").unwrap_or(rest.len());
    rest[..end].contains("\nstale = true\n")
}

fn refresh(tree: &Tree, args: &[&str]) -> String {
    let assertion = tree
        .batfiles()
        .args(["vars", "refresh"])
        .args(args)
        .assert()
        .success()
        .stdout("");
    stderr_of(&assertion)
}

fn refused(tree: &Tree, args: &[&str]) -> String {
    let assertion = tree
        .batfiles()
        .args(["vars", "refresh"])
        .args(args)
        .assert()
        .failure()
        .code(1)
        .stdout("");
    stderr_of(&assertion)
}

#[test]
fn named_keys_mark_only_their_entries_and_a_miss_is_reported_not_refused() {
    let tree = seeded();
    assert!(!tree.path("repo").exists());
    let stderr = refresh(&tree, &["corporate.team", "email", "nope", "email"]);
    assert_eq!(
        stderr,
        "marked `email` stale\nnothing cached for `nope`\nmarked `corporate.team` stale\n"
    );
    let document = cache_document(&tree);
    assert!(marked(&document, "[[email]]"), "{document}");
    assert!(!marked(&document, "[[shell]]"), "{document}");
    assert!(
        marked(&document, "[[\"remote:corporate.team\"]]"),
        "{document}"
    );
    assert_eq!(document.matches("stale = true").count(), 3, "{document}");
    assert!(
        document.contains("value = \"me@example.com\""),
        "{document}"
    );
    assert!(
        document.contains(&format!(
            "stale = true\nfrom = {}\n",
            fingerprint(r#"{ command = "printf platform", capture = "stdout" }"#)
        )),
        "the record was not kept:\n{document}"
    );
}

#[test]
fn no_keys_mark_every_entry_and_count_keys() {
    let tree = seeded();
    assert_eq!(refresh(&tree, &[]), "marked 3 dynamic variables stale\n");
    let document = cache_document(&tree);
    assert_eq!(document.matches("stale = true").count(), 4, "{document}");

    // Already-marked entries still count.
    assert_eq!(refresh(&tree, &[]), "marked 3 dynamic variables stale\n");
    assert_eq!(refresh(&tree, &["email"]), "marked `email` stale\n");
}

#[test]
fn one_entry_is_counted_in_the_singular() {
    let tree = Tree::roots();
    fs::write(cache(&tree), entry("email", "x", SignedDuration::ZERO)).expect("a cache");
    assert_eq!(refresh(&tree, &[]), "marked 1 dynamic variable stale\n");
}

#[test]
fn a_key_holding_no_entries_is_neither_counted_nor_marked() {
    let tree = Tree::roots();
    fs::write(cache(&tree), "tag = []\n").expect("a cache");
    assert_eq!(refresh(&tree, &[]), "nothing to refresh\n");
    assert_eq!(refresh(&tree, &["tag"]), "nothing cached for `tag`\n");
    assert_eq!(cache_document(&tree), "tag = []\n");
}

#[test]
fn quiet_leaves_out_every_report() {
    let tree = seeded();
    assert_eq!(refresh(&tree, &["--quiet"]), "");
    assert_eq!(refresh(&tree, &["--quiet", "email", "nope"]), "");
    assert_eq!(cache_document(&tree).matches("stale = true").count(), 4);
}

#[test]
fn a_malformed_key_is_a_usage_error_before_any_root_is_resolved() {
    let assertion = batfiles()
        .args(["vars", "refresh", "remote:core.team"])
        .assert()
        .failure()
        .code(2);
    let stderr = stderr_of(&assertion);
    assert!(
        stderr.contains("`remote:core` is not a valid ID"),
        "{stderr}"
    );
}

#[test]
fn a_missing_cache_is_empty_and_stays_missing() {
    let tree = Tree::roots();
    assert_eq!(refresh(&tree, &[]), "nothing to refresh\n");
    assert_eq!(refresh(&tree, &["email"]), "nothing cached for `email`\n");
    assert_eq!(tree.cache_entries(), ["run.lock"]);
}

#[test]
fn a_malformed_cache_fails_and_is_left_alone() {
    let tree = Tree::roots();
    fs::write(cache(&tree), "[email]\nvalue = 3\n").expect("a cache");
    let stderr = refused(&tree, &[]);
    assert!(stderr.contains("dynamic-vars.toml"), "{stderr}");
    assert!(!stderr.contains("marked"), "{stderr}");
    assert_eq!(cache_document(&tree), "[email]\nvalue = 3\n");
}

#[test]
fn a_key_no_declaration_could_own_fails_and_is_left_alone() {
    let tree = Tree::roots();
    let document = entry("\"typo.name\"", "x", SignedDuration::from_hours(1));
    fs::write(cache(&tree), &document).expect("a cache");
    let stderr = refused(&tree, &[]);
    assert!(
        stderr.contains("`typo.name` is not a cache key"),
        "{stderr}"
    );
    assert!(!stderr.contains("marked"), "{stderr}");
    assert_eq!(cache_document(&tree), document);
}

#[test]
fn a_cache_already_marked_throughout_is_not_rewritten() {
    let tree = Tree::roots();
    // A rewrite would drop the comment and the explicit `stale`.
    let document = format!(
        "# written by hand\n{}stale = true\n",
        entry("email", "x", SignedDuration::from_hours(1))
    );
    fs::write(cache(&tree), &document).expect("a cache");
    assert_eq!(refresh(&tree, &[]), "marked 1 dynamic variable stale\n");
    assert_eq!(
        refresh(&tree, &["email", "nope"]),
        "marked `email` stale\nnothing cached for `nope`\n"
    );
    assert_eq!(cache_document(&tree), document);
}

#[test]
fn verbose_reports_the_config_and_cache_roots_alone() {
    let stderr = refresh(&seeded(), &["-v"]);
    for label in ["config:", "cache:"] {
        assert!(stderr.contains(label), "{label} missing:\n{stderr}");
    }
    for label in ["repository:", "home:"] {
        assert!(!stderr.contains(label), "{label} resolved:\n{stderr}");
    }
}

mod unwritable {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    #[test]
    fn a_failed_write_fails_without_reporting_a_mark() {
        let tree = seeded();
        let before = cache_document(&tree);
        // The lock file must exist before its directory stops taking new files.
        fs::write(tree.path("cache/run.lock"), "").expect("a lock file");
        let dir = tree.path("cache");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).expect("read-only");
        if fs::write(dir.join("probe"), "").is_ok() {
            // Permissions do not bind this user, as when the tests run as root.
            return;
        }
        let assertion = tree
            .batfiles()
            .args(["vars", "refresh", "email"])
            .assert()
            .code(1);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("writable");
        let stderr = stderr_of(&assertion);
        assert!(!stderr.contains("marked"), "{stderr}");
        assert!(stderr.contains("dynamic-vars.toml"), "{stderr}");
        assert_eq!(cache_document(&tree), before);
    }
}

// What the next evaluation makes of a mark

/// A leaf declaring `email` by a command that records its run, and fails with status 3 unless the
/// repository holds `ok`.
fn declaring() -> Tree {
    let tree = Tree::new();
    tree.write_manifest(
        "[vars]\nemail = { command = \"echo ran >> runs; test -f ok || exit 3; printf new\" }\n",
    );
    tree
}

fn runs(tree: &Tree) -> usize {
    fs::read_to_string(tree.path("repo/runs"))
        .map(|text| text.lines().count())
        .unwrap_or_default()
}

fn list(tree: &Tree, args: &[&str]) -> (String, String) {
    let assertion = tree
        .batfiles()
        .args(["vars", "list"])
        .args(args)
        .assert()
        .success();
    (stdout_of(&assertion), stderr_of(&assertion))
}

#[test]
fn a_mark_runs_nothing_and_the_next_listing_captures_whatever_the_age() {
    let tree = declaring();
    tree.repo_file("ok", "");
    list(&tree, &[]);
    assert_eq!(runs(&tree), 1);

    refresh(&tree, &["email"]);
    assert_eq!(runs(&tree), 1, "refresh ran a command");

    let (stdout, _) = list(&tree, &[]);
    assert_eq!(stdout, "email = \"new\" (batfiles.toml, command)\n");
    assert_eq!(runs(&tree), 2);
    assert!(!marked(&cache_document(&tree), "[[email]]"));
}

#[test]
fn a_read_only_listing_and_evaluation_say_the_value_was_marked() {
    let tree = declaring();
    fs::write(
        cache(&tree),
        entry("email", "old", SignedDuration::from_hours(1)),
    )
    .expect("a cache");
    refresh(&tree, &["email"]);
    let before = cache_document(&tree);

    let (stdout, _) = list(&tree, &["--no-refresh"]);
    assert_eq!(
        stdout,
        "email = \"old\" (batfiles.toml, marked stale, cached 1h ago)\n"
    );
    let assertion = tree
        .batfiles()
        .args(["vars", "eval", "--no-refresh", "${email}"])
        .assert()
        .success()
        .stdout("old\n");
    let stderr = stderr_of(&assertion);
    assert!(
        stderr.contains(
            "warning: the template reads `email`, which --no-refresh did not capture: \
             marked stale, cached 1h ago"
        ),
        "{stderr}"
    );
    assert_eq!(runs(&tree), 0);
    assert_eq!(cache_document(&tree), before);
}

#[test]
fn a_failed_capture_falls_back_and_keeps_the_mark_until_one_succeeds() {
    let tree = declaring();
    fs::write(
        cache(&tree),
        entry("email", "old", SignedDuration::from_hours(1)),
    )
    .expect("a cache");
    refresh(&tree, &["email"]);

    let (stdout, stderr) = list(&tree, &[]);
    assert_eq!(
        stdout,
        "email = \"old\" (batfiles.toml, command failed, cached 1h ago)\n"
    );
    assert!(
        stderr.contains(
            "warning: dynamic variable `email` could not be refreshed: exited with status 3; \
             using the value cached 1h ago"
        ),
        "{stderr}"
    );
    assert!(marked(&cache_document(&tree), "[[email]]"));

    tree.repo_file("ok", "");
    let (stdout, _) = list(&tree, &[]);
    assert_eq!(stdout, "email = \"new\" (batfiles.toml, command)\n");
    assert!(!marked(&cache_document(&tree), "[[email]]"));

    // However long the listing waits, the value comes from the cache.
    let (stdout, _) = list(&tree, &[]);
    assert!(
        stdout.starts_with("email = \"new\" (batfiles.toml, cached "),
        "{stdout}"
    );
    assert_eq!(runs(&tree), 2);
}
