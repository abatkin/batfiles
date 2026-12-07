//! Credentialed requests over HTTPS, with a fake Git credential helper, which needs a Unix
//! shell.

use std::io::{BufRead as _, BufReader};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rustls::crypto::aws_lc_rs;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};

use super::*;
use crate::source::digest::{Algorithm, Digest};

/// The password the fake helper supplies.
const TOKEN: &str = "ghs_fixture0token0value";

/// The signature in the URL an asset redirects to.
const SIGNATURE: &str = "fixture0signature0value";

/// What the asset holds.
const ASSET: &[u8] = b"the asset's bytes\n";

/// Its SHA-256.
const ASSET_SHA256: &str = "cf9ae504a02cba45adc1a882af8271a24621775c90031866ee08128a32ca1038";

/// The asset's ID, and its API path under the forge's API base.
const ASSET_PATH: &str = "/repos/owner/tool/releases/assets/7";

/// One request a fixture origin received.
#[derive(Debug, Clone)]
struct Seen {
    target: String,
    /// Header names in lowercase, with their values.
    headers: Vec<(String, String)>,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(seen, _)| seen == name)
            .map(|(_, value)| value.as_str())
    }
}

/// How a fixture origin answers a request.
struct Answer {
    status: u16,
    location: Option<String>,
    body: Vec<u8>,
}

impl Answer {
    fn ok(body: &[u8]) -> Self {
        Self {
            status: 200,
            location: None,
            body: body.to_vec(),
        }
    }

    fn status(status: u16) -> Self {
        Self {
            status,
            location: None,
            body: b"refused\n".to_vec(),
        }
    }

    fn redirect(location: String) -> Self {
        Self {
            status: 302,
            location: Some(location),
            body: Vec::new(),
        }
    }
}

/// A certificate for `localhost`, and its key, which every fixture origin serves and the
/// client trusts alone.
struct Certificate {
    der: CertificateDer<'static>,
    key: Vec<u8>,
}

impl Certificate {
    fn fresh() -> Self {
        let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])
            .expect("a self-signed certificate");
        Self {
            der: certified.cert.der().clone(),
            key: certified.signing_key.serialize_der(),
        }
    }
}

