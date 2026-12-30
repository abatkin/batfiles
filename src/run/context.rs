//! Action roots, source and destination resolution, run mode, and reporting.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::error::Error;
use crate::filesystem::directory::{self, DirectoryOutcome};
use crate::filesystem::install::Seeding;
use crate::filesystem::mode::RunMode;
use crate::filesystem::paths::{self, RepositoryRoot};
use crate::filesystem::replace::{self, ConflictPolicy, ConflictResolver, ConflictSettings};
use crate::location::Roots;
use crate::manifest::condition::{Bindings, Exclusion};
use crate::manifest::item::ItemId;
use crate::manifest::remote::{Remote, Tree};
use crate::manifest::repo_path::RepoPath;
use crate::manifest::trigger::Trigger;
use crate::output::{Reporter, Verb, shown_path};
use crate::source::remotes::{self, Releases};

/// How a run treats what is already at its destinations.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DestinationOptions {
    /// What to do with an unmanaged node in the way.
    pub policy: ConflictPolicy,
    /// Whether to reinstall existing seed content.
    pub refresh_content: bool,
}

impl Default for DestinationOptions {
    fn default() -> Self {
        Self {
            policy: ConflictPolicy::Backup,
            refresh_content: false,
        }
    }
}

/// What actions read during one run: anchored roots, execution mode, the remotes this machine
/// excludes, conflict settings, and the reporter. The pipeline builds it from an
/// [`Invocation`](crate::run::Invocation) once the leaf manifest is loaded and remote
/// conditions are decided.
pub(crate) struct RunContext<'a> {
    repository: RepositoryRoot,
    home: PathBuf,
    mode: RunMode,
    /// Remotes excluded by conditions, with the reason for each exclusion.
    excluded_remotes: BTreeMap<ItemId, Exclusion>,
    conflicts: ConflictSettings,
    refresh_content: bool,
    reporter: &'a Reporter,
}

impl<'a> RunContext<'a> {
    /// Anchor the resolved roots, once, for every action in a run.
    pub fn new(
        roots: &Roots,
        mode: RunMode,
        excluded_remotes: BTreeMap<ItemId, Exclusion>,
        destination_options: DestinationOptions,
        reporter: &'a Reporter,
    ) -> Result<Self, Error> {
        Ok(Self {
            repository: RepositoryRoot::at(&roots.batfiles_repo)?,
            home: paths::anchor(&roots.home)?,
            mode,
            excluded_remotes,
            conflicts: ConflictSettings::new(destination_options.policy, SystemTime::now()),
            refresh_content: destination_options.refresh_content,
            reporter,
        })
    }

    /// The condition excluding this remote, if any, regardless of tree presence.
    pub fn excluded_remote(&self, id: &ItemId) -> Option<&Exclusion> {
        self.excluded_remotes.get(id)
    }

    /// Resolve a validated source to an absolute path, preserving repository symlinks. `tree` is
    /// the tree the record came from. Only leaf sources may name their own remote.
    ///
    /// The final node must exist; broken symlinks count as present. Excluded or missing remote
    /// materializations are errors.
    pub fn source(&self, tree: Tree<&ItemId>, source: &RepoPath) -> Result<PathBuf, Error> {
        let root = self.tree_root(match tree {
            Tree::Leaf => Tree::from(source.remote()),
            remote => remote,
        })?;
        let resolved = if source.path().is_empty() {
            root
        } else {
            paths::normalize_lexically(&root.join(source.path()))
        };

        // Broken symlinks are valid link sources, so check the node without following it.
        if paths::occupied(&resolved)? {
            Ok(resolved)
        } else {
            Err(Error::SourceMissing { path: resolved })
        }
    }

    /// Resolve a source directory, following its final symlink.
    /// Fails if the source is missing, unreadable, or does not resolve to a directory.
    pub fn source_directory(
        &self,
        tree: Tree<&ItemId>,
        source_dir: &RepoPath,
    ) -> Result<PathBuf, Error> {
        let resolved = self.source(tree, source_dir)?;
        if paths::reaches_directory(&resolved)? {
            Ok(resolved)
        } else {
            Err(Error::SourceNotADirectory { path: resolved })
        }
    }

    /// Return the declaring repository root or an existing remote materialization.
    /// Refuse excluded remotes before checking whether their trees exist.
    fn tree_root(&self, tree: Tree<&ItemId>) -> Result<PathBuf, Error> {
        let Tree::Remote(id) = tree else {
            return Ok(self.repository.path().to_path_buf());
        };
        if let Some(exclusion) = self.excluded_remote(id) {
            return Err(Error::RemoteExcluded {
                remote: id.clone(),
                reason: exclusion.reason().to_owned(),
            });
        }
        let path = self.materialization(id);
        if paths::occupied(&path)? {
            Ok(path)
        } else {
            Err(Error::RemoteNotMaterialized {
                remote: id.clone(),
                path,
            })
        }
    }

