//! Shared fixtures for the CLI test target.

mod archive;
mod filesystem;
#[cfg(unix)]
mod forge;
mod git;
mod http;
mod manifests;
mod runs;
#[path = "../../common/stand_in.rs"]
mod stand_in;
mod tls;
mod tree;
#[cfg(any(target_os = "macos", windows))]
mod trust_store;

pub(crate) use archive::{
    Member, Stream, as_if_made_on_windows, compressed_tarball, gzipped, multi_member_tarball,
    plain_tarball, tarball, v7_tarball, with_entry_encrypted, with_entry_method, zip_archive,
};
pub(crate) use filesystem::{
    backup_of, backups_of, canonical, copy_tree, display, entries, fixture_tree, snapshot, written,
};
#[cfg(unix)]
pub(crate) use filesystem::{link_target, mkfifo};
#[cfg(unix)]
pub(crate) use forge::{ForgeAsset, ForgeRelease, ForgeServer};
pub(crate) use git::{BareRepo, branch_of, git};
pub(crate) use http::{Reply, Server, server_that_hangs_up};
#[cfg(unix)]
pub(crate) use manifests::LEAF_ORDERED_PAIR;
pub(crate) use manifests::{
    CORPORATE_ACTIONS, CorporateAction, assert_leaf_portable_actions, installed_corporate,
    nested_tables, one_copy, one_copy_dir, one_create_dir, one_symlink, one_symlink_dir, rejected,
    seeded_repository_in_the_home,
};
pub(crate) use runs::{fails, ok, runs_document, runs_toml, succeeded, write_runs};
pub(crate) use stand_in::stand_in as compiled_stand_in;
pub(crate) use tls::{Authority, Groups, HttpsServer};
pub(crate) use tree::Tree;
#[cfg(any(target_os = "macos", windows))]
pub(crate) use trust_store::TrustedRoot;

use assert_cmd::Command;

/// Build a batfiles command with color, variable-override, and proxy environment inputs cleared.
pub(crate) fn batfiles() -> Command {
    batfiles_at(&assert_cmd::cargo::cargo_bin("batfiles"))
}

/// [`batfiles`], running the copy of the binary at `program`.
pub(crate) fn batfiles_at(program: &std::path::Path) -> Command {
    let mut command = Command::new(program);
    // The tests must not inherit the developer's own color environment or release base.
    command
        .env_remove("BATFILES_COLOR")
        .env_remove("NO_COLOR")
        .env_remove("BATFILES_BASE")
        // Git's system configuration, such as the `core.autocrlf` a Windows runner sets, would
        // change what a clone checks out.
        .env("GIT_CONFIG_NOSYSTEM", "1");
    // Remove inherited overrides, including non-UTF-8 variables.
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("BATFILES_VAR_") {
            command.env_remove(&key);
        }
    }
    // Keep fixture requests on the loopback interface.
    for proxy in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ] {
        command.env_remove(proxy);
    }
    command
}

/// `listing`, which says once how long ago a value was cached, without that age: a slow run can make
/// it more than `just now`.
#[cfg(unix)]
pub(crate) fn without_age(listing: &str) -> String {
    let (before, rest) = listing.split_once("cached ").expect("a cached value");
    let (age, after) = rest.split_once(')').expect("the end of the note");
    let count = age
        .strip_suffix(" ago")
        .and_then(|age| age.strip_suffix(['s', 'm', 'h', 'd']));
    assert!(
        age == "just now" || count.is_some_and(|count| count.parse::<u32>().is_ok()),
        "no age: {listing}"
    );
    format!("{before}cached){after}")
}

/// Encode `path` as a `file://` URL, escaping percent signs, spaces, `#`, and `?`.
pub(crate) fn file_url(path: &std::path::Path) -> String {
    let path = path.to_str().expect("fixture paths are UTF-8");
    // A canonical Windows path's `\\?\` prefix names the same file without it.
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    let mut url = String::from("file://");
    // On Windows an absolute path starts with its drive, and a URL path with `/`.
    if !path.starts_with('/') {
        url.push('/');
    }
    for character in path.replace('\\', "/").chars() {
        match character {
            '%' => url.push_str("%25"),
            ' ' => url.push_str("%20"),
            '?' => url.push_str("%3F"),
            '#' => url.push_str("%23"),
            other => url.push(other),
        }
    }
    url
}

/// The SHA-256 of `bytes`, as a manifest or `SHA256SUMS` writes it.
pub(crate) fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest as _, Sha256};

    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The cache's `from` for a resolution, as a quoted TOML string: the fingerprint of `fields`, an
/// inline table holding the resolved `command` and `capture`. See `docs/state.md`.
#[cfg(unix)]
pub(crate) fn fingerprint(fields: &str) -> String {
    use sha2::{Digest as _, Sha256};

    let table: toml::Table = toml::from_str(&format!("from = {fields}")).expect("an inline table");
    let fields = table["from"].as_table().expect("an inline table");
    let text = |name: &str| fields[name].as_str().expect("a string").to_owned();
    let mut sequence = vec!["command".to_owned(), text("capture")];
    match &fields["command"] {
        toml::Value::String(line) => sequence.extend(["shell".to_owned(), line.clone()]),
        toml::Value::Array(args) => {
            sequence.push("args".to_owned());
            sequence.extend(
                args.iter()
                    .map(|arg| arg.as_str().expect("a string").to_owned()),
            );
        }
        other => panic!("not a command: {other}"),
    }
    let mut hasher = Sha256::new();
    for field in &sequence {
        hasher.update((field.len() as u64).to_le_bytes());
        hasher.update(field.as_bytes());
    }
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("\"{digest}\"")
}

pub(crate) fn stderr_of(assertion: &assert_cmd::assert::Assert) -> String {
    String::from_utf8_lossy(&assertion.get_output().stderr).into_owned()
}

pub(crate) fn stdout_of(assertion: &assert_cmd::assert::Assert) -> String {
    String::from_utf8_lossy(&assertion.get_output().stdout).into_owned()
}
