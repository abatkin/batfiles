//! `releases.toml`: what each release remote's source last resolved to, reused while fresh
//! and when its forge cannot be asked. See
//! [`docs/state.md`](../../../docs/state.md#releasestoml-release-cache).

use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::resolve::{self, ResolvedRelease};
use super::select::{Consumes, Host};
use super::{
    AssetIdentity, AssetLocator, AssetSelector, ForgeDigest, Libc, ReleaseIdentity,
    ReleaseSelector, ReleaseSource, RepositoryIdentity, ResolvedAsset,
};
use crate::error::Error;
use crate::filesystem::tomlfile;
use crate::manifest::item::ItemId;
use crate::output::Reporter;
use crate::source::forge::Client;
use crate::vars::dynamic::{DEFAULT_CACHE, age};

/// How many entries a remote keeps when the cache is written: the newest by `resolved-at`.
const KEPT_PER_REMOTE: usize = 8;

/// Whether a lookup may reuse a fresh entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refresh {
    /// Reuse a fresh entry; ask the forge for a stale or missing one.
    IfStale,
    /// Always ask the forge, and never fall back: `sync --refresh-remotes`.
    Always,
}

/// What one remote's release lookup is: the remote, its resolved source, the host, and what the
/// remote installs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lookup<'a> {
    pub remote: &'a ItemId,
    pub source: &'a ReleaseSource,
    pub host: &'a Host,
    pub consumes: Consumes,
}

impl Lookup<'_> {
    /// The SHA-256 of everything that decides the result, as a sequence of strings, each its
    /// UTF-8 byte length as a little-endian `u64` followed by its bytes: the forge's API base
    /// and origin, the repository, the release, the asset selector, and the checksum pattern;
    /// and for an asset selected for the host, its `libc` and `glibc-min`, what the remote
    /// installs, and the host's OS, architecture (with its byte order where names tell it),
    /// C library, and glibc version.
    fn fingerprint(&self) -> String {
        let mut hasher = Sha256::new();
        let mut field = |text: &str| {
            hasher.update((text.len() as u64).to_le_bytes());
            hasher.update(text.as_bytes());
        };
        let source = self.source;
        field(&source.forge.api);
        field(&source.forge.origin);
        field(&source.repository);
        match &source.release {
            ReleaseSelector::Latest => field("latest"),
            ReleaseSelector::Tag(tag) => {
                field("tag");
                field(tag);
            }
        }
        field(source.checksums().unwrap_or_default());
        match &source.asset {
            AssetSelector::Pattern(pattern) => {
                field("pattern");
                field(pattern);
            }
            AssetSelector::Host { libc, glibc_min } => {
                field("host");
                field(match libc {
                    Libc::Auto => "auto",
                    Libc::Gnu => "gnu",
                    Libc::Musl => "musl",
                });
                field(
                    &glibc_min
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_default(),
                );
                field(self.consumes.as_str());
                field(&self.host.os);
                field(self.host.architecture());
                field(&self.host.libc);
                field(
                    &self
                        .host
                        .glibc
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_default(),
                );
            }
        }
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

/// The parsed cache: each release remote's ID, holding one entry per distinct lookup. A key
/// that is not an ID, or two entries of one key with the same `from`, fail the document.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(try_from = "BTreeMap<String, Vec<CachedRelease>>")]
pub(crate) struct ReleaseCache {
    entries: BTreeMap<String, Vec<CachedRelease>>,
    /// Whether a lookup or legacy field has changed what [`Self::save`] would write.
    #[serde(skip)]
    changed: bool,
}

impl TryFrom<BTreeMap<String, Vec<CachedRelease>>> for ReleaseCache {
    type Error = String;

    fn try_from(entries: BTreeMap<String, Vec<CachedRelease>>) -> Result<Self, Self::Error> {
        for (key, list) in &entries {
            ItemId::try_from(key.clone()).map_err(|_| format!("`{key}` is not a remote's ID"))?;
            let fingerprint = |from: &str| {
                from.len() == 64
                    && from
                        .bytes()
                        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            };
            if list.iter().any(|entry| !fingerprint(&entry.from)) {
                return Err(format!(
                    "`{key}` holds a `from` that is not a fingerprint: 64 lowercase hexadecimal \
                     digits"
                ));
            }
            let repeated = list
                .iter()
                .enumerate()
                .any(|(at, entry)| list[..at].iter().any(|earlier| earlier.from == entry.from));
            if repeated {
                return Err(format!(
                    "`{key}` holds two entries with the same `from`; each entry under a remote \
                     records a different lookup"
                ));
            }
        }
        let changed = entries.values().flatten().any(|entry| {
            entry.payload.had_download
                || entry
                    .checksums
                    .as_ref()
                    .is_some_and(|file| file.had_download)
        });
        Ok(Self { entries, changed })
    }
}

/// What the cache holds for one remote, for [`ReleaseCache::restore`] to put back.
#[derive(Debug)]
pub(crate) struct Held {
    key: String,
    from: String,
    entries: Option<Vec<CachedRelease>>,
}

impl Held {
    /// The payload previously resolved for this exact lookup, if any.
    pub fn payload(&self) -> Option<AssetIdentity> {
        let entry = self
            .entries
            .as_ref()?
            .iter()
            .find(|entry| entry.from == self.from)?;
        Some(entry.resolved().payload.asset)
    }
}

/// One lookup's result.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct CachedRelease {
    /// The [fingerprint](Lookup::fingerprint) of the lookup it answers.
    from: String,
    resolved_at: Timestamp,
    /// The forge's API base.
    api: String,
    repository_id: u64,
    /// `OWNER/REPO`, as the forge named it.
    repository: String,
    release_id: u64,
    tag: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    immutable: bool,
    payload: CachedAsset,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checksums: Option<CachedAsset>,
}

