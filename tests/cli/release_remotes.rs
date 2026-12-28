//! CLI tests for file and archive remotes that follow a forge release: installing the verified
//! asset, keeping it while it is current, online or not, replacing it when the release's asset
//! is replaced, and recovering from a failed update. The forge is a loopback fixture.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;

use crate::support::*;

/// The archive asset's name, and the file it unpacks to under its root.
const ARCHIVE: &str = "tool-1.0.tar.gz";

/// The file asset's name.
const FILE: &str = "tool-linux";

/// The release archive as first published.
fn archive(version: &'static str) -> Vec<u8> {
    tarball(&[
        Member::Directory("tool-1.0", 0o755),
        Member::Directory("tool-1.0/bin", 0o755),
        Member::File("tool-1.0/bin/tool", 0o755, version),
    ])
}

const FIRST: &str = "#!/bin/sh\necho first\n";
const SECOND: &str = "#!/bin/sh\necho second\n";

/// A manifest whose remote `tool` is `remote`, on `forge` with `credentials`, followed by a
/// `run` action recording each time the remote changed in `ran.log` in the leaf repository.
fn manifest(forge: &ForgeServer, credentials: &str, remote: &str) -> String {
    format!(
        r#"{}
[remotes.tool]
{remote}

[[actions]]
type = "run"
id = "installed"
command = "echo ran >> ran.log"
trigger = {{ after = "@tool" }}
"#,
        forge.declaration(credentials)
    )
}

/// An archive remote unpacking the release's tarball.
const ARCHIVE_REMOTE: &str = r#"type = "archive"
archive-root = "*"
release = { forge = "corp", repo = "owner/tool", tag = "v1.0", asset = "tool-*.tar.gz" }"#;

/// A file remote taking the release's executable, checked against `SHA256SUMS` too.
const FILE_REMOTE: &str = r#"type = "file"
executable = true
release = { forge = "corp", repo = "owner/tool", tag = "v1.0", asset = "tool-linux", checksums = "SHA256SUMS" }"#;

fn materialization(tree: &Tree) -> PathBuf {
    tree.path("repo/remotes/tool")
}

fn stamp(tree: &Tree) -> PathBuf {
    tree.path("repo/remotes/tool.batfiles-source")
}

fn stamp_text(tree: &Tree) -> String {
    fs::read_to_string(stamp(tree)).expect("the stamp")
}

/// How many times the dependent `run` action ran.
fn runs(tree: &Tree) -> usize {
    fs::read_to_string(tree.path("repo/ran.log"))
        .map(|log| log.lines().count())
        .unwrap_or(0)
}

/// Forget what the forge answered, as a day passing would, so the next sync asks it again.
fn forget_resolutions(tree: &Tree) {
    fs::remove_file(tree.path("cache/releases.toml")).expect("the release cache");
}

/// Make every resolution too old to reuse without asking the forge.
fn age_resolutions(tree: &Tree) {
    let cache = tree.path("cache/releases.toml");
    let resolved = fs::read_to_string(&cache).expect("the release cache");
    let mut aged = String::new();
    for line in resolved.lines() {
        aged.push_str(if line.starts_with("resolved-at = ") {
            r#"resolved-at = "2026-01-01T00:00:00Z""#
        } else {
            line
        });
        aged.push('\n');
    }
    fs::write(cache, aged).expect("an older cache");
}

/// A `SHA256SUMS` asset, `id`, listing `bytes` as `name`.
fn checksums(id: u64, bytes: &[u8], name: &str) -> ForgeAsset {
    let text = format!("{}  other\n{}  {name}\n", "0".repeat(64), sha256(bytes));
    ForgeAsset::new(id, "SHA256SUMS", text.as_bytes())
}

fn sync(tree: &Tree) -> assert_cmd::Command {
    let mut command = tree.batfiles();
    command.arg("sync");
    command
}

