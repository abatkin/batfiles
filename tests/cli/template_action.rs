//! CLI tests for the `template` action: when it renders, what it installs and compares, which
//! files it refuses, and what its body can read and its errors may show. Inline fields are
//! covered in `templates.rs`.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::support::*;

/// A value only a body reads, which no output may show.
const SECRET: &str = "hunter2-secret";

/// One `template` of `t.tmpl` to `~/out`, with the ID `out` and `fields` added.
fn template(fields: &str) -> String {
    format!(
        "[[actions]]\ntype = \"template\"\nid = \"out\"\nsource = \"t.tmpl\"\ndest = \"~/out\"\n\
         {fields}\n"
    )
}

/// A leaf holding `manifest` and a template `body`.
fn leaf(manifest: &str, body: &str) -> Tree {
    let tree = Tree::new();
    tree.write_manifest(manifest);
    tree.repo_file("t.tmpl", body);
    tree
}

fn read(tree: &Tree, name: &str) -> String {
    fs::read_to_string(tree.home(name)).unwrap_or_else(|error| panic!("`{name}`: {error}"))
}

/// What `body` renders to in a leaf declaring `declarations`.
fn rendered(declarations: &str, body: &str) -> String {
    let tree = leaf(&format!("{declarations}\n{}", template("")), body);
    ok(&tree, &["sync"]);
    read(&tree, "out")
}

/// The file's modification time after setting it to a moment no run would.
fn age(path: &Path) -> SystemTime {
    let then = SystemTime::now() - Duration::from_secs(3600);
    let file = fs::File::options()
        .write(true)
        .open(path)
        .expect("the file");
    file.set_modified(then).expect("an old timestamp");
    modified(path)
}

fn modified(path: &Path) -> SystemTime {
    fs::metadata(path)
        .and_then(|found| found.modified())
        .expect("a timestamp")
}

fn has_succeeded(tree: &Tree) -> bool {
    runs_toml(tree).exists() && runs_document(tree).contains("success-generation")
}

/// Everything a run could have left in the home or in `runs.toml`.
fn traces(tree: &Tree) -> (Vec<String>, Option<String>) {
    let runs = fs::read_to_string(runs_toml(tree)).ok();
    (snapshot(&tree.path("home")), runs)
}

#[test]
fn a_missing_trigger_seeds_a_vacant_destination_and_keeps_an_edited_one() {
    for trigger in ["", "trigger = \"missing\""] {
        let tree = leaf(&template(trigger), "${1 + 1}\n");
        let stderr = ok(&tree, &["sync"]);
        assert!(stderr.contains("rendered "), "{stderr}");
        assert_eq!(read(&tree, "out"), "2\n");

        fs::write(tree.home("out"), "mine\n").expect("the user's edit");
        for args in [&["sync", "-v"][..], &["apply-action", "--id", "out", "-v"]] {
            let stderr = ok(&tree, args);
            assert!(stderr.contains("kept "), "{stderr}");
            assert_eq!(read(&tree, "out"), "mine\n");
        }
        assert!(backups_of(&tree.home("out")).is_empty());

        let stderr = ok(&tree, &["sync", "--refresh-content"]);
        assert!(stderr.contains("refreshed "), "{stderr}");
        assert_eq!(read(&tree, "out"), "2\n");
        let backup = backup_of(&tree.home("out"));
        assert_eq!(fs::read_to_string(backup).expect("the backup"), "mine\n");

        fs::remove_file(tree.home("out")).expect("the seed");
        ok(&tree, &["sync"]);
        assert_eq!(read(&tree, "out"), "2\n", "a deleted seed is regenerated");
    }
}

