//! Stage and publish seed content, refresh it, and rebuild tool-owned content,
//! without exposing partial installations. Temporary paths are created
//! exclusively and cleanup only removes owned paths.

use std::fs;
use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};

use crate::error::Error;
use crate::filesystem::directory;
use crate::filesystem::mode::RunMode;
use crate::filesystem::paths::{self, ExistingNode, Occupancy, RepositoryRoot};
use crate::filesystem::replace::{self, ConflictDecision, ConflictResolver, ExistingContent};
use crate::output::{Reporter, Verb};

/// Whether seed content is a file or directory.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ContentKind {
    File,
    Directory,
}

/// A seed's reporting fields and optional source-containment constraint.
pub(crate) struct SeedDescription<'a> {
    /// Verb used to report the installation.
    pub verb: Verb,

    /// Where the content comes from, as the report writes it — a repository
    /// path or a URL.
    pub origin: String,

    /// Optional local source. A directory source must not contain the destination, and no
    /// source may be inside a destination that refresh replaces.
    pub source: Option<&'a Path>,
}

/// What seeding needs from the run: the conflict policy, mode, and reporter for a destination
/// in the way, the repository whose links count as managed, and whether an occupied destination
/// is compared with the seed and reinstalled where it differs.
pub(crate) struct Seeding<'a> {
    pub resolver: ConflictResolver<'a>,
    pub repository: &'a RepositoryRoot,
    pub refresh_content: bool,
}

/// What seeding one destination came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SeedOutcome {
    /// The seed was installed or replaced, or in a dry run would be.
    Installed,
    /// The destination was compared with the seed and already held it.
    Matched,
    /// The destination, or a conflict in the way of its parents, was left as it was, without
    /// being compared or despite differing.
    Kept,
}

/// Seed a file using `fill`, which receives the open staging file and its path for diagnostics.
/// Call `fill` only in perform mode. On error, do not publish and attempt staging cleanup.
pub(crate) fn seed_file(
    seed: SeedDescription<'_>,
    dest: &Path,
    seeding: &Seeding<'_>,
    fill: impl FnOnce(fs::File, &Path) -> Result<(), Error>,
) -> Result<SeedOutcome, Error> {
    seed_content(
        seed,
        ContentKind::File,
        dest,
        seeding,
        create_private_file,
        fill,
    )
}

/// Seed a directory using `fill`, which receives the staging directory path. Call `fill` only
/// in perform mode. On error, do not publish and attempt staging cleanup.
pub(crate) fn seed_directory(
    seed: SeedDescription<'_>,
    dest: &Path,
    seeding: &Seeding<'_>,
    fill: impl FnOnce(&Path) -> Result<(), Error>,
) -> Result<SeedOutcome, Error> {
    seed_content(
        seed,
        ContentKind::Directory,
        dest,
        seeding,
        create_private_directory,
        |(), staging| fill(staging),
    )
}

/// Build and publish a seed, keeping occupied destinations unless content refresh is enabled.
/// Check source containment and create missing parents before staging. `make` creates the
/// staging node and `fill` populates it. Dry runs report intent without creating content or
/// parents.
fn seed_content<T>(
    seed: SeedDescription<'_>,
    kind: ContentKind,
    dest: &Path,
    seeding: &Seeding<'_>,
    make: impl FnOnce(&Path) -> io::Result<T>,
    fill: impl FnOnce(T, &Path) -> Result<(), Error>,
) -> Result<SeedOutcome, Error> {
    let resolver = &seeding.resolver;
    let (mode, reporter) = (resolver.mode(), resolver.reporter());
    let was = paths::node_type(dest)?;
    let found = match eligible(dest, seeding)? {
        Eligible::Kept => return Ok(SeedOutcome::Kept),
        Eligible::Vacant => None,
        Eligible::Occupied(existing) => Some(existing),
    };
    if let (Some(source), ContentKind::Directory) = (seed.source, kind) {
        paths::refuse_destination_inside_source(source, dest)?;
    }
    let verb = match found {
        Some(existing) => {
            if let Some(source) = seed.source {
                paths::refuse_setting_aside_a_source(source, dest)?;
            }
            let outcome = refresh_seed(kind, dest, existing, was, resolver, make, fill)?;
            if outcome != SeedOutcome::Installed {
                return Ok(outcome);
            }
            Verb::Refresh
        }
        None => {
            if !directory::create_parents(dest, resolver)? {
                return Ok(SeedOutcome::Kept);
            }
            if mode.writes() && !build_and_publish(kind, dest, reporter, make, fill)? {
                report_kept(dest, mode, reporter);
                return Ok(SeedOutcome::Kept);
            }
            seed.verb
        }
    };
    reporter.info(&format!(
        "{} {} from {}",
        verb.for_mode(mode),
        dest.display(),
        seed.origin
    ));
    Ok(SeedOutcome::Installed)
}

