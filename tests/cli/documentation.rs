//! The user guides' TOML examples exercised through the binary on isolated roots.

use std::fs;

#[cfg(unix)]
use super::support::{ForgeAsset, ForgeRelease, ForgeServer, Member, tarball};
use super::support::{Tree, backup_of, stderr_of, stdout_of};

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

/// How many TOML examples the releases guide holds.
const RELEASES_GUIDE_EXAMPLES: usize = 6;

/// A release of fzf by `owner` at `version`: one archive for each Linux architecture the guide
/// installs on, holding an `fzf` that prints its shell integration naming the build.
#[cfg(unix)]
fn fzf_release(owner: &str, version: &str, first_id: u64) -> ForgeRelease {
    let assets = [("amd64", "x86_64"), ("arm64", "aarch64")]
        .into_iter()
        .zip(first_id..)
        .map(|((spelled, arch), id)| {
            let script: &'static str = Box::leak(
                format!("#!/bin/sh\necho '# {owner} fzf {version} for {arch}'\n").into_boxed_str(),
            );
            ForgeAsset::new(
                id,
                &format!("fzf-{version}-linux_{spelled}.tar.gz"),
                &tarball(&[Member::File("fzf", 0o755, script)]),
            )
        })
        .collect();
    ForgeRelease::new(&format!("{owner}/fzf"), &format!("v{version}"), assets)
}

/// `example` from the releases guide, its release sources asking the loopback `forge`, declared
/// as `corp`, in place of github.com.
#[cfg(unix)]
fn on_loopback_forge(forge: &ForgeServer, example: &str) -> String {
    assert!(example.contains("release = { repo = "), "{example}");
    format!(
        "{}\n{}",
        forge.declaration("none"),
        example.replace(
            "release = { repo = ",
            "release = { forge = \"corp\", repo = "
        )
    )
}

/// What the installed `fzf` prints: the integration of `owner`'s `version`, built for this
/// machine's architecture.
#[cfg(unix)]
fn integration_of(owner: &str, version: &str) -> String {
    format!("# {owner} fzf {version} for {}\n", std::env::consts::ARCH)
}

/// The releases guide's example, against a loopback forge standing in for github.com, through a
/// first install, a sync with nothing new, a sync before the cached release is stale, a forced
/// refresh that installs the new release, a forced refresh of the same release, and a pinned tag. Its symlink needs Unix.
#[cfg(unix)]
#[test]
fn the_releases_guide_installs_a_tool_and_follows_its_releases() {
    let guide = toml_blocks(
        include_str!("../../docs/guides/releases.md"),
        RELEASES_GUIDE_EXAMPLES,
    );
    let forge = ForgeServer::http_releases(vec![fzf_release("junegunn", "0.65.2", 101)]);
    let tree = Tree::new();
    tree.write_manifest(&on_loopback_forge(&forge, guide[0]));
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
    let installed = || fs::read_to_string(&integration).expect("the shell integration");

    let stderr = sync(&[]);
    assert!(tree.home(".local/bin/fzf").is_symlink(), "{stderr}");
    assert_eq!(installed(), integration_of("junegunn", "0.65.2"));
    let stamp = fs::read_to_string(tree.path("repo/remotes/fzf.batfiles-source"))
        .expect("the remote's stamp");
    assert!(stamp.contains("tag = \"v0.65.2\""), "{stamp}");
    assert!(stamp.contains("kind = \"forge-digest\""), "{stamp}");

    fs::remove_file(&integration).expect("the shell integration");
    forge.forget();
    sync(&[]);
    assert!(!integration.exists(), "fzf-shell ran with nothing new");
    assert!(forge.asked().is_empty(), "{:?}", forge.asked());

    forge.publish(fzf_release("junegunn", "0.66.0", 121));
    sync(&[]);
    assert!(!integration.exists(), "the cached release was not used");
    sync(&["--refresh-remotes"]);
    assert_eq!(installed(), integration_of("junegunn", "0.66.0"));

    fs::remove_file(&integration).expect("the shell integration");
    sync(&["--refresh-remotes"]);
    assert_eq!(
        installed(),
        integration_of("junegunn", "0.66.0"),
        "refetching the same release did not run fzf-shell"
    );

    let pinned = guide[1];
    assert!(pinned.contains("tag = \"v0.65.2\""), "{pinned}");
    tree.write_manifest(&format!(
        "{}\n{}",
        on_loopback_forge(&forge, pinned),
        &guide[0][guide[0].find("[[actions]]").expect("the guide's actions")..]
    ));
    sync(&[]);
    assert_eq!(installed(), integration_of("junegunn", "0.65.2"));
}

