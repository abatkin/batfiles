//! Ordered action declarations from `[[actions]]`.

use std::borrow::Cow;
use std::collections::BTreeMap;

use serde::Deserialize;

use super::DeclarationName;
use super::ReadAs;
use super::check::{
    SourceShape, ValueRule, check_archive_root, check_child_filter, check_edit,
    check_inclusion_data, check_inclusion_filters, check_inclusion_remote, check_inclusion_vars,
    check_optional_template, check_run, check_source, check_template, check_trigger,
};
use super::diagnostic::ManifestError;
use super::duration::FriendlyDuration;
use super::file_mode::FileMode;
use super::remote::Remote;
use super::trigger::{EnvName, RunCommand, Trigger};
use crate::manifest::assignment::{Assignment, ConfigFormat};
use crate::manifest::condition::{Condition, Gate};
use crate::manifest::data::DataTable;
use crate::manifest::entry_filter::GlobFilter;
use crate::manifest::file::ManifestFormat;
use crate::manifest::item::{ItemAddress, ItemId, ItemIdList};
use crate::manifest::repo_path::RepoPath;
use crate::manifest::template::TemplateString;
use crate::vars::name::VarName;

/// One entry of `[[actions]]`, whose `type` field the document's reader takes the variant from.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Action {
    Symlink(SymlinkAction),
    SymlinkDir(SymlinkDirAction),
    CreateDir(CreateDirAction),
    Copy(CopyAction),
    CopyDir(CopyDirAction),
    Template(TemplateAction),
    EditConfig(EditConfigAction),
    FetchFile(FetchFileAction),
    FetchArchive(FetchArchiveAction),
    GitClone(GitCloneAction),
    GitCloneList(GitCloneListAction),
    IncludeRemote(IncludeRemoteAction),
    Run(RunAction),
}