/// Seed a file with the text `render` returns, which is asked for only where the destination may
/// change, and in both run modes: nothing is created, moved, or asked about before the text is
/// complete, and a dry run compares it too. The text may be private, so none is written to disk
/// before a conflict in its way is resolved.
///
/// `permissions` are the file's Unix permission bits. Without them, a file that replaces a regular
/// one takes its bits, though never setuid, setgid, or sticky, and any other gets those the umask
/// gives a new file. They count as part of the content compared, and have no effect on Windows.
pub(crate) fn seed_text(
    seed: SeedDescription<'_>,
    dest: &Path,
    permissions: Option<u32>,
    seeding: &Seeding<'_>,
    render: impl FnOnce() -> Result<String, Error>,
) -> Result<SeedOutcome, Error> {
    let resolver = &seeding.resolver;
    let (mode, reporter) = (resolver.mode(), resolver.reporter());
    let was = paths::node_type(dest)?;
    let existing = match eligible(dest, seeding)? {
        Eligible::Kept => return Ok(SeedOutcome::Kept),
        Eligible::Vacant => None,
        Eligible::Occupied(existing) => Some(existing),
    };
    if let Some(source) = seed.source {
        paths::refuse_same_file(source, dest)?;
        paths::refuse_destination_inside_source(source, dest)?;
        if existing.is_some() {
            paths::refuse_setting_aside_a_source(source, dest)?;
        }
    }
    let text = render()?;

    let replaced = match existing {
        Some(OccupiedDestination::Unmanaged(ExistingNode::File)) => {
            Some(fs::symlink_metadata(dest).map_err(Error::reading(dest))?)
        }
        _ => None,
    };
    // What is no longer a file is left for the installation to refuse: opening a FIFO would wait.
    if let Some(replaced) = &replaced
        && replaced.is_file()
        && permissions.is_none_or(|bits| has_permissions(replaced, bits))
        && replaced.len() == text.len() as u64
        && fs::read(dest).map_err(Error::reading(dest))? == text.as_bytes()
    {
        reporter.detail(1, &format!("unchanged {}", dest.display()));
        return Ok(SeedOutcome::Matched);
    }

    let verb = match existing {
        Some(_) => Verb::Refresh,
        None => seed.verb,
    };
    let replacing = match existing {
        Some(existing) => match approve(dest, existing, resolver)? {
            Some(keep) => Some(keep),
            None => return Ok(SeedOutcome::Kept),
        },
        None if directory::create_parents(dest, resolver)? => None,
        None => return Ok(SeedOutcome::Kept),
    };
    let permissions = match (permissions.and_then(permissions_of), replaced) {
        (Some(permissions), _) => TextPermissions::Exactly(permissions),
        (None, Some(_)) => TextPermissions::Inherited,
        (None, None) => TextPermissions::NewFile,
    };
    if !install_text(
        dest,
        &text,
        permissions,
        replacing,
        was,
        resolver,
        || Ok(()),
    )? {
        return Ok(SeedOutcome::Kept);
    }
    reporter.info(&format!(
        "{} {} from {}",
        verb.for_mode(mode),
        dest.display(),
        seed.origin
    ));
    Ok(SeedOutcome::Installed)
}

/// Edit the regular file at `dest`, or create it. `edit` receives the file's bytes, or `None`
/// where nothing is there, and returns its new text, or `None` if there is nothing to change. It
/// is called in both run modes, before anything is created, moved, or asked about, but not where
/// the conflict policy keeps every occupied destination.
///
/// An edited file keeps its permission bits, though never setuid, setgid, or sticky, and a
/// created one gets those the umask gives a new file. A symlink, directory, or other node at
/// `dest` is an error, and so is a file that changed after `edit` read it; both are left alone.
pub(crate) fn edit_text(
    dest: &Path,
    seeding: &Seeding<'_>,
    edit: impl FnOnce(Option<&[u8]>) -> Result<Option<String>, Error>,
) -> Result<SeedOutcome, Error> {
    let resolver = &seeding.resolver;
    let (mode, reporter) = (resolver.mode(), resolver.reporter());
    let was = paths::node_type(dest)?;
    let occupancy = Occupancy::at(dest, seeding.repository)?;
    if !matches!(occupancy, Occupancy::Vacant) && resolver.conflicts().skips() {
        report_kept(dest, mode, reporter);
        return Ok(SeedOutcome::Kept);
    }
    let path = dest.to_path_buf();
    let occupied = match occupancy {
        Occupancy::Vacant => false,
        Occupancy::Unmanaged(ExistingNode::File) => true,
        Occupancy::Unmanaged(ExistingNode::Link { written, .. })
        | Occupancy::Replaceable { written, .. } => {
            return Err(Error::EditsSymlink { path, written });
        }
        Occupancy::Unmanaged(found) => return Err(Error::NotEditable { path, found }),
    };
    let read = || fs::read(dest).map_err(Error::reading(dest));
    let original = match occupied {
        true => Some(read()?),
        false => None,
    };

    let Some(text) = edit(original.as_deref())? else {
        reporter.detail(1, &format!("unchanged {}", dest.display()));
        return Ok(SeedOutcome::Matched);
    };

    let found = OccupiedDestination::Unmanaged(ExistingNode::File);
    let replacing = match occupied {
        true => match approve(dest, found, resolver)? {
            Some(keep) => Some(keep),
            None => return Ok(SeedOutcome::Kept),
        },
        false if directory::create_parents(dest, resolver)? => None,
        false => return Ok(SeedOutcome::Kept),
    };
    let permissions = match occupied {
        true => TextPermissions::Inherited,
        false => TextPermissions::NewFile,
    };
    let unchanged = || {
        let Some(original) = original else {
            return Ok(());
        };
        // Opening a FIFO would wait for a writer.
        let node = paths::symlink_metadata_if_present(dest)?;
        if node.is_some_and(|node| node.is_file()) && read()? == original {
            return Ok(());
        }
        Err(Error::ChangedWhileEditing { path })
    };
    if !install_text(
        dest,
        &text,
        permissions,
        replacing,
        was,
        resolver,
        unchanged,
    )? {
        return Ok(SeedOutcome::Kept);
    }
    let verb = match replacing {
        Some(_) => Verb::Edit,
        None => Verb::Create,
    };
    reporter.info(&format!("{} {}", verb.for_mode(mode), dest.display()));
    Ok(SeedOutcome::Installed)
}

