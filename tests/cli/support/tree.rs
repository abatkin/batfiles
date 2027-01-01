//! Temporary repository, home, config, and cache roots.

use super::{BareRepo, Server, batfiles, canonical, copy_tree, display, fixture_tree};
use assert_cmd::Command;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// Temporary repository, home, config, and cache roots for CLI tests.
pub(crate) struct Tree {
    /// Held so the directory lives as long as the tree.
    _dir: TempDir,
    /// The directory's canonical path, which is how batfiles and the shell report a working
    /// directory reached through a symlink, such as macOS's `/var`.
    root: PathBuf,
}

impl Tree {
    /// Create sibling roots with an empty leaf manifest.
    pub(crate) fn new() -> Self {
        let tree = Self::roots();
        tree.repository("repo");
        tree
    }

    /// Create roots and copy `tests/fixtures/<name>` into the leaf repository.
    pub(crate) fn fixture(name: &str) -> Self {
        let tree = Self::roots();
        copy_tree(&fixture_tree(name), &tree.path("repo"));
        tree
    }

    /// Create home, config, and cache directories, leaving the repository path absent.
    pub(crate) fn roots() -> Self {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let root = canonical(dir.path());
        for name in ["home", "config", "cache"] {
            fs::create_dir(root.join(name)).expect("a root directory");
        }
        Self { _dir: dir, root }
    }

    pub(crate) fn path(&self, relative: &str) -> PathBuf {
        self.root.join(native(relative))
    }

    /// The tree the four roots sit in, for the cases that run from inside it.
    #[cfg(unix)]
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// Create a repository directory holding an empty manifest, and return it.
    pub(crate) fn repository(&self, relative: &str) -> PathBuf {
        let repo = self.path(relative);
        fs::create_dir_all(&repo).expect("a repository directory");
        fs::write(repo.join("batfiles.conf"), "").expect("a manifest");
        repo
    }

    /// The leaf manifest, which need not exist.
    pub(crate) fn manifest(&self) -> PathBuf {
        self.path("repo").join("batfiles.conf")
    }

    /// Replace the leaf manifest.
    pub(crate) fn write_manifest(&self, contents: &str) {
        fs::write(self.manifest(), contents).expect("a manifest");
    }

    /// Add `attributes` to the one-line record of the manifest that starts with `record`.
    pub(crate) fn extend_record(&self, record: &str, attributes: &str) {
        let manifest = fs::read_to_string(self.manifest()).expect("the manifest");
        let line = manifest
            .lines()
            .find(|line| line.starts_with(record))
            .unwrap_or_else(|| panic!("the manifest has no `{record}`"));
        self.write_manifest(&manifest.replacen(line, &format!("{line} {attributes}"), 1));
    }

    /// Point a copied fixture's `{server}` placeholders at a running server.
    pub(crate) fn point_at(&self, server: &Server) {
        self.fill_in("server", server.address());
    }

    /// Replace `{origin}` placeholders in the manifest with the bare repository path.
    pub(crate) fn point_at_origin(&self, origin: &BareRepo) {
        self.fill_in("origin", &display(&origin.origin()));
    }

    #[cfg(unix)]
    /// Replace a named manifest placeholder with the bare repository path.
    pub(crate) fn point_remote_at(&self, placeholder: &str, origin: &BareRepo) {
        self.fill_in(placeholder, &display(&origin.origin()));
    }

    /// Replace a named placeholder in a repository file.
    pub(crate) fn point_file_at(&self, relative: &str, placeholder: &str, value: &str) {
        Self::fill_in_file(
            &self.path("repo").join(native(relative)),
            placeholder,
            value,
        );
    }

    /// Replace every `{placeholder}` in the leaf manifest; panic if none exists.
    fn fill_in(&self, placeholder: &str, value: &str) {
        Self::fill_in_file(&self.manifest(), placeholder, value);
    }

    fn fill_in_file(path: &Path, placeholder: &str, value: &str) {
        let text = fs::read_to_string(path).expect("the fixture file");
        let written = format!("{{{placeholder}}}");
        assert!(
            text.contains(&written),
            "{} has no `{written}` to point at anything",
            path.display()
        );
        fs::write(path, text.replace(&written, value)).expect("the fixture file");
    }

    /// Put a file in the leaf repository, and return where it landed.
    pub(crate) fn repo_file(&self, relative: &str, contents: &str) -> PathBuf {
        let path = self.path("repo").join(native(relative));
        fs::create_dir_all(path.parent().expect("a parent")).expect("a source directory");
        fs::write(&path, contents).expect("a source file");
        path
    }

