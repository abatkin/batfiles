//! CLI tests for [`[vars]` values built from other values](../../docs/variables.md#variables):
//! templates in `[vars]` and in `include-remote` overrides, per-scope evaluation in dependency
//! order, cycles, the `vars` naming rule, and variables with no value.

use crate::support::*;

/// An environment variable the tests' templates read.
const SUFFIX: &str = "BATFILES_TEST_SUFFIX";

/// A tree whose manifest is `manifest`.
fn leaf(manifest: &str) -> Tree {
    let tree = Tree::new();
    tree.write_manifest(manifest);
    tree
}

/// Run `sync` with `args`, require success, and return its standard error.
fn sync(tree: &Tree, args: &[&str]) -> String {
    let assertion = tree.batfiles().arg("sync").args(args).assert().success();
    stderr_of(&assertion)
}

/// Run `vars list` with `args`, require success, and return its standard output.
fn list(tree: &Tree, args: &[&str]) -> String {
    let assertion = tree
        .batfiles()
        .args(["vars", "list"])
        .args(args)
        .assert()
        .success();
    stdout_of(&assertion)
}

/// A leaf creating `~/<greeting>`, where `greeting` is built from another variable, a host
/// fact, and the environment, and declared before the variable it reads.
const GREETING: &str = r#"[vars]
greeting = "${WHO}-${env.BATFILES_TEST_SUFFIX}-${facts.os}"
is_here = "${facts.os == facts.os}"
WHO = "me"

[[actions]]
type = "create-dir"
dest = "~/${greeting}"
when = "is_here && greeting != ''"
"#;

/// The directory [`GREETING`] creates for `WHO`, uppercase because Windows uppercases
/// environment names.
fn greeting_dir(who: &str) -> String {
    format!("{who}-x-{}", std::env::consts::OS)
}

#[test]
fn a_variable_built_from_a_variable_a_fact_and_the_environment_feeds_conditions_and_templates() {
    let tree = leaf(GREETING);
    let assertion = tree
        .batfiles()
        .arg("sync")
        .env(SUFFIX, "x")
        .assert()
        .success();
    assert!(
        tree.home(&greeting_dir("me")).is_dir(),
        "{}",
        stderr_of(&assertion)
    );
}

#[test]
fn a_higher_layer_over_a_variable_changes_what_is_built_from_it() {
    let tree = leaf(GREETING);
    let run = |args: &[&str], env: Option<(&str, &str)>| {
        let mut command = tree.batfiles();
        command.arg("sync").args(args).env(SUFFIX, "x");
        if let Some((key, value)) = env {
            command.env(key, value);
        }
        stderr_of(&command.assert().success())
    };

    let stderr = run(&["--var", "WHO=cli"], None);
    assert!(tree.home(&greeting_dir("cli")).is_dir(), "{stderr}");

    let stderr = run(&[], Some(("BATFILES_VAR_WHO", "environment")));
    assert!(tree.home(&greeting_dir("environment")).is_dir(), "{stderr}");

    tree.batfiles()
        .args(["vars", "set", "WHO", "machine"])
        .assert()
        .success();
    let stderr = run(&[], None);
    assert!(tree.home(&greeting_dir("machine")).is_dir(), "{stderr}");
}

#[test]
fn a_variable_a_higher_layer_overrides_never_evaluates_its_template() {
    let tree = leaf(
        r#"[vars]
derived = "${nope}${derived}"

[[actions]]
type = "create-dir"
dest = "~/${derived}"
"#,
    );
    let stderr = sync(&tree, &["--var", "derived=plain"]);
    assert!(tree.home("plain").is_dir(), "{stderr}");
    assert!(!stderr.contains("warning"), "{stderr}");
}

#[test]
fn an_escaped_template_is_literal_text() {
    let tree = leaf(
        r#"[vars]
literal = "a$${b}"

[[actions]]
type = "create-dir"
dest = "~/made"
when = "literal == 'a' + '$' + '{b}'"
"#,
    );
    let stderr = sync(&tree, &[]);
    assert!(tree.home("made").is_dir(), "{stderr}");
    assert_eq!(list(&tree, &[]), "literal = \"a${b}\" (batfiles.toml)\n");
}

#[test]
fn a_value_that_is_not_a_template_is_a_load_error_naming_the_variable() {
    let stderr = rejected("[vars]\nbroken = \"${\"\n");
    assert!(
        stderr.contains("variable `broken`: value \"${\" is not a valid template"),
        "{stderr}"
    );
}

