//! A file or archive remote's [`release`](../../docs/repoformat.md#release-sources) source,
//! and the [`[forges]`](../../docs/repoformat.md#forges) it names.
// Read by the release resolver, transfer, and verifier still to be built on this branch.
#![cfg_attr(not(test), expect(dead_code))]

use std::collections::BTreeMap;
use std::fmt;

use serde::de::value::MapAccessDeserializer;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

use super::DeclarationName;
use super::check::{ManifestError, ValueRule, check_optional_template, check_template};
use crate::manifest::item::ItemId;
use crate::manifest::template::TemplateString;

/// The built-in forge, github.com, which a release names unless it says otherwise.
pub(crate) const GITHUB: &str = "github";

/// Origin and API hosts that are one forge, so a credential looked up for the first may be sent
/// to the second. Any other forge's API shares its origin's host.
const TRUSTED_API_HOSTS: [(&str, &str); 1] = [("github.com", "api.github.com")];

/// `release`: a forge release a file or archive remote takes its bytes from.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct Release {
    /// `OWNER/REPO`.
    pub repo: TemplateString,
    /// A `[forges]` key, or `github`; absent, `github`.
    pub forge: Option<ItemId>,
    /// One exact tag; absent, the forge's latest release.
    pub tag: Option<TemplateString>,
    /// An asset name or one-segment glob; absent, selected for this host.
    pub asset: Option<TemplateString>,
    /// The C library family a Linux build is selected for: `auto`, `gnu`, or `musl`; absent,
    /// `auto`. Only without `asset`.
    pub libc: Option<TemplateString>,
    /// The publisher's minimum glibc version for its GNU build. Only without `asset`.
    pub glibc_min: Option<TemplateString>,
    /// Which evidence the asset's bytes must have.
    #[serde(default)]
    pub verify: Verify,
    /// A checksum asset in the same release, by name or one-segment glob.
    pub checksums: Option<TemplateString>,
    /// Bundle options for `verify = "packslip"`.
    pub packslip: Option<PackslipOptions>,
}

/// Deserialize a remote's `release` field: a table, or a string as the github.com shorthand
/// for a table holding only `repo`.
pub(crate) fn string_or_table<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Release>, D::Error> {
    struct ReleaseVisitor;

    impl<'de> Visitor<'de> for ReleaseVisitor {
        type Value = Release;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a repository as `OWNER/REPO`, or a release table")
        }

        fn visit_str<E: de::Error>(self, value: &str) -> Result<Release, E> {
            Ok(Release {
                repo: TemplateString::from(value.to_owned()),
                forge: None,
                tag: None,
                asset: None,
                libc: None,
                glibc_min: None,
                verify: Verify::default(),
                checksums: None,
                packslip: None,
            })
        }

        fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Release, A::Error> {
            Release::deserialize(MapAccessDeserializer::new(map))
        }
    }

    deserializer.deserialize_any(ReleaseVisitor).map(Some)
}

impl Release {
    /// Check the release's templates, that `libc` and `glibc-min` go without `asset`, that
    /// `packslip` goes with `verify = "packslip"`, and that `forge` names `github` or one of
    /// `forges`.
    pub fn validate(
        &self,
        forges: &BTreeMap<ItemId, Forge>,
        record: &DeclarationName,
    ) -> Result<(), ManifestError> {
        check_template(&self.repo, "repo", ValueRule::GithubRepository, record)?;
        check_optional_template(self.tag.as_ref(), "tag", ValueRule::GitRef, record)?;
        check_optional_template(self.asset.as_ref(), "asset", ValueRule::AssetName, record)?;
        check_optional_template(
            self.checksums.as_ref(),
            "checksums",
            ValueRule::AssetName,
            record,
        )?;
        check_optional_template(self.libc.as_ref(), "libc", ValueRule::Libc, record)?;
        check_optional_template(
            self.glibc_min.as_ref(),
            "glibc-min",
            ValueRule::GlibcVersion,
            record,
        )?;
        if self.asset.is_some() {
            for (field, value) in [("libc", &self.libc), ("glibc-min", &self.glibc_min)] {
                if value.is_some() {
                    return Err(ManifestError::HostFieldWithAsset {
                        record: record.clone(),
                        field,
                    });
                }
            }
        }
        if self.packslip.is_some() && self.verify != Verify::Packslip {
            return Err(ManifestError::PackslipWithoutVerify {
                record: record.clone(),
            });
        }
        match &self.forge {
            Some(forge) if forge.as_str() != GITHUB && !forges.contains_key(forge) => {
                Err(ManifestError::ForgeUndeclared {
                    record: record.clone(),
                    forge: forge.clone(),
                })
            }
            _ => Ok(()),
        }
    }
}

/// `verify`: the policy an asset's bytes are checked under.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Verify {
    /// At least one SHA-256 claim: the forge's digest, a checksum file, or a pin.
    #[default]
    Digest,
    /// A Packslip bundle signed for the project and release, which also chooses the asset.
    Packslip,
}