impl Action {
    /// Borrow the action type, ID, group, and condition fields.
    pub fn metadata(&self) -> ActionMetadata<'_> {
        let (kind, id, group, when, unless) = match self {
            Self::Symlink(it) => ("symlink", &it.id, &it.group, &it.when, &it.unless),
            Self::SymlinkDir(it) => ("symlink-dir", &it.id, &it.group, &it.when, &it.unless),
            Self::CreateDir(it) => ("create-dir", &it.id, &it.group, &it.when, &it.unless),
            Self::Copy(it) => ("copy", &it.id, &it.group, &it.when, &it.unless),
            Self::CopyDir(it) => ("copy-dir", &it.id, &it.group, &it.when, &it.unless),
            Self::Template(it) => ("template", &it.id, &it.group, &it.when, &it.unless),
            Self::EditConfig(it) => ("edit-config", &it.id, &it.group, &it.when, &it.unless),
            Self::FetchFile(it) => ("fetch-file", &it.id, &it.group, &it.when, &it.unless),
            Self::FetchArchive(it) => ("fetch-archive", &it.id, &it.group, &it.when, &it.unless),
            Self::GitClone(it) => ("git-clone", &it.id, &it.group, &it.when, &it.unless),
            Self::GitCloneList(it) => ("git-clone-list", &it.id, &it.group, &it.when, &it.unless),
            Self::IncludeRemote(it) => ("include-remote", &it.id, &it.group, &it.when, &it.unless),
            Self::Run(it) => ("run", &it.id, &it.group, &it.when, &it.unless),
        };
        ActionMetadata {
            kind,
            id: id.as_ref(),
            group: group.as_ref(),
            when: when.as_ref(),
            unless: unless.as_ref(),
        }
    }

    /// Validate paths, URLs, digests, archive roots, Git refs, and triggers, using
    /// `record` in diagnostics. Source and `after` remotes must appear in `remotes`, and an
    /// `after` action must be declared earlier than this one, at `positions`. Check an
    /// inclusion's remote declaration only for [`ReadAs::Leaf`].
    pub fn validate(
        &self,
        record: &DeclarationName,
        positions: &BTreeMap<&ItemId, usize>,
        remotes: &BTreeMap<ItemId, Remote>,
        read_as: ReadAs,
    ) -> Result<(), ManifestError> {
        match self {
            Self::Run(action) => check_run(action, record),
            Self::Symlink(action) => {
                check_source(&action.source, SourceShape::Any, "dest", record, remotes)?;
                check_template(&action.dest, "dest", ValueRule::Destination, record)
            }
            Self::SymlinkDir(action) => {
                check_source(
                    &action.source_dir,
                    SourceShape::Directory,
                    "dest-dir",
                    record,
                    remotes,
                )?;
                check_child_filter("include", action.include.as_ref(), record)?;
                check_child_filter("exclude", action.exclude.as_ref(), record)?;
                check_template(&action.dest_dir, "dest-dir", ValueRule::Destination, record)
            }
            Self::CreateDir(action) => {
                check_template(&action.dest, "dest", ValueRule::Destination, record)
            }
            Self::Copy(action) => {
                check_source(&action.source, SourceShape::Any, "dest", record, remotes)?;
                check_template(&action.dest, "dest", ValueRule::Destination, record)
            }
            Self::CopyDir(action) => {
                check_source(
                    &action.source_dir,
                    SourceShape::Directory,
                    "dest-dir",
                    record,
                    remotes,
                )?;
                check_template(&action.dest_dir, "dest-dir", ValueRule::Destination, record)
            }
            Self::Template(action) => {
                check_source(&action.source, SourceShape::Any, "dest", record, remotes)?;
                check_template(&action.dest, "dest", ValueRule::Destination, record)
            }
            Self::EditConfig(action) => {
                check_template(&action.dest, "dest", ValueRule::Destination, record)?;
                check_edit(action, record)
            }
            Self::FetchFile(action) => {
                check_template(&action.source, "source", ValueRule::Url, record)?;
                check_optional_template(
                    action.sha256.as_ref(),
                    "sha256",
                    ValueRule::Digest,
                    record,
                )?;
                check_template(&action.dest, "dest", ValueRule::Destination, record)
            }
            Self::FetchArchive(action) => {
                check_template(&action.source, "source", ValueRule::Url, record)?;
                check_optional_template(
                    action.sha256.as_ref(),
                    "sha256",
                    ValueRule::Digest,
                    record,
                )?;
                check_archive_root(action.archive_root.as_deref(), record)?;
                check_template(&action.dest, "dest", ValueRule::Destination, record)
            }
            Self::GitClone(action) => {
                check_template(&action.source, "source", ValueRule::GitSource, record)?;
                check_optional_template(action.git_ref.as_ref(), "ref", ValueRule::GitRef, record)?;
                check_template(&action.dest, "dest", ValueRule::Destination, record)
            }
            Self::GitCloneList(action) => {
                check_source(
                    &action.source,
                    SourceShape::Any,
                    "dest-dir",
                    record,
                    remotes,
                )?;
                check_template(&action.dest_dir, "dest-dir", ValueRule::Destination, record)
            }
            // Nested inclusions are dropped later, so their remote references need not resolve.
            Self::IncludeRemote(action) => {
                if let ReadAs::Leaf = read_as {
                    check_inclusion_remote(&action.remote, record, remotes)?;
                }
                check_inclusion_filters(action, record)?;
                check_inclusion_vars(action, record)?;
                check_inclusion_data(action, record)
            }
        }?;
        match self.trigger() {
            Some(trigger) => check_trigger(trigger, self.id(), record, positions, remotes, read_as),
            None => Ok(()),
        }
    }

    /// When the action does its work, for the types that take a `trigger`.
    pub fn trigger(&self) -> Option<&Trigger> {
        match self {
            Self::Copy(action) => Some(&action.trigger),
            Self::CopyDir(action) => Some(&action.trigger),
            Self::Template(action) => Some(&action.trigger),
            Self::EditConfig(action) => Some(&action.trigger),
            Self::FetchFile(action) => Some(&action.trigger),
            Self::FetchArchive(action) => Some(&action.trigger),
            Self::Run(action) => Some(&action.trigger),
            Self::Symlink(_)
            | Self::SymlinkDir(_)
            | Self::CreateDir(_)
            | Self::GitClone(_)
            | Self::GitCloneList(_)
            | Self::IncludeRemote(_) => None,
        }
    }

    /// The repository path this record installs from and the field it is written in, if any. Fetching
    /// actions and `git-clone` name an external source instead; `create-dir`,
    /// `edit-config`, and `include-remote` have none.
    pub fn source(&self) -> Option<(&'static str, &RepoPath)> {
        match self {
            Self::Symlink(action) => Some(("source", &action.source)),
            Self::SymlinkDir(action) => Some(("source-dir", &action.source_dir)),
            Self::Copy(action) => Some(("source", &action.source)),
            Self::CopyDir(action) => Some(("source-dir", &action.source_dir)),
            Self::Template(action) => Some(("source", &action.source)),
            Self::GitCloneList(action) => Some(("source", &action.source)),
            Self::CreateDir(_)
            | Self::EditConfig(_)
            | Self::FetchFile(_)
            | Self::FetchArchive(_)
            | Self::GitClone(_)
            | Self::IncludeRemote(_)
            | Self::Run(_) => None,
        }
    }

    /// The action's `id`, if it was written with one.
    pub fn id(&self) -> Option<&ItemId> {
        self.metadata().id
    }

    /// The group the action belongs to, if it was written with one.
    pub fn group(&self) -> Option<&ItemId> {
        self.metadata().group
    }

    /// Return the action's condition gate, if declared.
    pub fn gate(&self) -> Option<Gate<'_>> {
        self.metadata().gate()
    }

    /// The record's report heading: type, name, group, and, for a contributed record that its
    /// name does not place in an inclusion, its provenance.
    ///
    /// `number` is the one-based position in the declaring manifest, whose format is
    /// `declared_in`, and names a record without an `id`. `by` qualifies the names; see
    /// [`Contributor`].
    pub fn describe(
        &self,
        number: usize,
        by: Contributor<'_>,
        declared_in: ManifestFormat,
    ) -> String {
        let ActionMetadata {
            kind, id, group, ..
        } = self.metadata();
        let qualifier = by.qualifier();
        // A position is not an address, so it is not qualified.
        let name = match id {
            Some(id) => ItemAddress::qualified(qualifier, id).to_string(),
            None => format!("action {number}"),
        };
        // Group and provenance share one parenthetical.
        let about = [
            group.map(|group| format!("group {}", ItemAddress::qualified(qualifier, group))),
            by.provenance(id.is_none().then_some(declared_in)),
        ];
        let about: Vec<String> = about.into_iter().flatten().collect();
        match about.is_empty() {
            true => format!("{kind} {name}"),
            false => format!("{kind} {name} ({})", about.join(", ")),
        }
    }
}

