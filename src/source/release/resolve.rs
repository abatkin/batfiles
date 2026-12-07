//! Resolving a release source through its forge's API: the repository, the release, every
//! page of its assets, and the asset chosen from them, with the checksum file beside it. See
//! [the operations a forge must implement](../../../docs/repoformat.md#forges).

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use thiserror::Error;

use super::select::{self, Consumes, Host, LibcChoice, SelectError};
use super::{
    AssetIdentity, AssetLocator, AssetSelector, ReleaseIdentity, ReleaseSelector, ReleaseSource,
    RepositoryIdentity, ResolvedAsset,
};
use crate::error::Error;
use crate::manifest::entry_filter::Pattern;
use crate::source::forge::{Client, ForgeError};

/// What a tag is encoded with as one path segment: all but unreserved characters.
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// The most assets a page of the listing asks for, the API's largest.
const PER_PAGE: u32 = 100;

/// The asset a source resolved to, and the checksum file its `checksums` matched in the same
/// listing of the same release, resolved together.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedRelease {
    pub payload: ResolvedAsset,
    pub checksums: Option<ResolvedAsset>,
}

/// `GET <api>/repos/OWNER/REPO`.
#[derive(Debug, Deserialize)]
struct RepositoryJson {
    id: u64,
    full_name: String,
}

/// `GET <api>/repos/OWNER/REPO/releases/latest` or `.../releases/tags/TAG`.
#[derive(Debug, Deserialize)]
struct ReleaseJson {
    id: u64,
    tag_name: String,
    #[serde(default)]
    immutable: bool,
}

/// One asset of `GET <api>/repos/OWNER/REPO/releases/ID/assets`.
#[derive(Debug, Deserialize)]
struct AssetJson {
    id: u64,
    name: String,
    size: u64,
    #[serde(default)]
    digest: Option<String>,
    browser_download_url: String,
    /// `uploaded` once complete; absent, taken as complete.
    #[serde(default)]
    state: Option<String>,
}

/// Resolve `source` through `client`, its forge's API, choosing the payload for `host` as
/// what `consumes` takes unless the source names it.
pub(crate) fn resolve(
    client: &Client,
    source: &ReleaseSource,
    host: &Host,
    consumes: Consumes,
) -> Result<ResolvedRelease, Error> {
    let path = format!("/repos/{}", source.repository);
    let repository: RepositoryJson = json(client, &path, "the repository")?;
    let release_path = match &source.release {
        ReleaseSelector::Latest => format!("{path}/releases/latest"),
        ReleaseSelector::Tag(tag) => {
            format!("{path}/releases/tags/{}", utf8_percent_encode(tag, SEGMENT))
        }
    };
    let release: ReleaseJson = match json(client, &release_path, "the release") {
        Err(Error::Forge(ForgeError::Status { status: 404, .. })) => {
            return Err(ResolveError::NoRelease {
                repository: source.repository.clone(),
                tag: match &source.release {
                    ReleaseSelector::Latest => None,
                    ReleaseSelector::Tag(tag) => Some(tag.clone()),
                },
            }
            .into());
        }
        other => other?,
    };
    let identity = ReleaseIdentity {
        repository: RepositoryIdentity {
            api: source.forge.api.clone(),
            id: repository.id,
            full_name: repository.full_name,
        },
        id: release.id,
        tag: release.tag_name,
    };
    let assets = listing(client, &identity)?;
    let names: Vec<&str> = assets.iter().map(|asset| asset.name.as_str()).collect();
    let tag = &identity.tag;
    let chosen = match &source.asset {
        AssetSelector::Pattern(pattern) => matching("asset", pattern, &names, tag)?,
        AssetSelector::Host { libc, glibc_min } => {
            let choice = LibcChoice {
                libc: *libc,
                glibc_min: glibc_min.clone(),
            };
            select::select(&names, host, consumes, &choice).map_err(|source| {
                ResolveError::Select {
                    tag: tag.clone(),
                    source,
                }
            })?
        }
    };
    let checksums = source
        .checksums()
        .map(|pattern| matching("checksums", pattern, &names, tag))
        .transpose()?;
    let resolved = |index: usize| {
        let asset = &assets[index];
        let identity = AssetIdentity {
            release: identity.clone(),
            id: asset.id,
            name: asset.name.clone(),
        };
        ResolvedAsset {
            locator: AssetLocator::new(&identity, asset.browser_download_url.clone()),
            asset: identity,
            size: asset.size,
            forge_digest: asset.digest.as_deref().and_then(sha256),
            immutable: release.immutable,
        }
    };
    Ok(ResolvedRelease {
        payload: resolved(chosen),
        checksums: checksums.map(resolved),
    })
}