/// `packslip`: how to find and trust a release's signed bundle.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct PackslipOptions {
    /// The signer's `ps1_` fingerprint, which replaces first-use trust.
    pub signer: Option<String>,
    /// The bundle's asset name; absent, `packslip.sigstore.json`.
    pub bundle: Option<String>,
    /// The signed project; absent, the origin's host and `OWNER/REPO`.
    pub project: Option<String>,
}

/// A `[forges]` entry: a server with GitHub's release API.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct Forge {
    /// The repository HTTPS origin, which credentials are looked up for.
    pub origin: String,
    /// The base every API path is appended to, path prefix included.
    pub api: String,
    /// Whether to ask Git's credential helpers.
    #[serde(default)]
    pub credentials: Credentials,
}

impl Forge {
    /// Check that `id` is not the built-in forge's, that `origin` and `api` are release hosts,
    /// and that a forge sending credentials names `https://` for both, with an `api` on the
    /// origin's host and port or on a [trusted](TRUSTED_API_HOSTS) API host for it.
    pub fn validate(&self, id: &ItemId) -> Result<(), ManifestError> {
        if id.as_str() == GITHUB {
            return Err(ManifestError::ForgeReserved);
        }
        let record = DeclarationName::Forge(id.clone());
        for (field, value) in [("origin", &self.origin), ("api", &self.api)] {
            let rule = ValueRule::ReleaseHost;
            rule.check(value).map_err(|source| ManifestError::Value {
                record: record.clone(),
                field,
                value: if rule.may_show(value) {
                    value.clone()
                } else {
                    String::new()
                },
                source,
            })?;
            if self.credentials == Credentials::Git
                && !value
                    .get(..8)
                    .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
            {
                return Err(ManifestError::ForgeCredentialsNotHttps { record, field });
            }
        }
        if self.credentials == Credentials::Git && !api_trusted(&self.origin, &self.api) {
            return Err(ManifestError::ForgeCredentialsElsewhere { record });
        }
        Ok(())
    }
}

/// Whether a credential looked up for `origin` may be sent to `api`, two `https://` release
/// hosts: both name one host, compared ignoring ASCII case, and one effective port, or they are
/// a [trusted pair](TRUSTED_API_HOSTS) on port 443.
fn api_trusted(origin: &str, api: &str) -> bool {
    let endpoint = |url: &str| {
        url.parse::<ureq::http::Uri>().ok().and_then(|uri| {
            let host = uri.host()?.to_ascii_lowercase();
            Some((host, uri.port_u16().unwrap_or(HTTPS_PORT)))
        })
    };
    let (Some((origin_host, origin_port)), Some((api_host, api_port))) =
        (endpoint(origin), endpoint(api))
    else {
        return false;
    };
    origin_port == api_port
        && (origin_host == api_host
            || origin_port == HTTPS_PORT
                && TRUSTED_API_HOSTS
                    .iter()
                    .any(|(trusted_origin, trusted_api)| {
                        origin_host == *trusted_origin && api_host == *trusted_api
                    }))
}

/// The port an `https://` URL that names none uses.
const HTTPS_PORT: u16 = 443;