    /// A destination, as written or as its template resolved, under this run's selected home.
    pub fn destination(&self, dest: &str) -> PathBuf {
        destination(&self.home, dest)
    }

    /// Materialize the declared remotes this run does not exclude, calling `changed` with each
    /// that changed; see [`remotes::materialize`].
    pub fn materialize(
        &self,
        declared: &BTreeMap<ItemId, Remote>,
        bindings: &Bindings<'_>,
        releases: &mut Releases<'_>,
        refetch: bool,
        changed: impl FnMut(&ItemId),
    ) -> Result<(), Error> {
        remotes::materialize(
            declared,
            bindings,
            &self.excluded_remotes,
            &self.repository,
            &self.tool_owned(),
            releases,
            refetch,
            changed,
        )
    }

    /// Where a declared remote is materialized in this run's repository; see
    /// [`remotes::materialization`].
    pub fn materialization(&self, id: &ItemId) -> PathBuf {
        remotes::materialization(self.repository.path(), id)
    }

    /// The anchored leaf repository root, used to recognize managed symlinks.
    pub fn repository(&self) -> &RepositoryRoot {
        &self.repository
    }

    pub fn reporter(&self) -> &Reporter {
        self.reporter
    }

    /// Whether this run performs its work or only says what it would do.
    pub fn mode(&self) -> RunMode {
        self.mode
    }

    /// The run's conflict policy, for a destination an action installs to.
    pub fn conflict_resolver(&self) -> ConflictResolver<'_> {
        ConflictResolver::new(&self.conflicts, self.mode, self.reporter)
    }

    /// What installing the seeds of an action with this trigger needs from this run. The trigger
    /// has fired, so any but `missing` compares occupied destinations, as `--refresh-content`
    /// does for them all.
    pub fn seeding(&self, trigger: &Trigger) -> Seeding<'_> {
        Seeding {
            resolver: self.conflict_resolver(),
            repository: &self.repository,
            refresh_content: self.refresh_content || trigger.refreshes_content(),
        }
    }

    /// Return a resolver that refuses unmanaged nodes at tool-owned destinations.
    pub fn tool_owned(&self) -> ConflictResolver<'_> {
        ConflictResolver::new(&replace::REFUSE_CONFLICTS, self.mode, self.reporter)
    }

    /// Ensure a destination directory exists, report what that took, and return what it found.
    pub fn ensure_directory(&self, dir: &Path) -> Result<DirectoryOutcome, Error> {
        let outcome = directory::ensure_directory(dir, &self.conflict_resolver())?;
        outcome.report_removals(self.mode, self.reporter);
        match outcome {
            DirectoryOutcome::Created { .. } => self.reporter.info(&format!(
                "{} {}",
                Verb::Create.for_mode(self.mode),
                shown_path(dir)
            )),
            DirectoryOutcome::AlreadyThere => self
                .reporter
                .detail(1, &format!("unchanged {}", shown_path(dir))),
            DirectoryOutcome::Skipped => {}
        }
        Ok(outcome)
    }

    /// The root of the tree a record came from: the leaf repository, or a remote's existing
    /// materialization. Excluded or missing materializations are errors.
    pub fn working_directory(&self, tree: Tree<&ItemId>) -> Result<PathBuf, Error> {
        self.tree_root(tree)
    }
}

/// Resolve a validated destination against the selected home.
/// Accepts `~`, `~/...`, relative paths, and absolute paths; paths may leave home.
/// The caller must reject empty values and `~other` before calling.
fn destination(home: &Path, dest: &str) -> PathBuf {
    let path = match dest.strip_prefix('~') {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => home.join(dest),
    };
    paths::normalize_lexically(&path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> PathBuf {
        PathBuf::from("/home/user")
    }

    fn dest_of(dest: &str) -> PathBuf {
        destination(&home(), dest)
    }

    #[test]
    fn a_destination_resolves_against_the_selected_home() {
        assert_eq!(dest_of("~/.zshrc"), home().join(".zshrc"));
        assert_eq!(dest_of(".zshrc"), home().join(".zshrc"));
        assert_eq!(dest_of("~"), home());
        assert_eq!(dest_of("/etc/hosts"), PathBuf::from("/etc/hosts"));
    }

    #[test]
    fn a_destination_may_deliberately_leave_the_home() {
        assert_eq!(dest_of("~/../shared/rc"), PathBuf::from("/home/shared/rc"));
    }
}