#[test]
fn an_archive_release_is_verified_installed_and_stamped_then_kept() {
    let mut asset = ForgeAsset::new(101, ARCHIVE, &archive(FIRST));
    asset.browser_url = Some(PAYLOAD_URL);
    let forge = ForgeServer::http(vec![asset]);
    let tree = Tree::new();
    tree.write_manifest(&manifest(&forge, "none", ARCHIVE_REMOTE));

    let installed_run = sync(&tree).assert().success();
    assert_private(&tree, &installed_run);
    let stderr = stderr_of(&installed_run);

    let installed = materialization(&tree);
    assert_eq!(
        fs::read_to_string(installed.join("bin/tool")).expect("the unpacked tool"),
        FIRST
    );
    assert!(
        stderr.contains(&format!(
            "extracted {} from owner/tool@v1.0/{ARCHIVE}",
            display(&installed)
        )),
        "{stderr}"
    );
    let stamp = stamp_text(&tree);
    let digest = format!("digests = [\"sha256:{}\"]", sha256(&archive(FIRST)));
    for expected in [
        "type = \"archive\"",
        "[release]",
        "forge = \"corp\"",
        "repository = \"owner/tool\"",
        "tag = \"v1.0\"",
        "asset = \"tool-*.tar.gz\"",
        "verify = \"digest\"",
        "[release.payload]",
        "repository-id = 42",
        "release-id = 7",
        "id = 101",
        &format!("name = \"{ARCHIVE}\""),
        &digest,
        "kind = \"forge-digest\"",
    ] {
        assert!(stamp.contains(expected), "{expected} in:\n{stamp}");
    }
    assert!(!stamp.contains("url"), "a URL in:\n{stamp}");
    assert_eq!(runs(&tree), 1);

    // Current, and the release fresh in the cache: the forge is not asked at all.
    forge.forget();
    let stderr = stderr_of(&sync(&tree).arg("-v").assert().success());
    assert!(
        stderr.contains(&format!("unchanged {}", display(&installed))),
        "{stderr}"
    );
    assert!(forge.asked().is_empty(), "{:?}", forge.asked());
    assert_eq!(runs(&tree), 1, "nothing changed for the dependent");

    // Resolved again, the release still names the installed asset: nothing is downloaded.
    forget_resolutions(&tree);
    sync(&tree).assert().success();
    assert!(!forge.asked().is_empty());
    assert!(!forge.downloaded(101), "{:?}", forge.asked());
    assert_eq!(runs(&tree), 1);
}

#[test]
fn an_installed_release_is_kept_while_its_forge_is_unreachable() {
    let tool = ForgeAsset::new(101, FILE, FIRST.as_bytes());
    let forge = ForgeServer::http(vec![tool, checksums(201, FIRST.as_bytes(), FILE)]);
    let tree = Tree::new();
    tree.write_manifest(&manifest(&forge, "none", FILE_REMOTE));
    sync(&tree).assert().success();
    let installed = materialization(&tree);
    assert_eq!(fs::read_to_string(&installed).expect("the file"), FIRST);
    let mode = fs::metadata(&installed)
        .expect("the file")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o755);
    let stamp = stamp_text(&tree);
    for expected in [
        "type = \"file\"",
        "executable = true",
        "checksums = \"SHA256SUMS\"",
        "kind = \"checksum-file\"",
        "line = 2",
        &format!("entry = \"{}  {FILE}\"", sha256(FIRST.as_bytes())),
    ] {
        assert!(stamp.contains(expected), "{expected} in:\n{stamp}");
    }

    // A day later, with the forge gone: the cached resolution names the installed asset.
    age_resolutions(&tree);
    forge.stop();
    let stderr = stderr_of(&sync(&tree).arg("-v").assert().success());
    assert!(stderr.contains("could not be refreshed"), "{stderr}");
    assert!(
        stderr.contains(&format!("unchanged {}", display(&installed))),
        "{stderr}"
    );
    assert_eq!(fs::read_to_string(&installed).expect("the file"), FIRST);
    assert_eq!(runs(&tree), 1);

    // Without the materialization, its bytes are needed, and the forge cannot supply them.
    fs::remove_file(&installed).expect("the materialization");
    let stderr = stderr_of(&sync(&tree).assert().failure());
    assert!(
        stderr.contains("error: could not fetch") && stderr.contains("/releases/assets/"),
        "the failed request is named: {stderr}"
    );
    assert!(!installed.exists());
}

const PAYLOAD_URL: &str = "https://downloads.example.invalid/tool?X-Amz-Signature=REVIEW_ONLY_123";
const CHECKSUM_URL: &str =
    "https://downloads.example.invalid/sums?X-Amz-Signature=CHECKSUM_ONLY_456";

fn assert_private(tree: &Tree, run: &assert_cmd::assert::Assert) {
    let state = snapshot(tree.root()).join("\n");
    for marker in ["REVIEW_ONLY_123", "CHECKSUM_ONLY_456"] {
        assert!(!stdout_of(run).contains(marker), "{marker} in stdout");
        assert!(!stderr_of(run).contains(marker), "{marker} in stderr");
        assert!(!state.contains(marker), "{marker} in persisted state");
    }
}

#[test]
fn signed_browser_links_stay_out_of_reports_and_state() {
    let mut tool = ForgeAsset::new(101, FILE, FIRST.as_bytes());
    tool.browser_url = Some(PAYLOAD_URL);
    let mut sums = checksums(201, FIRST.as_bytes(), FILE);
    sums.browser_url = Some(CHECKSUM_URL);
    let forge = ForgeServer::http(vec![tool, sums]);
    let tree = Tree::new();
    tree.write_manifest(&manifest(&forge, "none", FILE_REMOTE));

    let preview = sync(&tree).args(["--dry-run", "-v"]).assert().success();
    assert_private(&tree, &preview);
    let installed = sync(&tree).arg("-v").assert().success();
    assert!(forge.downloaded(101) && forge.downloaded(201));
    assert_private(&tree, &installed);
    assert!(
        !fs::read_to_string(tree.path("cache/releases.toml"))
            .expect("cache")
            .contains("download")
    );
}

