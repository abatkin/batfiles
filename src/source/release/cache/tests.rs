use std::sync::{Arc, Mutex};

use super::*;
use crate::source::release::resolve::tests::{
    Api, DIGEST, Reply, asset, for_host, linux, not_found, ok, source,
};
use crate::source::release::{Forge, ForgeDigest, Version};

fn tool() -> ItemId {
    ItemId::try_from("tool".to_owned()).expect("an ID")
}

const NOW: &str = "2026-12-07T12:00:00Z";

fn at(text: &str) -> Timestamp {
    text.parse().expect("a timestamp")
}

fn reporter() -> Reporter {
    Reporter::new(false)
}

/// A client nothing may build: the lookup must not ask the forge.
fn no_client() -> Client {
    panic!("the forge was asked")
}

/// An API whose release `v1.0` lists `payload` and `SHA256SUMS` under the IDs `uploads` holds,
/// or answers every request with what `refusal` holds, when it holds something.
fn api(uploads: Arc<Mutex<(u64, u64)>>, refusal: Arc<Mutex<Option<Reply>>>) -> Api {
    Api::start("/api/v3", move |_, target| {
        if let Some(refused) = refusal.lock().expect("the refusal").clone() {
            return refused;
        }
        match target {
            "/api/v3/repos/owner/tool" => ok("{\"id\":42,\"full_name\":\"owner/tool\"}"),
            "/api/v3/repos/owner/tool/releases/tags/v1.0" => {
                ok("{\"id\":7,\"tag_name\":\"v1.0\",\"immutable\":true}")
            }
            "/api/v3/repos/owner/tool/releases/7/assets?per_page=100" => {
                let (payload, checksums) = *uploads.lock().expect("the uploads");
                ok(format!(
                    "[{},{}]",
                    asset(
                        payload,
                        "tool-linux-amd64.tar.gz",
                        &format!(",\"digest\":\"sha256:{DIGEST}\"")
                    ),
                    asset(checksums, "SHA256SUMS", "")
                ))
            }
            _ => not_found(),
        }
    })
}

struct Fixture {
    api: Api,
    uploads: Arc<Mutex<(u64, u64)>>,
    refusal: Arc<Mutex<Option<Reply>>>,
    source: ReleaseSource,
    host: Host,
}

impl Fixture {
    fn new() -> Self {
        let uploads = Arc::new(Mutex::new((101, 201)));
        let refusal = Arc::new(Mutex::new(None));
        let api = api(Arc::clone(&uploads), Arc::clone(&refusal));
        let source = source(
            &api.forge,
            ReleaseSelector::Tag("v1.0".to_owned()),
            for_host(),
        );
        Self {
            api,
            uploads,
            refusal,
            source,
            host: linux(),
        }
    }

    fn lookup<'a>(&'a self, remote: &'a ItemId) -> Lookup<'a> {
        Lookup {
            remote,
            source: &self.source,
            host: &self.host,
            consumes: Consumes::Archive,
        }
    }

    fn client(&self) -> impl FnOnce() -> Client + '_ {
        || self.api.client()
    }

    /// Accept a new forge answer for this remote at the start of a test.
    fn prime(&self, cache: &mut ReleaseCache, remote: &ItemId) -> ResolvedRelease {
        let (resolved, pending) = cache
            .resolve(
                &self.lookup(remote),
                Refresh::IfStale,
                at(NOW),
                &reporter(),
                self.client(),
            )
            .expect("the release resolves");
        cache.accept(pending.expect("a new answer"));
        resolved
    }

    fn refuse(&self, reply: Reply) {
        *self.refusal.lock().expect("the refusal") = Some(reply);
    }
}

fn ids(resolved: &ResolvedRelease) -> (u64, Option<u64>) {
    (
        resolved.payload.asset.id,
        resolved
            .checksums
            .as_ref()
            .map(|checksums| checksums.asset.id),
    )
}

#[test]
fn a_fresh_entry_is_reused_without_asking_the_forge() {
    let fixture = Fixture::new();
    let remote = tool();
    let mut cache = ReleaseCache::default();
    let first = fixture.prime(&mut cache, &remote);
    assert_eq!(ids(&first), (101, Some(201)));
    let asked = fixture.api.asked().len();

    let (reused, pending) = cache
        .resolve(
            &fixture.lookup(&remote),
            Refresh::IfStale,
            at("2026-12-08T11:59:59Z"),
            &reporter(),
            no_client,
        )
        .expect("a fresh entry");
    assert!(pending.is_none());
    assert_eq!(ids(&reused), ids(&first));
    assert_eq!(
        reused
            .payload
            .forge_digest
            .as_ref()
            .map(ToString::to_string),
        Some(format!("sha256:{DIGEST}"))
    );
    assert!(reused.payload.immutable);
    assert_eq!(
        reused.payload.locator.api_url,
        first.payload.locator.api_url
    );
    assert_eq!(reused.payload.locator.label, first.payload.locator.label);
    assert_eq!(fixture.api.asked().len(), asked);
}