/// The releases guide's fork: a variable names the repository's owner, and a machine value
/// switches it, and back again with the original's release from the cache and its archive
/// downloaded again.
#[cfg(unix)]
#[test]
fn the_releases_guide_follows_a_fork_named_by_a_variable() {
    let guide = toml_blocks(
        include_str!("../../docs/guides/releases.md"),
        RELEASES_GUIDE_EXAMPLES,
    );
    let forge = ForgeServer::http_releases(vec![
        fzf_release("junegunn", "0.65.2", 101),
        fzf_release("my-fork", "0.65.3", 111),
    ]);
    let tree = Tree::new();
    tree.write_manifest(&on_loopback_forge(&forge, guide[2]));
    let fzf = || {
        tree.batfiles().arg("sync").assert().success();
        fs::read_to_string(tree.path("repo/remotes/fzf/fzf")).expect("the installed fzf")
    };
    let vars = |args: &[&str]| {
        tree.batfiles().arg("vars").args(args).assert().success();
    };

    assert!(fzf().contains("junegunn fzf 0.65.2"));
    vars(&["set", "fzf_owner", "my-fork"]);
    assert!(fzf().contains("my-fork fzf 0.65.3"));
    forge.forget();
    vars(&["unset", "fzf_owner"]);
    assert!(fzf().contains("junegunn fzf 0.65.2"));
    let asked = forge.asked();
    assert!(
        asked
            .iter()
            .all(|asked| asked.target.contains("/releases/assets/")),
        "the original's release was asked about again: {asked:?}"
    );
    // The original's amd64 and arm64 archives are assets 101 and 102.
    assert!(
        forge.downloaded(101) || forge.downloaded(102),
        "the original's archive was not downloaded again"
    );
}

/// The releases guide's private release: a forge with `credentials = "git"` sends the token a
/// Git credential helper answers with. The forge's HTTPS fixture is Linux's.
#[cfg(target_os = "linux")]
#[test]
fn the_releases_guide_installs_a_private_release_with_a_token_from_git() {
    use super::support::Authority;

    const TOKEN: &str = "ghs_guide0token0value";
    let guide = toml_blocks(
        include_str!("../../docs/guides/releases.md"),
        RELEASES_GUIDE_EXAMPLES,
    );
    let example = guide[3];
    assert!(example.starts_with("[forges.corp]\n"), "{example}");
    assert!(example.contains("credentials = \"git\""), "{example}");
    let remote = &example[example.find("[remotes.deploy]").expect("the remote")..];

    let authority = Authority::fresh();
    let deploy = b"#!/bin/sh\necho deploy\n";
    let forge = ForgeServer::https_releases(
        &authority,
        vec![ForgeRelease::new(
            "platform/deploy",
            "v3.1",
            vec![ForgeAsset::new(301, "deploy-linux-amd64", deploy)],
        )],
        TOKEN,
    );
    let tree = Tree::new();
    tree.write_manifest(&format!("{}\n{remote}", forge.declaration("git")));
    let bundle = tree.path("authority.pem");
    fs::write(&bundle, authority.pem()).expect("the authority's certificate");
    let config = tree.path("gitconfig");
    fs::write(
        &config,
        format!(
            "[credential]\n\thelper = \"!f() {{ cat >/dev/null; printf 'username=token\\\\npassword={TOKEN}\\\\n'; }}; f\"\n"
        ),
    )
    .expect("a Git configuration");

    tree.batfiles()
        .arg("sync")
        .env("SSL_CERT_FILE", &bundle)
        .env_remove("SSL_CERT_DIR")
        .env("GIT_CONFIG_GLOBAL", &config)
        .assert()
        .success();
    assert_eq!(
        fs::read(tree.path("repo/remotes/deploy")).expect("the installed file"),
        deploy
    );
    let bearer = format!("Bearer {TOKEN}");
    for asked in forge.asked() {
        assert_eq!(asked.authorization.as_deref(), Some(&*bearer), "{asked:?}");
    }
}

/// The releases guide's migration: the `github-release` variable it replaces is refused by name,
/// and the remote that replaces it is the guide's own example.
#[test]
fn the_releases_guide_migrates_a_release_variable_to_a_release_source() {
    let guide = toml_blocks(
        include_str!("../../docs/guides/releases.md"),
        RELEASES_GUIDE_EXAMPLES,
    );
    let (before, after) = (guide[4], guide[5]);
    assert!(guide[0].starts_with(after), "{after}");

    let tree = Tree::new();
    tree.write_manifest(before);
    let refused = tree.batfiles().args(["vars", "list"]).assert().failure();
    assert!(
        stderr_of(&refused).contains("unknown field `github-release`"),
        "{}",
        stderr_of(&refused)
    );
    tree.write_manifest(after);
    tree.batfiles().args(["vars", "list"]).assert().success();
}
