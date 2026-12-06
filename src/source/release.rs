//! The contract between resolving a forge release, transferring its asset, verifying the
//! bytes, and installing them through a file or archive remote. Digests are lowercase
//! hexadecimal SHA-256, as stamps record them.
// Built by the resolver, transfer, verifier, and installer still to come on this branch.
#![expect(dead_code)]

use std::fmt;

use thiserror::Error;

use crate::manifest::item::ItemId;
use crate::manifest::release::Credentials;

/// A forge with its fields as declared, or the built-in github.com.
#[derive(Debug, Clone)]
pub(crate) struct Forge {
    pub name: ItemId,
    /// The repository HTTPS origin, without a trailing `/`.
    pub origin: String,
    /// The API base, path prefix included, without a trailing `/`.
    pub api: String,
    pub credentials: Credentials,
}

/// A remote's `release`, with its templates resolved.
#[derive(Debug, Clone)]
pub(crate) struct ReleaseSource {
    pub forge: Forge,
    /// `OWNER/REPO`.
    pub repository: String,
    pub release: ReleaseSelector,
    pub asset: AssetSelector,
    pub policy: Policy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReleaseSelector {
    /// The forge's designated latest: not a draft, not a prerelease.
    Latest,
    Tag(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AssetSelector {
    /// Chosen from this host's facts and the formats the remote consumes.
    Host,
    /// A name or one-segment glob that must match exactly one asset.
    Pattern(String),
}

/// What [`Expected`] must hold for a remote's asset. Each requested check must produce its
/// claim; `pin` is the remote's `sha256`.
#[derive(Debug, Clone)]
pub(crate) enum Policy {
    Digest {
        checksums: Option<String>,
        pin: Option<String>,
    },
    Packslip {
        signer: Option<String>,
        bundle: String,
        project: String,
        checksums: Option<String>,
        pin: Option<String>,
    },
}

/// A repository, by the ID its forge assigned. A rename or transfer keeps it; a repository
/// re-created under an old name is another.
#[derive(Debug, Clone)]
pub(crate) struct RepositoryIdentity {
    pub api: String,
    pub id: u64,
    /// `OWNER/REPO` when resolved, for messages.
    pub full_name: String,
}

/// A release, by the ID its forge assigned.
#[derive(Debug, Clone)]
pub(crate) struct ReleaseIdentity {
    pub repository: RepositoryIdentity,
    pub id: u64,
    /// The tag when resolved, for messages.
    pub tag: String,
}

/// An asset, by the ID its forge assigned. An asset deleted and uploaded again under the same
/// name, in the same release, is another asset: that is how a replacement is detected.
#[derive(Debug, Clone)]
pub(crate) struct AssetIdentity {
    pub release: ReleaseIdentity,
    pub id: u64,
    /// The file name when resolved, for messages.
    pub name: String,
}

// Identities are equal when their API base and IDs are; names and tags only describe them.
impl PartialEq for RepositoryIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.api == other.api && self.id == other.id
    }
}

impl PartialEq for ReleaseIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.repository == other.repository && self.id == other.id
    }
}

impl PartialEq for AssetIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.release == other.release && self.id == other.id
    }
}

impl Eq for RepositoryIdentity {}
impl Eq for ReleaseIdentity {}
impl Eq for AssetIdentity {}

/// Where an asset's bytes are requested. Never compared to decide whether a remote changed,
/// and never recorded: the forge redirects it to a short-lived signed URL, followed without
/// credentials.
#[derive(Debug, Clone)]
pub(crate) struct AssetLocator {
    /// `<api>/repos/OWNER/REPO/releases/assets/<id>`, requested as
    /// `application/octet-stream`; the only URL a credential is sent to.
    pub api_url: String,
    /// The forge's download page for the asset, for messages.
    pub browser_url: String,
}

impl AssetLocator {
    /// The locator of `asset`, whose download page is `browser_url`.
    pub fn new(asset: &AssetIdentity, browser_url: String) -> Self {
        let repository = &asset.release.repository;
        Self {
            api_url: format!(
                "{}/repos/{}/releases/assets/{}",
                repository.api, repository.full_name, asset.id
            ),
            browser_url,
        }
    }
}