#[test]
fn a_template_naming_an_undeclared_variable_has_no_value() {
    let tree = leaf(
        r#"[vars]
derived = "${nope}"

[[actions]]
type = "create-dir"
dest = "~/when"
when = "derived == ''"

[[actions]]
type = "create-dir"
dest = "~/optional"
when = "vars.derived == ''"
"#,
    );
    let stderr = sync(&tree, &[]);
    assert!(!tree.home("when").exists(), "{stderr}");
    assert!(
        stderr.contains(
            "when \"derived == ''\" cannot be evaluated, so it is not installed: `derived` has \
             no value (`nope` is not declared); write `vars.derived` to read it as empty"
        ),
        "{stderr}"
    );
    assert!(tree.home("optional").is_dir(), "{stderr}");
    assert_eq!(
        list(&tree, &[]),
        "derived = no value (batfiles.toml, template \"${nope}\", `nope` is not declared)\n"
    );
}

#[test]
fn an_action_template_reading_a_variable_with_no_value_fails_its_record() {
    let tree = leaf(
        r#"[vars]
derived = "${nope}"

[[actions]]
type = "create-dir"
dest = "~/${derived}"
"#,
    );
    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    let stderr = stderr_of(&assertion);
    assert!(
        stderr.contains(
            "dest \"~/${derived}\" cannot be evaluated at character 5: `derived` has no value \
             (`nope` is not declared)"
        ),
        "{stderr}"
    );
}

#[test]
fn errors_and_listings_never_show_a_value_a_variable_was_built_from() {
    let tree = leaf(
        r#"[vars]
secret = "${env.BATFILES_TEST_SUFFIX}"
derived = "${secret}-tail"
missing = "${secret}${nope}"

[[actions]]
type = "create-dir"
dest = "~/never"
when = "derived"

[[actions]]
type = "create-dir"
dest = "~/never-either"
when = "missing"
"#,
    );
    let assertion = tree
        .batfiles()
        .args(["sync", "-vv"])
        .env(SUFFIX, "s3cr3t")
        .assert()
        .success();
    let stderr = stderr_of(&assertion);
    assert!(!tree.home("never").exists(), "{stderr}");
    let warnings: Vec<&str> = stderr
        .lines()
        .filter(|line| line.contains("cannot be evaluated"))
        .collect();
    assert_eq!(warnings.len(), 2, "{stderr}");
    for warning in warnings {
        assert!(!warning.contains("s3cr3t"), "{warning}");
    }
    assert!(
        stderr.contains("missing = no value (batfiles.toml, template \"${secret}${nope}\""),
        "{stderr}"
    );
}

// Cycles

/// A leaf with one directory created first, `condition` gating a second, and a third after
/// both.
fn gated(vars: &str, condition: &str) -> Tree {
    leaf(&format!(
        r#"[vars]
{vars}

[[actions]]
type = "create-dir"
dest = "~/first"

[[actions]]
type = "create-dir"
dest = "~/second"
{condition}

[[actions]]
type = "create-dir"
dest = "~/later"
"#
    ))
}

/// Run `sync`, require it to fail with the cycle `chain`, and require that no action ran.
fn fails_on_cycle(tree: &Tree, args: &[&str], chain: &str) {
    fails_reading(
        tree,
        args,
        &format!("variables refer to each other in a cycle: {chain};"),
    );
}

/// Run `sync`, require it to fail with `message`, and require that no action ran.
fn fails_reading(tree: &Tree, args: &[&str], message: &str) {
    let assertion = tree
        .batfiles()
        .arg("sync")
        .args(args)
        .assert()
        .failure()
        .code(1);
    let stderr = stderr_of(&assertion);
    assert!(stderr.contains(message), "{stderr}");
    for dest in ["first", "second", "later"] {
        assert!(!tree.home(dest).exists(), "`{dest}` ran:\n{stderr}");
    }
}

#[test]
fn a_self_reference_a_when_reads_fails_the_command() {
    let tree = gated("path = \"${path}:x\"", "when = \"path != ''\"");
    fails_on_cycle(&tree, &[], "path -> path");
}

#[test]
fn a_cycle_an_unless_reads_through_vars_fails_the_command() {
    let tree = gated(
        "a = \"${b}\"\nb = \"${vars.a}\"",
        "unless = \"vars.a == 'x'\"",
    );
    fails_on_cycle(&tree, &[], "a -> b -> a");
}