/// Every complete asset of `release`, across all the pages of its listing.
fn listing(client: &Client, release: &ReleaseIdentity) -> Result<Vec<AssetJson>, Error> {
    let mut next = Some(format!(
        "/repos/{}/releases/{}/assets?per_page={PER_PAGE}",
        release.repository.full_name, release.id
    ));
    let mut assets = Vec::new();
    while let Some(path) = next {
        let page = client.metadata(&path)?;
        let listed: Vec<AssetJson> = parse(&page.body, &path, "the release's assets")?;
        assets.extend(listed.into_iter().filter(|asset| {
            asset
                .state
                .as_deref()
                .is_none_or(|state| state == "uploaded")
        }));
        next = page.next;
    }
    Ok(assets)
}

/// The JSON `path` answers with, read as `T`, describing `what`.
fn json<T: DeserializeOwned>(client: &Client, path: &str, what: &'static str) -> Result<T, Error> {
    parse(&client.metadata(path)?.body, path, what)
}

/// `body`, the answer to `path`, read as `T`, describing `what`.
fn parse<T: DeserializeOwned>(body: &[u8], path: &str, what: &'static str) -> Result<T, Error> {
    serde_json::from_slice(body).map_err(|error| {
        ResolveError::Malformed {
            what,
            path: path.to_owned(),
            reason: error.to_string(),
        }
        .into()
    })
}

/// The index in `names` of the one asset `pattern`, written in `field`, matches.
fn matching(
    field: &'static str,
    pattern: &str,
    names: &[&str],
    tag: &str,
) -> Result<usize, ResolveError> {
    let compiled = Pattern::try_from(pattern.to_owned()).map_err(|_| ResolveError::NoMatch {
        field,
        pattern: pattern.to_owned(),
        tag: tag.to_owned(),
        assets: owned(names),
    })?;
    let matched: Vec<usize> = (0..names.len())
        .filter(|at| compiled.matches_name(names[*at]))
        .collect();
    match matched[..] {
        [index] => Ok(index),
        [] => Err(ResolveError::NoMatch {
            field,
            pattern: pattern.to_owned(),
            tag: tag.to_owned(),
            assets: owned(names),
        }),
        _ => Err(ResolveError::Ambiguous {
            field,
            pattern: pattern.to_owned(),
            tag: tag.to_owned(),
            matched: matched.iter().map(|at| names[*at].to_owned()).collect(),
        }),
    }
}

fn owned(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// The lowercase hexadecimal SHA-256 a `digest` of `sha256:<hex>` carries; `None` for any
/// other algorithm or form.
fn sha256(digest: &str) -> Option<String> {
    let (algorithm, hex) = digest.split_once(':')?;
    (algorithm.eq_ignore_ascii_case("sha256")
        && hex.len() == 64
        && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
    .then(|| hex.to_ascii_lowercase())
}

/// `names`, quoted and separated by commas.
fn list(names: &[String]) -> String {
    if names.is_empty() {
        return "none".to_owned();
    }
    let quoted: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    quoted.join(", ")
}

/// Why a release source resolved to no asset.
#[derive(Debug, Error)]
pub(crate) enum ResolveError {
    #[error(
        "`{repository}` has {}",
        match tag {
            Some(tag) => format!("no release tagged `{tag}`"),
            None => "no latest release: none is published that is neither a draft nor a \
                     prerelease"
                .to_owned(),
        }
    )]
    NoRelease {
        repository: String,
        tag: Option<String>,
    },

    #[error("the forge described {what} at {path} in JSON batfiles cannot read: {reason}")]
    Malformed {
        what: &'static str,
        path: String,
        reason: String,
    },

    #[error(
        "{field} `{pattern}` matches no asset of release `{tag}`; its assets are {}",
        list(.assets)
    )]
    NoMatch {
        field: &'static str,
        pattern: String,
        tag: String,
        assets: Vec<String>,
    },

    #[error(
        "{field} `{pattern}` matches more than one asset of release `{tag}`: {}; make it match one",
        list(.matched)
    )]
    Ambiguous {
        field: &'static str,
        pattern: String,
        tag: String,
        matched: Vec<String>,
    },

    #[error("release `{tag}`: {source}; name the asset with `asset`")]
    Select { tag: String, source: SelectError },
}

#[cfg(test)]
pub(super) mod tests;
