//! Find, parse, and validate manifests, in either format, and the declarations they are
//! made of: item names, conditions, templates, literal data, repository paths, entry filters, clone
//! lists, and the `disabled.toml` that switches items off on this machine.

pub(crate) mod actions;
pub(crate) mod assignment;
pub(crate) mod check;
pub(crate) mod clone_list;
pub(crate) mod condition;
pub(crate) mod data;
pub(crate) mod default_disabled;
pub(crate) mod diagnostic;
pub(crate) mod disabled;
pub(crate) mod duration;
pub(crate) mod entry_filter;
pub(crate) mod file;
pub(crate) mod file_mode;
pub(crate) mod item;
pub(crate) mod release;
pub(crate) mod remote;
pub(crate) mod repo_path;
pub(crate) mod template;
pub(crate) mod trigger;
pub(crate) mod vars;
mod wording;

use std::collections::BTreeMap;
use std::fmt;

use batfiles_format::{Document, FieldPath, ReadError, SyntaxError};
use serde::Deserialize;

use crate::error::Error as CrateError;
use crate::filesystem::tomlfile;
use crate::manifest::actions::Action;
use crate::manifest::check::{check_conditions, check_included_source, check_var};
use crate::manifest::data::DataTable;
use crate::manifest::default_disabled::DefaultDisabled;
use crate::manifest::diagnostic::{LoadError, ManifestError};
use crate::manifest::file::{ManifestFile, ManifestFormat};
use crate::manifest::item::{ItemAddress, ItemId, ItemKind};
use crate::manifest::release::Forge;
use crate::manifest::remote::Remote;
use crate::manifest::vars::{VarFields, VarSpec};
use crate::vars::name::VarName;

use crate::manifest::check::ManifestErrorKind;

/// What a manifest declares, as validation errors name it: a one-based position for actions, a
/// bootstrap candidate's kind and address, a remote ID, or a variable name.
#[derive(Debug, Clone)]
pub(crate) enum DeclarationName {
    /// An action, by its one-based position in `[[actions]]`.
    Action(usize),
    /// A `[default-disabled]` candidate, by its list, its index there, and the address it names.
    Candidate {
        kind: ItemKind,
        index: usize,
        address: ItemAddress,
    },
    /// A `[remotes]` entry, by the ID it was declared under.
    Remote(ItemId),
    /// A `[forges]` entry, by the name it was declared under.
    Forge(ItemId),
    /// A `[vars]` entry, by its name.
    Var(VarName),
    /// One case of a `[vars]` entry, by the entry's name and the case's one-based position.
    /// The name is boxed to keep this enum, and every error naming a record, small.
    VarCase { name: Box<VarName>, case: usize },
}

impl DeclarationName {
    /// Where the manifest declares it.
    pub fn path(&self) -> FieldPath {
        let section = |name| FieldPath::default().key(name);
        match self {
            Self::Action(number) => section("actions").index(number - 1),
            Self::Candidate { kind, index, .. } => section("default-disabled")
                .key(match kind {
                    ItemKind::Action => "actions",
                    ItemKind::Group => "groups",
                })
                .index(*index),
            Self::Remote(id) => section("remotes").key(id.as_str()),
            Self::Forge(id) => section("forges").key(id.as_str()),
            Self::Var(name) => section("vars").key(name.as_str()),
            Self::VarCase { name, case } => section("vars")
                .key(name.as_str())
                .key("cases")
                .index(case - 1),
        }
    }
}

impl fmt::Display for DeclarationName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Action(number) => write!(f, "action {number}"),
            Self::Candidate { kind, address, .. } => {
                write!(f, "default-disabled {kind} `{address}`")
            }
            Self::Remote(id) => write!(f, "remote `{id}`"),
            Self::Forge(id) => write!(f, "forge `{id}`"),
            Self::Var(name) => write!(f, "variable `{name}`"),
            Self::VarCase { name, case } => write!(f, "variable `{name}` case {case}"),
        }
    }
}

/// Manifest validation context. Included manifests cannot source from remotes; their nested
/// inclusions need not reference declared remotes, and their `[remotes]` declarations are
/// ignored.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ReadAs {
    /// The repository batfiles was pointed at.
    Leaf,
    /// The manifest inside a remote's materialization, read because a leaf
    /// `include-remote` selected it.
    Included,
}

/// A validated manifest.
#[derive(Debug)]
pub(crate) struct Manifest {
    /// The format it is written in, for messages about it.
    pub format: ManifestFormat,

    /// Remote declarations keyed by ID. Sync materializes admitted remotes in ID order,
    /// including unreferenced ones.
    pub remotes: BTreeMap<ItemId, Remote>,

    /// Forges a remote's `release` may name besides the built-in `github`.
    pub forges: BTreeMap<ItemId, Forge>,

    /// Actions in execution order.
    pub actions: Vec<Action>,

    /// Validated static values and dynamic declarations, keyed by variable name.
    pub vars: BTreeMap<VarName, VarSpec>,

    /// Literal structured data, by top-level key.
    pub data: DataTable,

    /// Validated action and group candidates for bootstrap disabled state.
    pub default_disabled: DefaultDisabled,
}

/// A manifest as its schema reads it, before anything is decided from several fields at once.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct ManifestFields {
    #[serde(default)]
    remotes: BTreeMap<ItemId, Remote>,
    #[serde(default)]
    forges: BTreeMap<ItemId, Forge>,
    #[serde(default)]
    actions: Vec<Action>,
    #[serde(default)]
    vars: BTreeMap<VarName, VarFields>,
    #[serde(default)]
    data: DataTable,
    #[serde(default)]
    default_disabled: DefaultDisabled,
}