/// Which manifest a record came from. Decides how its `id` and `group` are
/// qualified and whether a line names the inclusion.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Contributor<'a> {
    /// A leaf record; its names are unqualified addresses.
    Leaf,
    /// Contributed by an `include-remote` with this `id`, which qualifies both
    /// names.
    Inclusion(&'a ItemId),
    /// Contributed by an `include-remote` without an `id`. Nothing is
    /// qualified; the line names the inclusion by its
    /// [label](crate::run::inclusion::Inclusion::at).
    UnnamedInclusion(&'a str),
}

impl<'a> Contributor<'a> {
    /// The `id` that qualifies this record's names, if any. Used for both
    /// addresses and headings.
    pub fn qualifier(self) -> Option<&'a ItemId> {
        match self {
            Self::Inclusion(id) => Some(id),
            Self::Leaf | Self::UnnamedInclusion(_) => None,
        }
    }

    /// The clause that says which inclusion a record came from, unless its qualified `id` does. A
    /// record named by its position is `positioned` in a manifest of that format, whose file the
    /// clause names too.
    fn provenance(self, positioned: Option<ManifestFormat>) -> Option<String> {
        let label = match (self, positioned) {
            (Self::Leaf, _) | (Self::Inclusion(_), None) => return None,
            (Self::Inclusion(id), Some(_)) => Cow::Owned(format!("include-remote `{id}`")),
            (Self::UnnamedInclusion(label), _) => Cow::Borrowed(label),
        };
        Some(match positioned {
            Some(format) => format!("from {} of {label}", format.file_name()),
            None => format!("from {label}"),
        })
    }
}