#[test]
fn a_cycle_an_action_template_reads_fails_the_command() {
    let tree = leaf(
        r#"[vars]
a = "${b}"
b = "${c}"
c = "${a}"

[[actions]]
type = "create-dir"
dest = "~/${b}"

[[actions]]
type = "create-dir"
dest = "~/later"
"#,
    );
    fails_on_cycle(&tree, &[], "a -> b -> c -> a");
}

#[test]
fn a_cycle_nothing_reads_fails_every_command_before_any_action_runs() {
    let tree = gated("a = \"${b}\"\nb = \"${a}\"", "");
    fails_on_cycle(&tree, &[], "a -> b -> a");

    let assertion = tree
        .batfiles()
        .args(["vars", "list"])
        .assert()
        .failure()
        .code(1);
    let stderr = stderr_of(&assertion);
    assert!(stderr.contains("cycle: a -> b -> a;"), "{stderr}");
    assert!(stdout_of(&assertion).is_empty());

    fails_on_cycle(&tree, &["-vv"], "a -> b -> a");
}

#[test]
fn a_cycle_is_found_through_each_way_of_naming_a_variable() {
    for (vars, chain) in [
        ("a = \"${vars.a}\"", "a -> a"),
        ("a = \"${vars['a']}\"", "a -> a"),
        (
            "a = \"${vars['b']}\"\nb = \"${vars.c}\"\nc = \"${a}\"",
            "a -> b -> c -> a",
        ),
    ] {
        fails_on_cycle(&gated(vars, ""), &[], chain);
    }
}

#[test]
fn a_cycle_through_an_operand_that_is_never_evaluated_fails() {
    for operand in ["false && b", "true || b"] {
        let tree = gated(&format!("a = \"${{{operand}}}\"\nb = \"${{a}}\""), "");
        fails_on_cycle(&tree, &[], "a -> b -> a");
    }
}

#[test]
fn a_value_from_a_higher_layer_breaks_a_cycle() {
    let tree = gated("a = \"${b}\"\nb = \"${a}\"", "when = \"a == 'x'\"");
    let stderr = sync(&tree, &["--var", "b=x"]);
    assert!(tree.home("second").is_dir(), "{stderr}");
}

// The `vars` rule

/// Run `sync` over `tree` and require a load error quoting `quoted` at `position` in the text
/// `text`, a `what`.
fn refuses_vars(tree: &Tree, what: &str, text: &str, quoted: &str, position: &str) {
    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    let stderr = stderr_of(&assertion);
    let expected = format!(
        "{text:?} is not a valid {what}: `{quoted}` must name a variable: write `vars.<name>` \
         or `vars['<name>']`; `vars` cannot be indexed by an expression or used as a value at \
         {position}"
    );
    assert!(stderr.contains(&expected), "no `{expected}` in:\n{stderr}");
    for dest in ["first", "second", "later"] {
        assert!(!tree.home(dest).exists(), "`{dest}` ran:\n{stderr}");
    }
}

#[test]
fn vars_indexed_by_an_expression_is_refused_in_a_value_a_condition_and_a_field() {
    let value = gated("which = \"a\"\npick = \"x${vars[which]}\"", "");
    refuses_vars(&value, "template", "x${vars[which]}", "vars", "character 4");

    let condition = gated("which = \"a\"", "when = \"vars[which] == ''\"");
    refuses_vars(
        &condition,
        "condition",
        "vars[which] == ''",
        "vars",
        "character 1",
    );

    let field = leaf(
        r#"[vars]
which = "a"

[[actions]]
type = "create-dir"
dest = """~/first/${
  vars[0]}"""
"#,
    );
    refuses_vars(
        &field,
        "template",
        "~/first/${\n  vars[0]}",
        "vars[0]",
        "line 2, character 3",
    );
}

#[test]
fn vars_used_as_a_value_is_refused() {
    for (template, quoted_at) in [
        ("${[vars][0].b}", "character 4"),
        ("${ {'k': vars}['k'].b }", "character 10"),
        ("${vars}", "character 3"),
    ] {
        let tree = gated(&format!("pick = {template:?}"), "");
        refuses_vars(&tree, "template", template, "vars", quoted_at);
    }
}