#[test]
fn an_always_trigger_replaces_what_differs_and_leaves_a_match_alone() {
    let follower = "[[actions]]\ntype = \"copy\"\nid = \"follower\"\nsource = \"seed\"\n\
                    dest = \"~/followed\"\ntrigger = { after = \"out\" }\n";
    let tree = leaf(
        &format!(
            "[vars]\nname = \"a\"\n\n{}{follower}",
            template("trigger = \"always\"")
        ),
        "name = ${name}\n",
    );
    tree.repo_file("seed", "followed\n");
    // Whether the follower ran: it installs its file wherever it finds none.
    let followed = |args: &[&str]| {
        let _ = fs::remove_file(tree.home("followed"));
        let stderr = ok(&tree, args);
        (tree.home("followed").exists(), stderr)
    };
    assert!(followed(&["sync"]).0);

    let before = age(&tree.home("out"));
    let (ran, stderr) = followed(&["sync", "-v"]);
    assert!(!ran, "a match is not a change:\n{stderr}");
    assert!(stderr.contains("unchanged "), "{stderr}");
    assert_eq!(modified(&tree.home("out")), before);
    assert!(backups_of(&tree.home("out")).is_empty());

    assert!(followed(&["sync", "--var", "name=b"]).0);
    assert_eq!(read(&tree, "out"), "name = b\n");
    assert_eq!(backups_of(&tree.home("out")).len(), 1);
    assert!(!followed(&["sync", "--var", "name=b"]).0, "it ran twice");
    assert_eq!(backups_of(&tree.home("out")).len(), 1);
}

#[test]
fn an_action_that_is_not_due_checks_nothing() {
    let tree = leaf(&template("trigger = \"once\""), "x");
    ok(&tree, &["sync"]);
    fs::remove_file(tree.path("repo/t.tmpl")).expect("the source");
    let stderr = ok(&tree, &["sync", "-v", "--refresh-content"]);
    assert!(stderr.contains("not run: already ran"), "{stderr}");
}

#[test]
fn a_kept_destination_needs_a_readable_source_but_not_a_valid_body() {
    for (fields, args) in [
        ("", &["sync", "-v"][..]),
        ("", &["sync", "-v", "--dry-run"]),
        ("trigger = \"once\"", &["sync", "-v", "--no-overwrite"]),
    ] {
        let tree = leaf(&template(fields), "{% if %}");
        fs::write(tree.path("repo/t.tmpl"), b"{% if %}\xff").expect("a broken body");
        fs::write(tree.home("out"), "mine").expect("an occupied destination");
        let stderr = ok(&tree, args);
        let kept = ["kept ", "would keep "]
            .iter()
            .any(|said| stderr.contains(said));
        assert!(kept, "{stderr}");
        assert_eq!(read(&tree, "out"), "mine");
        assert!(!has_succeeded(&tree), "keeping it uncompared is no success");

        fs::remove_file(tree.path("repo/t.tmpl")).expect("the source");
        assert!(fails(&tree, args).contains("no such file"), "{args:?}");
        fs::create_dir(tree.path("repo/t.tmpl")).expect("a directory");
        assert!(
            fails(&tree, args).contains("it is not a regular file"),
            "{args:?}"
        );
    }
}

#[test]
fn a_match_satisfies_once_and_a_refusal_does_not() {
    let tree = leaf(&template("trigger = \"once\""), "x");
    fs::write(tree.home("out"), "mine").expect("an occupied destination");
    let assertion = tree
        .batfiles()
        .args(["sync", "--interactive"])
        .write_stdin("s\n")
        .assert()
        .success();
    assert!(stderr_of(&assertion).contains("skipped "));
    assert_eq!(entries(&tree.path("home")), ["out"], "staging was left");
    assert!(!has_succeeded(&tree));

    fs::write(tree.home("out"), "x").expect("a matching destination");
    let stderr = ok(&tree, &["sync", "-v"]);
    assert!(stderr.contains("unchanged "), "{stderr}");
    assert!(has_succeeded(&tree));
    assert!(!runs_document(&tree).contains("last-changed"));
}