#[test]
fn malformed_release_cache_reports_the_position_and_quotes_the_line() {
    let forge = ForgeServer::http(vec![ForgeAsset::new(101, ARCHIVE, &archive(FIRST))]);
    let tree = Tree::new();
    tree.write_manifest(&manifest(&forge, "none", ARCHIVE_REMOTE));
    let cache = tree.path("cache/releases.toml");
    let document = format!("[[tool]]\npayload = {{ link = \"{PAYLOAD_URL}\" }}\n");
    fs::write(&cache, &document).expect("a malformed cache");

    let failed = sync(&tree).arg("-v").assert().failure();
    let stderr = stderr_of(&failed);
    assert!(stderr.contains("line 2, column 13"), "{stderr}");
    assert!(stderr.contains("unknown field `link`"), "{stderr}");
    assert!(stderr.contains("2 | payload = { link = "), "{stderr}");
    assert_eq!(
        fs::read_to_string(cache).expect("unchanged cache"),
        document
    );
}

#[test]
fn failed_extraction_names_the_release_without_its_signed_link() {
    let mut asset = ForgeAsset::new(101, ARCHIVE, b"invalid archive");
    asset.browser_url = Some(PAYLOAD_URL);
    let forge = ForgeServer::http(vec![asset]);
    let tree = Tree::new();
    tree.write_manifest(&manifest(&forge, "none", ARCHIVE_REMOTE));
    let failed = sync(&tree).arg("-v").assert().failure();
    assert_private(&tree, &failed);
    let stderr = stderr_of(&failed);
    assert!(
        stderr.contains(&format!("owner/tool@v1.0/{ARCHIVE}")),
        "{stderr}"
    );
}

#[test]
fn a_dry_run_resolves_the_release_and_downloads_nothing() {
    let tool = ForgeAsset::new(101, FILE, FIRST.as_bytes());
    let forge = ForgeServer::http(vec![tool, checksums(201, FIRST.as_bytes(), FILE)]);
    let tree = Tree::new();
    tree.write_manifest(&manifest(&forge, "none", FILE_REMOTE));

    let stderr = stderr_of(&sync(&tree).arg("--dry-run").assert().success());

    assert!(
        stderr.contains(&format!(
            "would fetch {} from owner/tool@v1.0/{FILE}",
            display(&materialization(&tree))
        )),
        "{stderr}"
    );
    let asked = forge.asked();
    assert!(!asked.is_empty(), "the release is resolved");
    assert!(
        asked
            .iter()
            .all(|asked| !asked.target.contains("/releases/assets/")),
        "only metadata is asked for: {asked:?}"
    );
    assert!(!materialization(&tree).exists());
    assert!(!stamp(&tree).exists());
    assert!(tree.path("cache/releases.toml").is_file());
}

#[test]
fn a_preview_refreshes_the_lookup_when_the_payload_is_unchanged() {
    let forge = ForgeServer::http(vec![ForgeAsset::new(100, ARCHIVE, &archive(FIRST))]);
    let tree = Tree::new();
    tree.write_manifest(&manifest(&forge, "none", ARCHIVE_REMOTE));
    sync(&tree).assert().success();
    age_resolutions(&tree);

    forge.forget();
    sync(&tree).arg("--dry-run").assert().success();
    assert!(!forge.asked().is_empty());
    assert!(!forge.downloaded(100));

    forge.forget();
    sync(&tree).assert().success();
    assert!(forge.asked().is_empty(), "the preview renewed the entry");
    assert_eq!(runs(&tree), 1);
}

#[test]
fn a_file_upgrade_preview_preserves_the_installed_release_offline() {
    preview_upgrade(FILE_REMOTE, FILE, FIRST.as_bytes(), SECOND.as_bytes());
}

#[test]
fn an_archive_upgrade_preview_preserves_the_installed_release_offline() {
    preview_upgrade(ARCHIVE_REMOTE, ARCHIVE, &archive(FIRST), &archive(SECOND));
}

