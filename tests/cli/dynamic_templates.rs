//! CLI tests for templated dynamic-variable declarations: fields that read variables, where each
//! declaration resolves, and the cache entry each resolution keeps. Commands record their runs in
//! the leaf repository's `runs`.

use std::fs;

use jiff::{SignedDuration, Timestamp};

use crate::support::*;

fn cache(tree: &Tree) -> std::path::PathBuf {
    tree.path("cache").join("dynamic-vars.toml")
}

fn cache_document(tree: &Tree) -> String {
    fs::read_to_string(cache(tree)).expect("dynamic-vars.toml should exist")
}

/// Every line the commands wrote to the leaf repository's `runs`.
fn runs(tree: &Tree) -> Vec<String> {
    fs::read_to_string(tree.path("repo/runs"))
        .map(|text| text.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

fn sync(tree: &Tree, args: &[&str]) -> String {
    let assertion = tree.batfiles().arg("sync").args(args).assert().success();
    stderr_of(&assertion)
}

/// `vars list`'s standard output and standard error.
fn list(tree: &Tree, args: &[&str]) -> (String, String) {
    let assertion = tree
        .batfiles()
        .args(["vars", "list"])
        .args(args)
        .assert()
        .success();
    (stdout_of(&assertion), stderr_of(&assertion))
}

/// The listing line for `name`.
fn line<'a>(listing: &'a str, name: &str) -> &'a str {
    listing
        .lines()
        .find(|line| line.split_whitespace().next() == Some(name))
        .unwrap_or_else(|| panic!("no `{name}` in:\n{listing}"))
}

/// A command list that appends `tag` and its last argument to `runs` in the directory `runs`
/// names, then prints `prefix` and that argument. `argument` is the template of the argument.
fn counted(runs: &str, tag: &str, prefix: &str, argument: &str) -> String {
    format!(
        r#"["sh", "-c", "echo {tag}:\"$1\" >> {runs}; printf '{prefix}%s' \"$1\"", "sh", "{argument}"]"#
    )
}

// Fields reading variables

#[test]
fn a_command_reads_variables_facts_and_env_and_a_list_element_stays_one_argument() {
    let tree = Tree::new();
    tree.write_manifest(
        r#"[vars]
dotdir = "my dir"
listed = { command = ["printf", "[%s]", "${dotdir}"] }
shelled = { command = "printf '%s' '${dotdir}'" }
host = { command = ["printf", "%s", "${facts.os}"] }
from_env = { command = ["printf", "%s", "${env.BATFILES_TEST_WHO}"] }
"#,
    );
    let assertion = tree
        .batfiles()
        .args(["vars", "list"])
        .env("BATFILES_TEST_WHO", "me")
        .assert()
        .success();
    let stdout = stdout_of(&assertion);
    assert_eq!(
        line(&stdout, "listed"),
        "listed   = \"[my dir]\" (batfiles.toml, command)"
    );
    assert_eq!(
        line(&stdout, "shelled"),
        "shelled  = \"my dir\" (batfiles.toml, command)"
    );
    assert_eq!(
        line(&stdout, "host"),
        format!(
            "host     = \"{}\" (batfiles.toml, command)",
            std::env::consts::OS
        )
    );
    assert_eq!(
        line(&stdout, "from_env"),
        "from_env = \"me\" (batfiles.toml, command)"
    );
    let document = cache_document(&tree);
    assert!(
        document.contains(&fingerprint(
            r#"{ command = ["printf", "[%s]", "my dir"], capture = "stdout" }"#
        )),
        "the resolved command was not recorded:\n{document}"
    );
}

#[test]
fn a_string_command_expands_a_batfiles_variable_and_leaves_the_shells_to_the_shell() {
    let tree = Tree::new();
    tree.write_manifest(
        r#"[vars]
HOME = "/from-batfiles"
seen = { command = "printf '%s|%s|%s' \"${HOME}\" \"$HOME\" \"$${HOME}\"" }
"#,
    );
    let assertion = tree
        .batfiles()
        .args(["vars", "list"])
        .env("HOME", "/from-the-shell")
        .assert()
        .success();
    let stdout = stdout_of(&assertion);
    assert_eq!(
        line(&stdout, "seen"),
        "seen = \"/from-batfiles|/from-the-shell|/from-the-shell\" (batfiles.toml, command)"
    );
}