#[test]
fn a_dry_run_tells_an_install_from_a_match_a_replacement_and_an_error() {
    let manifest = template("trigger = \"always\"");
    let tree = leaf(&manifest, "${'x'}");
    let dry = |args: &[&str]| {
        let before = traces(&tree);
        let assertion = tree
            .batfiles()
            .args(["sync", "--dry-run", "-v"])
            .args(args)
            .assert();
        assert_eq!(traces(&tree), before, "{args:?}");
        assertion
    };
    assert!(stderr_of(&dry(&[]).success()).contains("would render "));

    fs::write(tree.home("out"), "x").expect("a match");
    let stderr = stderr_of(&dry(&[]).success());
    assert!(stderr.contains("unchanged "), "{stderr}");
    assert!(!stderr.contains("would "), "{stderr}");

    fs::write(tree.home("out"), "y").expect("a difference");
    let stderr = stderr_of(&dry(&[]).success());
    assert!(stderr.contains("would back up "), "{stderr}");
    assert!(stderr.contains("would refresh "), "{stderr}");
    let stderr = stderr_of(&dry(&["--no-overwrite"]).success());
    assert!(stderr.contains("would keep "), "{stderr}");

    tree.repo_file("t.tmpl", "\n${nope}");
    let stderr = stderr_of(&dry(&[]).code(1));
    assert!(
        stderr.contains("cannot be rendered at line 2, column 3"),
        "{stderr}"
    );
    fs::remove_file(tree.home("out")).expect("the destination");
    dry(&[]).code(1);
}

#[test]
fn no_output_shows_what_a_body_rendered() {
    let tree = leaf(&template("trigger = \"always\""), "MARKER ${env.TOKEN}");
    let mut said = String::new();
    let mut run = |args: &[&str], answer: &'static str| {
        let assertion = tree
            .batfiles()
            .env("TOKEN", SECRET)
            .args(args)
            .write_stdin(answer)
            .assert()
            .success();
        said.push_str(&stderr_of(&assertion));
        said.push_str(&stdout_of(&assertion));
    };
    run(&["sync", "-vvv", "--dry-run"], "");
    run(&["sync", "-vvv"], "");
    run(&["sync", "-vvv"], "");
    fs::write(tree.home("out"), "MARKER other").expect("a difference");
    run(&["sync", "-vvv", "--dry-run"], "");
    run(&["sync", "-vvv", "--interactive"], "b\n");
    assert_eq!(read(&tree, "out"), format!("MARKER {SECRET}"));
    assert!(said.contains("back up and replace (b)"), "{said}");
    assert!(!said.contains(SECRET) && !said.contains("MARKER"), "{said}");
}

