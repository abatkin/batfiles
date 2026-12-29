//! That a repository works the same in either manifest format, alone and including one in the
//! other, and that no directory may have a manifest in both.

use std::fs;
use std::path::{Path, PathBuf};

use crate::support::*;

/// A manifest format, by its file's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Native,
    Toml,
}

impl Format {
    const ALL: [Self; 2] = [Self::Native, Self::Toml];

    fn file(self) -> &'static str {
        match self {
            Self::Native => "batfiles.conf",
            Self::Toml => "batfiles.toml",
        }
    }

    /// The fixture repository `name` as a leaf.
    fn leaf(self, name: &str) -> Tree {
        match self {
            Self::Native => Tree::native_fixture(name),
            Self::Toml => Tree::fixture(name),
        }
    }

    /// The fixture repository `name` as a remote.
    fn origin(self, name: &str) -> BareRepo {
        match self {
            Self::Native => BareRepo::from_native_fixture(name),
            Self::Toml => BareRepo::from_fixture(name),
        }
    }
}

/// `text` with each of `paths` replaced by a name for it, and with every manifest named as the
/// TOML one.
fn neutral(text: &str, paths: &[(PathBuf, &str)]) -> String {
    let mut text = text.to_owned();
    for (path, name) in paths {
        text = text.replace(&display(path), name);
    }
    text.replace("batfiles.conf", "batfiles.toml")
}

/// What the commands that read a manifest print and leave in the home, with `paths` neutral.
fn behavior(tree: &Tree, paths: &[(PathBuf, &str)]) -> Vec<String> {
    let mut paths = paths.to_vec();
    paths.push((tree.path(""), "ROOT/"));
    let mut seen = Vec::new();
    for args in [
        &["sync", "--dry-run", "-vv"][..],
        &["sync", "-vv"],
        &["sync", "-v"],
        &["vars", "list"],
        &["vars", "eval", "${facts.os}"],
    ] {
        let assertion = tree.batfiles().args(args).assert();
        let output = assertion.get_output();
        seen.push(format!(
            "{args:?} exited with {:?}\n--- stdout\n{}--- stderr\n{}",
            output.status.code(),
            neutral(&stdout_of(&assertion), &paths),
            neutral(&stderr_of(&assertion), &paths),
        ));
    }
    seen.push(neutral(&installed(&tree.path("home")), &paths));
    seen
}

/// The files, directories, and links under `home`, with the contents of the files. Git's own
/// directories hold times, so they are only named.
fn installed(home: &Path) -> String {
    let mut found = String::new();
    let mut left = vec![home.to_path_buf()];
    while let Some(path) = left.pop() {
        let kind = fs::symlink_metadata(&path).expect("an installed node");
        found.push_str(&format!("{}: ", display(&path)));
        if kind.is_symlink() {
            found.push_str(&display(&fs::read_link(&path).expect("a link")));
        } else if kind.is_file() {
            found.push_str(&String::from_utf8_lossy(
                &fs::read(&path).expect("an installed file"),
            ));
        } else if !path.ends_with(".git") {
            let mut children: Vec<PathBuf> =
                entries(&path).iter().map(|name| path.join(name)).collect();
            left.append(&mut children);
        }
        found.push('\n');
    }
    found
}