/// Shared action metadata borrowed from a declaration. `id` identifies the action, `group`
/// names its group, and `when` or `unless` controls admission. Validated records declare at
/// most one condition field.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ActionMetadata<'a> {
    /// The action's `type`, spelled as the manifest spells it.
    pub kind: &'static str,
    pub id: Option<&'a ItemId>,
    pub group: Option<&'a ItemId>,
    /// Admit when this condition is true; mutually exclusive with `unless` after validation.
    pub when: Option<&'a Condition>,
    pub unless: Option<&'a Condition>,
}

impl<'a> ActionMetadata<'a> {
    /// Return the declared condition gate, or `None` if absent.
    pub fn gate(self) -> Option<Gate<'a>> {
        Gate::from_fields(self.when, self.unless)
    }
}

/// `symlink`: one symlink, from a path in the repository to a destination.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct SymlinkAction {
    pub id: Option<ItemId>,
    pub group: Option<ItemId>,
    pub when: Option<Condition>,
    pub unless: Option<Condition>,
    /// The source, within the repository that declared the action or within a
    /// remote it names.
    pub source: RepoPath,
    /// The destination path as written, resolved against the selected home when
    /// the action runs.
    pub dest: TemplateString,
}

/// `symlink-dir`: one symlink per direct child of a directory in the
/// repository, all of them into one destination directory.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct SymlinkDirAction {
    pub id: Option<ItemId>,
    pub group: Option<ItemId>,
    pub when: Option<Condition>,
    pub unless: Option<Condition>,
    /// The directory whose direct children are linked, within the repository
    /// that declared the action or within a remote it names.
    pub source_dir: RepoPath,
    /// The directory the links are made in, resolved against the selected home
    /// when the action runs and created if it is missing.
    pub dest_dir: TemplateString,
    /// Whether to prepend `.` to each installed link name.
    #[serde(default)]
    pub dot_prefix: bool,
    /// Direct child names to link; absent, every child.
    pub include: Option<GlobFilter>,
    /// Direct child names not to link.
    pub exclude: Option<GlobFilter>,
}

/// `create-dir`: ensure a destination directory exists.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct CreateDirAction {
    pub id: Option<ItemId>,
    pub group: Option<ItemId>,
    pub when: Option<Condition>,
    pub unless: Option<Condition>,
    /// The directory to create, resolved against the selected home when the
    /// action runs. Missing parents are created with it.
    pub dest: TemplateString,
}

/// `copy`: seed a destination with a file or directory copy.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct CopyAction {
    pub id: Option<ItemId>,
    pub group: Option<ItemId>,
    pub when: Option<Condition>,
    pub unless: Option<Condition>,
    /// The file or directory to copy, within the repository that declared the
    /// action or within a remote it names.
    pub source: RepoPath,
    /// Exact destination path, resolved against the selected home at execution.
    pub dest: TemplateString,
    /// Entries of a directory source to copy; absent, every entry.
    pub include: Option<GlobFilter>,
    /// Entries of a directory source not to copy.
    pub exclude: Option<GlobFilter>,
    /// When to check the destination; the default seeds it only while it is vacant.
    #[serde(default = "Trigger::missing")]
    pub trigger: Trigger,
}

/// `copy-dir`: one copy per direct child of a directory, all of them into one
/// destination directory.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct CopyDirAction {
    pub id: Option<ItemId>,
    pub group: Option<ItemId>,
    pub when: Option<Condition>,
    pub unless: Option<Condition>,
    /// The directory whose direct children are copied, within the repository
    /// that declared the action or within a remote it names.
    pub source_dir: RepoPath,
    /// The directory the copies are made in, resolved against the selected home
    /// when the action runs and created if it is missing.
    pub dest_dir: TemplateString,
    /// Whether to prepend `.` to each installed child name.
    #[serde(default)]
    pub dot_prefix: bool,
    /// Entries under `source-dir` to copy, at any depth; absent, every entry.
    pub include: Option<GlobFilter>,
    /// Entries under `source-dir` not to copy, at any depth.
    pub exclude: Option<GlobFilter>,
    /// When to check the children's destinations; the default seeds only vacant ones.
    #[serde(default = "Trigger::missing")]
    pub trigger: Trigger,
}

