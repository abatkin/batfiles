//! Validate manifest values without filesystem access.
//! [`Manifest::validate`](super::Manifest::validate) applies cross-record rules. See [manifest
//! validation](../../docs/repoformat.md#reading-the-manifest).

use std::collections::BTreeMap;
use std::path::{Component, Path};

use batfiles_format::FieldPath;
use thiserror::Error;

use super::DeclarationName;
use super::ReadAs;
use super::actions::{EditConfigAction, IncludeRemoteAction, RunAction};
use super::diagnostic::ManifestError;
use super::file::ManifestFormat;
use super::remote::Remote;
use super::trigger::{AfterTarget, RunCommand, Trigger};
use crate::manifest::assignment::{AssignmentSource, ConfigFormat, ConfigPath};
use crate::manifest::condition::{Condition, SyntaxError};
use crate::manifest::entry_filter::{GlobFilter, Pattern};
use crate::manifest::item::ItemId;
use crate::manifest::repo_path::{REMOTE_PREFIX, RepoPath};
use crate::manifest::template::TemplateString;
use crate::manifest::vars::{CasePayload, VarSpec};
use crate::output::quoted_value;
use crate::source::fetch::{FileUrlError, file_url_path};
use crate::vars::name::VarName;

/// How a message names the tree a path is read from.
pub(super) fn tree_of(written: &RepoPath) -> String {
    match written.remote() {
        None => "the repository".to_owned(),
        Some(id) => format!("remote `{id}`"),
    }
}

/// How a message names that tree's root.
fn root_of(written: &RepoPath) -> String {
    match written.remote() {
        None => "the repository root".to_owned(),
        Some(id) => format!("the root of remote `{id}`"),
    }
}

/// Describe the entire repository or remote materialization for a source-path diagnostic.
fn whole_of(written: &RepoPath) -> String {
    match written.remote() {
        None => "the whole repository".to_owned(),
        Some(id) => format!("the whole of remote `{id}`"),
    }
}

/// The bare ID of the remote a path names, for the message that spells a
/// declaration. Empty for a path naming no remote.
pub(super) fn named_remote_of(written: &RepoPath) -> String {
    written.remote().map(ItemId::to_string).unwrap_or_default()
}

/// The fields an assignment writes, for the message that says it must write one.
fn fields_written(fields: &[&str]) -> String {
    match fields {
        [] => "none of them".to_owned(),
        fields => {
            let quoted: Vec<String> = fields.iter().map(|field| format!("`{field}`")).collect();
            quoted.join(" and ")
        }
    }
}

/// Manifest validation failures, including value and cross-record constraints. Displays as the
/// message for a TOML manifest; [`message`](Self::message) gives that for either format.
#[derive(Debug, Error)]
pub(crate) enum ManifestErrorKind {
    #[error("action {second} repeats the id `{id}`, which action {first} already uses")]
    DuplicateActionId {
        id: ItemId,
        first: usize,
        second: usize,
    },