#[test]
fn abandoning_a_replacement_leaves_the_accepted_entry_and_timestamp_untouched() {
    let fixture = Fixture::new();
    let remote = tool();
    let mut cache = ReleaseCache::default();
    fixture.prime(&mut cache, &remote);
    cache.changed = false;
    *fixture.uploads.lock().expect("the uploads") = (102, 202);
    let lookup = fixture.lookup(&remote);
    let (candidate, pending) = cache
        .resolve(
            &lookup,
            Refresh::Always,
            at("2026-12-07T13:00:00Z"),
            &reporter(),
            fixture.client(),
        )
        .expect("a replacement");
    assert_eq!(ids(&candidate), (102, Some(202)));
    drop(pending.expect("the replacement is pending"));

    let (accepted, pending) = cache
        .resolve(
            &lookup,
            Refresh::IfStale,
            at("2026-12-07T14:00:00Z"),
            &reporter(),
            no_client,
        )
        .expect("the original entry");
    assert_eq!(ids(&accepted), (101, Some(201)));
    assert!(pending.is_none());
    assert_eq!(cache.entries["tool"][0].resolved_at, at(NOW));
    assert!(!cache.changed);
}

#[test]
fn a_stale_entry_refreshes_and_a_replacement_replaces_the_pair() {
    let fixture = Fixture::new();
    let remote = tool();
    let mut cache = ReleaseCache::default();
    fixture.prime(&mut cache, &remote);

    // The payload and its checksum file are deleted and uploaded again under their names.
    *fixture.uploads.lock().expect("the uploads") = (102, 202);
    let later = at("2026-12-08T12:00:00Z");
    let (refreshed, pending) = cache
        .resolve(
            &fixture.lookup(&remote),
            Refresh::IfStale,
            later,
            &reporter(),
            fixture.client(),
        )
        .expect("a stale entry refreshes");
    cache.accept(pending.expect("a new answer"));
    assert_eq!(ids(&refreshed), (102, Some(202)));

    let entries = &cache.entries["tool"];
    assert_eq!(entries.len(), 1, "one lookup, one entry");
    assert_eq!(entries[0].resolved_at, later);
    assert_eq!(
        (
            entries[0].payload.id,
            entries[0].checksums.as_ref().map(|c| c.id)
        ),
        (102, Some(202))
    );
}

#[test]
fn a_forced_refresh_asks_the_forge_and_never_falls_back() {
    let fixture = Fixture::new();
    let remote = tool();
    let mut cache = ReleaseCache::default();
    fixture.prime(&mut cache, &remote);
    *fixture.uploads.lock().expect("the uploads") = (102, 202);
    let (forced, pending) = cache
        .resolve(
            &fixture.lookup(&remote),
            Refresh::Always,
            at(NOW),
            &reporter(),
            fixture.client(),
        )
        .expect("a forced refresh");
    cache.accept(pending.expect("a new answer"));
    assert_eq!(ids(&forced), (102, Some(202)));

    fixture.refuse((
        403,
        vec![("x-ratelimit-remaining", "0".to_owned())],
        "{}".to_owned(),
    ));
    let before = cache.entries.clone();
    let error = cache
        .resolve(
            &fixture.lookup(&remote),
            Refresh::Always,
            at(NOW),
            &reporter(),
            fixture.client(),
        )
        .expect_err("a forced refresh reports its failure");
    assert!(
        error.to_string().contains("rate limit is exhausted"),
        "{error}"
    );
    assert_eq!(cache.entries, before, "the entry is kept for a later run");
}

