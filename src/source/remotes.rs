//! Evaluate remote conditions and materialize Git repositories, files, and archives. Sync
//! processes all admitted remotes, including unreferenced ones; apply commands use existing
//! materializations.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::Error;
use crate::filesystem::install;
use crate::filesystem::paths::{self, RepositoryRoot};
use crate::filesystem::replace::ConflictResolver;
use crate::filesystem::tomlfile;
use crate::manifest::check::ValueRule;
use crate::manifest::condition::{Bindings, Exclusion};
use crate::manifest::entry_filter::{EntryFilter, ExecutableFilter, GlobFilter};
use crate::manifest::item::ItemId;
use crate::manifest::remote::{ArchiveRemote, FileRemote, Remote};
use crate::manifest::template::{EnvAccess, Resolver, TemplateString};
use crate::output::Verb;
use crate::source::archive;
use crate::source::fetch;
use crate::source::git;

/// The tool-owned directory inside the leaf repository that every
/// materialization sits under.
pub(crate) const DIRECTORY: &str = "remotes";

/// Warning suffix for a remote whose condition cannot be evaluated.
const NOT_MATERIALIZED: &str = "it is not materialized";

/// The suffix naming a fetched materialization's stamp, beside it.
const STAMP_SUFFIX: &str = ".batfiles-source";

/// Return `remotes/<id>` under the anchored leaf root `repository`.
pub(crate) fn materialization(repository: &Path, id: &ItemId) -> PathBuf {
    repository.join(DIRECTORY).join(id.as_str())
}

/// Evaluate declared remote conditions without I/O.
/// Returns excluded remotes and their reasons, even when an old tree exists.
/// Used by sync and apply commands to prevent reads from excluded remotes.
pub(crate) fn excluded(
    remotes: &BTreeMap<ItemId, Remote>,
    bindings: &Bindings<'_>,
) -> BTreeMap<ItemId, Exclusion> {
    let mut excluded = BTreeMap::new();
    for (id, remote) in remotes {
        let Some(gate) = remote.gate() else {
            continue;
        };
        if let Some(exclusion) = gate.exclusion(bindings, Some(NOT_MATERIALIZED)) {
            excluded.insert(id.clone(), exclusion);
        }
    }
    excluded
}

/// Materialize admitted remotes in ID order. Update Git clones; fetch missing or changed
/// file/archive declarations, or all of them when `refetch` is set, current or not.
///
/// Report the remotes in `excluded` without reading their trees or evaluating their templates.
/// An admitted remote's templates resolve against the leaf's `bindings`. Materializations go under
/// the leaf root `repository`; `tool_owned` refuses an unmanaged node at one, and carries the
/// run's mode and reporter. Dry runs report intent without Git or downloads. Stop on the first
/// failure.
///
/// Call `changed` with each remote that changed, as soon as it has: fetched or refetched, cloned,
/// or moved to a different commit.
pub(crate) fn materialize(
    remotes: &BTreeMap<ItemId, Remote>,
    bindings: &Bindings<'_>,
    excluded: &BTreeMap<ItemId, Exclusion>,
    repository: &RepositoryRoot,
    tool_owned: &ConflictResolver<'_>,
    refetch: bool,
    mut changed: impl FnMut(&ItemId),
) -> Result<(), Error> {
    let reporter = tool_owned.reporter();
    for (id, remote) in remotes {
        let heading = format!("remote {id}");
        if let Some(exclusion) = excluded.get(id) {
            exclusion.report_heading(reporter, &heading);
            continue;
        }
        reporter.detail(1, &heading);
        let fields = Resolver::new(&heading, bindings, EnvAccess::Allowed);
        let dest = materialization(repository.path(), id);
        let moved = match remote {
            Remote::Git(remote) => {
                let url = fields.field("url", &remote.url, ValueRule::GitSource)?;
                let git_ref = fields.optional("ref", remote.git_ref.as_ref(), ValueRule::GitRef)?;
                let moved =
                    git::clone_or_update(&url, &dest, git_ref.as_deref(), repository, tool_owned)?;
                // A successful Git materialization invalidates any earlier file/archive stamp.
                if tool_owned.mode().writes() {
                    tomlfile::remove(&stamp_path(&dest))?;
                }
                moved
            }
            Remote::File(remote) => fetch(
                id,
                Stamp::file(remote, url(id, remote.url.as_ref())?, &fields)?,
                None,
                None,
                &dest,
                refetch,
                tool_owned,
            )?,
            Remote::Archive(remote) => {
                let filter = EntryFilter::new(remote.include.as_ref(), remote.exclude.as_ref());
                let executable = ExecutableFilter::new(remote.executable.as_ref());
                let wanted = Stamp::archive(remote, url(id, remote.url.as_ref())?, &fields)?;
                fetch(id, wanted, filter, executable, &dest, refetch, tool_owned)?
            }
        };
        if moved {
            changed(id);
        }
    }
    Ok(())
}