#[test]
fn a_declaration_reading_another_resolves_after_it_whatever_their_names() {
    let tree = Tree::new();
    tree.write_manifest(&format!(
        "[vars]\na_reader = {{ command = {} }}\nz_tag = {{ command = \"echo tag >> runs; printf v1\" }}\n",
        counted("runs", "reader", "", "${z_tag}!")
    ));
    let (stdout, stderr) = list(&tree, &[]);
    assert_eq!(
        line(&stdout, "a_reader"),
        "a_reader = \"v1!\" (batfiles.toml, command)",
        "{stderr}"
    );
    assert_eq!(runs(&tree), ["tag", "reader:v1!"]);
}

#[test]
fn a_field_reading_a_variable_with_no_value_fails_the_declaration_whatever_is_cached() {
    let tree = Tree::new();
    tree.write_manifest(&format!(
        "[vars]\nvault = {{ command = \"exit 3\" }}\nhas_vault = {{ command = {} }}\n",
        counted("runs", "ran", "", "${vault}")
    ));
    // An entry the declaration captured when `vault` read as empty.
    let captured = Timestamp::now() - SignedDuration::from_hours(1);
    fs::create_dir_all(tree.path("cache")).expect("the cache root");
    fs::write(
        cache(&tree),
        format!(
            "[[has_vault]]\nvalue = \"cached\"\ncaptured-at = \"{captured}\"\nfrom = {}\n",
            fingerprint(
                "{ command = [\"sh\", \"-c\", \"echo ran:\\\"$1\\\" >> runs; printf '%s' \
                 \\\"$1\\\"\", \"sh\", \"\"], capture = \"stdout\" }"
            )
        ),
    )
    .expect("a cache");
    let (stdout, stderr) = list(&tree, &[]);
    assert_eq!(
        line(&stdout, "has_vault"),
        "has_vault = no value (batfiles.toml, command reads `vault`: command exited with status 3)",
        "{stderr}"
    );
    assert!(!stderr.contains("warning"), "{stderr}");
    let assertion = tree
        .batfiles()
        .args(["vars", "eval", "${has_vault}"])
        .assert()
        .failure()
        .code(1);
    let stderr = stderr_of(&assertion);
    assert!(
        stderr.contains(
            "`has_vault` has no value (command reads `vault`: command exited with status 3)"
        ),
        "{stderr}"
    );
    assert!(runs(&tree).is_empty());
}

#[test]
fn a_field_reading_a_variable_with_no_value_through_vars_runs_with_an_empty_argument() {
    let tree = Tree::new();
    tree.write_manifest(&format!(
        "[vars]\nvault = {{ command = \"exit 3\" }}\nhas_vault = {{ command = {} }}\n",
        counted("runs", "ran", "ok", "${vars.vault}")
    ));
    let (stdout, stderr) = list(&tree, &[]);
    assert_eq!(
        line(&stdout, "has_vault"),
        "has_vault = \"ok\" (batfiles.toml, command)",
        "{stderr}"
    );
    assert_eq!(runs(&tree), ["ran:"]);
}

#[test]
fn the_cache_records_a_fingerprint_and_never_what_a_field_resolved_to() {
    let tree = Tree::new();
    tree.write_manifest(
        r#"[vars]
signed_in = { command = ["sh", "-c", "test -n \"$1\"", "sh", "${env.BATFILES_TEST_TOKEN}"], capture = "status" }
tag = { github-release = "o/${env.BATFILES_TEST_TOKEN}", github-url = "http://127.0.0.1:9" }
"#,
    );
    let assertion = tree
        .batfiles()
        .args(["vars", "list"])
        .env("BATFILES_TEST_TOKEN", "sekrit")
        .assert()
        .success();
    assert_eq!(
        line(&stdout_of(&assertion), "signed_in"),
        "signed_in = \"true\" (batfiles.toml, command)"
    );
    let document = cache_document(&tree);
    assert!(!document.contains("sekrit"), "{document}");
    assert!(
        document.contains(&fingerprint(
            r#"{ command = ["sh", "-c", "test -n \"$1\"", "sh", "sekrit"], capture = "status" }"#
        )),
        "{document}"
    );
}