/// An asset of a [`CachedRelease`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct CachedAsset {
    id: u64,
    name: String,
    size: u64,
    /// The forge's `digest`, as [`ForgeDigest`] renders it, under any algorithm or none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    digest: Option<String>,
    /// Remember only whether a legacy link needs removing on save.
    #[serde(
        default,
        rename = "download",
        deserialize_with = "discard_download",
        skip_serializing
    )]
    had_download: bool,
}

fn discard_download<'de, D: serde::Deserializer<'de>>(input: D) -> Result<bool, D::Error> {
    String::deserialize(input)?;
    Ok(true)
}

impl CachedRelease {
    fn new(from: String, resolved_at: Timestamp, resolved: &ResolvedRelease) -> Self {
        let release = &resolved.payload.asset.release;
        let asset = |resolved: &ResolvedAsset| CachedAsset {
            id: resolved.asset.id,
            name: resolved.asset.name.clone(),
            size: resolved.size,
            digest: resolved.forge_digest.as_ref().map(ToString::to_string),
            had_download: false,
        };
        Self {
            from,
            resolved_at,
            api: release.repository.api.clone(),
            repository_id: release.repository.id,
            repository: release.repository.full_name.clone(),
            release_id: release.id,
            tag: release.tag.clone(),
            immutable: resolved.payload.immutable,
            payload: asset(&resolved.payload),
            checksums: resolved.checksums.as_ref().map(asset),
        }
    }

    /// The result it records.
    fn resolved(&self) -> ResolvedRelease {
        let release = ReleaseIdentity {
            repository: RepositoryIdentity {
                api: self.api.clone(),
                id: self.repository_id,
                full_name: self.repository.clone(),
            },
            id: self.release_id,
            tag: self.tag.clone(),
        };
        let asset = |cached: &CachedAsset| {
            let identity = AssetIdentity {
                release: release.clone(),
                id: cached.id,
                name: cached.name.clone(),
            };
            ResolvedAsset {
                locator: AssetLocator::new(&identity),
                asset: identity,
                size: cached.size,
                forge_digest: cached.digest.as_deref().map(ForgeDigest::parse),
                immutable: self.immutable,
            }
        };
        ResolvedRelease {
            payload: asset(&self.payload),
            checksums: self.checksums.as_ref().map(asset),
        }
    }

    /// How long ago it was resolved at `now`; a future timestamp is no time at all.
    fn age(&self, now: Timestamp) -> Duration {
        Duration::try_from(now.duration_since(self.resolved_at)).unwrap_or(Duration::ZERO)
    }
}

impl ReleaseCache {
    /// The document's file name, in the cache directory.
    pub const FILE_NAME: &'static str = "releases.toml";