/// Which permissions a text file is installed with.
enum TextPermissions {
    Exactly(fs::Permissions),
    /// The ordinary ones of the regular file it replaces, as they are just before that.
    Inherited,
    /// Those the umask gives a new file.
    NewFile,
}

/// Stage `text` privately and publish it at `dest`, in place of what is there where the conflict
/// policy settled on `replacing` it, if that is still the kind of node it `was`. `ready` runs once
/// the file is staged, and only then does the file get its `permissions`. If any of these fails,
/// `dest` is left alone. Returns false, already reported, if a node appeared at a vacant `dest`. A
/// dry run writes nothing and reports the replacement.
fn install_text(
    dest: &Path,
    text: &str,
    permissions: TextPermissions,
    replacing: Option<ExistingContent>,
    was: Option<fs::FileType>,
    resolver: &ConflictResolver<'_>,
    ready: impl FnOnce() -> Result<(), Error>,
) -> Result<bool, Error> {
    let (mode, reporter) = (resolver.mode(), resolver.reporter());
    if !mode.writes() {
        if let Some(keep) = replacing {
            resolver.replace(dest, was, keep, || Ok(()))?;
        }
        return Ok(true);
    }
    let is_new = matches!(permissions, TextPermissions::NewFile);
    let make = |staging: &Path| {
        let new_file = match is_new {
            true => new_file_permissions(staging)?,
            false => None,
        };
        Ok((create_private_file(staging)?, new_file))
    };
    let installed = with_staging(
        dest,
        ContentKind::File,
        reporter,
        make,
        |(mut file, new_file), staging| {
            file.write_all(text.as_bytes())
                .map_err(Error::writing(staging))?;
            ready()?;
            let permissions = match permissions {
                TextPermissions::Exactly(permissions) => Some(permissions),
                TextPermissions::Inherited => {
                    Some(paths::inherited_permissions(dest).map_err(Error::writing(dest))?)
                }
                TextPermissions::NewFile => new_file,
            };
            if let Some(permissions) = permissions {
                file.set_permissions(permissions)
                    .map_err(Error::writing(staging))?;
            }
            drop(file);
            match replacing {
                Some(keep) => resolver
                    .replace(dest, was, keep, || {
                        publish_vacated(staging, ContentKind::File, dest)
                    })
                    .map(|()| true),
                None => publish(staging, ContentKind::File, dest),
            }
        },
    )?;
    if !installed {
        report_kept(dest, mode, reporter);
    }
    Ok(installed)
}

/// The permissions these Unix bits name.
#[cfg(unix)]
fn permissions_of(bits: u32) -> Option<fs::Permissions> {
    use std::os::unix::fs::PermissionsExt as _;

    Some(fs::Permissions::from_mode(bits))
}

/// Unix permission bits do not apply on this platform.
#[cfg(not(unix))]
fn permissions_of(_bits: u32) -> Option<fs::Permissions> {
    None
}

/// The permissions the umask, or a default access list, gives a new file beside the destination.
/// Creates and removes an empty one at `staging`, failing if that path is occupied: the umask
/// cannot be read without changing it for the whole process.
#[cfg(unix)]
fn new_file_permissions(staging: &Path) -> io::Result<Option<fs::Permissions>> {
    let probe = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(staging)?;
    let given = probe.metadata().map(|probe| probe.permissions());
    fs::remove_file(staging)?;
    given.map(Some)
}

/// `None`: a staged file already has the permissions this platform gives a new one.
#[cfg(not(unix))]
fn new_file_permissions(_staging: &Path) -> io::Result<Option<fs::Permissions>> {
    Ok(None)
}

/// Whether a file has exactly these Unix permission bits, and no setuid, setgid, or sticky bit.
#[cfg(unix)]
fn has_permissions(file: &fs::Metadata, bits: u32) -> bool {
    use std::os::unix::fs::PermissionsExt as _;

    file.permissions().mode() & 0o7777 == bits
}

/// Unix permission bits do not apply on this platform, so a file never lacks them.
#[cfg(not(unix))]
fn has_permissions(_file: &fs::Metadata, _bits: u32) -> bool {
    true
}

/// What seeding may do at a destination.
enum Eligible {
    /// Install there: nothing is in the way.
    Vacant,
    /// Compare what is there with the seed, and replace it if it differs.
    Occupied(OccupiedDestination),
    /// Nothing: what is there is kept, whatever the seed holds. Already reported.
    Kept,
}