#[test]
fn a_failure_never_shows_what_a_field_resolved_to() {
    let tree = Tree::new();
    tree.write_manifest(
        r#"[vars]
secret = "sekrit"
exits = { command = ["sh", "-c", "exit 3", "sh", "${secret}"] }
mistyped = { command = ["printf", "${secret * 2}"] }
"#,
    );
    let (stdout, stderr) = list(&tree, &[]);
    assert_eq!(
        line(&stdout, "exits"),
        "exits    = no value (batfiles.toml, command exited with status 3)"
    );
    let mistyped = line(&stdout, "mistyped");
    assert!(
        mistyped.starts_with("mistyped = no value (batfiles.toml, command cannot be evaluated")
            && mistyped.ends_with(" (reads `secret`))"),
        "{mistyped}"
    );
    assert_eq!(stdout.matches("sekrit").count(), 1, "{stdout}");
    assert!(!stderr.contains("sekrit"), "{stderr}");

    // A fallback's warning names the variable, not its command.
    let captured = Timestamp::now() - SignedDuration::from_hours(48);
    fs::write(
        cache(&tree),
        format!(
            "[[exits]]\nvalue = \"old\"\ncaptured-at = \"{captured}\"\nfrom = {}\n",
            fingerprint(
                "{ command = [\"sh\", \"-c\", \"exit 3\", \"sh\", \"sekrit\"], capture = \"stdout\" }"
            )
        ),
    )
    .expect("a cache");
    let (stdout, stderr) = list(&tree, &[]);
    assert!(
        stderr.contains(
            "warning: dynamic variable `exits` could not be refreshed: exited with status 3"
        ),
        "{stderr}"
    );
    assert_eq!(stdout.matches("sekrit").count(), 1, "{stdout}");
    assert!(!stderr.contains("sekrit"), "{stderr}");
}

#[test]
fn a_cycle_through_a_declaration_fails_before_anything_is_captured() {
    let tree = Tree::new();
    tree.write_manifest(
        r#"[vars]
profile = { command = "echo ran >> runs; printf work" }
a = { command = ["printf", "%s", "${b}"] }
b = "${a}"

[[actions]]
type = "create-dir"
dest = "~/made"
"#,
    );
    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    let stderr = stderr_of(&assertion);
    assert!(stderr.contains("cycle: a -> b -> a;"), "{stderr}");
    assert!(runs(&tree).is_empty(), "{stderr}");
    assert!(!cache(&tree).exists(), "{stderr}");
    assert!(!tree.home("made").exists(), "{stderr}");
}

// `--no-refresh`

/// A leaf whose `url` is captured by a command reading `tag`, itself captured.
const CHAINED: &str = r#"[vars]
tag = { command = "echo tag >> runs; printf v1" }
url = { command = ["sh", "-c", "echo url >> runs; printf 'u-%s' \"$1\"", "sh", "${tag}"] }
"#;

#[test]
fn no_refresh_fails_a_declaration_reading_an_uncached_variable() {
    let tree = Tree::new();
    tree.write_manifest(CHAINED);
    let (stdout, _) = list(&tree, &["--no-refresh"]);
    assert_eq!(
        stdout,
        "tag = no value (batfiles.toml, not cached)\n\
         url = no value (batfiles.toml, command reads `tag`: not cached)\n"
    );
    assert!(runs(&tree).is_empty());
    assert!(!cache(&tree).exists());
}