    /// A path inside the selected home, which need not exist.
    pub(crate) fn home(&self, relative: &str) -> PathBuf {
        self.path("home").join(native(relative))
    }

    /// The machine-local disabled lists, which need not exist.
    pub(crate) fn disabled(&self) -> PathBuf {
        self.path("config").join("disabled.toml")
    }

    /// `disabled.toml` as it stands, which a command must have written.
    pub(crate) fn disabled_document(&self) -> String {
        fs::read_to_string(self.disabled()).expect("disabled.toml should exist")
    }

    /// Put a `disabled.toml` in place verbatim, including shapes batfiles would
    /// never write itself.
    pub(crate) fn write_disabled(&self, document: &str) {
        fs::write(self.disabled(), document).expect("a disabled document");
    }

    /// The machine-local variable values, which need not exist.
    pub(crate) fn machine_vars(&self) -> PathBuf {
        self.path("config").join("vars.toml")
    }

    /// `vars.toml` as it stands, which a command must have written.
    pub(crate) fn machine_vars_document(&self) -> String {
        fs::read_to_string(self.machine_vars()).expect("vars.toml should exist")
    }

    /// Put a `vars.toml` in place verbatim, including shapes batfiles would
    /// never write itself.
    pub(crate) fn write_machine_vars(&self, document: &str) {
        fs::write(self.machine_vars(), document).expect("a vars document");
    }

    /// Put a machine-local `data.toml` in place verbatim.
    pub(crate) fn write_machine_data(&self, document: &str) {
        fs::write(self.path("config").join("data.toml"), document).expect("a data document");
    }

    /// The lock file this tree's commands take.
    pub(crate) fn run_lock(&self) -> PathBuf {
        self.path("cache").join("run.lock")
    }

    /// Hold the tree's run lock, as another batfiles run would, until the file is dropped.
    pub(crate) fn hold_run_lock(&self) -> File {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.run_lock())
            .expect("the lock file");
        file.try_lock().expect("the lock, which no run holds yet");
        file
    }

    /// The names in the cache root, sorted.
    #[cfg(unix)]
    pub(crate) fn cache_entries(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.path("cache"))
            .expect("the cache root")
            .map(|entry| {
                let entry = entry.expect("a cache root entry");
                entry.file_name().to_string_lossy().into_owned()
            })
            .collect();
        names.sort();
        names
    }

    /// A command with all five roots selected inside this tree.
    pub(crate) fn batfiles(&self) -> Command {
        self.selecting_roots(batfiles())
    }

    /// `program`, which runs batfiles in turn, with the environment [`Self::batfiles`] gives it.
    #[cfg(unix)]
    pub(crate) fn batfiles_through(&self, program: &str) -> Command {
        self.selecting_roots(super::batfiles_at(std::path::Path::new(program)))
    }

    /// Run `sync --interactive` with one conflict, and give `answer` once `meanwhile` has run with
    /// the question asked. Returns the exit status and standard error.
    pub(crate) fn sync_answering(
        &self,
        answer: &str,
        meanwhile: impl FnOnce(),
    ) -> (Option<i32>, String) {
        use std::io::{Read as _, Write as _};
        use std::process::Stdio;

        let mut child = std::process::Command::new(assert_cmd::cargo::cargo_bin("batfiles"))
            .args(["sync", "--interactive"])
            .env("BATFILES_HOME", self.path("home"))
            .env("BATFILES_DIR", self.path("repo"))
            .env("BATFILES_CONFIG_DIR", self.path("config"))
            .env("BATFILES_CACHE_DIR", self.path("cache"))
            .env("BATFILES_STATE_DIR", self.path("state"))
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
        meanwhile();
        let mut stdin = child.stdin.take().expect("a piped standard input");
        writeln!(stdin, "{answer}").expect("the answer");
        stderr.read_to_end(&mut said).expect("the rest");
        let status = child.wait().expect("batfiles exits");
        (status.code(), String::from_utf8_lossy(&said).into_owned())
    }

    /// `command` with all five roots selected inside this tree.
    fn selecting_roots(&self, mut command: Command) -> Command {
        command
            .env("BATFILES_HOME", self.path("home"))
            .env("BATFILES_DIR", self.path("repo"))
            .env("BATFILES_CONFIG_DIR", self.path("config"))
            .env("BATFILES_CACHE_DIR", self.path("cache"))
            .env("BATFILES_STATE_DIR", self.path("state"))
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_CACHE_HOME")
            .env_remove("XDG_STATE_HOME");
        command
    }
}

/// A relative path a test writes with `/`, in this platform's separators, so a path built from it
/// reads as batfiles prints one.
fn native(relative: &str) -> String {
    relative.replace('/', std::path::MAIN_SEPARATOR_STR)
}
