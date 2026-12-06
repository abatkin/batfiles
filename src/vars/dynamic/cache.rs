//! `dynamic-vars.toml`: the captured output of dynamic-variable declarations.
//! See [`docs/state.md`](../../../docs/state.md#dynamic-varstoml-dynamic-variable-cache).

use std::collections::BTreeMap;
use std::path::Path;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::DynamicVarKey;
use crate::error::Error;
use crate::filesystem::tomlfile;
use crate::manifest::vars::{CaptureMode, CommandSpec};

/// How many entries a key keeps when the cache is written: the newest by `captured-at`.
const KEPT_PER_KEY: usize = 8;

/// The parsed cache, keyed by declaration [key](super::DynamicVarKey) rather than by variable
/// name. Each key holds one entry per resolution of its declaration. A key that is not one
/// fails the document.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(try_from = "BTreeMap<String, Vec<CachedVar>>")]
pub(crate) struct DynamicVarCache {
    pub entries: BTreeMap<String, Vec<CachedVar>>,
}

impl TryFrom<BTreeMap<String, Vec<CachedVar>>> for DynamicVarCache {
    type Error = String;

    fn try_from(entries: BTreeMap<String, Vec<CachedVar>>) -> Result<Self, Self::Error> {
        for (key, list) in &entries {
            DynamicVarKey::from_cache_key(key)?;
            let repeated = list
                .iter()
                .enumerate()
                .any(|(at, entry)| list[..at].iter().any(|earlier| earlier.from == entry.from));
            if repeated {
                return Err(format!(
                    "`{key}` holds two entries with the same `from`; each entry under a key \
                     records a different resolution"
                ));
            }
        }
        Ok(Self { entries })
    }
}

/// One captured value. `value`, `captured-at`, and `from` are required, `stale` is optional,
/// and an unknown field is invalid.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct CachedVar {
    /// The captured value; a status capture is `"true"` or `"false"`.
    pub value: String,
    /// When the value was captured, as an RFC 3339 string.
    pub captured_at: Timestamp,
    /// Whether `vars refresh` marked the entry stale, whatever its age. Written only when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
    /// The [fingerprint](Provenance::fingerprint) of the resolved declaration that captured
    /// it. An entry serves the resolution with this fingerprint.
    pub from: Fingerprint,
}

/// A resolved declaration's value-determining fields: the resolved `command` and `capture`,
/// or the resolved `github-release` and `github-url`. The cache records only their
/// [fingerprint](Self::fingerprint), since a resolved field can hold what it read from a
/// variable or the environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Provenance {
    Command {
        command: CommandSpec,
        capture: CaptureMode,
    },
    Release {
        repository: String,
        host: String,
    },
}

impl Provenance {
    /// The SHA-256 of the fields as a sequence of strings, each its UTF-8 byte length as a
    /// little-endian `u64` followed by its bytes: `command`, the capture mode, then `shell` and
    /// the command line or `args` and each argument; or `github-release`, the repository, and
    /// the host.
    pub fn fingerprint(&self) -> Fingerprint {
        let mut hasher = Sha256::new();
        let mut field = |text: &str| {
            hasher.update((text.len() as u64).to_le_bytes());
            hasher.update(text.as_bytes());
        };
        match self {
            Self::Command { command, capture } => {
                field("command");
                field(match capture {
                    CaptureMode::Stdout => "stdout",
                    CaptureMode::Status => "status",
                });
                match command {
                    CommandSpec::Shell(line) => {
                        field("shell");
                        field(line);
                    }
                    CommandSpec::Args(args) => {
                        field("args");
                        args.iter().for_each(|arg| field(arg));
                    }
                }
            }
            Self::Release { repository, host } => {
                field("github-release");
                field(repository);
                field(host);
            }
        }
        let digest = hasher.finalize();
        Fingerprint(digest.iter().map(|byte| format!("{byte:02x}")).collect())
    }
}

/// A [provenance fingerprint](Provenance::fingerprint), written as 64 lowercase hexadecimal
/// digits.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct Fingerprint(String);

impl TryFrom<String> for Fingerprint {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let digits = text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        if text.len() == 64 && digits {
            Ok(Self(text))
        } else {
            Err("`from` must be a fingerprint: 64 lowercase hexadecimal digits")
        }
    }
}

impl From<Fingerprint> for String {
    fn from(fingerprint: Fingerprint) -> Self {
        fingerprint.0
    }
}

