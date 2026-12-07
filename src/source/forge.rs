//! Requests to a forge's release API about one repository. The credential Git holds for the
//! repository goes only to the API's own scheme, host, and port, and never past a redirect
//! away from them. Metadata is read into memory; an asset streams into the caller's sink.
//! Diagnostics name the API URL asked and, past a redirect, only the host it led to.
#![cfg_attr(not(all(test, unix)), expect(dead_code))]

use std::fmt;
use std::io::{self, Write};
use std::path::Path;

use thiserror::Error;
use ureq::http::header::{ACCEPT, AUTHORIZATION, LOCATION};
use ureq::http::{HeaderValue, Response, StatusCode, Uri};

use crate::error::Error;
use crate::manifest::release::Credentials;
use crate::source::fetch;
use crate::source::git::credential::{self, Token};
use crate::source::release::{AssetLocator, Forge};

/// The media type the API describes repositories, releases, and assets in.
const JSON: &str = "application/vnd.github+json";

/// The media type that asks the API for an asset's bytes rather than its description.
const BYTES: &str = "application/octet-stream";

/// A forge's API, asked about one repository with the credential Git holds for it.
pub(crate) struct Client {
    /// The API base, without a trailing `/`.
    api: String,
    /// Where the credential may go: the API base's scheme, host, and port, if `https://`.
    scope: Option<Endpoint>,
    credential: Credential,
    agent: ureq::Agent,
}

/// What a forge's requests carry, and why.
enum Credential {
    /// Nothing: the forge's `credentials` is `none`.
    NotAsked,
    /// Nothing: Git had no credential for the repository's clone URL, `clone_url`.
    Missing { clone_url: String },
    /// `Authorization: Bearer <token>`, marked sensitive, from Git's answer for `origin`.
    Bearer { header: HeaderValue, origin: String },
    /// A password Git supplied for `origin` that no header can carry.
    Unusable { origin: String },
}

impl Credential {
    /// What the requests about `repository` carry, from the token Git supplied for it, if any.
    fn from_git(forge: &Forge, repository: &str, token: Option<Token>) -> Self {
        let origin = forge.origin.clone();
        let Some(token) = token else {
            return Self::Missing {
                clone_url: format!("{origin}/{repository}.git"),
            };
        };
        match HeaderValue::from_str(&format!("Bearer {}", token.secret())) {
            Ok(mut header) => {
                header.set_sensitive(true);
                Self::Bearer { header, origin }
            }
            Err(_) => Self::Unusable { origin },
        }
    }
}

/// What an asset transfer wrote: its SHA-256, as lowercase hexadecimal, and its length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Transferred {
    pub sha256: String,
    pub size: u64,
}

impl Client {
    /// A client for `repository`, `OWNER/REPO`, on `forge`. A forge with
    /// `credentials = "git"` asks Git's helpers now, without prompting; without an answer, its
    /// requests are anonymous.
    pub fn new(forge: &Forge, repository: &str) -> Self {
        let credential = match forge.credentials {
            Credentials::None => Credential::NotAsked,
            Credentials::Git => Credential::from_git(
                forge,
                repository,
                credential::fill(&forge.origin, repository),
            ),
        };
        Self::with(forge, credential, fetch::forge_agent())
    }

    fn with(forge: &Forge, credential: Credential, agent: ureq::Agent) -> Self {
        Self {
            api: forge.api.clone(),
            scope: Endpoint::of(&forge.api).filter(|endpoint| endpoint.scheme == "https"),
            credential,
            agent,
        }
    }

    /// The JSON the API answers `path` with, such as `/repos/OWNER/REPO`.
    pub fn metadata(&self, path: &str) -> Result<Vec<u8>, Error> {
        let url = format!("{}{path}", self.api);
        let (mut response, at) = self.get(&url, JSON)?;
        response.body_mut().read_to_vec().map_err(|error| {
            ForgeError::Transport {
                reason: reason(&error),
                url,
                at,
            }
            .into()
        })
    }

    /// Stream the asset `locator` names into `into`, the file at `built_at`, as the forge
    /// sends it: the API's answer or, usually, the short-lived URL it redirects to. Failure
    /// may leave partial content in the sink; the caller must discard it.
    pub fn asset(
        &self,
        locator: &AssetLocator,
        into: &mut impl Write,
        built_at: &Path,
    ) -> Result<Transferred, Error> {
        let url = &locator.api_url;
        let (mut response, at) = self.get(url, BYTES)?;
        let mut counted = Counted { into, size: 0_u64 };
        let digest = fetch::copy_hashed(
            response.body_mut().as_reader(),
            &mut counted,
            built_at,
            |error: io::Error| {
                ForgeError::Transport {
                    url: url.clone(),
                    at: at.clone(),
                    reason: reason(&ureq::Error::from(error)),
                }
                .into()
            },
        )?;
        Ok(Transferred {
            sha256: fetch::hex(&digest),
            size: counted.size,
        })
    }