/// The asset a release source resolved to, with what its forge says about it.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedAsset {
    pub asset: AssetIdentity,
    pub locator: AssetLocator,
    pub size: u64,
    /// The API's `digest`, when it is a SHA-256.
    pub forge_digest: Option<String>,
    /// The release's `immutable` flag, false when absent.
    pub immutable: bool,
}

/// A release's Packslip bundle, verified for the expected project, signer, and release.
/// Only the bundle's verifier makes one, before any artifact is chosen; selection then chooses
/// among `artifacts` alone, so an asset the bundle does not sign is never a candidate and no
/// payload is requested before the bundle is trusted.
#[derive(Debug, Clone)]
pub(crate) struct SignedRelease {
    pub bundle: AssetIdentity,
    pub signer: String,
    pub artifacts: Vec<SignedArtifact>,
}

/// One artifact a verified bundle signs.
#[derive(Debug, Clone)]
pub(crate) struct SignedArtifact {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

/// Where a claim about an asset's digest came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Evidence {
    /// The forge's published `digest`.
    ForgeDigest,
    /// The entry for the asset in a publisher's checksum file.
    ChecksumFile { asset: AssetIdentity, entry: String },
    /// The remote's `sha256`.
    ManifestPin,
    /// The artifact's digest in a verified bundle.
    Packslip {
        bundle: AssetIdentity,
        signer: String,
    },
}

impl fmt::Display for Evidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ForgeDigest => f.write_str("the forge's digest"),
            Self::ChecksumFile { asset, .. } => write!(f, "checksum file `{}`", asset.name),
            Self::ManifestPin => f.write_str("the remote's sha256"),
            Self::Packslip { bundle, .. } => write!(f, "signed bundle `{}`", bundle.name),
        }
    }
}

/// One source's claim of an asset's SHA-256.
#[derive(Debug, Clone)]
pub(crate) struct Claim {
    pub sha256: String,
    pub evidence: Evidence,
}

/// What an asset's staged bytes must be, gathered before they are transferred.
#[derive(Debug, Clone)]
pub(crate) struct Expected {
    pub asset: AssetIdentity,
    pub size: Option<u64>,
    pub claims: Vec<Claim>,
    pub immutable: bool,
    pub signer: Option<String>,
}

impl Expected {
    /// What `resolved` must be from its forge's word and the remote's `pin`.
    pub fn new(resolved: &ResolvedAsset, pin: Option<&str>) -> Self {
        let mut claims: Vec<Claim> = Vec::new();
        if let Some(sha256) = &resolved.forge_digest {
            claims.push(Claim {
                sha256: sha256.clone(),
                evidence: Evidence::ForgeDigest,
            });
        }
        if let Some(pin) = pin {
            claims.push(Claim {
                sha256: pin.to_ascii_lowercase(),
                evidence: Evidence::ManifestPin,
            });
        }
        Self {
            asset: resolved.asset.clone(),
            size: Some(resolved.size),
            claims,
            immutable: resolved.immutable,
            signer: None,
        }
    }

    /// What `resolved` must be as the artifact `signed` signs under its name: the signed size
    /// and SHA-256 as well as the forge's word and the remote's `pin`. The bundle must belong
    /// to `resolved`'s release and sign exactly one artifact of that name.
    pub fn signed(
        resolved: &ResolvedAsset,
        signed: &SignedRelease,
        pin: Option<&str>,
    ) -> Result<Self, Mismatch> {
        if signed.bundle.release != resolved.asset.release {
            return Err(Mismatch::OtherRelease {
                bundle: signed.bundle.release.tag.clone(),
                asset: resolved.asset.release.tag.clone(),
            });
        }
        let name = &resolved.asset.name;
        let mut named = signed
            .artifacts
            .iter()
            .filter(|artifact| artifact.name == *name);
        let artifact = match (named.next(), named.next()) {
            (Some(artifact), None) => artifact,
            (first, _) => {
                return Err(Mismatch::Unsigned {
                    name: name.clone(),
                    signed: if first.is_some() { 2 } else { 0 },
                });
            }
        };
        if resolved.size != artifact.size {
            return Err(Mismatch::Size {
                expected: artifact.size,
                actual: resolved.size,
            });
        }
        let mut expected = Self::new(resolved, pin);
        expected.claims.insert(
            0,
            Claim {
                sha256: artifact.sha256.clone(),
                evidence: Evidence::Packslip {
                    bundle: signed.bundle.clone(),
                    signer: signed.signer.clone(),
                },
            },
        );
        expected.signer = Some(signed.signer.clone());
        Ok(expected)
    }

