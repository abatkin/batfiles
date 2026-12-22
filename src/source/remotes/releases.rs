//! A release remote's resolution through the [release cache](crate::source::release::cache),
//! and the part of its stamp that records the source as resolved and what verification
//! installed. See [materialization](../../../docs/repoformat.md#materialization).

use std::collections::BTreeMap;
use std::path::PathBuf;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::error::Error;
use crate::manifest::item::ItemId;
use crate::manifest::release;
use crate::output::Reporter;
use crate::source::forge::Client;
use crate::source::release::cache::{Lookup, Pending, Refresh, ReleaseCache};
use crate::source::release::resolve::ResolvedRelease;
use crate::source::release::select::{Consumes, Host};
use crate::source::release::{
    AssetIdentity, AssetKey, AssetSelector, Evidence, Libc, ReleaseSelector, ReleaseSource,
    Verified,
};

/// What resolving the run's release remotes needs: the leaf's `[forges]`, this host, and the
/// release cache, loaded when a release remote first needs it and saved once at the end.
pub(crate) struct Releases<'a> {
    forges: &'a BTreeMap<ItemId, release::Forge>,
    host: Host,
    path: PathBuf,
    now: Timestamp,
    cache: Option<ReleaseCache>,
}

impl<'a> Releases<'a> {
    /// Resolve release sources on `forges` for the host `facts` describe, through the cache at
    /// `path`, as of now.
    pub fn new(
        forges: &'a BTreeMap<ItemId, release::Forge>,
        facts: &BTreeMap<String, String>,
        path: PathBuf,
    ) -> Self {
        Self {
            forges,
            host: Host::from_facts(facts),
            path,
            now: Timestamp::now(),
            cache: None,
        }
    }

    /// The forges a release may name.
    pub fn forges(&self) -> &BTreeMap<ItemId, release::Forge> {
        self.forges
    }

    /// Resolve `source`, the release of `remote`, which installs what `consumes` says, asking
    /// the forge through `client` when the cache cannot answer: always when `refresh` is set.
    /// A malformed cache fails, as does a cached resolution without the checksum file `source`
    /// names. Only a new forge answer carries a pending cache update.
    pub fn resolve<'c>(
        &mut self,
        remote: &ItemId,
        source: &ReleaseSource,
        consumes: Consumes,
        refresh: bool,
        reporter: &Reporter,
        client: impl FnOnce() -> &'c Client,
    ) -> Result<(ResolvedRelease, Option<Pending>), Error> {
        if self.cache.is_none() {
            self.cache = Some(ReleaseCache::load(&self.path)?);
        }
        let cache = self.cache.as_ref().expect("loaded above");
        let lookup = Lookup {
            remote,
            source,
            host: &self.host,
            consumes,
        };
        let refresh = if refresh {
            Refresh::Always
        } else {
            Refresh::IfStale
        };
        let (resolved, pending) = cache.resolve(&lookup, refresh, self.now, reporter, client)?;
        if let Some(checksums) = source.checksums()
            && resolved.checksums.is_none()
        {
            return Err(Error::ReleaseCacheIncomplete {
                remote: remote.clone(),
                path: self.path.clone(),
                checksums: checksums.to_owned(),
            });
        }
        Ok((resolved, pending))
    }

    /// The accepted payload for this exact lookup, if any.
    pub fn previous_payload(&self, pending: &Pending) -> Option<AssetIdentity> {
        self.cache.as_ref()?.previous_payload(pending)
    }

    /// Include a new resolution in the run's final save.
    pub fn accept(&mut self, pending: Pending) {
        self.cache
            .as_mut()
            .expect("loaded during resolution")
            .accept(pending);
    }

    /// Save accepted resolutions, warning through `reporter` if it cannot be saved.
    pub fn save(&self, reporter: &Reporter) {
        if let Some(cache) = &self.cache
            && let Err(error) = cache.save(&self.path)
        {
            reporter.warn(&format!(
                "{error}; releases resolved by this run are not cached"
            ));
        }
    }
}

/// A release remote's source in its stamp: the declaration as it resolved, the payload it
/// resolved to, and, once installed, what verified it. Two compare equal when their
/// declarations and payloads do, whatever verified them.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct ReleaseStamp {
    forge: String,
    api: String,
    origin: String,
    repository: String,
    /// Absent for the forge's latest release.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tag: Option<String>,
    /// The asset's name or glob; absent when it is chosen for the host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    asset: Option<String>,
    /// For an asset chosen for the host: `auto`, `gnu`, or `musl`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    libc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    glibc_min: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checksums: Option<String>,
    verify: release::Verify,
    payload: AssetStamp,
    /// Absent only before installation; a stamp read without it claims nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    verified: Option<VerifiedStamp>,
}

impl PartialEq for ReleaseStamp {
    fn eq(&self, other: &Self) -> bool {
        self.forge == other.forge
            && self.origin == other.origin
            && self.repository == other.repository
            && self.tag == other.tag
            && self.asset == other.asset
            && self.libc == other.libc
            && self.glibc_min == other.glibc_min
            && self.checksums == other.checksums
            && self.verify == other.verify
            && self.payload_key() == other.payload_key()
    }
}

impl Eq for ReleaseStamp {}