    /// Two remote IDs differ only in case.
    #[error(
        "remotes `{one}` and `{other}` differ only in case; where the filesystem \
         ignores case they are one directory under `remotes/`, and only one of \
         the two repositories would ever be cloned"
    )]
    RemotesShareOneDirectory { one: ItemId, other: ItemId },

    /// A record declares both `when` and `unless`.
    #[error("{record}: writes both `when` and `unless`; a record has one condition or none")]
    BothConditions { record: DeclarationName },

    // Repository source paths.
    #[error("{record}: source is empty; a source names a path within the repository")]
    SourceEmpty { record: DeclarationName },

    /// A source path has a root or platform prefix instead of being tree-relative.
    #[error("{record}: source `{written}` is not relative to {}", root_of(.written))]
    SourceNotRelative {
        record: DeclarationName,
        written: RepoPath,
    },

    #[error("{record}: source `{written}` resolves outside {}", tree_of(.written))]
    SourceOutsideTree {
        record: DeclarationName,
        written: RepoPath,
    },

    /// A source spelled as a path in the home, as a destination is.
    #[error(
        "{record}: {field} `{written}` uses `~`, the home directory, but `{field}` must be a path \
         within {}; are `{field}` and `{dest_field}` swapped?",
        tree_of(.written)
    )]
    SourceInHome {
        record: DeclarationName,
        field: &'static str,
        dest_field: &'static str,
        written: Box<RepoPath>,
    },

    /// A source that stays inside its tree but names all of it.
    #[error(
        "{record}: source `{written}` names {}; a source names a path within it",
        whole_of(.written)
    )]
    SourceIsWholeTree {
        record: DeclarationName,
        written: RepoPath,
    },

    /// A path within a remote reference that itself begins with `@`, which
    /// always introduces a remote.
    #[error(
        "{record}: source `{written}` starts with `@`, which introduces a remote \
         reference and cannot start a path within one"
    )]
    SourceStartsWithRemotePrefix {
        record: DeclarationName,
        written: RepoPath,
    },

    /// A source references an undeclared remote.
    #[error(
        "{record}: source `{written}` names {}, which this manifest does not \
         declare; add a `[remotes.{}]` record",
        tree_of(.written),
        named_remote_of(.written)
    )]
    SourceRemoteUndeclared {
        record: DeclarationName,
        written: RepoPath,
    },

    /// An included action references a remote in its source.
    #[error(
        "{record}: source `{written}` names a remote, which an included action may not do; \
         remote references belong to the leaf repository, and an included action installs \
         from the repository that declared it"
    )]
    IncludedSourceNamesRemote {
        record: DeclarationName,
        written: RepoPath,
    },

    /// A source names a path inside a file remote.
    #[error(
        "{record}: source `{written}` names a path within {}, which is a single file; \
         write `@{}` to name the file itself",
        tree_of(.written),
        named_remote_of(.written)
    )]
    SourceInsideFileRemote {
        record: DeclarationName,
        written: RepoPath,
    },

    /// A `source-dir` naming a file remote, which is never a directory.
    #[error(
        "{record}: source `{written}` names {}, which is a single file; \
         this action installs from a directory",
        tree_of(.written)
    )]
    SourceDirIsFileRemote {
        record: DeclarationName,
        written: RepoPath,
    },

    /// An `include-remote` naming a remote that holds no manifest to read.
    #[error(
        "{record}: remote `{remote}` is of type `{kind}`; \
         an include-remote reads the manifest of a `git` remote"
    )]
    InclusionRemoteNotGit {
        record: DeclarationName,
        remote: ItemId,
        kind: &'static str,
    },

    /// An `include-remote` naming a remote no `[remotes]` entry declares.
    #[error(
        "{record}: remote `{remote}` is not declared by this manifest; \
         add a `[remotes.{remote}]` record"
    )]
    InclusionRemoteUndeclared {
        record: DeclarationName,
        remote: ItemId,
    },

    /// An inclusion declares incompatible selection filters.
    #[error(
        "{record}: writes both `{one}` and `{other}`; an inclusion names at most one of \
         `install-actions`, `install-groups`, and `exclude-groups`, and `exclude-actions` \
         goes with either group filter or alone"
    )]
    InclusionFiltersConflict {
        record: DeclarationName,
        one: &'static str,
        other: &'static str,
    },

    /// A condition or template field's value does not parse.
    #[error("{record}: {field} {source}")]
    Syntax {
        record: DeclarationName,
        field: &'static str,
        source: Box<SyntaxError>,
    },

    /// A template field's literal value breaks its field's rule.
    #[error("{record}: {field}{} {source}", written(.value))]
    Value {
        record: DeclarationName,
        field: &'static str,
        value: String,
        source: ValueError,
    },

    /// An archive root is not a valid path inside the archive.
    #[error(
        "{record}: archive-root `{value}` is not a path inside the archive; \
         write a prefix such as `tool-1.0`, or `*` for the archive's single top-level directory"
    )]
    ArchiveRootNotInside {
        record: DeclarationName,
        value: String,
    },

    /// An `edit-config` action that assigns nothing.
    #[error("{record}: `values` is empty; an `edit-config` action assigns at least one value")]
    NothingAssigned { record: DeclarationName },

    /// An assignment to the whole of a file rather than to a value in it.
    #[error("{record}: the `path` of value {number} is empty; a path names at least one key")]
    AssignmentPathEmpty {
        record: DeclarationName,
        number: usize,
    },

    /// An assignment with several of its three forms, or none.
    #[error(
        "{record}: the assignment to `{}` must have exactly one of `value`, `expression`, and \
         `template`; it has {}",
        .path.written_in(ManifestFormat::Toml),
        fields_written(.written)
    )]
    AssignmentSource {
        record: DeclarationName,
        path: ConfigPath,
        written: Vec<&'static str>,
    },

    /// An assignment's expression or template does not parse. `field` holds it in TOML.
    #[error("{record}: {field} {source}")]
    AssignmentSyntax {
        record: DeclarationName,
        path: ConfigPath,
        field: &'static str,
        source: Box<SyntaxError>,
    },

    /// Two assignments to one path.
    #[error("{record}: assigns `{}` more than once", .path.written_in(ManifestFormat::Toml))]
    AssignmentRepeated {
        record: DeclarationName,
        path: ConfigPath,
    },

    /// An assignment to a value and another to something inside it.
    #[error(
        "{record}: assigns both `{}` and `{}`, which is inside it",
        .outer.written_in(ManifestFormat::Toml),
        .inner.written_in(ManifestFormat::Toml)
    )]
    AssignmentsOverlap {
        record: DeclarationName,
        outer: ConfigPath,
        inner: ConfigPath,
    },

    /// A destination whose extension names no format, on an action that does not name one.
    #[error(
        "{record}: dest `{dest}` does not end in `.json`, `.jsonc`, `.toml`, `.yaml`, or `.yml`; \
         name the file's format with `format`"
    )]
    FormatUnknown {
        record: DeclarationName,
        dest: String,
    },

    /// A `run` action triggered by a missing destination, which it does not have.
    #[error(
        "{record}: a `run` action has no destination that could be missing, so its trigger cannot \
         be `missing`"
    )]
    MissingTriggerOnRun { record: DeclarationName },

    /// A trigger that is written in both of its table forms.
    #[error("{record}: a trigger table writes `every` or `after`, not both")]
    EveryAndAfter { record: DeclarationName },

    /// An action whose trigger keeps state, without the `id` that state is kept under.
    #[error(
        "{record}: a `{trigger}` trigger records when the action last succeeded under the \
         action's address, so the action needs an `id`"
    )]
    StatefulTriggerWithoutId {
        record: DeclarationName,
        trigger: &'static str,
    },

    /// An `after` target naming no action in the manifest.
    #[error(
        "{record}: `after` names `{target}`, which no action in this manifest declares; write \
         `@{target}` to follow a remote"
    )]
    AfterTargetUnknown {
        record: DeclarationName,
        target: ItemId,
    },

    /// An `after` target naming the action that declares it.
    #[error("{record}: `after` names `{target}`, the action itself")]
    AfterTargetSelf {
        record: DeclarationName,
        target: ItemId,
    },

    /// An `after` target declared later in the manifest.
    #[error(
        "{record}: `after` names `{target}`, which is action {at}; an action follows only \
         actions declared before it"
    )]
    AfterTargetLater {
        record: DeclarationName,
        target: ItemId,
        at: usize,
    },

    /// An `after` remote the manifest does not declare.
    #[error(
        "{record}: `after` names `@{remote}`, which this manifest does not declare; add a \
         `[remotes.{remote}]` record"
    )]
    AfterRemoteUndeclared {
        record: DeclarationName,
        remote: ItemId,
    },

    /// An included action following a remote.
    #[error(
        "{record}: `after` names `@{remote}`, which an included action may not do; remote \
         references belong to the leaf repository"
    )]
    IncludedAfterNamesRemote {
        record: DeclarationName,
        remote: ItemId,
    },

    /// An `include-remote` `vars` value that does not parse as a template.
    #[error("{record}: `vars` value for `{name}` {source}")]
    OverrideSyntax {
        record: DeclarationName,
        name: VarName,
        source: Box<SyntaxError>,
    },

    /// A `pass-data` key written twice.
    #[error("{record}: `pass-data` names {} more than once", quoted_value(.key))]
    PassDataRepeated {
        record: DeclarationName,
        key: String,
    },

    /// A key an inclusion both passes from the leaf and writes itself.
    #[error(
        "{record}: `pass-data` names {}, which `data` also writes; an inclusion takes each key \
         from one of them", quoted_value(.key)
    )]
    PassDataOverlaps {
        record: DeclarationName,
        key: String,
    },

    /// A variable's own fields beside the cases it lists.
    #[error(
        "{record}: `{field}` cannot be written beside `cases`: a variable either lists `cases`, \
         each with its own fields, or is one declaration"
    )]
    FieldBesideCases {
        record: DeclarationName,
        field: &'static str,
    },

    /// A `[vars]` table that neither runs a command nor lists cases.
    #[error("{record}: a dynamic-variable table needs `command`, or lists `cases`")]
    VariableUnsourced { record: DeclarationName },

    /// A variable whose `cases` list is empty.
    #[error("{record}: `cases` is empty; list at least one case")]
    CasesEmpty { record: DeclarationName },

    /// A case that always matches, before the last one.
    #[error(
        "{record}: case {case} has no `when` but is not the last case; a case without `when` \
         always matches, so no case after it could be chosen"
    )]
    CaseHidesLater {
        record: DeclarationName,
        case: usize,
    },

    /// A case with a string `value` and a field of a dynamic declaration.
    #[error(
        "{record}: `{field}` cannot be written beside `value`: a case chooses a string `value` \
         or runs a `command`, and each takes only its own fields"
    )]
    FieldBesideValue {
        record: DeclarationName,
        field: &'static str,
    },

    /// A case with neither a `value` nor a `command`.
    #[error("{record}: a case needs `value` or `command`")]
    CaseUnsourced { record: DeclarationName },

    /// A dynamic declaration whose command could never finish in time.
    #[error(
        "{record}: `command-timeout` must be greater than zero: a zero timeout would stop every \
         capture before it could produce a value"
    )]
    CaptureTimeoutZero { record: DeclarationName },

    /// A file or archive remote that names both of its two sources, or neither.
    #[error("{record}: writes {}; a file or archive remote takes its bytes from one of `url` and `release`", if *.both { "both `url` and `release`" } else { "neither `url` nor `release`" })]
    RemoteSource { record: DeclarationName, both: bool },

    /// A `release` naming a forge no `[forges]` entry declares.
    #[error(
        "{record}: release names forge `{forge}`, which this manifest does not declare; \
         add a `[forges.{forge}]` record"
    )]
    ForgeUndeclared {
        record: DeclarationName,
        forge: ItemId,
    },

    /// A `[forges]` entry under the built-in forge's name.
    #[error("forge `github` is built in and cannot be declared; name the forge something else")]
    ForgeReserved,

    /// A forge that asks Git for credentials, at a URL that would send them in the clear.
    #[error(
        "{record}: {field} is not https://, and a forge with `credentials = \"git\"` sends them only over https://"
    )]
    ForgeCredentialsNotHttps {
        record: DeclarationName,
        field: &'static str,
    },

    /// A forge that would send a credential looked up for its origin to another host.
    #[error(
        "{record}: api is not on the origin's host and port, so a forge with \
         `credentials = \"git\"` would send the origin's credential elsewhere; only \
         https://github.com may name https://api.github.com"
    )]
    ForgeCredentialsElsewhere { record: DeclarationName },

    /// A host-selection field beside an explicit `asset`, which selection then never reads.
    #[error(
        "{record}: release has `{field}` and `asset`; `{field}` chooses among builds for this \
         host, and an `asset` names the build itself"
    )]
    HostFieldWithAsset {
        record: DeclarationName,
        field: &'static str,
    },

    /// A filter over direct children whose pattern could only match below one.
    #[error(
        "{record}: {field} pattern `{pattern}` contains `/`; this action's filters match \
         the names of the direct children of source-dir"
    )]
    ChildFilterNested {
        record: DeclarationName,
        field: &'static str,
        pattern: String,
    },
}