/// Why a document is not a manifest.
enum Refusal {
    Schema(ReadError),
    Invalid(ManifestError),
}

impl From<ReadError> for Refusal {
    fn from(error: ReadError) -> Self {
        Self::Schema(error)
    }
}

impl From<ManifestError> for Refusal {
    fn from(error: ManifestError) -> Self {
        Self::Invalid(error)
    }
}

impl Manifest {
    /// Read, parse, and check the leaf repository's own manifest.
    pub fn load(file: &ManifestFile) -> Result<Self, CrateError> {
        Self::load_as(file, ReadAs::Leaf)
    }

    /// Read and validate a remote manifest using [`ReadAs::Included`] rules.
    pub fn load_included(file: &ManifestFile) -> Result<Self, CrateError> {
        Self::load_as(file, ReadAs::Included)
    }

    fn load_as(file: &ManifestFile, read_as: ReadAs) -> Result<Self, CrateError> {
        let text = tomlfile::read_text(&file.path)?;
        Self::parse(&text, file.format, read_as).map_err(|source| CrateError::Manifest {
            path: file.path.clone(),
            source: Box::new(source),
        })
    }

    /// Read and validate the text of a manifest, locating in it whatever is refused.
    pub fn parse(text: &str, format: ManifestFormat, read_as: ReadAs) -> Result<Self, LoadError> {
        let document = match format {
            ManifestFormat::Native => Document::from_native(text),
            ManifestFormat::Toml => Document::from_toml(text),
        };
        Self::of(text, document, format, read_as)
    }

    /// Build and validate what reading `text` gave, locating in it whatever is refused.
    fn of(
        text: &str,
        document: Result<Document, SyntaxError>,
        format: ManifestFormat,
        read_as: ReadAs,
    ) -> Result<Self, LoadError> {
        let document = document.map_err(|error| LoadError::syntax(text, format, error))?;
        Self::from_document(&document, format, read_as).map_err(|refusal| match refusal {
            Refusal::Schema(error) => LoadError::schema(text, &document, format, &error),
            Refusal::Invalid(error) => LoadError::invalid(text, &document, format, error),
        })
    }

    fn from_document(
        document: &Document,
        format: ManifestFormat,
        read_as: ReadAs,
    ) -> Result<Self, Refusal> {
        let mut fields: ManifestFields = document.read()?;
        for action in &mut fields.actions {
            if let Action::EditConfig(edit) = action {
                edit.written_in = format;
            }
        }
        let manifest = Self {
            format,
            remotes: fields.remotes,
            forges: fields.forges,
            actions: fields.actions,
            vars: fields
                .vars
                .into_iter()
                .map(|(name, fields)| Ok((name.clone(), fields.into_spec(&name)?)))
                .collect::<Result<_, ManifestError>>()?,
            data: fields.data,
            default_disabled: fields.default_disabled,
        };
        manifest.validate(read_as)?;
        Ok(manifest)
    }

    /// Apply per-record and cross-record validation for the manifest context.
    fn validate(&self, read_as: ReadAs) -> Result<(), ManifestError> {
        // Ignore included remotes and forges. Leaf remote IDs become directory names and must be
        // unique ignoring ASCII case.
        if let ReadAs::Leaf = read_as {
            for (id, forge) in &self.forges {
                forge.validate(id)?;
            }
            let mut directories: BTreeMap<String, &ItemId> = BTreeMap::new();
            for (id, remote) in &self.remotes {
                remote.validate(id, &self.forges)?;
                if let Some(one) = directories.insert(id.as_str().to_ascii_lowercase(), id) {
                    return Err(ManifestErrorKind::RemotesShareOneDirectory {
                        one: one.clone(),
                        other: id.clone(),
                    }
                    .between_fields(
                        [one, id].map(|id| DeclarationName::Remote(id.clone()).path()),
                    ));
                }
            }
        }

        // Where each ID is first declared, for `after` targets.
        let mut positions: BTreeMap<&ItemId, usize> = BTreeMap::new();
        for (index, action) in self.actions.iter().enumerate() {
            if let Some(id) = action.id() {
                positions.entry(id).or_insert(index + 1);
            }
        }
        let mut seen: BTreeMap<&ItemId, usize> = BTreeMap::new();
        for (index, action) in self.actions.iter().enumerate() {
            let action_number = index + 1;
            let record = DeclarationName::Action(action_number);

            if let Some(id) = action.id()
                && let Some(first) = seen.insert(id, action_number)
            {
                return Err(ManifestErrorKind::DuplicateActionId {
                    id: id.clone(),
                    first,
                    second: action_number,
                }
                .between_values(
                    [first, action_number]
                        .map(|number| DeclarationName::Action(number).path().key("id")),
                ));
            }

            let metadata = action.metadata();
            check_conditions(metadata.when, metadata.unless, &record)?;

            // Report the forbidden remote reference before checking whether that remote exists.
            if let ReadAs::Included = read_as
                && let Some((field, source)) = action.source()
            {
                check_included_source(source, field, &record)?;
            }

            action.validate(&record, &positions, &self.remotes, read_as)?;
        }
        for (name, spec) in &self.vars {
            check_var(spec, name)?;
        }
        self.default_disabled.validate()
    }
}

/// Read `text` as one `T`, a record that holds an enum with a `type` field.
#[cfg(test)]
pub(crate) fn read_record<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, ReadError> {
    Document::from_toml(text)
        .unwrap_or_else(|error| panic!("{}", error.message))
        .read()
}

#[cfg(test)]
mod tests;