/// The dict-literal rewrite of a computed read: `pick` names every candidate, so each is
/// evaluated before it, and a quoted name and a computed `env` index still work.
#[test]
fn naming_each_candidate_in_a_dictionary_replaces_a_computed_read() {
    let tree = gated(
        r#"pick = "${ {'a': vars.opt_a, 'b': vars['opt_b']}[which] }-${env[name]}"
which = "${vars.zz_which}"
zz_which = "b"
opt_a = "first-choice"
opt_b = "${vars['zz_b']}"
zz_b = "second-choice"
name = "BATFILES_TEST_SUFFIX""#,
        "when = \"pick == 'second-choice-x'\"",
    );
    let assertion = tree
        .batfiles()
        .arg("sync")
        .env(SUFFIX, "x")
        .assert()
        .success();
    assert!(tree.home("second").is_dir(), "{}", stderr_of(&assertion));
}

/// The self-reference in an index is a dependency, found before anything is evaluated, though
/// what it indexes cannot be indexed.
#[test]
fn an_index_into_what_cannot_be_indexed_is_still_read() {
    let tree = leaf("[vars]\na = \"${1[a]}\"\n");
    let assertion = tree
        .batfiles()
        .args(["vars", "list"])
        .assert()
        .failure()
        .code(1);
    let stderr = stderr_of(&assertion);
    assert!(
        stderr.contains("variables refer to each other in a cycle: a -> a;"),
        "{stderr}"
    );
    assert!(stdout_of(&assertion).is_empty());
}

/// `[vars]` lines where `v1` reads `v2` and so on, through `templates` templates, ending at a
/// literal. Each template applies `calls` method calls to what it reads, each nesting its
/// expression two levels deeper.
fn chain_of(templates: usize, calls: usize) -> String {
    let methods = ".trim()".repeat(calls);
    let mut vars: Vec<String> = (1..=templates)
        .map(|index| format!("v{index} = \"${{v{}{methods}}}\"", index + 1))
        .collect();
    vars.push(format!("v{} = \"end\"", templates + 1));
    vars.join("\n")
}

/// The most method calls a template's expression may nest, within the parser's limit.
const DEEPEST_CALLS: usize = 127;

/// A chain of 1,000 templates resolves: priming evaluates each after what it reads, so nothing
/// nests, and the binary runs it on its main thread, however small the platform makes that.
#[test]
fn a_chain_of_a_thousand_variables_resolves() {
    let tree = gated(&chain_of(1_000, 0), "when = \"v1 == 'end'\"");
    let stderr = sync(&tree, &[]);
    assert!(tree.home("second").is_dir(), "{stderr}");
}

/// A template nested as deeply as the parser allows evaluates on the binary's main thread.
#[test]
fn a_template_nested_to_the_parser_limit_resolves() {
    let tree = gated(&chain_of(1, DEEPEST_CALLS), "when = \"v1 == 'end'\"");
    let stderr = sync(&tree, &[]);
    assert!(tree.home("second").is_dir(), "{stderr}");
}

/// A template nested one level past the parser's limit is refused, so [`DEEPEST_CALLS`] is the
/// deepest a chain's templates can nest.
#[test]
fn a_template_nested_past_the_parser_limit_is_refused() {
    let tree = gated(&chain_of(1, DEEPEST_CALLS + 1), "");
    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    let stderr = stderr_of(&assertion);
    assert!(
        stderr.contains("expression is nested too deeply"),
        "{stderr}"
    );
}

// Dynamic variables

/// A leaf whose `fzf_ver` is built from a captured `fzf_tag`.
#[cfg(unix)]
fn built_from_a_capture(command: &str) -> Tree {
    leaf(&format!(
        r#"[vars]
fzf_ver = "${{fzf_tag.substring(1)}}"
fzf_tag = {{ command = "{command}" }}

[[actions]]
type = "create-dir"
dest = "~/fzf-${{fzf_ver}}"
"#
    ))
}

#[test]
#[cfg(unix)]
fn a_variable_built_from_a_captured_value_reads_what_was_captured() {
    let tree = built_from_a_capture("printf v0.65.2");
    let stderr = sync(&tree, &[]);
    assert!(tree.home("fzf-0.65.2").is_dir(), "{stderr}");
    // The cache's age depends on the time between the two commands.
    let listing = list(&tree, &[]);
    let lines: Vec<&str> = listing.lines().collect();
    assert_eq!(lines.len(), 2, "{listing}");
    assert!(
        lines[0].starts_with("fzf_tag = \"v0.65.2\" (batfiles.toml, cached "),
        "{listing}"
    );
    assert_eq!(
        lines[1],
        "fzf_ver = \"0.65.2\" (batfiles.toml, template \"${fzf_tag.substring(1)}\")"
    );
}