#[test]
fn a_rate_limited_or_unreachable_forge_reuses_the_entry_and_keeps_its_timestamp() {
    let fixture = Fixture::new();
    let remote = tool();
    let mut cache = ReleaseCache::default();
    fixture.prime(&mut cache, &remote);
    cache.changed = false;
    let stale = at("2026-12-10T12:00:00Z");

    fixture.refuse((
        403,
        vec![
            ("x-ratelimit-remaining", "0".to_owned()),
            ("x-ratelimit-reset", "1798761600".to_owned()),
        ],
        "{}".to_owned(),
    ));
    let (reused, pending) = cache
        .resolve(
            &fixture.lookup(&remote),
            Refresh::IfStale,
            stale,
            &reporter(),
            fixture.client(),
        )
        .expect("a rate-limited forge falls back");
    assert!(pending.is_none());
    assert_eq!(ids(&reused), (101, Some(201)));
    assert_eq!(
        cache.entries["tool"][0].resolved_at,
        at(NOW),
        "kept for retry"
    );
    assert!(!cache.changed, "nothing new to write");

    // A forge that cannot be reached at all falls back the same way.
    let refusing = std::net::TcpListener::bind("127.0.0.1:0").expect("a local socket");
    let closed = format!("http://{}", refusing.local_addr().expect("its address"));
    drop(refusing);
    let offline = Forge {
        api: closed.clone(),
        origin: closed,
        ..fixture.source.forge.clone()
    };
    let offline_source = source(
        &offline,
        ReleaseSelector::Tag("v1.0".to_owned()),
        for_host(),
    );
    let lookup = Lookup {
        source: &offline_source,
        ..fixture.lookup(&remote)
    };
    let error = cache
        .resolve(&lookup, Refresh::IfStale, stale, &reporter(), || {
            Client::new(&offline, "owner/tool")
        })
        .expect_err("no entry for this lookup");
    assert!(matches!(error, Error::Forge(_)), "{error}");
    let resolved = cache.entries["tool"][0].resolved();
    let from = lookup.fingerprint();
    cache
        .entries
        .get_mut("tool")
        .expect("the remote")
        .push(CachedRelease::new(from, at(NOW), &resolved));
    let (reused, pending) = cache
        .resolve(&lookup, Refresh::IfStale, stale, &reporter(), || {
            Client::new(&offline, "owner/tool")
        })
        .expect("an unreachable forge falls back");
    assert!(pending.is_none());
    assert_eq!(ids(&reused), (101, Some(201)));
}

#[test]
fn a_refusal_that_is_not_a_rate_limit_fails_whatever_is_cached() {
    let fixture = Fixture::new();
    let remote = tool();
    let mut cache = ReleaseCache::default();
    fixture.prime(&mut cache, &remote);
    fixture.refuse((
        403,
        vec![("x-ratelimit-remaining", "41".to_owned())],
        "{}".to_owned(),
    ));
    let error = cache
        .resolve(
            &fixture.lookup(&remote),
            Refresh::IfStale,
            at("2026-12-10T12:00:00Z"),
            &reporter(),
            fixture.client(),
        )
        .expect_err("access denied is reported");
    assert!(error.to_string().contains("answered 403"), "{error}");
}

#[test]
fn new_inputs_resolve_again_and_earlier_ones_stay() {
    let fixture = Fixture::new();
    let remote = tool();
    let mut cache = ReleaseCache::default();
    fixture.prime(&mut cache, &remote);
    let asked = fixture.api.asked().len();

    let mut upgraded = Fixture {
        host: Host {
            glibc: Version::parse("2.41"),
            ..fixture.host.clone()
        },
        ..fixture
    };
    let (_, pending) = cache
        .resolve(
            &upgraded.lookup(&remote),
            Refresh::IfStale,
            at(NOW),
            &reporter(),
            upgraded.client(),
        )
        .expect("a glibc upgrade selects again");
    cache.accept(pending.expect("a new answer"));
    assert!(
        upgraded.api.asked().len() > asked,
        "the forge was asked again"
    );
    assert_eq!(cache.entries["tool"].len(), 2);

    // A named asset does not depend on the host, so a host change reuses it.
    upgraded.source.asset = AssetSelector::Pattern("tool-linux-*".to_owned());
    let (_, pending) = cache
        .resolve(
            &upgraded.lookup(&remote),
            Refresh::IfStale,
            at(NOW),
            &reporter(),
            upgraded.client(),
        )
        .expect("the named asset resolves");
    cache.accept(pending.expect("a new answer"));
    upgraded.host.arch = "aarch64".to_owned();
    let (_, pending) = cache
        .resolve(
            &upgraded.lookup(&remote),
            Refresh::IfStale,
            at(NOW),
            &reporter(),
            no_client,
        )
        .expect("the host does not decide a named asset");
    assert!(pending.is_none());
}

