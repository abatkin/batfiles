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
use crate::source::release::cache::{Held, Lookup, Refresh, ReleaseCache};
use crate::source::release::resolve::ResolvedRelease;
use crate::source::release::select::{Consumes, Host};
use crate::source::release::{
    AssetIdentity, AssetSelector, Evidence, Libc, Policy, ReleaseSelector, ReleaseSource, Verified,
};

/// What resolving the run's release remotes needs: the leaf's `[forges]`, this host, and the
/// release cache, loaded when a release remote first needs it and saved once at the end.
pub(crate) struct Releases<'a> {
    forges: &'a BTreeMap<ItemId, release::Forge>,
    host: Host,
    path: PathBuf,
    now: Timestamp,
    cache: Option<ReleaseCache>,
    /// The remote resolved last, and what the cache held for it before.
    before: Option<(ItemId, Held)>,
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
            before: None,
        }
    }

    /// The forges a release may name.
    pub fn forges(&self) -> &BTreeMap<ItemId, release::Forge> {
        self.forges
    }

    /// Resolve `source`, the release of `remote`, which installs what `consumes` says, asking
    /// the forge through `client` when the cache cannot answer: always when `refresh` is set.
    /// A malformed cache fails, as does a cached resolution without the checksum file `source`
    /// names. Until another remote is resolved, [`Self::revert`] undoes what this recorded.
    pub fn resolve<'c>(
        &mut self,
        remote: &ItemId,
        source: &ReleaseSource,
        consumes: Consumes,
        refresh: bool,
        reporter: &Reporter,
        client: impl FnOnce() -> &'c Client,
    ) -> Result<ResolvedRelease, Error> {
        if self.cache.is_none() {
            self.cache = Some(ReleaseCache::load(&self.path)?);
        }
        let cache = self.cache.as_mut().expect("loaded above");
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
        let held = cache.held(&lookup);
        let resolved = cache.resolve(&lookup, refresh, self.now, reporter, client)?;
        self.before = Some((remote.clone(), held));
        if let Some(checksums) = source.checksums()
            && resolved.checksums.is_none()
        {
            return Err(Error::ReleaseCacheIncomplete {
                remote: remote.clone(),
                path: self.path.clone(),
                checksums: checksums.to_owned(),
            });
        }
        Ok(resolved)
    }

    /// The previous payload for the last lookup of `remote`.
    pub fn previous_payload(&self, remote: &ItemId) -> Option<AssetIdentity> {
        let (resolved, held) = self.before.as_ref()?;
        if resolved != remote {
            return None;
        }
        held.payload()
    }

    /// Restore the last lookup's snapshot for `remote` after a failed installation or
    /// a preview of a replacement for the installed payload.
    pub fn revert(&mut self, remote: &ItemId) {
        if let Some((_, held)) = self.before.take_if(|(resolved, _)| resolved == remote)
            && let Some(cache) = &mut self.cache
        {
            cache.restore(held);
        }
    }

    /// Save what the forges answered, warning through `reporter` if it cannot be saved.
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
    verify: VerifyStamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    packslip: Option<PackslipStamp>,
    payload: AssetStamp,
    /// Absent only before installation; a stamp read without it claims nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    verified: Option<VerifiedStamp>,
}

impl PartialEq for ReleaseStamp {
    fn eq(&self, other: &Self) -> bool {
        self.forge == other.forge
            && self.api == other.api
            && self.origin == other.origin
            && self.repository == other.repository
            && self.tag == other.tag
            && self.asset == other.asset
            && self.libc == other.libc
            && self.glibc_min == other.glibc_min
            && self.checksums == other.checksums
            && self.verify == other.verify
            && self.packslip == other.packslip
            && self.payload == other.payload
    }
}

impl Eq for ReleaseStamp {}

impl ReleaseStamp {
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
        let (verify, packslip) = match &source.policy {
            Policy::Digest { .. } => (VerifyStamp::Digest, None),
            Policy::Packslip {
                signer,
                bundle,
                project,
                ..
            } => (
                VerifyStamp::Packslip,
                Some(PackslipStamp {
                    signer: signer.clone(),
                    bundle: bundle.clone(),
                    project: project.clone(),
                }),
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
            verify,
            packslip,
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
            signer: verified.signer.clone(),
            evidence: verified.evidence.iter().map(EvidenceStamp::new).collect(),
        });
    }

    /// Whether it records an installation, as a stamp read from disk must.
    pub fn is_installed(&self) -> bool {
        self.verified.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum VerifyStamp {
    Digest,
    Packslip,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct PackslipStamp {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signer: Option<String>,
    bundle: String,
    project: String,
}

/// An asset by the IDs its forge assigned, under the stamp's `api`, with the names it had.
/// Equal when the IDs are.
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

impl PartialEq for AssetStamp {
    fn eq(&self, other: &Self) -> bool {
        (self.repository_id, self.release_id, self.id)
            == (other.repository_id, other.release_id, other.id)
    }
}

impl Eq for AssetStamp {}

/// What verified the installed bytes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct VerifiedStamp {
    size: u64,
    /// Each as `<algorithm>:<hex>`.
    digests: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    immutable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signer: Option<String>,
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
    Packslip {
        bundle: AssetStamp,
        signer: String,
    },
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
            Evidence::Packslip { bundle, signer } => Self::Packslip {
                bundle: AssetStamp::new(bundle),
                signer: signer.clone(),
            },
        }
    }
}
