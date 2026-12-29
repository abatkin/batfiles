//! Evaluate remote conditions and materialize Git repositories, files, and archives. Sync
//! processes all admitted remotes, including unreferenced ones; apply commands use existing
//! materializations.

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::fmt;
use std::io::Write;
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
use crate::manifest::release;
use crate::manifest::remote::{ArchiveRemote, FileRemote, Remote};
use crate::manifest::template::{EnvAccess, Resolver, TemplateString};
use crate::output::Verb;
use crate::source::archive;
use crate::source::fetch;
use crate::source::forge::Client;
use crate::source::git;
use crate::source::release::cache::Pending;
use crate::source::release::resolve::ResolvedRelease;
use crate::source::release::select::Consumes;
use crate::source::release::{ReleaseSource, Verified, verify};

mod releases;

use self::releases::ReleaseStamp;
pub(crate) use self::releases::Releases;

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
/// run's mode and reporter. A release source resolves through `releases`, asking its forge again
/// when `refetch` is set. Dry runs resolve releases and report intent without Git or downloads.
/// Stop on the first failure and save the cache even then. Keep a remote's previous entries
/// if materialization fails or a dry run previews a replacement for a matching installation.
///
/// Call `changed` with each remote that changed, as soon as it has: fetched or refetched, cloned,
/// or moved to a different commit.
#[expect(clippy::too_many_arguments, reason = "one call, from `RunContext`")]
pub(crate) fn materialize(
    remotes: &BTreeMap<ItemId, Remote>,
    bindings: &Bindings<'_>,
    excluded: &BTreeMap<ItemId, Exclusion>,
    repository: &RepositoryRoot,
    tool_owned: &ConflictResolver<'_>,
    releases: &mut Releases<'_>,
    refetch: bool,
    mut changed: impl FnMut(&ItemId),
) -> Result<(), Error> {
    let mut each = || -> Result<(), Error> {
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
            let client = OnceCell::new();
            let fetching = Fetching {
                id,
                dest: &dest,
                refetch,
                tool_owned,
            };
            let moved = match remote {
                Remote::Git(remote) => {
                    let url = fields.field("url", &remote.url, ValueRule::GitSource)?;
                    let git_ref =
                        fields.optional("ref", remote.git_ref.as_ref(), ValueRule::GitRef)?;
                    let moved = git::clone_or_update(
                        &url,
                        &dest,
                        git_ref.as_deref(),
                        repository,
                        tool_owned,
                    )?;
                    // A successful Git materialization invalidates any earlier file/archive stamp.
                    if tool_owned.mode().writes() {
                        tomlfile::remove(&stamp_path(&dest))?;
                    }
                    moved
                }
                Remote::File(remote) => {
                    let sha256 = digest(&fields, remote.sha256.as_ref())?;
                    let consumes = if remote.decompress {
                        Consumes::Compressed
                    } else {
                        Consumes::File
                    };
                    let declared = Declared {
                        url: remote.url.as_ref(),
                        release: remote.release.as_ref(),
                        sha256: sha256.as_deref(),
                        consumes,
                    };
                    let (url, origin, pending) =
                        source(declared, &fields, releases, &client, &fetching)?;
                    let wanted = Stamp::file(remote, url, sha256, origin.stamp());
                    fetch(&fetching, wanted, &origin, releases, pending, None, None)?
                }
                Remote::Archive(remote) => {
                    let sha256 = digest(&fields, remote.sha256.as_ref())?;
                    let declared = Declared {
                        url: remote.url.as_ref(),
                        release: remote.release.as_ref(),
                        sha256: sha256.as_deref(),
                        consumes: Consumes::Archive,
                    };
                    let (url, origin, pending) =
                        source(declared, &fields, releases, &client, &fetching)?;
                    let wanted = Stamp::archive(remote, url, sha256, origin.stamp());
                    let filter = EntryFilter::new(remote.include.as_ref(), remote.exclude.as_ref());
                    let executable = ExecutableFilter::new(remote.executable.as_ref());
                    fetch(
                        &fetching, wanted, &origin, releases, pending, filter, executable,
                    )?
                }
            };
            if moved {
                changed(id);
            }
        }
        Ok(())
    };
    let materialized = each();
    releases.save(tool_owned.reporter());
    materialized
}