    /// Check the staged bytes' `sha256` and `size`: at least one claim, every claim equal to
    /// the digest, and any known size equal to the count.
    pub fn verify(self, sha256: &str, size: u64) -> Result<Verified, Mismatch> {
        if self.claims.is_empty() {
            return Err(Mismatch::NoEvidence);
        }
        if let Some(expected) = self.size.filter(|expected| *expected != size) {
            return Err(Mismatch::Size {
                expected,
                actual: size,
            });
        }
        if let Some(claim) = self.claims.iter().find(|claim| claim.sha256 != sha256) {
            return Err(Mismatch::Digest {
                evidence: Box::new(claim.evidence.clone()),
                expected: claim.sha256.clone(),
                actual: sha256.to_owned(),
            });
        }
        Ok(Verified {
            asset: self.asset,
            sha256: sha256.to_owned(),
            size,
            evidence: self
                .claims
                .into_iter()
                .map(|claim| claim.evidence)
                .collect(),
            immutable: self.immutable,
            signer: self.signer,
        })
    }
}

/// Why an asset is not what its evidence says.
#[derive(Debug, Error)]
pub(crate) enum Mismatch {
    #[error(
        "nothing vouches for its bytes: the forge publishes no digest, and no checksum file or sha256 is configured"
    )]
    NoEvidence,

    #[error("the signed bundle is release `{bundle}`'s, not release `{asset}`'s")]
    OtherRelease { bundle: String, asset: String },

    #[error("the signed bundle signs {} artifact named `{name}`", if *.signed == 0 { "no" } else { "more than one" })]
    Unsigned { name: String, signed: usize },

    #[error("it is {actual} bytes, not the {expected} expected")]
    Size { expected: u64, actual: u64 },

    #[error("its SHA-256 is {actual}, not the {expected} that {evidence} gives")]
    Digest {
        evidence: Box<Evidence>,
        expected: String,
        actual: String,
    },
}

