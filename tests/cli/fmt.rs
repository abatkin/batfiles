//! CLI tests for `fmt`: what each mode writes, prints, and exits with, that nothing in the manifest
//! is executed or evaluated, and what happens to the file it replaces.

use std::fs;
use std::path::Path;

use batfiles_format::Document;

use crate::support::*;

/// A manifest that is not formatted, and the same one formatted.
const UNFORMATTED: &str = "[vars]\na:   1\nlonger: 2\n";
const FORMATTED: &str = "[vars]\na:      1\nlonger: 2\n";

/// The flags of every mode, in place first.
const MODES: [&[&str]; 3] = [&[], &["--check"], &["--dry-run"]];

fn leaf(manifest: &str) -> Tree {
    let tree = Tree::new();
    tree.write_manifest(manifest);
    tree
}

fn text(path: &Path) -> String {
    fs::read_to_string(path).expect("a manifest")
}

/// The exit status and standard error of `fmt` with `args`, with the leaf manifest named
/// `MANIFEST`. It never prints to standard output.
fn fmt(tree: &Tree, args: &[&str]) -> (i32, String) {
    let assertion = tree.batfiles().arg("fmt").args(args).assert();
    assert_eq!(stdout_of(&assertion), "", "fmt {args:?}");
    let code = assertion.get_output().status.code().expect("an exit code");
    let stderr = stderr_of(&assertion).replace(&display(&tree.manifest()), "MANIFEST");
    (code, stderr)
}

fn said(code: i32, stderr: &str) -> (i32, String) {
    (code, stderr.to_owned())
}

#[test]
fn each_mode_reports_a_manifest_that_is_not_formatted() {
    let would = "would format MANIFEST\n";
    let not = "error: MANIFEST is not formatted\n";
    for (args, code, stderr, quiet) in [
        (MODES[0], 0, "formatted MANIFEST\n", ""),
        (MODES[1], 1, not, not),
        (MODES[2], 0, would, ""),
    ] {
        for (option, stderr) in [(None, stderr), (Some("--quiet"), quiet)] {
            let tree = leaf(UNFORMATTED);
            let args: Vec<&str> = args.iter().copied().chain(option).collect();
            assert_eq!(fmt(&tree, &args), said(code, stderr), "fmt {args:?}");
            let expected = match args.first() {
                None | Some(&"--quiet") => FORMATTED,
                _ => UNFORMATTED,
            };
            assert_eq!(text(&tree.manifest()), expected, "fmt {args:?}");
            assert_eq!(entries(&tree.path("repo")), ["batfiles.conf"]);
        }
    }
}

#[test]
fn each_mode_leaves_a_formatted_manifest_alone() {
    let tree = leaf(UNFORMATTED);
    assert_eq!(fmt(&tree, &["--check"]).0, 1);
    assert_eq!(fmt(&tree, &[]).0, 0);

    let modified = || {
        let metadata = fs::metadata(tree.manifest()).expect("the manifest");
        metadata.modified().expect("a modification time")
    };
    // A time no write could give it, so that one is seen however coarse the clock is.
    let past = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let file = fs::File::options().write(true).open(tree.manifest());
    let file = file.expect("the manifest");
    file.set_modified(past).expect("a modification time");
    drop(file);
    for args in MODES {
        assert_eq!(fmt(&tree, args), said(0, ""), "fmt {args:?}");
        assert_eq!(text(&tree.manifest()), FORMATTED);
        assert_eq!(modified(), past, "fmt {args:?}");
    }
    let verbose = format!(
        "repository: {}\nunchanged MANIFEST\n",
        display(&tree.path("repo"))
    );
    assert_eq!(fmt(&tree, &["-v"]), said(0, &verbose));
}

#[test]
fn an_empty_manifest_is_formatted() {
    assert_eq!(fmt(&leaf(""), &["--check"]), said(0, ""));
}

/// A record of 118 columns, and one of 122.
fn long_records() -> String {
    let record = |id: &str, length: usize| {
        let start = format!("{id}: create-dir ~/");
        let end = " group=shell";
        let name = "d".repeat(length - start.len() - end.len());
        format!("{start}{name}{end}\n")
    };
    format!("[actions]\n{}\n{}", record("a", 118), record("b", 122))
}