/// `template`: seed a destination with a text file rendered from a repository template.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct TemplateAction {
    pub id: Option<ItemId>,
    pub group: Option<ItemId>,
    pub when: Option<Condition>,
    pub unless: Option<Condition>,
    /// The template file, within the repository that declared the action or within a remote it
    /// names.
    pub source: RepoPath,
    /// Exact destination path, resolved against the selected home at execution.
    pub dest: TemplateString,
    /// The permissions the file is installed with. Absent, a replaced file keeps its own and a
    /// new one gets the umask's.
    pub mode: Option<FileMode>,
    /// When to check the destination; the default seeds it only while it is vacant.
    #[serde(default = "Trigger::missing")]
    pub trigger: Trigger,
}

/// `edit-config`: assign values at chosen paths in a structured file, and leave the rest of it as
/// it is.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct EditConfigAction {
    pub id: Option<ItemId>,
    pub group: Option<ItemId>,
    pub when: Option<Condition>,
    pub unless: Option<Condition>,
    /// The file to edit or create, resolved against the selected home at execution.
    pub dest: TemplateString,
    /// The file's format. Absent, the destination's extension names it.
    pub format: Option<ConfigFormat>,
    /// The values to assign. Never empty once validated, and no two paths overlap.
    pub values: Vec<Assignment>,
    /// When to compare the destination with the values. `missing` assigns only the paths that
    /// have no value yet.
    #[serde(default = "Trigger::always")]
    pub trigger: Trigger,
}

/// `fetch-file`: seed a destination with a downloaded file.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct FetchFileAction {
    pub id: Option<ItemId>,
    pub group: Option<ItemId>,
    pub when: Option<Condition>,
    pub unless: Option<Condition>,
    /// The URL to fetch, as written; not a repository path.
    pub source: TemplateString,
    /// Exact destination path, resolved against the selected home. Missing parents are created.
    pub dest: TemplateString,
    /// The digest the fetched bytes must have, if the repository pins one.
    pub sha256: Option<TemplateString>,
    /// Whether the file lands executable.
    #[serde(default)]
    pub executable: bool,
    /// Whether the download is a gzip, bzip2, xz, or zstd stream whose contents are the file.
    #[serde(default)]
    pub decompress: bool,
    /// When to check the destination; the default seeds it only while it is vacant.
    #[serde(default = "Trigger::missing")]
    pub trigger: Trigger,
}

/// `fetch-archive`: seed a destination directory with a downloaded archive's contents.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct FetchArchiveAction {
    pub id: Option<ItemId>,
    pub group: Option<ItemId>,
    pub when: Option<Condition>,
    pub unless: Option<Condition>,
    /// The URL to fetch, as written; not a repository path.
    pub source: TemplateString,
    /// Exact extraction destination, resolved against the selected home. Missing parents are
    /// created.
    pub dest: TemplateString,
    /// The digest the fetched archive must have, if the repository pins one.
    pub sha256: Option<TemplateString>,
    /// Prefix to strip from entry paths, or `*` to detect a single top-level directory.
    pub archive_root: Option<String>,
    /// Entries to unpack, by their path with the root stripped; absent, every entry.
    pub include: Option<GlobFilter>,
    /// Entries not to unpack, by their path with the root stripped.
    pub exclude: Option<GlobFilter>,
    /// Files to make executable, by their path with the root stripped.
    pub executable: Option<GlobFilter>,
    /// When to check the destination; the default seeds it only while it is vacant.
    #[serde(default = "Trigger::missing")]
    pub trigger: Trigger,
}

