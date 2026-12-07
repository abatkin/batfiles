//! The contract between resolving a forge release, transferring its asset, verifying the
//! bytes, and installing them through a file or archive remote. Digests are lowercase
//! hexadecimal SHA-256, as stamps record them.
// Built by the resolver, transfer, verifier, and installer still to come on this branch.
#![expect(dead_code)]

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;

use thiserror::Error;

use crate::error::Error as CrateError;
use crate::manifest::check::ValueRule;
use crate::manifest::item::ItemId;
use crate::manifest::release::{self, Credentials, GITHUB, Verify};
use crate::manifest::template::{Resolver, TemplateString};

pub(crate) mod cache;
pub(crate) mod resolve;
pub(crate) mod select;

/// The bundle a Packslip release publishes unless `bundle` names another.
const DEFAULT_BUNDLE: &str = "packslip.sigstore.json";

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

impl Forge {
    /// The forge a release names: `github`, the default, or a key of `declared`. `None` for a
    /// name `declared` lacks, which validation refuses.
    pub fn named(
        name: Option<&ItemId>,
        declared: &BTreeMap<ItemId, release::Forge>,
    ) -> Option<Self> {
        let trimmed = |url: &str| url.trim_end_matches('/').to_owned();
        match name {
            None => Some(Self::github()),
            Some(name) if name.as_str() == GITHUB => Some(Self::github()),
            Some(name) => declared.get(name).map(|forge| Self {
                name: name.clone(),
                origin: trimmed(&forge.origin),
                api: trimmed(&forge.api),
                credentials: forge.credentials,
            }),
        }
    }

    /// The built-in github.com.
    fn github() -> Self {
        Self {
            name: ItemId::try_from(GITHUB.to_owned()).expect("`github` is an ID"),
            origin: "https://github.com".to_owned(),
            api: "https://api.github.com".to_owned(),
            credentials: Credentials::Git,
        }
    }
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

impl ReleaseSource {
    /// The source `release` declares, its templates resolved by `fields`, on its forge among
    /// `forges`, pinned by the remote's resolved `sha256`, if any.
    pub fn new(
        release: &release::Release,
        sha256: Option<&str>,
        forges: &BTreeMap<ItemId, release::Forge>,
        fields: &Resolver<'_, '_>,
    ) -> Result<Self, CrateError> {
        let forge = Forge::named(release.forge.as_ref(), forges)
            .expect("validation refuses a release naming an undeclared forge");
        let repository = fields
            .field("repo", &release.repo, ValueRule::GithubRepository)?
            .into_owned();
        let optional = |field, value: Option<&TemplateString>, rule| {
            fields
                .optional(field, value, rule)
                .map(|value| value.map(std::borrow::Cow::into_owned))
        };
        let tag = optional("tag", release.tag.as_ref(), ValueRule::GitRef)?;
        let asset = match optional("asset", release.asset.as_ref(), ValueRule::AssetName)? {
            Some(pattern) => AssetSelector::Pattern(pattern),
            None => AssetSelector::Host {
                libc: match optional("libc", release.libc.as_ref(), ValueRule::Libc)?.as_deref() {
                    Some("gnu") => Libc::Gnu,
                    Some("musl") => Libc::Musl,
                    _ => Libc::Auto,
                },
                glibc_min: optional(
                    "glibc-min",
                    release.glibc_min.as_ref(),
                    ValueRule::GlibcVersion,
                )?
                .as_deref()
                .and_then(Version::parse),
            },
        };
        let checksums = optional(
            "checksums",
            release.checksums.as_ref(),
            ValueRule::AssetName,
        )?;
        let pin = sha256.map(str::to_ascii_lowercase);
        let policy = match (release.verify, &release.packslip) {
            (Verify::Packslip, options) => Policy::Packslip {
                signer: options.as_ref().and_then(|options| options.signer.clone()),
                bundle: options
                    .as_ref()
                    .and_then(|options| options.bundle.clone())
                    .unwrap_or_else(|| DEFAULT_BUNDLE.to_owned()),
                project: options
                    .as_ref()
                    .and_then(|options| options.project.clone())
                    .unwrap_or_else(|| {
                        let host = forge.origin.split_once("://").map_or("", |(_, rest)| rest);
                        format!("{host}/{repository}")
                    }),
                checksums,
                pin,
            },
            (Verify::Digest, _) => Policy::Digest { checksums, pin },
        };
        Ok(Self {
            forge,
            repository,
            release: tag.map_or(ReleaseSelector::Latest, ReleaseSelector::Tag),
            asset,
            policy,
        })
    }

