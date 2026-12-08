use std::sync::{Arc, Mutex};

use super::*;
use crate::source::digest::{Algorithm, Digest};
use crate::source::release::checksums::LIMIT;
use crate::source::release::resolve::resolve;
use crate::source::release::resolve::tests::{Api, Reply, linux, not_found, ok};
use crate::source::release::select::Consumes;
use crate::source::release::{
    AssetIdentity, AssetSelector, Evidence, ReleaseSelector, SignedArtifact,
};

const NAME: &str = "tool-linux-amd64.tar.gz";
const PAYLOAD: &str = "the payload's bytes\n";
const SHA: &str = "565cbb161e7ac2828a603ccc5d9db6376f7bb688be3e1b3e18cfe3957d76f6cc";
const OTHER: &str = "bb00000000000000000000000000000000000000000000000000000000000000";

/// What the fixture release holds, which a test may change between requests.
struct Release {
    /// The payload's `digest`, if the forge gives one.
    digest: Option<String>,
    /// The size the listing gives the payload.
    size: usize,
    /// The checksum files uploaded, by ID, under `SHA256SUMS`; the listing names the last.
    checksums: Vec<(u64, String)>,
    /// The size the listing gives the checksum file, when not its length.
    checksums_size: Option<u64>,
}

impl Default for Release {
    fn default() -> Self {
        Self {
            digest: Some(format!("sha256:{SHA}")),
            size: PAYLOAD.len(),
            checksums: vec![(201, format!("{OTHER}  other\n{SHA}  {NAME}\n"))],
            checksums_size: None,
        }
    }
}

struct Fixture {
    api: Api,
    release: Arc<Mutex<Release>>,
}

impl Fixture {
    fn new(release: Release) -> Self {
        let release = Arc::new(Mutex::new(release));
        let api = {
            let release = Arc::clone(&release);
            Api::start("/api/v3", move |_, target| {
                answer(&release.lock().expect("the release"), target)
            })
        };
        Self { api, release }
    }

    fn client(&self) -> Client {
        self.api.client()
    }

    /// The release `policy` follows, resolved now.
    fn resolve(&self, policy: &Policy) -> (ReleaseSource, ResolvedRelease) {
        let source = ReleaseSource {
            forge: self.api.forge.clone(),
            repository: "owner/tool".to_owned(),
            release: ReleaseSelector::Tag("v1.0".to_owned()),
            asset: AssetSelector::Pattern(NAME.to_owned()),
            policy: policy.clone(),
        };
        let resolved = resolve(&self.client(), &source, &linux(), Consumes::Archive)
            .expect("the release resolves");
        (source, resolved)
    }

    /// Resolve the release `policy` follows, then verify its payload, with `signed` under a
    /// Packslip policy, returning what was staged.
    fn verify(
        &self,
        policy: &Policy,
        signed: Option<&SignedRelease>,
    ) -> Result<(Verified, Vec<u8>), Error> {
        let (source, resolved) = self.resolve(policy);
        self.verify_resolved(&source, &resolved, signed)
    }

    fn verify_resolved(
        &self,
        source: &ReleaseSource,
        resolved: &ResolvedRelease,
        signed: Option<&SignedRelease>,
    ) -> Result<(Verified, Vec<u8>), Error> {
        let client = self.client();
        let expected = expected(&client, source, resolved, signed)?;
        let mut staged = Vec::new();
        let verified = transfer(&client, expected, &mut staged, Path::new("staged"))?;
        Ok((verified, staged))
    }

    /// Whether the asset with `id` was asked for.
    fn fetched(&self, id: u64) -> bool {
        let path = format!("/api/v3/repos/owner/tool/releases/assets/{id}");
        self.api.asked().contains(&path)
    }
}