/// What seeding `dest` may do there. An occupied destination is kept unless content refresh is
/// enabled and the conflict policy could replace it.
fn eligible(dest: &Path, seeding: &Seeding<'_>) -> Result<Eligible, Error> {
    let resolver = &seeding.resolver;
    let refreshing = seeding.refresh_content && !resolver.conflicts().skips();
    Ok(match Occupancy::at(dest, seeding.repository)? {
        Occupancy::Vacant => Eligible::Vacant,
        _ if !refreshing => {
            report_kept(dest, resolver.mode(), resolver.reporter());
            Eligible::Kept
        }
        Occupancy::Replaceable { .. } => Eligible::Occupied(OccupiedDestination::Replaceable),
        Occupancy::Unmanaged(found) => Eligible::Occupied(OccupiedDestination::Unmanaged(found)),
    })
}

/// What a refresh finds at an occupied seed destination.
enum OccupiedDestination {
    /// A symlink holding no content of its own, replaced without a backup.
    Replaceable,
    /// Anything else, settled under the run's conflict policy.
    Unmanaged(ExistingNode),
}

fn report_kept(dest: &Path, mode: RunMode, reporter: &Reporter) {
    reporter.detail(
        1,
        &format!("{} {}", Verb::Keep.for_mode(mode), dest.display()),
    );
}

/// Rebuild content and replace `dest` if it differs, unless the conflict policy keeps it.
/// Resolve conflicts only after the new content is complete. Dry runs build nothing and report
/// a possible replacement without comparing content.
fn refresh_seed<T>(
    kind: ContentKind,
    dest: &Path,
    existing: OccupiedDestination,
    was: Option<fs::FileType>,
    resolver: &ConflictResolver<'_>,
    make: impl FnOnce(&Path) -> io::Result<T>,
    fill: impl FnOnce(T, &Path) -> Result<(), Error>,
) -> Result<SeedOutcome, Error> {
    let (mode, reporter) = (resolver.mode(), resolver.reporter());
    let settled = |replaced| match replaced {
        true => SeedOutcome::Installed,
        false => SeedOutcome::Kept,
    };
    if !mode.writes() {
        return settle(dest, existing, was, resolver, || Ok(())).map(settled);
    }
    with_staging(dest, kind, reporter, make, |node, staging| {
        fill(node, staging)?;
        if let OccupiedDestination::Unmanaged(_) = existing
            && same_content(staging, dest)?
        {
            reporter.detail(1, &format!("unchanged {}", dest.display()));
            return Ok(SeedOutcome::Matched);
        }
        settle(dest, existing, was, resolver, || {
            publish_vacated(staging, kind, dest)
        })
        .map(settled)
    })
}

/// Settle what is at `dest` and, unless that was skipped, `install` in its
/// place. Returns true if the conflict policy allowed installation.
fn settle(
    dest: &Path,
    existing: OccupiedDestination,
    was: Option<fs::FileType>,
    resolver: &ConflictResolver<'_>,
    install: impl FnOnce() -> Result<(), Error>,
) -> Result<bool, Error> {
    let Some(keep) = approve(dest, existing, resolver)? else {
        return Ok(false);
    };
    resolver.replace(dest, was, keep, install)?;
    Ok(true)
}

/// Whether the conflict policy lets what is at `dest` be replaced, and what then becomes of it.
/// `None` keeps it, already reported. Asks where the policy does, and moves nothing.
fn approve(
    dest: &Path,
    existing: OccupiedDestination,
    resolver: &ConflictResolver<'_>,
) -> Result<Option<ExistingContent>, Error> {
    match existing {
        OccupiedDestination::Replaceable => Ok(Some(ExistingContent::Discard)),
        OccupiedDestination::Unmanaged(found) => match resolver.resolve(dest, &found)? {
            ConflictDecision::Refuse => Err(Error::DestinationExists {
                path: dest.to_path_buf(),
                found,
            }),
            ConflictDecision::Skip => Ok(None),
            ConflictDecision::Replace(keep) => Ok(Some(keep)),
        },
    }
}