/// One file or archive remote being materialized at `dest`.
struct Fetching<'a> {
    id: &'a ItemId,
    dest: &'a Path,
    refetch: bool,
    tool_owned: &'a ConflictResolver<'a>,
}

/// Where a file or archive remote declares its bytes come from: exactly one of `url` and
/// `release`, as validation guarantees, pinned by its resolved `sha256`, for a remote that
/// installs what `consumes` says.
struct Declared<'a> {
    url: Option<&'a TemplateString>,
    release: Option<&'a release::Release>,
    sha256: Option<&'a str>,
    consumes: Consumes,
}

/// A file or archive remote's source, as `declared`: its `url`, resolved by `fields`, or its
/// release, resolved through `releases`, its forge asked through `client`.
fn source<'a>(
    declared: Declared<'_>,
    fields: &Resolver<'_, '_>,
    releases: &mut Releases<'_>,
    client: &'a OnceCell<Client>,
    fetching: &Fetching<'_>,
) -> Result<(Option<String>, Origin<'a>, Option<Pending>), Error> {
    let Declared {
        url,
        release,
        sha256,
        consumes,
    } = declared;
    if let Some(url) = url {
        let url = fields.field("url", url, ValueRule::Url)?.into_owned();
        return Ok((
            Some(url.clone()),
            Origin::Url {
                url,
                sha256: sha256.map(str::to_owned),
            },
            None,
        ));
    }
    let release = release.expect("validation requires a url or a release");
    let source = ReleaseSource::new(release, sha256, releases.forges(), fields)?;
    let (resolved, pending) = releases.resolve(
        fetching.id,
        &source,
        consumes,
        fetching.refetch,
        fetching.tool_owned.reporter(),
        || client.get_or_init(|| Client::new(&source.forge, &source.repository)),
    )?;
    Ok((
        None,
        Origin::Release {
            source: Box::new(source),
            resolved: Box::new(resolved),
            client,
        },
        pending,
    ))
}

/// Where a file or archive remote's bytes come from.
enum Origin<'a> {
    /// A URL, whose bytes must have `sha256` if it is set.
    Url { url: String, sha256: Option<String> },
    /// The payload `source` resolved to, verified as the source's policy requires, asked for
    /// through the forge's client, made when first needed.
    Release {
        source: Box<ReleaseSource>,
        resolved: Box<ResolvedRelease>,
        client: &'a OnceCell<Client>,
    },
}

impl Origin<'_> {
    /// What a report or diagnostic names the bytes by: the URL, or the release asset.
    fn label(&self) -> &str {
        match self {
            Self::Url { url, .. } => url,
            Self::Release { resolved, .. } => &resolved.payload.locator.label,
        }
    }

    /// The release part of the stamp, not yet installed; none for a URL.
    fn stamp(&self) -> Option<ReleaseStamp> {
        match self {
            Self::Url { .. } => None,
            Self::Release {
                source, resolved, ..
            } => Some(ReleaseStamp::new(source, &resolved.payload.asset)),
        }
    }

    /// Transfer the bytes into `into`, the file at `at`, and verify them: against `sha256` for
    /// a URL, which gives no record; and for a release, against every claim its policy
    /// gathers, giving what verified them. A failure may leave partial content in `into`.
    fn transfer(&self, into: &mut dyn Write, at: &Path) -> Result<Option<Verified>, Error> {
        match self {
            Self::Url { url, sha256 } => {
                fetch::download(url, sha256.as_deref(), into, at).map(|()| None)
            }
            Self::Release {
                source,
                resolved,
                client,
            } => {
                let client = client.get_or_init(|| Client::new(&source.forge, &source.repository));
                let expected = verify::expected(client, source, resolved)?;
                verify::transfer(client, expected, into, at).map(Some)
            }
        }
    }
}

