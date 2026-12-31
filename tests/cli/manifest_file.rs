//! Which file is a repository's manifest, whichever way the repository is reached, and how output
//! names the manifests of a leaf and of what it includes.

use std::fs;

use crate::support::*;

/// A manifest that would fail to load.
const BROKEN: &str = "[nonsense\n";

/// A repository that declares three variables, one of them its own, and a directory named for
/// them.
fn declaring() -> BareRepo {
    let origin = BareRepo::new();
    origin.publish(
        "batfiles.conf",
        "[vars]\nprofile: home\neditor: emacs\nshell: zsh\n\n\
         [actions]\ncache: create-dir ~/.cache/${profile}-${shell}\n",
        "the corporate repository",
    );
    origin
}

/// A manifest that includes `origin` as `corp`, overriding `profile`, which it declares too.
fn overriding(origin: &BareRepo) -> String {
    format!(
        "[remotes]\ncorporate: git '{}'\n\n\
         [vars]\nprofile: personal\neditor: vi\n\n\
         [actions]\ncorp: include-remote corporate vars.profile=work\n",
        display(&origin.origin())
    )
}

/// A leaf whose manifest is `manifest`.
fn leaf(manifest: &str) -> Tree {
    let tree = Tree::new();
    tree.write_manifest(manifest);
    tree
}

/// `sync` in the leaf's directory, with nothing else selecting it, and in the home a repository
/// that discovery could fall back to, which creates `~/fallback`.
fn sync_from_inside(tree: &Tree) -> assert_cmd::Command {
    let fallback = tree.home("dotfiles");
    if !fallback.exists() {
        fs::create_dir(&fallback).expect("a repository");
        fs::write(fallback.join("batfiles.conf"), one_create_dir("~/fallback"))
            .expect("a manifest");
    }
    let mut command = tree.batfiles();
    command
        .env_remove("BATFILES_DIR")
        .current_dir(tree.path("repo"))
        .arg("sync");
    command
}

#[test]
fn a_manifest_in_the_working_directory_selects_it_even_if_it_cannot_be_read() {
    let tree = leaf("[actions]\ncreate-dir ~/selected\n");
    sync_from_inside(&tree).assert().success();
    assert!(tree.home("selected").is_dir());

    tree.write_manifest(BROKEN);
    let stderr = stderr_of(&sync_from_inside(&tree).assert().code(1));
    assert!(stderr.contains(&display(&tree.manifest())), "{stderr}");

    fs::remove_file(tree.manifest()).expect("the manifest");
    fs::create_dir(tree.manifest()).expect("a directory with its name");
    let stderr = stderr_of(&sync_from_inside(&tree).assert().code(1));
    assert!(stderr.contains(&display(&tree.manifest())), "{stderr}");
    assert!(!tree.home("fallback").exists());
}

// `batfiles.toml` is a file like any other.

#[test]
fn a_directory_with_only_a_batfiles_toml_has_no_manifest() {
    let tree = Tree::new();
    fs::remove_file(tree.manifest()).expect("the manifest");
    let other = tree.repo_file("batfiles.toml", "[vars]\n");

    let stderr = stderr_of(&tree.batfiles().arg("sync").assert().code(1));
    assert!(
        stderr.contains("batfiles.conf") && !stderr.contains("batfiles.toml"),
        "{stderr}"
    );

    // Discovery goes on to the repository in the home.
    sync_from_inside(&tree).assert().success();
    assert!(tree.home("fallback").is_dir());
    assert_eq!(fs::read_to_string(other).expect("the file"), "[vars]\n");
}

#[test]
fn a_batfiles_toml_beside_a_manifest_is_never_read() {
    let origin = declaring();
    origin.publish("batfiles.toml", BROKEN, "an ordinary file");
    let tree = leaf(&overriding(&origin));
    let other = tree.repo_file("batfiles.toml", BROKEN);

    for mut sync in [
        tree.batfiles().arg("sync").assert(),
        sync_from_inside(&tree).assert(),
    ] {
        sync = sync.success();
        let stderr = stderr_of(&sync);
        assert!(!stderr.contains("batfiles.toml"), "{stderr}");
    }
    assert!(tree.home(".cache/work-zsh").is_dir());
    assert!(!tree.home("fallback").exists());
    assert_eq!(fs::read_to_string(other).expect("the file"), BROKEN);
}

