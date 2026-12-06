//! Loopback HTTPS servers with certificates from a fresh private certificate authority.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose,
};
use rustls::crypto::aws_lc_rs::{self, kx_group};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{NamedGroup, ServerConfig, ServerConnection, StreamOwned};
use time::OffsetDateTime;

/// The host every certificate is issued for, and the one a fixture URL names.
const HOST: &str = "localhost";

/// How long the server waits on a stalled client before dropping the connection.
const IDLE: Duration = Duration::from_secs(10);

/// A private certificate authority generated for one test, trusted by nothing until a test
/// installs it.
pub(crate) struct Authority {
    certificate: rcgen::Certificate,
    issuer: Issuer<'static, KeyPair>,
    name: String,
}

impl Authority {
    /// A new authority with its own key and a name no other run shares.
    pub(crate) fn fresh() -> Self {
        let now = OffsetDateTime::now_utc();
        let name = format!(
            "batfiles test CA {}-{}",
            std::process::id(),
            now.unix_timestamp_nanos()
        );
        let mut params = CertificateParams::new(Vec::new()).expect("authority parameters");
        params.distinguished_name.push(DnType::CommonName, &name);
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
            KeyUsagePurpose::DigitalSignature,
        ];
        params.not_before = now - time::Duration::days(1);
        params.not_after = now + time::Duration::days(30);
        let key = KeyPair::generate().expect("an authority key");
        let certificate = params.self_signed(&key).expect("a self-signed authority");
        Self {
            certificate,
            issuer: Issuer::new(params, key),
            name,
        }
    }

    /// The authority's certificate, PEM-encoded.
    pub(crate) fn pem(&self) -> String {
        self.certificate.pem()
    }

    /// The authority's certificate, DER-encoded.
    pub(crate) fn der(&self) -> &[u8] {
        self.certificate.der()
    }

    /// The common name the authority's certificate carries.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// A server certificate for [`HOST`], valid for a month, and its key.
    fn issue(&self) -> (CertificateDer<'static>, PrivateKeyDer<'static>) {
        let now = OffsetDateTime::now_utc();
        let mut params =
            CertificateParams::new(vec![HOST.to_owned()]).expect("server certificate parameters");
        params.distinguished_name.push(DnType::CommonName, HOST);
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.not_before = now - time::Duration::days(1);
        params.not_after = now + time::Duration::days(30);
        let key = KeyPair::generate().expect("a server key");
        let certificate = params
            .signed_by(&key, &self.issuer)
            .expect("a server certificate");
        (
            certificate.der().clone(),
            PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
        )
    }
}

/// The key exchange groups a server offers.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Groups {
    /// The AWS-LC provider's defaults: the hybrid `X25519MLKEM768` and the classical groups.
    HybridAndClassical,
    /// `X25519` alone.
    Classical,
}

/// A loopback HTTPS server answering one path with one body, which records the key exchange group
/// of every handshake it completes.
pub(crate) struct HttpsServer {
    address: String,
    negotiated: Arc<Mutex<Vec<NamedGroup>>>,
}

impl HttpsServer {
    /// Serve `body` at `path` with a certificate `authority` issues for `localhost`.
    pub(crate) fn start(
        authority: &Authority,
        groups: Groups,
        path: &'static str,
        body: &[u8],
    ) -> Self {
        let mut provider = aws_lc_rs::default_provider();
        if let Groups::Classical = groups {
            provider.kx_groups = vec![kx_group::X25519];
        }
        let (certificate, key) = authority.issue();
        let config = Arc::new(
            ServerConfig::builder_with_provider(Arc::new(provider))
                .with_safe_default_protocol_versions()
                .expect("the provider's protocol versions")
                .with_no_client_auth()
                .with_single_cert(vec![certificate], key)
                .expect("a server configuration"),
        );

        let listener = TcpListener::bind("127.0.0.1:0").expect("a local socket");
        let port = listener.local_addr().expect("its address").port();
        let negotiated = Arc::new(Mutex::new(Vec::new()));
        {
            let negotiated = Arc::clone(&negotiated);
            let body = body.to_vec();
            // Serve until the test process exits.
            std::thread::spawn(move || {
                for socket in listener.incoming().flatten() {
                    serve(&config, socket, path, &body, &negotiated);
                }
            });
        }
        Self {
            address: format!("https://{HOST}:{port}"),
            negotiated,
        }
    }

