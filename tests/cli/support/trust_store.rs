//! A private authority installed in the macOS or Windows trust store. Linux's is exercised in the
//! pristine-machine container instead, which needs no change to the machine running the tests.

use super::Authority;

/// An authority installed as a trusted root in the platform's trust store, the way an
/// administrator installs a private CA, and removed again when dropped.
///
/// Installing changes the machine, not the test's temporary roots, so only a test run on a
/// disposable machine may use it.
pub(crate) struct TrustedRoot {
    /// The certificate file the store was given, which removal names on some platforms.
    file: std::path::PathBuf,
    name: String,
}

impl TrustedRoot {
    /// Trust `authority`, writing its certificate into `dir` to hand to the platform's tool.
    pub(crate) fn install(authority: &Authority, dir: &std::path::Path) -> Self {
        let root = Self {
            file: dir.join("authority.crt"),
            name: authority.name().to_owned(),
        };
        if cfg!(windows) {
            std::fs::write(&root.file, authority.der()).expect("the authority's certificate");
        } else {
            std::fs::write(&root.file, authority.pem()).expect("the authority's certificate");
        }
        root.trust();
        root
    }

    #[cfg(target_os = "macos")]
    fn trust(&self) {
        let file = self.file.to_str().expect("a UTF-8 path");
        // Changing admin trust settings otherwise waits for a password dialog, even as root, which
        // a machine with no one at it never answers. This leaves the machine allowing it.
        privileged(&[
            "security",
            "authorizationdb",
            "write",
            "com.apple.trust-settings.admin",
            "allow",
        ]);
        privileged(&[
            "security",
            "add-trusted-cert",
            "-d",
            "-r",
            "trustRoot",
            "-k",
            "/Library/Keychains/System.keychain",
            file,
        ]);
    }

    #[cfg(target_os = "macos")]
    fn distrust(&self) {
        let file = self.file.to_str().expect("a UTF-8 path");
        privileged_cleanup(&["security", "remove-trusted-cert", "-d", file]);
        privileged_cleanup(&[
            "security",
            "delete-certificate",
            "-c",
            &self.name,
            "/Library/Keychains/System.keychain",
        ]);
    }

    #[cfg(windows)]
    fn trust(&self) {
        let file = self.file.to_str().expect("a UTF-8 path");
        privileged(&["certutil", "-f", "-addstore", "Root", file]);
    }

    #[cfg(windows)]
    fn distrust(&self) {
        privileged_cleanup(&["certutil", "-delstore", "Root", &self.name]);
    }
}

impl Drop for TrustedRoot {
    fn drop(&mut self) {
        self.distrust();
    }
}

/// Run `command` as an administrator, failing the test if it fails.
fn privileged(command: &[&str]) {
    if let Err(failure) = as_administrator(command) {
        panic!("{failure}");
    }
}

/// Run `command` as an administrator while cleaning up, reporting a failure without panicking in
/// a `Drop` that may already be unwinding.
fn privileged_cleanup(command: &[&str]) {
    if let Err(failure) = as_administrator(command) {
        eprintln!("cleanup: {failure}");
    }
}

/// Run `command` as an administrator: directly on Windows, where the test must already be
/// elevated, and on macOS through `sudo` that must not prompt.
fn as_administrator(command: &[&str]) -> Result<(), String> {
    let mut process = if cfg!(target_os = "macos") {
        let mut process = std::process::Command::new("sudo");
        process.arg("-n").args(command);
        process
    } else {
        let mut process = std::process::Command::new(command[0]);
        process.args(&command[1..]);
        process
    };
    let output = process
        .output()
        .map_err(|error| format!("{command:?} did not run: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{command:?} failed: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}