/// Whether the node at `built` and the node at `existing` hold the same
/// content: the same kind, the same permissions, the same bytes or link
/// target, and for a directory the same children holding the same content.
/// Follows no symlink.
fn same_content(built: &Path, existing: &Path) -> Result<bool, Error> {
    let inspect = |path: &Path| fs::symlink_metadata(path).map_err(Error::reading(path));
    let (ours, theirs) = (inspect(built)?, inspect(existing)?);
    if ours.file_type() != theirs.file_type() {
        return Ok(false);
    }
    if ours.is_symlink() {
        let target = |path: &Path| fs::read_link(path).map_err(Error::reading(path));
        // Paths compare equal despite a trailing slash, which changes what a link resolves to.
        return Ok(target(built)?.as_os_str() == target(existing)?.as_os_str());
    }
    if ours.permissions() != theirs.permissions() {
        return Ok(false);
    }
    if ours.is_file() {
        return Ok(ours.len() == theirs.len() && same_bytes(built, existing)?);
    }
    if ours.is_dir() {
        let children = paths::children_of(built)?;
        if children != paths::children_of(existing)? {
            return Ok(false);
        }
        for child in children {
            if !same_content(&built.join(&child), &existing.join(&child))? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    Ok(false)
}

/// Whether two files of the same length hold the same bytes.
fn same_bytes(built: &Path, existing: &Path) -> Result<bool, Error> {
    let open = |path: &Path| {
        fs::File::open(path)
            .map(io::BufReader::new)
            .map_err(Error::reading(path))
    };
    let (mut ours, mut theirs) = (open(built)?, open(existing)?);
    let mut buffers = ([0_u8; 8192], [0_u8; 8192]);
    loop {
        let read = ours.read(&mut buffers.0).map_err(Error::reading(built))?;
        if read == 0 {
            return Ok(true);
        }
        theirs
            .read_exact(&mut buffers.1[..read])
            .map_err(Error::reading(existing))?;
        if buffers.0[..read] != buffers.1[..read] {
            return Ok(false);
        }
    }
}

/// Stage and replace a tool-owned file without a backup. The caller must establish ownership of
/// any existing destination. `fill` receives the private, open staging file and its path.
///
/// Create missing parents using `resolver`, which should refuse conflicts. Report only
/// parent-directory changes. Dry runs create nothing and never call `fill`.
pub(crate) fn rebuild_file(
    dest: &Path,
    resolver: &ConflictResolver<'_>,
    fill: impl FnOnce(fs::File, &Path) -> Result<(), Error>,
) -> Result<(), Unpublished> {
    rebuild(ContentKind::File, dest, resolver, create_private_file, fill)
}

/// [`rebuild_file`] for a directory: `fill` is handed the staging directory's
/// path, created private to this run.
pub(crate) fn rebuild_directory(
    dest: &Path,
    resolver: &ConflictResolver<'_>,
    fill: impl FnOnce(&Path) -> Result<(), Error>,
) -> Result<(), Unpublished> {
    rebuild(
        ContentKind::Directory,
        dest,
        resolver,
        create_private_directory,
        |(), staging| fill(staging),
    )
}

/// Why [`rebuild_file`] or [`rebuild_directory`] published nothing.
#[derive(Debug)]
pub(crate) struct Unpublished {
    pub error: Box<Error>,
    /// Whether the node at the destination when the rebuild began is known to be there still:
    /// `false` when there was none, or when it was set aside and could not be put back.
    pub kept: bool,
}

/// Build complete content at the staging path, then publish it at a vacant
/// `dest` or [swap] it for the node there. A failure before the swap
/// leaves `dest` as it was.
fn rebuild<T>(
    kind: ContentKind,
    dest: &Path,
    resolver: &ConflictResolver<'_>,
    make: impl FnOnce(&Path) -> io::Result<T>,
    fill: impl FnOnce(T, &Path) -> Result<(), Error>,
) -> Result<(), Unpublished> {
    let (mode, reporter) = (resolver.mode(), resolver.reporter());
    let lost = |error| Unpublished::new(error, false);
    let replacing = paths::occupied(dest).map_err(lost)?;
    if !replacing && !directory::create_parents(dest, resolver).map_err(lost)? {
        return Ok(());
    }
    if !mode.writes() {
        return Ok(());
    }
    let mut kept = replacing;
    with_staging(dest, kind, reporter, make, |node, staging| {
        fill(node, staging)?;
        if !replacing {
            return publish_vacated(staging, kind, dest);
        }
        swap(dest, reporter, || publish_vacated(staging, kind, dest)).map_err(|unpublished| {
            kept = unpublished.kept;
            *unpublished.error
        })
    })
    .map_err(|error| Unpublished::new(error, kept))
}

impl Unpublished {
    fn new(error: Error, kept: bool) -> Self {
        Self {
            error: Box::new(error),
            kept,
        }
    }
}

/// Replace `dest` with what `publish` puts at it once it is vacant, moving the existing node to
/// `<dest>.batfiles-old` first. That path must be vacant. Remove the old node after success;
/// attempt to restore it if publication fails. A failure also says whether the old node is at
/// `dest` again: it is not when it was set aside and something else took its place.
fn swap(
    dest: &Path,
    reporter: &Reporter,
    publish: impl FnOnce() -> Result<(), Error>,
) -> Result<(), Unpublished> {
    let untouched = |error| Unpublished::new(error, true);
    let aside = replace::vacant_discard_path(dest).map_err(untouched)?;
    replace::set_aside(dest, &aside).map_err(untouched)?;
    if let Err(error) = publish() {
        let (error, kept) = replace::put_back(dest, &aside, error);
        return Err(Unpublished::new(error, kept));
    }
    replace::remove_aside(&aside, reporter);
    Ok(())
}

/// Publish staged content at a destination the caller found or made vacant. Fail if the
/// pre-publication occupancy check finds a node there.
fn publish_vacated(staging: &Path, kind: ContentKind, dest: &Path) -> Result<(), Error> {
    if publish(staging, kind, dest)? {
        Ok(())
    } else {
        Err(Error::Write {
            path: dest.to_path_buf(),
            source: io::ErrorKind::AlreadyExists.into(),
        })
    }
}

/// Build content beside its destination and publish it when complete. Return `false` if
/// publication finds the destination occupied. Cleanup is best-effort and removes only staging
/// content created by this call.
fn build_and_publish<T>(
    kind: ContentKind,
    dest: &Path,
    reporter: &Reporter,
    make: impl FnOnce(&Path) -> io::Result<T>,
    fill: impl FnOnce(T, &Path) -> Result<(), Error>,
) -> Result<bool, Error> {
    with_staging(dest, kind, reporter, make, |node, staging| {
        fill(node, staging)?;
        publish(staging, kind, dest)
    })
}

/// Create a private staging node and clean it up after the callback returns, including on error.
fn with_staging<T, R>(
    dest: &Path,
    kind: ContentKind,
    reporter: &Reporter,
    make: impl FnOnce(&Path) -> io::Result<T>,
    work: impl FnOnce(T, &Path) -> Result<R, Error>,
) -> Result<R, Error> {
    let staging = staging_path(dest);
    let node = create_staging(&staging, make)?;
    let result = work(node, &staging);
    discard(&staging, kind, reporter);
    result
}

/// Create a private staging node using `make`. Fail if the path is already occupied.
fn create_staging<T>(
    staging: &Path,
    make: impl FnOnce(&Path) -> io::Result<T>,
) -> Result<T, Error> {
    make(staging).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            Error::StagingPathTaken {
                path: staging.to_path_buf(),
            }
        } else {
            Error::Write {
                path: staging.to_path_buf(),
                source: error,
            }
        }
    })
}

