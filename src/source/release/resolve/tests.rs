use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use super::*;
use crate::manifest::item::ItemId;
use crate::manifest::release::Credentials;
use crate::source::digest::{Algorithm, Digest};
use crate::source::release::{Forge, ForgeDigest, Libc, Policy};

/// What the fixture API answers a request with: a status, headers, and a JSON body.
pub(in crate::source::release) type Reply = (u16, Vec<(&'static str, String)>, String);

/// A loopback API under `prefix`, answering each request target with what `answer` gives for
/// the API base and the target, and recording the targets it was asked for.
pub(in crate::source::release) struct Api {
    pub forge: Forge,
    pub asked: Arc<Mutex<Vec<String>>>,
}

impl Api {
    pub fn start(prefix: &str, answer: impl Fn(&str, &str) -> Reply + Send + 'static) -> Self {
        let server = tiny_http::Server::http("127.0.0.1:0").expect("a local HTTP server");
        let origin = format!("http://{}", server.server_addr());
        let api = format!("{origin}{prefix}");
        let asked = Arc::new(Mutex::new(Vec::new()));
        {
            let asked = Arc::clone(&asked);
            let base = api.clone();
            std::thread::spawn(move || {
                for request in server.incoming_requests() {
                    asked
                        .lock()
                        .expect("the requests")
                        .push(request.url().to_owned());
                    let (status, headers, body) = answer(&base, request.url());
                    let mut response =
                        tiny_http::Response::from_string(body).with_status_code(status);
                    for (name, value) in headers {
                        response.add_header(
                            tiny_http::Header::from_bytes(name, value).expect("a valid header"),
                        );
                    }
                    let _ = request.respond(response);
                }
            });
        }
        Self {
            forge: Forge {
                name: ItemId::try_from("corp".to_owned()).expect("an ID"),
                origin,
                api,
                credentials: Credentials::None,
            },
            asked,
        }
    }

    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().expect("the requests").clone()
    }

    pub fn client(&self) -> Client {
        Client::new(&self.forge, "owner/tool")
    }
}

pub(in crate::source::release) fn ok(body: impl Into<String>) -> Reply {
    (200, Vec::new(), body.into())
}

pub(in crate::source::release) fn not_found() -> Reply {
    (404, Vec::new(), "{\"message\":\"Not Found\"}".to_owned())
}

/// An asset's JSON, with `extra` fields after its required ones.
pub(in crate::source::release) fn asset(id: u64, name: &str, extra: &str) -> String {
    format!(
        "{{\"id\":{id},\"name\":\"{name}\",\"size\":{},\"browser_download_url\":\
         \"https://dl.example.com/{name}\"{extra}}}",
        name.len()
    )
}

pub(in crate::source::release) const DIGEST: &str =
    "aa00000000000000000000000000000000000000000000000000000000000000";

/// A source following `owner/tool` on `forge`.
pub(in crate::source::release) fn source(
    forge: &Forge,
    release: ReleaseSelector,
    asset: AssetSelector,
) -> ReleaseSource {
    ReleaseSource {
        forge: forge.clone(),
        repository: "owner/tool".to_owned(),
        release,
        asset,
        policy: Policy::Digest {
            checksums: Some("SHA256SUMS".to_owned()),
            pin: None,
        },
    }
}

pub(in crate::source::release) fn linux() -> Host {
    Host::from_facts(&BTreeMap::from([
        ("os".to_owned(), "linux".to_owned()),
        ("arch".to_owned(), "x86_64".to_owned()),
        ("libc".to_owned(), "gnu".to_owned()),
        ("glibc".to_owned(), "2.39".to_owned()),
    ]))
}

pub(in crate::source::release) fn for_host() -> AssetSelector {
    AssetSelector::Host {
        libc: Libc::Auto,
        glibc_min: None,
    }
}

/// An Enterprise API, under `/api/v3`, whose release `v1.0` lists its assets on two pages.
fn enterprise() -> Api {
    Api::start("/api/v3", |base, target| match target {
        "/api/v3/repos/owner/tool" => ok("{\"id\":42,\"full_name\":\"owner/tool\"}"),
        "/api/v3/repos/owner/tool/releases/tags/v1.0" => {
            ok("{\"id\":7,\"tag_name\":\"v1.0\",\"immutable\":true,\"draft\":false}")
        }
        "/api/v3/repos/owner/tool/releases/7/assets?per_page=100" => (
            200,
            vec![(
                "Link",
                format!(
                    "<{base}/repos/owner/tool/releases/7/assets?per_page=100&page=2>; rel=\"next\""
                ),
            )],
            format!(
                "[{},{}]",
                asset(
                    101,
                    "tool-linux-amd64.tar.gz",
                    &format!(
                        ",\"digest\":\"sha256:{}\",\"state\":\"uploaded\"",
                        DIGEST.to_uppercase()
                    )
                ),
                asset(102, "tool-darwin-arm64.tar.gz", "")
            ),
        ),
        "/api/v3/repos/owner/tool/releases/7/assets?per_page=100&page=2" => ok(format!(
            "[{},{},{}]",
            asset(103, "SHA256SUMS", ",\"digest\":\"sha1:abc\""),
            asset(104, "tool-linux-amd64.zip", ",\"state\":\"open\""),
            asset(
                105,
                "tool-windows-amd64.zip",
                ",\"digest\":\"sha256:not-hexadecimal\""
            )
        )),
        _ => not_found(),
    })
}

#[test]
fn an_enterprise_release_resolves_across_pages_under_its_path_prefix() {
    let api = enterprise();
    let source = source(
        &api.forge,
        ReleaseSelector::Tag("v1.0".to_owned()),
        for_host(),
    );

    let resolved =
        resolve(&api.client(), &source, &linux(), Consumes::Archive).expect("the release resolves");

    let payload = &resolved.payload;
    assert_eq!(payload.asset.name, "tool-linux-amd64.tar.gz");
    assert_eq!(
        (
            payload.asset.id,
            payload.asset.release.id,
            payload.asset.release.repository.id
        ),
        (101, 7, 42)
    );
    assert_eq!(payload.asset.release.tag, "v1.0");
    assert_eq!(payload.size, 23);
    assert_eq!(
        payload.forge_digest,
        Some(ForgeDigest::Supported(
            Digest::parse(Algorithm::Sha256, DIGEST).expect("a SHA-256")
        )),
        "lowercased"
    );
    assert!(payload.immutable);
    assert_eq!(
        payload.locator.api_url,
        format!("{}/repos/owner/tool/releases/assets/101", api.forge.api)
    );
    assert_eq!(
        payload.locator.browser_url,
        "https://dl.example.com/tool-linux-amd64.tar.gz"
    );

    let checksums = resolved.checksums.expect("the checksum file");
    assert_eq!(
        (checksums.asset.id, checksums.asset.name.as_str()),
        (103, "SHA256SUMS")
    );
    assert_eq!(
        checksums.forge_digest,
        Some(ForgeDigest::Unsupported("sha1:abc".to_owned())),
        "a digest under another algorithm is kept as the forge gave it"
    );
    assert_eq!(api.asked().len(), 4, "{:?}", api.asked());
}

#[test]
fn a_malformed_digest_under_a_supported_algorithm_is_told_apart_from_none() {
    let api = enterprise();
    let source = source(
        &api.forge,
        ReleaseSelector::Tag("v1.0".to_owned()),
        AssetSelector::Pattern("tool-windows-*".to_owned()),
    );
    let resolved =
        resolve(&api.client(), &source, &linux(), Consumes::Archive).expect("the release resolves");
    assert_eq!(
        resolved.payload.forge_digest,
        Some(ForgeDigest::Malformed {
            algorithm: Algorithm::Sha256,
            value: "not-hexadecimal".to_owned()
        })
    );
}

#[test]
fn absent_optional_fields_mean_no_digest_and_not_immutable() {
    let api = Api::start("", |_, target| match target {
        "/repos/owner/tool" => ok("{\"id\":42,\"full_name\":\"owner/tool\"}"),
        "/repos/owner/tool/releases/latest" => ok("{\"id\":7,\"tag_name\":\"v2\"}"),
        "/repos/owner/tool/releases/7/assets?per_page=100" => {
            ok(format!("[{}]", asset(9, "tool-linux-x86_64", "")))
        }
        _ => not_found(),
    });
    let mut source = source(&api.forge, ReleaseSelector::Latest, for_host());
    source.policy = Policy::Digest {
        checksums: None,
        pin: None,
    };

    let resolved =
        resolve(&api.client(), &source, &linux(), Consumes::File).expect("the release resolves");

    assert_eq!(resolved.payload.asset.name, "tool-linux-x86_64");
    assert_eq!(resolved.payload.forge_digest, None);
    assert!(!resolved.payload.immutable);
    assert!(resolved.checksums.is_none());
}

#[test]
fn a_pattern_must_match_exactly_one_asset_and_a_failure_lists_them() {
    let api = enterprise();
    let release = ReleaseSelector::Tag("v1.0".to_owned());
    let named = |pattern: &str| {
        let source = source(
            &api.forge,
            release.clone(),
            AssetSelector::Pattern(pattern.to_owned()),
        );
        resolve(&api.client(), &source, &linux(), Consumes::Archive)
    };

    let resolved = named("tool-*-arm64.*").expect("one match");
    assert_eq!(resolved.payload.asset.id, 102);

    // The incomplete upload on page two is not an asset yet.
    assert_eq!(
        named("tool-*.zip").expect("one match").payload.asset.id,
        105
    );

    let message = named("tool-*-amd64.*")
        .expect_err("two matches")
        .to_string();
    assert_eq!(
        message,
        "asset `tool-*-amd64.*` matches more than one asset of release `v1.0`: \
         `tool-linux-amd64.tar.gz`, `tool-windows-amd64.zip`; make it match one"
    );
    let message = named("*.deb").expect_err("no match").to_string();
    assert_eq!(
        message,
        "asset `*.deb` matches no asset of release `v1.0`; its assets are \
         `tool-linux-amd64.tar.gz`, `tool-darwin-arm64.tar.gz`, `SHA256SUMS`, \
         `tool-windows-amd64.zip`"
    );

    let mut checked = source(&api.forge, release.clone(), for_host());
    checked.policy = Policy::Digest {
        checksums: Some("*.sha256".to_owned()),
        pin: None,
    };
    let message = resolve(&api.client(), &checked, &linux(), Consumes::Archive)
        .expect_err("no checksum file")
        .to_string();
    assert!(
        message.starts_with("checksums `*.sha256` matches no asset of release `v1.0`"),
        "{message}"
    );
}

#[test]
fn a_host_selection_failure_names_the_release_and_the_way_out() {
    let api = enterprise();
    let source = source(
        &api.forge,
        ReleaseSelector::Tag("v1.0".to_owned()),
        for_host(),
    );
    let freebsd = Host::from_facts(&BTreeMap::from([
        ("os".to_owned(), "freebsd".to_owned()),
        ("arch".to_owned(), "x86_64".to_owned()),
    ]));
    let message = resolve(&api.client(), &source, &freebsd, Consumes::Archive)
        .expect_err("no FreeBSD build")
        .to_string();
    assert!(
        message.starts_with("release `v1.0`: no asset fits freebsd x86_64 as an archive"),
        "{message}"
    );
    assert!(
        message.ends_with("; name the asset with `asset`"),
        "{message}"
    );
}

#[test]
fn a_missing_tag_or_latest_release_is_said_plainly() {
    let api = Api::start("/api/v3", |_, target| match target {
        "/api/v3/repos/owner/tool" => ok("{\"id\":42,\"full_name\":\"owner/tool\"}"),
        _ => not_found(),
    });
    for (release, expected) in [
        (
            ReleaseSelector::Tag("v9/rc+1".to_owned()),
            "`owner/tool` has no release tagged `v9/rc+1`",
        ),
        (
            ReleaseSelector::Latest,
            "`owner/tool` has no latest release: none is published that is neither a draft nor \
             a prerelease",
        ),
    ] {
        let source = source(&api.forge, release, for_host());
        let message = resolve(&api.client(), &source, &linux(), Consumes::Archive)
            .expect_err("no such release")
            .to_string();
        assert_eq!(message, expected);
    }
    assert!(
        api.asked()
            .contains(&"/api/v3/repos/owner/tool/releases/tags/v9%2Frc%2B1".to_owned()),
        "a tag is one path segment: {:?}",
        api.asked()
    );

    let missing = Api::start("/api/v3", |_, _| not_found());
    let source = source(&missing.forge, ReleaseSelector::Latest, for_host());
    let message = resolve(&missing.client(), &source, &linux(), Consumes::Archive)
        .expect_err("no repository")
        .to_string();
    assert!(
        message.contains("/api/v3/repos/owner/tool: the server answered 404"),
        "{message}"
    );
}

#[test]
fn json_the_resolver_cannot_read_names_what_it_described() {
    let api = Api::start("", |_, target| match target {
        "/repos/owner/tool" => ok("{\"id\":\"forty-two\"}"),
        _ => not_found(),
    });
    let source = source(&api.forge, ReleaseSelector::Latest, for_host());
    let message = resolve(&api.client(), &source, &linux(), Consumes::Archive)
        .expect_err("an ID is a number")
        .to_string();
    assert!(
        message.starts_with(
            "the forge described the repository at /repos/owner/tool in JSON batfiles cannot read"
        ),
        "{message}"
    );
}

#[test]
fn an_asset_uploaded_again_under_its_name_resolves_to_a_new_identity_and_locator() {
    let uploads = Arc::new(Mutex::new(vec![(101_u64, 201_u64), (301, 401)]));
    let api = {
        let uploads = Arc::clone(&uploads);
        Api::start("/api/v3", move |_, target| match target {
            "/api/v3/repos/owner/tool" => ok("{\"id\":42,\"full_name\":\"owner/tool\"}"),
            "/api/v3/repos/owner/tool/releases/tags/v1.0" => ok("{\"id\":7,\"tag_name\":\"v1.0\"}"),
            "/api/v3/repos/owner/tool/releases/7/assets?per_page=100" => {
                let mut uploads = uploads.lock().expect("the uploads");
                let (payload, checksums) = uploads[0];
                if uploads.len() > 1 {
                    uploads.remove(0);
                }
                ok(format!(
                    "[{},{}]",
                    asset(payload, "tool-linux-amd64.tar.gz", ""),
                    asset(checksums, "SHA256SUMS", "")
                ))
            }
            _ => not_found(),
        })
    };
    let source = source(
        &api.forge,
        ReleaseSelector::Tag("v1.0".to_owned()),
        for_host(),
    );
    let resolve = || {
        resolve(&api.client(), &source, &linux(), Consumes::Archive).expect("the release resolves")
    };

    let before = resolve();
    let after = resolve();

    assert_eq!(before.payload.asset.name, after.payload.asset.name);
    assert_eq!(before.payload.asset.release, after.payload.asset.release);
    assert_ne!(
        before.payload.asset, after.payload.asset,
        "a new upload is a new asset"
    );
    assert_ne!(
        before.payload.locator.api_url,
        after.payload.locator.api_url
    );
    let checksums = |resolved: &ResolvedRelease| {
        resolved
            .checksums
            .as_ref()
            .map(|checksums| (checksums.asset.id, checksums.locator.api_url.clone()))
    };
    assert_eq!(
        checksums(&after),
        Some((
            401,
            format!("{}/repos/owner/tool/releases/assets/401", api.forge.api)
        )),
        "the checksum file is resolved with its payload, from the same listing"
    );
    assert_ne!(checksums(&before), checksums(&after));
}
