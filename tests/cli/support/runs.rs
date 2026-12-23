//! `runs.toml` fixtures, and running a command for its standard error.

use std::fs;
use std::path::PathBuf;

use jiff::Timestamp;

use super::{Tree, stderr_of};

/// Where `runs.toml` is, whether or not a run has written it.
pub(crate) fn runs_toml(tree: &Tree) -> PathBuf {
    tree.path("state/runs.toml")
}

/// What `runs.toml` holds, which must exist.
pub(crate) fn runs_document(tree: &Tree) -> String {
    fs::read_to_string(runs_toml(tree)).expect("runs.toml should exist")
}

/// Put `document` in place as `runs.toml`.
pub(crate) fn write_runs(tree: &Tree, document: &str) {
    fs::create_dir_all(tree.path("state")).expect("a state directory");
    fs::write(runs_toml(tree), document).expect("runs.toml");
}

/// A `runs.toml` saved in generation 1, in which each of `ids` succeeded at `at`.
pub(crate) fn succeeded(ids: &[&str], at: Timestamp) -> String {
    let mut document = "generation = 1\n".to_owned();
    for id in ids {
        document.push_str(&format!(
            "\n[actions.{id}]\nlast-success = \"{at}\"\nsuccess-generation = 1\n"
        ));
    }
    document
}

/// Run `args` and require success, returning standard error.
pub(crate) fn ok(tree: &Tree, args: &[&str]) -> String {
    let assertion = tree.batfiles().args(args).assert().success();
    stderr_of(&assertion)
}

/// Run `args` and require exit status 1, returning standard error.
pub(crate) fn fails(tree: &Tree, args: &[&str]) -> String {
    let assertion = tree.batfiles().args(args).assert().code(1);
    stderr_of(&assertion)
}