/// Create a staging file no one but its owner can read or write.
#[cfg(unix)]
fn create_private_file(staging: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;

    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(staging)
}

/// Create a staging directory no one but its owner can reach into.
#[cfg(unix)]
fn create_private_directory(staging: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;

    fs::DirBuilder::new().mode(0o700).create(staging)
}

/// Create a staging file exclusively, using platform-default permissions.
#[cfg(not(unix))]
fn create_private_file(staging: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(staging)
}

/// Create a staging directory exclusively, using platform-default permissions.
#[cfg(not(unix))]
fn create_private_directory(staging: &Path) -> io::Result<()> {
    fs::create_dir(staging)
}

/// Publish complete staged content; return false if the destination is occupied.
/// Files use a hard link where supported. The rename fallback and directory
/// publication have a race between the occupancy check and rename.
fn publish(staging: &Path, kind: ContentKind, dest: &Path) -> Result<bool, Error> {
    if let ContentKind::File = kind {
        match fs::hard_link(staging, dest) {
            Ok(()) => return Ok(true),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
            // Fall back to rename on filesystems without hard-link support.
            Err(_) => {}
        }
    }
    if paths::occupied(dest)? {
        return Ok(false);
    }
    fs::rename(staging, dest).map_err(Error::writing(dest))?;
    Ok(true)
}

/// Remove a staging node this run created, saying so if it cannot.
fn discard(staging: &Path, kind: ContentKind, reporter: &Reporter) {
    let removed = match kind {
        ContentKind::File => fs::remove_file(staging),
        ContentKind::Directory => replace::remove_tree(staging),
    };
    match removed {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => reporter.warn(&format!(
            "could not remove the incomplete work at {}: {error}",
            staging.display()
        )),
    }
}

/// Lend a callback an exclusively created scratch file beside `dest`.
/// Remove the scratch file on return, including failure, with best-effort cleanup.
pub(crate) fn with_scratch<T>(
    dest: &Path,
    reporter: &Reporter,
    work: impl FnOnce(&mut Scratch) -> Result<T, Error>,
) -> Result<T, Error> {
    let path = scratch_path(dest);
    let mut scratch = Scratch {
        file: create_staging(&path, create_private_file)?,
        path,
    };
    let done = work(&mut scratch);
    discard(&scratch.path, ContentKind::File, reporter);
    done
}

/// A scratch file this run created beside a destination.
pub(crate) struct Scratch {
    path: PathBuf,
    file: fs::File,
}

impl Scratch {
    /// The scratch file's path for diagnostics.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Borrow the open scratch file. Reads share its cursor with writes.
    pub fn file(&self) -> &fs::File {
        &self.file
    }
}

impl io::Write for Scratch {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.file.write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Where a copy is built while it is still incomplete.
fn staging_path(dest: &Path) -> PathBuf {
    paths::beside(dest, ".batfiles-incomplete")
}

/// Where content that has to arrive whole is downloaded to.
fn scratch_path(dest: &Path) -> PathBuf {
    paths::beside(dest, ".batfiles-download")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file at `dest` holding `original`, a staged replacement beside it, and the reporter.
    fn swapping(dir: &Path) -> (PathBuf, PathBuf, Reporter) {
        let dest = dir.join("tool");
        fs::write(&dest, "original").expect("the original");
        let staging = dir.join("staging");
        fs::write(&staging, "new").expect("the replacement");
        (dest, staging, Reporter::new(false))
    }

    #[cfg(unix)]
    fn mode_of(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;

        fs::metadata(path).expect("a node").permissions().mode() & 0o777
    }

    #[cfg(unix)]
    #[test]
    fn staged_content_is_private_while_it_is_built() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (dest, reporter) = (dir.path().join("seed"), Reporter::new(false));

        let tree = with_staging(
            &dest,
            ContentKind::Directory,
            &reporter,
            create_private_directory,
            |(), staging| Ok(mode_of(staging)),
        );
        assert_eq!(tree.expect("a staged directory"), 0o700);
        let file = with_staging(
            &dest,
            ContentKind::File,
            &reporter,
            create_private_file,
            |_, staging| Ok(mode_of(staging)),
        );
        assert_eq!(file.expect("a staged file"), 0o600);
    }

