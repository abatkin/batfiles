//! The user guides' examples exercised through the binary on isolated roots.

use std::fs;

#[cfg(unix)]
use super::support::{ForgeAsset, ForgeRelease, ForgeServer, Member, tarball};
use super::support::{Tree, backup_of, runs_toml, snapshot, stderr_of, stdout_of};

/// The document's TOML examples, in order. Tests select them by position, so a guide gaining or
/// losing an example fails here until its test is reviewed.
fn toml_blocks(document: &str, expected: usize) -> Vec<&str> {
    blocks(document, "toml", expected)
}

/// The document's examples in `language`, in order.
fn blocks<'a>(document: &'a str, language: &str, expected: usize) -> Vec<&'a str> {
    let blocks: Vec<&str> = document
        .split(&format!("```{language}\n"))
        .skip(1)
        .map(|rest| rest.split("```").next().expect("the block's contents"))
        .collect();
    assert_eq!(
        blocks.len(),
        expected,
        "the guide's {language} examples changed"
    );
    blocks
}

#[test]
fn the_first_repository_tutorial_previews_installs_keeps_and_refreshes() {
    let guide = include_str!("../../docs/getting-started.md");
    let initial = toml_blocks(guide, 1)[0];
    let manifests = blocks(guide, "text", 2);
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
    tree.repo_file("files/editor.toml", initial);
    tree.write_manifest(manifests[0]);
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

    tree.write_manifest(&manifests.concat());
    tree.repo_file("files/zshrc", "# mine\n");
    #[cfg(unix)]
    {
        tree.batfiles().arg("sync").assert().success();
        assert_eq!(
            fs::read_link(tree.home(".zshrc")).expect("the live link"),
            tree.path("repo/files/zshrc")
        );
    }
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

/// Seed, synchronized copy, private file, download, per-machine download, checkout, and a command.
fn content_guide() -> [&'static str; 7] {
    toml_blocks(include_str!("../../docs/guides/content.md"), 7)
        .try_into()
        .expect("the content guide's examples")
}

#[test]
fn the_content_guide_examples_preview_without_network_access() {
    for example in content_guide() {
        let tree = Tree::new();
        tree.repo_file("files/editor.toml", "theme = \"dark\"\n");
        tree.repo_file("files/api.conf.tmpl", "os = ${facts.os}\n");
        tree.write_manifest(example);
        tree.batfiles()
            .args(["sync", "--dry-run"])
            .assert()
            .success();
    }
}

/// The content guide's table of what each trigger does to an existing file, a later edit, and a
/// later deletion, and its two warnings: a match satisfies `once` without a change to follow, and
/// deleting `runs.toml` makes the action due again.
#[test]
fn the_content_guide_says_what_each_trigger_does_to_a_local_change() {
    let [seed, synchronized, ..] = content_guide();
    let (source, edit) = ("theme = \"dark\"\n", "theme = \"mine\"\n");
    let once = format!("{seed}trigger = \"once\"\n");
    let every = format!("{seed}trigger = {{ every = \"24h\" }}\n");
    // Whether an existing file is kept, a later edit is kept, and a deleted file stays deleted.
    for (manifest, keeps_existing, keeps_edit, stays_deleted) in [
        (seed, true, true, false),
        (synchronized, false, false, false),
        (&once, false, true, true),
        (&every, false, true, true),
    ] {
        let tree = Tree::new();
        tree.repo_file("files/editor.toml", source);
        tree.write_manifest(manifest);
        let dest = tree.home(".config/my-editor/settings.toml");
        fs::create_dir_all(dest.parent().expect("a parent")).expect("a directory");
        let after_sync = || {
            tree.batfiles().arg("sync").assert().success();
            fs::read_to_string(&dest).ok()
        };
        let kept = |keeps: bool| Some(if keeps { edit } else { source }.to_owned());

        fs::write(&dest, edit).expect("an existing file");
        assert_eq!(after_sync(), kept(keeps_existing), "{manifest}");
        fs::write(&dest, edit).expect("a later edit");
        assert_eq!(after_sync(), kept(keeps_edit), "{manifest}");
        fs::write(&dest, edit).expect("an edit");
        tree.batfiles()
            .args(["apply-action", "--id", "editor"])
            .assert()
            .success();
        let applied = fs::read_to_string(&dest).ok();
        assert_eq!(applied, kept(keeps_existing), "{manifest}");
        fs::remove_file(&dest).expect("a deletion");
        let expected = (!stays_deleted).then(|| source.to_owned());
        assert_eq!(after_sync(), expected, "{manifest}");
    }

    let tree = Tree::new();
    let dest = tree.home(".config/my-editor/settings.toml");
    tree.repo_file("files/editor.toml", source);
    tree.write_manifest(&format!(
        "{once}\n[[actions]]\ntype = \"run\"\nid = \"reload\"\ncommand = \"echo reloaded\"\n\
         trigger = {{ after = \"editor\" }}\n"
    ));
    fs::create_dir_all(dest.parent().expect("a parent")).expect("a directory");
    fs::write(&dest, source).expect("a match");
    let sync = || stdout_of(&tree.batfiles().arg("sync").assert().success());
    assert!(sync().contains("reloaded"), "its first success is owed");
    fs::write(&dest, edit).expect("a local edit");
    assert_eq!(sync(), "");
    assert_eq!(fs::read_to_string(&dest).expect("the edit"), edit);
    fs::remove_file(runs_toml(&tree)).expect("the action history");
    assert!(sync().contains("reloaded"));
    assert_eq!(fs::read_to_string(&dest).expect("the file"), source);
    assert_eq!(fs::read_to_string(backup_of(&dest)).expect("backup"), edit);
}

/// The content guide's private files: a rendered one gets its mode, an existing one is secured
/// only by the guide's `chmod`, and one created first keeps its own when `edit-config` edits it.
#[cfg(unix)]
#[test]
fn the_content_guide_keeps_private_files_private() {
    use std::os::unix::fs::PermissionsExt as _;

    let [_, _, private, ..] = content_guide();
    let guide = include_str!("../../docs/guides/content.md");
    let command = |holding: &str| {
        guide
            .split("```sh\n")
            .filter_map(|rest| rest.split("```").next())
            .find(|block| block.contains(holding))
            .expect("the guide's command")
    };
    let tree = Tree::new();
    tree.repo_file("files/api.conf.tmpl", "token = ${env.API_TOKEN}\n");
    tree.write_manifest(&format!(
        "{private}\n[[actions]]\ntype = \"edit-config\"\ndest = \"~/.config/my-agent/settings.json\"\n\
         values = [{{ path = [\"theme\"], value = \"dark\" }}]\n"
    ));
    let succeeds = |command: &str| {
        std::process::Command::new("sh")
            .args(["-c", command])
            .env("HOME", tree.path("home"))
            .output()
            .expect("sh")
            .status
            .success()
    };
    let mode = |path: &str| {
        let metadata = tree.home(path).metadata().expect("an installed file");
        metadata.permissions().mode() & 0o777
    };

    let sync = || {
        tree.batfiles()
            .env("API_TOKEN", "placeholder")
            .arg("sync")
            .assert()
            .success();
    };

    let create = command("umask 077");
    assert!(succeeds(create));
    sync();
    let api = ".config/my-tool/api.conf";
    assert_eq!(mode(api), 0o600);
    fs::write(tree.home(api), "token = edited\n").expect("a local edit");
    fs::set_permissions(tree.home(api), fs::Permissions::from_mode(0o644)).expect("a mode");
    sync();
    assert_eq!(mode(api), 0o644, "`mode` changed a file the action keeps");
    assert!(succeeds(command("chmod 600")));
    sync();
    assert_eq!(mode(api), 0o600);
    assert_eq!(
        fs::read_to_string(tree.home(api)).expect("the edit"),
        "token = edited\n"
    );

    // With `always`, `chmod` protects the backup but does not keep the edit in place.
    let manifest = tree.path("repo/batfiles.toml");
    let kept = fs::read_to_string(&manifest).expect("the manifest");
    let always = kept.replacen(
        "mode = \"0600\"",
        "mode = \"0600\"\ntrigger = \"always\"",
        1,
    );
    assert_ne!(always, kept);
    fs::write(&manifest, always).expect("the manifest");
    sync();
    let backup = backup_of(&tree.home(api));
    let rendered = fs::read_to_string(tree.home(api)).expect("the rendered file");
    assert_eq!(rendered, "token = placeholder\n");
    assert_eq!(
        fs::read_to_string(&backup).expect("the backup"),
        "token = edited\n"
    );
    let metadata = backup.metadata().expect("the backup");
    assert_eq!(metadata.permissions().mode() & 0o777, 0o600);

    let settings = tree.home(".config/my-agent/settings.json");
    assert_eq!(mode(".config/my-agent/settings.json"), 0o600);
    let edited = fs::read_to_string(&settings).expect("the settings");
    assert!(edited.contains("\"theme\": \"dark\""), "{edited}");
    assert!(!succeeds(create), "the command replaced an existing file");
    assert_eq!(fs::read_to_string(&settings).expect("settings"), edited);
}

/// The settings guide's own commands, in its order, with its manifest, template, diff, and error,
/// whichever list the machine's processor would pick.
#[test]
fn the_settings_guide_keeps_one_list_in_two_files() {
    let document = include_str!("../../docs/guides/settings.md");
    let [declarations, actions, machine_data] = toml_blocks(document, 3)
        .try_into()
        .expect("the settings guide's examples");
    let blocks = |language: &str| -> Vec<&str> {
        document
            .split(&format!("```{language}\n"))
            .skip(1)
            .map(|rest| rest.split("```").next().expect("the block's contents"))
            .collect()
    };
    let template = blocks("text")[0];
    // The guide's diff is both files: what the agent had written, and what `sync` leaves.
    let side = |dropped: char| {
        let lines = blocks("diff")[0]
            .lines()
            .filter(|line| !line.starts_with(dropped));
        lines.fold(String::new(), |text, line| text + &line[1..] + "\n")
    };
    let (before, after) = (side('+'), side('-'));
    let documented_error = document
        .lines()
        .find_map(|line| line.strip_prefix("error: .../agent/models.conf.tmpl "))
        .expect("the guide's error");
    let [apply, choose, replace, restore] = blocks("sh")
        .try_into()
        .expect("the settings guide's commands");
    let commands = |block: &'static str| -> Vec<Vec<&'static str>> {
        block
            .lines()
            .map(|line| {
                let mut words = line.split_whitespace();
                assert_eq!(words.next(), Some("batfiles"), "{line}");
                words.collect()
            })
            .collect()
    };

    let condition = "facts.arch == 'aarch64'";
    assert!(declarations.contains(condition), "{declarations}");
    let best = "profile = best\nmodel.0 = model-a\nmodel.1 = model-b\nmodel.2 = model-c\n";
    let worst = "profile = worst\nmodel.0 = model-d\n";
    for (is_arm, default) in [("true", worst), ("false", best)] {
        let tree = Tree::new();
        tree.repo_file("agent/models.conf.tmpl", template);
        tree.write_manifest(&format!(
            "{}\n{actions}\n[[actions]]\ntype = \"run\"\nid = \"reload\"\n\
             command = \"echo reloaded\"\n\
             trigger = {{ after = [\"agent-models\", \"agent-settings\"] }}\n",
            declarations.replace(condition, is_arm)
        ));
        let models = tree.home(".config/coding-agents-demo/models.conf");
        let settings = tree.home(".config/coding-agents-demo/settings.json");
        fs::create_dir_all(settings.parent().expect("a parent")).expect("a directory");
        fs::write(&settings, &before).expect("the agent's settings");
        let read = |path: &std::path::Path| fs::read_to_string(path).expect("an installed file");
        let batfiles = |args: &[&str]| tree.batfiles().args(args).assert().success();
        let reloads = |args: &[&str]| {
            assert!(stdout_of(&batfiles(args)).contains("reloaded"), "{args:?}");
        };

        let [choice, preview, first, repeat] = commands(apply).try_into().expect("four commands");
        batfiles(&choice);
        let preview = stderr_of(&batfiles(&preview));
        for line in [
            "would render ",
            "would back up ",
            "would edit ",
            "would assign [\"provider\", \"availableModels\"]",
        ] {
            assert!(preview.contains(line), "{preview}");
        }
        assert!(!preview.contains("model-"), "{preview}");
        assert!(!models.exists());
        assert_eq!(read(&settings), before);

        reloads(&first);
        assert_eq!(read(&models), best);
        assert_eq!(read(&settings), after);
        assert_eq!(read(&backup_of(&settings)), before);

        // The agent moves to another model, which no assignment names.
        let after = after.replace("\"model-b\",\n  \"trusted", "\"model-c\",\n  \"trusted");
        assert!(after.contains("\"lastUsedModel\": \"model-c\""), "{after}");
        fs::write(&settings, &after).expect("the agent's settings");
        let installed = snapshot(&tree.path("home"));
        let modified = |path: &std::path::Path| {
            let metadata = path.metadata().expect("an installed file");
            metadata.modified().expect("a modification time")
        };
        let times = (modified(&models), modified(&settings));
        let repeated = batfiles(&repeat);
        assert_eq!(stdout_of(&repeated) + &stderr_of(&repeated), "");
        assert_eq!(snapshot(&tree.path("home")), installed);
        assert_eq!((modified(&models), modified(&settings)), times);

        let [once, saved] = commands(choose).try_into().expect("two commands");
        reloads(&once);
        assert_eq!(read(&models), worst);
        assert_eq!(
            read(&settings),
            after.replace("[\"model-a\", \"model-b\", \"model-c\"]", "[\"model-d\"]")
        );
        reloads(&saved);
        assert_eq!(read(&models), best);
        assert_eq!(read(&settings), after);

        tree.write_machine_data(machine_data);
        let [replaced, missing] = commands(replace).try_into().expect("two commands");
        reloads(&replaced);
        assert_eq!(read(&models), "profile = best\nmodel.0 = model-a\n");
        let settled = snapshot(&tree.path("home"));
        let failure = stderr_of(&tree.batfiles().args(&missing).assert().failure());
        assert!(failure.contains(documented_error), "{failure}");
        assert_eq!(snapshot(&tree.path("home")), settled);

        // Troubleshooting that failure: only the repeated `--var` looks up the same key.
        let [saved, repeated] = include_str!("../../docs/guides/troubleshooting.md")
            .lines()
            .filter_map(|line| line.strip_prefix("batfiles vars eval "))
            .map(|args| args.replace('\'', ""))
            .collect::<Vec<_>>()
            .try_into()
            .expect("the troubleshooting guide's two lookups");
        let eval = |args: &str| {
            let mut command = tree.batfiles();
            command.args(["vars", "eval"]).args(args.split(' '));
            command.assert()
        };
        assert_eq!(stdout_of(&eval(&saved).success()), "1\n");
        let failure = stderr_of(&eval(&repeated).failure());
        assert!(
            failure.contains("a dictionary has no entry for the key looked up in it"),
            "{failure}"
        );

        fs::remove_file(tree.path("config/data.toml")).expect("the machine's data");
        for command in commands(restore) {
            batfiles(&command);
        }
        assert_eq!(read(&models), default);
    }
}

/// Remote sources, an inclusion, a gated remote, data for an inclusion, and a remote's template.
fn composition_guide() -> [&'static str; 6] {
    toml_blocks(include_str!("../../docs/guides/composition.md"), 6)
        .try_into()
        .expect("the composition guide's examples")
}

#[test]
fn the_composition_guide_uses_remote_sources_and_reports_missing_inclusions() {
    let [remote, copy, inclusion, gated, ..] = composition_guide();
    let tree = Tree::new();
    tree.repo_file("remotes/shared/files/editor.toml", "theme = \"dark\"\n");
    tree.write_manifest(&format!("{remote}\n{copy}"));
    tree.batfiles()
        .args(["sync", "--dry-run"])
        .assert()
        .success();

    let tree = Tree::new();
    tree.write_manifest(&format!("{remote}\n{inclusion}"));
    let partial = tree
        .batfiles()
        .args(["sync", "--dry-run"])
        .assert()
        .success();
    assert!(stderr_of(&partial).contains("not materialized"));
    tree.write_manifest(gated);
    let gated = tree
        .batfiles()
        .args(["sync", "--dry-run"])
        .assert()
        .success();
    assert!(!stderr_of(&gated).contains("not materialized"));
}

/// The composition guide's inclusion gets its literal and passed data, with this machine's
/// replacement, and its leaf action's template reads the leaf's data and environment. The remote
/// is already materialized, so nothing is fetched.
#[test]
fn the_composition_guide_hands_data_to_an_inclusion_and_a_scope_to_a_template() {
    let [_, _, _, _, inclusion, template] = composition_guide();
    let tree = Tree::new();
    tree.repo_file(
        "remotes/shared/batfiles.toml",
        "[data]\nmodels = { best = [\"own\"] }\npackages = []\n\n[[actions]]\ntype = \"template\"\n\
         id = \"report\"\nsource = \"report.tmpl\"\ndest = \"~/report\"\ntrigger = \"always\"\n",
    );
    tree.repo_file(
        "remotes/shared/report.tmpl",
        "${data.models[\"best\"][0]} ${data.packages.length}\n",
    );
    let report = || {
        tree.batfiles()
            .args(["apply-action", "--id", "team.report"])
            .assert()
            .success();
        fs::read_to_string(tree.home("report")).expect("the included template's file")
    };
    tree.write_manifest(inclusion);
    assert_eq!(report(), "model-a 2\n");
    tree.write_machine_data("models.best = [\"machine\"]\npackages = []\n");
    assert_eq!(report(), "machine 2\n");

    tree.repo_file(
        "remotes/shared/templates/shell.tmpl",
        "${data.models[\"best\"][0]} ${env.TEAM_SHELL}\n",
    );
    tree.write_manifest(template);
    tree.batfiles()
        .env("TEAM_SHELL", "zsh")
        .args(["apply-action", "--id", "team-shell"])
        .assert()
        .success();
    assert_eq!(
        fs::read_to_string(tree.home(".config/team/shell.conf")).expect("the rendered file"),
        "machine zsh\n"
    );
}

/// Installation, override, pin, fork, and private forge.
#[cfg(unix)]
fn releases_guide() -> [&'static str; 5] {
    toml_blocks(include_str!("../../docs/guides/releases.md"), 5)
        .try_into()
        .expect("the releases guide's examples")
}

/// A release of fzf by `owner` at `version`: one archive for each Linux architecture the guide
/// installs on, plus a competing macOS build. Each prints its own build for --zsh.
#[cfg(unix)]
fn fzf_release(owner: &str, version: &str, first_id: u64) -> ForgeRelease {
    let builds = [
        ("linux_amd64", "x86_64"),
        ("linux_arm64", "aarch64"),
        ("darwin_amd64", "macOS"),
    ];
    let assets = builds
        .into_iter()
        .zip(first_id..)
        .map(|((spelled, arch), id)| {
            let script = format!(
                "#!/bin/sh\n[ \"$1\" = --zsh ] || exit 1\necho '# {owner} fzf {version} for {arch}'\n"
            );
            ForgeAsset::new(
                id,
                &format!("fzf-{version}-{spelled}.tar.gz"),
                &tarball(&[Member::File("fzf", 0o755, Box::leak(script.into_boxed_str()))]),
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
#[cfg(all(unix, any(target_arch = "x86_64", target_arch = "aarch64")))]
fn integration_of(owner: &str, version: &str) -> String {
    format!("# {owner} fzf {version} for {}\n", std::env::consts::ARCH)
}

/// The releases guide's example, against a loopback forge standing in for github.com, through a
/// first install, a sync with nothing new, a sync before the cached release is stale, a forced
/// refresh that installs the new release, a forced refresh of the same release.
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn the_releases_guide_installs_a_tool_and_follows_its_releases() {
    use std::os::unix::fs::PermissionsExt as _;

    let [intro, ..] = releases_guide();
    let forge = ForgeServer::http_releases(vec![fzf_release("junegunn", "0.65.2", 101)]);
    let tree = Tree::new();
    assert!(intro.contains(r#"release = { repo = "junegunn/fzf" }"#));
    tree.write_manifest(&on_loopback_forge(&forge, intro));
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

    let binary = tree.path("repo/remotes/fzf/fzf");
    let link = tree.home(".local/bin/fzf");
    let preview = tree
        .batfiles()
        .env("HOME", tree.path("home"))
        .args(["sync", "--dry-run"])
        .assert()
        .failure();
    let stderr = stderr_of(&preview);
    let (arch, offset) = if cfg!(target_arch = "aarch64") {
        ("arm64", 1)
    } else {
        ("amd64", 0)
    };
    assert!(
        stderr.contains(&format!("fzf-0.65.2-linux_{arch}.tar.gz")),
        "{stderr}"
    );
    assert!(
        stderr.contains("remote `fzf` is not materialized"),
        "{stderr}"
    );
    assert!(!binary.exists() && !link.is_symlink() && !integration.exists());
    assert!(!(101..=103).any(|id| forge.downloaded(id)));

    let stderr = sync(&[]);
    assert!(forge.downloaded(101 + offset));
    let metadata = binary.metadata().expect("the installed fzf");
    assert!(metadata.is_file());
    assert_ne!(metadata.permissions().mode() & 0o111, 0);
    assert!(link.is_symlink(), "{stderr}");
    assert_eq!(fs::read_link(&link).expect("the fzf link"), binary);
    assert_eq!(installed(), integration_of("junegunn", "0.65.2"));
    let stamp = fs::read_to_string(tree.path("repo/remotes/fzf.batfiles-source"))
        .expect("the remote's stamp");
    assert!(stamp.contains("tag = \"v0.65.2\""), "{stamp}");
    assert!(stamp.contains("kind = \"forge-digest\""), "{stamp}");

    fs::write(&integration, "local edit").expect("mark the integration file");
    forge.forget();
    sync(&[]);
    assert_eq!(installed(), "local edit", "fzf-shell ran with nothing new");
    assert!(forge.asked().is_empty(), "{:?}", forge.asked());

    forge.publish(fzf_release("junegunn", "0.66.0", 121));
    sync(&[]);
    assert_eq!(installed(), "local edit", "the cached release was not used");
    sync(&["--refresh-remotes"]);
    assert_eq!(installed(), integration_of("junegunn", "0.66.0"));

    forge.forget();
    fs::remove_file(&integration).expect("the shell integration");
    sync(&["--refresh-remotes"]);
    assert!(forge.downloaded(121 + offset));
    assert_eq!(
        installed(),
        integration_of("junegunn", "0.66.0"),
        "refetching the same release did not run fzf-shell"
    );
}

/// Replace only the introductory remote, first with the explicit Linux pattern, then a pin.
#[cfg(all(unix, any(target_arch = "x86_64", target_arch = "aarch64")))]
#[test]
fn the_releases_guide_selects_a_linux_archive_and_pins_a_tag() {
    let [intro, pattern, pinned, ..] = releases_guide();
    assert!(pattern.contains("asset = \"fzf-*-linux_"), "{pattern}");
    assert!(pinned.contains("tag = \"v0.65.2\""), "{pinned}");
    let actions = &intro[intro.find("[[actions]]").expect("the guide's actions")..];
    let forge = ForgeServer::http_releases(vec![fzf_release("junegunn", "0.65.2", 101)]);
    forge.publish(fzf_release("junegunn", "0.66.0", 121));
    let tree = Tree::new();
    for (remote, version) in [(pattern, "0.66.0"), (pinned, "0.65.2")] {
        tree.write_manifest(&format!("{}\n{actions}", on_loopback_forge(&forge, remote)));
        tree.batfiles()
            .env("HOME", tree.path("home"))
            .arg("sync")
            .assert()
            .success();
        assert_eq!(
            fs::read_to_string(tree.home(".config/fzf/init.zsh")).expect("shell integration"),
            integration_of("junegunn", version)
        );
    }
}

/// The releases guide's fork: a variable names the repository's owner, and a machine value
/// switches it, and back again with the original's release from the cache and its archive
/// downloaded again.
#[cfg(unix)]
#[test]
fn the_releases_guide_follows_a_fork_named_by_a_variable() {
    let [_, _, _, fork, ..] = releases_guide();
    let forge = ForgeServer::http_releases(vec![
        fzf_release("junegunn", "0.65.2", 101),
        fzf_release("my-fork", "0.65.3", 111),
    ]);
    let tree = Tree::new();
    tree.write_manifest(&on_loopback_forge(&forge, fork));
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
    let [_, _, _, _, example, ..] = releases_guide();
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
