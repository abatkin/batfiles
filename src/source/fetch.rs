//! Download HTTP or `file://` content into a caller-provided staging or scratch
//! file, decompressing a fetched file whole where it is declared compressed. HTTP
//! transfers require status 200; both verify an optional SHA-256 digest. Also make the
//! single unfollowed request a release lookup asks, and configure the client a forge's
//! requests go through.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use thiserror::Error;
use ureq::tls::{RootCerts, TlsConfig};

use crate::error::Error;
use crate::filesystem::install;
use crate::output::Reporter;
use crate::source::archive;
use crate::source::digest::{Algorithm, Digest, Hashing};

/// How long to wait for a connection before giving up.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// How long to wait for a server that took the connection to start answering.
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);

/// How long the body may take, in total.
const BODY_TIMEOUT: Duration = Duration::from_secs(600);

/// Maximum number of HTTP redirects to follow.
pub(super) const MAX_REDIRECTS: u32 = 5;

/// The mode a fetched file lands with.
#[cfg(unix)]
const FETCHED_MODE: u32 = 0o644;

/// The mode a fetched file declared `executable` lands with.
#[cfg(unix)]
const EXECUTABLE_MODE: u32 = 0o755;

/// One file to fetch, as a `fetch-file` or a file remote declares it.
pub(crate) struct FileSource<'a> {
    pub url: &'a str,
    /// The digest the downloaded bytes must have, before any decompression.
    pub sha256: Option<&'a str>,
    /// Whether the file lands executable.
    pub executable: bool,
    /// Whether the download is a gzip, bzip2, xz, or zstd stream whose contents are the file.
    pub decompress: bool,
}

/// Fetch `source` into the file opened for it at `built_at`, and give it the permissions a
/// fetched file should have. A compressed download is verified in a scratch file beside
/// `dest` before it is decompressed into `into`.
pub(crate) fn fetch_file(
    source: &FileSource<'_>,
    into: fs::File,
    built_at: &Path,
    dest: &Path,
    reporter: &Reporter,
) -> Result<(), Error> {
    let landing = Landing {
        label: source.url,
        executable: source.executable,
        decompress: source.decompress,
    };
    land_file(&landing, into, built_at, dest, reporter, |sink, at| {
        download(source.url, source.sha256, sink, at)
    })
}

/// How a transferred file lands: `label` names its source in diagnostics, and `executable`
/// and `decompress` mean what they do for [`FileSource`].
pub(crate) struct Landing<'a> {
    pub label: &'a str,
    pub executable: bool,
    pub decompress: bool,
}

/// Land a file in `into`, the file opened at `built_at`, from what `transfer` writes into the
/// sink and path it is given: `into` itself or, for a compressed file, a scratch file beside
/// `dest` that is decompressed into `into` only once `transfer` succeeds. Then give it the
/// permissions a fetched file should have. Return what `transfer` returned.
pub(crate) fn land_file<T>(
    landing: &Landing<'_>,
    mut into: fs::File,
    built_at: &Path,
    dest: &Path,
    reporter: &Reporter,
    transfer: impl FnOnce(&mut dyn Write, &Path) -> Result<T, Error>,
) -> Result<T, Error> {
    let transferred = if landing.decompress {
        install::with_scratch(dest, reporter, |scratch| {
            let at = scratch.path().to_path_buf();
            let transferred = transfer(scratch, &at)?;
            archive::decompress(scratch.file(), &mut into, built_at, landing.label)?;
            Ok(transferred)
        })?
    } else {
        transfer(&mut into, built_at)?
    };
    set_download_permissions(&mut into, landing.executable, built_at)?;
    Ok(transferred)
}