/// `git-clone`: clone a repository or update an existing clone.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct GitCloneAction {
    pub id: Option<ItemId>,
    pub group: Option<ItemId>,
    pub when: Option<Condition>,
    pub unless: Option<Condition>,
    /// The repository to clone, passed to git as written. Not checked as a URL:
    /// git also accepts `git@host:path`, plain directories, and other schemes.
    pub source: TemplateString,
    /// Exact clone destination, resolved against the selected home. Missing parents are
    /// created.
    pub dest: TemplateString,
    /// The branch, tag, or commit to follow. Absent, an update follows whatever
    /// branch the clone is on.
    #[serde(rename = "ref")]
    pub git_ref: Option<TemplateString>,
}

/// `git-clone-list`: clone repositories from a list into one parent directory.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct GitCloneListAction {
    pub id: Option<ItemId>,
    pub group: Option<ItemId>,
    pub when: Option<Condition>,
    pub unless: Option<Condition>,
    /// The list, within the repository that declared the action or within a
    /// remote it names. The list's lines name the repositories to clone.
    pub source: RepoPath,
    /// The directory the clones are made in, one child per entry, resolved
    /// against the selected home when the action runs.
    pub dest_dir: TemplateString,
}

/// `include-remote`: insert another repository's actions at this declaration's position.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct IncludeRemoteAction {
    /// The first segment of the addresses of what this inclusion contributes,
    /// as in `<inclusion>.<action>`. Independent of `remote`, which may be
    /// included more than once.
    pub id: Option<ItemId>,
    pub group: Option<ItemId>,
    pub when: Option<Condition>,
    pub unless: Option<Condition>,
    /// The key of the declared remote whose manifest is read.
    pub remote: ItemId,

    /// Action allow-list using unqualified IDs. `None` applies no action allow-list; an empty
    /// list selects nothing. See [filter
    /// combinations](../../docs/actions/include-remote.md#selecting-part-of-a-remote).
    pub install_actions: Option<ItemIdList>,
    pub install_groups: Option<ItemIdList>,
    pub exclude_actions: Option<ItemIdList>,
    pub exclude_groups: Option<ItemIdList>,

    /// Variable overrides for contributed records only, applied by
    /// [`VarScope::with_inclusion`](crate::vars::scope::VarScope::with_inclusion).
    /// Each a template, evaluated in the leaf's scope when the inclusion opens.
    #[serde(default)]
    pub vars: BTreeMap<VarName, TemplateString>,

    /// Literal data replacing whole top-level keys of the included manifest's `[data]`, for
    /// contributed records only.
    #[serde(default)]
    pub data: DataTable,

    /// Top-level keys of the leaf's effective data to replace them with too, exactly as named.
    #[serde(default)]
    pub pass_data: Vec<String>,
}

/// `run`: run a command, as often as its trigger says.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct RunAction {
    pub id: Option<ItemId>,
    pub group: Option<ItemId>,
    pub when: Option<Condition>,
    pub unless: Option<Condition>,
    /// What to run, evaluated only when the trigger fires.
    pub command: RunCommand,
    /// Where to run it: `~` for the selected home, and a relative path from the declaring
    /// repository's root, which is the default.
    pub cwd: Option<TemplateString>,
    /// Variables to set for the command, on top of the inherited environment.
    #[serde(default)]
    pub env: BTreeMap<EnvName, TemplateString>,
    #[serde(default = "Trigger::always")]
    pub trigger: Trigger,
    /// How long the command may run. Never zero: rejected as the document is read.
    #[serde(default, deserialize_with = "positive_timeout")]
    pub command_timeout: Option<FriendlyDuration>,
    /// Whether a failed command warns instead of failing the run.
    #[serde(default)]
    pub allow_failure: bool,
}