/// Require that `behave` gives the same for the native format as for TOML, whose first command
/// must succeed.
fn same_in_both(name: &str, mut behave: impl FnMut(Format) -> Vec<String>) {
    let [native, mut toml] = Format::ALL.map(&mut behave);
    // The one other thing said in the manifest's own terms: which value an `edit-config` assigns.
    for seen in &mut toml {
        *seen = seen
            .replace(
                r#"["provider", "availableModels"]"#,
                "provider.availableModels",
            )
            .replace(r#"["editor.formatOnSave"]"#, r#""editor.formatOnSave""#);
    }
    assert!(
        toml[0].contains("exited with Some(0)"),
        "{name}: {}",
        toml[0]
    );
    for (native, toml) in native.iter().zip(&toml) {
        assert_eq!(native, toml, "{name} differs between the formats");
    }
}

// Symlink actions, which are Unix-only.
#[cfg(unix)]
#[test]
fn a_leaf_behaves_the_same_in_either_format() {
    for name in ["alpha", "beta", "corporate", "leaf"] {
        same_in_both(name, |format| behavior(&format.leaf(name), &[]));
    }
}

#[test]
fn a_leaf_that_clones_behaves_the_same_in_either_format() {
    let origin = BareRepo::new();
    let paths = [(origin.origin(), "ORIGIN")];
    same_in_both("cloning", |format| {
        let tree = format.leaf("cloning");
        tree.point_at_origin(&origin);
        behavior(&tree, &paths)
    });

    let plugin = display(&origin.another("zsh-syntax-highlighting"));
    let prompt = display(&origin.another("powerlevel10k"));
    same_in_both("clonelist", |format| {
        let tree = format.leaf("clonelist");
        for (placeholder, repository) in [("plugin", &plugin), ("prompt", &prompt)] {
            tree.point_file_at("manifests/zsh-plugins.txt", placeholder, repository);
        }
        behavior(&tree, &paths)
    });
}

#[test]
fn a_leaf_that_fetches_behaves_the_same_in_either_format() {
    let server = Server::new(&[
        ("/pathogen.vim", Reply::Bytes(b"\" pathogen\n".to_vec())),
        (
            "/starship.toml",
            Reply::Bytes(b"not the pinned bytes\n".to_vec()),
        ),
        (
            "/fzf.tar.gz",
            Reply::Bytes(tarball(&[Member::File(
                "fzf-0.1.0/README.md",
                0o644,
                "# fzf\n",
            )])),
        ),
    ]);
    same_in_both("fetching", |format| {
        let tree = format.leaf("fetching");
        tree.point_at(&server);
        behavior(&tree, &[])
    });
}

/// Every pairing of a leaf's format with that of what it includes.
fn pairings() -> impl Iterator<Item = (Format, Format)> {
    Format::ALL
        .into_iter()
        .flat_map(|leaf| Format::ALL.map(|included| (leaf, included)))
}

#[test]
fn a_leaf_behaves_the_same_whichever_format_it_includes() {
    let mut expected: Option<Vec<String>> = None;
    for (leaf, included) in pairings() {
        let origin = included.origin("corporate");
        let tree = leaf.leaf("inclusion");
        tree.point_at_origin(&origin);
        let seen = behavior(&tree, &[(origin.origin(), "ORIGIN")]);
        assert!(seen[0].contains("exited with Some(0)"), "{}", seen[0]);
        let expected = expected.get_or_insert_with(|| seen.clone());
        for (seen, expected) in seen.iter().zip(&*expected) {
            assert_eq!(seen, expected, "{leaf:?} including {included:?}");
        }
    }
}

// Symlink actions, which are Unix-only.
#[cfg(unix)]
#[test]
fn a_leaf_composing_two_remotes_behaves_the_same_in_either_format() {
    let mut expected: Option<Vec<String>> = None;
    for (leaf, included) in pairings() {
        let alpha = included.origin("alpha");
        // The other format, so that one leaf reads both.
        let beta = match included {
            Format::Native => Format::Toml,
            Format::Toml => Format::Native,
        }
        .origin("beta");
        let tree = leaf.leaf("composed");
        tree.point_remote_at("alpha", &alpha);
        tree.point_remote_at("beta", &beta);
        let seen = behavior(&tree, &[(alpha.origin(), "ALPHA"), (beta.origin(), "BETA")]);
        let expected = expected.get_or_insert_with(|| seen.clone());
        for (seen, expected) in seen.iter().zip(&*expected) {
            assert_eq!(seen, expected, "{leaf:?} including {included:?}");
        }
    }
}

/// A leaf in `leaf`'s format that includes `origin` as `corp`, overriding `profile`, which it
/// declares too.
fn overriding(leaf: Format, origin: &BareRepo) -> (Tree, String) {
    let url = display(&origin.origin());
    let manifest = match leaf {
        Format::Native => format!(
            "[remotes]\ncorporate: git '{url}'\n\n\
             [vars]\nprofile: personal\neditor: vi\n\n\
             [actions]\ncorp: include-remote corporate vars.profile=work\n"
        ),
        Format::Toml => format!(
            "[remotes.corporate]\ntype = \"git\"\nurl = '{url}'\n\n\
             [vars]\nprofile = \"personal\"\neditor = \"vi\"\n\n\
             [[actions]]\ntype = \"include-remote\"\nid = \"corp\"\nremote = \"corporate\"\n\
             vars = {{ profile = \"work\" }}\n"
        ),
    };
    let tree = match leaf {
        Format::Native => Tree::native(),
        Format::Toml => Tree::new(),
    };
    tree.write_manifest(&manifest);
    (tree, manifest)
}

/// A repository in `format` that declares three variables, one of them its own, and a directory
/// named for them.
fn declaring(format: Format) -> BareRepo {
    let origin = BareRepo::new();
    let manifest = match format {
        Format::Native => {
            "[vars]\nprofile: home\neditor: emacs\nshell: zsh\n\n\
             [actions]\ncache: create-dir ~/.cache/${profile}-${shell}\n"
        }
        Format::Toml => {
            "[vars]\nprofile = \"home\"\neditor = \"emacs\"\nshell = \"zsh\"\n\n\
             [[actions]]\ntype = \"create-dir\"\nid = \"cache\"\n\
             dest = \"~/.cache/${profile}-${shell}\"\n"
        }
    };
    origin.publish(format.file(), manifest, "the corporate repository");
    origin
}

#[test]
fn each_origin_is_the_file_that_declares_the_variable() {
    for (leaf, included) in pairings() {
        let origin = declaring(included);
        let (tree, _) = overriding(leaf, &origin);
        let assertion = tree.batfiles().args(["sync", "-vv"]).assert().success();
        let stderr = stderr_of(&assertion);
        let (leaf, included) = (leaf.file(), included.file());
        for expected in [
            // The leaf's own scope.
            format!("  profile = \"personal\" ({leaf})\n"),
            // The inclusion's: its override, and what only the remote declares.
            format!(
                "  profile = \"work\" (include-remote `corp`; over {leaf}, {included} of include-remote `corp`)\n"
            ),
            format!("  shell   = \"zsh\" ({included} of include-remote `corp`)\n"),
        ] {
            assert!(stderr.contains(&expected), "no `{expected}` in:\n{stderr}");
        }
        assert!(tree.home(".cache/work-zsh").is_dir());
    }
}

#[test]
fn a_contributed_action_is_applied_alone_across_formats() {
    for (leaf, included) in pairings() {
        let origin = declaring(included);
        let (tree, _) = overriding(leaf, &origin);
        tree.batfiles().arg("sync").assert().success();
        fs::remove_dir(tree.home(".cache/work-zsh")).expect("what the inclusion made");

        let assertion = tree
            .batfiles()
            .args(["apply-action", "--id", "corp.cache", "-v"])
            .assert()
            .success();

        assert!(stderr_of(&assertion).contains("create-dir corp.cache"));
        assert!(tree.home(".cache/work-zsh").is_dir());
    }
}

#[test]
fn a_contributed_action_without_an_id_is_placed_in_the_manifest_that_declares_it() {
    for (leaf, included) in pairings() {
        let origin = BareRepo::new();
        let manifest = match included {
            Format::Native => {
                "[actions]\ncreate-dir ~/${nope}\ncache: create-dir ~/.cache/x group=dirs\n"
            }
            Format::Toml => {
                "[[actions]]\ntype = \"create-dir\"\ndest = \"~/${nope}\"\n\n\
                 [[actions]]\ntype = \"create-dir\"\nid = \"cache\"\ngroup = \"dirs\"\n\
                 dest = \"~/.cache/x\"\n"
            }
        };
        origin.publish(included.file(), manifest, "the corporate repository");
        let (tree, _) = overriding(leaf, &origin);

        let stderr = stderr_of(&tree.batfiles().arg("sync").assert().code(1));

        let (leaf, included) = (leaf.file(), included.file());
        let place = format!("create-dir action 1 (from {included} of include-remote `corp`): dest");
        assert!(stderr.contains(&place), "no `{place}` in:\n{stderr}");
        // What to change is still the leaf's.
        assert!(
            stderr.contains(&format!("to [vars] in {leaf}, run")),
            "{stderr}"
        );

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
}

#[test]
fn a_leaf_is_cloned_and_opens_its_inclusion_across_formats() {
    for (leaf, included) in pairings() {
        let corporate = declaring(included);
        let (_, manifest) = overriding(leaf, &corporate);
        let origin = BareRepo::new();
        origin.publish(leaf.file(), &manifest, "a leaf");
        let tree = Tree::roots();

        tree.batfiles()
            .args(["clone", &display(&origin.origin())])
            .assert()
            .success();

        assert!(tree.path("repo").join(leaf.file()).is_file());
        assert!(tree.home(".cache/work-zsh").is_dir());
    }
}

#[test]
fn vars_list_reads_only_the_leaf_and_never_opens_an_inclusion() {
    for (leaf, included) in pairings() {
        let origin = declaring(included);
        let (tree, _) = overriding(leaf, &origin);
        let file = leaf.file();
        let listed = format!("editor  = \"vi\" ({file})\nprofile = \"personal\" ({file})\n");

        // Before anything materializes the remote, and after its manifest stops loading.
        let assertion = tree.batfiles().args(["vars", "list"]).assert().success();
        assert_eq!(stdout_of(&assertion), listed);
        assert!(!tree.path("repo/remotes").exists());

        tree.batfiles().arg("sync").assert().success();
        fs::write(
            tree.path("repo/remotes/corporate").join(included.file()),
            "[nonsense\n",
        )
        .expect("a broken manifest");
        let assertion = tree.batfiles().args(["vars", "list"]).assert().success();
        assert_eq!(stdout_of(&assertion), listed);
    }
}

/// Require that `stderr` refuses `directory` for having both manifests.
fn assert_both_named(stderr: &str, directory: &Path) {
    assert!(
        stderr.contains(&format!(
            "{} has both batfiles.conf and batfiles.toml",
            display(directory)
        )),
        "{stderr}"
    );
}

#[test]
fn a_leaf_with_both_manifests_is_refused_however_it_is_selected() {
    let tree = Tree::new();
    // Neither is read, so what is in them does not matter.
    fs::write(tree.path("repo/batfiles.conf"), "[nonsense\n").expect("a second manifest");

    let stderr = stderr_of(&tree.batfiles().arg("sync").assert().code(1));
    assert_both_named(&stderr, &tree.path("repo"));

    // A repository at the default place, which discovery must not fall back to.
    let fallback = tree.home("dotfiles");
    fs::create_dir(&fallback).expect("a repository");
    fs::write(fallback.join("batfiles.toml"), one_create_dir("~/made")).expect("a manifest");
    let assertion = tree
        .batfiles()
        .env_remove("BATFILES_DIR")
        .current_dir(tree.path("repo"))
        .arg("sync")
        .assert()
        .code(1);
    assert_both_named(&stderr_of(&assertion), &tree.path("repo"));
    assert!(!tree.home("made").exists());
}

#[test]
fn a_native_manifest_in_the_working_directory_selects_it_even_if_it_cannot_be_read() {
    let tree = Tree::native();
    let fallback = tree.home("dotfiles");
    fs::create_dir(&fallback).expect("a repository");
    fs::write(fallback.join("batfiles.toml"), one_create_dir("~/fallback")).expect("a manifest");
    let sync = || {
        let mut command = tree.batfiles();
        command
            .env_remove("BATFILES_DIR")
            .current_dir(tree.path("repo"))
            .arg("sync");
        command
    };

    tree.write_manifest("[actions]\n- create-dir ~/selected\n");
    sync().assert().success();
    assert!(tree.home("selected").is_dir());

    tree.write_manifest("[nonsense\n");
    let stderr = stderr_of(&sync().assert().code(1));
    assert!(stderr.contains(&display(&tree.manifest())), "{stderr}");

    fs::remove_file(tree.manifest()).expect("the manifest");
    fs::create_dir(tree.path("repo/batfiles.conf")).expect("a directory with its name");
    let stderr = stderr_of(&sync().assert().code(1));
    assert!(
        stderr.contains(&display(&tree.path("repo/batfiles.conf"))),
        "{stderr}"
    );
    assert!(!tree.home("fallback").exists());
}

#[test]
fn an_opened_inclusion_with_both_manifests_is_refused() {
    let origin = declaring(Format::Toml);
    origin.publish("batfiles.conf", "", "a second manifest");
    let (tree, _) = overriding(Format::Toml, &origin);

    let stderr = stderr_of(&tree.batfiles().arg("sync").assert().code(1));

    assert_both_named(&stderr, &tree.path("repo/remotes/corporate"));
    assert!(!tree.home(".cache").exists());
}

#[test]
fn a_clone_with_both_manifests_is_kept_and_refused() {
    let origin = declaring(Format::Toml);
    origin.publish("batfiles.conf", "", "a second manifest");
    let tree = Tree::roots();

    let assertion = tree
        .batfiles()
        .args(["clone", &display(&origin.origin())])
        .assert()
        .code(1);

    assert_both_named(&stderr_of(&assertion), &tree.path("repo"));
    assert!(tree.path("repo/.git").is_dir());
    assert!(!tree.home(".cache").exists());
}