/// A loopback HTTPS origin that answers with `answer` and records what it is asked.
struct Origin {
    address: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Origin {
    fn start(
        certificate: &Certificate,
        answer: impl Fn(&Seen) -> Answer + Send + Sync + 'static,
    ) -> Self {
        let config = Arc::new(
            ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
                .with_safe_default_protocol_versions()
                .expect("the provider's protocol versions")
                .with_no_client_auth()
                .with_single_cert(
                    vec![certificate.der.clone()],
                    PrivateKeyDer::from(PrivatePkcs8KeyDer::from(certificate.key.clone())),
                )
                .expect("a server configuration"),
        );
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local socket");
        let port = listener.local_addr().expect("its address").port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        {
            let seen = Arc::clone(&seen);
            // Serve until the test process exits.
            std::thread::spawn(move || {
                for socket in listener.incoming().flatten() {
                    serve(&config, socket, &answer, &seen);
                }
            });
        }
        Self {
            address: format!("https://localhost:{port}"),
            seen,
        }
    }

    /// `localhost:<port>`.
    fn host(&self) -> &str {
        &self.address["https://".len()..]
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().expect("the requests").clone()
    }
}

/// Answer one request on `socket`.
fn serve(
    config: &Arc<ServerConfig>,
    mut socket: TcpStream,
    answer: &impl Fn(&Seen) -> Answer,
    seen: &Mutex<Vec<Seen>>,
) {
    let idle = Some(Duration::from_secs(10));
    let _ = socket.set_read_timeout(idle);
    let _ = socket.set_write_timeout(idle);
    let mut connection = ServerConnection::new(Arc::clone(config)).expect("a TLS connection");
    while connection.is_handshaking() {
        if connection.complete_io(&mut socket).is_err() {
            return;
        }
    }
    let mut stream = BufReader::new(StreamOwned::new(connection, socket));
    let mut line = String::new();
    if stream.read_line(&mut line).is_err() {
        return;
    }
    let mut request = Seen {
        target: line.split(' ').nth(1).unwrap_or_default().to_owned(),
        headers: Vec::new(),
    };
    loop {
        let mut header = String::new();
        match stream.read_line(&mut header) {
            Ok(0) | Err(_) => return,
            Ok(_) if header == "\r\n" => break,
            Ok(_) => {
                if let Some((name, value)) = header.split_once(':') {
                    request
                        .headers
                        .push((name.to_ascii_lowercase(), value.trim().to_owned()));
                }
            }
        }
    }
    let reply = answer(&request);
    seen.lock().expect("the requests").push(request);
    let stream = stream.get_mut();
    let location = reply
        .location
        .map(|location| format!("Location: {location}\r\n"))
        .unwrap_or_default();
    let _ = write!(
        stream,
        "HTTP/1.1 {} Fixture\r\n{location}Content-Length: {}\r\nConnection: close\r\n\r\n",
        reply.status,
        reply.body.len()
    );
    let _ = stream.write_all(&reply.body);
    stream.conn.send_close_notify();
    let _ = stream.flush();
}

/// A forge at `api`, whose origin is `api` without its `/api/v3` prefix.
fn forge(api: &Origin, credentials: Credentials) -> Forge {
    Forge {
        name: ItemId::try_from("fixture".to_owned()).expect("an ID"),
        origin: api.address.clone(),
        api: format!("{}/api/v3", api.address),
        credentials,
    }
}

/// A client of `forge` with the credential Git's only helper, `helper`, supplies, trusting only
/// `certificate`.
fn client(forge: &Forge, helper: &str, certificate: &Certificate) -> Client {
    let reset = "credential.helper=";
    let helper = format!("credential.helper={helper}");
    let token = credential::fill_with(&forge.origin, REPOSITORY, &[reset, &helper]);
    Client::with(
        forge,
        Credential::from_git(forge, REPOSITORY, token),
        fetch::forge_agent_trusting(&certificate.der),
    )
}

/// A helper that supplies [`TOKEN`] for any request.
fn answering() -> String {
    format!("!f() {{ cat >/dev/null; printf 'username=x-access-token\\npassword={TOKEN}\\n'; }}; f")
}

/// The locator of the asset at [`ASSET_PATH`] on `forge`.
fn locator(forge: &Forge) -> AssetLocator {
    AssetLocator {
        api_url: format!("{}{ASSET_PATH}", forge.api),
        browser_url: String::new(),
    }
}

/// An origin that serves [`ASSET`] at a signed path, and the signed URL.
fn storage(certificate: &Certificate, status: u16) -> (Origin, String) {
    let storage = Origin::start(certificate, move |seen| {
        if status == 200 && seen.target.starts_with("/signed/") {
            Answer::ok(ASSET)
        } else {
            Answer::status(status)
        }
    });
    let signed = format!(
        "{}/signed/tool.tar.gz?X-Amz-Expires=300&X-Amz-Signature={SIGNATURE}",
        storage.address
    );
    (storage, signed)
}

/// An API that redirects [`ASSET_PATH`] to `signed`.
fn redirecting_api(certificate: &Certificate, signed: String) -> Origin {
    Origin::start(certificate, move |seen| {
        if seen.target == format!("/api/v3{ASSET_PATH}") {
            Answer::redirect(signed.clone())
        } else {
            Answer::status(404)
        }
    })
}

#[test]
fn a_private_asset_is_asked_for_with_the_token_and_taken_from_its_redirect_without_it() {
    let certificate = Certificate::fresh();
    let (storage, signed) = storage(&certificate, 200);
    let api = redirecting_api(&certificate, signed);
    let forge = forge(&api, Credentials::Git);

    let mut received = Vec::new();
    let transferred = client(&forge, &answering(), &certificate)
        .asset(
            &locator(&forge),
            &[Algorithm::Sha256],
            &mut received,
            Path::new("staged"),
        )
        .expect("the asset");

    assert_eq!(received, ASSET);
    assert_eq!(
        transferred,
        Transferred {
            digests: vec![Digest::parse(Algorithm::Sha256, ASSET_SHA256).expect("a SHA-256")],
            size: ASSET.len() as u64,
        }
    );
    let [asked] = &api.seen()[..] else {
        panic!("one request to the API: {:?}", api.seen());
    };
    assert_eq!(
        asked.header("authorization"),
        Some(&*format!("Bearer {TOKEN}"))
    );
    assert_eq!(asked.header("accept"), Some(BYTES));
    let [fetched] = &storage.seen()[..] else {
        panic!("one request for the signed URL: {:?}", storage.seen());
    };
    assert!(fetched.target.contains(SIGNATURE), "{fetched:?}");
    assert_eq!(fetched.header("authorization"), None, "{fetched:?}");
}

#[test]
fn metadata_carries_the_token_on_the_api_and_never_after_leaving_it() {
    let certificate = Certificate::fresh();
    // Storage that sends the client back to the API, which the credential must not follow.
    let returning = Arc::new(Mutex::new(String::new()));
    let storage = {
        let returning = Arc::clone(&returning);
        Origin::start(&certificate, move |_| {
            Answer::redirect(returning.lock().expect("the API").clone())
        })
    };
    let away = format!("{}/elsewhere", storage.address);
    let api = Origin::start(&certificate, move |seen| match seen.target.as_str() {
        "/api/v3/repos/owner/old" => Answer::redirect("/api/v3/repositories/42".to_owned()),
        "/api/v3/repositories/42" => Answer::ok(b"{\"id\":42}"),
        "/api/v3/repos/owner/away" => Answer::redirect(away.clone()),
        "/api/v3/repositories/43" => Answer::ok(b"{\"id\":43}"),
        "/api/v3/repos/owner/paged" => Answer::redirect("?page=2".to_owned()),
        "/api/v3/repos/owner/paged?page=2" => Answer::ok(b"{\"page\":2}"),
        _ => Answer::status(404),
    });
    *returning.lock().expect("the API") = format!("{}/api/v3/repositories/43", api.address);
    let forge = forge(&api, Credentials::Git);
    let client = client(&forge, &answering(), &certificate);

    let moved = client.metadata("/repos/owner/old").expect("the repository");
    assert_eq!(moved.body, b"{\"id\":42}");
    let bearer = format!("Bearer {TOKEN}");
    for seen in api.seen() {
        assert_eq!(seen.header("authorization"), Some(&*bearer), "{seen:?}");
        assert_eq!(seen.header("accept"), Some(JSON), "{seen:?}");
    }

    // A redirect to a query alone keeps the path it answered.
    let paged = client
        .metadata("/repos/owner/paged")
        .expect("the next page");
    assert_eq!(paged.body, b"{\"page\":2}");
    let seen = api.seen();
    let [.., first, next] = &seen[..] else {
        panic!("two requests for the pages: {seen:?}");
    };
    assert_eq!(first.target, "/api/v3/repos/owner/paged");
    assert_eq!(next.target, "/api/v3/repos/owner/paged?page=2");
    assert_eq!(next.header("authorization"), Some(&*bearer), "{next:?}");

    let returned = client
        .metadata("/repos/owner/away")
        .expect("the repository");
    assert_eq!(returned.body, b"{\"id\":43}");
    let seen = api.seen();
    let [.., left, came_back] = &seen[..] else {
        panic!("six requests to the API: {seen:?}");
    };
    assert_eq!(left.header("authorization"), Some(&*bearer), "{left:?}");
    assert_eq!(came_back.target, "/api/v3/repositories/43");
    assert_eq!(came_back.header("authorization"), None, "{came_back:?}");
    assert_eq!(storage.seen()[0].header("authorization"), None);
}

/// Everything a diagnostic must not reveal: the token, and the signed URL and its signature.
fn assert_redacted(message: &str, signed: &str) {
    for secret in [TOKEN, signed, SIGNATURE] {
        assert!(!message.contains(secret), "{secret} in: {message}");
    }
}

#[test]
fn a_failure_past_the_redirect_names_neither_the_token_nor_the_signed_url() {
    let certificate = Certificate::fresh();
    let (storage, signed) = storage(&certificate, 403);
    let api = redirecting_api(&certificate, signed.clone());
    let forge = forge(&api, Credentials::Git);

    let error = client(&forge, &answering(), &certificate)
        .asset(&locator(&forge), &[], &mut Vec::new(), Path::new("staged"))
        .expect_err("the signed URL is refused");

    let message = error.to_string();
    assert!(
        message.contains(&format!("{}{ASSET_PATH}", forge.api)),
        "{message}"
    );
    assert!(
        message.contains(&format!("(redirected to {})", storage.host())),
        "{message}"
    );
    assert!(message.contains("answered 403"), "{message}");
    assert_redacted(&message, &signed);
    assert_redacted(&format!("{error:?}"), &signed);

    // Past a redirect to a host nothing answers on, the transport failure is redacted too.
    let refusing = TcpListener::bind("127.0.0.1:0").expect("a local socket");
    let unreachable = format!(
        "https://localhost:{}/signed/tool.tar.gz?X-Amz-Signature={SIGNATURE}",
        refusing.local_addr().expect("its address").port()
    );
    drop(refusing);
    let api = redirecting_api(&certificate, unreachable.clone());
    let forge = self::forge(&api, Credentials::Git);
    let error = client(&forge, &answering(), &certificate)
        .asset(&locator(&forge), &[], &mut Vec::new(), Path::new("staged"))
        .expect_err("nothing answers at the signed URL");
    let message = error.to_string();
    assert!(message.contains("(redirected to localhost:"), "{message}");
    assert_redacted(&message, &unreachable);
    assert_redacted(&format!("{error:?}"), &unreachable);
}

#[test]
fn without_a_credential_from_git_the_request_is_anonymous_and_its_refusal_says_so() {
    let certificate = Certificate::fresh();
    let api = Origin::start(&certificate, |_| Answer::status(404));
    let forge = forge(&api, Credentials::Git);
    // A helper that knows only the username: Git would prompt for the password, and must not.
    let silent = "!f() { cat >/dev/null; echo username=someone; }; f";

    let error = client(&forge, silent, &certificate)
        .metadata("/repos/owner/tool")
        .expect_err("a private repository is not found anonymously");

    assert_eq!(api.seen()[0].header("authorization"), None);
    let message = error.to_string();
    assert!(message.contains("answered 404"), "{message}");
    assert!(
        message.contains(&format!(
            "the request was anonymous, since Git has no credential for {}/owner/tool.git",
            forge.origin
        )),
        "{message}"
    );
}

#[test]
fn a_refused_token_is_named_as_the_cause_and_not_shown() {
    let certificate = Certificate::fresh();
    let api = Origin::start(&certificate, |_| Answer::status(401));
    let forge = forge(&api, Credentials::Git);

    let error = client(&forge, &answering(), &certificate)
        .metadata("/repos/owner/tool")
        .expect_err("the token is refused");

    let message = error.to_string();
    assert!(
        message.contains(&format!(
            "it refused the credential Git supplied for {}",
            forge.origin
        )),
        "{message}"
    );
    assert!(!message.contains(TOKEN), "{message}");
}