/// What a [template field](crate::manifest::template::TemplateString)'s value must be. A
/// literal value is checked when its manifest loads; a templated one after it is evaluated.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ValueRule {
    /// A destination: never empty, and `~` only for the selected home.
    Destination,
    /// An `http://`, `https://`, or `file://` URL to fetch.
    Url,
    /// A repository for git to clone: never blank.
    GitSource,
    /// A branch, tag, or commit: never blank.
    GitRef,
    /// A SHA-256 digest.
    Digest,
    /// A release asset's name, or a one-segment glob over asset names.
    AssetName,
    /// The `http://` or `https://` base a forge's paths are appended to: it names a host, and
    /// has no credentials, query, or fragment.
    ReleaseHost,
    /// A GitHub repository as `OWNER/REPO`, spelled as GitHub names them.
    GithubRepository,
    /// A C library family to select a Linux build for: `auto`, `gnu`, or `musl`.
    Libc,
    /// A glibc version: dot-separated decimal components, such as `2.31`.
    GlibcVersion,
    /// Any text, such as part of a command.
    Text,
}

impl ValueRule {
    /// Check `value`.
    pub fn check(self, value: &str) -> Result<(), ValueError> {
        match self {
            Self::Destination => check_dest(value),
            Self::Url => check_url(value),
            Self::ReleaseHost => check_release_host(value),
            Self::GithubRepository if !is_github_repository(value) => {
                Err(ValueError::NotARepository)
            }
            Self::GitSource if value.trim().is_empty() => Err(ValueError::GitSourceEmpty),
            Self::GitRef if value.trim().is_empty() => Err(ValueError::GitRefEmpty),
            Self::Digest
                if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
            {
                Err(ValueError::DigestNotSha256)
            }
            Self::AssetName if !is_asset_name(value) => Err(ValueError::NotAnAssetName),
            Self::Libc if !matches!(value, "auto" | "gnu" | "musl") => Err(ValueError::NotALibc),
            Self::GlibcVersion if !is_glibc_version(value) => Err(ValueError::NotAGlibcVersion),
            Self::GitSource
            | Self::GitRef
            | Self::Digest
            | Self::AssetName
            | Self::GithubRepository
            | Self::Libc
            | Self::GlibcVersion
            | Self::Text => Ok(()),
        }
    }
}