#[test]
fn the_cache_round_trips_and_keeps_the_newest_entries_of_each_remote() {
    let fixture = Fixture::new();
    let remote = tool();
    let mut cache = ReleaseCache::default();
    let resolved = fixture.prime(&mut cache, &remote);
    let entries = cache.entries.get_mut("tool").expect("the remote");
    for day in 1..=9 {
        let from = format!("{day:064}");
        entries.push(CachedRelease::new(
            from,
            at(&format!("2026-11-{day:02}T00:00:00Z")),
            &resolved,
        ));
    }

    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join(ReleaseCache::FILE_NAME);
    cache.save(&path).expect("the cache is written");
    let text = cache.render().expect("the document");
    assert!(text.starts_with("[[tool]]\n"), "{text}");
    assert!(text.contains("[tool.payload]\n"), "{text}");
    let loaded = ReleaseCache::load(&path).expect("the cache reads back");
    let kept = &loaded.entries["tool"];
    assert_eq!(kept.len(), KEPT_PER_REMOTE);
    assert_eq!(
        kept.last(),
        cache.entries["tool"].first(),
        "the newest is kept"
    );
    assert!(!kept.iter().any(|entry| entry.from == format!("{:064}", 1)));

    let missing = ReleaseCache::load(&directory.path().join("missing.toml"))
        .expect("a missing cache is empty");
    assert!(missing.entries.is_empty());
    let unchanged = directory.path().join("unchanged.toml");
    missing.save(&unchanged).expect("nothing to write");
    assert!(!unchanged.exists(), "an unchanged cache is not written");
}

#[test]
fn a_forge_digest_round_trips_as_supported_unsupported_malformed_or_absent() {
    let fixture = Fixture::new();
    let remote = tool();
    let cache = ReleaseCache::default();
    let (mut resolved, _) = cache
        .resolve(
            &fixture.lookup(&remote),
            Refresh::IfStale,
            at(NOW),
            &reporter(),
            fixture.client(),
        )
        .expect("the release resolves");
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join(ReleaseCache::FILE_NAME);
    for digest in [
        Some(format!("sha256:{DIGEST}")),
        Some("sha512:abc".to_owned()),
        Some("sha256:abc".to_owned()),
        None,
    ] {
        resolved.payload.forge_digest = digest.as_deref().map(ForgeDigest::parse);
        let entry = CachedRelease::new("0".repeat(64), at(NOW), &resolved);
        let cache = ReleaseCache {
            entries: BTreeMap::from([("tool".to_owned(), vec![entry])]),
            changed: true,
        };
        cache.save(&path).expect("the cache is written");
        let loaded = ReleaseCache::load(&path).expect("the cache reads back");
        assert_eq!(
            loaded.entries["tool"][0].resolved().payload.forge_digest,
            resolved.payload.forge_digest,
            "{digest:?}"
        );
    }
}

#[test]
fn a_malformed_cache_is_refused() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let entry = "from = \"0000000000000000000000000000000000000000000000000000000000000000\"\n\
                 resolved-at = \"2026-12-07T12:00:00Z\"\napi = \"a\"\n\
                 repository-id = 1\nrepository = \"o/r\"\nrelease-id = 2\ntag = \"v1\"\n\
                 payload = { id = 3, name = \"n\", size = 4 }\n";
    for (document, expected) in [
        (
            format!("[[\"not an id\"]]\n{entry}"),
            "is not a remote's ID",
        ),
        (
            format!("[[tool]]\n{entry}\n[[tool]]\n{entry}"),
            "two entries with the same `from`",
        ),
        (
            format!(
                "[[tool]]\n{}",
                entry.replace(
                    "size = 4",
                    "size = 4, link = \"https://example.invalid/?sig=SECRET\""
                )
            ),
            "unknown field `link`",
        ),
        (
            format!("[[tool]]\n{entry}token = \"x\"\n"),
            "unknown field `token`",
        ),
        (
            format!(
                "[[tool]]\n{}",
                entry.replace(&"0".repeat(64), &"A".repeat(64))
            ),
            "a `from` that is not a fingerprint",
        ),
    ] {
        let path = directory.path().join(ReleaseCache::FILE_NAME);
        tomlfile::write_text(&path, &document).expect("a fixture");
        let message = ReleaseCache::load(&path)
            .expect_err("the cache is refused")
            .to_string();
        assert!(message.contains(expected), "{expected}: {message}");
        assert!(!message.contains("SECRET"));
    }
}

#[test]
fn cached_release_fields_round_trip() {
    let entry = r#"
from = "0000000000000000000000000000000000000000000000000000000000000000"
resolved-at = "2026-12-07T12:00:00Z"
api = "https://example.org/api/v3"
repository-id = 42
repository = "owner/tool"
release-id = 7
tag = "v1"
payload = { id = 101, name = "tool-linux", size = 4 }
checksums = { id = 201, name = "SHA256SUMS", size = 80 }
"#;
    let cached: CachedRelease = toml::from_str(entry).expect("a cache entry");
    let rebuilt = CachedRelease::new(cached.from.clone(), cached.resolved_at, &cached.resolved());
    assert_eq!(
        toml::Value::try_from(rebuilt).expect("a serialized entry"),
        toml::from_str::<toml::Value>(entry).expect("cache fields")
    );
}