/// An asset whose staged bytes matched every claim, which the installer records with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Verified {
    pub asset: AssetIdentity,
    pub sha256: String,
    pub size: u64,
    pub evidence: Vec<Evidence>,
    pub immutable: bool,
    pub signer: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const API: &str = "https://api.github.com";

    fn asset(repository: u64, release: u64, tag: &str, id: u64, name: &str) -> AssetIdentity {
        AssetIdentity {
            release: ReleaseIdentity {
                repository: RepositoryIdentity {
                    api: API.to_owned(),
                    id: repository,
                    full_name: "jdx/hk".to_owned(),
                },
                id: release,
                tag: tag.to_owned(),
            },
            id,
            name: name.to_owned(),
        }
    }

    fn resolved(asset: AssetIdentity, size: u64, forge_digest: Option<&str>) -> ResolvedAsset {
        ResolvedAsset {
            locator: AssetLocator::new(&asset, String::new()),
            asset,
            size,
            forge_digest: forge_digest.map(str::to_owned),
            immutable: false,
        }
    }

    const NAME: &str = "hk-x86_64-unknown-linux-gnu.tar.gz";
    const SIGNED: &str = "aa00000000000000000000000000000000000000000000000000000000000000";
    const OTHER: &str = "bb00000000000000000000000000000000000000000000000000000000000000";

    #[test]
    fn an_asset_uploaded_again_under_its_name_and_tag_is_another_asset() {
        let before = asset(922_514_152, 7, "v2.15.0", 101, NAME);
        let after = asset(922_514_152, 7, "v2.15.0", 205, NAME);
        assert_ne!(
            before, after,
            "same tag and name, new asset ID: a replacement"
        );
        assert_ne!(
            AssetLocator::new(&before, String::new()).api_url,
            AssetLocator::new(&after, String::new()).api_url
        );

        let renamed = asset(922_514_152, 7, "v2.15.0", 101, "hk.tar.gz");
        assert_eq!(before, renamed, "names describe an asset; IDs decide it");
        let recreated = asset(1, 7, "v2.15.0", 101, NAME);
        assert_ne!(
            before, recreated,
            "a re-created repository is another repository"
        );
    }

    #[test]
    fn a_locator_asks_the_api_for_the_asset_by_its_id() {
        let asset = asset(922_514_152, 7, "v2.15.0", 101, NAME);
        assert_eq!(
            AssetLocator::new(&asset, String::new()).api_url,
            "https://api.github.com/repos/jdx/hk/releases/assets/101"
        );
    }

    fn signed_release() -> SignedRelease {
        SignedRelease {
            bundle: asset(922_514_152, 7, "v2.15.0", 100, "packslip.sigstore.json"),
            signer: "ps1_example".to_owned(),
            artifacts: vec![SignedArtifact {
                name: NAME.to_owned(),
                size: 4,
                sha256: SIGNED.to_owned(),
            }],
        }
    }

    #[test]
    fn a_signed_artifact_carries_its_name_size_and_digest_into_verification() {
        let signed = signed_release();
        let candidate = resolved(asset(922_514_152, 7, "v2.15.0", 101, NAME), 4, None);
        let expected = Expected::signed(&candidate, &signed, None)
            .expect("the asset carries the signed name and size");

        let verified = expected
            .clone()
            .verify(SIGNED, 4)
            .expect("the signed digest and size match");
        assert_eq!(verified.signer.as_deref(), Some("ps1_example"));
        assert!(matches!(verified.evidence[..], [Evidence::Packslip { .. }]));

        let message = expected.clone().verify(OTHER, 4).unwrap_err().to_string();
        assert!(
            message.contains("signed bundle `packslip.sigstore.json`"),
            "{message}"
        );
        assert!(matches!(
            expected.verify(SIGNED, 5),
            Err(Mismatch::Size { expected: 4, .. })
        ));

        let unsigned = resolved(asset(922_514_152, 7, "v2.15.0", 102, "hk.tar.gz"), 4, None);
        assert!(matches!(
            Expected::signed(&unsigned, &signed, None),
            Err(Mismatch::Unsigned { signed: 0, .. })
        ));
        let mut twice = signed_release();
        twice.artifacts.push(twice.artifacts[0].clone());
        assert!(matches!(
            Expected::signed(&candidate, &twice, None),
            Err(Mismatch::Unsigned { signed: 2, .. })
        ));
    }

    #[test]
    fn a_bundle_vouches_only_for_its_own_release() {
        let signed = signed_release();
        for other in [
            asset(922_514_152, 8, "v2.16.0", 101, NAME),
            asset(1, 7, "v2.15.0", 101, NAME),
        ] {
            let message = Expected::signed(&resolved(other, 4, None), &signed, None)
                .unwrap_err()
                .to_string();
            assert!(message.contains("release `v2.15.0`'s"), "{message}");
        }
    }

    #[test]
    fn every_claim_must_agree_and_one_must_exist() {
        let signed = signed_release();
        let candidate = resolved(asset(922_514_152, 7, "v2.15.0", 101, NAME), 4, Some(OTHER));
        let expected = Expected::signed(&candidate, &signed, None)
            .expect("the asset carries the signed name and size");
        assert!(
            expected.verify(SIGNED, 4).is_err(),
            "a forge digest that disagrees with the signature fails"
        );

        let unvouched = Expected::new(&candidate_without_digest(), None);
        assert!(matches!(
            unvouched.verify(SIGNED, 4),
            Err(Mismatch::NoEvidence)
        ));
        let pinned = Expected::new(&candidate_without_digest(), Some(&SIGNED.to_uppercase()));
        let verified = pinned.verify(SIGNED, 4).expect("the pin matches");
        assert_eq!(verified.evidence, [Evidence::ManifestPin]);
    }

    fn candidate_without_digest() -> ResolvedAsset {
        resolved(asset(922_514_152, 7, "v2.15.0", 101, NAME), 4, None)
    }
}