/// Why a value breaks its field's [`ValueRule`]. Messages follow the value and name neither
/// it nor its field, so a resolved template value need not be shown.
#[derive(Debug, Error)]
pub(crate) enum ValueError {
    #[error("is empty; write `~` for the home directory itself")]
    DestinationEmpty,

    #[error("names another user's home; `~` expands only to the selected home")]
    DestinationOtherHome,

    #[error("is not an http://, https://, or file:// URL")]
    NotAUrl,

    #[error("is not an http:// or https:// URL")]
    NotAnHttpUrl,

    #[error("names no host")]
    NoHost,

    #[error("contains credentials before `@`; Git supplies a forge's credential")]
    Credentials,

    #[error("has a query or fragment, so an API path cannot be appended to it")]
    QueryOrFragment,

    #[error("is not a valid URL")]
    MalformedUrl,

    #[error(transparent)]
    FileUrl(FileUrlError),

    #[error("is not 64 hexadecimal digits")]
    DigestNotSha256,

    #[error("is empty; it names a repository for git to clone")]
    GitSourceEmpty,

    #[error("is empty; a ref names a branch, tag, or commit to follow")]
    GitRefEmpty,

    #[error(
        "is not a repository as `OWNER/REPO`, such as `junegunn/fzf`: an owner of ASCII \
         letters, digits, and `-`, and a repository of those, `_`, and `.`, with no scheme, \
         host, or `.git` suffix"
    )]
    NotARepository,

    #[error("is not an asset name, or a glob over asset names, with no `/`")]
    NotAnAssetName,

    #[error("is not `auto`, `gnu`, or `musl`")]
    NotALibc,

    #[error("is not a glibc version, such as `2.31`: decimal numbers separated by `.`")]
    NotAGlibcVersion,
}

