//! Read the list of repositories a `git-clone-list` names. [`batfiles_format`] reads its syntax,
//! and [`crate::run::clone_list`] decides a list's entries for one run.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use batfiles_format::records::ENTRIES;
use batfiles_format::{Document, FieldPath, Part};
use serde::Deserialize;
use thiserror::Error;

use crate::error::Error;
use crate::manifest::condition::{Condition, Gate, GateFault, SyntaxError};
use crate::manifest::diagnostic::ManifestLocation;
use crate::manifest::item::ItemId;
use crate::manifest::wording::schema_message;
use crate::output::escape_controls;

/// One repository the list names.
#[derive(Debug)]
pub(crate) struct CloneListEntry {
    /// The repository, passed to git as written; not necessarily a URL.
    pub repository: String,
    /// The one directory component the clone lands in.
    pub dest_name: String,
    /// Identifies the entry in diagnostics, and addresses it under its list.
    pub id: Option<ItemId>,
    /// The branch, tag, or commit the entry follows.
    pub git_ref: Option<String>,
    /// The condition admitting the entry, if it is written with one.
    pub when: Option<Condition>,
    /// The condition excluding it. An entry writes at most one of the two.
    pub unless: Option<Condition>,
    /// The line it starts on, for failures after the list was read.
    pub line: usize,
}

impl CloneListEntry {
    /// Return the entry's condition gate, if declared.
    pub fn gate(&self) -> Option<Gate<'_>> {
        Gate::from_fields(self.when.as_ref(), self.unless.as_ref())
    }

    /// Format the entry's list, line, and optional ID for diagnostics. `list` is the action's
    /// source as declared.
    pub fn written_at(&self, list: &str) -> String {
        match &self.id {
            Some(id) => format!("id={id}, {list} line {}", self.line),
            None => format!("{list} line {}", self.line),
        }
    }
}

/// A list as its schema reads it, before anything is decided from the fields.
#[derive(Deserialize)]
struct ListFields {
    entries: Vec<EntryFields>,
}

/// An entry as written. The format package's [`ENTRY`](batfiles_format::records::ENTRY) describes
/// the same fields.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct EntryFields {
    id: Option<ItemId>,
    repository: String,
    r#ref: Option<String>,
    dest_name: Option<String>,
    when: Option<Condition>,
    unless: Option<Condition>,
}

/// Read and check the list at `path`. A missing or malformed list is an error.
pub(crate) fn read(path: &Path) -> Result<Vec<CloneListEntry>, Error> {
    let text = fs::read_to_string(path).map_err(Error::reading(path))?;
    parse(&text).map_err(|source| Error::CloneList {
        path: path.to_path_buf(),
        source,
    })
}

/// Every entry the text declares, or the first fault and where it is.
fn parse(text: &str) -> Result<Vec<CloneListEntry>, Box<CloneListError>> {
    let refused = |kind, location| Box::new(CloneListError { kind, location });
    let document = Document::from_clone_list(text, ItemId::is_valid).map_err(|error| {
        let location = ManifestLocation::new(text, &error.span, error.first.as_ref());
        refused(CloneListErrorKind::Malformed(error.message), location)
    })?;
    let located = |paths: &[FieldPath], part| ManifestLocation::of(text, &document, paths, part);
    let list: ListFields = document.read().map_err(|error| {
        let message = schema_message(&document, &error);
        refused(
            CloneListErrorKind::Malformed(message),
            located(&[error.path().clone()], error.part()),
        )
    })?;
    // Entries are in the order they are written, so each line is counted from the last.
    let (mut counted, mut line) = (0, 1);
    let line = |path: &FieldPath| {
        let start = document.span(path, Part::Value).start;
        line += text[counted..start].matches('\n').count();
        counted = start;
        line
    };
    entries(list, line).map_err(|fault| refused(fault.kind, located(&fault.paths, fault.part)))
}

/// Check each entry of `list` and against those before it. `line` gives the line an entry starts
/// on, and is asked about each in order.
fn entries(
    list: ListFields,
    mut line: impl FnMut(&FieldPath) -> usize,
) -> Result<Vec<CloneListEntry>, Fault> {
    let mut entries: Vec<CloneListEntry> = Vec::new();
    // What is taken, and the field that took it.
    let mut names: BTreeMap<String, (String, FieldPath)> = BTreeMap::new();
    let mut ids: BTreeMap<String, FieldPath> = BTreeMap::new();

    for (index, fields) in list.entries.into_iter().enumerate() {
        let path = FieldPath::default().key(ENTRIES).index(index);
        let name_path = path.clone().key(match fields.dest_name {
            Some(_) => "dest-name",
            None => "repository",
        });
        let entry = entry(fields, &path, line(&path))?;

        if let Some((written, first)) = names.insert(
            case_folded(&entry.dest_name),
            (entry.dest_name.clone(), name_path.clone()),
        ) {
            let name = entry.dest_name;
            let kind = match written == name {
                true => CloneListErrorKind::RepeatedName { name },
                false => CloneListErrorKind::AliasedName { name, written },
            };
            return Err(kind.between([first, name_path], Part::Value));
        }
        if let Some(id) = &entry.id {
            let path = path.key("id");
            if let Some(first) = ids.insert(id.to_string(), path.clone()) {
                let kind = CloneListErrorKind::RepeatedEntryId { id: id.clone() };
                return Err(kind.between([first, path], Part::Value));
            }
        }
        entries.push(entry);
    }
    Ok(entries)
}