    /// Ask for `url`, an API URL, as `accept`, following redirects, and return the `200`
    /// response and where it came from. The credential goes with each request on the API's
    /// [scope](Self::scope) until one leaves it, and with none after.
    fn get(&self, url: &str, accept: &str) -> Result<(Response<ureq::Body>, At), ForgeError> {
        let mut target = url.to_owned();
        let mut at = At::Api;
        for _ in 0..=fetch::MAX_REDIRECTS {
            let mut request = self.agent.get(&target).header(ACCEPT, accept);
            if at == At::Api && self.scope.is_some() && Endpoint::of(&target) == self.scope {
                match &self.credential {
                    Credential::Bearer { header, .. } => {
                        request = request.header(AUTHORIZATION, header.clone());
                    }
                    Credential::Unusable { origin } => {
                        return Err(ForgeError::CredentialUnusable {
                            url: url.to_owned(),
                            origin: origin.clone(),
                        });
                    }
                    Credential::NotAsked | Credential::Missing { .. } => {}
                }
            }
            let response = request.call().map_err(|error| ForgeError::Transport {
                url: url.to_owned(),
                at: at.clone(),
                reason: reason(&error),
            })?;
            let status = response.status();
            if status == StatusCode::OK {
                return Ok((response, at));
            }
            if !matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
                return Err(ForgeError::Status {
                    url: url.to_owned(),
                    hint: self.hint(&at, status.as_u16()),
                    at,
                    status: status.as_u16(),
                });
            }
            let redirect = |problem| ForgeError::Redirect {
                url: url.to_owned(),
                at: at.clone(),
                problem,
            };
            let next = response
                .headers()
                .get(LOCATION)
                .and_then(|location| location.to_str().ok())
                .and_then(|location| resolve(&target, location))
                .ok_or_else(|| redirect(RedirectProblem::Unfollowable))?;
            let next_endpoint = Endpoint::of(&next);
            if Endpoint::of(&target).is_some_and(|from| from.scheme == "https")
                && next_endpoint
                    .as_ref()
                    .is_some_and(|to| to.scheme != "https")
            {
                return Err(redirect(RedirectProblem::Insecure));
            }
            if at != At::Api || next_endpoint != self.scope {
                at = At::Redirected { host: host(&next) };
            }
            target = next;
        }
        Err(ForgeError::Redirect {
            url: url.to_owned(),
            at,
            problem: RedirectProblem::TooMany,
        })
    }

    /// What the API refusing a request with `status` at `at` may owe to its credential.
    fn hint(&self, at: &At, status: u16) -> Hint {
        match (&self.credential, at, status) {
            (Credential::Bearer { origin, .. }, At::Api, 401) => Hint::Refused {
                origin: origin.clone(),
            },
            (Credential::Missing { clone_url }, At::Api, 401 | 403 | 404) => Hint::Anonymous {
                clone_url: clone_url.clone(),
            },
            _ => Hint::None,
        }
    }
}

/// A sink that counts what it accepts.
struct Counted<'a, W> {
    into: &'a mut W,
    size: u64,
}

impl<W: Write> Write for Counted<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.into.write(buf)?;
        self.size += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.into.flush()
    }
}

/// A URL's scheme, host, and effective port, compared ignoring ASCII case.
#[derive(Debug, PartialEq, Eq)]
struct Endpoint {
    scheme: String,
    host: String,
    port: u16,
}

impl Endpoint {
    /// The endpoint of an absolute `http://` or `https://` URL.
    fn of(url: &str) -> Option<Self> {
        let uri = url.parse::<Uri>().ok()?;
        let scheme = uri.scheme_str()?.to_ascii_lowercase();
        let port = match (uri.port_u16(), scheme.as_str()) {
            (Some(port), "http" | "https") => port,
            (None, "https") => 443,
            (None, "http") => 80,
            _ => return None,
        };
        Some(Self {
            host: uri.host()?.to_ascii_lowercase(),
            scheme,
            port,
        })
    }
}