/// Whether `value` is a version of dot-separated decimal components, such as `2.31`.
fn is_glibc_version(value: &str) -> bool {
    value
        .split('.')
        .all(|component| !component.is_empty() && component.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether `value` is an asset name or a glob that matches within one path segment.
fn is_asset_name(value: &str) -> bool {
    !value.contains('/') && Pattern::try_from(value.to_owned()).is_ok()
}

/// Whether `value` names a GitHub repository as `OWNER/REPO`.
fn is_github_repository(value: &str) -> bool {
    let owner_char = |c: char| c.is_ascii_alphanumeric() || c == '-';
    let repo_char = |c: char| owner_char(c) || c == '_' || c == '.';
    value.split_once('/').is_some_and(|(owner, repo)| {
        !owner.is_empty()
            && owner.chars().all(owner_char)
            && !repo.is_empty()
            && repo.chars().all(repo_char)
            && repo != "."
            && repo != ".."
            && !repo.ends_with(".git")
    })
}

/// A literal value as a diagnostic shows it after its field name: nothing if it is blank.
fn written(value: &str) -> String {
    if value.trim().is_empty() {
        String::new()
    } else {
        format!(" `{value}`")
    }
}

/// Check that the template `value` of `record`'s `field` parses and, if it is literal, that it
/// satisfies `rule`. A templated value is checked when it is evaluated.
pub(super) fn check_template(
    value: &TemplateString,
    field: &'static str,
    rule: ValueRule,
    record: &DeclarationName,
) -> Result<(), ManifestError> {
    check_template_at(value, field, rule, record, || record.path().key(field))
}

/// [`check_template`] for a value at `path`, inside `field` or a table of `record`.
pub(super) fn check_template_at(
    value: &TemplateString,
    field: &'static str,
    rule: ValueRule,
    record: &DeclarationName,
    path: impl FnOnce() -> FieldPath,
) -> Result<(), ManifestError> {
    match template_problem(value, field, rule, record) {
        None => Ok(()),
        Some(error) => Err(error.at(path())),
    }
}

/// What [`check_template`] refuses in `value`, if anything.
fn template_problem(
    value: &TemplateString,
    field: &'static str,
    rule: ValueRule,
    record: &DeclarationName,
) -> Option<ManifestErrorKind> {
    if let Err(error) = value.syntax() {
        return Some(syntax_error(record, field, error));
    }
    let literal = value.literal()?;
    let source = rule.check(literal).err()?;
    Some(ManifestErrorKind::Value {
        record: record.clone(),
        field,
        value: value.source().to_owned(),
        source,
    })
}

/// Check an `edit-config` action's format and values: each path is written once, holds no other,
/// and has one source, whose expression or template parses. The format of a templated destination
/// is known only when the action runs.
pub(super) fn check_edit(
    action: &EditConfigAction,
    record: &DeclarationName,
) -> Result<(), ManifestError> {
    if let (None, Some(dest)) = (action.format, action.dest.literal())
        && ConfigFormat::of(Path::new(dest)).is_none()
    {
        return Err(ManifestErrorKind::FormatUnknown {
            record: record.clone(),
            dest: action.dest.source().to_owned(),
        }
        .at(record.path().key("dest")));
    }
    if action.values.is_empty() {
        return Err(ManifestErrorKind::NothingAssigned {
            record: record.clone(),
        }
        .at(record.path().key("values")));
    }
    let assigned = |index: usize| record.path().key("values").index(index);
    let malformed = |index: usize, field: &'static str, error: &SyntaxError| {
        ManifestErrorKind::AssignmentSyntax {
            record: record.clone(),
            path: action.values[index].path.clone(),
            field,
            source: Box::new(error.clone()),
        }
        .at(assigned(index).key(field))
    };
    for (index, assignment) in action.values.iter().enumerate() {
        let path = &assignment.path;
        if path.keys().is_empty() {
            return Err(ManifestErrorKind::AssignmentPathEmpty {
                record: record.clone(),
                number: index + 1,
            }
            .at(assigned(index).key("path")));
        }
        match assignment.source() {
            None => {
                let written = assignment.sources_written();
                let fields: Vec<FieldPath> = written
                    .iter()
                    .map(|field| assigned(index).key(field))
                    .collect();
                let error = ManifestErrorKind::AssignmentSource {
                    record: record.clone(),
                    path: path.clone(),
                    written,
                };
                return Err(match fields.is_empty() {
                    true => error.at(assigned(index)),
                    false => error.between_fields(fields),
                });
            }
            Some(AssignmentSource::Value(_)) => {}
            Some(AssignmentSource::Expression(expression)) => {
                expression
                    .syntax()
                    .map_err(|error| malformed(index, "expression", error))?;
            }
            Some(AssignmentSource::Template(template)) => {
                template
                    .syntax()
                    .map_err(|error| malformed(index, "template", error))?;
            }
        }
        for (first, earlier) in action.values[..index].iter().enumerate() {
            let (outer, inner) = match earlier.path.leads_to(path) {
                true => (&earlier.path, path),
                false if path.leads_to(&earlier.path) => (path, &earlier.path),
                false => continue,
            };
            let error = if outer == inner {
                ManifestErrorKind::AssignmentRepeated {
                    record: record.clone(),
                    path: path.clone(),
                }
            } else {
                ManifestErrorKind::AssignmentsOverlap {
                    record: record.clone(),
                    outer: outer.clone(),
                    inner: inner.clone(),
                }
            };
            return Err(
                error.between_values([assigned(first).key("path"), assigned(index).key("path")])
            );
        }
    }
    Ok(())
}

/// Check a `run` action: its command, directory, and environment parse, and its trigger is not
/// `missing`.
pub(super) fn check_run(action: &RunAction, record: &DeclarationName) -> Result<(), ManifestError> {
    check_command(&action.command, record)?;
    check_optional_template(action.cwd.as_ref(), "cwd", ValueRule::Destination, record)?;
    for (name, value) in &action.env {
        check_template_at(value, "env", ValueRule::Text, record, || {
            record.path().key("env").key(name.as_str())
        })?;
    }
    if let Trigger::Missing = action.trigger {
        return Err(ManifestErrorKind::MissingTriggerOnRun {
            record: record.clone(),
        }
        .at(record.path().key("trigger")));
    }
    Ok(())
}

/// Check that every part of a `command` parses.
fn check_command(command: &RunCommand, record: &DeclarationName) -> Result<(), ManifestError> {
    command
        .parts()
        .iter()
        .enumerate()
        .try_for_each(|(index, part)| {
            check_template_at(part, "command", ValueRule::Text, record, || {
                record.path().key("command").index(index)
            })
        })
}

/// Check the `trigger` of the action `id`: it has one form, a stateful one has an
/// `id` to keep state under, and each `after` target is an action declared earlier, at
/// `positions`, or a remote in `remotes` that a [`ReadAs::Leaf`] manifest declares.
pub(super) fn check_trigger(
    trigger: &Trigger,
    id: Option<&ItemId>,
    record: &DeclarationName,
    positions: &BTreeMap<&ItemId, usize>,
    remotes: &BTreeMap<ItemId, Remote>,
    read_as: ReadAs,
) -> Result<(), ManifestError> {
    let written = record.path().key("trigger");
    if let Trigger::EveryAndAfter = trigger {
        return Err(ManifestErrorKind::EveryAndAfter {
            record: record.clone(),
        }
        .between_fields([written.clone().key("every"), written.key("after")]));
    }
    if trigger.keeps_state() && id.is_none() {
        return Err(ManifestErrorKind::StatefulTriggerWithoutId {
            record: record.clone(),
            trigger: trigger.kind(),
        }
        .at(record.path()));
    }
    let Trigger::After(targets) = trigger else {
        return Ok(());
    };
    for (index, target) in targets.iter().enumerate() {
        let refused = |error: ManifestErrorKind| {
            // A target written on its own, without a list, is located at `after`.
            Err(error.at(written.clone().key("after").index(index)))
        };
        match target {
            AfterTarget::Action(target) if id == Some(target) => {
                return refused(ManifestErrorKind::AfterTargetSelf {
                    record: record.clone(),
                    target: target.clone(),
                });
            }
            AfterTarget::Action(target) => match (positions.get(target), record) {
                (None, _) => {
                    return refused(ManifestErrorKind::AfterTargetUnknown {
                        record: record.clone(),
                        target: target.clone(),
                    });
                }
                (Some(&at), DeclarationName::Action(number)) if at > *number => {
                    return refused(ManifestErrorKind::AfterTargetLater {
                        record: record.clone(),
                        target: target.clone(),
                        at,
                    });
                }
                (Some(_), _) => {}
            },
            AfterTarget::Remote(remote) => match read_as {
                ReadAs::Included => {
                    return refused(ManifestErrorKind::IncludedAfterNamesRemote {
                        record: record.clone(),
                        remote: remote.clone(),
                    });
                }
                ReadAs::Leaf if !remotes.contains_key(remote) => {
                    return refused(ManifestErrorKind::AfterRemoteUndeclared {
                        record: record.clone(),
                        remote: remote.clone(),
                    });
                }
                ReadAs::Leaf => {}
            },
        }
    }
    Ok(())
}

/// Check a record's `when` and `unless`: at most one is written, and it parses.
pub(super) fn check_conditions(
    when: Option<&Condition>,
    unless: Option<&Condition>,
    record: &DeclarationName,
) -> Result<(), ManifestError> {
    if when.is_some() && unless.is_some() {
        return Err(ManifestErrorKind::BothConditions {
            record: record.clone(),
        }
        .between_fields(["when", "unless"].map(|field| record.path().key(field))));
    }
    for (spelling, condition) in [("when", when), ("unless", unless)] {
        if let Some(condition) = condition {
            condition.syntax().map_err(|error| {
                syntax_error(record, spelling, error).at(record.path().key(spelling))
            })?;
        }
    }
    Ok(())
}

fn syntax_error(
    record: &DeclarationName,
    field: &'static str,
    error: &SyntaxError,
) -> ManifestErrorKind {
    ManifestErrorKind::Syntax {
        record: record.clone(),
        field,
        source: Box::new(error.clone()),
    }
}

/// [`check_template`] for a field that may be absent.
pub(super) fn check_optional_template(
    value: Option<&TemplateString>,
    field: &'static str,
    rule: ValueRule,
    record: &DeclarationName,
) -> Result<(), ManifestError> {
    value.map_or(Ok(()), |value| check_template(value, field, rule, record))
}

/// Required source kind: any file or directory, or a directory only.
#[derive(Debug, Clone, Copy)]
pub(super) enum SourceShape {
    Any,
    Directory,
}

impl SourceShape {
    /// The field an action writes a source of this shape in.
    fn field(self) -> &'static str {
        match self {
            Self::Any => "source",
            Self::Directory => "source-dir",
        }
    }
}