    /// Load the cache, treating a missing file as an empty one. A malformed one fails and is
    /// left alone.
    pub fn load(path: &Path) -> Result<Self, Error> {
        tomlfile::read_or_default(path).map_err(|mut error| {
            // A TOML excerpt can include a signed link alongside the offending field.
            if let Error::Parse { source, .. } = &mut error {
                source.set_input(None);
            }
            error
        })
    }

    /// Rewrite a changed cache or one holding legacy links, keeping the newest
    /// [`KEPT_PER_REMOTE`] entries under each remote.
    pub fn save(&self, path: &Path) -> Result<(), Error> {
        if !self.changed {
            return Ok(());
        }
        let text = self.render().map_err(|source| Error::Serialize {
            path: path.to_path_buf(),
            source,
        })?;
        tomlfile::write_text(path, &text)
    }

    /// The document: one `[[remote]]` table per kept entry, oldest first under each remote.
    fn render(&self) -> Result<String, toml::ser::Error> {
        let mut document = String::new();
        for (key, entries) in &self.entries {
            let mut kept: Vec<&CachedRelease> = entries.iter().collect();
            kept.sort_by_key(|entry| entry.resolved_at);
            for entry in &kept[kept.len().saturating_sub(KEPT_PER_REMOTE)..] {
                if !document.is_empty() {
                    document.push('\n');
                }
                document.push_str(&toml::to_string(&BTreeMap::from([(key, [entry])]))?);
            }
        }
        Ok(document)
    }

    /// What the cache holds for the remote before resolving `lookup`.
    pub fn held(&self, lookup: &Lookup<'_>) -> Held {
        let key = lookup.remote.as_str().to_owned();
        let entries = self.entries.get(&key).cloned();
        Held {
            key,
            entries,
            from: lookup.fingerprint(),
        }
    }

    /// Hold for the remote what `held` recorded, discarding what lookups recorded since.
    pub fn restore(&mut self, held: Held) {
        let Held { key, entries, .. } = held;
        if self.entries.get(&key) == entries.as_ref() {
            return;
        }
        match entries {
            Some(entries) => self.entries.insert(key, entries),
            None => self.entries.remove(&key),
        };
        self.changed = true;
    }

    /// Resolve `lookup` at `now`. Reuse an entry for the same lookup younger than the default
    /// `cache` duration unless `refresh` is [`Refresh::Always`]; otherwise ask the forge
    /// through the client `client` gives, and record its answer. When the forge
    /// [cannot be asked](crate::source::forge::ForgeError::unavailable) and `refresh` allows
    /// it, reuse an entry for the same lookup at any age, keeping its timestamp, and warn
    /// through `reporter`. Every other failure fails, and leaves the cache as it was.
    pub fn resolve<C>(
        &mut self,
        lookup: &Lookup<'_>,
        refresh: Refresh,
        now: Timestamp,
        reporter: &Reporter,
        client: impl FnOnce() -> C,
    ) -> Result<ResolvedRelease, Error>
    where
        C: Borrow<Client>,
    {
        let from = lookup.fingerprint();
        let key = lookup.remote.as_str();
        let cached = self
            .entries
            .get(key)
            .and_then(|entries| entries.iter().find(|entry| entry.from == from));
        if let Some(entry) = cached
            && refresh == Refresh::IfStale
            && entry.age(now) < DEFAULT_CACHE
        {
            return Ok(entry.resolved());
        }
        match resolve::resolve(
            client().borrow(),
            lookup.source,
            lookup.host,
            lookup.consumes,
        ) {
            Ok(resolved) => {
                let entries = self.entries.entry(key.to_owned()).or_default();
                entries.retain(|entry| entry.from != from);
                entries.push(CachedRelease::new(from, now, &resolved));
                self.changed = true;
                Ok(resolved)
            }
            Err(Error::Forge(error)) if error.unavailable() && refresh == Refresh::IfStale => {
                let Some(entry) = cached else {
                    return Err(error.into());
                };
                let rendered = age(entry.age(now));
                let ago = if rendered.starts_with(|c: char| c.is_ascii_digit()) {
                    format!("{rendered} ago")
                } else {
                    rendered
                };
                reporter.warn(&format!(
                    "remote `{}`: the release of `{}` could not be refreshed: {error}; using \
                     release `{}` as resolved {ago}",
                    lookup.remote, lookup.source.repository, entry.tag
                ));
                Ok(entry.resolved())
            }
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests;