#[test]
#[cfg(unix)]
fn a_listing_without_refresh_shows_a_template_over_an_uncached_value_as_having_none() {
    let tree = built_from_a_capture("printf v0.65.2");
    assert_eq!(
        list(&tree, &["--no-refresh"]),
        "fzf_tag = no value (batfiles.toml, not cached)\n\
         fzf_ver = no value (batfiles.toml, template \"${fzf_tag.substring(1)}\", reads \
         `fzf_tag`: not cached)\n"
    );
}

#[test]
#[cfg(unix)]
fn a_failed_capture_with_nothing_cached_closes_unless() {
    let tree = leaf(
        r#"[vars]
has_op = { command = "exit 1" }

[[actions]]
type = "create-dir"
dest = "~/without-op"
unless = "has_op == 'yes'"
"#,
    );
    let stderr = sync(&tree, &[]);
    assert!(!tree.home("without-op").exists(), "{stderr}");
    assert!(
        stderr.contains("`has_op` has no value (command exited with status 1)"),
        "{stderr}"
    );
}

// Inclusions

/// A remote declaring `remote_vars` and creating `~/<dest>` under `condition`.
fn remote(remote_vars: &str, dest: &str, condition: &str) -> BareRepo {
    let origin = BareRepo::new();
    origin.publish(
        "batfiles.toml",
        &format!(
            r#"[vars]
{remote_vars}

[[actions]]
type = "create-dir"
dest = "~/{dest}"
{condition}
"#
        ),
        "a remote",
    );
    origin
}

/// A leaf declaring `leaf_vars` and including `origin` with `fields` on the inclusion and
/// `permissions` on the remote.
fn including(origin: &BareRepo, leaf_vars: &str, fields: &str, permissions: &str) -> Tree {
    let tree = Tree::new();
    tree.write_manifest(&format!(
        r#"[remotes.corporate]
type = "git"
url = "{{origin}}"
{permissions}

[vars]
{leaf_vars}

[[actions]]
type = "include-remote"
id = "corp"
remote = "corporate"
{fields}
"#
    ));
    tree.point_at_origin(origin);
    tree
}

#[test]
fn an_override_indexing_vars_by_an_expression_is_refused() {
    let origin = remote("", "remote", "");
    let tree = including(
        &origin,
        "which = \"a\"",
        "vars = { pick = \"${vars[which]}\" }",
        "",
    );
    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    let stderr = stderr_of(&assertion);
    assert!(
        stderr.contains(
            "\"${vars[which]}\" is not a valid template: `vars` must name a variable: write \
             `vars.<name>` or `vars['<name>']`; `vars` cannot be indexed by an expression or \
             used as a value at character 3"
        ),
        "{stderr}"
    );
    assert!(!tree.home("remote").exists(), "{stderr}");
}