/// Validate source syntax, declared remote references, and required source shape. File remotes
/// must be referenced as whole files. Do not check filesystem existence. `dest_field` names the
/// action's destination, for a source that looks like one.
pub(super) fn check_source(
    written: &RepoPath,
    shape: SourceShape,
    dest_field: &'static str,
    record: &DeclarationName,
    remotes: &BTreeMap<ItemId, Remote>,
) -> Result<(), ManifestError> {
    let path = written.path();
    // The string spelling has neither field, and is located whole.
    let source = || record.path().key(shape.field());
    let bad_path = |error: ManifestErrorKind| Err(error.at(source().key("path")));
    let bad_remote = |error: ManifestErrorKind| Err(error.at(source().key("remote")));
    // An empty path with a remote ID can name a whole file remote; a plain empty source cannot.
    if written.remote().is_none() && path.is_empty() {
        return bad_path(ManifestErrorKind::SourceEmpty {
            record: record.clone(),
        });
    }
    if let Some(Remote::File(_)) = written.remote().and_then(|id| remotes.get(id)) {
        return match (path.is_empty(), shape) {
            (false, _) => bad_path(ManifestErrorKind::SourceInsideFileRemote {
                record: record.clone(),
                written: written.clone(),
            }),
            (true, SourceShape::Directory) => {
                bad_remote(ManifestErrorKind::SourceDirIsFileRemote {
                    record: record.clone(),
                    written: written.clone(),
                })
            }
            (true, SourceShape::Any) => Ok(()),
        };
    }
    if path.starts_with(REMOTE_PREFIX) {
        return bad_path(ManifestErrorKind::SourceStartsWithRemotePrefix {
            record: record.clone(),
            written: written.clone(),
        });
    }
    if path == "~" || path.starts_with("~/") {
        return bad_path(ManifestErrorKind::SourceInHome {
            record: record.clone(),
            field: shape.field(),
            dest_field,
            written: Box::new(written.clone()),
        });
    }
    if is_anchored(Path::new(path)) {
        return bad_path(ManifestErrorKind::SourceNotRelative {
            record: record.clone(),
            written: written.clone(),
        });
    }
    match depth_within_tree(path) {
        None => {
            return bad_path(ManifestErrorKind::SourceOutsideTree {
                record: record.clone(),
                written: written.clone(),
            });
        }
        // `.` and paths such as `shell/..` resolve to the tree root.
        Some(0) => {
            return bad_path(ManifestErrorKind::SourceIsWholeTree {
                record: record.clone(),
                written: written.clone(),
            });
        }
        Some(_) => {}
    }
    if let Some(id) = written.remote()
        && !remotes.contains_key(id)
    {
        return bad_remote(ManifestErrorKind::SourceRemoteUndeclared {
            record: record.clone(),
            written: written.clone(),
        });
    }
    Ok(())
}

