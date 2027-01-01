//! Scripts that no other test here runs, by a relative path and with `CDPATH` exported, as
//! [`script`] runs the rest.

use assert_cmd::Command;
use tempfile::TempDir;

use super::support::{executable, script, stderr_of};

/// Stops at the version, after reading the one in `Cargo.toml`.
#[test]
fn the_build_script_finds_the_repository() {
    let assertion = script("binary.sh", &["a-target", "", "", "0.0.0-not-this-one"])
        .assert()
        .failure();
    let stderr = stderr_of(&assertion);
    let read = concat!(
        "neither the Cargo.toml version ",
        env!("CARGO_PKG_VERSION"),
        " nor"
    );
    assert!(stderr.contains(read), "{stderr}");
}

/// With a container runtime that does nothing, this stages the whole build context.
#[test]
fn the_container_test_finds_its_files() {
    let bin = TempDir::new().expect("a scratch directory");
    executable(&bin.path().join("docker"), "exit 0\n");
    let path = std::env::var("PATH").expect("a PATH");
    Command::new("bash")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("CDPATH", ".")
        .env("PATH", format!("{}:{path}", bin.path().display()))
        .env("BATFILES_DOCKER_BINARY", "built")
        .arg("tests/docker/run.sh")
        .assert()
        .success();
}