/// The absolute `http://` or `https://` URL a `Location` names, resolved against `base` as
/// RFC 3986 resolves a reference, without its fragment, which is never sent.
fn resolve(base: &str, location: &str) -> Option<String> {
    let base = base.parse::<Uri>().ok()?;
    let base_scheme = base.scheme_str()?;
    let reference = location.split('#').next().unwrap_or_default();
    let (reference, query) = match reference.split_once('?') {
        Some((reference, query)) => (reference, Some(query)),
        None => (reference, None),
    };
    let (scheme, reference) = match scheme_of(reference) {
        Some((scheme, rest)) => (scheme, rest),
        None => (base_scheme, reference),
    };
    let (authority, path, query) = if let Some(rest) = reference.strip_prefix("//") {
        let (authority, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
        (authority, remove_dot_segments(path), query)
    } else if scheme != base_scheme {
        // A scheme other than the base's needs an authority of its own.
        return None;
    } else {
        let authority = base.authority()?.as_str();
        if reference.is_empty() {
            (authority, base.path().to_owned(), query.or(base.query()))
        } else if reference.starts_with('/') {
            (authority, remove_dot_segments(reference), query)
        } else {
            let directory = &base.path()[..=base.path().rfind('/').unwrap_or(0)];
            let merged = if directory.is_empty() {
                format!("/{reference}")
            } else {
                format!("{directory}{reference}")
            };
            (authority, remove_dot_segments(&merged), query)
        }
    };
    let query = query.map(|query| format!("?{query}")).unwrap_or_default();
    let next = format!("{scheme}://{authority}{path}{query}");
    Endpoint::of(&next).map(|_| next)
}

/// The scheme a reference starts with, and the rest after its `:`.
fn scheme_of(reference: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = reference.split_once(':')?;
    let mut characters = scheme.chars();
    let valid = characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && characters
            .all(|character| character.is_ascii_alphanumeric() || "+-.".contains(character));
    valid.then_some((scheme, rest))
}

/// An absolute path with its `.` and `..` segments removed, as RFC 3986 removes them.
fn remove_dot_segments(path: &str) -> String {
    let Some(relative) = path.strip_prefix('/') else {
        return path.to_owned();
    };
    let segments: Vec<&str> = relative.split('/').collect();
    let last = segments.len() - 1;
    let mut kept: Vec<&str> = Vec::new();
    for (index, segment) in segments.into_iter().enumerate() {
        match segment {
            "." | ".." => {
                if segment == ".." {
                    kept.pop();
                }
                if index == last {
                    kept.push("");
                }
            }
            segment => kept.push(segment),
        }
    }
    format!("/{}", kept.join("/"))
}

/// The host and any port `url` names, without the rest of it.
fn host(url: &str) -> String {
    let Ok(uri) = url.parse::<Uri>() else {
        return String::new();
    };
    match (uri.host(), uri.port_u16()) {
        (Some(host), Some(port)) => format!("{host}:{port}"),
        (Some(host), None) => host.to_owned(),
        (None, _) => String::new(),
    }
}

/// What went wrong with a request, without the URL or header some failures quote.
fn reason(error: &ureq::Error) -> String {
    use ureq::Error as Failure;
    match error {
        Failure::Io(_)
        | Failure::Timeout(_)
        | Failure::HostNotFound
        | Failure::ConnectionFailed
        | Failure::Tls(_)
        | Failure::Rustls(_)
        | Failure::BodyStalled
        | Failure::BodyExceedsLimit(_)
        | Failure::LargeResponseHeader(..)
        | Failure::ConnectProxyFailed(_)
        | Failure::InvalidProxyUrl => error.to_string(),
        _ => "the exchange with the server failed".to_owned(),
    }
}

/// Failures asking a forge's API.
#[derive(Debug, Error)]
pub(crate) enum ForgeError {
    /// A status other than `200` and not a redirect.
    #[error("could not fetch {url}{at}: the server answered {status}{hint}")]
    Status {
        url: String,
        at: At,
        status: u16,
        hint: Hint,
    },

    /// A request that could not be made or answered, or a body that did not arrive.
    #[error("could not fetch {url}{at}: {reason}")]
    Transport { url: String, at: At, reason: String },

    /// A redirect that is not followed.
    #[error("could not fetch {url}{at}: {problem}")]
    Redirect {
        url: String,
        at: At,
        problem: RedirectProblem,
    },

    /// A password from Git that cannot be sent in a header.
    #[error(
        "could not fetch {url}: the credential Git supplied for {origin} cannot be sent in an \
         HTTP header"
    )]
    CredentialUnusable { url: String, origin: String },
}

/// Where a request failed: at the API, or past a redirect away from it, to `host`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum At {
    Api,
    Redirected { host: String },
}

impl fmt::Display for At {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Api => Ok(()),
            Self::Redirected { host } => write!(f, " (redirected to {host})"),
        }
    }
}

/// What a refusal at the API may owe to the credential.
#[derive(Debug)]
pub(crate) enum Hint {
    None,
    /// The API refused the token Git supplied for `origin`.
    Refused {
        origin: String,
    },
    /// The request was anonymous: Git had no credential for `clone_url`.
    Anonymous {
        clone_url: String,
    },
}

impl fmt::Display for Hint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => Ok(()),
            Self::Refused { origin } => {
                write!(f, "; it refused the credential Git supplied for {origin}")
            }
            Self::Anonymous { clone_url } => write!(
                f,
                "; the request was anonymous, since Git has no credential for {clone_url}"
            ),
        }
    }
}

/// Why a redirect is not followed.
#[derive(Debug, Error)]
pub(crate) enum RedirectProblem {
    #[error("it redirected without a Location naming an http:// or https:// URL")]
    Unfollowable,

    #[error("it redirected from https:// to plain http://")]
    Insecure,

    #[error("it redirected more than {} times", fetch::MAX_REDIRECTS)]
    TooMany,
}

#[cfg(test)]
mod tests;