impl DynamicVarCache {
    /// The document's file name; [`MachineRoots`](crate::location::MachineRoots)
    /// decides its directory.
    pub const FILE_NAME: &'static str = "dynamic-vars.toml";

    /// Load the cache, treating a missing file as an empty one. A malformed one
    /// fails and is left alone.
    pub fn load(path: &Path) -> Result<Self, Error> {
        tomlfile::read_or_default(path)
    }

    /// Rewrite the cache with at most [`KEPT_PER_KEY`] entries under each key, the newest, as a
    /// [private](tomlfile::write_private_text) document, since a captured value can be a
    /// credential. The cache in memory keeps every entry.
    pub fn save(&self, path: &Path) -> Result<(), Error> {
        let text = self.render().map_err(|source| Error::Serialize {
            path: path.to_path_buf(),
            source,
        })?;
        tomlfile::write_private_text(path, &text)
    }

    /// The document: one `[[key]]` table per kept entry, oldest first under each key.
    fn render(&self) -> Result<String, toml::ser::Error> {
        let mut document = String::new();
        for (key, entries) in &self.entries {
            let mut kept: Vec<&CachedVar> = entries.iter().collect();
            kept.sort_by_key(|entry| entry.captured_at);
            for entry in &kept[kept.len().saturating_sub(KEPT_PER_KEY)..] {
                if !document.is_empty() {
                    document.push('\n');
                }
                document.push_str(&toml::to_string(&BTreeMap::from([(key, [entry])]))?);
            }
        }
        Ok(document)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"
[[fzf_tag]]
value = "v0.75.0"
captured-at = "2026-11-20T12:00:00Z"
from = "47e5688ba9efa1df733f8bd3e498204a6a9e4d2d9670c063bfa306340a8e5030"

[[work_email]]
value = "me@work.com"
captured-at = "2026-06-19T12:00:00Z"
from = "92555eefc8364efa63808168ba96750b5177792bff58e5944a0e6a399c9a9dcc"

[[work_email]]
value = "me@home.org"
captured-at = "2026-06-20T12:00:00Z"
from = "70174e79429a8183b6ef2d157a4c97698bf209254e3c02e7d28206a07580939e"

[["remote:core.has_op"]]
value = "true"
captured-at = "2026-06-19T12:00:00Z"
from = "08668dd4ffb24bf0effb2104ca4327e55e14f0341067e566cfe61c78678873e6"
"#;

    const AT: &str = "captured-at = '2026-06-19T12:00:00Z'";
    /// The fingerprint of `command = "true"` capturing stdout.
    const FROM: &str = "from = '52552f5a3fc7d8183d8c375f011d68e2285c3ccc70f8cbc94fb2f2fce34d4b05'";

    fn parse(document: &str) -> Result<DynamicVarCache, toml::de::Error> {
        toml::from_str(document)
    }

    fn command(command: CommandSpec, capture: CaptureMode) -> Fingerprint {
        Provenance::Command { command, capture }.fingerprint()
    }

    fn shell(line: &str) -> Fingerprint {
        command(CommandSpec::Shell(line.to_owned()), CaptureMode::Stdout)
    }

    fn args(args: &[&str]) -> Fingerprint {
        command(
            CommandSpec::Args(args.iter().map(|arg| (*arg).to_owned()).collect()),
            CaptureMode::Stdout,
        )
    }

    #[test]
    fn a_key_holds_one_entry_per_resolution_and_leaf_and_remote_keys_share_the_document() {
        let cache = parse(EXAMPLE).expect("parse");
        let mail = &cache.entries["work_email"];
        assert_eq!(mail.len(), 2);
        assert_eq!(mail[0].value, "me@work.com");
        assert_eq!(
            mail[0].captured_at,
            "2026-06-19T12:00:00Z".parse::<Timestamp>().expect("valid")
        );
        assert_eq!(
            mail[0].from,
            args(&["git", "-C", "/home/me/work", "config", "user.email"])
        );
        assert_eq!(
            mail[1].from,
            args(&["git", "-C", "/home/me/dotfiles", "config", "user.email"])
        );
        assert_eq!(cache.entries["remote:core.has_op"][0].value, "true");
        assert_eq!(
            cache.entries["remote:core.has_op"][0].from,
            command(
                CommandSpec::Shell("command -v op >/dev/null".to_owned()),
                CaptureMode::Status
            )
        );
        assert_eq!(
            cache.entries["fzf_tag"][0].from,
            Provenance::Release {
                repository: "junegunn/fzf".to_owned(),
                host: "https://github.com".to_owned(),
            }
            .fingerprint()
        );
    }

    #[test]
    fn a_fingerprint_tells_every_field_and_argument_boundary_apart() {
        let fingerprints = [
            shell("printf a b"),
            args(&["printf", "a", "b"]),
            args(&["printf", "a b"]),
            args(&["printf a", "b"]),
            command(
                CommandSpec::Shell("printf a b".to_owned()),
                CaptureMode::Status,
            ),
            Provenance::Release {
                repository: "o/r".to_owned(),
                host: "https://github.com".to_owned(),
            }
            .fingerprint(),
            Provenance::Release {
                repository: "o/rh".to_owned(),
                host: "ttps://github.com".to_owned(),
            }
            .fingerprint(),
        ];
        for (at, fingerprint) in fingerprints.iter().enumerate() {
            assert!(!fingerprints[..at].contains(fingerprint), "{fingerprint:?}");
        }
    }

    #[test]
    fn from_is_64_lowercase_hexadecimal_digits() {
        let digest = "52552f5a3fc7d8183d8c375f011d68e2285c3ccc70f8cbc94fb2f2fce34d4b05";
        for from in [
            "{ command = 'true', capture = 'stdout' }".to_owned(),
            format!("'{}'", digest.to_uppercase()),
            format!("'{}'", &digest[1..]),
            format!("'{digest}0'"),
            format!("'{}g'", &digest[1..]),
        ] {
            let error = parse(&format!("[[a]]\nvalue = 'x'\n{AT}\nfrom = {from}\n"))
                .expect_err("not a fingerprint");
            assert!(
                error.to_string().contains("`from` must be a fingerprint")
                    || error.to_string().contains("invalid type"),
                "{from}: {error}"
            );
        }
    }

    #[test]
    fn value_captured_at_and_from_are_required_and_no_others_are_allowed() {
        for (document, missing) in [
            (format!("[[a]]\nvalue = 'x'\n{FROM}\n"), "captured-at"),
            (format!("[[a]]\n{AT}\n{FROM}\n"), "value"),
            (format!("[[a]]\nvalue = 'x'\n{AT}\n"), "from"),
        ] {
            let error = parse(&document).expect_err("a missing field");
            assert!(
                error
                    .to_string()
                    .contains(&format!("missing field `{missing}`")),
                "{error}"
            );
        }
        let error = parse(&format!("[[a]]\nvalue = 'x'\n{AT}\n{FROM}\nttl = '1h'\n"))
            .expect_err("closed record");
        assert!(error.to_string().contains("unknown field `ttl`"), "{error}");
    }

    #[test]
    fn two_entries_for_one_resolution_are_malformed() {
        let entry = format!("[[a]]\nvalue = 'x'\n{AT}\n{FROM}\n");
        let error = parse(&format!("{entry}{entry}")).expect_err("a repeated resolution");
        assert!(
            error
                .to_string()
                .contains("`a` holds two entries with the same `from`"),
            "{error}"
        );
        let other = format!(
            "[[a]]\nvalue = 'y'\n{AT}\n\
             from = '44dfce0f92cb1314b0de842e9b7d6a69208e3f48bd52ea6f2aa1740621909573'\n"
        );
        assert!(parse(&format!("{entry}{other}")).is_ok());
    }

    #[test]
    fn one_table_per_key_is_malformed() {
        let error =
            parse(&format!("[a]\nvalue = 'x'\n{AT}\n{FROM}\n")).expect_err("the old format");
        assert!(error.to_string().contains("invalid type"), "{error}");
    }

    #[test]
    fn a_timestamp_is_an_rfc_3339_string() {
        let error = parse(&format!(
            "[[a]]\nvalue = 'x'\ncaptured-at = 'yesterday'\n{FROM}\n"
        ))
        .expect_err("not a timestamp");
        assert!(error.to_string().contains("line 3"), "{error}");
        // TOML's native datetime is not the format's spelling.
        assert!(
            parse(&format!(
                "[[a]]\nvalue = 'x'\ncaptured-at = 2026-06-19T12:00:00Z\n{FROM}\n"
            ))
            .is_err()
        );
    }

    #[test]
    fn a_remote_key_stays_one_quoted_key_and_round_trips() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(DynamicVarCache::FILE_NAME);
        let cache = parse(EXAMPLE).expect("parse");
        let document = cache.render().expect("serialize");
        assert!(
            document.contains("[[\"remote:core.has_op\"]]"),
            "{document}"
        );
        assert_eq!(document.matches("[[work_email]]").count(), 2, "{document}");
        assert!(
            document.contains(
                "from = \"92555eefc8364efa63808168ba96750b5177792bff58e5944a0e6a399c9a9dcc\""
            ),
            "{document}"
        );
        assert!(
            document.contains("captured-at = \"2026-06-19T12:00:00Z\""),
            "{document}"
        );
        cache.save(&path).expect("save");
        assert_eq!(DynamicVarCache::load(&path).expect("load"), cache);
    }