fn preview_upgrade(remote: &str, name: &str, first: &[u8], second: &[u8]) {
    let assets = |id, bytes: &[u8]| {
        let mut assets = vec![ForgeAsset::new(id, name, bytes)];
        if name == FILE {
            assets.push(checksums(id + 100, bytes, name));
        }
        assets
    };
    let forge = ForgeServer::http(assets(100, first));
    let tree = Tree::new();
    tree.write_manifest(&manifest(&forge, "none", remote));
    sync(&tree).assert().success();
    let dest = materialization(&tree);
    let tool = if name == FILE {
        dest.clone()
    } else {
        dest.join("bin/tool")
    };
    let bytes = || fs::read_to_string(&tool).expect("installed tool");
    let cache = || fs::read_to_string(tree.path("cache/releases.toml")).expect("release cache");
    let before = stamp_text(&tree);
    assert_eq!(bytes(), FIRST);
    assert_eq!(runs(&tree), 1);
    age_resolutions(&tree);
    let aged = cache();
    assert!(aged.contains("id = 100"));
    let unchanged = || {
        assert_eq!(bytes(), FIRST);
        assert_eq!(stamp_text(&tree), before);
        assert_eq!(runs(&tree), 1);
        assert_eq!(cache(), aged);
    };
    let offline = || {
        let stderr = stderr_of(&sync(&tree).arg("-v").assert().success());
        assert!(stderr.contains("could not be refreshed"), "{stderr}");
        assert!(
            stderr.contains(&format!("unchanged {}", display(&dest))),
            "{stderr}"
        );
        sync(&tree).arg("--refresh-remotes").assert().failure();
        unchanged();
    };

    let corrupted = || {
        let mut bytes = second.to_vec();
        bytes[0] ^= 1;
        bytes
    };
    forge.update(|list| {
        *list = assets(101, second);
        list[0].served = Some(corrupted());
    });
    forge.forget();
    let stderr = stderr_of(&sync(&tree).arg("--dry-run").assert().success());
    assert!(
        stderr.contains(&format!("would refetch {}", display(&dest))),
        "{stderr}"
    );
    let requests = forge.asked();
    assert!(!requests.is_empty());
    assert!(
        requests
            .iter()
            .all(|r| !r.target.contains("/releases/assets/"))
    );
    unchanged();
    forge.offline(offline);

    let stderr = stderr_of(&sync(&tree).assert().failure());
    assert!(stderr.contains("the forge's digest"), "{stderr}");
    assert!(forge.downloaded(101));
    unchanged();
    forge.offline(offline);

    forge.update(|list| list[0].served = None);
    forge.forget();
    sync(&tree).assert().success();
    assert!(forge.downloaded(101));
    assert_eq!(bytes(), SECOND);
    assert!(stamp_text(&tree).contains("id = 101"));
    assert!(cache().contains("id = 101"));
    assert_eq!(runs(&tree), 2);
    forge.forget();
    sync(&tree).assert().success();
    assert!(forge.asked().is_empty());
    assert_eq!(runs(&tree), 2);

    // A forced refresh verifies the same asset again, even with a fresh cache.
    forge.update(|list| list[0].served = Some(corrupted()));
    let stderr = stderr_of(&sync(&tree).arg("--refresh-remotes").assert().failure());
    assert!(stderr.contains("the forge's digest"), "{stderr}");
    assert!(forge.downloaded(101));
    assert_eq!(bytes(), SECOND);
    assert_eq!(runs(&tree), 2);
}

#[test]
fn a_new_pin_or_selector_rechecks_the_same_payload() {
    let bytes = archive(FIRST);
    let forge = ForgeServer::http(vec![ForgeAsset::new(101, ARCHIVE, &bytes)]);
    let tree = Tree::new();
    tree.write_manifest(&manifest(&forge, "none", ARCHIVE_REMOTE));
    sync(&tree).assert().success();

    let pinned = format!("{ARCHIVE_REMOTE}\nsha256 = \"{}\"", sha256(&bytes));
    let exact = pinned.replace("tool-*.tar.gz", ARCHIVE);
    for remote in [pinned, exact] {
        forge.forget();
        tree.write_manifest(&manifest(&forge, "none", &remote));
        sync(&tree).assert().success();
        assert!(forge.downloaded(101), "{remote}");
        assert!(stamp_text(&tree).contains("manifest-pin"));
    }
}

#[test]
fn a_preview_with_a_new_pin_cannot_fall_back_on_the_old_installation() {
    let forge = ForgeServer::http(vec![ForgeAsset::new(100, ARCHIVE, &archive(FIRST))]);
    let tree = Tree::new();
    tree.write_manifest(&manifest(&forge, "none", ARCHIVE_REMOTE));
    sync(&tree).assert().success();
    let before = stamp_text(&tree);
    age_resolutions(&tree);

    // The pin changes the required installation without changing the lookup fingerprint.
    let replacement = archive(SECOND);
    forge.update(|assets| assets[0] = ForgeAsset::new(101, ARCHIVE, &replacement));
    let pinned = format!(
        r#"{ARCHIVE_REMOTE}
sha256 = "{}""#,
        sha256(&replacement)
    );
    tree.write_manifest(&manifest(&forge, "none", &pinned));
    sync(&tree).arg("--dry-run").assert().success();
    forge.stop();
    let stderr = stderr_of(&sync(&tree).assert().failure());
    assert!(stderr.contains("/releases/assets/101"), "{stderr}");
    assert_eq!(stamp_text(&tree), before);
    assert_eq!(runs(&tree), 1);
}