#[test]
fn lines_wrap_at_120_columns_or_at_the_width_given() {
    // How many records of the formatted manifest are continued on another line.
    let continued = |args: &[&str]| {
        let tree = leaf(&long_records());
        fmt(&tree, args);
        let formatted = text(&tree.manifest());
        formatted
            .lines()
            .filter(|line| line.starts_with(' '))
            .count()
    };
    assert_eq!(continued(&[]), 1);
    assert_eq!(continued(&["--width", "120"]), 1);
    assert_eq!(continued(&["--width", "60"]), 2);
    assert_eq!(continued(&["--width", "200"]), 0);

    // `--check` answers for the width it is given.
    let tree = leaf(&long_records());
    assert_eq!(fmt(&tree, &["--width", "200", "--check"]).0, 0);
    assert_eq!(fmt(&tree, &["--check"]).0, 1);
}

#[test]
fn a_width_of_zero_is_a_usage_error_before_the_manifest_is_read() {
    let tree = leaf("[nonsense\n");
    for mode in MODES {
        let args: Vec<&str> = [&["--width", "0"], mode].concat();
        let (code, stderr) = fmt(&tree, &args);
        assert_eq!(code, 2, "{stderr}");
        assert!(stderr.contains("--width"), "{stderr}");
        assert!(!stderr.contains("MANIFEST"), "{stderr}");
    }
}

#[test]
fn check_and_dry_run_together_are_a_usage_error() {
    let tree = leaf(UNFORMATTED);
    let (code, stderr) = fmt(&tree, &["--check", "--dry-run"]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("cannot be used with"), "{stderr}");
    assert_eq!(text(&tree.manifest()), UNFORMATTED);
}

#[test]
fn the_repository_is_selected_as_other_commands_select_it() {
    let tree = Tree::roots();
    let places = ["option", "variable", "working", "home/dotfiles"];
    for place in places {
        fs::write(tree.repository(place).join("batfiles.conf"), UNFORMATTED).expect("a manifest");
    }
    // Each run formats the first of what is left, and `-v` names no root but the repository.
    for (removed, place) in places.into_iter().enumerate() {
        let mut command = tree.batfiles();
        command.args(["fmt", "-v"]).env_remove("BATFILES_DIR");
        command.current_dir(tree.path(if removed < 3 { "working" } else { "home" }));
        if removed < 1 {
            command.arg("--batfiles-dir").arg(tree.path("option"));
        }
        if removed < 2 {
            command.env("BATFILES_DIR", tree.path("variable"));
        }
        let assertion = command.assert().success();
        let repository = tree.path(place);
        assert_eq!(
            stderr_of(&assertion),
            format!(
                "repository: {}\nformatted {}\n",
                display(&repository),
                display(&repository.join("batfiles.conf"))
            )
        );
        for (index, place) in places.into_iter().enumerate() {
            let expected = if index <= removed {
                FORMATTED
            } else {
                UNFORMATTED
            };
            assert_eq!(text(&tree.path(place).join("batfiles.conf")), expected);
        }
    }
}

#[test]
fn a_repository_without_a_manifest_is_an_error() {
    let tree = Tree::new();
    fs::remove_file(tree.manifest()).expect("the manifest");
    fs::write(tree.path("repo/batfiles.toml"), "").expect("another file");
    let expected = format!(
        "error: {} has no batfiles.conf\n",
        display(&tree.path("repo"))
    );
    for args in MODES {
        assert_eq!(fmt(&tree, args), said(1, &expected));
    }
    assert_eq!(entries(&tree.path("repo")), ["batfiles.toml"]);
}

/// The documents a machine keeps, under the roots they are in.
const DOCUMENTS: [&str; 6] = [
    "config/vars.toml",
    "config/data.toml",
    "config/disabled.toml",
    "cache/dynamic-vars.toml",
    "cache/releases.toml",
    "state/runs.toml",
];

/// A manifest whose every part needs something to run: a command that would create `marker`, a
/// template with no value, a remote and a download at `address`, and an inclusion that no `sync`
/// has brought down.
fn demanding(marker: &Path, address: &str) -> String {
    format!(
        "[vars]\nmarked: command=\"echo > '{}'\"\nbroken: ${{undeclared}}\n\n\
         [remotes]\ntool: file url={address}/tool\ncorporate: git {address}/corporate.git\n\n\
         [actions]\ncorp: include-remote corporate when=undeclared\n\
         a: create-dir ~/${{broken}}/${{marked}}\ntheme: fetch-file {address}/theme ~/theme\n\
         plugins:   git-clone-list missing.txt ~/plugins\n",
        written(marker)
    )
}

