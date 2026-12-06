//! CLI tests for variables chosen by case: which case is chosen, what a failed guard or payload
//! leaves, the dependencies every case contributes, overrides, an included remote's
//! permissions, and the cache entry each chosen case keeps. Commands record their runs in the
//! leaf repository's `runs`.

use std::fs;

use jiff::{SignedDuration, Timestamp};

use crate::support::*;

fn cache(tree: &Tree) -> std::path::PathBuf {
    tree.path("cache").join("dynamic-vars.toml")
}

/// Every line the commands wrote to the leaf repository's `runs`.
fn runs(tree: &Tree) -> Vec<String> {
    fs::read_to_string(tree.path("repo/runs"))
        .map(|text| text.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

/// `vars list`'s standard output, with `env` set.
fn list_with(tree: &Tree, args: &[&str], env: &[(&str, &str)]) -> String {
    let mut command = tree.batfiles();
    command.args(["vars", "list"]).args(args);
    for (name, value) in env {
        command.env(name, value);
    }
    let assertion = command.assert().success();
    stdout_of(&assertion)
}

fn list(tree: &Tree, args: &[&str]) -> String {
    list_with(tree, args, &[])
}

fn sync(tree: &Tree, args: &[&str]) -> String {
    let assertion = tree.batfiles().arg("sync").args(args).assert().success();
    stderr_of(&assertion)
}

/// The line for `name`, in a listing or a `-vv` block.
fn line<'a>(listing: &'a str, name: &str) -> &'a str {
    listing
        .lines()
        .map(str::trim_start)
        .find(|line| line.split_whitespace().next() == Some(name))
        .unwrap_or_else(|| panic!("no `{name}` in:\n{listing}"))
}