/// Rendered text may be private, so none is on disk before the user agrees to install it.
#[test]
fn nothing_is_staged_while_the_prompt_waits() {
    use std::io::{Read as _, Write as _};
    use std::process::{Command, Stdio};

    let tree = leaf(&template("trigger = \"always\""), "${env.TOKEN}");
    fs::write(tree.home("out"), "mine").expect("a destination");
    let mut child = Command::new(assert_cmd::cargo::cargo_bin("batfiles"))
        .args(["sync", "--interactive"])
        .env("TOKEN", SECRET)
        .env("BATFILES_HOME", tree.path("home"))
        .env("BATFILES_DIR", tree.path("repo"))
        .env("BATFILES_CONFIG_DIR", tree.path("config"))
        .env("BATFILES_CACHE_DIR", tree.path("cache"))
        .env("BATFILES_STATE_DIR", tree.path("state"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("batfiles starts");
    let mut stderr = child.stderr.take().expect("a piped standard error");
    let mut said = Vec::new();
    let mut byte = [0_u8; 1];
    while !said.ends_with(b"skip (s)? [b]") {
        let read = stderr.read(&mut byte).expect("standard error");
        assert_ne!(read, 0, "no prompt: {}", String::from_utf8_lossy(&said));
        said.push(byte[0]);
    }
    let waiting = entries(&tree.path("home"));

    let mut stdin = child.stdin.take().expect("a piped standard input");
    stdin.write_all(b"s\n").expect("the answer");
    stderr.read_to_end(&mut said).expect("the rest");
    assert!(child.wait().expect("batfiles exits").success());
    assert_eq!(waiting, ["out"], "something was staged");
    assert_eq!(entries(&tree.path("home")), ["out"]);
    assert_eq!(read(&tree, "out"), "mine");
}

#[test]
fn a_failed_render_leaves_everything_as_it_was() {
    let loops = "{% for x in [0,1,2,3,4,5,6,7,8,9] %}".repeat(5);
    let iterations = format!("{loops}{}", "{% endfor %}".repeat(5));
    let output = format!("{}${{'x'}}", "x".repeat(16 * 1024 * 1024));
    for (body, expected) in [
        ("a\n b ${nope}", "cannot be rendered at line 2, column 6"),
        ("a\n{% if true %}", "is not a valid template at line 2, "),
        (iterations.as_str(), "100,000 loop"),
        (output.as_str(), "16 MiB"),
    ] {
        for occupied in [false, true] {
            let manifest = template("trigger = \"once\"").replace("~/out", "~/deep/out");
            let tree = leaf(&manifest, body);
            if occupied {
                fs::create_dir(tree.home("deep")).expect("a parent");
                fs::write(tree.home("deep/out"), "mine").expect("a destination");
            }
            let before = snapshot(&tree.path("home"));
            let stderr = fails(&tree, &["sync"]);
            assert!(stderr.contains(expected), "{stderr}");
            assert!(
                stderr.contains(&display(&tree.path("repo/t.tmpl"))),
                "{stderr}"
            );
            assert_eq!(snapshot(&tree.path("home")), before);
            assert!(!has_succeeded(&tree));
        }
    }
}

#[test]
fn errors_place_a_failure_without_showing_what_surrounds_or_feeds_it() {
    for (body, expected) in [
        // A syntax error may quote the expression or directive it is about.
        ("MARKER\n  ${1 +} MARKER", "at line 2, column "),
        (
            "MARKER\n{% elif 'quoted' %} MARKER",
            "at line 2, column 1: ",
        ),
        ("MARKER ${1 + env.TOKEN}", "at line 1, column "),
        ("MARKER ${data[env.TOKEN]}", "at line 1, column "),
        (
            "MARKER ${env.TOKEN}{% for x in env.TOKEN %}{% endfor %}",
            "at line 1, column ",
        ),
    ] {
        let tree = leaf(&template("trigger = \"always\""), body);
        fs::write(tree.home("out"), "mine").expect("a destination");
        let assertion = tree
            .batfiles()
            .env("TOKEN", SECRET)
            .args(["sync", "-vv"])
            .assert()
            .code(1);
        let said = stderr_of(&assertion) + &stdout_of(&assertion);
        assert!(said.contains(expected), "{body}\n{said}");
        for hidden in [SECRET, "MARKER", " | ", "^"] {
            assert!(!said.contains(hidden), "{body}\n{said}");
        }
        assert_eq!(entries(&tree.path("home")), ["out"]);
        assert_eq!(read(&tree, "out"), "mine");
    }
}

#[test]
fn a_destination_that_is_its_own_source_is_refused() {
    let same = "they are the same file";
    let tree = leaf(&template("trigger = \"always\""), "x");
    let source = tree.path("repo/t.tmpl");
    let refused = |dest: &Path, expected: &str| {
        let manifest = template("trigger = \"always\"").replace("~/out", &written(dest));
        tree.write_manifest(&manifest);
        for args in [&["sync"][..], &["sync", "--dry-run"]] {
            let stderr = fails(&tree, args);
            assert!(stderr.contains(expected), "{stderr}");
        }
        assert_eq!(fs::read_to_string(&source).expect("the source"), "x");
        assert_eq!(entries(&tree.path("repo")), ["batfiles.toml", "t.tmpl"]);
    };
    refused(&source, same);
    refused(&tree.path("repo"), "is inside it");
    refused(&source.join("child"), "which is inside it");

    fs::hard_link(&source, tree.home("hard")).expect("a hard link");
    refused(&tree.home("hard"), same);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&source, tree.home("link")).expect("a link");
        refused(&tree.home("link"), same);
        std::os::unix::fs::symlink(tree.path("repo"), tree.home("alias")).expect("an alias");
        refused(&tree.home("alias/t.tmpl"), same);
    }
}

/// A link back to the source is only refused where it would be replaced.
#[test]
#[cfg(unix)]
fn a_kept_link_to_the_source_is_not_refused() {
    for (fields, args) in [
        ("", &["sync"][..]),
        ("trigger = \"always\"", &["sync", "--no-overwrite"]),
    ] {
        let tree = leaf(&template(fields), "x");
        std::os::unix::fs::symlink(tree.path("repo/t.tmpl"), tree.home("out")).expect("a link");
        ok(&tree, args);
        assert!(tree.home("out").is_symlink());
    }
}