/// Require the inclusion to reference a Git remote declared in the same manifest.
pub(super) fn check_inclusion_remote(
    remote: &ItemId,
    record: &DeclarationName,
    remotes: &BTreeMap<ItemId, Remote>,
) -> Result<(), ManifestError> {
    let error = match remotes.get(remote) {
        Some(Remote::Git(_)) => return Ok(()),
        Some(other) => ManifestErrorKind::InclusionRemoteNotGit {
            record: record.clone(),
            remote: remote.clone(),
            kind: other.kind(),
        },
        None => ManifestErrorKind::InclusionRemoteUndeclared {
            record: record.clone(),
            remote: remote.clone(),
        },
    };
    Err(error.at(record.path().key("remote")))
}

/// Check that every `vars` override of an inclusion parses as a template.
pub(super) fn check_inclusion_vars(
    action: &IncludeRemoteAction,
    record: &DeclarationName,
) -> Result<(), ManifestError> {
    for (name, value) in &action.vars {
        value.syntax().map_err(|error| {
            ManifestErrorKind::OverrideSyntax {
                record: record.clone(),
                name: name.clone(),
                source: Box::new(error.clone()),
            }
            .at(record.path().key("vars").key(name.as_str()))
        })?;
    }
    Ok(())
}

/// Check that an inclusion's `pass-data` names each key once, and none its `data` writes.
/// Whether the leaf has the keys is decided when the inclusion opens.
pub(super) fn check_inclusion_data(
    action: &IncludeRemoteAction,
    record: &DeclarationName,
) -> Result<(), ManifestError> {
    let passed = |index: usize| record.path().key("pass-data").index(index);
    let mut seen = BTreeMap::new();
    for (index, key) in action.pass_data.iter().enumerate() {
        if let Some(first) = seen.insert(key, index) {
            return Err(ManifestErrorKind::PassDataRepeated {
                record: record.clone(),
                key: key.clone(),
            }
            .between_values([passed(first), passed(index)]));
        }
        if action.data.contains(key) {
            return Err(ManifestErrorKind::PassDataOverlaps {
                record: record.clone(),
                key: key.clone(),
            }
            .between_fields([passed(index), record.path().key("data").key(key)]));
        }
    }
    Ok(())
}

/// Reject incompatible inclusion filters. At most one of `install-actions`, `install-groups`,
/// and `exclude-groups` may be present; `exclude-actions` cannot accompany `install-actions`.
pub(super) fn check_inclusion_filters(
    action: &IncludeRemoteAction,
    record: &DeclarationName,
) -> Result<(), ManifestError> {
    // A diagnostic names the conflicting pair in this order.
    let selectors = [
        ("install-actions", action.install_actions.is_some()),
        ("install-groups", action.install_groups.is_some()),
        ("exclude-groups", action.exclude_groups.is_some()),
    ];
    let mut written = selectors.iter().filter(|(_, present)| *present);
    let conflict = match (written.next(), written.next()) {
        (Some((one, _)), Some((other, _))) => Some((*one, *other)),
        (Some((one, _)), None) if *one == "install-actions" && action.exclude_actions.is_some() => {
            Some((*one, "exclude-actions"))
        }
        _ => None,
    };
    match conflict {
        None => Ok(()),
        Some((one, other)) => Err(ManifestErrorKind::InclusionFiltersConflict {
            record: record.clone(),
            one,
            other,
        }
        .between_fields([one, other].map(|field| record.path().key(field)))),
    }
}

/// An action read from an included manifest must not name a remote in its
/// source, `written` in `field`. Applied by [`Manifest::validate`](super::Manifest::validate)
/// only when reading an included manifest.
pub(super) fn check_included_source(
    written: &RepoPath,
    field: &'static str,
    record: &DeclarationName,
) -> Result<(), ManifestError> {
    if written.remote().is_none() {
        Ok(())
    } else {
        Err(ManifestErrorKind::IncludedSourceNamesRemote {
            record: record.clone(),
            written: written.clone(),
        }
        .at(record.path().key(field).key("remote")))
    }
}

/// Return whether the path starts with a root or platform prefix.
fn is_anchored(source: &Path) -> bool {
    matches!(
        source.components().next(),
        Some(Component::RootDir | Component::Prefix(_))
    )
}

/// How many components deep a relative path lands, or `None` if it does not stay
/// within the tree it is relative to.
fn depth_within_tree(source: &str) -> Option<usize> {
    let mut depth: usize = 0;
    for component in Path::new(source).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => depth = depth.checked_sub(1)?,
            Component::Normal(_) => depth += 1,
            // Unreachable behind `is_anchored`, and neither can appear later.
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(depth)
}

/// Reject empty destinations and unsupported `~user` prefixes.
fn check_dest(dest: &str) -> Result<(), ValueError> {
    if dest.is_empty() {
        return Err(ValueError::DestinationEmpty);
    }
    // Allow `~` and `~/...`, but do not expand other users' homes.
    match dest.strip_prefix('~') {
        Some(rest) if !rest.is_empty() && !rest.starts_with('/') => {
            Err(ValueError::DestinationOtherHome)
        }
        _ => Ok(()),
    }
}