/// A command list that appends `tag` to `runs`, a path from the declaring repository's root,
/// then prints `output`.
fn logged(runs: &str, tag: &str, output: &str) -> String {
    format!(r#"["sh", "-c", "echo {tag} >> {runs}; printf '%s' '{output}'"]"#)
}

// Choosing a case

#[test]
fn the_first_case_whose_guard_holds_is_chosen_and_overlap_is_valid() {
    let tree = Tree::new();
    tree.write_manifest(
        r#"[vars]
mode = "x"
editor = { cases = [
  { when = "facts.os == 'no-such-os'", value = "code" },
  { when = "env.BATFILES_TEST_DISPLAY != ''", value = "gvim-${mode}" },
  { when = "true", value = "overlapping" },
  { value = "vim" },
] }
"#,
    );
    assert_eq!(
        line(
            &list_with(&tree, &[], &[("BATFILES_TEST_DISPLAY", "")]),
            "editor"
        ),
        "editor = \"overlapping\" (batfiles.toml, case 3)"
    );
    assert_eq!(
        line(
            &list_with(&tree, &[], &[("BATFILES_TEST_DISPLAY", ":0")]),
            "editor"
        ),
        "editor = \"gvim-x\" (batfiles.toml, case 2, template \"gvim-${mode}\")"
    );
}

#[test]
fn an_unconditional_case_is_chosen_last_and_without_one_nothing_may_match() {
    let tree = Tree::new();
    tree.write_manifest(
        r#"[vars]
fallback = { cases = [{ when = "false", value = "a" }, { value = "b" }] }
none = { cases = [{ when = "false", value = "a" }, { when = "0", value = "b" }] }

[[actions]]
type = "create-dir"
dest = "~/none-${none}"
"#,
    );
    let listing = list(&tree, &[]);
    assert_eq!(
        line(&listing, "fallback"),
        "fallback = \"b\" (batfiles.toml, case 2)"
    );
    assert_eq!(
        line(&listing, "none"),
        "none     = no value (batfiles.toml, no case matched)"
    );
    let assertion = tree.batfiles().arg("sync").assert().failure();
    let stderr = stderr_of(&assertion);
    assert!(
        stderr.contains("`none` has no value (no case matched); write `vars.none`"),
        "{stderr}"
    );
}

#[test]
fn a_variable_with_no_matching_case_still_overrides_an_included_manifests_value() {
    let origin = remote(
        "editor = \"remote\"\n\n[[actions]]\ntype = \"create-dir\"\ndest = \"~/empty\"\n\
         when = \"vars.editor == ''\"",
    );
    let tree = including(
        &origin,
        "",
        "editor = { cases = [{ when = \"false\", value = \"leaf\" }] }",
        "",
    );
    let stderr = sync(&tree, &["-vv"]);
    assert!(tree.home("empty").is_dir(), "{stderr}");
    assert!(
        stderr.contains(
            "  editor = no value (batfiles.toml, no case matched; over batfiles.toml of \
             include-remote action 1 of remote `corp`)"
        ),
        "{stderr}"
    );
}

// Failures

#[test]
fn a_guard_that_cannot_be_evaluated_stops_selection_rather_than_falling_through() {
    let tree = Tree::new();
    tree.write_manifest(&format!(
        r#"[vars.email]
cases = [
  {{ when = "work && facts.os != 'no-such-os'", command = {}, cache = "1h" }},
  {{ when = "work", command = ["git", "config", "--get", "user.email"] }},
  {{ value = "me@example.org" }},
]

[[actions]]
type = "create-dir"
dest = "~/personal"
when = "email == 'me@example.org'"
"#,
        logged("runs", "corp", "me@corp.example")
    ));
    assert_eq!(
        line(&list(&tree, &[]), "email"),
        "email = no value (batfiles.toml, case 1 when cannot be evaluated: `work` is not declared)"
    );
    let stderr = sync(&tree, &[]);
    assert!(!tree.home("personal").exists(), "{stderr}");
    assert!(
        stderr.contains(
            "`email` has no value (case 1 when cannot be evaluated: `work` is not declared)"
        ),
        "{stderr}"
    );
    assert!(runs(&tree).is_empty());

    let stderr = sync(&tree, &["--var", "work=false"]);
    assert!(tree.home("personal").is_dir(), "{stderr}");
    assert!(runs(&tree).is_empty());
}

#[test]
fn a_guard_reading_a_variable_with_no_value_or_no_boolean_stops_selection() {
    let tree = Tree::new();
    tree.write_manifest(
        r#"[vars]
empty = "${nope}"
word = "maybe"
reads = { cases = [{ when = "empty", value = "a" }, { value = "b" }] }
vague = { cases = [{ when = "word", value = "a" }, { value = "b" }] }
"#,
    );
    let listing = list(&tree, &[]);
    assert_eq!(
        line(&listing, "reads"),
        "reads = no value (batfiles.toml, case 1 when reads `empty`: `nope` is not declared)"
    );
    assert!(
        line(&listing, "vague")
            .starts_with("vague = no value (batfiles.toml, case 1 when cannot be evaluated: a value in it is not a boolean"),
        "{listing}"
    );
}

#[test]
fn a_chosen_payload_with_no_value_never_resumes_selection() {
    let tree = Tree::new();
    tree.write_manifest(&format!(
        r#"[vars]
failed = {{ cases = [{{ when = "true", command = "exit 3" }}, {{ command = {} }}] }}
unresolved = {{ cases = [{{ when = "true", value = "${{nope}}" }}, {{ value = "b" }}] }}
"#,
        logged("runs", "second", "b")
    ));
    let listing = list(&tree, &[]);
    assert_eq!(
        line(&listing, "failed"),
        "failed     = no value (batfiles.toml, case 1, command exited with status 3)"
    );
    assert_eq!(
        line(&listing, "unresolved"),
        "unresolved = no value (batfiles.toml, case 1, template \"${nope}\", `nope` is not declared)"
    );
    assert!(runs(&tree).is_empty());
    let assertion = tree
        .batfiles()
        .args(["vars", "eval", "${failed}"])
        .assert()
        .failure();
    let stderr = stderr_of(&assertion);
    assert!(
        stderr.contains("`failed` has no value (case 1: command exited with status 3)"),
        "{stderr}"
    );
}

#[test]
fn only_the_chosen_command_runs() {
    let tree = Tree::new();
    tree.write_manifest(&format!(
        r#"[vars]
pick = "two"
chosen = {{ cases = [
  {{ when = "pick == 'one'", command = {} }},
  {{ when = "pick == 'two'", command = {} }},
  {{ command = {} }},
] }}

[[actions]]
type = "create-dir"
dest = "~/${{chosen}}"
"#,
        logged("runs", "one", "from-one"),
        logged("runs", "two", "from-two"),
        logged("runs", "three", "from-three"),
    ));
    let stderr = sync(&tree, &["--dry-run"]);
    assert_eq!(runs(&tree), ["two"], "{stderr}");
    sync(&tree, &["--var", "pick=one"]);
    assert!(tree.home("from-one").is_dir());
    assert_eq!(runs(&tree), ["two", "one"]);
    sync(&tree, &["--var", "pick=other"]);
    assert!(tree.home("from-three").is_dir());
    assert_eq!(runs(&tree), ["two", "one", "three"]);
}

// Dependencies

#[test]
fn guards_and_payloads_read_values_evaluated_before_them_whatever_their_names() {
    let tree = Tree::new();
    tree.write_manifest(&format!(
        r#"[vars]
a_mail = {{ cases = [{{ when = "z_work", command = ["printf", "%s@corp", "${{z_user}}"] }}, {{ value = "home" }}] }}
z_work = "${{z_flag}}"
z_flag = "true"
z_user = {{ command = {} }}
"#,
        logged("runs", "user", "me")
    ));
    assert_eq!(
        line(&list(&tree, &[]), "a_mail"),
        "a_mail = \"me@corp\" (batfiles.toml, case 1, command)"
    );
}

#[test]
fn a_reference_in_an_unchosen_case_can_form_a_cycle() {
    for cases in [
        r#"[{ when = "true", value = "x" }, { value = "${b}" }]"#,
        r#"[{ when = "true", value = "x" }, { when = "b == ''", value = "y" }]"#,
        r#"[{ when = "true", value = "x" }, { command = ["printf", "${vars.b}"] }]"#,
    ] {
        let tree = Tree::new();
        tree.write_manifest(&format!(
            "[vars]\na = {{ cases = {cases} }}\nb = \"${{a}}\"\n"
        ));
        let assertion = tree.batfiles().args(["vars", "list"]).assert().failure();
        let stderr = stderr_of(&assertion);
        assert!(
            stderr.contains("variables refer to each other in a cycle: a -> b -> a"),
            "{cases}: {stderr}"
        );
        assert!(runs(&tree).is_empty());
    }
}

#[test]
fn a_skipped_guard_or_unchosen_payload_reading_a_variable_with_no_value_does_not_fail() {
    let tree = Tree::new();
    tree.write_manifest(
        r#"[vars]
empty = "${nope}"
ok = { cases = [
  { when = "true", value = "chosen" },
  { when = "empty", value = "${empty}" },
] }
"#,
    );
    assert_eq!(
        line(&list(&tree, &[]), "ok"),
        "ok    = \"chosen\" (batfiles.toml, case 1)"
    );
}

#[test]
fn a_separately_declared_dynamic_variable_runs_even_if_only_an_unchosen_case_reads_it() {
    let tree = Tree::new();
    tree.write_manifest(&format!(
        r#"[vars]
tag = {{ command = {} }}
pick = {{ cases = [{{ when = "false", value = "${{tag}}" }}, {{ value = "plain" }}] }}
"#,
        logged("runs", "tag", "v1")
    ));
    let listing = list(&tree, &[]);
    assert_eq!(
        line(&listing, "pick"),
        "pick = \"plain\" (batfiles.toml, case 2)"
    );
    assert_eq!(runs(&tree), ["tag"]);
}

// Overrides

#[test]
fn a_higher_layer_replaces_the_whole_declaration_before_ordering_and_evaluation() {
    let tree = Tree::new();
    tree.write_manifest(&format!(
        r#"[vars]
email = {{ cases = [{{ when = "work", command = {} }}, {{ value = "${{b}}" }}] }}
b = "${{email}}"
"#,
        logged("runs", "corp", "me@corp.example")
    ));
    let listing = list_with(&tree, &[], &[("BATFILES_VAR_email", "set")]);
    assert_eq!(
        line(&listing, "email"),
        "email = \"set\" (BATFILES_VAR_*; over batfiles.toml)"
    );
    assert_eq!(
        line(&listing, "b"),
        "b     = \"set\" (batfiles.toml, template \"${email}\")"
    );
    assert!(runs(&tree).is_empty());
}

#[test]
fn a_leaf_value_overrides_a_remotes_cases_whose_commands_never_run() {
    let origin = remote(&format!(
        "email = {{ cases = [{{ when = \"true\", command = {} }}] }}\n\n[[actions]]\n\
         type = \"create-dir\"\ndest = \"~/${{email}}\"",
        logged("../../runs", "remote", "remote")
    ));
    let tree = including(
        &origin,
        "allow-dynamic-vars = true\n",
        "email = \"leaf\"",
        "",
    );
    let stderr = sync(&tree, &[]);
    assert!(tree.home("leaf").is_dir(), "{stderr}");
    assert!(runs(&tree).is_empty());
    assert!(!cache(&tree).exists());
}

// An included remote's permissions

/// A leaf with `leaf_vars`, including the remote `origin`, declared with `fields`, once with
/// `inclusion` as its further fields.
fn including(origin: &BareRepo, fields: &str, leaf_vars: &str, inclusion: &str) -> Tree {
    let tree = Tree::new();
    tree.write_manifest(&format!(
        "[remotes.corp]\ntype = \"git\"\nurl = \"{{origin}}\"\n{fields}\n[vars]\n{leaf_vars}\n\n\
         [[actions]]\ntype = \"include-remote\"\nremote = \"corp\"\n{inclusion}\n"
    ));
    tree.point_at_origin(origin);
    tree
}

/// A remote whose manifest starts with `[vars]` holding `vars`.
fn remote(vars: &str) -> BareRepo {
    let origin = BareRepo::new();
    origin.publish("batfiles.toml", &format!("[vars]\n{vars}\n"), "a remote");
    origin
}

#[test]
fn a_remote_command_case_needs_allow_dynamic_vars_only_when_chosen() {
    let server = Server::serving(vec![(
        "/o/r/releases/latest".to_owned(),
        Reply::Redirect {
            status: 302,
            location: "/o/r/releases/tag/v7".to_owned(),
        },
    )]);
    let origin = remote(&format!(
        r#"pick = "value"
chosen = {{ cases = [
  {{ when = "pick == 'command'", command = {} }},
  {{ when = "pick == 'release'", github-release = "o/r", github-url = "{}" }},
  {{ value = "plain" }},
] }}

[[actions]]
type = "create-dir"
dest = "~/chosen-${{vars.chosen}}"
"#,
        logged("../../runs", "remote", "ran"),
        server.address()
    ));
    for (fields, pick, made, ran) in [
        ("", "value", "chosen-plain", false),
        ("", "release", "chosen-v7", false),
        ("", "command", "chosen-", false),
        ("allow-dynamic-vars = true\n", "command", "chosen-ran", true),
    ] {
        let tree = including(
            &origin,
            fields,
            "",
            &format!("vars = {{ pick = \"{pick}\" }}"),
        );
        let stderr = sync(&tree, &["-vv"]);
        assert!(tree.home(made).is_dir(), "{pick}: no {made}:\n{stderr}");
        assert_eq!(runs(&tree).len(), usize::from(ran), "{pick}: {stderr}");
        if made == "chosen-" {
            assert_eq!(
                line(&stderr, "chosen"),
                "chosen = no value (batfiles.toml of include-remote action 1 of remote `corp`, case 1, command not \
                 run: remote `corp` is not allowed to run dynamic-variable commands; set \
                 `allow-dynamic-vars = true` on it to run them)"
            );
        }
    }
}

#[test]
fn a_remote_guard_reads_env_as_any_condition_does_and_a_value_only_if_the_leaf_allows_it() {
    let origin = remote(
        r#"who = { cases = [{ when = "env.BATFILES_TEST_WHO == 'me'", value = "env" }, { value = "other" }] }
echo = { cases = [{ when = "env.BATFILES_TEST_WHO == 'me'", value = "${env.BATFILES_TEST_WHO}" }] }

[[actions]]
type = "create-dir"
dest = "~/who-${vars.who}-${vars.echo}"
"#,
    );
    for (fields, made) in [
        ("", "who-env-"),
        ("allow-env-templates = true\n", "who-env-me"),
    ] {
        let tree = including(&origin, fields, "", "");
        let assertion = tree
            .batfiles()
            .args(["sync", "-vv"])
            .env("BATFILES_TEST_WHO", "me")
            .assert()
            .success();
        let stderr = stderr_of(&assertion);
        assert!(tree.home(made).is_dir(), "no {made}:\n{stderr}");
        if made == "who-env-" {
            let echo = line(&stderr, "echo");
            assert!(
                echo.starts_with(
                    "echo = no value (batfiles.toml of include-remote action 1 of remote `corp`, \
                     case 1, template "
                ) && echo.contains("sets `allow-env-templates = true`"),
                "{echo}"
            );
        }
    }
}

// The cache

#[test]
fn switching_cases_never_serves_another_cases_entry() {
    let tree = Tree::new();
    tree.write_manifest(&format!(
        "[vars]\nemail = {{ cases = [{{ when = \"work\", command = {} }}, {{ command = {} }}] }}\n",
        logged("runs", "corp", "me@corp.example"),
        logged("runs", "home", "me@home.example"),
    ));
    let work = [("BATFILES_VAR_work", "true")];
    let home = [("BATFILES_VAR_work", "false")];
    assert_eq!(
        line(&list_with(&tree, &[], &work), "email"),
        "email = \"me@corp.example\" (batfiles.toml, case 1, command)"
    );
    assert_eq!(
        line(&list_with(&tree, &["--no-refresh"], &home), "email"),
        "email = no value (batfiles.toml, case 2, cached for a different declaration)"
    );
    assert_eq!(
        line(&list_with(&tree, &[], &home), "email"),
        "email = \"me@home.example\" (batfiles.toml, case 2, command)"
    );
    assert_eq!(
        line(&list_with(&tree, &["--no-refresh"], &work), "email"),
        "email = \"me@corp.example\" (batfiles.toml, case 1, cached just now)"
    );
    assert_eq!(
        line(&list_with(&tree, &[], &home), "email"),
        "email = \"me@home.example\" (batfiles.toml, case 2, cached just now)"
    );
    assert_eq!(runs(&tree), ["corp", "home"]);
}

#[test]
fn each_case_keeps_its_own_cache_and_capture_settings() {
    let tree = Tree::new();
    tree.write_manifest(&format!(
        r#"[vars]
probe = {{ cases = [
  {{ when = "vars.fast == 'yes'", command = {}, cache = "0s" }},
  {{ command = "echo status >> runs; exit 1", capture = "status", cache = "1h" }},
] }}
"#,
        logged("runs", "fast", "v")
    ));
    let fast = [("BATFILES_VAR_fast", "yes")];
    list_with(&tree, &[], &fast);
    list_with(&tree, &[], &fast);
    assert_eq!(
        line(&list(&tree, &[]), "probe"),
        "probe = \"false\" (batfiles.toml, case 2, command)"
    );
    assert_eq!(
        line(&list(&tree, &[]), "probe"),
        "probe = \"false\" (batfiles.toml, case 2, cached just now)"
    );
    assert_eq!(runs(&tree), ["fast", "fast", "status"]);
}

/// A leaf including the remote `origin`, which may run commands, once for each of `picks`, each
/// inclusion overriding `pick` with it.
fn including_each(origin: &BareRepo, picks: &[&str]) -> Tree {
    let inclusions: String = picks
        .iter()
        .enumerate()
        .map(|(n, pick)| {
            format!(
                "\n[[actions]]\ntype = \"include-remote\"\nremote = \"corp\"\nid = \"i{n}\"\n\
                 vars = {{ pick = \"{pick}\" }}\n"
            )
        })
        .collect();
    let tree = Tree::new();
    tree.write_manifest(&format!(
        "[remotes.corp]\ntype = \"git\"\nurl = \"{{origin}}\"\nallow-dynamic-vars = true\n\n\
         [vars]\n{inclusions}"
    ));
    tree.point_at_origin(origin);
    tree
}

#[test]
fn cases_resolving_alike_share_a_capture_in_a_run_only_if_their_caches_agree() {
    let command = logged("../../runs", "mail", "me@corp.example");
    let origin = remote(&format!(
        r#"pick = "long"
mail = {{ cases = [
  {{ when = "pick == 'long'", command = {command}, cache = "1h" }},
  {{ when = "pick == 'default'", command = {command} }},
  {{ when = "pick == 'day'", command = {command}, cache = "1d", command-timeout = "5s" }},
  {{ command = {command}, cache = "0s" }},
] }}
"#
    ));
    let tree = including_each(&origin, &["long", "never", "long", "default", "day"]);
    let stderr = sync(&tree, &[]);
    // `long` captures. `never` resolves alike, but its `0s` cache never serves an entry, so it
    // captures again rather than taking `long`'s value. The second `long` shares the first's
    // capture, and `default` and `day` find the entry `never` captured fresh.
    assert_eq!(runs(&tree), ["mail", "mail"], "{stderr}");
}

#[test]
fn cases_resolving_alike_share_a_capture_in_a_run_only_if_their_timeouts_agree() {
    let command = logged("../../runs", "mail", "me@corp.example");
    let origin = remote(&format!(
        r#"pick = "short"
mail = {{ cases = [
  {{ when = "pick == 'short'", command = {command}, cache = "0s", command-timeout = "5s" }},
  {{ command = {command}, cache = "0s", command-timeout = "10s" }},
] }}
"#
    ));
    let tree = including_each(&origin, &["short", "long", "long"]);
    let stderr = sync(&tree, &[]);
    // Neither case's `0s` cache serves an entry, so only sharing a capture keeps one from
    // running. `long` differs from `short` only in its timeout and captures again; the second
    // `long` shares the first's capture.
    assert_eq!(runs(&tree), ["mail", "mail"], "{stderr}");
}

#[test]
fn a_stale_entry_of_the_chosen_case_is_reported_and_refreshing_marks_every_cases_entries() {
    let tree = Tree::new();
    let command = logged("runs", "corp", "me@corp.example");
    tree.write_manifest(&format!(
        "[vars]\nemail = {{ cases = [{{ when = \"true\", command = {command} }}] }}\n"
    ));
    fs::create_dir_all(tree.path("cache")).expect("the cache root");
    fs::write(
        cache(&tree),
        format!(
            "[[email]]\nvalue = \"old\"\ncaptured-at = \"{}\"\nfrom = {}\n",
            Timestamp::now() - SignedDuration::from_hours(48),
            fingerprint(&format!("{{ command = {command}, capture = \"stdout\" }}"))
        ),
    )
    .expect("a cache");
    assert_eq!(
        line(&list(&tree, &["--no-refresh"]), "email"),
        "email = \"old\" (batfiles.toml, case 1, stale, cached 2d ago)"
    );
    let assertion = tree
        .batfiles()
        .args(["vars", "eval", "--no-refresh", "${email}"])
        .assert()
        .success()
        .stdout("old\n");
    let stderr = stderr_of(&assertion);
    assert!(
        stderr.contains("the template reads `email`, which --no-refresh did not capture: stale"),
        "{stderr}"
    );
    assert_eq!(
        line(&list(&tree, &[]), "email"),
        "email = \"me@corp.example\" (batfiles.toml, case 1, command)"
    );
    tree.batfiles()
        .args(["vars", "refresh", "email"])
        .assert()
        .success();
    assert_eq!(
        line(&list(&tree, &["--no-refresh"]), "email"),
        "email = \"me@corp.example\" (batfiles.toml, case 1, marked stale, cached just now)"
    );
    assert_eq!(runs(&tree), ["corp"]);
}