#[test]
fn text_is_utf_8_and_nothing_is_added_to_it() {
    let bytes = |body: &[u8]| {
        let tree = leaf(&template(""), "");
        fs::write(tree.path("repo/t.tmpl"), body).expect("a body");
        ok(&tree, &["sync"]);
        fs::read(tree.home("out")).expect("the rendered file")
    };
    assert_eq!(bytes(b""), b"");
    assert_eq!(bytes(b"{% if false %}\nx\n{% endif %}\n"), b"");
    assert_eq!(bytes(b"a\r\nb"), b"a\r\nb");
    assert_eq!(
        bytes(b"\xef\xbb\xbf{% if true %}\r\n${1}\r\n{% endif %}"),
        b"\xef\xbb\xbf1\r\n"
    );

    let tree = leaf(&template(""), "");
    fs::write(tree.path("repo/t.tmpl"), b"MARKER\xff").expect("a body");
    let stderr = fails(&tree, &["sync"]);
    assert!(
        stderr.contains("it is not UTF-8 text, from byte offset 6"),
        "{stderr}"
    );
    assert!(!stderr.contains("MARKER"), "{stderr}");
    assert!(entries(&tree.path("home")).is_empty());
}

#[test]
fn a_mode_is_four_octal_digits_in_quotes() {
    for mode in ["\"755\"", "\"1755\"", "\"0788\"", "755", "0o755", "true"] {
        let stderr = rejected(&template(&format!("mode = {mode}")));
        assert!(
            stderr.contains("four octal digits in quotes"),
            "{mode}: {stderr}"
        );
    }
}

#[test]
fn a_body_has_blocks_escapes_and_comments() {
    let declarations = r#"[vars]
work = "yes"
x = "outer"
broken = "${nope}"

[data]
models = ["model-a", "model-b"]
hosts = { b = "2", a = "1" }
nested = { inner = { key = "deep" } }
"#;
    for (body, expected) in [
        (
            "{% for i, model in data.models %}\nmodel.${i} = ${model}\n{% endfor %}\n",
            "model.0 = model-a\nmodel.1 = model-b\n",
        ),
        (
            "{% if work %}on{% elif broken %}?{% else %}off{% endif %}",
            "on",
        ),
        (
            "{% if vars.unset %}${broken}{% else %}ok{% endif %}${false && broken}",
            "okfalse",
        ),
        ("${data.nested['inner']['key']}", "deep"),
        (
            "{% for name, port in data.hosts %}${name}=${port};{% endfor %}",
            "a=1;b=2;",
        ),
        ("$${x} {%% x %} {## x #} $x", "${x} {% x %} {# x #} $x"),
        ("a{# gone #}b\r\n  {# gone #}\r\nc", "ab\r\nc"),
        ("{% if work %}\r\none\r\n{% endif %}\r\nend", "one\r\nend"),
        (
            "${x}{% for x in ['in'] %} ${x} {% endfor %}${x}",
            "outer in outer",
        ),
    ] {
        assert_eq!(rendered(declarations, body), expected, "{body}");
    }
}

/// The deepest nesting accepted, rendered on the program's own main thread.
#[test]
fn blocks_nest_to_the_documented_depth() {
    let nested = |depth: usize| {
        format!(
            "{}x{}",
            "{% for x in [1] %}".repeat(depth),
            "{% endfor %}".repeat(depth)
        )
    };
    assert_eq!(rendered("", &nested(256)), "x");
    let tree = leaf(&template(""), &nested(257));
    assert!(fails(&tree, &["sync"]).contains("block nesting exceeds 256 levels"));
}