/// Download a complete HTTP 200 response, or a whole local file for a
/// `file://` URL, into `into`, verifying an optional digest. `built_at` names
/// the staging or scratch file for diagnostics. Failure may leave partial
/// content in the sink; the caller must discard it rather than publish it.
pub(crate) fn download(
    url: &str,
    sha256: Option<&str>,
    into: &mut (impl Write + ?Sized),
    built_at: &Path,
) -> Result<(), Error> {
    let transferred = match file_url_path(url) {
        Some(path) => {
            let path = path.map_err(|source| Error::FileUrl {
                url: url.to_owned(),
                source,
            })?;
            let unreadable = Error::reading(&path);
            let file = fs::File::open(&path).map_err(unreadable)?;
            copy_hashed(file, into, built_at, unreadable, &[Algorithm::Sha256])?
        }
        None => {
            let mut response = agent(Transfer::Download)
                .get(url)
                .call()
                .map_err(|error| failed(url, error))?;
            let status = response.status();
            if status != ureq::http::StatusCode::OK {
                return Err(Error::FetchStatus {
                    url: url.to_owned(),
                    status: status.as_u16(),
                });
            }
            copy_hashed(
                response.body_mut().as_reader(),
                into,
                built_at,
                |error: io::Error| failed(url, error.into()),
                &[Algorithm::Sha256],
            )?
        }
    };

    if let Some(expected) = sha256 {
        let actual = transferred
            .digest(Algorithm::Sha256)
            .expect("a SHA-256 was asked for")
            .hex()
            .to_owned();
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(Error::DigestMismatch {
                url: url.to_owned(),
                expected: expected.to_owned(),
                actual,
            });
        }
    }
    Ok(())
}

/// Download a small document, such as a release's `VERSION`, whole into memory.
pub(crate) fn download_to_memory(url: &str) -> Result<Vec<u8>, Error> {
    let mut body = Vec::new();
    // Writing to a vector cannot fail, so no diagnostic ever names `built_at`.
    download(url, None, &mut body, Path::new(url))?;
    Ok(body)
}

/// What a transfer wrote: its digest under each algorithm asked for, and its length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Transferred {
    pub digests: Vec<Digest>,
    pub size: u64,
}

impl Transferred {
    /// The digest under `algorithm`, if it was asked for.
    pub fn digest(&self, algorithm: Algorithm) -> Option<&Digest> {
        self.digests
            .iter()
            .find(|digest| digest.algorithm() == algorithm)
    }
}

/// Copy everything `reader` holds into `into`, hashing it under each of `algorithms` as it
/// passes. `unreadable` turns a failure reading the source into the caller's error; a failure
/// writing `into` names `built_at`.
pub(super) fn copy_hashed(
    mut reader: impl Read,
    into: &mut (impl Write + ?Sized),
    built_at: &Path,
    unreadable: impl Fn(io::Error) -> Error,
    algorithms: &[Algorithm],
) -> Result<Transferred, Error> {
    let written = Error::writing(built_at);
    let mut hashing = Hashing::new(algorithms);
    let mut size = 0_u64;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let filled = reader.read(&mut buffer).map_err(&unreadable)?;
        if filled == 0 {
            break;
        }
        let arrived = &buffer[..filled];
        hashing.update(arrived);
        into.write_all(arrived).map_err(written)?;
        size += filled as u64;
    }
    into.flush().map_err(written)?;
    Ok(Transferred {
        digests: hashing.finish(),
        size,
    })
}

/// Why a `file://` URL names no file on this machine.
#[derive(Debug, Clone, Copy, Error, PartialEq, Eq)]
pub(crate) enum FileUrlError {
    #[error(
        "names a host other than `localhost`; a file URL reads this machine, \
         as `file:///path` or `file://localhost/path`"
    )]
    Host,

    #[error(
        "has a query or fragment, which a file does not; \
         write a `?` or `#` in the path as `%3F` or `%23`"
    )]
    QueryOrFragment,

    #[error("does not name an absolute path")]
    NotAbsolute,

    #[error("does not decode to a path this platform can open")]
    Undecodable,
}