/// A remote declaring `remote_vars` and creating `~/<dest>` for each of `dests`.
fn remote_creating(remote_vars: &str, dests: &[&str]) -> BareRepo {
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
fn an_inclusion_reads_its_override_and_inherits_what_the_leaf_built_from_its_own_value() {
    let origin = remote_creating(
        "label = \"team-${profile}\"",
        &["${profile}", "${email}", "${label}"],
    );
    let tree = including(
        &origin,
        "email = \"me@${profile}\"\nprofile = \"personal\"",
        "vars = { profile = \"work\" }",
        "",
    );
    let stderr = sync(&tree, &["-vv"]);
    assert!(tree.home("work").is_dir(), "{stderr}");
    assert!(tree.home("me@personal").is_dir(), "{stderr}");
    assert!(tree.home("team-work").is_dir(), "{stderr}");
    assert!(!tree.home("me@work").exists(), "{stderr}");
    assert!(
        stderr
            .contains("label   = \"team-work\" (batfiles.toml of include-remote `corp`, template"),
        "{stderr}"
    );
}

#[test]
fn a_leaf_template_needing_a_remote_name_keeps_its_failure_in_the_inclusion() {
    let origin = remote_creating(
        "team = \"platform\"",
        &["${team}", "${label}", "${greeting}"],
    );
    let tree = including(
        &origin,
        "greeting = \"hi-${team}\"\nlabel = \"team-${vars.team}\"",
        "",
        "",
    );
    let assertion = tree.batfiles().arg("sync").assert().failure().code(1);
    let stderr = stderr_of(&assertion);
    assert!(tree.home("platform").is_dir(), "{stderr}");
    assert!(tree.home("team-").is_dir(), "{stderr}");
    assert!(!tree.home("team-platform").exists(), "{stderr}");
    assert!(!tree.home("hi-platform").exists(), "{stderr}");
    assert!(
        stderr.contains(
            "dest \"~/${greeting}\" cannot be evaluated at character 5: `greeting` has no value \
             (`team` is not declared)"
        ),
        "{stderr}"
    );
}

#[test]
fn an_override_template_reads_the_leafs_value_of_its_own_name_and_the_environment() {
    let origin = remote("", "${profile}", "");
    let tree = including(
        &origin,
        "profile = \"personal\"",
        "vars = { profile = \"${profile}-corp-${env.BATFILES_TEST_SUFFIX}\" }",
        "",
    );
    let assertion = tree
        .batfiles()
        .args(["sync", "-vv"])
        .env(SUFFIX, "x")
        .assert()
        .success();
    let stderr = stderr_of(&assertion);
    assert!(tree.home("personal-corp-x").is_dir(), "{stderr}");
    assert!(
        stderr.contains(
            "profile = \"personal-corp-x\" (include-remote `corp`, template \
             \"${profile}-corp-${env.BATFILES_TEST_SUFFIX}\"; over batfiles.toml)"
        ),
        "{stderr}"
    );
}

#[test]
fn an_override_a_higher_layer_overrides_is_never_evaluated() {
    let origin = remote("", "${pick}", "");
    let tree = including(&origin, "", "vars = { pick = \"${nope}\" }", "");
    let stderr = sync(&tree, &["-vv", "--var", "pick=valid"]);
    assert!(tree.home("valid").is_dir(), "{stderr}");
    assert!(
        stderr.contains("pick = \"valid\" (--var; over include-remote `corp`)"),
        "{stderr}"
    );
    assert!(!stderr.contains("nope"), "{stderr}");
}

#[test]
fn an_override_that_is_not_a_template_is_a_load_error_naming_it() {
    let stderr = rejected(
        r#"[remotes.corporate]
type = "git"
url = "https://git.example.com/dotfiles.git"

[[actions]]
type = "include-remote"
remote = "corporate"
vars = { profile = "${" }
"#,
    );
    assert!(
        stderr.contains("action 1: `vars` value for `profile` \"${\" is not a valid template"),
        "{stderr}"
    );
}

/// A remote whose `[vars]` template reads `env`, deciding one directory.
fn remote_reading_env() -> BareRepo {
    remote(
        "team = \"${env.BATFILES_TEST_SUFFIX}\"",
        "team",
        "when = \"team == 'x'\"",
    )
}

#[test]
fn a_remotes_template_reads_env_only_with_permission() {
    let origin = remote_reading_env();
    let tree = including(&origin, "", "", "");
    let assertion = tree
        .batfiles()
        .arg("sync")
        .env(SUFFIX, "x")
        .assert()
        .success();
    let stderr = stderr_of(&assertion);
    assert!(!tree.home("team").exists(), "{stderr}");
    assert!(
        stderr.contains(
            "`team` has no value (reads `env`, which a template or expression in an included"
        ),
        "{stderr}"
    );

    let tree = including(&origin, "", "", "allow-env-templates = true");
    let assertion = tree
        .batfiles()
        .arg("sync")
        .env(SUFFIX, "x")
        .assert()
        .success();
    assert!(tree.home("team").is_dir(), "{}", stderr_of(&assertion));
}

#[test]
fn a_leaf_template_reading_env_works_inside_an_inclusion_without_permission() {
    let origin = remote("", "team", "when = \"team == 'x'\"");
    let tree = including(&origin, "team = \"${env.BATFILES_TEST_SUFFIX}\"", "", "");
    let assertion = tree
        .batfiles()
        .arg("sync")
        .env(SUFFIX, "x")
        .assert()
        .success();
    assert!(tree.home("team").is_dir(), "{}", stderr_of(&assertion));
}