/// A file or archive remote's `url`, which validation guarantees unless it names a `release`.
fn url<'a>(id: &ItemId, url: Option<&'a TemplateString>) -> Result<&'a TemplateString, Error> {
    url.ok_or_else(|| Error::ReleaseSourceUnbuilt { remote: id.clone() })
}

/// Fetch a file or archive unless its stamp matches `wanted` and `refetch` is false. Refuse
/// occupied destinations without a matching ownership stamp. Return whether it fetched.
fn fetch(
    id: &ItemId,
    wanted: Stamp,
    mut filter: Option<EntryFilter<'_>>,
    mut executable: Option<ExecutableFilter<'_>>,
    dest: &Path,
    refetch: bool,
    tool_owned: &ConflictResolver<'_>,
) -> Result<bool, Error> {
    let stamp = stamp_path(dest);
    let found = FilesystemEntryKind::at(dest)?;
    let recorded = read_stamp(&stamp)?;
    let (mode, reporter) = (tool_owned.mode(), tool_owned.reporter());

    let replacing = match decide(found.as_ref(), recorded.as_ref(), &wanted, refetch) {
        Plan::Unchanged => {
            reporter.detail(1, &format!("unchanged {}", dest.display()));
            return Ok(false);
        }
        Plan::Refuse(found) => {
            return Err(Error::MaterializationNotFetched {
                remote: id.clone(),
                path: dest.to_path_buf(),
                found,
            });
        }
        Plan::Fetch => false,
        Plan::Replace => true,
    };

    let url = wanted.url();
    let mut extracted = false;
    match &wanted {
        Stamp::File {
            sha256,
            executable,
            decompress,
            ..
        } => install::rebuild_file(dest, tool_owned, |file, at| {
            let source = fetch::FileSource {
                url,
                sha256: sha256.as_deref(),
                executable: *executable,
                decompress: *decompress,
            };
            fetch::fetch_file(&source, file, at, dest, reporter)
        })?,
        Stamp::Archive {
            sha256,
            archive_root,
            ..
        } => install::rebuild_directory(dest, tool_owned, |staging| {
            install::with_scratch(dest, reporter, |scratch| {
                let at = scratch.path().to_path_buf();
                fetch::download(url, sha256.as_deref(), scratch, &at)?;
                extracted = true;
                archive::extract(
                    scratch.file(),
                    staging,
                    archive_root.as_deref(),
                    filter.as_mut(),
                    executable.as_mut(),
                    url,
                )
            })
        })?,
    }
    if mode.writes() {
        tomlfile::write(&stamp, &wanted).map_err(|error| Error::StampNotWritten {
            remote: id.clone(),
            path: dest.to_path_buf(),
            source: Box::new(error),
        })?;
    }

    let verb = match (&wanted, replacing) {
        (_, true) => Verb::Refetch,
        (Stamp::File { .. }, false) => Verb::Fetch,
        (Stamp::Archive { .. }, false) => Verb::Extract,
    };
    reporter.info(&format!(
        "{} {} from {url}",
        verb.for_mode(mode),
        dest.display()
    ));
    if extracted {
        if let Some(filter) = &filter {
            filter.report_unmatched(url, reporter);
        }
        if let Some(executable) = &executable {
            executable.report_unmatched(url, reporter);
        }
    }
    Ok(true)
}

/// Return the stamp path beside a materialization.
fn stamp_path(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(STAMP_SUFFIX);
    dest.with_file_name(name)
}