/// Validate a fetch URL.
fn check_url(source: &str) -> Result<(), ValueError> {
    if is_http_url(source) {
        return Ok(());
    }
    match file_url_path(source) {
        Some(Ok(_)) => Ok(()),
        Some(Err(error)) => Err(ValueError::FileUrl(error)),
        None => Err(ValueError::NotAUrl),
    }
}

/// Whether `source` starts with `http://` or `https://`, in any case, and has more after it.
fn is_http_url(source: &str) -> bool {
    let scheme = |prefix: &str| {
        let (source, prefix) = (source.as_bytes(), prefix.as_bytes());
        source.len() > prefix.len() && source[..prefix.len()].eq_ignore_ascii_case(prefix)
    };
    scheme("http://") || scheme("https://")
}

/// Check a forge's base URL: `http://` or `https://`, then a host with no
/// credentials, then an optional path with no query or fragment, all of it a URI the HTTP
/// client can request.
fn check_release_host(value: &str) -> Result<(), ValueError> {
    if !is_http_url(value) {
        return Err(ValueError::NotAnHttpUrl);
    }
    let (_, rest) = value.split_once("://").unwrap_or_default();
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        Err(ValueError::Credentials)
    } else if authority.is_empty() || authority.starts_with(':') {
        Err(ValueError::NoHost)
    } else if rest.contains(['?', '#']) {
        Err(ValueError::QueryOrFragment)
    } else if !is_authority(authority) || value.parse::<ureq::http::Uri>().is_err() {
        Err(ValueError::MalformedUrl)
    } else {
        Ok(())
    }
}

/// Whether `authority` is, in full, a [host](is_host) followed by nothing or by `:` and a
/// decimal port from 1 to 65535.
fn is_authority(authority: &str) -> bool {
    let (host, port) = match authority.strip_prefix('[') {
        Some(bracketed) => match bracketed.split_once(']') {
            Some((address, rest)) => (&authority[..address.len() + 2], rest),
            None => return false,
        },
        None => authority.split_at(authority.find(':').unwrap_or(authority.len())),
    };
    let port_ok = match port.strip_prefix(':') {
        None => port.is_empty(),
        Some(digits) => {
            !digits.is_empty()
                && digits.bytes().all(|byte| byte.is_ascii_digit())
                && digits.parse::<u16>().is_ok_and(|port| port > 0)
        }
    };
    port_ok && is_host(host)
}

/// Whether `host` is a bracketed IPv6 address or a name of ASCII letters, digits, `-`, `.`,
/// and `_`, which covers DNS names and IPv4 addresses.
fn is_host(host: &str) -> bool {
    match host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        Some(address) => address.parse::<std::net::Ipv6Addr>().is_ok(),
        None => {
            !host.is_empty()
                && host
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-._".contains(&byte))
        }
    }
}

/// Check a `[vars]` entry: every template and guard in it parses, and each literal template
/// satisfies its field's rule. A templated field is checked when it is evaluated. Every case is
/// checked, whatever its guard would decide.
pub(super) fn check_var(spec: &VarSpec, name: &VarName) -> Result<(), ManifestError> {
    let record = DeclarationName::Var(name.clone());
    match spec {
        VarSpec::Static(value) => check_template(value, "value", ValueRule::Text, &record),
        VarSpec::Dynamic(spec) => check_command(&spec.command, &record),
        VarSpec::Cases(cases) => cases.iter().enumerate().try_for_each(|(index, case)| {
            let record = DeclarationName::VarCase {
                name: Box::new(name.clone()),
                case: index + 1,
            };
            check_conditions(case.when.as_ref(), None, &record)?;
            match &case.payload {
                CasePayload::Value(value) => {
                    check_template(value, "value", ValueRule::Text, &record)
                }
                CasePayload::Dynamic(spec) => check_command(&spec.command, &record),
            }
        }),
    }
}

/// Validate an optional archive-root path or the `*` automatic-root selector.
pub(super) fn check_archive_root(
    archive_root: Option<&str>,
    record: &DeclarationName,
) -> Result<(), ManifestError> {
    let Some(value) = archive_root else {
        return Ok(());
    };
    if value == "*" {
        return Ok(());
    }
    if names_a_path_inside_an_archive(value) {
        Ok(())
    } else {
        Err(ManifestErrorKind::ArchiveRootNotInside {
            record: record.clone(),
            value: value.to_owned(),
        }
        .at(record.path().key("archive-root")))
    }
}

/// Refuse a pattern in a filter over direct child names that contains `/`.
pub(super) fn check_child_filter(
    field: &'static str,
    filter: Option<&GlobFilter>,
    record: &DeclarationName,
) -> Result<(), ManifestError> {
    match filter.and_then(GlobFilter::first_nested) {
        None => Ok(()),
        Some((index, pattern)) => Err(ManifestErrorKind::ChildFilterNested {
            record: record.clone(),
            field,
            pattern: pattern.as_str().to_owned(),
        }
        .at(record.path().key(field).index(index))),
    }
}

/// Whether a value is spelled the way a path inside an archive is: ordinary
/// components and `.`, with at least one of the former.
fn names_a_path_inside_an_archive(value: &str) -> bool {
    let mut named = 0;
    for component in Path::new(value).components() {
        match component {
            Component::CurDir => {}
            Component::Normal(_) => named += 1,
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    named > 0
}

#[cfg(test)]
mod tests;