/// `credentials`: where a forge's requests get a credential.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Credentials {
    /// Never: every request is anonymous.
    #[default]
    None,
    /// From `git credential fill`, for the origin and the repository's path.
    Git,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(name: &str) -> ItemId {
        ItemId::try_from(name.to_owned()).expect("valid ID")
    }

    /// A record holding only a `release` field, as a remote reads it.
    #[derive(Debug, Deserialize)]
    struct Holder {
        #[serde(deserialize_with = "string_or_table")]
        release: Option<Release>,
    }

    fn release(document: &str) -> Release {
        toml::from_str::<Holder>(document)
            .unwrap_or_else(|error| panic!("{error}"))
            .release
            .expect("a release")
    }

    fn forge(document: &str) -> Forge {
        toml::from_str(document).unwrap_or_else(|error| panic!("{error}"))
    }

    fn corp() -> BTreeMap<ItemId, Forge> {
        BTreeMap::from([(
            id("corp"),
            forge(
                "origin = \"https://ghe.example.com\"\napi = \"https://ghe.example.com/api/v3\"\n",
            ),
        )])
    }

    fn refused(document: &str) -> String {
        release(document)
            .validate(&corp(), &DeclarationName::Remote(id("tool")))
            .expect_err("expected the release to be refused")
            .to_string()
    }

    #[test]
    fn a_string_is_a_github_repository_followed_at_its_latest_release() {
        let release = release("release = \"junegunn/fzf\"\n");
        assert_eq!(release.repo.source(), "junegunn/fzf");
        assert!(release.forge.is_none() && release.tag.is_none() && release.asset.is_none());
        assert_eq!(release.verify, Verify::Digest);
    }

    #[test]
    fn a_table_names_a_forge_a_tag_an_asset_and_a_policy() {
        let release = release(
            "release = { forge = \"corp\", repo = \"platform/deploy\", tag = \"v${v}\", \
             asset = \"deploy-*-linux\", verify = \"packslip\", packslip = { signer = \"ps1_x\" } }\n",
        );
        assert!(
            release
                .validate(&corp(), &DeclarationName::Remote(id("tool")))
                .is_ok()
        );
        assert_eq!(release.verify, Verify::Packslip);
    }

    #[test]
    fn a_release_refuses_what_it_cannot_follow() {
        for (document, expected) in [
            (
                "release = \"https://github.com/a/b\"\n",
                "repo `https://github.com/a/b`",
            ),
            (
                "release = { repo = \"a/b\", tag = \" \" }\n",
                "tag is empty",
            ),
            (
                "release = { repo = \"a/b\", asset = \"bin/tool\" }\n",
                "asset `bin/tool`",
            ),
            (
                "release = { repo = \"a/b\", checksums = \"\" }\n",
                "checksums is",
            ),
            (
                "release = { repo = \"a/b\", libc = \"glibc\" }\n",
                "libc `glibc` is not `auto`, `gnu`, or `musl`",
            ),
            (
                "release = { repo = \"a/b\", glibc-min = \"2.x\" }\n",
                "is not a glibc version",
            ),
            (
                "release = { repo = \"a/b\", asset = \"t-*\", libc = \"musl\" }\n",
                "release has `libc` and `asset`",
            ),
            (
                "release = { repo = \"a/b\", asset = \"t-*\", glibc-min = \"2.31\" }\n",
                "release has `glibc-min` and `asset`",
            ),
            (
                "release = { repo = \"a/b\", packslip = { signer = \"ps1_x\" } }\n",
                "`verify = \"packslip\"`",
            ),
            (
                "release = { repo = \"a/b\", forge = \"other\" }\n",
                "`[forges.other]`",
            ),
        ] {
            let message = refused(document);
            assert!(message.contains("remote `tool`"), "{message}");
            assert!(message.contains(expected), "{expected}: {message}");
        }
        assert!(
            release("release = { repo = \"a/b\", forge = \"github\" }\n")
                .validate(&BTreeMap::new(), &DeclarationName::Remote(id("tool")))
                .is_ok(),
            "the built-in forge needs no declaration"
        );
    }

    #[test]
    fn a_release_table_is_closed() {
        let error = toml::from_str::<Holder>("release = { repo = \"a/b\", token = \"x\" }\n")
            .expect_err("a token is not a field");
        assert!(
            error.to_string().contains("unknown field `token`"),
            "{error}"
        );
    }

    #[test]
    fn a_forge_sends_credentials_only_over_https_and_never_holds_them() {
        let checked = |name: &str, document: &str| forge(document).validate(&id(name));
        for (origin, api) in [
            ("https://ghe.example.com", "https://GHE.example.com/api/v3"),
            ("https://github.com", "https://api.github.com"),
            (
                "https://ghe.example.com",
                "https://ghe.example.com:443/api/v3",
            ),
            (
                "https://ghe.example.com:443",
                "https://ghe.example.com/api/v3",
            ),
            ("https://github.com:443", "https://API.github.com"),
            (
                "https://ghe.example.com:8443",
                "https://ghe.example.com:8443/api/v3",
            ),
            ("https://[::1]:8443", "https://[::1]:8443/api"),
        ] {
            assert!(
                checked(
                    "corp",
                    &format!("origin = \"{origin}\"\napi = \"{api}\"\ncredentials = \"git\"\n")
                )
                .is_ok(),
                "{origin} -> {api}"
            );
        }
        for (name, document, expected) in [
            (
                "github",
                "origin = \"https://github.com\"\napi = \"https://api.github.com\"\n",
                "`github` is built in",
            ),
            (
                "corp",
                "origin = \"http://ghe.example.com\"\napi = \"https://ghe.example.com/api/v3\"\n\
                 credentials = \"git\"\n",
                "forge `corp`: origin is not https://",
            ),
            (
                "corp",
                "origin = \"https://me:secret@ghe.example.com\"\napi = \"https://ghe.example.com\"\n",
                "contains credentials",
            ),
            (
                "corp",
                "origin = \"https://ghe.example.com\"\napi = \"https://api.e.example\"\n\
                 credentials = \"git\"\n",
                "forge `corp`: api is not on the origin's host",
            ),
            (
                "corp",
                "origin = \"https://ghe.example.com\"\napi = \"https://ghe.example.com:8443/api\"\n\
                 credentials = \"git\"\n",
                "api is not on the origin's host",
            ),
            (
                "corp",
                "origin = \"https://e.example\"\napi = \"https://api.github.com\"\n\
                 credentials = \"git\"\n",
                "api is not on the origin's host",
            ),
            (
                "corp",
                "origin = \"https://ghe.example.com\"\napi = \"https://ghe.example.com/api?x\"\n",
                "query or fragment",
            ),
        ] {
            let message = checked(name, document)
                .expect_err("expected the forge to be refused")
                .to_string();
            assert!(message.contains(expected), "{expected}: {message}");
            assert!(!message.contains("secret"), "{message}");
        }
    }
}