/// What the fixture forge answers `target` with for `release`.
fn answer(release: &Release, target: &str) -> Reply {
    match target {
        "/api/v3/repos/owner/tool" => ok("{\"id\":42,\"full_name\":\"owner/tool\"}"),
        "/api/v3/repos/owner/tool/releases/tags/v1.0" => ok("{\"id\":7,\"tag_name\":\"v1.0\"}"),
        "/api/v3/repos/owner/tool/releases/7/assets?per_page=100" => {
            let digest = release
                .digest
                .as_ref()
                .map(|digest| format!(",\"digest\":\"{digest}\""))
                .unwrap_or_default();
            let mut assets = vec![listed(101, NAME, release.size as u64, &digest)];
            if let Some((id, text)) = release.checksums.last() {
                let size = release.checksums_size.unwrap_or(text.len() as u64);
                assets.push(listed(*id, "SHA256SUMS", size, ""));
            }
            ok(format!("[{}]", assets.join(",")))
        }
        "/api/v3/repos/owner/tool/releases/assets/101" => ok(PAYLOAD),
        _ => {
            let uploaded = release
                .checksums
                .iter()
                .find(|(id, _)| target == format!("/api/v3/repos/owner/tool/releases/assets/{id}"));
            uploaded.map_or_else(not_found, |(_, text)| ok(text.clone()))
        }
    }
}

fn listed(id: u64, name: &str, size: u64, extra: &str) -> String {
    format!(
        "{{\"id\":{id},\"name\":\"{name}\",\"size\":{size},\"browser_download_url\":\
         \"https://dl.example.com/{name}\"{extra}}}"
    )
}

fn digest(checksums: bool, pin: Option<&str>) -> Policy {
    Policy::Digest {
        checksums: checksums.then(|| "SHA256SUMS".to_owned()),
        pin: pin.map(str::to_owned),
    }
}

fn packslip(checksums: bool) -> Policy {
    Policy::Packslip {
        signer: None,
        bundle: "packslip.sigstore.json".to_owned(),
        project: "example.com/owner/tool".to_owned(),
        checksums: checksums.then(|| "SHA256SUMS".to_owned()),
        pin: None,
    }
}

/// A verified bundle of the fixture's release, signing the payload as `sha256`.
fn signed(fixture: &Fixture, sha256: &str) -> SignedRelease {
    let (_, resolved) = fixture.resolve(&digest(false, None));
    SignedRelease {
        bundle: AssetIdentity {
            release: resolved.payload.asset.release.clone(),
            id: 300,
            name: "packslip.sigstore.json".to_owned(),
        },
        signer: "ps1_example".to_owned(),
        artifacts: vec![SignedArtifact {
            name: NAME.to_owned(),
            size: PAYLOAD.len() as u64,
            sha256: sha256.to_owned(),
        }],
    }
}

fn sha(hex: &str) -> Digest {
    Digest::parse(Algorithm::Sha256, hex).expect("a SHA-256")
}

#[test]
fn a_valid_download_is_verified_against_every_claim() {
    let fixture = Fixture::new(Release::default());
    let (verified, staged) = fixture
        .verify(&digest(true, Some(SHA)), None)
        .expect("every claim agrees");

    assert_eq!(staged, PAYLOAD.as_bytes());
    assert_eq!(verified.digests, [sha(SHA)]);
    assert_eq!(verified.size, PAYLOAD.len() as u64);
    assert_eq!(verified.asset.id, 101);
    let [
        Evidence::ForgeDigest,
        Evidence::ManifestPin,
        Evidence::ChecksumFile { asset, line, entry },
    ] = &verified.evidence[..]
    else {
        panic!(
            "the forge, the pin, and the checksum file: {:?}",
            verified.evidence
        );
    };
    assert_eq!(
        (asset.id, asset.name.as_str(), *line),
        (201, "SHA256SUMS", 2)
    );
    assert_eq!(entry, &format!("{SHA}  {NAME}"));
}

#[test]
fn a_missing_or_unsupported_forge_digest_gives_way_to_other_evidence() {
    let fixture = Fixture::new(Release {
        digest: None,
        ..Release::default()
    });
    let (verified, _) = fixture
        .verify(&digest(true, None), None)
        .expect("the checksum file vouches for it");
    assert!(matches!(
        verified.evidence[..],
        [Evidence::ChecksumFile { .. }]
    ));

    fixture.release.lock().expect("the release").digest = Some(format!("sha512:{OTHER}{OTHER}"));
    let (verified, _) = fixture
        .verify(&digest(false, Some(SHA)), None)
        .expect("the pin vouches for it");
    assert_eq!(verified.evidence, [Evidence::ManifestPin]);
}