#[test]
fn nothing_is_executed_evaluated_fetched_or_written_beside_the_manifest() {
    let server = Server::new(&[]);
    let mut seen = Vec::new();
    // On a machine batfiles has never run on, then on one whose every document is malformed, while
    // another run holds the lock.
    for is_broken in [false, true] {
        for args in MODES {
            let tree = Tree::new();
            let marker = tree.home("marker");
            let manifest = demanding(&marker, server.address());
            tree.write_manifest(&manifest);
            let held = is_broken.then(|| {
                fs::create_dir(tree.path("state")).expect("a state directory");
                for document in DOCUMENTS {
                    fs::write(tree.path(document), "[malformed\n").expect("a document");
                }
                tree.hold_run_lock()
            });
            let elsewhere = || {
                let roots = ["home", "config", "cache", "state"].map(|root| tree.path(root));
                // The lock is seen by its name alone, since Windows lets no one read it while held.
                let names = roots.map(|root| root.exists().then(|| entries(&root)));
                (names, DOCUMENTS.map(|name| fs::read(tree.path(name)).ok()))
            };
            let before = elsewhere();

            let output = fmt(&tree, args);

            assert_eq!(elsewhere(), before, "fmt {args:?}");
            assert!(!marker.exists(), "fmt {args:?} ran the command");
            assert_eq!(entries(&tree.path("repo")), ["batfiles.conf"]);
            let after = text(&tree.manifest());
            assert_eq!(after == manifest, !args.is_empty(), "fmt {args:?}");
            let after = after.replace(&written(&marker), "MARKER");
            seen.push((args, output, after));
            drop(held);
        }
    }
    assert_eq!(server.requests(), 0);

    let (fresh, broken) = seen.split_at(MODES.len());
    assert_eq!(fresh, broken, "the machine changed what `fmt` does");
    let codes: Vec<i32> = fresh.iter().map(|(_, (code, _), _)| *code).collect();
    assert_eq!(codes, [0, 1, 0]);
}

/// The command in [`demanding`] does run for a command that evaluates variables.
#[cfg(unix)]
#[test]
fn the_command_that_formatting_does_not_run_would_leave_its_marker() {
    let tree = Tree::new();
    let marker = tree.home("marker");
    tree.write_manifest(&demanding(&marker, "https://unused.example"));
    tree.batfiles().args(["fmt"]).assert().success();
    assert!(!marker.exists());
    tree.batfiles().args(["vars", "list"]).assert().success();
    assert!(marker.exists());
}

#[test]
fn a_syntax_error_is_located_and_the_file_is_left_alone() {
    let manifest = "[vars]\na:   ${b +}\n";
    let tree = leaf(manifest);
    let refusal = fmt(&tree, &[]);
    assert_eq!(refusal.0, 1);
    let stderr = &refusal.1;
    assert!(
        stderr.starts_with("error: invalid manifest in MANIFEST: "),
        "{stderr}"
    );
    assert!(stderr.contains("\nat line 2, column "), "{stderr}");
    assert!(stderr.contains("\n2 | a:   ${b +}\n"), "{stderr}");
    for args in MODES {
        assert_eq!(fmt(&tree, args), refusal, "fmt {args:?}");
        assert_eq!(text(&tree.manifest()), manifest);
    }
}

#[test]
fn a_manifest_that_does_not_load_is_still_formatted() {
    for (unformatted, formatted) in [
        (
            "[remotes]\ntool:   file url=https://e.example/tool executable=yes\n",
            "[remotes]\ntool: file url=https://e.example/tool executable=yes\n",
        ),
        (
            "[actions]\nset: edit-config ~/a.json {\n  a = {b = 1}\n  a.b = 2\n}\n",
            "[actions]\nset: edit-config ~/a.json {\n  a = { b = 1 }\n  a.b = 2\n}\n",
        ),
    ] {
        let tree = leaf(unformatted);
        tree.batfiles().args(["sync", "--dry-run"]).assert().code(1);
        assert_eq!(fmt(&tree, &[]), said(0, "formatted MANIFEST\n"));
        assert_eq!(text(&tree.manifest()), formatted);
        tree.batfiles().args(["sync", "--dry-run"]).assert().code(1);
    }
}

#[test]
fn every_occurrence_of_a_repeated_comment_is_kept() {
    let manifest = "# same\n[vars]\n# same\na:   1 # same\n# same\n\n# same\n[actions]\n\
                    x: create-dir ~/x # same\n  # same\n  group=g\n# same\n";
    let tree = leaf(manifest);
    assert_eq!(fmt(&tree, &["--width", "20"]).0, 0);
    let formatted = text(&tree.manifest());
    assert_ne!(formatted, manifest);
    let comments = |text: &str| Document::from_manifest(text).expect(text).comments();
    assert_eq!(comments(manifest), ["# same"; 8]);
    assert_eq!(comments(&formatted), ["# same"; 8], "{formatted}");
}