/// Deserialize an optional positive `command-timeout`, rejecting zero.
fn positive_timeout<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<FriendlyDuration>, D::Error> {
    let timeout = Option::<FriendlyDuration>::deserialize(deserializer)?;
    if timeout.is_some_and(|value| value.get().is_zero()) {
        return Err(serde::de::Error::custom(
            "`command-timeout` must be greater than zero: a zero timeout would kill the command \
             before it could start",
        ));
    }
    Ok(timeout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::read_record;

    fn described(record: &str, number: usize) -> String {
        let action: Action = read_record(record).expect("the record should parse");
        action.describe(number, Contributor::Leaf, ManifestFormat::Toml)
    }

    /// The heading for a record contributed by the inclusion `inclusion`.
    fn described_under(record: &str, number: usize, inclusion: &str) -> String {
        let action: Action = read_record(record).expect("the record should parse");
        let inclusion = ItemId::try_from(inclusion.to_owned()).expect("valid ID");
        action.describe(
            number,
            Contributor::Inclusion(&inclusion),
            ManifestFormat::Native,
        )
    }

    /// The heading for a record contributed by an unnamed inclusion.
    fn described_from(record: &str, number: usize, label: &str) -> String {
        let action: Action = read_record(record).expect("the record should parse");
        action.describe(
            number,
            Contributor::UnnamedInclusion(label),
            ManifestFormat::Native,
        )
    }

    /// Check every action type against its expected manifest spelling.
    #[test]
    fn every_action_type_is_named_as_the_manifest_spells_it() {
        for (record, kind) in [
            (
                "type = \"symlink\"\nsource = \"a\"\ndest = \"~/b\"\n",
                "symlink",
            ),
            (
                "type = \"symlink-dir\"\nsource-dir = \"a\"\ndest-dir = \"~/b\"\n",
                "symlink-dir",
            ),
            ("type = \"create-dir\"\ndest = \"~/b\"\n", "create-dir"),
            ("type = \"copy\"\nsource = \"a\"\ndest = \"~/b\"\n", "copy"),
            (
                "type = \"copy-dir\"\nsource-dir = \"a\"\ndest-dir = \"~/b\"\n",
                "copy-dir",
            ),
            (
                "type = \"template\"\nsource = \"a\"\ndest = \"~/b\"\n",
                "template",
            ),
            (
                "type = \"edit-config\"\ndest = \"~/b.json\"\nvalues = [{ path = [\"a\"], value = 1 }]\n",
                "edit-config",
            ),
            (
                "type = \"fetch-file\"\nsource = \"https://e.example/a\"\ndest = \"~/b\"\n",
                "fetch-file",
            ),
            (
                "type = \"fetch-archive\"\nsource = \"https://e.example/a.tar.gz\"\ndest = \"~/b\"\n",
                "fetch-archive",
            ),
            (
                "type = \"git-clone\"\nsource = \"https://e.example/a.git\"\ndest = \"~/b\"\n",
                "git-clone",
            ),
            (
                "type = \"git-clone-list\"\nsource = \"list.txt\"\ndest-dir = \"~/b\"\n",
                "git-clone-list",
            ),
            (
                "type = \"include-remote\"\nremote = \"core\"\n",
                "include-remote",
            ),
            ("type = \"run\"\ncommand = \"true\"\n", "run"),
        ] {
            assert_eq!(described(record, 1), format!("{kind} action 1"));
        }
    }

    #[test]
    fn an_inclusions_overrides_are_read_as_names_and_string_values() {
        let Action::IncludeRemote(inclusion) =
            parse_inclusion("vars = { profile = \"work\", editor = \"vi\" }\n")
        else {
            panic!("the record should be an inclusion");
        };
        assert_eq!(
            inclusion.vars,
            BTreeMap::from([
                (var("editor"), TemplateString::from("vi".to_owned())),
                (var("profile"), TemplateString::from("work".to_owned())),
            ])
        );
    }

    #[test]
    fn an_inclusion_writing_no_overrides_overrides_nothing() {
        for record in ["", "vars = {}\n"] {
            let Action::IncludeRemote(inclusion) = parse_inclusion(record) else {
                panic!("the record should be an inclusion");
            };
            assert!(inclusion.vars.is_empty(), "`{record}` declared a variable");
        }
    }

    #[test]
    fn an_override_follows_the_rules_a_manifests_own_vars_follow() {
        for (document, expected) in [
            (
                "vars = { \"has space\" = \"1\" }\n",
                "must start with a letter or underscore",
            ),
            ("vars = { facts = \"1\" }\n", "reserved"),
            ("vars = { rank = 9 }\n", "expected a string"),
        ] {
            let record = format!("type = \"include-remote\"\nremote = \"core\"\n{document}");
            let error = read_record::<Action>(&record).expect_err("the record should be refused");
            assert!(error.to_string().contains(expected), "{error}");
        }
    }

    #[test]
    fn an_inclusions_filters_are_read_in_either_spelling() {
        let Action::IncludeRemote(inclusion) = parse_inclusion(
            "install-groups = \"shell\"\nexclude-actions = [\"p10k\", \"seeds\"]\n",
        ) else {
            panic!("the record should be an inclusion");
        };
        assert_eq!(
            inclusion.install_groups,
            Some(ItemIdList::from_iter([item("shell")]))
        );
        assert_eq!(
            inclusion.exclude_actions,
            Some(ItemIdList::from_iter([item("p10k"), item("seeds")]))
        );
        assert_eq!(inclusion.install_actions, None);
        assert_eq!(inclusion.exclude_groups, None);
    }

    fn parse_inclusion(filters: &str) -> Action {
        read_record(&format!(
            "type = \"include-remote\"\nid = \"corp\"\nremote = \"core\"\n{filters}"
        ))
        .expect("the record should parse")
    }

    fn item(id: &str) -> ItemId {
        ItemId::try_from(id.to_owned()).expect("valid ID")
    }

    fn var(name: &str) -> VarName {
        VarName::try_from(name.to_owned()).expect("valid name")
    }

    #[test]
    fn an_inclusion_names_the_remote_it_includes() {
        let error = read_record::<Action>("type = \"include-remote\"\n")
            .expect_err("a record naming no remote should be refused");
        assert!(
            error.to_string().contains("missing field `remote`"),
            "{error}"
        );
    }

    #[test]
    fn a_record_with_an_id_is_named_by_it() {
        assert_eq!(
            described(
                "type = \"copy\"\nid = \"gitconfig\"\nsource = \"a\"\ndest = \"~/b\"\n",
                3
            ),
            "copy gitconfig"
        );
    }

    #[test]
    fn an_included_record_is_named_by_the_address_that_reaches_it() {
        assert_eq!(
            described_under(
                "type = \"symlink\"\nid = \"zshrc\"\ngroup = \"shell\"\nsource = \"a\"\ndest = \"~/b\"\n",
                1,
                "corp"
            ),
            "symlink corp.zshrc (group corp.shell)"
        );
        assert_eq!(
            described_under("type = \"create-dir\"\ndest = \"~/b\"\n", 2, "corp"),
            "create-dir action 2 (from batfiles.conf of include-remote `corp`)"
        );
    }

    #[test]
    fn a_record_of_an_unnamed_inclusion_says_which_one_contributed_it() {
        let label = "include-remote action 2 of remote `corporate`";
        assert_eq!(
            described_from(
                "type = \"symlink\"\nid = \"zshrc\"\nsource = \"a\"\ndest = \"~/b\"\n",
                1,
                label
            ),
            "symlink zshrc (from include-remote action 2 of remote `corporate`)"
        );
        assert_eq!(
            described_from(
                "type = \"symlink\"\nid = \"zshrc\"\ngroup = \"shell\"\nsource = \"a\"\ndest = \"~/b\"\n",
                1,
                label
            ),
            "symlink zshrc (group shell, from include-remote action 2 of remote `corporate`)"
        );
        assert_eq!(
            described_from("type = \"create-dir\"\ndest = \"~/b\"\n", 3, label),
            "create-dir action 3 (from batfiles.conf of include-remote action 2 of remote `corporate`)"
        );
    }

    #[test]
    fn a_record_without_an_id_is_named_by_its_position() {
        assert_eq!(
            described("type = \"copy\"\nsource = \"a\"\ndest = \"~/b\"\n", 3),
            "copy action 3"
        );
    }

    #[test]
    fn a_grouped_record_says_which_group() {
        assert_eq!(
            described(
                "type = \"create-dir\"\nid = \"cache\"\ngroup = \"shell\"\ndest = \"~/b\"\n",
                1
            ),
            "create-dir cache (group shell)"
        );
        assert_eq!(
            described(
                "type = \"create-dir\"\ngroup = \"shell\"\ndest = \"~/b\"\n",
                2
            ),
            "create-dir action 2 (group shell)"
        );
    }
}