    #[test]
    fn a_key_keeps_its_eight_newest_entries_when_written() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(DynamicVarCache::FILE_NAME);
        let start: Timestamp = "2026-06-19T12:00:00Z".parse().expect("valid");
        // Captured out of order: the oldest is in the middle.
        let entries: Vec<CachedVar> = [3, 7, 0, 5, 1, 8, 2, 6, 4]
            .into_iter()
            .map(|hour: i64| CachedVar {
                value: format!("v{hour}"),
                captured_at: start + jiff::SignedDuration::from_hours(hour),
                stale: false,
                from: shell(&format!("printf v{hour}")),
            })
            .collect();
        let cache = DynamicVarCache {
            entries: BTreeMap::from([("tag".to_owned(), entries)]),
        };
        cache.save(&path).expect("save");
        let loaded = DynamicVarCache::load(&path).expect("load");
        let values: Vec<&str> = loaded.entries["tag"]
            .iter()
            .map(|entry| entry.value.as_str())
            .collect();
        assert_eq!(values, ["v1", "v2", "v3", "v4", "v5", "v6", "v7", "v8"]);
        assert_eq!(cache.entries["tag"].len(), 9, "memory keeps every entry");
    }

    #[test]
    fn a_mark_is_per_entry_round_trips_and_is_omitted_when_unset() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(DynamicVarCache::FILE_NAME);
        let mut cache = parse(EXAMPLE).expect("parse");
        assert!(cache.entries.values().flatten().all(|entry| !entry.stale));
        assert!(!cache.render().expect("serialize").contains("stale"));
        cache.entries.get_mut("work_email").expect("present")[0].stale = true;
        let document = cache.render().expect("serialize");
        assert_eq!(document.matches("stale = true").count(), 1, "{document}");
        assert!(!document.contains("stale = false"), "{document}");
        cache.save(&path).expect("save");
        let loaded = DynamicVarCache::load(&path).expect("load");
        assert_eq!(loaded, cache);
        assert!(loaded.entries["work_email"][0].stale);
        assert!(!loaded.entries["work_email"][1].stale);
    }

    #[test]
    fn a_mark_is_a_boolean() {
        let explicit = parse(&format!(
            "[[a]]\nvalue = 'x'\n{AT}\n{FROM}\nstale = false\n"
        ))
        .expect("an explicit false");
        assert!(!explicit.entries["a"][0].stale);
        let error = parse(&format!(
            "[[a]]\nvalue = 'x'\n{AT}\nstale = 'yes'\n{FROM}\n"
        ))
        .expect_err("not a boolean");
        assert!(error.to_string().contains("line 4"), "{error}");
    }

    #[test]
    fn every_key_is_a_leaf_name_or_a_remote_one() {
        for key in [
            "typo.name",
            "remote:core",
            "remote:core.",
            "remote:.x",
            "1up",
            "remote:core.has-op",
        ] {
            let error = parse(&format!("[[\"{key}\"]]\nvalue = 'x'\n{AT}\n{FROM}\n"))
                .expect_err("not a cache key");
            assert!(
                error
                    .to_string()
                    .contains(&format!("`{key}` is not a cache key")),
                "{key}: {error}"
            );
        }
        for key in parse(EXAMPLE).expect("parse").entries.keys() {
            assert_eq!(
                DynamicVarKey::from_cache_key(key)
                    .expect("a cache key")
                    .cache_key(),
                *key
            );
        }
    }

    #[test]
    fn a_missing_cache_is_an_empty_one() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert_eq!(
            DynamicVarCache::load(&dir.path().join(DynamicVarCache::FILE_NAME))
                .expect("absent is empty"),
            DynamicVarCache::default()
        );
    }
}
