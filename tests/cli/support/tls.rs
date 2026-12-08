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
    /// The common name, which removing the authority from a trust store names.
    #[cfg(any(target_os = "macos", windows))]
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
            #[cfg(any(target_os = "macos", windows))]
            name,
        }
    }

    /// The authority's certificate, PEM-encoded.
    pub(crate) fn pem(&self) -> String {
        self.certificate.pem()
    }

    /// The authority's certificate, DER-encoded.
    #[cfg(any(target_os = "macos", windows))]
    pub(crate) fn der(&self) -> &[u8] {
        self.certificate.der()
    }

    /// The common name the authority's certificate carries.
    #[cfg(any(target_os = "macos", windows))]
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

/// One request a loopback HTTPS server received: its target and its headers, names in
/// lowercase.
pub(crate) struct Request {
    pub(crate) target: String,
    #[cfg(target_os = "linux")]
    headers: Vec<(String, String)>,
}

#[cfg(target_os = "linux")]
impl Request {
    /// The value of the header `name`, given in lowercase.
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(seen, _)| seen == name)
            .map(|(_, value)| value.as_str())
    }
}

/// What a loopback HTTPS server answers a request with: a status and a body.
pub(crate) type Answer = (u16, Vec<u8>);

/// A loopback HTTPS server, which records the key exchange group of every handshake it
/// completes.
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
        let body = body.to_vec();
        Self::answering(authority, groups, move |request| {
            if request.target == path {
                (200, body.clone())
            } else {
                (404, b"no such file\n".to_vec())
            }
        })
    }

    /// Answer each request with what `answer` gives for it, with a certificate `authority`
    /// issues for `localhost`.
    pub(crate) fn answering(
        authority: &Authority,
        groups: Groups,
        answer: impl Fn(&Request) -> Answer + Send + 'static,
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
            // Serve until the test process exits.
            std::thread::spawn(move || {
                for socket in listener.incoming().flatten() {
                    serve(&config, socket, &answer, &negotiated);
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
    answer: &impl Fn(&Request) -> Answer,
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
    let mut line = String::new();
    if stream.read_line(&mut line).is_err() {
        return;
    }
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        match stream.read_line(&mut header) {
            Ok(0) | Err(_) => return,
            Ok(_) if header == "\r\n" => break,
            Ok(_) => {
                if let Some((name, value)) = header.split_once(':') {
                    headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
                }
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    drop(headers);
    let request = Request {
        target: line.split(' ').nth(1).unwrap_or_default().to_owned(),
        #[cfg(target_os = "linux")]
        headers,
    };
    let (status, body) = answer(&request);
    let stream = stream.get_mut();
    let _ = write!(
        stream,
        "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(&body);
    stream.conn.send_close_notify();
    let _ = stream.flush();
}