    /// Where the server is, as a manifest writes it: `https://localhost:<port>`.
    pub(crate) fn address(&self) -> &str {
        &self.address
    }

    /// The key exchange group of each completed handshake, in order.
    pub(crate) fn negotiated(&self) -> Vec<NamedGroup> {
        self.negotiated.lock().expect("the handshakes").clone()
    }
}

/// Answer one connection: complete the handshake, record its group, and answer one request.
fn serve(
    config: &Arc<ServerConfig>,
    mut socket: TcpStream,
    path: &str,
    body: &[u8],
    negotiated: &Mutex<Vec<NamedGroup>>,
) {
    let _ = socket.set_read_timeout(Some(IDLE));
    let _ = socket.set_write_timeout(Some(IDLE));
    let mut connection = ServerConnection::new(Arc::clone(config)).expect("a TLS connection");
    while connection.is_handshaking() {
        // A client that rejects the certificate ends the handshake here.
        if connection.complete_io(&mut socket).is_err() {
            return;
        }
    }
    if let Some(group) = connection.negotiated_key_exchange_group() {
        negotiated
            .lock()
            .expect("the handshakes")
            .push(group.name());
    }

    let mut stream = BufReader::new(StreamOwned::new(connection, socket));
    let mut request = String::new();
    if stream.read_line(&mut request).is_err() {
        return;
    }
    // The headers, which nothing here needs.
    loop {
        let mut header = String::new();
        match stream.read_line(&mut header) {
            Ok(0) | Err(_) => return,
            Ok(_) if header == "\r\n" => break,
            Ok(_) => {}
        }
    }
    let wanted = request.split(' ').nth(1) == Some(path);
    let (status, body) = if wanted {
        ("200 OK", body)
    } else {
        ("404 Not Found", &b"no such file\n"[..])
    };
    let stream = stream.get_mut();
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(body);
    stream.conn.send_close_notify();
    let _ = stream.flush();
}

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

    #[cfg(target_os = "linux")]
    fn trust(&self) {
        let file = self.file.to_str().expect("a UTF-8 path");
        if has("update-ca-certificates") {
            privileged(&["install", "-m", "0644", file, &self.anchor()]);
            privileged(&["update-ca-certificates"]);
        } else {
            privileged(&["trust", "anchor", "--store", file]);
        }
    }

    #[cfg(target_os = "linux")]
    fn distrust(&self) {
        if has("update-ca-certificates") {
            privileged_cleanup(&["rm", "-f", &self.anchor()]);
            privileged_cleanup(&["update-ca-certificates", "--fresh"]);
        } else {
            let file = self.file.to_str().expect("a UTF-8 path");
            privileged_cleanup(&["trust", "anchor", "--remove", file]);
        }
    }

    /// Where a Debian-family system takes a locally installed authority.
    #[cfg(target_os = "linux")]
    fn anchor(&self) -> String {
        let slug: String = self
            .name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        format!("/usr/local/share/ca-certificates/{slug}.crt")
    }

    #[cfg(target_os = "macos")]
    fn trust(&self) {
        let file = self.file.to_str().expect("a UTF-8 path");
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

/// Whether `program` is on the `PATH`.
#[cfg(target_os = "linux")]
fn has(program: &str) -> bool {
    std::process::Command::new("sh")
        .args(["-c", "command -v \"$1\" >/dev/null", "sh", program])
        .status()
        .is_ok_and(|status| status.success())
}

/// Run `command` as an administrator: directly as root or on Windows, where the test must already
/// be elevated, and otherwise through `sudo` that must not prompt.
fn as_administrator(command: &[&str]) -> Result<(), String> {
    let elevate = cfg!(unix)
        && std::process::Command::new("id")
            .arg("-u")
            .output()
            .is_ok_and(|output| output.stdout.trim_ascii() != b"0");
    let mut process = if elevate {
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