#[test]
fn a_failed_archive_update_preserves_the_file_update_and_its_trigger_for_retry() {
    let assets = |id, version: &'static str| {
        vec![
            ForgeAsset::new(id, FILE, version.as_bytes()),
            checksums(id + 1, version.as_bytes(), FILE),
            ForgeAsset::new(id + 2, ARCHIVE, &archive(version)),
        ]
    };
    let forge = ForgeServer::http(assets(100, FIRST));
    let tree = Tree::new();
    let remotes = format!("{FILE_REMOTE}\n\n[remotes.tools]\n{ARCHIVE_REMOTE}");
    tree.write_manifest(&manifest(&forge, "none", &remotes));
    let cache = || {
        let text = fs::read_to_string(tree.path("cache/releases.toml")).expect("release cache");
        toml::from_str::<toml::Table>(&text).expect("valid cache")
    };
    let unpacked = tree.path("repo/remotes/tools/bin/tool");
    sync(&tree).assert().success();
    age_resolutions(&tree);
    let aged = cache();
    forge.update(|list| {
        *list = assets(200, SECOND);
        let mut corrupted = list[2].bytes.clone();
        corrupted[0] ^= 1;
        list[2].served = Some(corrupted);
    });
    let stderr = stderr_of(&sync(&tree).assert().failure());
    assert!(stderr.contains("the forge's digest"), "{stderr}");
    assert_eq!(
        fs::read_to_string(materialization(&tree)).expect("the file"),
        SECOND
    );
    assert_eq!(
        fs::read_to_string(&unpacked).expect("the unpacked tool"),
        FIRST
    );
    assert_eq!(runs(&tree), 1);
    let partial = cache();
    assert_eq!(partial["tool"][0]["payload"]["id"].as_integer(), Some(200));
    assert_ne!(
        partial["tool"][0]["resolved-at"],
        aged["tool"][0]["resolved-at"]
    );
    assert_eq!(partial["tools"], aged["tools"]);

    // Only the archive needs a retry. The action follows the file alone.
    forge.update(|list| list[2].served = None);
    forge.forget();
    sync(&tree).assert().success();
    assert!(!forge.downloaded(200));
    assert!(!forge.downloaded(201));
    assert!(forge.downloaded(202));
    assert_eq!(
        fs::read_to_string(&unpacked).expect("the unpacked tool"),
        SECOND
    );
    let complete = cache();
    assert_eq!(complete["tool"], partial["tool"]);
    assert_eq!(
        complete["tools"][0]["payload"]["id"].as_integer(),
        Some(202)
    );
    assert_eq!(runs(&tree), 2);
    forge.forget();
    sync(&tree).assert().success();
    assert!(forge.asked().is_empty());
    assert_eq!(runs(&tree), 2);
}

#[test]
fn a_bad_replacement_keeps_the_installation_until_valid_bytes_arrive() {
    let forge = ForgeServer::http(vec![ForgeAsset::new(101, ARCHIVE, &archive(FIRST))]);
    let tree = Tree::new();
    tree.write_manifest(&manifest(&forge, "none", ARCHIVE_REMOTE));
    sync(&tree).assert().success();
    let before = stamp_text(&tree);

    // The asset is uploaded again under the same name and tag, and served corrupted.
    forge.update(|assets| {
        let mut replacement = ForgeAsset::new(102, ARCHIVE, &archive(SECOND));
        let mut corrupted = archive(SECOND);
        corrupted[20] ^= 0xff;
        replacement.served = Some(corrupted);
        assets[0] = replacement;
    });
    forget_resolutions(&tree);
    let stderr = stderr_of(&sync(&tree).assert().failure());
    assert!(
        stderr.contains(&format!("asset `{ARCHIVE}` of release `v1.0`"))
            && stderr.contains("not the")
            && stderr.contains("the forge's digest"),
        "the asset and the check are named: {stderr}"
    );
    let installed = materialization(&tree);
    assert_eq!(
        fs::read_to_string(installed.join("bin/tool")).expect("the earlier tool"),
        FIRST
    );
    assert_eq!(stamp_text(&tree), before, "the earlier stamp is kept");
    assert_eq!(runs(&tree), 1, "the dependent does not run");
    assert_eq!(
        entries(&tree.path("repo/remotes")),
        ["tool", "tool.batfiles-source"],
        "no staging is left behind"
    );

    // Served whole, the replacement installs on the next sync.
    forge.update(|assets| assets[0].served = None);
    let stderr = stderr_of(&sync(&tree).assert().success());
    assert!(
        stderr.contains(&format!("refetched {}", display(&installed))),
        "{stderr}"
    );
    assert_eq!(
        fs::read_to_string(installed.join("bin/tool")).expect("the new tool"),
        SECOND
    );
    let after = stamp_text(&tree);
    assert!(after.contains("id = 102"), "{after}");
    assert!(
        after.contains(&format!("sha256:{}", sha256(&archive(SECOND)))),
        "{after}"
    );
    assert_eq!(runs(&tree), 2, "the dependent runs for the update");
}