/// Fetch a file or archive from `origin` unless its stamp matches `wanted` and `refetch` is
/// false. Refuse occupied destinations without a matching ownership stamp. Return whether
/// a fetch was made or proposed.
///
/// Accept `pending` into `releases` after confirming the installation is unchanged or
/// writing the new stamp. Accept a preview unless it proposes a replacement and the
/// previous entry for the same lookup still matches the installed node and stamp under
/// the current declaration. Any error drops `pending`.
///
/// Once the new content is complete and verified, and before it is published, the earlier stamp
/// is removed, so that no stamp ever describes bytes it was not written for. When publication
/// fails, the earlier stamp is put back only if the earlier materialization is known to be back in
/// place. The stamp for the new content is written once it is in place.
fn fetch(
    fetching: &Fetching<'_>,
    mut wanted: Stamp,
    origin: &Origin<'_>,
    releases: &mut Releases<'_>,
    mut pending: Option<Pending>,
    mut filter: Option<EntryFilter<'_>>,
    mut executable: Option<ExecutableFilter<'_>>,
) -> Result<bool, Error> {
    let Fetching {
        id,
        dest,
        refetch,
        tool_owned,
    } = *fetching;
    let stamp = stamp_path(dest);
    let found = FilesystemEntryKind::at(dest)?;
    let recorded = read_stamp(&stamp)?;
    let (mode, reporter) = (tool_owned.mode(), tool_owned.reporter());

    let replacing = match decide(found.as_ref(), recorded.as_ref(), &wanted, refetch) {
        Plan::Unchanged => {
            reporter.detail(1, &format!("unchanged {}", dest.display()));
            if let Some(update) = pending {
                releases.accept(update);
            }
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

    let label = origin.label();
    let mut extracted = false;
    let mut verified = None;
    let mut unstamped = false;
    let mut unstamp = || {
        tomlfile::remove(&stamp)?;
        unstamped = true;
        Ok(())
    };
    let built = match &wanted {
        Stamp::File {
            executable,
            decompress,
            ..
        } => install::rebuild_file(dest, tool_owned, |file, at| {
            let landing = fetch::Landing {
                label,
                executable: *executable,
                decompress: *decompress,
            };
            verified = fetch::land_file(&landing, file, at, dest, reporter, |sink, at| {
                origin.transfer(sink, at)
            })?;
            unstamp()
        }),
        Stamp::Archive { archive_root, .. } => {
            install::rebuild_directory(dest, tool_owned, |staging| {
                install::with_scratch(dest, reporter, |scratch| {
                    let at = scratch.path().to_path_buf();
                    verified = origin.transfer(scratch, &at)?;
                    extracted = true;
                    archive::extract(
                        scratch.file(),
                        staging,
                        archive_root.as_deref(),
                        filter.as_mut(),
                        executable.as_mut(),
                        label,
                    )
                })?;
                unstamp()
            })
        }
    };
    if let Err(install::Unpublished { error, kept }) = built {
        // Publication failed after the stamp was removed. The earlier materialization, if it is
        // back in place, is what the earlier stamp describes; anything else at `dest` is not.
        if unstamped
            && kept
            && let Some(recorded) = &recorded
        {
            let _ = tomlfile::write(&stamp, recorded);
        }
        return Err(*error);
    }
    if mode.writes() {
        if let (Some(verified), Some(release)) = (&verified, wanted.release_mut()) {
            release.installed(verified);
        }
        tomlfile::write(&stamp, &wanted).map_err(|error| Error::StampNotWritten {
            remote: id.clone(),
            path: dest.to_path_buf(),
            stamp: stamp.clone(),
            source: Box::new(error),
        })?;
    } else if replacing
        && let Some(update) = &pending
        && let Origin::Release { source, .. } = origin
        && let Some(payload) = releases.previous_payload(update)
        && let Some(release) = wanted.release_mut()
    {
        // Only keep a fallback that would leave this installation unchanged offline.
        *release = ReleaseStamp::new(source, &payload);
        if recorded.as_ref() == Some(&wanted) {
            pending = None;
        }
    }
    if let Some(update) = pending {
        releases.accept(update);
    }

    let verb = match (&wanted, replacing) {
        (_, true) => Verb::Refetch,
        (Stamp::File { .. }, false) => Verb::Fetch,
        (Stamp::Archive { .. }, false) => Verb::Extract,
    };
    reporter.info(&format!(
        "{} {} from {label}",
        verb.for_mode(mode),
        dest.display()
    ));
    if extracted {
        if let Some(filter) = &filter {
            filter.report_unmatched(label, reporter);
        }
        if let Some(executable) = &executable {
            executable.report_unmatched(label, reporter);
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

/// The stamp at `path`, or `None` where there is none, it is not one this build wrote, or it
/// records a release with nothing that verified it. Any other failure to read it is an error.
fn read_stamp(path: &Path) -> Result<Option<Stamp>, Error> {
    match tomlfile::read::<Stamp>(path) {
        Ok(stamp) => Ok(stamp.claims().then_some(stamp)),
        Err(error) if error.is_not_found() => Ok(None),
        Err(Error::Parse { .. }) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The declaration a file or archive materialization was fetched from, written
/// beside it once it is in place. A materialization whose stamp matches the
/// manifest is current; one with no stamp is not batfiles' to replace. A release
/// source has no `url` and records its resolution and verification in `release`.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "kebab-case",
    deny_unknown_fields
)]
enum Stamp {
    File {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        sha256: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        executable: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        decompress: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        release: Option<ReleaseStamp>,
    },
    Archive {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        sha256: Option<String>,
        archive_root: Option<String>,
        include: Option<Vec<String>>,
        exclude: Option<Vec<String>>,
        executable: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        release: Option<ReleaseStamp>,
    },
}

impl Stamp {
    /// The stamp of a file remote fetched from `url` or `release`, with its resolved `sha256`.
    fn file(
        remote: &FileRemote,
        url: Option<String>,
        sha256: Option<String>,
        release: Option<ReleaseStamp>,
    ) -> Self {
        Self::File {
            url,
            sha256,
            executable: remote.executable,
            decompress: remote.decompress,
            release,
        }
    }

    /// The stamp of an archive remote fetched from `url` or `release`, with its resolved
    /// `sha256`.
    fn archive(
        remote: &ArchiveRemote,
        url: Option<String>,
        sha256: Option<String>,
        release: Option<ReleaseStamp>,
    ) -> Self {
        Self::Archive {
            url,
            sha256,
            archive_root: remote.archive_root.clone(),
            include: patterns_as_written(remote.include.as_ref()),
            exclude: patterns_as_written(remote.exclude.as_ref()),
            executable: patterns_as_written(remote.executable.as_ref()),
            release,
        }
    }

    fn release(&self) -> Option<&ReleaseStamp> {
        match self {
            Self::File { release, .. } | Self::Archive { release, .. } => release.as_ref(),
        }
    }

    fn release_mut(&mut self) -> Option<&mut ReleaseStamp> {
        match self {
            Self::File { release, .. } | Self::Archive { release, .. } => release.as_mut(),
        }
    }

    /// Whether it can claim a materialization: it names exactly one of a URL and a release,
    /// and a release's records what verified it.
    fn claims(&self) -> bool {
        let url = match self {
            Self::File { url, .. } | Self::Archive { url, .. } => url.is_some(),
        };
        match self.release() {
            Some(release) => !url && release.is_installed(),
            None => url,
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

/// A remote's `sha256`, resolved by `fields` and lowercased, as a stamp records it.
fn digest(
    fields: &Resolver<'_, '_>,
    sha256: Option<&TemplateString>,
) -> Result<Option<String>, Error> {
    Ok(fields
        .optional("sha256", sha256, ValueRule::Digest)?
        .map(|sha256| sha256.to_ascii_lowercase()))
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
    use crate::vars::data::ScopeData;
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
            crate::vars::scope::ManifestVars::leaf(BTreeMap::from([(
                version,
                VarValue::Static("1.2".to_owned()),
            )])),
            BTreeMap::new(),
            BTreeMap::new(),
            &[],
            ScopeData::default(),
            &host,
        )
        .expect("literal values prime");
        let bindings = Bindings::new(&scope, &host);
        let fields = Resolver::new("remote core", &bindings, EnvAccess::Allowed);
        stamp(remote, &fields).expect("the remote's templates resolve")
    }

    /// The `url` of `remote`, resolved by `fields`.
    fn url(url: Option<&TemplateString>, fields: &Resolver<'_, '_>) -> Option<String> {
        let url = url.expect("a url");
        Some(
            fields
                .field("url", url, ValueRule::Url)
                .expect("a URL")
                .into_owned(),
        )
    }

    fn file_stamp(remote: &FileRemote) -> Stamp {
        resolved(remote, |remote, fields| {
            let sha256 = digest(fields, remote.sha256.as_ref())?;
            Ok(Stamp::file(
                remote,
                url(remote.url.as_ref(), fields),
                sha256,
                None,
            ))
        })
    }

    fn archive_stamp(remote: &ArchiveRemote) -> Stamp {
        resolved(remote, |remote, fields| {
            let sha256 = digest(fields, remote.sha256.as_ref())?;
            Ok(Stamp::archive(
                remote,
                url(remote.url.as_ref(), fields),
                sha256,
                None,
            ))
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
            url: Some(url.to_owned()),
            sha256: None,
            executable: false,
            decompress: false,
            release: None,
        }
    }

    fn archive(url: &str) -> Stamp {
        Stamp::Archive {
            url: Some(url.to_owned()),
            sha256: None,
            archive_root: Some("*".to_owned()),
            include: None,
            exclude: None,
            executable: None,
            release: None,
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
                url: Some("https://e.example/a".to_owned()),
                sha256: Some("abc".to_owned()),
                executable: false,
                decompress: false,
                release: None,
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
    fn a_release_stamp_claims_a_materialization_only_with_what_verified_it() {
        let stamp = |verified: &str| {
            toml::from_str::<Stamp>(&format!(
                "type = \"file\"\n\
                 [release]\nforge = \"github\"\napi = \"https://api.github.com\"\n\
                 origin = \"https://github.com\"\nrepository = \"owner/tool\"\n\
                 verify = \"digest\"\n\
                 [release.payload]\nrepository-id = 42\nrepository = \"owner/tool\"\n\
                 release-id = 7\ntag = \"v1.0\"\nid = 101\nname = \"tool\"\n{verified}"
            ))
            .expect("a release stamp")
        };
        let verified = stamp(
            "[release.verified]\nsize = 4\ndigests = [\"sha256:88d4266fd4e6338d13b845fcf289579d209c897823b9217da3e161936f031589\"]\n\
             [[release.verified.evidence]]\nkind = \"forge-digest\"\n",
        );
        assert!(verified.claims());
        let unverified = stamp("");
        assert!(!unverified.claims());
        assert_eq!(
            verified, unverified,
            "what verified the bytes is not part of what was asked for"
        );
        let written = toml::to_string(&verified).expect("a stamp");
        assert_eq!(
            toml::from_str::<Stamp>(&written).expect("it reads back"),
            verified
        );
        assert!(written.contains("kind = \"forge-digest\""), "{written}");
    }

    #[test]
    fn a_stamp_reads_back_as_it_was_written() {
        let stamp = Stamp::Archive {
            url: Some("https://e.example/a.tar.gz".to_owned()),
            sha256: None,
            archive_root: Some("*".to_owned()),
            include: Some(vec!["bin/*".to_owned()]),
            exclude: Some(vec![]),
            executable: Some(vec!["bin".to_owned()]),
            release: None,
        };
        let written = toml::to_string(&stamp).expect("a stamp serializes");
        assert!(written.contains("archive-root = \"*\""), "{written}");
        assert_eq!(
            toml::from_str::<Stamp>(&written).expect("it reads back"),
            stamp
        );
    }
}