/// The local path a `file://` URL names, or `None` for any other URL. The
/// scheme is matched without regard to case and the path is percent-decoded.
/// The host must be empty or `localhost`.
pub(crate) fn file_url_path(url: &str) -> Option<Result<PathBuf, FileUrlError>> {
    const SCHEME: &str = "file://";
    let rest = url
        .get(..SCHEME.len())
        .filter(|scheme| scheme.eq_ignore_ascii_case(SCHEME))
        .map(|_| &url[SCHEME.len()..])?;
    Some(local_path(rest))
}

/// The path after `file://`: an optional host, then an absolute path.
fn local_path(rest: &str) -> Result<PathBuf, FileUrlError> {
    let (host, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
        return Err(FileUrlError::Host);
    }
    if path.contains(['?', '#']) {
        return Err(FileUrlError::QueryOrFragment);
    }
    let decoded: Vec<u8> = percent_encoding::percent_decode_str(path).collect();
    if decoded.is_empty() {
        return Err(FileUrlError::NotAbsolute);
    }
    if decoded.contains(&0) {
        return Err(FileUrlError::Undecodable);
    }
    let path = platform_path(decoded)?;
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(FileUrlError::NotAbsolute)
    }
}

/// A decoded URL path as a Unix path: any bytes, as written.
#[cfg(unix)]
fn platform_path(decoded: Vec<u8>) -> Result<PathBuf, FileUrlError> {
    use std::os::unix::ffi::OsStringExt;

    Ok(PathBuf::from(std::ffi::OsString::from_vec(decoded)))
}

/// A decoded URL path as a Windows path: `/C:/dir` is `C:/dir`.
#[cfg(not(unix))]
fn platform_path(decoded: Vec<u8>) -> Result<PathBuf, FileUrlError> {
    let path = String::from_utf8(decoded).map_err(|_| FileUrlError::Undecodable)?;
    let drive = path
        .as_bytes()
        .get(1..3)
        .is_some_and(|it| it[0].is_ascii_alphabetic() && it[1] == b':');
    Ok(PathBuf::from(if drive { &path[1..] } else { &path }))
}

/// The status and `Location` of a response to a request that follows no redirect.
#[derive(Debug)]
pub(crate) struct Unfollowed {
    pub status: u16,
    /// The `Location` header, if present and visible ASCII.
    pub location: Option<String>,
}