#[test]
fn a_variable_selects_the_list_a_body_writes() {
    let tree = leaf(
        &format!(
            "[vars]\nMODEL_PROFILE = \"standard\"\n\n[data.models]\nlightweight = [\"a\"]\n\
             standard = [\"a\", \"b\"]\n\n{}",
            template("trigger = \"always\"")
        ),
        "{% for model in data.models[MODEL_PROFILE] %}${model};{% endfor %}",
    );
    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "out"), "a;b;");
    ok(&tree, &["sync", "--var", "MODEL_PROFILE=lightweight"]);
    assert_eq!(read(&tree, "out"), "a;");

    tree.write_machine_data("models.standard = [\"mine\"]\n");
    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "out"), "mine;");
    // The whole `models` table was replaced, so no `lightweight` is left.
    let stderr = fails(&tree, &["sync", "--var", "MODEL_PROFILE=lightweight"]);
    assert!(!stderr.contains("lightweight"), "{stderr}");
    assert_eq!(read(&tree, "out"), "mine;");
}

#[test]
fn a_leaf_action_lends_its_whole_scope_to_a_remote_template() {
    let body = "${data.name} ${profile} ${env.TOKEN}\n";
    let origin = BareRepo::new();
    origin.publish("dir/t.tmpl", body, "a template");
    let server = Server::new(&[
        ("/t.tmpl", Reply::Body(body)),
        (
            "/t.tar.gz",
            Reply::Bytes(tarball(&[Member::File("dir/t.tmpl", 0o644, body)])),
        ),
    ]);
    let sources = [
        "\"@git/dir/t.tmpl\"",
        "{ remote = \"git\", path = \"dir/t.tmpl\" }",
        "\"@file\"",
        "{ remote = \"file\" }",
        "\"@archive/dir/t.tmpl\"",
        "{ remote = \"archive\", path = \"dir/t.tmpl\" }",
    ];
    let actions: String = sources
        .iter()
        .enumerate()
        .map(|(index, source)| {
            format!("[[actions]]\ntype = \"template\"\nsource = {source}\ndest = \"~/{index}\"\n\n")
        })
        .collect();
    let tree = Tree::new();
    tree.write_manifest(&format!(
        "[vars]\nprofile = \"leaf\"\n\n[data]\nname = \"default\"\n\n\
         [remotes.git]\ntype = \"git\"\nurl = \"{{origin}}\"\n\n\
         [remotes.file]\ntype = \"file\"\nurl = \"{{server}}/t.tmpl\"\n\n\
         [remotes.archive]\ntype = \"archive\"\nurl = \"{{server}}/t.tar.gz\"\n\n{actions}"
    ));
    tree.point_at_origin(&origin);
    tree.point_at(&server);
    tree.write_machine_data("name = \"machine\"\n");
    tree.batfiles()
        .env("TOKEN", SECRET)
        .arg("sync")
        .assert()
        .success();
    for (index, source) in sources.iter().enumerate() {
        assert_eq!(
            read(&tree, &index.to_string()),
            format!("machine leaf {SECRET}\n"),
            "{source}"
        );
    }
}

/// A leaf including, once for each of `inclusions`, a remote whose one template has `body`.
fn including(remote: &str, body: &str, inclusions: &[&str]) -> (BareRepo, Tree) {
    let origin = BareRepo::new();
    origin.publish("t.tmpl", body, "a template");
    origin.publish("batfiles.toml", INCLUDED, "the manifest");
    let inclusions: String = inclusions
        .iter()
        .map(|fields| {
            format!("[[actions]]\ntype = \"include-remote\"\nremote = \"corp\"\n{fields}\n")
        })
        .collect();
    let tree = Tree::new();
    tree.write_manifest(&format!(
        "[data]\nmodels = [\"leaf\"]\nprivate = \"{SECRET}\"\n\n\
         [remotes.corp]\ntype = \"git\"\nurl = \"{{origin}}\"\n{remote}\n\n{inclusions}"
    ));
    tree.point_at_origin(&origin);
    (origin, tree)
}

const INCLUDED: &str = r#"[vars]
at = "default"

[data]
models = ["remote-a", "remote-b"]

[[actions]]
type = "template"
id = "t"
source = "t.tmpl"
dest = "~/${at}"
"#;