#[test]
fn a_failed_replacement_leaves_the_installed_asset_to_fall_back_on() {
    let forge = ForgeServer::http(vec![ForgeAsset::new(101, ARCHIVE, &archive(FIRST))]);
    let tree = Tree::new();
    tree.write_manifest(&manifest(&forge, "none", ARCHIVE_REMOTE));
    sync(&tree).assert().success();
    let before = stamp_text(&tree);

    // A refresh resolves a replacement whose bytes fail verification.
    forge.update(|assets| {
        let mut replacement = ForgeAsset::new(102, ARCHIVE, &archive(SECOND));
        replacement.served = Some(archive(FIRST));
        assets[0] = replacement;
    });
    let stderr = stderr_of(&sync(&tree).arg("--refresh-remotes").assert().failure());
    assert!(
        stderr.contains(&format!("asset `{ARCHIVE}` of release `v1.0`")),
        "{stderr}"
    );
    let cache = fs::read_to_string(tree.path("cache/releases.toml")).expect("the release cache");
    assert!(
        cache.contains("id = 101") && !cache.contains("id = 102"),
        "the cache names the installed asset, not the one that failed:\n{cache}"
    );

    // Later, with the forge gone, sync falls back on the installed asset and keeps it.
    age_resolutions(&tree);
    forge.stop();
    let stderr = stderr_of(&sync(&tree).arg("-v").assert().success());
    let installed = materialization(&tree);
    assert!(stderr.contains("could not be refreshed"), "{stderr}");
    assert!(
        stderr.contains(&format!("unchanged {}", display(&installed))),
        "{stderr}"
    );
    assert_eq!(
        fs::read_to_string(installed.join("bin/tool")).expect("the installed tool"),
        FIRST
    );
    assert_eq!(stamp_text(&tree), before);
    assert_eq!(runs(&tree), 1);
}

#[test]
fn a_cached_resolution_without_its_checksum_file_names_the_cache_to_delete() {
    let tool = ForgeAsset::new(101, FILE, FIRST.as_bytes());
    let forge = ForgeServer::http(vec![tool, checksums(201, FIRST.as_bytes(), FILE)]);
    let tree = Tree::new();
    tree.write_manifest(&manifest(&forge, "none", FILE_REMOTE));
    sync(&tree).assert().success();

    // The cache loses the checksum file its entry resolved, and the install needs fetching.
    let cache = tree.path("cache/releases.toml");
    let resolved = fs::read_to_string(&cache).expect("the release cache");
    let start = resolved
        .find("[tool.checksums]")
        .expect("the checksum file");
    let end = resolved[start + 1..]
        .find("\n[")
        .map_or(resolved.len(), |at| start + 1 + at);
    fs::write(
        &cache,
        format!("{}{}", &resolved[..start], &resolved[end..]),
    )
    .expect("an incomplete cache");
    fs::remove_file(materialization(&tree)).expect("the materialization");
    forge.forget();

    let stderr = stderr_of(&sync(&tree).assert().failure());
    assert!(
        stderr.contains(&format!(
            "remote `tool`: the release cache {} resolves it without the checksum file \
             `SHA256SUMS`",
            display(&cache)
        )) && stderr.contains(&format!("delete {} and run sync again", display(&cache))),
        "{stderr}"
    );
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert!(forge.asked().is_empty(), "nothing is asked of the forge");
    assert!(!materialization(&tree).exists());

    // Deleting the cache, as told, resolves the release again.
    fs::remove_file(&cache).expect("the release cache");
    sync(&tree).assert().success();
    assert_eq!(
        fs::read_to_string(materialization(&tree)).expect("the file"),
        FIRST
    );
}

#[test]
fn a_replaced_checksum_file_alone_keeps_the_install_and_its_evidence() {
    let tool = ForgeAsset::new(101, FILE, FIRST.as_bytes());
    let forge = ForgeServer::http(vec![tool, checksums(201, FIRST.as_bytes(), FILE)]);
    let tree = Tree::new();
    tree.write_manifest(&manifest(&forge, "none", FILE_REMOTE));
    sync(&tree).assert().success();
    let before = stamp_text(&tree);
    assert!(before.contains("id = 201"), "{before}");

    forge.update(|assets| assets[1] = checksums(202, FIRST.as_bytes(), FILE));
    forget_resolutions(&tree);
    forge.forget();
    sync(&tree).assert().success();
    assert!(!forge.downloaded(101) && !forge.downloaded(202));
    assert_eq!(stamp_text(&tree), before, "the accepted evidence is kept");
    assert_eq!(runs(&tree), 1);

    // An explicit refetch verifies again, against the checksum file now published.
    let stderr = stderr_of(&sync(&tree).arg("--refresh-remotes").assert().success());
    assert!(stderr.contains("refetched"), "{stderr}");
    assert!(forge.downloaded(101) && forge.downloaded(202));
    let after = stamp_text(&tree);
    assert!(
        after.contains("id = 202") && !after.contains("id = 201"),
        "{after}"
    );
}

