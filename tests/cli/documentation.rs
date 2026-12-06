//! The user guides' TOML examples exercised through the binary on isolated roots.

use std::fs;

#[cfg(unix)]
use super::support::{Member, tarball};
use super::support::{Reply, Server, Tree, backup_of, stderr_of, stdout_of};

/// The document's TOML examples, in order. Tests select them by position, so a guide gaining or
/// losing an example fails here until its test is reviewed.
fn toml_blocks(document: &str, expected: usize) -> Vec<&str> {
    let blocks: Vec<&str> = document
        .split("```toml\n")
        .skip(1)
        .map(|rest| rest.split("```").next().expect("the block's contents"))
        .collect();
    assert_eq!(blocks.len(), expected, "the guide's TOML examples changed");
    blocks
}

#[test]
fn the_first_repository_tutorial_previews_installs_keeps_and_refreshes() {
    let guide = toml_blocks(include_str!("../../docs/getting-started.md"), 3);
    let tree = Tree::roots();
    fs::create_dir(tree.path("repo")).expect("a new tutorial checkout");
    tree.batfiles()
        .current_dir(tree.path("repo"))
        .env("HOME", tree.path("home"))
        .env("USERPROFILE", tree.path("home"))
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .arg("init")
        .assert()
        .success();
    let initial = guide[0];
    tree.repo_file("files/editor.toml", initial);
    tree.write_manifest(guide[1]);
    let dest = tree.home(".config/batfiles-demo/editor.toml");

    let preview = tree
        .batfiles()
        .args(["sync", "--dry-run"])
        .assert()
        .success();
    assert!(stderr_of(&preview).contains("would copy"));
    assert!(!dest.exists());
    tree.batfiles().arg("sync").assert().success();
    assert_eq!(
        fs::read_to_string(&dest).expect("installed content"),
        initial
    );
    let repeated = tree.batfiles().arg("sync").assert().success();
    assert!(stderr_of(&repeated).is_empty());

    let changed = "theme = \"light\"\n";
    tree.repo_file("files/editor.toml", changed);
    tree.batfiles().arg("sync").assert().success();
    assert_eq!(fs::read_to_string(&dest).expect("kept content"), initial);
    tree.batfiles()
        .args(["apply-action", "--id", "editor", "--refresh-content"])
        .assert()
        .success();
    assert_eq!(
        fs::read_to_string(&dest).expect("refreshed content"),
        changed
    );
    assert_eq!(
        fs::read_to_string(backup_of(&dest)).expect("backup"),
        initial
    );
}

#[test]
fn the_machine_guide_selects_work_and_adopts_bootstrap_choices() {
    let guide = toml_blocks(include_str!("../../docs/guides/machines.md"), 6);
    let tree = Tree::new();
    tree.write_manifest(&format!("{}\n{}", guide[0], guide[1]));
    tree.batfiles().arg("sync").assert().success();
    assert!(!tree.home("work-notes").exists());
    tree.batfiles()
        .args(["vars", "set", "work", "true"])
        .assert()
        .success();
    tree.batfiles()
        .args(["sync", "--var", "work=false"])
        .assert()
        .success();
    assert!(!tree.home("work-notes").exists());
    tree.batfiles().arg("sync").assert().success();
    assert!(tree.home("work-notes").is_dir());
    tree.batfiles()
        .args(["vars", "unset", "work"])
        .assert()
        .success();
    tree.batfiles().arg("sync").assert().success();
    assert!(tree.home("work-notes").is_dir());

    tree.write_manifest(&format!("{}\n{}", guide[0], guide[3]));
    tree.batfiles().arg("sync").assert().success();
    assert!(
        tree.home(&format!(".cache/my-tools-{}", std::env::consts::OS))
            .is_dir()
    );

    tree.write_manifest(&format!("{}\n{}\n{}", guide[0], guide[1], guide[4]));
    tree.batfiles()
        .args(["sync", "--bootstrap"])
        .assert()
        .success();
    assert!(tree.disabled_document().contains("work"));
    tree.batfiles()
        .args(["sync", "--bootstrap", "--enable-group", "work"])
        .assert()
        .success();
    assert!(!tree.disabled_document().contains("work"));
}

