//! CLI tests for HTTPS transfers: the key exchange batfiles negotiates, and the platform trust
//! store it validates certificates against.

use std::fs;

use crate::support::*;

/// What the server serves, at `/tool.conf`.
const BODY: &[u8] = b"fetched over TLS\n";

/// A tree whose manifest fetches `/tool.conf` from `server` into `~/tool.conf`.
fn fetching(server: &HttpsServer) -> Tree {
    let tree = Tree::new();
    tree.write_manifest(&format!(
        r#"[[actions]]
type = "fetch-file"
source = "{}/tool.conf"
dest = "~/tool.conf"
"#,
        server.address()
    ));
    tree
}

/// `sync` in `tree`, with no certificate-file or certificate-directory override from the
/// environment running the tests.
fn sync(tree: &Tree) -> assert_cmd::Command {
    let mut command = tree.batfiles();
    command
        .arg("sync")
        .env_remove("SSL_CERT_FILE")
        .env_remove("SSL_CERT_DIR");
    command
}

/// `sync` in `tree`, trusting `authority` through the certificate file the Linux trust store
/// honors, so the fetch needs no change to the machine.
#[cfg(target_os = "linux")]
fn sync_trusting(tree: &Tree, authority: &Authority) -> assert_cmd::Command {
    let bundle = tree.path("authority.pem");
    fs::write(&bundle, authority.pem()).expect("the authority's certificate");
    let mut command = sync(tree);
    command.env("SSL_CERT_FILE", bundle);
    command
}

#[cfg(target_os = "linux")]
#[test]
fn an_https_fetch_negotiates_the_hybrid_post_quantum_key_exchange() {
    let authority = Authority::fresh();
    let server = HttpsServer::start(&authority, Groups::HybridAndClassical, "/tool.conf", BODY);
    let tree = fetching(&server);

    sync_trusting(&tree, &authority).assert().success();

    assert_eq!(
        fs::read(tree.home("tool.conf")).expect("the fetched file"),
        BODY
    );
    assert_eq!(server.negotiated(), [rustls::NamedGroup::X25519MLKEM768]);
}

#[cfg(target_os = "linux")]
#[test]
fn an_https_fetch_falls_back_to_a_classical_key_exchange() {
    let authority = Authority::fresh();
    let server = HttpsServer::start(&authority, Groups::Classical, "/tool.conf", BODY);
    let tree = fetching(&server);

    sync_trusting(&tree, &authority).assert().success();

    assert_eq!(
        fs::read(tree.home("tool.conf")).expect("the fetched file"),
        BODY
    );
    assert_eq!(server.negotiated(), [rustls::NamedGroup::X25519]);
}

/// A private authority is refused until the platform trusts it, and then accepted with no
/// batfiles configuration, negotiating the hybrid key exchange or falling back to a classical one
/// through each platform's own verifier. This installs the authority in the machine's trust store, so it runs
/// only when asked for, on a disposable machine: `task test:trust-store`. Linux's trust store is
/// the pristine-machine container's `tls-scenario`.
#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "changes the machine's trust store; run `task test:trust-store` on a disposable machine"]
fn a_private_authority_is_trusted_once_the_platform_trusts_it() {
    let authority = Authority::fresh();
    let server = HttpsServer::start(&authority, Groups::HybridAndClassical, "/tool.conf", BODY);
    let tree = fetching(&server);

    let refused = sync(&tree).assert().failure();
    let stderr = stderr_of(&refused);
    assert!(stderr.contains("certificate"), "{stderr}");
    assert!(!tree.home("tool.conf").exists());

    let certificates = tempfile::tempdir().expect("a temporary directory");
    let _trusted = TrustedRoot::install(&authority, certificates.path());
    sync(&tree).assert().success();

    assert_eq!(
        fs::read(tree.home("tool.conf")).expect("the fetched file"),
        BODY
    );
    // The refused handshake never completed.
    assert_eq!(server.negotiated(), [rustls::NamedGroup::X25519MLKEM768]);

    // The platform's trust holds for a server with only a classical group, too.
    let classical = HttpsServer::start(&authority, Groups::Classical, "/tool.conf", BODY);
    let tree = fetching(&classical);
    sync(&tree).assert().success();
    assert_eq!(
        fs::read(tree.home("tool.conf")).expect("the fetched file"),
        BODY
    );
    assert_eq!(classical.negotiated(), [rustls::NamedGroup::X25519]);
}