impl ReleaseStamp {
    fn payload_key(&self) -> AssetKey<'_> {
        AssetKey {
            api: &self.api,
            repository_id: self.payload.repository_id,
            release_id: self.payload.release_id,
            asset_id: self.payload.id,
        }
    }

    /// The stamp of `source` resolved to `payload`, not yet installed.
    pub fn new(source: &ReleaseSource, payload: &AssetIdentity) -> Self {
        let (asset, libc, glibc_min) = match &source.asset {
            AssetSelector::Pattern(pattern) => (Some(pattern.clone()), None, None),
            AssetSelector::Host { libc, glibc_min } => (
                None,
                Some(
                    match libc {
                        Libc::Auto => "auto",
                        Libc::Gnu => "gnu",
                        Libc::Musl => "musl",
                    }
                    .to_owned(),
                ),
                glibc_min.as_ref().map(ToString::to_string),
            ),
        };
        Self {
            forge: source.forge.name.as_str().to_owned(),
            api: source.forge.api.clone(),
            origin: source.forge.origin.clone(),
            repository: source.repository.clone(),
            tag: match &source.release {
                ReleaseSelector::Latest => None,
                ReleaseSelector::Tag(tag) => Some(tag.clone()),
            },
            asset,
            libc,
            glibc_min,
            checksums: source.checksums().map(str::to_owned),
            verify: source.policy.verify,
            payload: AssetStamp::new(payload),
            verified: None,
        }
    }

    /// Record what verified the installed bytes.
    pub fn installed(&mut self, verified: &Verified) {
        self.verified = Some(VerifiedStamp {
            size: verified.size,
            digests: verified.digests.iter().map(ToString::to_string).collect(),
            immutable: verified.immutable,
            evidence: verified.evidence.iter().map(EvidenceStamp::new).collect(),
        });
    }

    /// Whether it records an installation, as a stamp read from disk must.
    pub fn is_installed(&self) -> bool {
        self.verified.is_some()
    }
}

/// An asset by the IDs its forge assigned, under the stamp's `api`, with the names it had.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct AssetStamp {
    repository_id: u64,
    /// `OWNER/REPO`, as the forge named it.
    repository: String,
    release_id: u64,
    tag: String,
    id: u64,
    name: String,
}

impl AssetStamp {
    fn new(asset: &AssetIdentity) -> Self {
        let release = &asset.release;
        Self {
            repository_id: release.repository.id,
            repository: release.repository.full_name.clone(),
            release_id: release.id,
            tag: release.tag.clone(),
            id: asset.id,
            name: asset.name.clone(),
        }
    }
}

/// What verified the installed bytes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct VerifiedStamp {
    size: u64,
    /// Each as `<algorithm>:<hex>`.
    digests: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    immutable: bool,
    evidence: Vec<EvidenceStamp>,
}

/// One source that vouched for the bytes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "kebab-case",
    deny_unknown_fields
)]
enum EvidenceStamp {
    ForgeDigest,
    /// The checksum file's asset, in the same release, and the record for the payload.
    ChecksumFile {
        asset: AssetStamp,
        line: usize,
        entry: String,
    },
    ManifestPin,
}

impl EvidenceStamp {
    fn new(evidence: &Evidence) -> Self {
        match evidence {
            Evidence::ForgeDigest => Self::ForgeDigest,
            Evidence::ChecksumFile { asset, line, entry } => Self::ChecksumFile {
                asset: AssetStamp::new(asset),
                line: *line,
                entry: entry.clone(),
            },
            Evidence::ManifestPin => Self::ManifestPin,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::release::{ReleaseIdentity, RepositoryIdentity};

    const STAMP: &str = r#"
forge = "corp"
api = "https://example.org/api/v3"
origin = "https://example.org"
repository = "owner/tool"
asset = "tool-*"
verify = "digest"

[payload]
repository-id = 42
repository = "owner/tool"
release-id = 7
tag = "v1"
id = 101
name = "tool-linux"

[verified]
size = 4
digests = ["sha256:0000000000000000000000000000000000000000000000000000000000000000"]
evidence = [{ kind = "forge-digest" }]
"#;

    #[test]
    fn installed_release_fields_round_trip() {
        let stamp: ReleaseStamp = toml::from_str(STAMP).expect("a release stamp");
        assert_eq!(
            toml::Value::try_from(stamp).expect("a serialized stamp"),
            toml::from_str::<toml::Value>(STAMP).expect("stamp fields")
        );
    }

    #[test]
    fn runtime_and_installed_payloads_agree_on_replacements() {
        let installed: ReleaseStamp = toml::from_str(STAMP).expect("a release stamp");
        let original = AssetIdentity {
            release: ReleaseIdentity {
                repository: RepositoryIdentity {
                    api: installed.api.clone(),
                    id: 42,
                    full_name: "owner/tool".into(),
                },
                id: 7,
                tag: "v1".into(),
            },
            id: 101,
            name: "tool-linux".into(),
        };
        let check = |same: bool, change: fn(&mut AssetIdentity)| {
            let mut candidate = original.clone();
            change(&mut candidate);
            let pending = ReleaseStamp {
                api: candidate.release.repository.api.clone(),
                payload: AssetStamp::new(&candidate),
                verified: None,
                ..installed.clone()
            };
            assert_eq!(original == candidate, same, "{candidate:?}");
            assert_eq!(installed == pending, same, "{pending:?}");
        };
        check(true, |_| {});
        check(true, |a| a.release.repository.full_name = "new/tool".into());
        check(true, |a| a.release.tag = "v2".into());
        check(true, |a| a.name = "tool-renamed".into());
        check(false, |a| a.id += 1);
        check(false, |a| a.release.id += 1);
        check(false, |a| a.release.repository.id += 1);
        check(false, |a| {
            a.release.repository.api = "https://api.github.com".into()
        });
    }
}