/// Check the entry at `path`, which starts on `line`.
fn entry(fields: EntryFields, path: &FieldPath, line: usize) -> Result<CloneListEntry, Fault> {
    let at = |field: &str| path.clone().key(field);
    let EntryFields {
        id,
        repository,
        r#ref: git_ref,
        dest_name,
        when,
        unless,
    } = fields;

    if repository.is_empty() {
        return Err(CloneListErrorKind::RepositoryEmpty.at(at("repository")));
    }
    for (key, value) in [
        ("ref", git_ref.as_deref()),
        ("dest-name", dest_name.as_deref()),
        ("when", when.as_ref().map(Condition::source)),
        ("unless", unless.as_ref().map(Condition::source)),
    ] {
        if value.is_some_and(str::is_empty) {
            return Err(CloneListErrorKind::EmptyValue { key }.at(at(key)));
        }
    }
    // Neither Git's arguments nor a path can hold one.
    for (key, value) in [
        ("repository", Some(repository.as_str())),
        ("ref", git_ref.as_deref()),
        ("dest-name", dest_name.as_deref()),
    ] {
        if value.is_some_and(|value| value.contains('\0')) {
            return Err(CloneListErrorKind::Nul { key }.at(at(key)));
        }
    }
    Gate::check(when.as_ref(), unless.as_ref()).map_err(|fault| match fault {
        GateFault::Both => {
            CloneListErrorKind::BothConditions.between([at("when"), at("unless")], Part::Key)
        }
        GateFault::Syntax(key, error) => {
            CloneListErrorKind::Condition(Box::new(error.clone())).at(at(key))
        }
    })?;

    let dest_name = match dest_name {
        Some(name) if !is_one_component(&name) => {
            return Err(CloneListErrorKind::DestNameUnusable { name }.at(at("dest-name")));
        }
        Some(name) => name,
        None => {
            let name = derive_name(&repository);
            if !is_one_component(&name) {
                return Err(CloneListErrorKind::DerivedNameUnusable { repository, name }
                    .at(at("repository")));
            }
            name
        }
    };

    Ok(CloneListEntry {
        repository,
        dest_name,
        id,
        git_ref,
        when,
        unless,
        line,
    })
}

/// The directory an entry clones into when it does not name one.
fn derive_name(repository: &str) -> String {
    let trimmed = repository.trim_end_matches('/');
    let tail = match trimmed.rfind(['/', ':']) {
        Some(at) => &trimmed[at + 1..],
        None => trimmed,
    };
    // Keep a bare `.git` name for destination-name validation to reject.
    match tail.strip_suffix(".git") {
        Some(stripped) if !stripped.is_empty() => stripped.to_owned(),
        _ => tail.to_owned(),
    }
}

/// Lowercase a destination name for portable collision detection.
fn case_folded(name: &str) -> String {
    name.to_lowercase()
}

/// Accept a nonempty destination name without path separators or a drive colon.
/// Reject `.`, `..`, and `.git`.
fn is_one_component(name: &str) -> bool {
    !name.is_empty() && !matches!(name, "." | ".." | ".git") && !name.contains(['/', '\\', ':'])
}

/// Why a clone list was refused, and where. What it quotes from the list cannot act on a terminal.
#[derive(Debug, Error)]
#[error("{}\n{location}", escape_controls(&.kind.to_string()))]
pub(crate) struct CloneListError {
    kind: CloneListErrorKind,
    location: ManifestLocation,
}

/// A rule an entry breaks, and the fields that break it.
struct Fault {
    kind: CloneListErrorKind,
    paths: Vec<FieldPath>,
    part: Part,
}

impl CloneListErrorKind {
    /// This error about the value at `path`.
    fn at(self, path: FieldPath) -> Fault {
        self.between([path], Part::Value)
    }

    /// This error about `part` of several fields in conflict.
    fn between(self, paths: impl Into<Vec<FieldPath>>, part: Part) -> Fault {
        Fault {
            kind: self,
            paths: paths.into(),
            part,
        }
    }
}

/// Invalid clone-list syntax or conflicting entries.
#[derive(Debug, Error)]
enum CloneListErrorKind {
    /// The text does not follow the syntax, or its values are not an entry's.
    #[error("{0}")]
    Malformed(String),

    #[error("the repository is empty")]
    RepositoryEmpty,

    #[error("`{key}` is empty: give it a value, or leave it out")]
    EmptyValue { key: &'static str },

    #[error("`{key}` holds a NUL character, which neither Git nor a path can take")]
    Nul { key: &'static str },

    /// An invalid `when` or `unless` expression, with the parser's diagnostic.
    #[error(transparent)]
    Condition(Box<SyntaxError>),

    /// An entry declaring both `when` and `unless`.
    #[error("writes both `when` and `unless`; an entry has one condition or none")]
    BothConditions,

    /// A repository whose final component cannot serve as a destination directory name.
    #[error(
        "`{repository}` gives `{name}` as a directory name; \
         write `dest-name=` to say what to call the clone"
    )]
    DerivedNameUnusable { repository: String, name: String },

    /// A `dest-name` that is a path rather than a name.
    #[error("`dest-name={name}` is not one ordinary directory name")]
    DestNameUnusable { name: String },

    /// Two entries installing into one directory.
    #[error("two entries clone into `{name}`; write `dest-name=` to give one another name")]
    RepeatedName { name: String },

    /// Two entries whose names differ only in case.
    #[error(
        "two entries clone into `{written}` and `{name}`, which differ only in case; \
         on a filesystem that ignores case they are one directory"
    )]
    AliasedName { name: String, written: String },

    /// Two entries declaring the same ID.
    #[error("two entries have the ID `{id}`")]
    RepeatedEntryId { id: ItemId },
}

#[cfg(test)]
mod tests;