#[test]
fn no_refresh_evaluation_warns_about_an_uncaptured_variable_a_declarations_field_read() {
    let tree = Tree::new();
    tree.write_manifest(CHAINED);
    let stale = Timestamp::now() - SignedDuration::from_hours(48);
    let fresh = Timestamp::now() - SignedDuration::from_hours(1);
    fs::create_dir_all(tree.path("cache")).expect("the cache root");
    fs::write(
        cache(&tree),
        format!(
            r#"[[tag]]
value = "v0"
captured-at = "{stale}"
from = {}

[[url]]
value = "u-v0"
captured-at = "{fresh}"
from = {}
"#,
            fingerprint(r#"{ command = "echo tag >> runs; printf v1", capture = "stdout" }"#),
            fingerprint(
                r#"{ command = ["sh", "-c", "echo url >> runs; printf 'u-%s' \"$1\"", "sh", "v0"], capture = "stdout" }"#
            ),
        ),
    )
    .expect("a cache");
    let assertion = tree
        .batfiles()
        .args(["vars", "eval", "--no-refresh", "${url}"])
        .assert()
        .success()
        .stdout("u-v0\n");
    let stderr = stderr_of(&assertion);
    assert!(
        stderr.contains(
            "warning: the template reads `tag`, which --no-refresh did not capture: stale, \
             cached 2d ago"
        ),
        "{stderr}"
    );
    assert!(!stderr.contains("`url`"), "{stderr}");
    assert!(runs(&tree).is_empty());
}

// Where a declaration resolves

/// A leaf with `leaf_vars` and actions creating `leaf_dests`, including the remote `origin`
/// once per entry of `inclusions`: each the inclusion's fields beyond `type` and `remote`.
fn including(
    origin: &BareRepo,
    fields: &str,
    leaf_vars: &str,
    leaf_dests: &[&str],
    inclusions: &[&str],
) -> Tree {
    let mut manifest = format!(
        "[remotes.corp]\ntype = \"git\"\nurl = \"{{origin}}\"\nallow-dynamic-vars = true\n{fields}\n\
         [vars]\n{leaf_vars}\n"
    );
    for dest in leaf_dests {
        manifest.push_str(&format!(
            "\n[[actions]]\ntype = \"create-dir\"\ndest = \"~/{dest}\"\n"
        ));
    }
    for inclusion in inclusions {
        manifest.push_str(&format!(
            "\n[[actions]]\ntype = \"include-remote\"\nremote = \"corp\"\n{inclusion}\n"
        ));
    }
    let tree = Tree::new();
    tree.write_manifest(&manifest);
    tree.point_at_origin(origin);
    tree
}

/// A remote declaring `remote_vars`, with an action for each of `dests`.
fn remote(remote_vars: &str, dests: &[&str]) -> BareRepo {
    let actions: String = dests
        .iter()
        .map(|dest| format!("\n[[actions]]\ntype = \"create-dir\"\ndest = \"~/{dest}\"\n"))
        .collect();
    let origin = BareRepo::new();
    origin.publish(
        "batfiles.toml",
        &format!("[vars]\n{remote_vars}\n{actions}"),
        "a remote",
    );
    origin
}

#[test]
fn a_leaf_declaration_resolves_once_in_the_leaf_and_an_inclusion_inherits_it() {
    let origin = remote("", &["remote-${mail}", "remote-dotdir-${dotdir}"]);
    let tree = including(
        &origin,
        "",
        &format!(
            "dotdir = \"personal\"\nmail = {{ command = {} }}",
            counted("runs", "mail", "me@", "${dotdir}")
        ),
        &["leaf-${mail}"],
        &["vars = { dotdir = \"work\" }"],
    );
    let stderr = sync(&tree, &[]);
    for dir in [
        "leaf-me@personal",
        "remote-me@personal",
        "remote-dotdir-work",
    ] {
        assert!(tree.home(dir).is_dir(), "no {dir}:\n{stderr}");
    }
    assert_eq!(runs(&tree), ["mail:personal"]);
    let document = cache_document(&tree);
    assert_eq!(document.matches("[[mail]]").count(), 1, "{document}");
}

#[test]
fn a_leaf_declaration_reading_a_name_only_the_remote_declares_never_runs() {
    let origin = remote(
        "dotdir = \"work\"\n\n[[actions]]\ntype = \"create-dir\"\ndest = \"~/remote-empty\"\n\
         when = \"vars.mail == ''\"",
        &[],
    );
    let tree = including(
        &origin,
        "",
        &format!(
            "mail = {{ command = {} }}",
            counted("runs", "mail", "me@", "${dotdir}")
        ),
        &[],
        &[""],
    );
    let stderr = sync(&tree, &["-vv"]);
    assert!(tree.home("remote-empty").is_dir(), "{stderr}");
    let mail = stderr
        .lines()
        .find(|line| line.trim_start().starts_with("mail"))
        .unwrap_or_else(|| panic!("no `mail` line:\n{stderr}"));
    assert!(
        mail.contains("mail = no value (batfiles.toml, command cannot be evaluated")
            && mail.contains("`dotdir` is not declared")
            && mail.ends_with("(reads `dotdir`))"),
        "{mail}"
    );
    assert!(runs(&tree).is_empty(), "{stderr}");
    assert!(!cache(&tree).exists(), "{stderr}");
}

/// A remote declaring `mail` by a counted command reading `dotdir`, which defaults to `default`,
/// and creating `~/<mail>`.
fn remote_mail() -> BareRepo {
    remote(
        &format!(
            "dotdir = \"default\"\nmail = {{ command = {} }}",
            counted("../../runs", "mail", "me@", "${dotdir}")
        ),
        &["${mail}"],
    )
}

#[test]
fn a_remote_declaration_resolves_in_each_inclusion_and_shares_a_capture_when_inputs_match() {
    let origin = remote_mail();
    let tree = including(
        &origin,
        "",
        "",
        &[],
        &[
            "id = \"work\"\nvars = { dotdir = \"work\" }",
            "id = \"home\"\nvars = { dotdir = \"home\" }",
            "id = \"again\"\nvars = { dotdir = \"work\" }",
        ],
    );
    let stderr = sync(&tree, &[]);
    assert!(tree.home("me@work").is_dir(), "{stderr}");
    assert!(tree.home("me@home").is_dir(), "{stderr}");
    assert_eq!(runs(&tree), ["mail:work", "mail:home"]);
    let document = cache_document(&tree);
    assert_eq!(
        document.matches("[[\"remote:corp.mail\"]]").count(),
        2,
        "{document}"
    );

    sync(&tree, &[]);
    assert_eq!(runs(&tree).len(), 2, "a cached resolution ran again");
}

#[test]
fn a_failed_refresh_falls_back_on_the_entry_of_its_own_resolution() {
    let origin = remote(
        "dotdir = \"default\"\nmail = { command = [\"sh\", \"-c\", \"test -f ../../fail-$1 && \
         exit 3; printf 'me@%s' \\\"$1\\\"\", \"sh\", \"${dotdir}\"] }",
        &["${mail}"],
    );
    let tree = including(
        &origin,
        "",
        "",
        &[],
        &[
            "id = \"work\"\nvars = { dotdir = \"work\" }",
            "id = \"home\"\nvars = { dotdir = \"home\" }",
        ],
    );
    sync(&tree, &[]);
    for dir in ["me@work", "me@home"] {
        fs::remove_dir(tree.home(dir)).expect("created by the first run");
    }
    tree.repo_file("fail-work", "");
    let stderr = sync(&tree, &["--refresh-vars"]);
    assert!(tree.home("me@work").is_dir(), "{stderr}");
    assert!(tree.home("me@home").is_dir(), "{stderr}");
    assert_eq!(
        stderr
            .matches(
                "warning: dynamic variable `corp.mail` could not be refreshed: exited with status 3"
            )
            .count(),
        1,
        "{stderr}"
    );
}

#[test]
fn nine_resolutions_all_serve_their_run_and_the_cache_keeps_the_eight_newest() {
    let origin = remote(
        &format!(
            "n = \"0\"\nval = {{ command = {} }}",
            counted("../../runs", "val", "v", "${n}")
        ),
        &["${val}"],
    );
    let mut inclusions: Vec<String> = (1..=9)
        .map(|n| format!("id = \"i{n}\"\nvars = {{ n = \"{n}\" }}"))
        .collect();
    inclusions.push("id = \"again\"\nvars = { n = \"1\" }".to_owned());
    let inclusions: Vec<&str> = inclusions.iter().map(String::as_str).collect();
    let tree = including(&origin, "", "", &[], &inclusions);

    let stderr = sync(&tree, &[]);
    for n in 1..=9 {
        assert!(tree.home(&format!("v{n}")).is_dir(), "no v{n}:\n{stderr}");
    }
    let expected: Vec<String> = (1..=9).map(|n| format!("val:{n}")).collect();
    assert_eq!(runs(&tree), expected, "the repeated resolution ran again");
    let document = cache_document(&tree);
    assert_eq!(
        document.matches("[[\"remote:corp.val\"]]").count(),
        8,
        "{document}"
    );
    assert!(!document.contains("value = \"v1\""), "{document}");
    for n in 2..=9 {
        assert!(
            document.contains(&format!("value = \"v{n}\"")),
            "{document}"
        );
    }

    // The evicted resolution captures again; the kept ones are served from the cache.
    sync(&tree, &[]);
    assert_eq!(runs(&tree).len(), 10);
    assert_eq!(runs(&tree).last().map(String::as_str), Some("val:1"));
}

#[test]
fn a_remote_field_reads_env_only_if_the_leaf_allows_it() {
    let origin = remote(
        "who = { command = [\"printf\", \"%s\", \"${env.BATFILES_TEST_WHO}\"] }\n\n[[actions]]\n\
         type = \"create-dir\"\ndest = \"~/read\"\nwhen = \"who == 'me'\"",
        &[],
    );
    for (fields, allowed) in [("", false), ("allow-env-templates = true\n", true)] {
        let tree = including(&origin, fields, "", &[], &[""]);
        let assertion = tree
            .batfiles()
            .arg("sync")
            .env("BATFILES_TEST_WHO", "me")
            .assert()
            .success();
        let stderr = stderr_of(&assertion);
        assert_eq!(tree.home("read").is_dir(), allowed, "{stderr}");
        assert_eq!(
            stderr.contains("`who` has no value (command cannot be evaluated"),
            !allowed,
            "{stderr}"
        );
        assert_eq!(
            stderr.contains("`[remotes.corp]` sets `allow-env-templates = true`"),
            !allowed,
            "{stderr}"
        );
    }
}