#[test]
fn the_machine_guide_chooses_an_email_by_case_and_stops_when_work_is_undeclared() {
    let guide = toml_blocks(include_str!("../../docs/guides/machines.md"), 6);
    let tree = Tree::new();
    let git_config = tree.path("gitconfig");
    fs::write(&git_config, "[user]\n\temail = work@example.com\n").expect("a Git config");
    // A `corp-profile` of known output ahead of anything on the host's `PATH`. Only macOS
    // chooses the case that runs it, and only Unix runs a script by its name.
    let bin = tree.path("bin");
    fs::create_dir_all(&bin).expect("a fixture directory");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let script = bin.join("corp-profile");
        fs::write(&script, "#!/bin/sh\nprintf 'corp@example.com'\n").expect("a fixture");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");
    }
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .expect("a PATH");
    let batfiles = |args: &[&str]| {
        let mut command = tree.batfiles();
        command
            .args(args)
            .env("PATH", &path)
            .env("GIT_CONFIG_GLOBAL", &git_config)
            .env("GIT_CONFIG_NOSYSTEM", "1");
        stdout_of(&command.assert().success())
    };
    let list = || batfiles(&["vars", "list"]);

    tree.write_manifest(&format!("{}\n{}", guide[0], guide[5]));
    let listing = list();
    assert!(
        listing.contains("email = \"me@example.org\" (batfiles.toml, case 3)\n"),
        "{listing}"
    );
    batfiles(&["vars", "set", "work", "true"]);
    let listing = list();
    let expected = if cfg!(target_os = "macos") {
        "email = \"corp@example.com\" (batfiles.toml, case 1, command)\n"
    } else {
        "email = \"work@example.com\" (batfiles.toml, case 2, command)\n"
    };
    assert!(listing.contains(expected), "{listing}");

    batfiles(&["vars", "unset", "work"]);
    tree.write_manifest(guide[5]);
    let listing = list();
    assert!(
        listing.contains(
            "email = no value (batfiles.toml, case 1 when cannot be evaluated: `work` is not \
             declared)\n"
        ),
        "{listing}"
    );
}

#[test]
fn the_content_guide_examples_preview_without_network_access() {
    let guide = toml_blocks(include_str!("../../docs/guides/content.md"), 5);
    for example in guide {
        let tree = Tree::new();
        tree.repo_file("files/editor.toml", "theme = \"dark\"\n");
        tree.write_manifest(example);
        tree.batfiles()
            .args(["sync", "--dry-run"])
            .assert()
            .success();
    }
}

#[test]
fn the_composition_guide_uses_remote_sources_and_reports_missing_inclusions() {
    let guide = toml_blocks(include_str!("../../docs/guides/composition.md"), 4);
    let tree = Tree::new();
    tree.repo_file("remotes/shared/files/editor.toml", "theme = \"dark\"\n");
    tree.write_manifest(&format!("{}\n{}", guide[0], guide[1]));
    tree.batfiles()
        .args(["sync", "--dry-run"])
        .assert()
        .success();

    let tree = Tree::new();
    tree.write_manifest(&format!("{}\n{}", guide[0], guide[2]));
    let partial = tree
        .batfiles()
        .args(["sync", "--dry-run"])
        .assert()
        .success();
    assert!(stderr_of(&partial).contains("not materialized"));
    tree.write_manifest(guide[3]);
    let gated = tree
        .batfiles()
        .args(["sync", "--dry-run"])
        .assert()
        .success();
    assert!(!stderr_of(&gated).contains("not materialized"));
}