#[test]
fn without_usable_evidence_nothing_is_fetched() {
    let fixture = Fixture::new(Release {
        digest: Some("sha512:abc".to_owned()),
        checksums: Vec::new(),
        ..Release::default()
    });
    let message = fixture
        .verify(&digest(false, None), None)
        .unwrap_err()
        .to_string();
    assert_eq!(
        message,
        "asset `tool-linux-amd64.tar.gz` of release `v1.0`: nothing vouches for its bytes: the \
         forge's digest `sha512:abc` is not under an algorithm batfiles checks (sha256), and no \
         checksum file or sha256 is configured"
    );
    assert!(!fixture.fetched(101), "{:?}", fixture.api.asked());
}

#[test]
fn a_malformed_supported_forge_digest_fails_despite_a_valid_checksum_or_pin() {
    let fixture = Fixture::new(Release {
        digest: Some("sha256:abc".to_owned()),
        ..Release::default()
    });
    for policy in [digest(true, None), digest(false, Some(SHA))] {
        let message = fixture.verify(&policy, None).unwrap_err().to_string();
        assert_eq!(
            message,
            "asset `tool-linux-amd64.tar.gz` of release `v1.0`: the forge's digest is \
             malformed: `abc` is not a SHA-256 digest"
        );
    }
    assert!(!fixture.fetched(101), "{:?}", fixture.api.asked());
}

#[test]
fn a_digest_or_size_that_disagrees_fails() {
    let fixture = Fixture::new(Release {
        checksums: vec![(201, format!("{OTHER}  {NAME}\n"))],
        ..Release::default()
    });
    let message = fixture
        .verify(&digest(true, None), None)
        .unwrap_err()
        .to_string();
    assert_eq!(
        message,
        format!(
            "asset `tool-linux-amd64.tar.gz` of release `v1.0`: its SHA-256 is {SHA}, not the \
             {OTHER} that line 1 of checksum file `SHA256SUMS` gives"
        )
    );
    let message = fixture
        .verify(&digest(false, Some(OTHER)), None)
        .unwrap_err()
        .to_string();
    assert!(
        message.ends_with("that the remote's sha256 gives"),
        "{message}"
    );

    let fixture = Fixture::new(Release {
        size: PAYLOAD.len() + 1,
        ..Release::default()
    });
    let message = fixture
        .verify(&digest(false, None), None)
        .unwrap_err()
        .to_string();
    assert_eq!(
        message,
        "asset `tool-linux-amd64.tar.gz` of release `v1.0`: it is 20 bytes, not the 21 expected"
    );
}

#[test]
fn a_checksum_file_without_one_entry_for_the_asset_fails() {
    for (text, expected) in [
        (
            format!("{SHA}  other\n"),
            "it has no entry for `tool-linux-amd64.tar.gz`",
        ),
        (
            format!("{SHA}  {NAME}\n{SHA} *{NAME}\n"),
            "it has more than one entry for `tool-linux-amd64.tar.gz`, on lines 1, 2",
        ),
        (
            format!("{SHA} {NAME}\n"),
            "line 1 names `tool-linux-amd64.tar.gz` but is not a record",
        ),
    ] {
        let fixture = Fixture::new(Release {
            checksums: vec![(201, text)],
            ..Release::default()
        });
        let message = fixture
            .verify(&digest(true, None), None)
            .unwrap_err()
            .to_string();
        assert!(
            message.starts_with(&format!(
                "checksum file `SHA256SUMS` of release `v1.0`: {expected}"
            )),
            "{message}"
        );
        assert!(!fixture.fetched(101), "{:?}", fixture.api.asked());
    }
}

#[test]
fn a_checksum_file_over_the_limit_fails_as_described_or_as_it_arrives() {
    let large = format!("{SHA}  {NAME}\n{}", "#".repeat(LIMIT as usize));
    let expected = format!(
        "checksum file `SHA256SUMS` of release `v1.0`: it is larger than the {LIMIT} bytes a \
         checksum file may be"
    );

    let described = Fixture::new(Release {
        checksums: vec![(201, large.clone())],
        ..Release::default()
    });
    let message = described
        .verify(&digest(true, None), None)
        .unwrap_err()
        .to_string();
    assert_eq!(message, expected);
    assert!(!described.fetched(201), "never asked for");

    let understated = Fixture::new(Release {
        checksums: vec![(201, large)],
        checksums_size: Some(88),
        ..Release::default()
    });
    let message = understated
        .verify(&digest(true, None), None)
        .unwrap_err()
        .to_string();
    assert_eq!(message, expected);
    assert!(understated.fetched(201));
    assert!(!understated.fetched(101));
}