/// The stamp at `path`, or `None` where there is none or it is not one this
/// build wrote. Any other failure to read it is an error.
fn read_stamp(path: &Path) -> Result<Option<Stamp>, Error> {
    match tomlfile::read(path) {
        Ok(stamp) => Ok(Some(stamp)),
        Err(error) if error.is_not_found() => Ok(None),
        Err(Error::Parse { .. }) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The declaration a file or archive materialization was fetched from, written
/// beside it once it is in place. A materialization whose stamp matches the
/// manifest is current; one with no stamp is not batfiles' to replace.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "kebab-case",
    deny_unknown_fields
)]
enum Stamp {
    File {
        url: String,
        sha256: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        executable: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        decompress: bool,
    },
    Archive {
        url: String,
        sha256: Option<String>,
        archive_root: Option<String>,
        include: Option<Vec<String>>,
        exclude: Option<Vec<String>>,
        executable: Option<Vec<String>>,
    },
}

impl Stamp {
    /// Create a file-remote stamp fetched from `url`, with its templates resolved by `fields`
    /// and a lowercase digest.
    fn file(
        remote: &FileRemote,
        url: &TemplateString,
        fields: &Resolver<'_, '_>,
    ) -> Result<Self, Error> {
        Ok(Self::File {
            url: fields.field("url", url, ValueRule::Url)?.into_owned(),
            sha256: digest(fields.optional("sha256", remote.sha256.as_ref(), ValueRule::Digest)?),
            executable: remote.executable,
            decompress: remote.decompress,
        })
    }

    /// Create an archive-remote stamp fetched from `url`, with its templates resolved by
    /// `fields` and a lowercase digest.
    fn archive(
        remote: &ArchiveRemote,
        url: &TemplateString,
        fields: &Resolver<'_, '_>,
    ) -> Result<Self, Error> {
        Ok(Self::Archive {
            url: fields.field("url", url, ValueRule::Url)?.into_owned(),
            sha256: digest(fields.optional("sha256", remote.sha256.as_ref(), ValueRule::Digest)?),
            archive_root: remote.archive_root.clone(),
            include: patterns_as_written(remote.include.as_ref()),
            exclude: patterns_as_written(remote.exclude.as_ref()),
            executable: patterns_as_written(remote.executable.as_ref()),
        })
    }

    fn url(&self) -> &str {
        match self {
            Self::File { url, .. } | Self::Archive { url, .. } => url,
        }
    }

    /// Whether `found` is the kind of node a materialization of this type is.
    fn describes(&self, found: &FilesystemEntryKind) -> bool {
        matches!(
            (self, found),
            (Self::File { .. }, FilesystemEntryKind::File)
                | (Self::Archive { .. }, FilesystemEntryKind::Directory)
        )
    }
}

/// A declared filter's patterns as a stamp records them: a list, however the manifest
/// spelled it.
fn patterns_as_written(filter: Option<&GlobFilter>) -> Option<Vec<String>> {
    filter.map(|filter| {
        filter
            .as_slice()
            .iter()
            .map(|pattern| pattern.as_str().to_owned())
            .collect()
    })
}

/// Whether a flag is unset, and so left out of a stamp.
fn is_false(flag: &bool) -> bool {
    !flag
}

/// A resolved digest as a stamp records it.
fn digest(sha256: Option<Cow<'_, str>>) -> Option<String> {
    sha256.map(|sha256| sha256.to_ascii_lowercase())
}

/// What is at a materialization's path, where something is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FilesystemEntryKind {
    File,
    Directory,
    Symlink,
    Other,
}

impl FilesystemEntryKind {
    /// Inspect the node kind at `dest` without following its final symlink.
    fn at(dest: &Path) -> Result<Option<Self>, Error> {
        Ok(paths::symlink_metadata_if_present(dest)?.map(|node| {
            if node.is_symlink() {
                Self::Symlink
            } else if node.is_file() {
                Self::File
            } else if node.is_dir() {
                Self::Directory
            } else {
                Self::Other
            }
        }))
    }
}

impl fmt::Display for FilesystemEntryKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::File => "a regular file",
            Self::Directory => "a directory",
            Self::Symlink => "a symlink",
            Self::Other => "neither a regular file nor a directory",
        })
    }
}

/// What to do about one file or archive remote.
#[derive(Debug, PartialEq, Eq)]
enum Plan {
    /// Nothing is there: fetch it.
    Fetch,
    /// There as declared.
    Unchanged,
    /// An earlier fetch of another declaration: fetch again and replace it.
    Replace,
    /// Something no stamp claims, which is not batfiles' to replace.
    Refuse(FilesystemEntryKind),
}