#[test]
fn unsupported_verification_is_rejected_before_resolving_an_installed_release() {
    let bytes = FIRST.as_bytes();
    let forge = ForgeServer::http(vec![
        ForgeAsset::new(101, FILE, bytes),
        checksums(201, bytes, FILE),
    ]);
    let tree = Tree::new();
    let pinned = format!("{FILE_REMOTE}\nsha256 = \"{}\"", sha256(bytes));
    tree.write_manifest(&manifest(&forge, "none", &pinned));
    sync(&tree).assert().success();
    assert!(forge.downloaded(101) && forge.downloaded(201));
    let before = stamp_text(&tree);
    for kind in ["forge-digest", "manifest-pin", "checksum-file"] {
        assert!(before.contains(&format!(r#"kind = "{kind}""#)), "{before}");
    }
    forge.forget();

    for (setting, error) in [
        (r#"verify = "unsupported""#, "unknown variant `unsupported`"),
        ("unsupported = {}", "unknown field `unsupported`"),
    ] {
        let invalid = pinned.replace("release = {", &format!("release = {{ {setting},"));
        tree.write_manifest(&manifest(&forge, "none", &invalid));
        let stderr = stderr_of(&sync(&tree).arg("--refresh-remotes").assert().failure());
        assert!(stderr.contains(error), "{stderr}");
        assert!(forge.asked().is_empty());
    }
    assert_eq!(
        fs::read(materialization(&tree)).expect("installed file"),
        bytes
    );
    assert_eq!(stamp_text(&tree), before);
    assert_eq!(runs(&tree), 1);
}

/// `sync`, run by a shell that first occupies, as directories, the temporary paths batfiles'
/// process will try to write the stamp through, so that its write fails while everything else
/// succeeds. `exec` keeps the shell's process ID, which those paths name.
fn sync_unable_to_stamp(tree: &Tree) -> assert_cmd::Command {
    let mut command = tree.batfiles_through("sh");
    command.args([
        "-c",
        "for n in 0 1 2 3 4 5 6 7; do mkdir -p \"$0/.tool.batfiles-source.$$.$n.tmp\"; done; \
         exec \"$1\" sync",
    ]);
    command
        .arg(tree.path("repo/remotes"))
        .arg(assert_cmd::cargo::cargo_bin("batfiles"));
    command
}

/// The temporary paths [`sync_unable_to_stamp`] occupied.
fn occupied_temporaries(tree: &Tree) -> Vec<PathBuf> {
    fs::read_dir(tree.path("repo/remotes"))
        .expect("the remotes directory")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| path.to_string_lossy().ends_with(".tmp"))
        .collect()
}

#[test]
fn an_unwritten_stamp_leaves_an_unstamped_materialization_to_move_aside() {
    let forge = ForgeServer::http(vec![ForgeAsset::new(101, ARCHIVE, &archive(FIRST))]);
    let tree = Tree::new();
    tree.write_manifest(&manifest(&forge, "none", ARCHIVE_REMOTE));
    sync(&tree).assert().success();

    forge.update(|assets| assets[0] = ForgeAsset::new(102, ARCHIVE, &archive(SECOND)));
    age_resolutions(&tree);
    let cache = || fs::read_to_string(tree.path("cache/releases.toml")).expect("release cache");
    let aged = cache();
    let stderr = stderr_of(&sync_unable_to_stamp(&tree).assert().failure());
    let installed = materialization(&tree);
    assert!(
        stderr.contains(&format!(
            "remote `tool` was fetched to {}, but its stamp {} could not be written",
            display(&installed),
            display(&stamp(&tree))
        )) && stderr.contains(&format!("move {} aside", display(&installed))),
        "{stderr}"
    );
    assert_eq!(
        fs::read_to_string(installed.join("bin/tool")).expect("the new tool"),
        SECOND
    );
    assert!(
        !stamp(&tree).exists(),
        "the earlier stamp, which describes other bytes, is gone"
    );
    assert_eq!(runs(&tree), 1, "the dependent does not run");

    assert_eq!(cache(), aged);

    // The cause fixed, the ownership guard still refuses the unstamped materialization.
    for occupied in occupied_temporaries(&tree) {
        fs::remove_dir(occupied).expect("an occupied temporary path");
    }
    let stderr = stderr_of(&sync(&tree).assert().failure());
    assert!(
        stderr.contains(&format!(
            "{} is a directory that batfiles did not fetch",
            display(&installed)
        )),
        "{stderr}"
    );
    assert_eq!(runs(&tree), 1);

    assert_eq!(cache(), aged);

    // Moved aside, it is installed and stamped afresh, and the dependent runs.
    fs::rename(&installed, tree.path("aside")).expect("the materialization moves aside");
    sync(&tree).assert().success();
    assert_eq!(
        fs::read_to_string(installed.join("bin/tool")).expect("the new tool"),
        SECOND
    );
    assert!(stamp_text(&tree).contains("id = 102"));
    assert_eq!(runs(&tree), 2);
}

/// The token the fake credential helper supplies, which the HTTPS forge requires.
#[cfg(target_os = "linux")]
const TOKEN: &str = "ghs_fixture0token0value";

/// `sync` for `tree`, trusting `authority` and asking a Git helper that answers with [`TOKEN`].
#[cfg(target_os = "linux")]
fn sync_with_token(tree: &Tree, authority: &Authority) -> assert_cmd::Command {
    let bundle = tree.path("authority.pem");
    fs::write(&bundle, authority.pem()).expect("the authority's certificate");
    let config = tree.path("gitconfig");
    fs::write(
        &config,
        format!(
            "[credential]\n\thelper = \"!f() {{ cat >/dev/null; printf 'username=x-access-token\\\\npassword={TOKEN}\\\\n'; }}; f\"\n"
        ),
    )
    .expect("a Git configuration");
    let mut command = sync(tree);
    command
        .env("SSL_CERT_FILE", &bundle)
        .env_remove("SSL_CERT_DIR")
        .env("GIT_CONFIG_GLOBAL", &config);
    command
}

#[cfg(target_os = "linux")]
#[test]
fn a_token_from_git_is_never_printed() {
    let authority = Authority::fresh();
    for accepted in [TOKEN, "another"] {
        let forge = ForgeServer::https(
            &authority,
            vec![ForgeAsset::new(101, ARCHIVE, &archive(FIRST))],
            accepted,
        );
        let tree = Tree::new();
        tree.write_manifest(&manifest(&forge, "git", ARCHIVE_REMOTE));

        let assertion = sync_with_token(&tree, &authority).arg("-vv").assert();
        let output = assertion.get_output().clone();
        let shown = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );

        // The token was sent, whether or not the forge took it.
        let bearer = format!("Bearer {TOKEN}");
        assert_eq!(forge.asked()[0].authorization.as_deref(), Some(&*bearer));
        assert_eq!(output.status.success(), accepted == TOKEN, "{shown}");
        assert_eq!(
            shown.contains("the server answered 404"),
            accepted != TOKEN,
            "{shown}"
        );
        assert!(!shown.contains(TOKEN), "{shown}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_private_release_is_installed_and_updated_with_a_token_from_git() {
    let authority = Authority::fresh();
    let forge = ForgeServer::https(
        &authority,
        vec![ForgeAsset::new(101, ARCHIVE, &archive(FIRST))],
        TOKEN,
    );
    let tree = Tree::new();
    tree.write_manifest(&manifest(&forge, "git", ARCHIVE_REMOTE));
    let sync = || sync_with_token(&tree, &authority);

    sync().assert().success();
    let installed = materialization(&tree);
    assert_eq!(
        fs::read_to_string(installed.join("bin/tool")).expect("the tool"),
        FIRST
    );
    assert!(forge.downloaded(101));

    forge.update(|assets| assets[0] = ForgeAsset::new(102, ARCHIVE, &archive(SECOND)));
    forget_resolutions(&tree);
    sync().assert().success();
    assert_eq!(
        fs::read_to_string(installed.join("bin/tool")).expect("the new tool"),
        SECOND
    );
    let stamp = stamp_text(&tree);
    assert!(stamp.contains("id = 102"), "{stamp}");
    assert!(!stamp.contains(TOKEN), "{stamp}");
    assert_eq!(runs(&tree), 2);

    let bearer = format!("Bearer {TOKEN}");
    for asked in forge.asked() {
        assert_eq!(asked.authorization.as_deref(), Some(&*bearer), "{asked:?}");
    }
    assert!(
        !fs::read_to_string(tree.path("cache/releases.toml"))
            .expect("the release cache")
            .contains(TOKEN)
    );
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
#[test]
fn incompatible_builds_require_explicit_selection_before_download() {
    let forge = ForgeServer::http(vec![
        ForgeAsset::new(101, "tool-linux-arm64", FIRST.as_bytes()),
        ForgeAsset::new(102, "tool-linux-mips64", SECOND.as_bytes()),
    ]);
    let tree = Tree::new();
    let remote = r#"type = "file"
release = { forge = "corp", repo = "owner/tool", tag = "v1.0" }"#;
    tree.write_manifest(&manifest(&forge, "none", remote));
    let stderr = stderr_of(&sync(&tree).assert().failure());
    for expected in [
        "no asset fits linux x86_64",
        "tool-linux-arm64",
        "tool-linux-mips64",
    ] {
        assert!(stderr.contains(expected), "{stderr}");
    }
    assert!(!forge.downloaded(101) && !forge.downloaded(102));
    assert!(!materialization(&tree).exists());

    let explicit = remote.replace(" }", r#", asset = "tool-*-mips64" }"#);
    tree.write_manifest(&manifest(&forge, "none", &explicit));
    sync(&tree).assert().success();
    assert!(forge.downloaded(102));
}