#[test]
fn an_included_template_reads_its_inclusions_scope() {
    let body = "${at}:{% for m in data.models %}${m},{% endfor %}";
    let alone = leaf(INCLUDED, body);
    ok(&alone, &["sync"]);
    assert_eq!(read(&alone, "default"), "default:remote-a,remote-b,");

    let (_origin, tree) = including(
        "",
        body,
        &[
            "",
            "vars = { at = \"literal\" }\ndata = { models = [\"x\"] }",
            "vars = { at = \"passed\" }\npass-data = [\"models\"]",
        ],
    );
    tree.write_machine_data("models = [\"machine\"]\n");
    ok(&tree, &["sync"]);
    assert_eq!(read(&tree, "default"), "default:remote-a,remote-b,");
    assert_eq!(read(&tree, "literal"), "literal:x,");
    assert_eq!(read(&tree, "passed"), "passed:machine,");

    let (_origin, tree) = including("", "${data.private}", &[""]);
    let stderr = fails(&tree, &["sync"]);
    assert!(stderr.contains("cannot be rendered at line 1"), "{stderr}");
    assert!(!stderr.contains(SECRET), "{stderr}");
    assert!(entries(&tree.path("home")).is_empty());
}

#[test]
fn an_included_template_reads_the_environment_only_by_permission() {
    let sync = |remote: &str, body: &str| {
        let (origin, tree) = including(remote, body, &[""]);
        let assertion = tree.batfiles().env("TOKEN", SECRET).arg("sync").assert();
        (origin, tree, assertion)
    };
    for body in [
        "${env.TOKEN}",
        "{% if env.TOKEN == 'x' %}{% endif %}",
        "{% for x in [env.TOKEN] %}${x}{% endfor %}",
        "{% for e in [env] %}${e.TOKEN}{% endfor %}",
    ] {
        let (_origin, tree, assertion) = sync("", body);
        let stderr = stderr_of(&assertion.code(1));
        assert!(stderr.contains("allow-env-templates = true"), "{stderr}");
        assert!(!stderr.contains(SECRET), "{stderr}");
        assert!(entries(&tree.path("home")).is_empty());

        sync("allow-env-templates = true", body).2.success();
    }
    let skipped = "{% if false %}${env.TOKEN}{% endif %}${false && env.TOKEN}";
    let (_origin, tree, assertion) = sync("", skipped);
    assertion.success();
    assert_eq!(read(&tree, "default"), "false");
}

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    use super::*;

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path)
            .expect("a file")
            .permissions()
            .mode()
            & 0o7777
    }

    fn chmod(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("a mode");
    }

    /// Run `sync` under `umask`.
    fn sync_under(tree: &Tree, umask: &str) {
        let program = display(&assert_cmd::cargo::cargo_bin("batfiles"));
        tree.batfiles_through("sh")
            .args(["-c", &format!("umask {umask}; exec \"$0\" sync"), &program])
            .assert()
            .success();
    }

    #[test]
    fn a_new_file_gets_the_umasks_permissions_and_not_the_sources() {
        for (umask, expected) in [("022", 0o644), ("077", 0o600), ("002", 0o664)] {
            let tree = leaf(&template(""), "x");
            chmod(&tree.path("repo/t.tmpl"), 0o755);
            sync_under(&tree, umask);
            assert_eq!(mode(&tree.home("out")), expected, "{umask}");
            assert_eq!(entries(&tree.path("home")), ["out"]);
        }
    }

    #[test]
    fn a_replaced_file_keeps_its_permissions() {
        let tree = leaf(&template("trigger = \"always\""), "x");
        fs::write(tree.home("out"), "mine").expect("a destination");
        chmod(&tree.home("out"), 0o640);
        ok(&tree, &["sync"]);
        assert_eq!(read(&tree, "out"), "x");
        assert_eq!(mode(&tree.home("out")), 0o640);
        assert_eq!(mode(&backup_of(&tree.home("out"))), 0o640);
    }

    #[test]
    fn a_replaced_files_special_bits_stay_with_its_backup() {
        let tree = leaf(&template("trigger = \"always\""), "x");
        fs::write(tree.home("out"), "mine").expect("a destination");
        chmod(&tree.home("out"), 0o4755);
        ok(&tree, &["sync"]);
        assert_eq!(mode(&tree.home("out")), 0o755);
        assert_eq!(mode(&backup_of(&tree.home("out"))), 0o4755);
    }

    #[test]
    fn a_declared_mode_is_exact_and_a_different_one_is_a_difference() {
        let tree = leaf(&template("trigger = \"always\"\nmode = \"0755\""), "x");
        sync_under(&tree, "077");
        assert_eq!(mode(&tree.home("out")), 0o755);

        ok(&tree, &["sync"]);
        assert!(backups_of(&tree.home("out")).is_empty());
        chmod(&tree.home("out"), 0o600);
        let stderr = ok(&tree, &["sync", "--dry-run"]);
        assert!(stderr.contains("would refresh "), "{stderr}");
        ok(&tree, &["sync", "--no-overwrite"]);
        assert_eq!(mode(&tree.home("out")), 0o600);
        ok(&tree, &["sync"]);
        assert_eq!(mode(&tree.home("out")), 0o755);
        assert_eq!(mode(&backup_of(&tree.home("out"))), 0o600);

        let seeded = leaf(&template("mode = \"0600\""), "x");
        fs::write(seeded.home("out"), "x").expect("a kept seed");
        chmod(&seeded.home("out"), 0o644);
        ok(&seeded, &["sync"]);
        assert_eq!(mode(&seeded.home("out")), 0o644);
    }

    #[test]
    fn a_destination_symlink_is_replaced_and_never_written_through() {
        let tree = leaf(&template("trigger = \"always\""), "x");
        let repository = tree.repo_file("other", "theirs");
        let outside = tree.path("outside");
        fs::write(&outside, "private").expect("a file outside");
        for (target, backups) in [(&repository, 0), (&outside, 1)] {
            let _ = fs::remove_file(tree.home("out"));
            symlink(target, tree.home("out")).expect("a link");
            let before = fs::read(target).expect("the target");
            ok(&tree, &["sync"]);
            assert!(!tree.home("out").is_symlink());
            assert_eq!(read(&tree, "out"), "x");
            assert_eq!(fs::read(target).expect("the target"), before);
            assert_eq!(backups_of(&tree.home("out")).len(), backups);
        }
    }

    #[test]
    fn a_source_may_be_a_link_and_a_fifo_is_refused_without_waiting_for_it() {
        let tree = leaf(&template(""), "x");
        fs::rename(tree.path("repo/t.tmpl"), tree.path("repo/real")).expect("a rename");
        symlink("real", tree.path("repo/t.tmpl")).expect("a link");
        ok(&tree, &["sync"]);
        assert_eq!(read(&tree, "out"), "x");

        fs::remove_file(tree.path("repo/t.tmpl")).expect("the link");
        let made = std::process::Command::new("mkfifo")
            .arg(tree.path("repo/t.tmpl"))
            .status()
            .expect("mkfifo runs");
        assert!(made.success());
        assert!(fails(&tree, &["sync"]).contains("it is not a regular file"));
    }

    #[test]
    fn a_mode_its_owner_cannot_read_fails_a_comparison_that_reads_it() {
        let tree = leaf(&template("trigger = \"always\"\nmode = \"0200\""), "x");
        ok(&tree, &["sync"]);
        assert_eq!(mode(&tree.home("out")), 0o200);
        // Skip if this user can bypass the file's permissions.
        if fs::File::open(tree.home("out")).is_ok() {
            return;
        }
        let stderr = fails(&tree, &["sync"]);
        assert!(stderr.contains("could not read "), "{stderr}");
        assert!(backups_of(&tree.home("out")).is_empty());

        // A different length is a difference without reading the file.
        tree.repo_file("t.tmpl", "longer");
        ok(&tree, &["sync"]);
        assert_eq!(mode(&tree.home("out")), 0o200);
        assert_eq!(backups_of(&tree.home("out")).len(), 1);
    }

    #[test]
    fn an_occupied_staging_path_is_left_alone() {
        let tree = leaf(&template(""), "x");
        let staging = tree.home("out.batfiles-incomplete");
        fs::write(&staging, "someone's").expect("a file in the way");
        let stderr = fails(&tree, &["sync"]);
        assert!(stderr.contains(&display(&staging)), "{stderr}");
        assert_eq!(entries(&tree.path("home")), ["out.batfiles-incomplete"]);
        assert_eq!(fs::read_to_string(&staging).expect("kept"), "someone's");
    }
}