/// Decide from what is at the materialization's path and the stamp beside it.
/// Only a node of the kind its stamp records is batfiles' own, and `refetch`
/// replaces one that is current.
fn decide(
    found: Option<&FilesystemEntryKind>,
    recorded: Option<&Stamp>,
    wanted: &Stamp,
    refetch: bool,
) -> Plan {
    let Some(found) = found else {
        return Plan::Fetch;
    };
    match recorded {
        Some(recorded) if recorded.describes(found) => {
            if recorded == wanted && !refetch {
                Plan::Unchanged
            } else {
                Plan::Replace
            }
        }
        _ => Plan::Refuse(*found),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Environment;
    use crate::manifest::condition::HostNamespaces;
    use crate::vars::name::VarName;
    use crate::vars::scope::{VarScope, VarValue};

    /// Resolve `remote`'s stamp with `version` declared as `1.2`.
    fn resolved<T>(
        remote: T,
        stamp: impl Fn(T, &Resolver<'_, '_>) -> Result<Stamp, Error>,
    ) -> Stamp {
        let version = VarName::try_from("version".to_owned()).expect("valid name");
        let host =
            HostNamespaces::capture(&Environment::from_pairs(std::iter::empty::<(&str, &str)>()));
        let scope = VarScope::layered(
            BTreeMap::from([(version, VarValue::Static("1.2".to_owned()))]),
            BTreeMap::new(),
            BTreeMap::new(),
            &[],
            &host,
        )
        .expect("literal values prime");
        let bindings = Bindings::new(&scope, &host);
        let fields = Resolver::new("remote core", &bindings, EnvAccess::Allowed);
        stamp(remote, &fields).expect("the remote's templates resolve")
    }

    fn file_stamp(remote: &FileRemote) -> Stamp {
        resolved(remote, |remote, fields| {
            Stamp::file(remote, remote.url.as_ref().expect("a url"), fields)
        })
    }

    fn archive_stamp(remote: &ArchiveRemote) -> Stamp {
        resolved(remote, |remote, fields| {
            Stamp::archive(remote, remote.url.as_ref().expect("a url"), fields)
        })
    }

    #[test]
    fn a_stamp_records_the_url_its_template_resolved_to() {
        let remote: FileRemote =
            toml::from_str("url = \"https://e.example/${version}/a\"\n").expect("a remote");
        assert_eq!(file_stamp(&remote), file("https://e.example/1.2/a"));
    }

    fn file(url: &str) -> Stamp {
        Stamp::File {
            url: url.to_owned(),
            sha256: None,
            executable: false,
            decompress: false,
        }
    }

    fn archive(url: &str) -> Stamp {
        Stamp::Archive {
            url: url.to_owned(),
            sha256: None,
            archive_root: Some("*".to_owned()),
            include: None,
            exclude: None,
            executable: None,
        }
    }

    #[test]
    fn nothing_there_is_fetched_whatever_a_stamp_says() {
        let wanted = file("https://e.example/a");
        assert_eq!(decide(None, None, &wanted, false), Plan::Fetch);
        assert_eq!(
            decide(None, Some(&archive("x")), &wanted, false),
            Plan::Fetch
        );
    }

    #[test]
    fn a_stamped_materialization_is_current_or_replaced() {
        let wanted = file("https://e.example/a");
        assert_eq!(
            decide(
                Some(&FilesystemEntryKind::File),
                Some(&wanted),
                &wanted,
                false
            ),
            Plan::Unchanged
        );
        assert_eq!(
            decide(
                Some(&FilesystemEntryKind::File),
                Some(&file("https://e.example/old")),
                &wanted,
                false
            ),
            Plan::Replace
        );
        // An archive fetched under the same ID before the record became a file.
        assert_eq!(
            decide(
                Some(&FilesystemEntryKind::Directory),
                Some(&archive("x")),
                &wanted,
                false
            ),
            Plan::Replace
        );
    }

    #[test]
    fn a_refresh_replaces_a_current_materialization_and_nothing_else() {
        let wanted = file("https://e.example/a");
        assert_eq!(
            decide(
                Some(&FilesystemEntryKind::File),
                Some(&wanted),
                &wanted,
                true
            ),
            Plan::Replace
        );
        assert_eq!(decide(None, None, &wanted, true), Plan::Fetch);
        assert_eq!(
            decide(Some(&FilesystemEntryKind::File), None, &wanted, true),
            Plan::Refuse(FilesystemEntryKind::File),
            "a refresh is no licence to replace what batfiles did not fetch"
        );
    }

    #[test]
    fn what_no_stamp_claims_is_refused() {
        let wanted = archive("https://e.example/a.tar.gz");
        // A clone left by a Git remote declared under the same ID.
        assert_eq!(
            decide(Some(&FilesystemEntryKind::Directory), None, &wanted, false),
            Plan::Refuse(FilesystemEntryKind::Directory)
        );
        // A stamp beside a node of the other kind claims nothing either.
        assert_eq!(
            decide(
                Some(&FilesystemEntryKind::Directory),
                Some(&file("x")),
                &wanted,
                false
            ),
            Plan::Refuse(FilesystemEntryKind::Directory)
        );
        assert_eq!(
            decide(
                Some(&FilesystemEntryKind::Symlink),
                Some(&wanted),
                &wanted,
                false
            ),
            Plan::Refuse(FilesystemEntryKind::Symlink)
        );
    }

    #[test]
    fn a_stamp_records_a_digest_however_the_manifest_capitalized_it() {
        let remote: FileRemote =
            toml::from_str("url = \"https://e.example/a\"\nsha256 = \"ABC\"\nwhen = \"work\"\n")
                .expect("a well-formed remote");
        assert_eq!(
            file_stamp(&remote),
            Stamp::File {
                url: "https://e.example/a".to_owned(),
                sha256: Some("abc".to_owned()),
                executable: false,
                decompress: false,
            }
        );
    }

    #[test]
    fn an_executable_file_is_stamped_so_and_an_ordinary_one_says_nothing() {
        let executable: FileRemote =
            toml::from_str("url = \"https://e.example/a\"\nexecutable = true\n")
                .expect("a well-formed remote");
        let stamp = file_stamp(&executable);
        assert_ne!(stamp, file("https://e.example/a"));
        let written = toml::to_string(&stamp).expect("a stamp");
        assert!(written.contains("executable = true"), "{written}");
        assert_eq!(
            toml::from_str::<Stamp>(&written).expect("it reads back"),
            stamp
        );
        let ordinary = toml::to_string(&file("https://e.example/a")).expect("a stamp");
        assert!(!ordinary.contains("executable"), "{ordinary}");
    }

    #[test]
    fn a_stamp_records_filters_as_lists_however_the_manifest_spelled_them() {
        let one: ArchiveRemote =
            toml::from_str("url = \"https://e.example/a.tar.gz\"\ninclude = \"bin\"\n")
                .expect("a well-formed remote");
        let listed: ArchiveRemote =
            toml::from_str("url = \"https://e.example/a.tar.gz\"\ninclude = [\"bin\"]\n")
                .expect("a well-formed remote");
        assert_eq!(archive_stamp(&one), archive_stamp(&listed));
        assert_ne!(archive_stamp(&one), archive("https://e.example/a.tar.gz"));
    }

    #[test]
    fn a_stamp_without_filters_does_not_mention_them() {
        let written = toml::to_string(&archive("https://e.example/a.tar.gz")).expect("a stamp");
        assert!(!written.contains("include"), "{written}");
        assert!(!written.contains("exclude"), "{written}");
        assert!(!written.contains("executable"), "{written}");
    }

    #[test]
    fn marking_files_executable_is_part_of_what_an_archive_was_fetched_from() {
        let marking: ArchiveRemote = toml::from_str(
            "url = \"https://e.example/a.tar.gz\"\narchive-root = \"*\"\nexecutable = \"bin\"\n",
        )
        .expect("a well-formed remote");
        assert_ne!(
            archive_stamp(&marking),
            archive("https://e.example/a.tar.gz")
        );
        let earlier =
            "type = \"archive\"\nurl = \"https://e.example/a.tar.gz\"\narchive-root = \"*\"\n";
        assert_eq!(
            toml::from_str::<Stamp>(earlier).expect("a stamp from before `executable`"),
            archive("https://e.example/a.tar.gz")
        );
    }

    #[test]
    fn a_stamp_reads_back_as_it_was_written() {
        let stamp = Stamp::Archive {
            url: "https://e.example/a.tar.gz".to_owned(),
            sha256: None,
            archive_root: Some("*".to_owned()),
            include: Some(vec!["bin/*".to_owned()]),
            exclude: Some(vec![]),
            executable: Some(vec!["bin".to_owned()]),
        };
        let written = toml::to_string(&stamp).expect("a stamp serializes");
        assert!(written.contains("archive-root = \"*\""), "{written}");
        assert_eq!(
            toml::from_str::<Stamp>(&written).expect("it reads back"),
            stamp
        );
    }
}