    #[test]
    fn a_swap_that_cannot_publish_puts_the_original_back_and_says_so() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (dest, _, reporter) = swapping(dir.path());

        let failed = swap(&dest, &reporter, || {
            Err(Error::Write {
                path: dest.clone(),
                source: io::ErrorKind::Other.into(),
            })
        });
        let Err(Unpublished { error, kept }) = failed else {
            panic!("expected a failure");
        };
        assert!(matches!(*error, Error::Write { .. }), "{error:?}");
        assert!(kept, "the original is back");
        assert_eq!(fs::read_to_string(&dest).expect("restored"), "original");
    }

    #[test]
    fn a_node_arriving_while_the_original_is_aside_is_not_taken_for_it() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (dest, staging, reporter) = swapping(dir.path());

        let failed = swap(&dest, &reporter, || {
            fs::write(&dest, "arrived").expect("another writer");
            publish_vacated(&staging, ContentKind::File, &dest)
        });
        let Err(Unpublished { error, kept }) = failed else {
            panic!("expected a failure");
        };
        let Error::SetAside { aside, .. } = *error else {
            panic!("expected the error to name where the original went: {error:?}");
        };
        assert!(!kept, "what is at the destination is not the original");
        assert_eq!(fs::read_to_string(&dest).expect("the arrival"), "arrived");
        assert_eq!(fs::read_to_string(aside).expect("set aside"), "original");
    }

    /// `template` and `edit-config` both install their text through `install_text`, whose `ready`
    /// stands in here for another process acting while the text is staged.
    #[cfg(unix)]
    mod text {
        use super::*;
        use crate::filesystem::replace::{ConflictPolicy, ConflictSettings};
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        use std::time::SystemTime;

        fn chmod(path: &Path, mode: u32) {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
        }

        /// Seed or edit under the default conflict policy, which backs up what it replaces.
        fn with_seeding<T>(dir: &Path, work: impl FnOnce(&Seeding<'_>) -> T) -> T {
            let conflicts = ConflictSettings::new(ConflictPolicy::Backup, SystemTime::now());
            let reporter = Reporter::new(false);
            work(&Seeding {
                resolver: ConflictResolver::new(&conflicts, RunMode::Perform, &reporter),
                repository: &RepositoryRoot::at(dir).expect("a repository"),
                refresh_content: true,
            })
        }

        /// Replace a `0644` file at `dest` with new text, after `meanwhile` has run beside the
        /// staged file, which must still be private.
        fn replace(
            dest: &Path,
            permissions: TextPermissions,
            meanwhile: impl FnOnce(),
        ) -> Result<bool, Error> {
            fs::write(dest, "old").expect("a destination");
            chmod(dest, 0o644);
            let staged = staging_path(dest);
            with_seeding(dest.parent().expect("a parent"), |seeding| {
                let keep = Some(ExistingContent::Discard);
                let was = paths::node_type(dest)?;
                let ready = || {
                    meanwhile();
                    assert_eq!(fs::read_to_string(&staged).expect("staged"), "new");
                    assert_eq!(mode_of(&staged), 0o600);
                    Ok(())
                };
                install_text(
                    dest,
                    "new",
                    permissions,
                    keep,
                    was,
                    &seeding.resolver,
                    ready,
                )
            })
        }

        #[test]
        fn a_file_tightened_while_its_replacement_is_staged_stays_tight() {
            let dir = tempfile::tempdir().expect("temp dir");
            let dest = dir.path().join("settings.json");
            let tighten = || chmod(&dest, 0o600);
            replace(&dest, TextPermissions::Inherited, tighten).expect("a replacement");
            assert_eq!(fs::read_to_string(&dest).expect("read"), "new");
            assert_eq!(mode_of(&dest), 0o600);
        }

        #[test]
        fn explicit_permissions_win_over_the_replaced_files() {
            let dir = tempfile::tempdir().expect("temp dir");
            let dest = dir.path().join("settings.json");
            let explicit = TextPermissions::Exactly(fs::Permissions::from_mode(0o640));
            replace(&dest, explicit, || chmod(&dest, 0o600)).expect("a replacement");
            assert_eq!(mode_of(&dest), 0o640);
        }

        #[test]
        fn a_symlink_put_in_place_while_staging_is_left_alone() {
            let dir = tempfile::tempdir().expect("temp dir");
            let dest = dir.path().join("settings.json");
            let target = dir.path().join("shared.json");
            let error = replace(&dest, TextPermissions::Inherited, || {
                fs::rename(&dest, &target).expect("moved away");
                symlink(&target, &dest).expect("a symlink");
            })
            .expect_err("no longer a file");

            let message = error.to_string();
            assert!(message.contains("no longer a regular file"), "{message}");
            assert_eq!(fs::read_link(&dest).expect("the symlink"), target);
            assert_eq!(fs::read_to_string(&target).expect("the target"), "old");
            assert_eq!(fs::read_dir(dir.path()).expect("read dir").count(), 2);
        }

        #[test]
        fn permissions_that_cannot_be_read_leave_everything_as_it_was() {
            let dir = tempfile::tempdir().expect("temp dir");
            let dest = dir.path().join("settings.json");
            let moved = dir.path().join("moved.json");
            replace(&dest, TextPermissions::Inherited, || {
                fs::rename(&dest, &moved).expect("moved away");
            })
            .expect_err("nothing to inherit from");
            assert_eq!(fs::read_to_string(&moved).expect("the original"), "old");
            assert_eq!(fs::read_dir(dir.path()).expect("read dir").count(), 1);
        }

        /// Through each action's own entry point, putting a symlink to a FIFO in the file's place as
        /// its new text is made. Opening one waits for a writer, and none comes.
        #[test]
        fn a_fifo_put_in_place_is_refused_without_opening_it() {
            use std::os::unix::fs::FileTypeExt as _;
            use std::time::Duration;

            for template in [true, false] {
                let dir = tempfile::tempdir().expect("temp dir");
                let dest = dir.path().join("settings.json");
                let fifo = dir.path().join("fifo");
                let made = std::process::Command::new("mkfifo").arg(&fifo).status();
                assert!(made.expect("mkfifo(1) is POSIX").success());
                fs::write(&dest, "old").expect("a destination");

                let (send, receive) = std::sync::mpsc::channel();
                let (root, link, target) = (dir.path().to_owned(), dest.clone(), fifo.clone());
                std::thread::spawn(move || {
                    let swap = || {
                        fs::remove_file(&link).expect("the file");
                        symlink(&target, &link).expect("a symlink");
                        // As long as the link, whose length is that of its target.
                        Ok("x".repeat(target.as_os_str().len()))
                    };
                    let seed = SeedDescription {
                        verb: Verb::Render,
                        origin: "a template".to_owned(),
                        source: None,
                    };
                    let outcome = with_seeding(&root, |seeding| match template {
                        true => seed_text(seed, &link, None, seeding, swap),
                        false => edit_text(&link, seeding, |_| swap().map(Some)),
                    });
                    send.send(outcome.map_err(|error| error.to_string()))
                });
                let error = receive
                    .recv_timeout(Duration::from_secs(10))
                    .expect("an answer without a writer")
                    .expect_err("no longer a file");

                let expected = match template {
                    true => "no longer a regular file",
                    false => "it changed after batfiles read it",
                };
                assert!(error.contains(expected), "{error}");
                assert_eq!(fs::read_link(&dest).expect("the symlink"), fifo);
                let node = fs::symlink_metadata(&fifo).expect("the FIFO");
                assert!(node.file_type().is_fifo());
                assert_eq!(fs::read_dir(dir.path()).expect("read dir").count(), 2);
            }
        }

        /// A broken symlink is replaced without a question or a backup, and nothing else is.
        #[test]
        fn a_directory_put_in_place_of_a_broken_symlink_is_left_alone() {
            let dir = tempfile::tempdir().expect("temp dir");
            let dest = dir.path().join("settings.json");
            symlink("nowhere", &dest).expect("a symlink");
            let seed = SeedDescription {
                verb: Verb::Render,
                origin: "a template".to_owned(),
                source: None,
            };
            let error = with_seeding(dir.path(), |seeding| {
                seed_text(seed, &dest, None, seeding, || {
                    fs::remove_file(&dest).expect("the symlink");
                    fs::create_dir(&dest).expect("a directory");
                    fs::write(dest.join("theirs"), "precious").expect("a file in it");
                    Ok("new".to_owned())
                })
            })
            .expect_err("no longer a symlink");
            assert!(
                matches!(error, Error::ChangedBeforeReplacing { .. }),
                "{error}"
            );
            let kept = fs::read_to_string(dest.join("theirs")).expect("their file");
            assert_eq!(kept, "precious");
            assert_eq!(fs::read_dir(dir.path()).expect("read dir").count(), 1);
        }

        /// Through each action's own entry point, tightening the file as its new text is made.
        #[test]
        fn a_template_and_an_edit_both_inherit_late() {
            let dir = tempfile::tempdir().expect("temp dir");
            let dest = dir.path().join("settings.json");
            let change = || {
                chmod(&dest, 0o600);
                Ok("new".to_owned())
            };
            let seed = || SeedDescription {
                verb: Verb::Render,
                origin: "a template".to_owned(),
                source: None,
            };
            for template in [true, false] {
                fs::write(&dest, "old").expect("a destination");
                chmod(&dest, 0o644);
                let outcome = with_seeding(dir.path(), |seeding| match template {
                    true => seed_text(seed(), &dest, None, seeding, change),
                    false => edit_text(&dest, seeding, |_| change().map(Some)),
                });
                assert_eq!(outcome.expect("installed"), SeedOutcome::Installed);
                assert_eq!(fs::read_to_string(&dest).expect("read"), "new");
                assert_eq!(mode_of(&dest), 0o600, "template: {template}");
            }
        }
    }
}