#[cfg(unix)]
#[test]
fn the_replacement_keeps_the_permissions() {
    use std::os::unix::fs::PermissionsExt as _;

    for mode in [0o600, 0o444, 0o755] {
        let tree = leaf(UNFORMATTED);
        fs::set_permissions(tree.manifest(), fs::Permissions::from_mode(mode)).expect("a mode");
        for args in [MODES[1], MODES[2], MODES[0], MODES[0]] {
            fmt(&tree, args);
            let metadata = fs::metadata(tree.manifest()).expect("the manifest");
            assert_eq!(metadata.permissions().mode() & 0o777, mode, "fmt {args:?}");
        }
        assert_eq!(text(&tree.manifest()), FORMATTED);
    }
}

#[cfg(unix)]
#[test]
fn a_symlink_is_read_through_but_never_replaced() {
    let tree = Tree::new();
    let target = tree.path("shared.conf");
    fs::remove_file(tree.manifest()).expect("the manifest");
    std::os::unix::fs::symlink(&target, tree.manifest()).expect("a symlink");

    let refusal = "error: cannot replace MANIFEST because it is a symlink\n";
    let preview = "would format MANIFEST (a symlink, which fmt will not replace)\n";
    for (contents, expected) in [
        (
            UNFORMATTED,
            [
                (1, refusal),
                (1, "error: MANIFEST is not formatted\n"),
                (0, preview),
            ],
        ),
        (FORMATTED, [(0, ""); 3]),
    ] {
        fs::write(&target, contents).expect("the target");
        for (args, (code, stderr)) in MODES.into_iter().zip(expected) {
            assert_eq!(fmt(&tree, args), said(code, stderr), "fmt {args:?}");
            assert_eq!(link_target(&tree.manifest()), target);
            assert_eq!(text(&target), contents);
            assert_eq!(entries(&tree.path("repo")), ["batfiles.conf"]);
        }
    }
}

/// Opening a FIFO would wait for a writer, and replacing one would cut its writer off.
#[cfg(unix)]
#[test]
fn only_a_regular_file_is_read() {
    use std::os::unix::fs::FileTypeExt as _;
    use std::time::Duration;

    let tree = Tree::new();
    let fifo = tree.path("fifo");
    mkfifo(&fifo);
    let refusal = "error: cannot format MANIFEST: it is not a regular file\n".to_owned();
    // The FIFO itself, a link to it, and a directory.
    for made in [
        mkfifo as fn(&Path),
        |path| {
            let fifo = path.ancestors().nth(2).expect("the root").join("fifo");
            std::os::unix::fs::symlink(fifo, path).expect("a symlink");
        },
        |path| fs::create_dir(path).expect("a directory"),
    ] {
        fs::remove_file(tree.manifest()).expect("what was there");
        made(&tree.manifest());
        let kind = || {
            let node = fs::symlink_metadata(tree.manifest()).expect("what is there");
            node.file_type()
        };
        let before = kind();
        for args in MODES {
            let assertion = tree
                .batfiles()
                .arg("fmt")
                .args(args)
                .timeout(Duration::from_secs(10))
                .assert()
                .code(1);
            let stderr = stderr_of(&assertion).replace(&display(&tree.manifest()), "MANIFEST");
            assert_eq!(stderr, refusal, "fmt {args:?}");
            assert_eq!(kind(), before);
            assert_eq!(entries(&tree.path("repo")), ["batfiles.conf"]);
        }
    }
    let fifo = fs::symlink_metadata(fifo).expect("the FIFO");
    assert!(fifo.file_type().is_fifo());
}

/// Formatting changes nothing about what a run would do.
#[test]
fn a_formatted_fixture_has_the_same_plan() {
    let tree = Tree::fixture("leaf");
    let plan = || {
        let assertion = tree.batfiles().args(["sync", "--dry-run", "-v"]).assert();
        (
            assertion.get_output().status.code(),
            stdout_of(&assertion),
            stderr_of(&assertion),
        )
    };
    let before = plan();
    assert!(before.2.contains("would create"), "{}", before.2);
    let manifest = text(&tree.manifest());

    assert_eq!(fmt(&tree, &["--width", "60"]).0, 0);

    assert_ne!(text(&tree.manifest()), manifest);
    assert_eq!(plan(), before);
}