#[test]
fn a_configured_checksum_file_is_enforced_under_both_policies() {
    let fixture = Fixture::new(Release::default());
    let bundle = signed(&fixture, SHA);
    let (verified, _) = fixture
        .verify(&packslip(true), Some(&bundle))
        .expect("the signature and the checksum file agree");
    assert!(matches!(
        verified.evidence[..],
        [
            Evidence::Packslip { .. },
            Evidence::ForgeDigest,
            Evidence::ChecksumFile { .. }
        ]
    ));
    assert_eq!(verified.signer.as_deref(), Some("ps1_example"));

    fixture.release.lock().expect("the release").checksums =
        vec![(201, format!("{OTHER}  {NAME}\n"))];
    for (policy, signed) in [(digest(true, None), None), (packslip(true), Some(&bundle))] {
        let message = fixture.verify(&policy, signed).unwrap_err().to_string();
        assert!(
            message.ends_with("that line 1 of checksum file `SHA256SUMS` gives"),
            "{message}"
        );
    }
    let (verified, _) = fixture
        .verify(&packslip(false), Some(&bundle))
        .expect("no checksum file is configured");
    assert!(matches!(
        verified.evidence[..],
        [Evidence::Packslip { .. }, Evidence::ForgeDigest]
    ));

    let message = fixture
        .verify(&packslip(false), Some(&signed(&fixture, OTHER)))
        .unwrap_err()
        .to_string();
    assert!(
        message.ends_with("that signed bundle `packslip.sigstore.json` gives"),
        "{message}"
    );
}

#[test]
fn a_packslip_source_without_a_verified_bundle_fails_whatever_else_vouches() {
    let fixture = Fixture::new(Release::default());
    let message = fixture
        .verify(&packslip(true), None)
        .unwrap_err()
        .to_string();
    assert_eq!(
        message,
        "asset `tool-linux-amd64.tar.gz` of release `v1.0`: `verify = \"packslip\"` requires it \
         to be checked against signed bundle `packslip.sigstore.json`, which was not verified"
    );
    assert!(!fixture.fetched(201), "{:?}", fixture.api.asked());
    assert!(!fixture.fetched(101), "{:?}", fixture.api.asked());
}

#[test]
fn an_expectation_transfers_the_asset_it_was_gathered_for() {
    let fixture = Fixture::new(Release::default());
    let (source, resolved) = fixture.resolve(&digest(false, None));
    let client = fixture.client();
    let expected = expected(&client, &source, &resolved, None).expect("the forge vouches");
    assert_eq!(expected.locator.api_url, resolved.payload.locator.api_url);
    let verified = transfer(&client, expected, &mut Vec::new(), Path::new("staged"))
        .expect("the forge's digest matches");
    assert_eq!(verified.asset, resolved.payload.asset);
    assert!(fixture.fetched(101));
}

#[test]
fn a_replaced_checksum_file_is_read_by_the_locator_resolved_with_the_payload() {
    let fixture = Fixture::new(Release::default());
    let policy = digest(true, None);
    let (source, resolved) = fixture.resolve(&policy);
    let listed = fixture.api.asked().len();

    // Uploaded again under its name, with an entry the payload does not match: the earlier
    // upload, still served, is what was resolved, and what is read.
    fixture
        .release
        .lock()
        .expect("the release")
        .checksums
        .push((301, format!("{OTHER}  {NAME}\n")));
    let (verified, _) = fixture
        .verify_resolved(&source, &resolved, None)
        .expect("the resolved upload vouches for it");
    assert!(matches!(
        &verified.evidence[..],
        [Evidence::ForgeDigest, Evidence::ChecksumFile { asset, .. }] if asset.id == 201
    ));
    assert!(!fixture.fetched(301));

    // Once the earlier upload is gone, verification fails rather than look it up by name.
    fixture
        .release
        .lock()
        .expect("the release")
        .checksums
        .remove(0);
    let message = fixture
        .verify_resolved(&source, &resolved, None)
        .unwrap_err()
        .to_string();
    assert!(
        message.contains("/repos/owner/tool/releases/assets/201: the server answered 404"),
        "{message}"
    );
    assert!(!fixture.fetched(301));
    let after: Vec<String> = fixture.api.asked()[listed..].to_vec();
    assert!(
        after
            .iter()
            .all(|target| target.contains("/releases/assets/")),
        "nothing is resolved again: {after:?}"
    );
}