    /// The checksum file's pattern, under either policy.
    pub fn checksums(&self) -> Option<&str> {
        match &self.policy {
            Policy::Digest { checksums, .. } | Policy::Packslip { checksums, .. } => {
                checksums.as_deref()
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReleaseSelector {
    /// The forge's designated latest: not a draft, not a prerelease.
    Latest,
    Tag(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AssetSelector {
    /// Chosen from this host's facts and the formats the remote consumes, preferring a Linux
    /// build for `libc`, and taking `glibc_min` as the least glibc the GNU build needs.
    Host {
        libc: Libc,
        glibc_min: Option<Version>,
    },
    /// A name or one-segment glob that must match exactly one asset.
    Pattern(String),
}

/// `libc`: the C library family a Linux build is selected for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Libc {
    /// The host's, preferring it and falling back as selection describes.
    Auto,
    Gnu,
    Musl,
}

/// A version of dot-separated decimal components, such as glibc's `2.39.9000`, ordered
/// numerically one component at a time, a missing component counting as zero.
#[derive(Debug, Clone)]
pub(crate) struct Version(Vec<String>);

impl Version {
    /// `text` as a version, or `None` unless it is decimal components separated by `.`.
    pub fn parse(text: &str) -> Option<Self> {
        text.split('.')
            .map(|component| {
                (!component.is_empty() && component.bytes().all(|byte| byte.is_ascii_digit()))
                    .then(|| component.trim_start_matches('0').to_owned())
            })
            .collect::<Option<Vec<_>>>()
            .map(Self)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let components: Vec<&str> = self
            .0
            .iter()
            .map(|component| if component.is_empty() { "0" } else { component })
            .collect();
        f.write_str(&components.join("."))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        let length = self.0.len().max(other.0.len());
        let component = |version: &Self, at: usize| -> (usize, String) {
            let digits = version.0.get(at).cloned().unwrap_or_default();
            (digits.len(), digits)
        };
        (0..length)
            .map(|at| component(self, at).cmp(&component(other, at)))
            .find(|ordering| ordering.is_ne())
            .unwrap_or(Ordering::Equal)
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Version {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Version {}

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

    #[test]
    fn a_forge_is_github_unless_named_and_has_no_trailing_slash() {
        let corp = ItemId::try_from("corp".to_owned()).expect("an ID");
        let declared = BTreeMap::from([(
            corp.clone(),
            toml::from_str::<release::Forge>(
                "origin = \"https://ghe.example.com/\"\napi = \"https://ghe.example.com/api/v3/\"\n",
            )
            .expect("a forge"),
        )]);
        let github = Forge::named(None, &declared).expect("the built-in forge");
        assert_eq!(
            (
                github.name.as_str(),
                github.api.as_str(),
                github.credentials
            ),
            (GITHUB, API, Credentials::Git)
        );
        let named = Forge::named(Some(&github.name), &declared).expect("the built-in forge");
        assert_eq!(named.origin, "https://github.com");

        let forge = Forge::named(Some(&corp), &declared).expect("a declared forge");
        assert_eq!(
            (forge.origin.as_str(), forge.api.as_str(), forge.credentials),
            (
                "https://ghe.example.com",
                "https://ghe.example.com/api/v3",
                Credentials::None
            )
        );
        let other = ItemId::try_from("other".to_owned()).expect("an ID");
        assert!(Forge::named(Some(&other), &declared).is_none());
    }

    /// The source `document`, a remote's `release`, declares with `arch` declared as
    /// `aarch64`.
    fn declared(document: &str, sha256: Option<&str>) -> Result<ReleaseSource, CrateError> {
        use crate::env::Environment;
        use crate::manifest::condition::{Bindings, HostNamespaces};
        use crate::manifest::template::EnvAccess;
        use crate::vars::name::VarName;
        use crate::vars::scope::{VarScope, VarValue};

        #[derive(serde::Deserialize)]
        struct Holder {
            #[serde(deserialize_with = "release::string_or_table")]
            release: Option<release::Release>,
        }
        let release = toml::from_str::<Holder>(document)
            .expect("a release")
            .release
            .expect("a release");
        let arch = VarName::try_from("arch".to_owned()).expect("valid name");
        let host =
            HostNamespaces::capture(&Environment::from_pairs(std::iter::empty::<(&str, &str)>()));
        let scope = VarScope::layered(
            BTreeMap::from([(arch, VarValue::Static("aarch64".to_owned()))]),
            BTreeMap::new(),
            BTreeMap::new(),
            &[],
            &host,
        )
        .expect("literal values prime");
        let bindings = Bindings::new(&scope, &host);
        let fields = Resolver::new("remote tool", &bindings, EnvAccess::Allowed);
        ReleaseSource::new(&release, sha256, &BTreeMap::new(), &fields)
    }

    #[test]
    fn a_shorthand_follows_the_latest_release_and_selects_for_the_host() {
        let source = declared("release = \"junegunn/fzf\"\n", None).expect("a source");
        assert_eq!(source.forge.api, API);
        assert_eq!(source.repository, "junegunn/fzf");
        assert_eq!(source.release, ReleaseSelector::Latest);
        assert_eq!(
            source.asset,
            AssetSelector::Host {
                libc: Libc::Auto,
                glibc_min: None
            }
        );
        assert!(matches!(
            source.policy,
            Policy::Digest {
                checksums: None,
                pin: None
            }
        ));
    }

    #[test]
    fn host_fields_resolve_their_templates_and_a_pin_is_lowercased() {
        let source = declared(
            "release = { repo = \"a/b\", tag = \"v1\", checksums = \"SHA256SUMS\", \
             libc = \"${{'aarch64': 'musl', 'x86_64': 'gnu'}[arch]}\", \
             glibc-min = \"${{'aarch64': '2.31', 'x86_64': '2.17'}[arch]}\" }\n",
            Some("AB"),
        )
        .expect("a source");
        assert_eq!(source.release, ReleaseSelector::Tag("v1".to_owned()));
        assert_eq!(
            source.asset,
            AssetSelector::Host {
                libc: Libc::Musl,
                glibc_min: Version::parse("2.31")
            }
        );
        assert_eq!(source.checksums(), Some("SHA256SUMS"));
        assert!(matches!(source.policy, Policy::Digest { pin: Some(ref pin), .. } if pin == "ab"));

        let message = declared("release = { repo = \"a/b\", libc = \"${arch}\" }\n", None)
            .expect_err("`aarch64` is not a libc")
            .to_string();
        assert!(
            message.contains("remote tool") && message.contains("libc"),
            "{message}"
        );
    }

    #[test]
    fn a_packslip_project_defaults_to_the_origin_host_and_repository() {
        let source = declared(
            "release = { repo = \"jdx/hk\", verify = \"packslip\" }\n",
            None,
        )
        .expect("a source");
        assert!(matches!(
            source.policy,
            Policy::Packslip { ref project, ref bundle, .. }
                if project == "github.com/jdx/hk" && bundle == DEFAULT_BUNDLE
        ));
    }

    #[test]
    fn versions_compare_numerically_one_component_at_a_time() {
        let version = |text| Version::parse(text).expect("a version");
        assert!(version("2.9") < version("2.31"));
        assert!(version("2.39.9000") > version("2.39"));
        assert_eq!(version("2.31"), version("2.31.0"));
        assert_eq!(version("02.031"), version("2.31"));
        assert!(version("2.100000000000000000000") > version("2.99999999999999999999"));
        assert_eq!(version("2.031.0").to_string(), "2.31.0");
        for invalid in ["", "2.", ".2", "2.x", "v2"] {
            assert!(Version::parse(invalid).is_none(), "{invalid}");
        }
    }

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