#[test]
fn a_remote_with_only_a_batfiles_toml_cannot_be_included() {
    let origin = BareRepo::new();
    origin.publish("batfiles.toml", "[vars]\n", "an ordinary file");
    let tree = leaf(&overriding(&origin));
    let stderr = stderr_of(&tree.batfiles().arg("sync").assert().code(1));
    assert!(
        stderr.contains("remote `corporate` has no batfiles.conf"),
        "{stderr}"
    );
}

#[test]
fn a_clone_reads_only_a_batfiles_conf() {
    let corporate = declaring();
    let origin = BareRepo::new();
    let clone = |tree: &Tree| {
        let mut command = tree.batfiles();
        command.args(["clone", &display(&origin.origin())]);
        command.assert()
    };

    origin.publish("batfiles.toml", BROKEN, "an ordinary file");
    let tree = Tree::roots();
    let stderr = stderr_of(&clone(&tree).code(1));
    assert!(stderr.contains("no batfiles.conf"), "{stderr}");
    assert!(tree.path("repo/.git").is_dir());

    origin.publish("batfiles.conf", &overriding(&corporate), "a leaf");
    let tree = Tree::roots();
    clone(&tree).success();
    assert!(tree.home(".cache/work-zsh").is_dir());
}

// Naming the manifests

#[test]
fn each_origin_is_the_manifest_that_declares_the_variable() {
    let origin = declaring();
    let tree = leaf(&overriding(&origin));
    let stderr = stderr_of(&tree.batfiles().args(["sync", "-vv"]).assert().success());
    for expected in [
        // The leaf's own scope.
        "  profile = \"personal\" (batfiles.conf)\n",
        // The inclusion's: its override, and what only the remote declares.
        "  profile = \"work\" (include-remote `corp`; over batfiles.conf, batfiles.conf of \
         include-remote `corp`)\n",
        "  shell   = \"zsh\" (batfiles.conf of include-remote `corp`)\n",
    ] {
        assert!(stderr.contains(expected), "no `{expected}` in:\n{stderr}");
    }
}

#[test]
fn a_contributed_action_without_an_id_is_placed_in_the_manifest_that_declares_it() {
    let origin = BareRepo::new();
    origin.publish(
        "batfiles.conf",
        "[actions]\ncreate-dir ~/${nope}\ncache: create-dir ~/.cache/x group=dirs\n",
        "the corporate repository",
    );
    let tree = leaf(&overriding(&origin));

    let stderr = stderr_of(&tree.batfiles().arg("sync").assert().code(1));
    for expected in [
        "create-dir action 1 (from batfiles.conf of include-remote `corp`): dest",
        // What to change is still the leaf's.
        "to [vars] in batfiles.conf, run",
    ] {
        assert!(stderr.contains(expected), "no `{expected}` in:\n{stderr}");
    }

    // An ID says where the action is without help.
    let assertion = tree
        .batfiles()
        .args(["apply-action", "--id", "corp.cache", "-v"])
        .assert()
        .success();
    let stderr = stderr_of(&assertion);
    assert!(
        stderr.contains("create-dir corp.cache (group corp.dirs)\n"),
        "{stderr}"
    );
}

#[test]
fn vars_list_reads_only_the_leaf_and_never_opens_an_inclusion() {
    let origin = declaring();
    let tree = leaf(&overriding(&origin));
    let lists_the_leaf = || {
        let assertion = tree.batfiles().args(["vars", "list"]).assert().success();
        assert_eq!(
            stdout_of(&assertion),
            "editor  = \"vi\" (batfiles.conf)\nprofile = \"personal\" (batfiles.conf)\n"
        );
    };

    // Before anything materializes the remote, and after its manifest stops loading.
    lists_the_leaf();
    assert!(!tree.path("repo/remotes").exists());
    tree.batfiles().arg("sync").assert().success();
    fs::write(tree.path("repo/remotes/corporate/batfiles.conf"), BROKEN)
        .expect("a broken manifest");
    lists_the_leaf();
}