/// Ask for `url` once, following no redirect, and return the response's status and
/// `Location` whatever the status is. `timeout` bounds the whole request; a request that
/// exceeds it fails with [`ureq::Error::Timeout`].
pub(crate) fn request_unfollowed(url: &str, timeout: Duration) -> Result<Unfollowed, ureq::Error> {
    let response = agent(Transfer::Lookup { timeout }).get(url).call()?;
    let location = response
        .headers()
        .get(ureq::http::header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    Ok(Unfollowed {
        status: response.status().as_u16(),
        location,
    })
}

/// What a request is for, which decides its timeouts and redirect handling.
#[derive(Debug, Clone, Copy)]
enum Transfer {
    /// A download: redirects are followed, and an error status fails it.
    Download,
    /// One request answered as it is, redirect or error status alike, within `timeout`.
    Lookup { timeout: Duration },
    /// One request to a forge or where it redirects: a download's timeouts, with each redirect
    /// and status answered to the caller, which decides what to send where.
    Forge,
}

/// The client a forge's requests go through, one at a time, each following no redirect and
/// failing on no status.
pub(super) fn forge_agent() -> ureq::Agent {
    agent(Transfer::Forge)
}

/// The forge client, trusting only the DER `certificate`, for loopback HTTPS fixtures.
#[cfg(all(test, unix))]
pub(super) fn forge_agent_trusting(certificate: &[u8]) -> ureq::Agent {
    let certificate = ureq::tls::Certificate::from_der(certificate).to_owned();
    configured(
        Transfer::Forge,
        RootCerts::Specific(std::sync::Arc::new(vec![certificate])),
    )
}

/// The client every request goes through.
fn agent(transfer: Transfer) -> ureq::Agent {
    // Use the OS trust store, including locally installed corporate CAs.
    configured(transfer, RootCerts::PlatformVerifier)
}

/// The client for `transfer`, validating certificates against `roots`.
fn configured(transfer: Transfer, roots: RootCerts) -> ureq::Agent {
    let builder = ureq::Agent::config_builder();
    let builder = match transfer {
        Transfer::Download => builder
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_recv_response(Some(RESPONSE_TIMEOUT))
            .timeout_recv_body(Some(BODY_TIMEOUT))
            .max_redirects(MAX_REDIRECTS),
        Transfer::Lookup { timeout } => builder
            .timeout_global(Some(timeout))
            .max_redirects(0)
            .http_status_as_error(false),
        Transfer::Forge => builder
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_recv_response(Some(RESPONSE_TIMEOUT))
            .timeout_recv_body(Some(BODY_TIMEOUT))
            .max_redirects(0)
            .http_status_as_error(false),
    };
    builder
        .user_agent(format!("batfiles/{}", crate::version::VERSION))
        .tls_config(TlsConfig::builder().root_certs(roots).build())
        .proxy(ureq::Proxy::try_from_env())
        .build()
        .new_agent()
}

/// Convert HTTP status failures and transport failures to their corresponding crate errors.
fn failed(url: &str, error: ureq::Error) -> Error {
    match error {
        ureq::Error::StatusCode(status) => Error::FetchStatus {
            url: url.to_owned(),
            status,
        },
        other => Error::Fetch {
            url: url.to_owned(),
            source: other,
        },
    }
}

/// Give the finished download the permissions a fetched file should have.
#[cfg(unix)]
fn set_download_permissions(
    into: &mut fs::File,
    executable: bool,
    built_at: &Path,
) -> Result<(), Error> {
    use std::os::unix::fs::PermissionsExt;

    let mode = if executable {
        EXECUTABLE_MODE
    } else {
        FETCHED_MODE
    };
    into.set_permissions(fs::Permissions::from_mode(mode))
        .map_err(Error::writing(built_at))
}

/// Keep platform-default permissions on non-Unix systems.
#[cfg(not(unix))]
fn set_download_permissions(
    _into: &mut fs::File,
    _executable: bool,
    _built_at: &Path,
) -> Result<(), Error> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn a_file_url_names_a_path_on_this_machine() {
        let path = |url: &str| file_url_path(url).expect("a file URL");
        assert_eq!(path("file:///etc/hosts"), Ok(PathBuf::from("/etc/hosts")));
        assert_eq!(
            path("FILE://localhost/etc/hosts"),
            Ok(PathBuf::from("/etc/hosts")),
            "the scheme and the one host a file URL may name are matched without case"
        );
        assert_eq!(
            path("file:///srv/my%20files/a%3Fb"),
            Ok(PathBuf::from("/srv/my files/a?b"))
        );
        assert!(file_url_path("https://e.example/a").is_none());
        assert!(file_url_path("file:").is_none());
    }

    #[test]
    fn a_file_url_that_names_no_local_file_says_why() {
        let path = |url: &str| file_url_path(url).expect("a file URL");
        assert_eq!(path("file://server/share/a"), Err(FileUrlError::Host));
        assert_eq!(path("file:///a?b"), Err(FileUrlError::QueryOrFragment));
        assert_eq!(path("file:///a#b"), Err(FileUrlError::QueryOrFragment));
        assert_eq!(path("file://"), Err(FileUrlError::NotAbsolute));
        assert_eq!(path("file://localhost"), Err(FileUrlError::NotAbsolute));
        assert_eq!(path("file:///a%00b"), Err(FileUrlError::Undecodable));
    }
}