/// The releases guide's example, run against a loopback server standing in for github.com, through
/// a first install, a sync with nothing new, and an upgrade. Its symlink needs Unix.
#[cfg(unix)]
#[test]
fn the_releases_guide_installs_a_tool_and_follows_its_releases() {
    let guide = toml_blocks(include_str!("../../docs/guides/releases.md"), 3);
    let latest = "/junegunn/fzf/releases/latest";
    let release = |tag: &str| Reply::Redirect {
        status: 302,
        location: format!("/junegunn/fzf/releases/tag/{tag}"),
    };
    let build = |version: &str| {
        let script = match version {
            "0.65.2" => "#!/bin/sh\necho '# fzf 0.65.2 integration'\n",
            _ => "#!/bin/sh\necho '# fzf 0.66.0 integration'\n",
        };
        Reply::Bytes(tarball(&[Member::File("fzf", 0o755, script)]))
    };
    let mut routes = vec![(latest.to_owned(), release("v0.65.2"))];
    for (version, arch) in [
        ("0.65.2", "amd64"),
        ("0.65.2", "arm64"),
        ("0.66.0", "amd64"),
        ("0.66.0", "arm64"),
    ] {
        routes.push((
            format!("/junegunn/fzf/releases/download/v{version}/fzf-{version}-linux_{arch}.tar.gz"),
            build(version),
        ));
    }
    let server = Server::serving(routes);
    let declaration = "github-release = \"junegunn/fzf\"";
    assert!(guide[0].contains(declaration));
    let manifest = guide[0]
        .replace("https://github.com", server.address())
        .replace(
            declaration,
            &format!("{declaration}\ngithub-url = \"{}\"", server.address()),
        );

    let tree = Tree::new();
    tree.write_manifest(&manifest);
    let sync = |args: &[&str]| {
        let assertion = tree
            .batfiles()
            .env("HOME", tree.path("home"))
            .arg("sync")
            .args(args)
            .assert()
            .success();
        stderr_of(&assertion)
    };
    let integration = tree.home(".config/fzf/init.zsh");
    let stderr = sync(&[]);
    assert!(tree.home(".local/bin/fzf").is_symlink(), "{stderr}");
    assert_eq!(
        fs::read_to_string(&integration).expect("the shell integration"),
        "# fzf 0.65.2 integration\n"
    );

    fs::remove_file(&integration).expect("the shell integration");
    sync(&["--refresh-vars"]);
    assert!(!integration.exists(), "fzf-shell ran with nothing new");

    server.answer(latest, release("v0.66.0"));
    sync(&["--refresh-vars"]);
    assert_eq!(
        fs::read_to_string(&integration).expect("the shell integration"),
        "# fzf 0.66.0 integration\n"
    );

    let tree = Tree::new();
    tree.write_manifest(guide[2]);
    tree.batfiles()
        .args(["sync", "--dry-run"])
        .assert()
        .success();
}

/// The releases guide's fork: a variable names the repository's owner, and a machine value
/// switches it.
#[test]
fn the_releases_guide_follows_a_fork_named_by_a_variable() {
    let guide = toml_blocks(include_str!("../../docs/guides/releases.md"), 3);
    let release = |owner: &str, tag: &str| {
        (
            format!("/{owner}/fzf/releases/latest"),
            Reply::Redirect {
                status: 302,
                location: format!("/{owner}/fzf/releases/tag/{tag}"),
            },
        )
    };
    let server = Server::serving(vec![
        release("junegunn", "v0.65.2"),
        release("my-fork", "v0.65.2-fork"),
    ]);
    let declaration = "fzf_tag = { github-release = \"${fzf_owner}/fzf\" }";
    assert!(guide[1].contains(declaration), "{}", guide[1]);
    let tree = Tree::new();
    tree.write_manifest(&guide[1].replace(
        declaration,
        &format!(
            "fzf_tag = {{ github-release = \"${{fzf_owner}}/fzf\", github-url = \"{}\" }}",
            server.address()
        ),
    ));
    let tag = |args: &[&str]| {
        let assertion = tree
            .batfiles()
            .args(["vars", "eval", "${fzf_tag}"])
            .args(args)
            .assert()
            .success();
        stdout_of(&assertion)
    };
    assert_eq!(tag(&[]), "v0.65.2\n");
    assert_eq!(tag(&["--var", "fzf_owner=my-fork"]), "v0.65.2-fork\n");
}
